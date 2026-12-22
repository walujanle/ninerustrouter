<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { getModelKind, useModels } from "@/constants/models";
import {
	isAnthropicCompatibleProvider,
	isOpenAICompatibleProvider,
} from "@/constants/providers";
import { readChatStream } from "@/utils/chatStream";

const STORAGE_KEYS = {
	sessions: "basic-chat.sessions",
	activeSessionId: "basic-chat.activeSessionId",
	activeProviderId: "basic-chat.activeProviderId",
	draft: "basic-chat.draft",
};

interface ChatAttachment {
	id: string;
	name: string;
	type: string;
	size?: number;
	dataUrl: string;
}

interface ChatMessage {
	id: string;
	role: string;
	content: unknown;
	attachments?: ChatAttachment[];
	createdAt: string;
	status?: string;
}

interface ChatSession {
	id: string;
	title: string;
	providerId: string;
	providerName: string;
	modelId: string;
	modelName: string;
	createdAt: string;
	updatedAt: string;
	messages: ChatMessage[];
}

interface ChatModel {
	id: string;
	requestModel: string;
	name: string;
	providerId: string;
	providerName: string;
	source: string;
}

interface ProviderGroup {
	providerId: string;
	providerName: string;
	providerType: string;
	connections: Record<string, any>[];
	models: ChatModel[];
}

function createId(): string {
	if (globalThis.crypto?.randomUUID) return globalThis.crypto.randomUUID();
	return `chat_${Date.now()}_${Math.random().toString(16).slice(2)}`;
}

function safeParse<T>(value: string | null, fallback: T): T {
	try {
		return JSON.parse(value as string) as T;
	} catch {
		return fallback;
	}
}

function textValue(value: unknown): string {
	if (typeof value === "string") return value;
	if (value == null) return "";
	if (Array.isArray(value)) return value.map(textValue).filter(Boolean).join(" ");
	if (typeof value === "object") {
		const record = value as Record<string, unknown>;
		if (typeof record.message === "string") return record.message;
		if (typeof record.error === "string") return record.error;
		try {
			return JSON.stringify(value);
		} catch {
			return String(value);
		}
	}
	return String(value);
}

function humanize(value: string | null | undefined = ""): string {
	return (
		String(value)
			.replace(/[-_]/g, " ")
			.replace(/\b\w/g, (char) => char.toUpperCase())
			.trim() || "Unknown"
	);
}

function formatRelativeTime(value?: string | null): string {
	if (!value) return "Now";
	const time = new Date(value).getTime();
	if (Number.isNaN(time)) return "Now";
	const diffMinutes = Math.max(1, Math.round((Date.now() - time) / 60000));
	if (diffMinutes < 60) return `${diffMinutes}m`;
	const diffHours = Math.round(diffMinutes / 60);
	if (diffHours < 24) return `${diffHours}h`;
	return `${Math.round(diffHours / 24)}d`;
}

function makeSessionTitle(text: unknown = ""): string {
	const normalized = textValue(text).replace(/\s+/g, " ").trim();
	if (!normalized) return "New chat";
	return normalized.length > 52 ? `${normalized.slice(0, 52).trimEnd()}…` : normalized;
}

function buildUserContent(
	message: ChatMessage,
): string | Array<Record<string, unknown>> {
	const text = textValue(message.content).trim();
	const attachments = Array.isArray(message.attachments) ? message.attachments : [];

	if (attachments.length === 0) return text;

	const content: Array<Record<string, unknown>> = [];
	if (text) content.push({ type: "text", text });

	for (const attachment of attachments) {
		if (attachment?.dataUrl) {
			content.push({ type: "image_url", image_url: { url: attachment.dataUrl } });
		}
	}

	return content.length > 0 ? content : text;
}

function readAssistantText(chunk: unknown): string {
	if (!chunk || typeof chunk !== "object") return "";
	const record = chunk as Record<string, any>;
	const choice = record.choices?.[0];
	const delta = choice?.delta || {};
	const pieces = [delta.content, choice?.message?.content, record.output_text, record.text]
		.map(textValue)
		.filter(Boolean);
	return pieces[0] || "";
}

async function fileToDataUrl(file: File): Promise<string> {
	return await new Promise((resolve, reject) => {
		const reader = new FileReader();
		reader.onload = () => resolve(String(reader.result || ""));
		reader.onerror = () => reject(reader.error || new Error("Failed to read file"));
		reader.readAsDataURL(file);
	});
}

