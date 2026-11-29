import assert from "node:assert/strict";
import { test } from "node:test";

import { get } from "../src/utils/api.ts";

test("plain GETs coalesce while pending and can fetch again afterwards", async (t) => {
	const fetch = t.mock.method(globalThis, "fetch", async () =>
		Response.json({ ready: true }),
	);

	const results = await Promise.all([get("/api/test"), get("/api/test")]);
	assert.deepEqual(results, [{ ready: true }, { ready: true }]);
	assert.equal(fetch.mock.callCount(), 1);

	await get("/api/test");
	assert.equal(fetch.mock.callCount(), 2);
});

test("cancelling a GET leaves other callers of the same URL active", async (t) => {
	const fetch = t.mock.method(
		globalThis,
		"fetch",
		async (_url: string, options: RequestInit) => {
			if (!options.signal) throw new Error("No request signal");
			if (options.headers && "X-Test" in options.headers) {
				return Response.json({ ready: true });
			}
			return new Promise<Response>((_resolve, reject) => {
				options.signal?.addEventListener(
					"abort",
					() => reject(options.signal?.reason),
					{ once: true },
				);
			});
		},
	);
	const controller = new AbortController();
	const cancelled = assert.rejects(
		get("/api/test", { signal: controller.signal }),
		{
			name: "AbortError",
		},
	);
	const active = get("/api/test", { headers: { "X-Test": "active" } });

	controller.abort();
	await cancelled;
	assert.deepEqual(await active, { ready: true });
	assert.equal(fetch.mock.callCount(), 2);
});
