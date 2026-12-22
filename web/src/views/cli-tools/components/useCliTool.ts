import { ref, shallowRef } from "vue";

import { del, get, post } from "@/utils/api";
import { rememberEndpoint } from "./cliEndpointPresets";

export interface CliStatus {
	installed?: boolean;
	has9Router?: boolean;
}

export interface SavedKey {
	key: string;
	name?: string;
}

/** What a client sends when the endpoint does not require a key. */
const NO_KEY = "sk_9router";

/** Read, write and reset one CLI tool's own config file. */
export function useCliTool<Status extends CliStatus>(
	endpoint: string,
	apiKeys: SavedKey[],
	/** Copy the file's current values into the form. */
	fill: (status: Status) => void,
) {
	const status = shallowRef<Status | null>(null);
	const checking = ref(true);
	const checkError = ref("");
	const running = ref<"apply" | "reset" | null>(null);
	const message = ref<{ failed: boolean; text: string } | null>(null);
	const baseUrl = ref(
		window.location.origin.replace("://localhost", "://127.0.0.1"),
	);
	const apiKey = ref(apiKeys[0]?.key ?? "");

	async function check() {
		checking.value = true;
		checkError.value = "";
		try {
			const next = (await get(endpoint, { cache: "no-store" })) as Status;
			status.value = next;
			if (next.installed) fill(next);
		} catch (error) {
			checkError.value = (error as Error).message;
		} finally {
			checking.value = false;
		}
	}

	async function run(
		action: "apply" | "reset",
		request: () => Promise<unknown>,
		done: string,
	) {
		running.value = action;
		message.value = null;
		try {
			await request();
			message.value = { failed: false, text: done };
			await check();
		} catch (error) {
			message.value = { failed: true, text: (error as Error).message };
		} finally {
			running.value = null;
		}
	}

	/** The endpoint with its `/v1` suffix. */
	function endpointUrl(): string {
		const url = baseUrl.value.trim().replace(/\/+$/, "");
		return url.endsWith("/v1") ? url : `${url}/v1`;
	}

	return {
		status,
		checking,
		checkError,
		running,
		message,
		baseUrl,
		apiKey,
		apiKeys,
		check,
		endpointUrl,
		keyToUse: () => apiKey.value.trim() || NO_KEY,
		apply: (body: Record<string, unknown>) =>
			run(
				"apply",
				async () => {
					await post(endpoint, body);
					rememberEndpoint(endpointUrl());
				},
				"Saved. Restart the tool to use the new settings.",
			),
		reset: () =>
			run(
				"reset",
				async () => {
					await del(endpoint);
					apiKey.value = apiKeys[0]?.key ?? "";
				},
				"The NineRustRouter settings were removed.",
			),
	};
}

export type CliToolState = ReturnType<typeof useCliTool>;
