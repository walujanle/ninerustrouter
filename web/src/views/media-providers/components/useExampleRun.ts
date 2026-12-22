import { onBeforeUnmount, onMounted, ref, shallowRef } from "vue";

import { loadUsableKey } from "@/utils/usableKey";

/** Sends an example request to this server with a key that works. */
export function useExampleRun() {
	const apiKey = ref("");
	const running = ref(false);
	const error = ref("");
	const result = shallowRef<{ data: unknown; latencyMs: number } | null>(null);
	let active: AbortController | undefined;

	onMounted(async () => {
		apiKey.value = await loadUsableKey();
	});
	onBeforeUnmount(() => active?.abort());

	/** `path` is the public one, such as `/v1/embeddings`. */
	async function run(
		path: string,
		body: unknown,
		headers: Record<string, string> = {},
	) {
		active?.abort();
		const controller = new AbortController();
		active = controller;
		running.value = true;
		error.value = "";
		result.value = null;
		const start = Date.now();
		try {
			const response = await fetch(`/api${path}`, {
				method: "POST",
				headers: {
					"Content-Type": "application/json",
					...(apiKey.value ? { Authorization: `Bearer ${apiKey.value}` } : {}),
					...headers,
				},
				body: JSON.stringify(body),
				signal: controller.signal,
			});
			const data = await response.json().catch(() => null);
			if (!response.ok) {
				throw new Error(
					data?.error?.message ||
						data?.error ||
						`The server answered ${response.status}.`,
				);
			}
			result.value = { data, latencyMs: Date.now() - start };
		} catch (cause) {
			if (!controller.signal.aborted) error.value = (cause as Error).message;
		} finally {
			if (active === controller) running.value = false;
		}
	}

	return { apiKey, running, error, result, run };
}
