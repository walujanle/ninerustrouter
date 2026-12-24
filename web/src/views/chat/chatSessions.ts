import type { WebSource, WebStep } from "./webTools.ts";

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
	/** Why the reply ended early. A chat saved before 0.1.24 has it in `content`. */
	note?: string;
	/** What the reply looked up on the web. */
	steps?: WebStep[];
}

export interface ChatSession {
	id: string;
	title: string;
	/** The combo that answers. A chat saved before 0.1.22 can name a model. */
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

/** The fields of a session that follow its combo. */
export function comboFields(combo: string) {
	return { modelId: combo, modelName: combo };
}

export function newSession(combo: string): ChatSession {
	const now = new Date().toISOString();
	return {
		id: createId(),
		title: NEW_CHAT,
		...comboFields(combo),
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

/** The messages up to the last question, to ask it again, perhaps reworded. */
export function askAgain(
	messages: ChatMessage[],
	text?: string,
): ChatMessage[] {
	const last = messages.map(({ role }) => role).lastIndexOf("user");
	return messages
		.slice(0, last + 1)
		.map((message, index) =>
			index === last && text !== undefined
				? { ...message, content: text }
				: message,
		);
}

/** The chats whose title or messages contain the text. */
export function findSessions(sessions: ChatSession[], text: string) {
	const wanted = text.trim().toLowerCase();
	if (!wanted) return sessions;
	return sessions.filter(({ title, messages }) =>
		[title, ...messages.map(({ content }) => content)].some((part) =>
			part.toLowerCase().includes(wanted),
		),
	);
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

const sourcesOf = ({ steps }: ChatMessage): WebSource[] =>
	steps?.flatMap(({ sources }) => sources) ?? [];

/** What the user wrote and the web returned, to check an address against. */
export function knownText(messages: ChatMessage[]): string[] {
	return messages.flatMap((message) => [
		...(message.role === "user" ? [message.content] : []),
		...sourcesOf(message).map(({ url }) => url),
	]);
}

/** A reply with its links, so a later question can refer to one of them. */
function withSources(message: ChatMessage): string {
	const links = new Map(
		sourcesOf(message).map(({ title, url }) => [url, title]),
	);
	if (links.size === 0) return message.content;
	const list = [...links].map(([url, title]) => `- ${title}: ${url}`);
	return `${message.content}\n\nSources:\n${list.join("\n")}`;
}

/** The history a model sees: no failed or empty replies. */
export function requestMessages(messages: ChatMessage[]) {
	return messages
		.filter(({ role, status, content }) =>
			role === "user" ? true : status !== "error" && content !== "",
		)
		.map((message) => {
			const { role, content, attachments } = message;
			if (!attachments?.length) return { role, content: withSources(message) };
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
