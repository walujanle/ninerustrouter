<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";

import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { attempt } from "@/utils/attempt";
import { readChatStream } from "@/utils/chatStream";
import { confirmAction } from "@/utils/confirm";
import { getRelativeTime } from "@/utils/relativeTime";
import { loadUsableKey } from "@/utils/usableKey";
import {
	type ChatAttachment,
	type ChatMessage,
	type ChatSession,
	createId,
	modelFields,
	newSession,
	readSessions,
	replyText,
	requestMessages,
	saveSessions,
	titleFor,
} from "./chat/chatSessions";
import { useChatModels } from "./chat/useChatModels";

const SESSION_KEY = "basic-chat.activeSessionId";
const DRAFT_KEY = "basic-chat.draft";
/** Within this many pixels of the end, the page follows a growing reply. */
const FOLLOW_DISTANCE = 80;

function stored(key: string): string {
	try {
		return localStorage.getItem(key) ?? "";
	} catch {
		return "";
	}
}

function store(key: string, value: string) {
	try {
		localStorage.setItem(key, value);
	} catch {
		// The browser blocks storage. The chat works without it.
	}
}

function storedSessions(): ChatSession[] {
	try {
		return readSessions(localStorage);
	} catch {
		return [];
	}
}

const { providers, byId: models, loading, error: loadError } = useChatModels();

const sessions = shallowRef(storedSessions());
const activeSessionId = ref(stored(SESSION_KEY));
const chosenModelId = ref("");
const draft = ref(stored(DRAFT_KEY));
const attachments = ref<ChatAttachment[]>([]);
const streamingMessageId = ref("");
const streamingText = ref("");
const modelMenuOpen = ref(false);
const historyOpen = ref(false);
const fileInput = ref<HTMLInputElement | null>(null);
const log = ref<HTMLElement | null>(null);

let reply: AbortController | null = null;
let finishReply: (() => void) | undefined;

const isSending = computed(() => streamingMessageId.value !== "");
const session = computed(
	() => sessions.value.find(({ id }) => id === activeSessionId.value) ?? null,
);
const messages = computed(() => session.value?.messages ?? []);
const recentSessions = computed(() =>
	[...sessions.value].sort((a, b) => b.updatedAt.localeCompare(a.updatedAt)),
);
const model = computed(
	() =>
		models.value.get(session.value?.modelId ?? chosenModelId.value) ??
		models.value.get(chosenModelId.value) ??
		providers.value[0]?.models[0] ??
		null,
);
const canSend = computed(
	() =>
		!isSending.value &&
		!!model.value &&
		(draft.value.trim() !== "" || attachments.value.length > 0),
);

function isStreaming(message: ChatMessage): boolean {
	return message.id === streamingMessageId.value;
}

function preview({ messages }: ChatSession): string {
	return messages.filter(({ role }) => role === "user").at(-1)?.content || "Empty chat";
}

function updateSession(id: string, change: (session: ChatSession) => Partial<ChatSession>) {
	sessions.value = sessions.value.map((item) =>
		item.id === id ? { ...item, ...change(item) } : item,
	);
}

watch(
	sessions,
	(value) => {
		try {
			saveSessions(localStorage, value);
		} catch {
			// Reading `localStorage` itself throws where storage is blocked.
		}
	},
	// Leaving the page during a reply still saves what arrived.
	{ flush: "sync" },
);
watch(activeSessionId, (value) => store(SESSION_KEY, value));
watch(draft, (value) => store(DRAFT_KEY, value));

async function scrollToEnd() {
	await nextTick();
	log.value?.scrollTo({ top: log.value.scrollHeight });
}

watch(activeSessionId, scrollToEnd, { immediate: true });
watch(streamingText, () => {
	const element = log.value;
	if (!element) return;
	const distance = element.scrollHeight - element.scrollTop - element.clientHeight;
	if (distance < FOLLOW_DISTANCE) scrollToEnd();
});

function selectSession(id: string) {
	activeSessionId.value = id;
	historyOpen.value = false;
}

function selectModel(id: string) {
	const next = models.value.get(id);
	if (!next) return;
	chosenModelId.value = id;
	modelMenuOpen.value = false;
	if (session.value && messages.value.length === 0) {
		updateSession(session.value.id, () => modelFields(next));
		return;
	}
	// One model answers a whole chat, so another model starts another chat.
	const created = newSession(next);
	sessions.value = [created, ...sessions.value];
	activeSessionId.value = created.id;
}

