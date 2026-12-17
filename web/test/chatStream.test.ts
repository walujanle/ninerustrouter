import assert from "node:assert/strict";
import test from "node:test";
import { readChatStream } from "../src/utils/chatStream.ts";

test("decodes split UTF-8, ignores comments and handles an unterminated last line", async () => {
	const bytes = new TextEncoder().encode(
		': ping\r\ndata: "é"\r\ndata: invalid\ndata: {"text":"ok"}',
	);
	const body = new ReadableStream<Uint8Array>({
		start(controller) {
			for (const byte of bytes) controller.enqueue(Uint8Array.of(byte));
			controller.close();
		},
	});
	const events: unknown[] = [];
	await readChatStream(body, (event) => events.push(event));
	assert.deepEqual(events, ["é", { text: "ok" }]);
	assert.equal(body.locked, false);
});

test("DONE cancels an open response and ignores subsequent data", async () => {
	let cancelled = false;
	const body = new ReadableStream<Uint8Array>({
		start(controller) {
			controller.enqueue(
				new TextEncoder().encode("data: 1\ndata: [DONE]\ndata: 2\n"),
			);
		},
		cancel() {
			cancelled = true;
		},
	});
	const events: unknown[] = [];
	await readChatStream(body, (event) => events.push(event));
	assert.deepEqual(events, [1]);
	assert.equal(cancelled, true);
	assert.equal(body.locked, false);
});