function getProviderLabel(connection: Record<string, any> | null | undefined): string {
	return connection?.name || humanize(connection?.provider || connection?.id || "provider");
}

function isChatModel(model: unknown): boolean {
	const kind = typeof model === "object" ? getModelKind(model as Record<string, any>) : null;
	return !kind || kind === "llm" || kind === "imageToText";
}

function normalizeStaticModel(
	model: Record<string, any>,
	connection: Record<string, any>,
): ChatModel | null {
	if (!model?.id) return null;
	return {
		id: `${connection.provider}/${model.id}`,
		requestModel: `${connection.provider}/${model.id}`,
		name: model.name || model.id,
		providerId: connection.provider,
		providerName: getProviderLabel(connection),
		source: "static",
	};
}

function normalizeLiveModel(model: unknown, connection: Record<string, any>): ChatModel | null {
	const rawId =
		typeof model === "string"
			? model
			: (model as Record<string, any>)?.id ||
				(model as Record<string, any>)?.name ||
				(model as Record<string, any>)?.model ||
				"";
	if (!rawId) return null;

	const displayName =
		typeof model === "string"
			? model
			: (model as Record<string, any>)?.name ||
				(model as Record<string, any>)?.displayName ||
				rawId;

	let requestModel = rawId;
	const isCompatible =
		isOpenAICompatibleProvider(connection.provider) ||
		isAnthropicCompatibleProvider(connection.provider);
	const prefixed = isCompatible ? rawId.includes("/") : rawId.startsWith(`${connection.provider}/`);
	if (!prefixed) {
		requestModel = `${connection.provider}/${rawId}`;
	}

	return {
		id: requestModel,
		requestModel,
		name: displayName,
		providerId: connection.provider,
		providerName: getProviderLabel(connection),
		source: "live",
	};
}

function parseProviderModelsPayload(data: Record<string, any>): unknown[] {
	if (Array.isArray(data?.models)) return data.models;
	if (Array.isArray(data?.data)) return data.data;
	if (Array.isArray(data?.results)) return data.results;
	if (Array.isArray(data)) return data;
	return [];
}

function dedupeModels(models: ChatModel[]): ChatModel[] {
	const map = new Map<string, ChatModel>();
	for (const model of models) {
		if (!model?.id) continue;
		if (!map.has(model.id)) map.set(model.id, model);
	}
	return Array.from(map.values());
}

function readStoredSessions(): ChatSession[] {
	if (typeof window === "undefined") return [];
	try {
		const saved = safeParse<unknown>(globalThis.localStorage.getItem(STORAGE_KEYS.sessions), []);
		return Array.isArray(saved)
			? (saved as ChatSession[]).map((session) => ({
					...session,
					messages: Array.isArray(session.messages) ? session.messages : [],
				}))
			: [];
	} catch {
		return [];
	}
}

function readStoredValue(key: string): string {
	if (typeof window === "undefined") return "";
	try {
		return window.localStorage.getItem(key) ?? "";
	} catch {
		return "";
	}
}

const { getModelsByProviderId } = useModels();

const providerGroups = ref<ProviderGroup[]>([]);
const loadingData = ref(true);
const loadError = ref("");
const sessions = shallowRef<ChatSession[]>(readStoredSessions());
const activeSessionId = ref(readStoredValue(STORAGE_KEYS.activeSessionId));
const activeProviderId = ref(readStoredValue(STORAGE_KEYS.activeProviderId));
const activeModelId = ref("");
const draft = ref(readStoredValue(STORAGE_KEYS.draft));
const attachments = ref<ChatAttachment[]>([]);
const isSending = ref(false);
const streamingMessageId = ref("");
const streamingText = ref("");
const isHydrated = ref(false);
const modelMenuOpen = ref(false);
const historyOpen = ref(false);
const fileInputRef = ref<HTMLInputElement | null>(null);
let abortController: AbortController | null = null;
let initialized = false;
const modelLoad = new AbortController();
let finishReply: (() => void) | undefined;

const modelIndex = computed(() => {
	const map = new Map<string, ChatModel>();
	for (const group of providerGroups.value) {
		for (const model of group.models) {
			map.set(model.id, {
				...model,
				providerId: group.providerId,
				providerName: group.providerName,
			});
		}
	}
	return map;
});

