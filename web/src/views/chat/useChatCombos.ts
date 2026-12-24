import { computed, onBeforeUnmount, onMounted, ref, shallowRef } from "vue";

import { get } from "@/utils/api";
import type { Combo } from "@/views/combos/utils";

/** The combos that can answer a chat, search the web and read a page. */
export function useChatCombos() {
	const combos = shallowRef<Combo[]>([]);
	const loading = ref(true);
	const error = ref("");
	const requests = new AbortController();
	const { signal } = requests;

	// A combo without members cannot serve a request.
	const ofKind = (kind: string) =>
		computed(() =>
			combos.value.filter(
				(combo) => combo.models.length > 0 && (combo.kind || "llm") === kind,
			),
		);

	async function load() {
		loading.value = true;
		error.value = "";
		try {
			const data = (await get("/api/combos", {
				signal,
				cache: "no-store",
			})) as { combos: Combo[] };
			combos.value = data.combos;
		} catch (cause) {
			if (!signal.aborted) {
				error.value = `Could not load the combos. ${(cause as Error).message}`;
			}
		} finally {
			if (!signal.aborted) loading.value = false;
		}
	}

	onMounted(load);
	onBeforeUnmount(() => requests.abort());

	return {
		chatCombos: ofKind("llm"),
		searchCombos: ofKind("webSearch"),
		fetchCombos: ofKind("webFetch"),
		loading,
		error,
		load,
	};
}