async function deleteChat() {
	const current = session.value;
	if (!current) return;
	if (current.messages.length > 0) {
		const confirmed = await confirmAction({
			title: "Delete chat",
			message: `Delete "${current.title}"? This cannot be undone.`,
			confirmText: "Delete",
		});
		if (!confirmed) return;
	}
	sessions.value = sessions.value.filter(({ id }) => id !== current.id);
	activeSessionId.value = recentSessions.value[0]?.id ?? "";
}

function dataUrl(file: File): Promise<string> {
	return new Promise((resolve, reject) => {
		const reader = new FileReader();
		reader.onload = () => resolve(String(reader.result));
		reader.onerror = () => reject(reader.error);
		reader.readAsDataURL(file);
	});
}

async function attachImages(event: Event) {
	const input = event.target as HTMLInputElement;
	const images = [...(input.files ?? [])].filter(({ type }) => type.startsWith("image/"));
	await attempt("Could not read the image.", async () => {
		const added = await Promise.all(
			images.map(async (file) => ({
				id: createId(),
				name: file.name,
				type: file.type,
				dataUrl: await dataUrl(file),
			})),
		);
		attachments.value = [...attachments.value, ...added];
	});
	input.value = "";
}

function removeAttachment(id: string) {
	attachments.value = attachments.value.filter((attachment) => attachment.id !== id);
}

async function readReply(response: Response, onText: (text: string) => void) {
	if (response.headers.get("content-type")?.includes("application/json")) {
		// An error comes as JSON too, and `replyText` throws it.
		onText(replyText(await response.json()));
	} else if (!response.ok) {
		throw new Error(`The server answered ${response.status}.`);
	} else if (response.body) {
		await readChatStream(response.body, (chunk) => onText(replyText(chunk)));
	}
}

async function send() {
	if (!canSend.value || !model.value) return;
	const target = model.value;
	const text = draft.value.trim();
	const createdAt = new Date().toISOString();

	let current = session.value;
	if (!current) {
		current = newSession(target);
		sessions.value = [current, ...sessions.value];
		activeSessionId.value = current.id;
	}
	const sessionId = current.id;
	const question: ChatMessage = {
		id: createId(),
		role: "user",
		content: text,
		attachments: attachments.value,
		createdAt,
	};
	const answer: ChatMessage = {
		id: createId(),
		role: "assistant",
		content: "",
		createdAt,
		status: "streaming",
	};
	const history = [...current.messages, question];
	updateSession(sessionId, (item) => ({
		...modelFields(target),
		title: titleFor(item, text),
		updatedAt: createdAt,
		messages: [...history, answer],
	}));
	draft.value = "";
	attachments.value = [];
	streamingText.value = "";
	streamingMessageId.value = answer.id;
	scrollToEnd();

	const controller = new AbortController();
	reply = controller;
	let received = "";
	let failure = "";
	let frame: number | undefined;

	// The page shows `streamingText`. The chat is saved once, when the reply
	// ends, is stopped, or the page closes.
	finishReply = () => {
		finishReply = undefined;
		if (frame !== undefined) cancelAnimationFrame(frame);
		const note = failure ? `Error: ${failure}` : received ? "" : controller.signal.aborted ? "Stopped." : "The model sent no text.";
		updateSession(sessionId, (item) => ({
			updatedAt: new Date().toISOString(),
			messages: item.messages.map((message) =>
				message.id === answer.id
					? {
							...message,
							content: [received, note].filter(Boolean).join("\n\n"),
							status: note ? "error" : "done",
						}
					: message,
			),
		}));
		streamingMessageId.value = "";
	};

	try {
		const apiKey = await loadUsableKey();
		const response = await fetch("/api/v1/chat/completions", {
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				Accept: "text/event-stream",
				...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {}),
			},
			body: JSON.stringify({ model: target.id, messages: requestMessages(history), stream: true }),
			signal: controller.signal,
		});
		await readReply(response, (part) => {
			received += part;
			frame ??= requestAnimationFrame(() => {
				streamingText.value = received;
				frame = undefined;
			});
		});
	} catch (error) {
		if (!controller.signal.aborted) failure = (error as Error).message;
	} finally {
		finishReply?.();
		reply = null;
	}
}

function stop() {
	reply?.abort();
}

function onKeydown(event: KeyboardEvent) {
	if (event.isComposing || event.key !== "Enter" || event.shiftKey) return;
	event.preventDefault();
	send();
}

onBeforeUnmount(() => {
	reply?.abort();
	finishReply?.();
});
</script>

