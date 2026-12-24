import { readChatStream } from "../../utils/chatStream.ts";
import {
	type ChatMessage,
	createId,
	knownText,
	replyText,
	requestMessages,
} from "./chatSessions.ts";
import {
	runWebTool,
	type ToolCall,
	type WebCombos,
	type WebStep,
	webInstructions,
	webTools,
} from "./webTools.ts";

/** Searches and page visits one reply may make. Each one can cost credits. */
export const MAX_WEB_CALLS = 8;
/** How a provider refuses a request it cannot take, such as one with tools. */
const REFUSED = [400, 404, 422];

export interface ReplyRequest {
	combo: string;
	history: ChatMessage[];
	/** `null` answers without the web. */
	web: WebCombos | null;
	apiKey: string;
	signal: AbortSignal;
	onText: (text: string) => void;
	/** Called again with the same `id` when a step changes. */
	onStep: (step: WebStep) => void;
}

/** A call arrives in parts that share an index. */
function collectCalls(calls: ToolCall[], chunk: any) {
	const choice = chunk?.choices?.[0];
	const parts = choice?.delta?.tool_calls ?? choice?.message?.tool_calls ?? [];
	parts.forEach((part: any, position: number) => {
		const index = part.index ?? position;
		calls[index] ??= { id: "", name: "", arguments: "" };
		const call = calls[index];
		call.id ||= part.id ?? "";
		call.name ||= part.function?.name ?? "";
		call.arguments += part.function?.arguments ?? "";
	});
}

/** Pass the text on as it arrives and return the tool calls at the end. */
async function readTurn(
	response: Response,
	onText: (text: string) => void,
): Promise<ToolCall[]> {
	const calls: ToolCall[] = [];
	const onChunk = (chunk: unknown) => {
		const text = replyText(chunk);
		if (text) onText(text);
		collectCalls(calls, chunk);
	};
	if (response.headers.get("content-type")?.includes("application/json")) {
		// An error comes as JSON too, and `replyText` throws it.
		onChunk(await response.json());
	} else if (!response.ok) {
		throw new Error(`The server answered ${response.status}.`);
	} else if (response.body) {
		await readChatStream(response.body, onChunk);
	}
	return calls
		.filter(({ name }) => name)
		.map((call) => ({ ...call, id: call.id || createId() }));
}

/**
 * Stream one reply. The model decides when to use the web, and it gets the
 * results until it answers or has used every call it may make.
 */
export async function streamReply(request: ReplyRequest): Promise<void> {
	const { combo, history, web, apiKey, signal, onText, onStep } = request;
	const messages: unknown[] = requestMessages(history);
	const tools = web ? webTools(web) : [];

	const ask = (body: Record<string, unknown>) =>
		fetch("/api/v1/chat/completions", {
			method: "POST",
			headers: {
				"Content-Type": "application/json",
				Accept: "text/event-stream",
				...(apiKey ? { Authorization: `Bearer ${apiKey}` } : {}),
			},
			body: JSON.stringify({ model: combo, stream: true, ...body }),
			signal,
		});

	if (!web || tools.length === 0) {
		await readTurn(await ask({ messages }), onText);
		return;
	}

	const transcript = [
		{ role: "system", content: webInstructions(new Date()) },
		...messages,
	];
	const context = { web, apiKey, signal, onStep, known: knownText(history) };
	let callsLeft = MAX_WEB_CALLS;

	let response = await ask({ messages: transcript, tools });
	if (REFUSED.includes(response.status)) {
		const plain = await ask({ messages });
		if (plain.ok) {
			await response.body?.cancel();
			onStep({
				id: createId(),
				status: "error",
				label: "This combo refused the web tools, so it answers without them.",
				sources: [],
			});
			response = plain;
		} else {
			await plain.body?.cancel();
		}
	}

	while (true) {
		let text = "";
		const calls = await readTurn(response, (part) => {
			text += part;
			onText(part);
		});
		if (calls.length === 0 || callsLeft === 0) return;
		if (text) onText("\n\n");

		const allowed = calls.slice(0, callsLeft);
		callsLeft -= allowed.length;
		const results = await Promise.all(
			calls.map((call) =>
				allowed.includes(call)
					? runWebTool(call, context)
					: "Error: This reply has no web calls left.",
			),
		);
		transcript.push(
			{
				role: "assistant",
				content: text || null,
				tool_calls: calls.map(({ id, name, arguments: input }) => ({
					id,
					type: "function",
					function: { name, arguments: input },
				})),
			},
			...calls.map(({ id }, index) => ({
				role: "tool",
				tool_call_id: id,
				content: results[index],
			})),
		);
		response = await ask({
			messages: transcript,
			tools,
			tool_choice: callsLeft > 0 ? "auto" : "none",
		});
	}
}