const activeProviderGroup = computed<ProviderGroup | null>(() => {
	return (
		providerGroups.value.find((group) => group.providerId === activeProviderId.value) ||
		providerGroups.value[0] ||
		null
	);
});

const activeModel = computed<ChatModel | null>(() => {
	if (activeModelId.value && modelIndex.value.has(activeModelId.value)) {
		return modelIndex.value.get(activeModelId.value) ?? null;
	}
	if (activeSessionId.value) {
		const session = sessions.value.find((item) => item.id === activeSessionId.value);
		if (session?.modelId && modelIndex.value.has(session.modelId)) {
			return modelIndex.value.get(session.modelId) ?? null;
		}
	}
	return activeProviderGroup.value?.models?.[0] || null;
});

const currentSession = computed(
	() => sessions.value.find((session) => session.id === activeSessionId.value) || null,
);
const currentMessages = computed(() => currentSession.value?.messages || []);
const sessionItems = computed(() =>
	[...sessions.value].sort(
		(a, b) => new Date(b.updatedAt).getTime() - new Date(a.updatedAt).getTime(),
	),
);
const canSend = computed(
	() =>
		!isSending.value &&
		!!activeModel.value &&
		(draft.value.trim().length > 0 || attachments.value.length > 0),
);

const modelLabel = computed(() => (activeModel.value ? `${activeModel.value.name}` : "Select model"));
const modelSubLabel = computed(() =>
	activeModel.value ? activeModel.value.requestModel : "Choose from connected providers",
);

function isStreamingMessage(message: ChatMessage): boolean {
	return (
		message.role === "assistant" &&
		message.id === streamingMessageId.value &&
		message.status === "streaming"
	);
}

function messageContent(message: ChatMessage): string {
	return isStreamingMessage(message) ? streamingText.value : textValue(message.content);
}

function latestMessagePreview(session: ChatSession): string {
	const latest =
		[...(session.messages || [])].reverse().find((message) => message.role === "user") ||
		session.messages?.[0];
	return textValue(latest?.content) || "Empty chat";
}

async function loadData() {
	loadingData.value = true;
	loadError.value = "";

	try {
		const providersRes = await fetch("/api/providers?include=models", { cache: "no-store", signal: modelLoad.signal });
		const providersData = (await providersRes.json().catch(() => ({}))) as Record<string, any>;
		const connections = Array.isArray(providersData.connections)
			? providersData.connections.filter(
					(connection: Record<string, any>) => connection?.isActive !== false,
				)
			: [];

		if (connections.length === 0) {
			if (!modelLoad.signal.aborted) {
				providerGroups.value = [];
				loadError.value = "No providers connected yet.";
			}
			return;
		}

		const providerMap = new Map<string, ProviderGroup>();

		for (const connection of connections) {
			const providerId = connection.provider || connection.id;
			const providerName = getProviderLabel(connection);
			const providerType = isOpenAICompatibleProvider(providerId)
				? "openai-compatible"
				: isAnthropicCompatibleProvider(providerId)
					? "anthropic-compatible"
					: providerId;

			if (!providerMap.has(providerId)) {
				providerMap.set(providerId, {
					providerId,
					providerName,
					providerType,
					connections: [],
					models: [],
				});
			}

			const group = providerMap.get(providerId) as ProviderGroup;
			group.providerName = group.providerName || providerName;
			group.providerType = group.providerType || providerType;
			group.connections.push(connection);

			if (group.connections.length > 1) continue;
			const saved = providersData.liveModels?.[providerId] as unknown[] | undefined;
			const listed = saved?.length
				? saved.filter(isChatModel).map((model) => normalizeLiveModel(model, connection))
				: getModelsByProviderId(providerId)
						.filter(isChatModel)
						.map((model) => normalizeStaticModel(model, connection));
			group.models = listed.filter(Boolean) as ChatModel[];
		}

		// Compatible nodes have no saved list. One of a node's accounts answers for it.
		const nodeConnections = Array.from(providerMap.values())
			.filter(
				({ providerId }) =>
					isOpenAICompatibleProvider(providerId) || isAnthropicCompatibleProvider(providerId),
			)
			.map((group) => group.connections[0]);

		const liveResults = await Promise.all(
			nodeConnections.map(async (connection: Record<string, any>) => {
				try {
					const response = await fetch(`/api/providers/${connection.id}/models`, {
						cache: "no-store",
						signal: modelLoad.signal,
					});
					const data = (await response.json().catch(() => ({}))) as Record<string, any>;
					if (!response.ok) return { connection, models: [] as ChatModel[] };
					const models = parseProviderModelsPayload(data)
						.filter(isChatModel)
						.map((model) => normalizeLiveModel(model, connection))
						.filter(Boolean) as ChatModel[];
					return { connection, models };
				} catch {
					return { connection, models: [] as ChatModel[] };
				}
			}),
		);

		for (const result of liveResults) {
			const providerId = result.connection.provider || result.connection.id;
			const group = providerMap.get(providerId);
			if (!group) continue;
			group.models.push(...result.models);
		}

		const normalized = Array.from(providerMap.values())
			.map((group) => ({
				...group,
				models: dedupeModels(group.models).sort((a, b) => a.name.localeCompare(b.name)),
			}))
			.filter((group) => group.models.length > 0)
			.sort((a, b) => a.providerName.localeCompare(b.providerName));

		if (!modelLoad.signal.aborted) {
			providerGroups.value = normalized;
			if (normalized.length === 0) {
				loadError.value = "Providers connected but no models available.";
			}
		}
	} catch (error) {
		if (!modelLoad.signal.aborted) {
			loadError.value = textValue((error as Error)?.message) || "Failed to load providers/models.";
			providerGroups.value = [];
		}
	} finally {
		if (!modelLoad.signal.aborted) loadingData.value = false;
	}
}

