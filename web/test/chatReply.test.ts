import assert from "node:assert/strict";
import test, { type TestContext } from "node:test";

import { MAX_WEB_CALLS, streamReply } from "../src/views/chat/chatReply.ts";
import type { ChatMessage } from "../src/views/chat/chatSessions.ts";
import { isKnownAddress, type WebStep } from "../src/views/chat/webTools.ts";

const web = { search: "search-combo", fetch: "fetch-combo" };

const sse = (...deltas: unknown[]) =>
	new Response(
		[
			...deltas.map(
				(delta) => `data: ${JSON.stringify({ choices: [{ delta }] })}\n\n`,
			),
			"data: [DONE]\n\n",
		].join(""),
		{ headers: { "content-type": "text/event-stream" } },
	);

const call = (name: string, input: object, index = 0) => ({
	tool_calls: [
		{
			index,
			id: `call-${name}-${index}`,
			function: { name, arguments: JSON.stringify(input) },
		},
	],
});

type Handler = (body: Record<string, any>) => Response;

/** Answer each path in turn and record what was sent. */
function serve(
	t: TestContext,
	chat: Handler[],
	tools: Record<string, Handler>,
) {
	const sent: Record<string, any>[] = [];
	const toolCalls: Record<string, any>[] = [];
	t.mock.method(
		globalThis,
		"fetch",
		async (url: string, options: RequestInit) => {
			const body = JSON.parse(String(options.body));
			if (url === "/api/v1/chat/completions") {
				sent.push(body);
				return (chat[sent.length - 1] ?? chat[chat.length - 1])(body);
			}
			toolCalls.push(body);
			return tools[url](body);
		},
	);
	return { sent, toolCalls };
}

async function run(content: string, options = {}) {
	const history: ChatMessage[] = [
		{ id: "1", role: "user", content, createdAt: "" },
	];
	let text = "";
	const steps = new Map<string, WebStep>();
	await streamReply({
		combo: "daily",
		history,
		web,
		apiKey: "",
		signal: new AbortController().signal,
		onText: (part) => {
			text += part;
		},
		onStep: (step) => steps.set(step.id, step),
		...options,
	});
	return { text, steps: [...steps.values()] };
}

const results = (body: Record<string, any>) =>
	Response.json({
		results: [
			{
				title: `About ${body.query}`,
				url: "https://news.test/a",
				snippet: "s",
			},
			{ title: "unsafe", url: "javascript:alert(1)" },
		],
	});

test("searches, opens a result and answers with both", async (t) => {
	const { sent, toolCalls } = serve(
		t,
		[
			() =>
				sse(
					{ content: "Let me look." },
					{
						tool_calls: [
							{
								index: 0,
								id: "c1",
								function: { name: "web_search", arguments: '{"que' },
							},
						],
					},
					{ tool_calls: [{ index: 0, function: { arguments: 'ry":"vue"}' } }] },
				),
			() => sse(call("web_fetch", { url: "https://www.news.test/a/" })),
			() => sse({ content: "Vue is out." }),
		],
		{
			"/api/v1/search": results,
			"/api/v1/web/fetch": () =>
				Response.json({ title: "Page", content: { text: "Released today" } }),
		},
	);
	const { text, steps } = await run("What is new in Vue?");

	assert.equal(text, "Let me look.\n\nVue is out.");
	assert.deepEqual(
		steps.map(({ status, label }) => [status, label]),
		[
			["done", "Searched for “vue”"],
			["done", "Read https://www.news.test/a/"],
		],
	);
	assert.deepEqual(steps[0].sources, [
		{ title: "About vue", url: "https://news.test/a" },
	]);
	assert.deepEqual(
		toolCalls.map(({ model }) => model),
		["search-combo", "fetch-combo"],
	);
	const last = sent[2].messages;
	assert.deepEqual(
		last.map(({ role }: { role: string }) => role),
		["system", "user", "assistant", "tool", "assistant", "tool"],
	);
	assert.equal(last[3].tool_call_id, "c1");
	assert.equal(last[5].content, "Released today");
});

test("without the web a request carries no tools", async (t) => {
	const { sent } = serve(t, [() => sse({ content: "hi" })], {});
	const { text } = await run("hello", { web: null });
	assert.equal(text, "hi");
	assert.deepEqual(sent[0], {
		model: "daily",
		stream: true,
		messages: [{ role: "user", content: "hello" }],
	});
});

test("a combo that refuses tools answers without them", async (t) => {
	const refuse = () =>
		Response.json({ error: { message: "no tools" } }, { status: 400 });
	const { sent } = serve(t, [refuse, () => sse({ content: "hi" })], {});
	const { text, steps } = await run("hello");
	assert.equal(text, "hi");
	assert.equal(sent[1].tools, undefined);
	assert.equal(steps[0].status, "error");
});

test("the first error shows when the retry fails too", async (t) => {
	const refuse = (message: string) => () =>
		Response.json({ error: { message } }, { status: 400 });
	serve(t, [refuse("first"), refuse("second")], {});
	await assert.rejects(run("hello"), /first/);
});

test("an address the chat never mentioned is not opened", async (t) => {
	const { sent, toolCalls } = serve(
		t,
		[
			() => sse(call("web_fetch", { url: "https://evil.test/?chat=secret" })),
			() => sse({ content: "done" }),
		],
		{},
	);
	const { steps } = await run("Summarise https://news.test/a");
	assert.equal(toolCalls.length, 0);
	assert.equal(steps[0].status, "error");
	assert.match(sent[1].messages.at(-1).content, /^Error: /);
	assert.equal(
		isKnownAddress("https://news.test/a/", ["see News.test/a."]),
		true,
	);
	assert.equal(
		isKnownAddress("https://news.test/a?x=1", ["news.test/a"]),
		false,
	);
});

test("a failed search is reported to the model, not thrown", async (t) => {
	const { sent } = serve(
		t,
		[
			() => sse(call("web_search", { query: "x" })),
			() => sse({ content: "I could not check." }),
		],
		{
			"/api/v1/search": () =>
				Response.json({ error: { message: "no credit" } }, { status: 402 }),
		},
	);
	const { text, steps } = await run("x");
	assert.equal(text, "I could not check.");
	assert.equal(sent[1].messages.at(-1).content, "Error: no credit");
	assert.equal(steps[0].label, "Could not search for “x”. no credit");
});

test("a model that never stops searching is cut off", async (t) => {
	const { sent, toolCalls } = serve(
		t,
		[
			() =>
				sse(
					call("web_search", { query: "a" }, 0),
					call("web_search", { query: "b" }, 1),
					call("web_search", { query: "c" }, 2),
				),
		],
		{ "/api/v1/search": results },
	);
	// The calls repeat their ids in every round and still show as separate steps.
	const { steps } = await run("x");
	assert.equal(steps.length, MAX_WEB_CALLS);
	assert.equal(toolCalls.length, MAX_WEB_CALLS);
	assert.equal(sent.at(-1)?.tool_choice, "none");
	// Every call gets an answer, also the one over the limit.
	assert.equal(
		sent
			.at(-1)
			?.messages.filter(({ role }: { role: string }) => role === "tool").length,
		9,
	);
});
