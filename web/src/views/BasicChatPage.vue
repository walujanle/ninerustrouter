<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, ref, shallowRef, watch } from "vue";

import { RouterLink } from "vue-router";

import Button from "@/components/ui/UiButton.vue";
import { useNotificationStore } from "@/stores/notification";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";
import { loadUsableKey } from "@/utils/usableKey";
import type { Combo } from "@/views/combos/utils";
import ChatComposer from "./chat/ChatComposer.vue";
import ChatHistory from "./chat/ChatHistory.vue";
import ChatMessageItem from "./chat/ChatMessageItem.vue";
import { streamReply } from "./chat/chatReply";
import {
	askAgain,
	type ChatAttachment,
	type ChatMessage,
	type ChatSession,
	comboFields,
	createId,
	newSession,
	readSessions,
	saveSessions,
	titleFor,
} from "./chat/chatSessions";
import { useChatCombos } from "./chat/useChatCombos";
import type { WebCombos, WebStep } from "./chat/webTools";

const SESSION_KEY = "basic-chat.activeSessionId";
const DRAFT_KEY = "basic-chat.draft";
const COMBO_KEY = "basic-chat.combo";
const WEB_KEY = "basic-chat.web";
const SEARCH_KEY = "basic-chat.searchCombo";
const FETCH_KEY = "basic-chat.fetchCombo";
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
		// Before 0.1.24, choosing a combo saved a chat with nothing in it.
		return readSessions(localStorage).filter(({ messages }) => messages.length > 0);
	} catch {
		return [];
	}
}

const { chatCombos, searchCombos, fetchCombos, loading, error: loadError, load } = useChatCombos();

const sessions = shallowRef(storedSessions());
const activeSessionId = ref(stored(SESSION_KEY));
const chosenCombo = ref(stored(COMBO_KEY));
const webOn = ref(stored(WEB_KEY) !== "off");
const chosenSearch = ref(stored(SEARCH_KEY));
const chosenFetch = ref(stored(FETCH_KEY));
const draft = ref(stored(DRAFT_KEY));
const attachments = ref<ChatAttachment[]>([]);
const streamingMessageId = ref("");
const streamingText = ref("");
const streamingSteps = shallowRef<WebStep[]>([]);
const historyOpen = ref(false);
const dropping = ref(false);
const composer = ref<InstanceType<typeof ChatComposer> | null>(null);
const log = ref<HTMLElement | null>(null);
const thread = ref<HTMLElement | null>(null);
const dock = ref<HTMLElement | null>(null);
/** Whether the page keeps the end of the chat in view. */
const following = ref(true);
let lastTop = 0;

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

/** The saved choice while it exists, or else the first combo. */
const pick = (combos: Combo[], ...names: string[]) =>
	names.map((name) => combos.find((combo) => combo.name === name)).find(Boolean) ?? combos[0];

const combo = computed(() =>
	pick(chatCombos.value, session.value?.modelId ?? "", chosenCombo.value),
);
const web = computed<WebCombos>(() => ({
	search: pick(searchCombos.value, chosenSearch.value)?.name ?? "",
	fetch: pick(fetchCombos.value, chosenFetch.value)?.name ?? "",
}));
/** The open chat has a combo that still exists, and only that one answers it. */
const comboIsFixed = computed(() =>
	chatCombos.value.some(({ name }) => name === session.value?.modelId),
);
const hasWeb = computed(() => !!(web.value.search || web.value.fetch));
const webChoices = computed(() => [
	{ label: "Web search", combos: searchCombos.value, value: web.value.search, choose: (name: string) => { chosenSearch.value = name; } },
	{ label: "Web fetch", combos: fetchCombos.value, value: web.value.fetch, choose: (name: string) => { chosenFetch.value = name; } },
]);
const canSend = computed(
	() =>
		!isSending.value &&
		!!combo.value &&
		(draft.value.trim() !== "" || attachments.value.length > 0),
);

