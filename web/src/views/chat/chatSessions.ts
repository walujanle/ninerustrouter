export interface ChatAttachment {
	id: string;
	name: string;
	type: string;
	dataUrl: string;
}

export interface ChatMessage {
	id: string;
	role: "user" | "assistant";
	content: string;
	attachments?: ChatAttachment[];
	createdAt: string;
	/** Absent in a user message. An `error` reply is never sent to a model. */
	status?: "streaming" | "done" | "error";
}

export interface ChatModel {
	/** What the request names, for example `openai/gpt-5`. */
	id: string;
	name: string;
	providerId: string;
	providerName: string;
}

export interface ChatSession {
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

const SESSIONS_KEY = "basic-chat.sessions";
const NEW_CHAT = "New chat";
const TITLE_LENGTH = 52;

export function createId(): string {
	// Browsers offer `randomUUID` only on HTTPS and localhost.
	return (
		globalThis.crypto?.randomUUID?.() ??
		`chat_${Date.now()}_${Math.random().toString(16).slice(2)}`
	);
}

/** The fields of a session that follow its model. */
export function modelFields(model: ChatModel) {
	return {
		providerId: model.providerId,
		providerName: model.providerName,
		modelId: model.id,
		modelName: model.name,
	};
}

export function newSession(model: ChatModel): ChatSession {
	const now = new Date().toISOString();
	return {
		id: createId(),
		title: NEW_CHAT,
		...modelFields(model),
		createdAt: now,
		updatedAt: now,
		messages: [],
	};
}

/** The first message names the chat. */
export function titleFor(session: ChatSession, text: string): string {
	const title = text.replace(/\s+/g, " ").trim();
	if (session.title !== NEW_CHAT || !title) return session.title;
	return title.length > TITLE_LENGTH
		? `${title.slice(0, TITLE_LENGTH).trimEnd()}…`
		: title;
}

export function readSessions(storage: Storage): ChatSession[] {
	try {
		const saved = JSON.parse(storage.getItem(SESSIONS_KEY) ?? "[]");
		if (!Array.isArray(saved)) return [];
		return saved.map((session) => ({
			...session,
			messages: Array.isArray(session.messages) ? session.messages : [],
		}));
	} catch {
		return [];
	}
}

/**
 * Save every chat. A browser allows about 5 MB and one photo can fill that, so
 * a history that does not fit is saved again without its images.
 */
export function saveSessions(storage: Storage, sessions: ChatSession[]) {
	const withoutImages = (key: string, value: unknown) =>
		key === "attachments" ? undefined : value;
	for (const replacer of [undefined, withoutImages]) {
		try {
			storage.setItem(SESSIONS_KEY, JSON.stringify(sessions, replacer));
			return;
		} catch {
			// Full, or blocked by the browser.
		}
	}
}

/** The history a model sees: no failed or empty replies. */
export function requestMessages(messages: ChatMessage[]) {
	return messages
		.filter(({ role, status, content }) =>
			role === "user" ? true : status !== "error" && content !== "",
		)
		.map(({ role, content, attachments }) => {
			if (!attachments?.length) return { role, content };
			return {
				role,
				content: [
					...(content ? [{ type: "text", text: content }] : []),
					...attachments.map(({ dataUrl }) => ({
						type: "image_url",
						image_url: { url: dataUrl },
					})),
				],
			};
		});
}

function textOf(content: unknown): string {
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return "";
	return content
		.map((part) => (typeof part === "string" ? part : (part?.text ?? "")))
		.join("");
}

/** The text in a stream chunk or a whole answer. Throws an error it carries. */
export function replyText(chunk: unknown): string {
	const { choices, error } = (chunk ?? {}) as {
		choices?: { delta?: any; message?: any }[];
		error?: { message?: string } | string;
	};
	if (error) {
		throw new Error(
			(typeof error === "string" ? error : error.message) ||
				"The provider reported an error.",
		);
	}
	const choice = choices?.[0];
	return textOf(choice?.delta?.content) || textOf(choice?.message?.content);
}
