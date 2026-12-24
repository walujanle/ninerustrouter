import assert from "node:assert/strict";
import test from "node:test";

import {
	askAgain,
	type ChatMessage,
	findSessions,
	knownText,
	newSession,
	readSessions,
	replyText,
	requestMessages,
	saveSessions,
	titleFor,
} from "../src/views/chat/chatSessions.ts";

const createdAt = "2026-12-23T00:00:00.000Z";
const image = { id: "a", name: "a.png", type: "image/png", dataUrl: "data:x" };

function memory(limit: number) {
	const values = new Map<string, string>();
	return {
		getItem: (key: string) => values.get(key) ?? null,
		setItem(key: string, value: string) {
			if (value.length > limit) throw new Error("QuotaExceededError");
			values.set(key, value);
		},
	} as unknown as Storage;
}

test("a failed or empty reply is not sent back to the model", () => {
	const message = (part: Partial<ChatMessage>): ChatMessage => ({
		id: "1",
		role: "assistant",
		content: "",
		createdAt,
		...part,
	});
	assert.deepEqual(
		requestMessages([
			message({ role: "user", content: "hi" }),
			message({ content: "Error: 502", status: "error" }),
			message({ status: "streaming" }),
			message({ content: "hello", status: "done" }),
			message({ role: "user", content: "see", attachments: [image] }),
		]),
		[
			{ role: "user", content: "hi" },
			{ role: "assistant", content: "hello" },
			{
				role: "user",
				content: [
					{ type: "text", text: "see" },
					{ type: "image_url", image_url: { url: "data:x" } },
				],
			},
		],
	);
});

test("a reply is sent back with the links it used, each once", () => {
	const source = { title: "Vue 4", url: "https://vuejs.org/blog" };
	const step = { status: "done" as const, label: "", sources: [source] };
	const messages: ChatMessage[] = [
		{ id: "1", role: "user", content: "see example.com", createdAt },
		{
			id: "2",
			role: "assistant",
			content: "It is out.",
			createdAt,
			status: "done",
			steps: [
				{ ...step, id: "a" },
				{ ...step, id: "b" },
			],
		},
	];
	assert.equal(
		requestMessages(messages)[1].content,
		"It is out.\n\nSources:\n- Vue 4: https://vuejs.org/blog",
	);
	// What the model wrote does not make an address safe to open.
	assert.deepEqual(knownText(messages), [
		"see example.com",
		source.url,
		source.url,
	]);
});

test("a history too large for the browser keeps its text", () => {
	const session = newSession("daily");
	session.messages = [
		{
			id: "1",
			role: "user",
			content: "look",
			createdAt,
			attachments: [{ ...image, dataUrl: "x".repeat(5000) }],
		},
	];
	const storage = memory(1000);
	saveSessions(storage, [session]);
	const [saved] = readSessions(storage);
	assert.equal(saved.messages[0].content, "look");
	assert.equal(saved.messages[0].attachments, undefined);
});

test("an error inside a stream is thrown, text is returned", () => {
	assert.equal(replyText({ choices: [{ delta: { content: "a" } }] }), "a");
	assert.equal(replyText({ choices: [{ message: { content: "b" } }] }), "b");
	assert.equal(replyText({ choices: [], usage: {} }), "");
	assert.throws(
		() => replyText({ error: { message: "[502]: down" } }),
		/\[502\]: down/,
	);
});

test("only the first message names a chat", () => {
	const session = newSession("daily");
	assert.equal(titleFor(session, "  one\n two "), "one two");
	assert.equal(titleFor({ ...session, title: "kept" }, "other"), "kept");
	assert.equal(titleFor(session, "x".repeat(60)).length, 53);
});

test("asking again drops the last reply and can reword the question", () => {
	const messages: ChatMessage[] = [
		{ id: "1", role: "user", content: "one", createdAt },
		{ id: "2", role: "assistant", content: "1", createdAt, status: "done" },
		{ id: "3", role: "user", content: "two", createdAt, attachments: [image] },
		{ id: "4", role: "assistant", content: "", createdAt, status: "error" },
	];
	assert.deepEqual(askAgain(messages), messages.slice(0, 3));
	assert.deepEqual(askAgain(messages, "2?"), [
		...messages.slice(0, 2),
		{ ...messages[2], content: "2?" },
	]);
	assert.equal(messages[2].content, "two");
	assert.deepEqual(askAgain([]), []);
});

test("a search looks in titles and messages", () => {
	const session = (title: string, content: string) => ({
		...newSession("daily"),
		title,
		messages: [{ id: "1", role: "user" as const, content, createdAt }],
	});
	const sessions = [
		session("Steam prices", "top 100"),
		session("Vue", "Slots"),
	];
	const titles = (text: string) =>
		findSessions(sessions, text).map(({ title }) => title);
	assert.deepEqual(titles("steam"), ["Steam prices"]);
	assert.deepEqual(titles(" SLOTS "), ["Vue"]);
	assert.deepEqual(titles(""), ["Steam prices", "Vue"]);
	assert.deepEqual(titles("nothing"), []);
});
