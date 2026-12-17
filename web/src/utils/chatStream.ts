/** The chat endpoint sends one JSON delta per SSE data line. */
export async function readChatStream(
	body: ReadableStream<Uint8Array>,
	onChunk: (chunk: unknown) => void,
) {
	const reader = body.getReader();
	const decoder = new TextDecoder();
	let partial = "";
	try {
		while (true) {
			const { value, done } = await reader.read();
			const lines = (partial + decoder.decode(value, { stream: !done })).split(
				/\r?\n/,
			);
			partial = done ? "" : (lines.pop() ?? "");
			for (const line of lines) {
				if (!line.startsWith("data:")) continue;
				const payload = line.slice(5).trim();
				if (payload === "[DONE]") {
					await reader.cancel();
					return;
				}
				let chunk: unknown;
				try {
					chunk = JSON.parse(payload);
				} catch {
					// Ignore a malformed event without dropping the rest of the stream.
					continue;
				}
				onChunk(chunk);
			}
			if (done) return;
		}
	} finally {
		reader.releaseLock();
	}
}