onMounted(() => {
	isHydrated.value = true;
	loadData();
});

onBeforeUnmount(() => {
	modelLoad.abort();
	abortController?.abort();
	finishReply?.();
});

// Keep draft changes from serializing the entire chat history on each keystroke.
function persist(key: string, value: string) {
	if (!isHydrated.value) return;
	try {
		globalThis.localStorage.setItem(key, value);
	} catch {
		// Storage may be unavailable or full.
	}
}

watch(sessions, (value) => persist(STORAGE_KEYS.sessions, JSON.stringify(value)), { flush: "sync" });
watch(activeSessionId, (value) => persist(STORAGE_KEYS.activeSessionId, value));
watch(activeProviderId, (value) => persist(STORAGE_KEYS.activeProviderId, value));
watch(draft, (value) => persist(STORAGE_KEYS.draft, value));

watch(
	[
		isHydrated,
		loadingData,
		providerGroups,
		modelIndex,
		sessions,
		activeSessionId,
		activeProviderId,
		activeModelId,
	],
	() => {
		if (!isHydrated.value || loadingData.value || initialized) return;
		if (providerGroups.value.length === 0) return;

		const savedProvider =
			providerGroups.value.find((group) => group.providerId === activeProviderId.value) ||
			providerGroups.value[0];
		const savedModel =
			activeModelId.value && modelIndex.value.has(activeModelId.value)
				? (modelIndex.value.get(activeModelId.value) as ChatModel)
				: savedProvider.models[0];

		if (sessions.value.length > 0) {
			const session =
				sessions.value.find((item) => item.id === activeSessionId.value) || sessions.value[0];
			const sessionModel =
				session?.modelId && modelIndex.value.has(session.modelId)
					? (modelIndex.value.get(session.modelId) as ChatModel)
					: savedModel;
			initialized = true;
			activeSessionId.value = session.id;
			activeProviderId.value = sessionModel?.providerId || savedProvider.providerId;
			activeModelId.value = sessionModel?.id || savedModel.id;
			return;
		}

		const session: ChatSession = {
			id: createId(),
			title: "New chat",
			providerId: savedProvider.providerId,
			providerName: savedProvider.providerName,
			modelId: savedModel.id,
			modelName: savedModel.name,
			createdAt: new Date().toISOString(),
			updatedAt: new Date().toISOString(),
			messages: [],
		};

		initialized = true;
		sessions.value = [session];
		activeSessionId.value = session.id;
		activeProviderId.value = savedProvider.providerId;
		activeModelId.value = savedModel.id;
	},
);

function ensureSessionForModel(model: ChatModel | null): ChatSession | null {
	if (!model) return null;
	return {
		id: createId(),
		title: "New chat",
		providerId: model.providerId,
		providerName: model.providerName,
		modelId: model.id,
		modelName: model.name,
		createdAt: new Date().toISOString(),
		updatedAt: new Date().toISOString(),
		messages: [],
	};
}