<template>
  <div class="relative flex-1 flex flex-col h-full min-h-0 min-w-0 bg-bg text-text-main overflow-hidden">
    <div class="relative mx-auto flex flex-1 h-full min-h-0 w-full max-w-4xl flex-col">
      <div class="flex shrink-0 items-center gap-2 px-3 py-2 sm:px-5">
        <button
          type="button"
          class="flex min-w-0 flex-1 items-center gap-2 rounded-lg border border-border bg-surface px-3 py-2 text-left hover:bg-surface-2"
          aria-haspopup="dialog"
          @click="modelMenuOpen = true"
        >
          <span class="min-w-0 flex-1">
            <span class="block truncate text-sm font-semibold">{{ model?.name ?? "Select a model" }}</span>
            <span class="hidden truncate text-xs text-text-muted sm:block">{{ model?.id ?? "From a connected provider" }}</span>
          </span>
          <AppIcon name="expand_more" class="text-lg text-text-muted" />
        </button>
        <Button variant="outline" aria-haspopup="dialog" @click="historyOpen = true">History</Button>
        <button
          type="button"
          aria-label="Delete this chat"
          title="Delete this chat"
          class="grid size-10 shrink-0 place-items-center rounded-lg text-text-muted hover:bg-surface-2 disabled:opacity-50"
          :disabled="!session || isSending"
          @click="deleteChat"
        >
          <AppIcon name="delete" class="text-lg" />
        </button>
      </div>

      <Modal :is-open="modelMenuOpen" title="Choose a model" size="xl" @close="modelMenuOpen = false">
        <p v-if="!providers.length" class="text-sm text-text-muted">{{ loading ? "Loading models…" : "No connected models." }}</p>
        <div
          v-for="provider in providers"
          :key="provider.id"
          class="mb-2 rounded-lg border border-border bg-bg p-2"
        >
          <div class="flex items-center justify-between px-2 py-2">
            <p class="text-sm font-semibold text-text-main">{{ provider.name }}</p>
            <Badge size="sm" variant="default">{{ provider.models.length }}</Badge>
          </div>
          <div class="grid gap-2 sm:grid-cols-2">
            <button
              v-for="option in provider.models"
              :key="option.id"
              type="button"
              :class="`rounded-lg border px-3 py-3 text-left transition ${option.id === model?.id ? 'border-primary bg-primary/10' : 'border-border bg-surface hover:bg-surface-2'}`"
              @click="selectModel(option.id)"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0">
                  <p class="truncate text-sm font-medium text-text-main">{{ option.name }}</p>
                  <p class="truncate text-[11px] text-text-muted">{{ option.id }}</p>
                </div>
                <AppIcon
                  v-if="option.id === model?.id"
                  name="check_circle"
                  class="text-[18px] text-primary"
                />
              </div>
            </button>
          </div>
        </div>
      </Modal>

      <Modal :is-open="historyOpen" title="Recent chats" @close="historyOpen = false">
        <div class="space-y-2">
          <div
            v-if="recentSessions.length === 0"
            class="rounded-lg border border-dashed border-border bg-surface p-4 text-sm text-text-muted"
          >
            No conversations yet.
          </div>
          <template v-else>
            <button
              v-for="item in recentSessions"
              :key="item.id"
              type="button"
              :class="`w-full rounded-lg border px-3 py-3 text-left transition ${item.id === activeSessionId ? 'border-primary bg-primary/10' : 'border-border bg-surface hover:bg-surface-2'}`"
              @click="selectSession(item.id)"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0 flex-1">
                  <p class="truncate text-sm font-medium text-text-main">{{ item.title }}</p>
                  <p class="mt-1 truncate text-xs text-text-muted">{{ preview(item) }}</p>
                </div>
                <span class="text-[10px] text-text-muted shrink-0">{{ getRelativeTime(item.updatedAt) }}</span>
              </div>
            </button>
          </template>
        </div>
      </Modal>

      <div
        role="status"
        v-if="loadError"
        class="mx-3 max-h-[20dvh] overflow-y-auto wrap-anywhere rounded-lg border border-border bg-surface px-4 py-2 text-text-main sm:mx-5"
      >
        <div class="flex items-start gap-3">
          <AppIcon name="error" class="text-[20px]" />
          <p class="text-sm leading-6">{{ loadError }}</p>
        </div>
      </div>

      <div class="flex flex-1 flex-col min-h-0">
        <div ref="log" class="flex-1 overflow-y-auto py-4">
          <div
            v-if="messages.length === 0"
            class="flex min-h-[50vh] items-center justify-center px-4 text-center"
          >
            <div class="max-w-xl space-y-4">
              <div
                class="mx-auto flex size-16 items-center justify-center rounded-xl border border-border bg-surface text-text-main"
              >
                <AppIcon name="chat" class="text-[30px]" />
              </div>
              <div class="space-y-2">
                <h2 class="text-2xl font-semibold text-text-main">Start a conversation</h2>
                <p class="text-sm leading-6 text-text-muted">
                  Choose a model from a connected provider to send a message.
                </p>
              </div>
            </div>
          </div>

          <div class="mx-auto flex w-full max-w-3xl flex-col gap-4 px-4">
            <div
              v-for="message in messages"
              :key="message.id"
              :class="`flex w-full ${message.role === 'user' ? 'justify-end' : 'justify-start'} mb-6`"
            >
              <div
                :class="`max-w-[min(88%,42rem)] ${message.role === 'user' ? 'rounded-xl bg-surface-3 px-5 py-3.5 text-text-main' : 'text-text-main'}`"
              >
                <div class="mb-1 flex items-center justify-between gap-3">
                  <span class="text-xs font-semibold">{{ message.role === "user" ? "You" : session?.modelName || "Assistant" }}</span>
                </div>

                <div
                  v-if="message.attachments?.length"
                  class="mb-3 grid grid-cols-2 gap-2 sm:grid-cols-3 mt-2"
                >
                  <a
                    v-for="attachment in message.attachments"
                    :key="attachment.id"
                    :href="attachment.dataUrl"
                    target="_blank"
                    rel="noreferrer"
                    class="overflow-hidden rounded-[18px] border border-border bg-bg"
                  >
                    <img
                      :src="attachment.dataUrl"
                      :alt="attachment.name"
                      class="h-28 w-full object-cover"
                      loading="lazy"
                      decoding="async"
                    />
                  </a>
                </div>

                <div class="whitespace-pre-wrap wrap-anywhere text-base leading-7">
                  {{ isStreaming(message) ? streamingText : message.content }}
                  <span v-if="isStreaming(message) && !streamingText" role="status" class="animate-pulse text-text-muted">Waiting for the model…</span>
                </div>
              </div>
            </div>
          </div>
        </div>

        <div class="shrink-0 pt-2">
          <div
            v-if="attachments.length > 0"
            class="mx-auto mb-3 flex max-h-[18dvh] overflow-y-auto w-full max-w-3xl flex-wrap gap-2 px-4"
          >
            <div
              v-for="attachment in attachments"
              :key="attachment.id"
              class="flex items-center gap-2 rounded-full border border-border bg-surface px-3 py-2"
            >
              <span class="text-xs text-text-main max-w-48 truncate">{{ attachment.name }}</span>
              <button
                type="button"
                class="text-text-muted hover:text-text-main"
                :aria-label="`Remove ${attachment.name}`"
                @click="removeAttachment(attachment.id)"
              >
                <AppIcon name="close" class="text-[18px]" />
              </button>
            </div>
          </div>

          <div class="mx-auto w-full max-w-3xl px-4 pb-2">
            <div class="rounded-xl border border-border bg-surface px-3 pt-3 pb-2 shadow-soft">
              <textarea
                v-model="draft"
                aria-label="Message"
                placeholder="Write a message"
                :rows="1"
                class="w-full resize-none bg-transparent px-2 text-base leading-6 text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 placeholder:text-text-muted max-h-[25vh] overflow-y-auto"
                @keydown="onKeydown"
              />

              <div class="mt-2 flex items-center justify-between gap-3">
                <div class="flex min-w-0 items-center gap-2">
                  <button
                    type="button"
                    aria-label="Attach an image"
                    :disabled="!model"
                    class="p-2 text-text-muted hover:text-text-main transition rounded-full hover:bg-surface"
                    @click="fileInput?.click()"
                  >
                    <AppIcon name="attach_file" class="text-[20px]" />
                  </button>
                  <input
                    ref="fileInput"
                    type="file"
                    accept="image/*"
                    multiple
                    class="hidden"
                    @change="attachImages"
                  />
                  <span class="text-xs font-medium text-text-muted truncate max-w-30">{{ model?.name ?? "No model" }}</span>
                </div>

                <div class="flex items-center gap-2">
                  <button
                    v-if="isSending"
                    type="button"
                    aria-label="Stop response"
                    class="p-2 text-text-main bg-surface-3 hover:bg-surface-2 transition rounded-full h-8 w-8 flex items-center justify-center"
                    @click="stop"
                  >
                    <AppIcon name="stop" class="text-[16px]" />
                  </button>
                  <button
                    type="button"
                    aria-label="Send message"
                    :disabled="!canSend"
                    :class="`h-8 w-8 rounded-full flex items-center justify-center transition ${canSend ? 'bg-brand-700 text-white hover:opacity-90' : 'bg-surface-3 text-text-muted cursor-not-allowed'}`"
                    @click="send"
                  >
                    <AppIcon name="arrow_upward" class="text-[16px]" />
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>

      </div>
    </div>
  </div>
</template>