const lastQuestionId = computed(() => messages.value.filter(({ role }) => role === "user").at(-1)?.id);
const replyingId = computed(() =>
	isSending.value
		? (sessions.value.find(({ messages }) => messages.some(({ id }) => id === streamingMessageId.value))?.id ?? "")
		: "",
);
const webSummary = computed(() => {
	if (!webOn.value || !hasWeb.value) return "";
	const { search, fetch } = web.value;
	const can = [search && `search with ${search}`, fetch && `read pages with ${fetch}`].filter(Boolean);
	return `Web is on. The model can ${can.join(" and ")}.`;
});

/** The page shows a running reply from its own state and saves it at the end. */
const liveReply = (message: ChatMessage) =>
	message.id === streamingMessageId.value
		? { text: streamingText.value, steps: streamingSteps.value }
		: null;
const canRedo = (message: ChatMessage) =>
	!isSending.value &&
	!!combo.value &&
	(message.role === "user"
		? message.id === lastQuestionId.value
		: message.id === messages.value.at(-1)?.id);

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
watch(chosenCombo, (value) => store(COMBO_KEY, value));
watch(webOn, (value) => store(WEB_KEY, value ? "on" : "off"));
watch(chosenSearch, (value) => store(SEARCH_KEY, value));
watch(chosenFetch, (value) => store(FETCH_KEY, value));

function scrollToEnd() {
	following.value = true;
	if (!log.value) return;
	log.value.scrollTo({ top: log.value.scrollHeight });
	// The browser may report this jump and a scroll by the reader as one event.
	lastTop = log.value.scrollTop;
}

function onScroll() {
	const element = log.value;
	if (!element) return;
	const { scrollTop, scrollHeight, clientHeight } = element;
	const distance = scrollHeight - scrollTop - clientHeight;
	// Only the reader scrolls up, and a wheel does so in small steps. Without
	// this order a growing reply would pull the page back after the first one.
	if (scrollTop < lastTop && distance > 2) following.value = false;
	else if (distance < FOLLOW_DISTANCE) following.value = true;
	lastTop = scrollTop;
}

watch([log, thread, dock], (elements, _, onCleanup) => {
	const observer = new ResizeObserver(() => (following.value ? scrollToEnd() : onScroll()));
	for (const element of elements) if (element) observer.observe(element);
	onCleanup(() => observer.disconnect());
});

async function openChat(id: string) {
	activeSessionId.value = id;
	historyOpen.value = false;
	await nextTick();
	scrollToEnd();
	composer.value?.focus();
}

function selectCombo(name: string) {
	const leaves = comboIsFixed.value && name !== session.value?.modelId;
	chosenCombo.value = name;
	if (leaves) openChat("");
}

async function deleteChat(chat: ChatSession) {
	const confirmed = await confirmAction({
		title: "Delete chat",
		message: `Delete "${chat.title}"? This cannot be undone.`,
		confirmText: "Delete",
	});
	if (!confirmed) return;
	sessions.value = sessions.value.filter(({ id }) => id !== chat.id);
	if (activeSessionId.value === chat.id) activeSessionId.value = "";
}

function dataUrl(file: File): Promise<string> {
	return new Promise((resolve, reject) => {
		const reader = new FileReader();
		reader.onload = () => resolve(String(reader.result));
		reader.onerror = () => reject(reader.error);
		reader.readAsDataURL(file);
	});
}

async function attachImages(files: File[]) {
	const images = files.filter(({ type }) => type.startsWith("image/"));
	if (images.length < files.length) {
		useNotificationStore().error("Only images can be attached.");
	}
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
}

function onDragOver(event: DragEvent) {
	if (!event.dataTransfer?.types.includes("Files")) return;
	event.preventDefault();
	dropping.value = true;
}

function onDragLeave(event: DragEvent) {
	// It also fires between two elements inside the page.
	const page = event.currentTarget as HTMLElement;
	if (!page.contains(event.relatedTarget as Node | null)) dropping.value = false;
}

function onDrop(event: DragEvent) {
	if (!event.dataTransfer?.files.length) return;
	event.preventDefault();
	dropping.value = false;
	attachImages([...event.dataTransfer.files]);
}