function handleSelectSession(sessionId: string) {
	const session = sessions.value.find((item) => item.id === sessionId);
	if (!session) return;
	activeSessionId.value = sessionId;
	activeProviderId.value = session.providerId || activeProviderId.value;
	activeModelId.value = session.modelId || activeModelId.value;
	historyOpen.value = false;
}

function handleDeleteCurrentChat() {
	if (!activeSessionId.value) return;
	const nextSessions = sessions.value.filter((session) => session.id !== activeSessionId.value);
	const fallback = nextSessions[0] || null;
	sessions.value = nextSessions;
	if (fallback) {
		activeSessionId.value = fallback.id;
		activeProviderId.value = fallback.providerId;
		activeModelId.value = fallback.modelId;
	} else {
		activeSessionId.value = "";
		activeProviderId.value = "";
		activeModelId.value = "";
	}
}

function handleSelectModel(modelId: string) {
	const model = modelIndex.value.get(modelId);
	if (!model) return;

	const current = sessions.value.find((session) => session.id === activeSessionId.value);
	if (current && current.messages.length > 0) {
		const session = ensureSessionForModel(model);
		if (!session) return;
		sessions.value = [session, ...sessions.value];
		activeSessionId.value = session.id;
	} else if (current) {
		sessions.value = sessions.value.map((item) =>
			item.id === current.id
				? {
						...item,
						providerId: model.providerId,
						providerName: model.providerName,
						modelId: model.id,
						modelName: model.name,
					}
				: item,
		);
		activeSessionId.value = current.id;
	} else {
		const session = ensureSessionForModel(model);
		if (!session) return;
		sessions.value = [session, ...sessions.value];
		activeSessionId.value = session.id;
	}

	activeProviderId.value = model.providerId;
	activeModelId.value = model.id;
	modelMenuOpen.value = false;
}

async function handleAttachFiles(event: Event) {
	const input = event.target as HTMLInputElement;
	const files = Array.from(input.files || []);
	if (files.length === 0) return;

	const images = files.filter((file) => file.type.startsWith("image/"));
	if (images.length === 0) {
		input.value = "";
		return;
	}

	const converted = await Promise.all(
		images.map(async (file) => ({
			id: createId(),
			name: file.name,
			type: file.type,
			size: file.size,
			dataUrl: await fileToDataUrl(file),
		})),
	);

	attachments.value = [...attachments.value, ...converted];
	input.value = "";
}

function removeAttachment(attachmentId: string) {
	attachments.value = attachments.value.filter(
		(attachment) => attachment.id !== attachmentId,
	);
}

function handleStop() {
	abortController?.abort();
}

