import assert from "node:assert/strict";
import test from "node:test";

import {
	type ChatMessage,
	newSession,
	readSessions,
	replyText,
	requestMessages,
	saveSessions,
	titleFor,
} from "../src/views/chat/chatSessions.ts";

const model = {
	id: "openai/gpt",
	name: "GPT",
	providerId: "openai",
	providerName: "OpenAI",
};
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

test("a history too large for the browser keeps its text", () => {
	const session = newSession(model);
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
	const session = newSession(model);
	assert.equal(titleFor(session, "  one\n two "), "one two");
	assert.equal(titleFor({ ...session, title: "kept" }, "other"), "kept");
	assert.equal(titleFor(session, "x".repeat(60)).length, 53);
});