function removeAttachment(id: string) {
	attachments.value = attachments.value.filter((attachment) => attachment.id !== id);
}

function send() {
	if (!canSend.value || !combo.value) return;
	let current = session.value;
	if (!current) {
		current = newSession(combo.value.name);
		sessions.value = [current, ...sessions.value];
		activeSessionId.value = current.id;
	}
	const question: ChatMessage = {
		id: createId(),
		role: "user",
		content: draft.value.trim(),
		attachments: attachments.value,
		createdAt: new Date().toISOString(),
	};
	draft.value = "";
	attachments.value = [];
	ask(current, [...current.messages, question]);
}

/** Ask the last question again. The new reply replaces the old one. */
function askLastAgain(text?: string) {
	if (isSending.value || !combo.value || !session.value) return;
	ask(session.value, askAgain(session.value.messages, text));
}

async function ask({ id: sessionId }: ChatSession, history: ChatMessage[]) {
	if (!combo.value) return;
	const target = combo.value.name;
	const createdAt = new Date().toISOString();
	const answer: ChatMessage = {
		id: createId(),
		role: "assistant",
		content: "",
		createdAt,
		status: "streaming",
	};
	updateSession(sessionId, (item) => ({
		...comboFields(target),
		title: titleFor(item, history.at(-1)?.content ?? ""),
		updatedAt: createdAt,
		messages: [...history, answer],
	}));
	streamingText.value = "";
	streamingSteps.value = [];
	streamingMessageId.value = answer.id;
	nextTick(scrollToEnd);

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
		const text = received.trim();
		const steps = streamingSteps.value.filter(({ status }) => status !== "running");
		const note = failure || (text ? "" : controller.signal.aborted ? "Stopped." : "The model sent no text.");
		updateSession(sessionId, (item) => ({
			updatedAt: new Date().toISOString(),
			messages: item.messages.map((message) =>
				message.id === answer.id
					? {
							...message,
							content: text,
							status: note ? "error" : "done",
							...(note ? { note } : {}),
							...(steps.length ? { steps } : {}),
						}
					: message,
			),
		}));
		streamingMessageId.value = "";
	};

	try {
		await streamReply({
			combo: target,
			history,
			web: webOn.value ? web.value : null,
			apiKey: await loadUsableKey(),
			signal: controller.signal,
			onText(part) {
				received += part;
				frame ??= requestAnimationFrame(() => {
					streamingText.value = received;
					frame = undefined;
				});
			},
			onStep(step) {
				const steps = streamingSteps.value;
				streamingSteps.value = steps.some(({ id }) => id === step.id)
					? steps.map((item) => (item.id === step.id ? step : item))
					: [...steps, step];
			},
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

onBeforeUnmount(() => {
	reply?.abort();
	finishReply?.();
});
</script>

<template>
  <section
    aria-label="Chat"
    class="relative flex min-h-0 flex-1 text-text-main"
    @dragover="onDragOver"
    @dragleave="onDragLeave"
    @drop="onDrop"
  >
    <ChatHistory
      v-model:open="historyOpen"
      :sessions="recentSessions"
      :active-id="activeSessionId"
      :replying-id="replyingId"
      @select="openChat"
      @create="openChat('')"
      @remove="deleteChat"
    />

    <div class="flex min-h-0 min-w-0 flex-1 flex-col">
      <div class="flex shrink-0 items-center gap-1 border-b border-border-subtle px-2 py-1 xl:hidden">
        <button
          type="button"
          aria-haspopup="dialog"
          class="flex h-10 shrink-0 items-center gap-2 rounded-lg px-2.5 text-sm font-medium hover:bg-surface-2"
          @click="historyOpen = true"
        >
          <AppIcon name="restore" class="text-[18px] text-text-muted" />
          Chats
        </button>
        <p class="min-w-0 flex-1 truncate px-2 text-center text-sm text-text-muted">{{ session?.title }}</p>
        <button
          type="button"
          class="flex h-10 shrink-0 items-center gap-2 rounded-lg px-2.5 text-sm font-medium hover:bg-surface-2 disabled:opacity-50"
          :disabled="!session"
          @click="openChat('')"
        >
          <AppIcon name="add" class="text-[18px] text-text-muted" />
          New
        </button>
      </div>

      <!-- The message box is inside the scrolling area, so it lines up with the
           messages whether or not the scrollbar takes space. `relative` keeps the
           hidden status texts of the messages in here. -->
      <div ref="log" data-chat-area class="relative flex min-h-0 flex-1 flex-col overflow-x-hidden overflow-y-auto scroll-pb-40" @scroll.passive="onScroll">
        <div ref="thread" class="mx-auto flex w-full max-w-3xl flex-1 flex-col px-3 pt-6 pb-8 sm:px-6">
          <div v-if="loadError" role="alert" class="mb-6 flex items-start gap-3 rounded-lg border border-border bg-surface px-4 py-3 text-sm">
            <AppIcon name="error" class="mt-0.5 text-[16px] text-danger" />
            <p class="min-w-0 flex-1 wrap-anywhere">{{ loadError }}</p>
            <Button variant="outline" size="sm" @click="load">Retry</Button>
          </div>

          <div v-if="messages.length" class="flex flex-col gap-6">
            <ChatMessageItem
              v-for="message in messages"
              :key="message.id"
              :message="message"
              :live="liveReply(message)"
              :can-redo="canRedo(message)"
              @retry="askLastAgain()"
              @edit="askLastAgain"
            />
          </div>

          <div v-else-if="combo" class="my-auto">
            <h2 class="text-xl font-semibold wrap-anywhere sm:text-2xl">New chat with {{ combo.name }}</h2>
            <p class="mt-4 text-sm text-text-muted">{{ combo.models.length === 1 ? "Model" : "Models" }} in this combo</p>
            <ul class="mt-1.5 max-h-48 space-y-1 overflow-y-auto font-mono text-sm wrap-anywhere">
              <li v-for="model in combo.models" :key="model">{{ model }}</li>
            </ul>
            <p v-if="webSummary" class="mt-4 text-sm wrap-anywhere text-text-muted">{{ webSummary }}</p>
          </div>

          <div v-else-if="!loading && !loadError" class="my-auto">
            <h2 class="text-xl font-semibold sm:text-2xl">No combo can answer a chat yet</h2>
            <p class="mt-2 text-sm leading-6 text-text-muted">
              A combo is a list of models behind one name.
              <RouterLink to="/dashboard/combos" class="text-primary underline">Create a combo</RouterLink>
              and come back here to talk to it.
            </p>
          </div>
        </div>

        <div ref="dock" class="sticky bottom-0 z-10 bg-bg">
          <div class="relative mx-auto w-full max-w-3xl px-3 pt-2 pb-3 sm:px-6 sm:pb-5">
            <button
              v-if="!following && messages.length"
              type="button"
              class="absolute bottom-full left-1/2 mb-3 flex h-9 -translate-x-1/2 items-center gap-1.5 rounded-lg border border-border bg-surface px-3 text-xs font-medium shadow-elev hover:bg-surface-2"
              @click="scrollToEnd"
            >
              <AppIcon name="arrow_downward" class="text-[14px]" />
              Latest message
            </button>
            <ChatComposer
              ref="composer"
              v-model:draft="draft"
              v-model:web-on="webOn"
              :combos="chatCombos"
              :combo="combo?.name ?? ''"
              :loading="loading"
              :web-choices="webChoices"
              :has-web="hasWeb"
              :starts-new-chat="comboIsFixed && chatCombos.length > 1"
              :attachments="attachments"
              :can-send="canSend"
              :sending="isSending"
              @send="send"
              @stop="stop"
              @select-combo="selectCombo"
              @attach="attachImages"
              @detach="removeAttachment"
            />
          </div>
        </div>
      </div>
    </div>

    <div
      v-if="dropping"
      class="pointer-events-none absolute inset-2 z-30 grid place-items-center rounded-xl border-2 border-dashed border-primary bg-bg/90 text-base font-medium"
    >
      Drop images to attach them
    </div>
  </section>
</template>