async function sendMessage() {
	if (isSending.value) return;
	const model = activeModel.value || activeProviderGroup.value?.models?.[0] || null;
	if (!model) return;

	const userText = draft.value.trim();
	if (!userText && attachments.value.length === 0) return;

	let sessionId = activeSessionId.value;
	let session = sessions.value.find((item) => item.id === sessionId);
	if (!session) {
		const created = ensureSessionForModel(model);
		if (!created) return;
		sessionId = created.id;
		sessions.value = [created, ...sessions.value];
		activeSessionId.value = sessionId;
		session = created;
	}

	const userMessage: ChatMessage = {
		id: createId(),
		role: "user",
		content: userText,
		attachments: attachments.value.map((attachment) => ({
			id: attachment.id,
			name: attachment.name,
			type: attachment.type,
			dataUrl: attachment.dataUrl,
		})),
		createdAt: new Date().toISOString(),
	};

	const assistantMessageId = createId();
	const assistantMessage: ChatMessage = {
		id: assistantMessageId,
		role: "assistant",
		content: "",
		createdAt: new Date().toISOString(),
		status: "streaming",
	};

	const nextMessages = [...(session.messages || []), userMessage, assistantMessage];
	sessions.value = sessions.value.map((item) =>
		item.id === sessionId
			? {
					...item,
					providerId: model.providerId,
					providerName: model.providerName,
					modelId: model.id,
					modelName: model.name,
					messages: nextMessages,
					updatedAt: new Date().toISOString(),
					title: item.title === "New chat" ? makeSessionTitle(userText) : item.title,
				}
			: item,
	);
	draft.value = "";
	attachments.value = [];
	isSending.value = true;
	streamingMessageId.value = assistantMessageId;
	streamingText.value = "";
	abortController = new AbortController();
	const { signal } = abortController;
	let reply = "";
	let failure = "";
	let frame: number | undefined;

	// Stream into the visible message. Persist one final snapshot on completion, stop or exit.
	finishReply = () => {
		finishReply = undefined;
		if (frame !== undefined) cancelAnimationFrame(frame);
		const content = reply || failure || (signal.aborted ? "Stopped" : "");
		const status = failure ? "error" : "done";
		sessions.value = sessions.value.map((item) => item.id !== sessionId ? item : {
			...item,
			updatedAt: new Date().toISOString(),
			messages: item.messages.map((message) =>
				message.id === assistantMessageId ? { ...message, content, status } : message,
			),
		});
	};

	const requestMessages = nextMessages
		.filter((message) => !(message.role === "assistant" && message.id === assistantMessageId))
		.map((message) => ({
			role: message.role,
			content: message.role === "user" ? buildUserContent(message) : message.content,
		}));

	try {
		const response = await fetch("/api/v1/chat/completions", {
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				Accept: "text/event-stream",
			},
			body: JSON.stringify({
				model: model.requestModel || model.id,
				messages: requestMessages,
				stream: true,
			}),
			signal,
		});

		if (!response.ok) {
			const errorData = (await response.json().catch(() => ({}))) as Record<string, any>;
			throw new Error(
				textValue(errorData.error || errorData.message || `Request failed (${response.status})`),
			);
		}

		if (response.headers.get("content-type")?.includes("application/json")) {
			reply = readAssistantText(await response.json());
		} else if (response.body) {
			await readChatStream(response.body, (chunk) => {
				const text = readAssistantText(chunk);
				if (!text || signal.aborted) return;
				reply += text;
				if (frame !== undefined) return;
				frame = requestAnimationFrame(() => {
					streamingText.value = reply;
					frame = undefined;
				});
			});
		}
	} catch (error) {
		if (!signal.aborted) {
			loadError.value = textValue((error as Error)?.message || error) || "Failed to send message.";
			failure = `Error: ${loadError.value}`;
		}
	} finally {
		finishReply?.();
		isSending.value = false;
		streamingMessageId.value = "";
		streamingText.value = "";
		abortController = null;
	}
}

function onDraftInput(event: Event) {
	draft.value = (event.target as HTMLTextAreaElement).value;
}

function handleKeyDown(event: KeyboardEvent) {
	if (!event.isComposing && event.key === "Enter" && !event.shiftKey) {
		event.preventDefault();
		if (canSend.value) sendMessage();
	}
}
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
            <span class="block truncate text-sm font-semibold">{{ modelLabel }}</span>
            <span class="hidden truncate text-xs text-text-muted sm:block">{{ modelSubLabel }}</span>
          </span>
          <AppIcon name="expand_more" class="text-lg text-text-muted" />
        </button>
        <Button variant="outline" aria-haspopup="dialog" @click="historyOpen = true">History</Button>
        <button
          type="button"
          aria-label="Clear current chat"
          title="Clear current chat"
          class="grid size-10 shrink-0 place-items-center rounded-lg text-text-muted hover:bg-surface-2 disabled:opacity-50"
          :disabled="!activeSessionId || !sessions.length || isSending"
          @click="handleDeleteCurrentChat"
        >
          <AppIcon name="delete" class="text-lg" />
        </button>
      </div>

      <Modal :is-open="modelMenuOpen" title="Choose a model" size="xl" @close="modelMenuOpen = false">
        <p v-if="!providerGroups.length" class="text-sm text-text-muted">{{ loadingData ? "Loading models…" : "No connected models." }}</p>
        <div
          v-for="group in providerGroups"
          :key="group.providerId"
          class="mb-2 rounded-lg border border-border bg-bg p-2"
        >
          <div class="flex items-center justify-between px-2 py-2">
            <p class="text-sm font-semibold text-text-main">{{ group.providerName }}</p>
            <Badge size="sm" variant="default">{{ group.models.length }}</Badge>
          </div>
          <div class="grid gap-2 sm:grid-cols-2">
            <button
              v-for="model in group.models"
              :key="model.id"
              type="button"
              :class="`rounded-lg border px-3 py-3 text-left transition ${model.id === activeModelId ? 'border-primary bg-primary/10' : 'border-border bg-surface hover:bg-surface-2'}`"
              @click="handleSelectModel(model.id)"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0">
                  <p class="truncate text-sm font-medium text-text-main">{{ model.name }}</p>
                  <p class="truncate text-[11px] text-text-muted">{{ model.requestModel }}</p>
                </div>
                <AppIcon
                  v-if="model.id === activeModelId"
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
            v-if="sessionItems.length === 0"
            class="rounded-lg border border-dashed border-border bg-surface p-4 text-sm text-text-muted"
          >
            No conversations yet.
          </div>
          <template v-else>
            <button
              v-for="session in sessionItems"
              :key="session.id"
              type="button"
              :class="`w-full rounded-lg border px-3 py-3 text-left transition ${session.id === activeSessionId ? 'border-primary bg-primary/10' : 'border-border bg-surface hover:bg-surface-2'}`"
              @click="handleSelectSession(session.id)"
            >
              <div class="flex items-start justify-between gap-3">
                <div class="min-w-0 flex-1">
                  <p class="truncate text-sm font-medium text-text-main">{{ session.title }}</p>
                  <p class="mt-1 truncate text-xs text-text-muted">{{ latestMessagePreview(session) }}</p>
                </div>
                <span class="text-[10px] text-text-muted shrink-0">{{ formatRelativeTime(session.updatedAt) }}</span>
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
        <div class="flex-1 overflow-y-auto py-4">
          <div
            v-if="currentMessages.length === 0"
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
              v-for="message in currentMessages"
              :key="message.id"
              :class="`flex w-full ${message.role === 'user' ? 'justify-end' : 'justify-start'} mb-6`"
            >
              <div
                :class="`max-w-[min(88%,42rem)] ${message.role === 'user' ? 'rounded-xl bg-surface-3 px-5 py-3.5 text-text-main' : 'text-text-main'}`"
              >
                <div class="mb-1 flex items-center justify-between gap-3">
                  <span class="text-xs font-semibold">{{ message.role === "user" ? "You" : activeModel?.name || "Assistant" }}</span>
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
                  {{ messageContent(message) }}
                  <span v-if="isStreamingMessage(message) && !streamingText" class="inline-block animate-pulse">▋</span>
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
                aria-label="Remove attachment"
                @click="removeAttachment(attachment.id)"
              >
                <AppIcon name="close" class="text-[18px]" />
              </button>
            </div>
          </div>

          <div class="mx-auto w-full max-w-3xl px-4 pb-2">
            <div class="rounded-xl border border-border bg-surface px-3 pt-3 pb-2 shadow-soft">
              <textarea
                :value="draft"
                aria-label="Message"
                placeholder="Message AI"
                :rows="1"
                class="w-full resize-none bg-transparent px-2 text-base leading-6 text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 placeholder:text-text-muted max-h-[25vh] overflow-y-auto"
                @input="onDraftInput"
                @keydown="handleKeyDown"
              />

              <div class="mt-2 flex items-center justify-between gap-3">
                <div class="flex min-w-0 items-center gap-2">
                  <button
                    type="button"
                    aria-label="Attach file"
                    :disabled="!activeModel || loadingData"
                    class="p-2 text-text-muted hover:text-text-main transition rounded-full hover:bg-surface"
                    @click="fileInputRef?.click()"
                  >
                    <AppIcon name="attach_file" class="text-[20px]" />
                  </button>
                  <input
                    ref="fileInputRef"
                    type="file"
                    accept="image/*"
                    multiple
                    class="hidden"
                    @change="handleAttachFiles"
                  />
                  <span class="text-xs font-medium text-text-muted truncate max-w-30">{{ activeModel ? activeModel.name : "No model" }}</span>
                </div>

                <div class="flex items-center gap-2">
                  <button
                    v-if="isSending"
                    type="button"
                    aria-label="Stop response"
                    class="p-2 text-text-main bg-surface-3 hover:bg-surface-2 transition rounded-full h-8 w-8 flex items-center justify-center"
                    @click="handleStop"
                  >
                    <AppIcon name="stop" class="text-[16px]" />
                  </button>
                  <button
                    type="button"
                    aria-label="Send message"
                    :disabled="!canSend"
                    :class="`h-8 w-8 rounded-full flex items-center justify-center transition ${canSend ? 'bg-brand-700 text-white hover:opacity-90' : 'bg-surface-3 text-text-muted cursor-not-allowed'}`"
                    @click="sendMessage"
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
