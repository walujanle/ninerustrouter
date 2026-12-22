import { ref } from "vue";

import { del, get, post } from "@/utils/api";
import { attempt } from "@/utils/attempt";

/** A model test waits for a real upstream answer. */
export const MODEL_TEST_TIMEOUT_MS = 120_000;

/** Models added by hand under one provider alias, model aliases, and model tests. */
export function useProviderModels(
	providerAlias: () => string,
	kind: () => string = () => "llm",
) {
	const modelAliases = ref<Record<string, string>>({});
	const customModels = ref<Array<Record<string, any>>>([]);
	const testResults = ref<Record<string, "ok" | "error">>({});
	const testError = ref("");
	const testingModelIds = ref(new Set<string>());

	async function load() {
		await attempt("Could not load the custom models.", async () => {
			const [aliases, custom] = (await Promise.all([
				get("/api/models/alias", { cache: "no-store" }),
				get("/api/models/custom", { cache: "no-store" }),
			])) as Array<Record<string, any>>;
			modelAliases.value = aliases.aliases || {};
			customModels.value = custom.models || [];
		});
	}

	async function reload() {
		await load();
		window.dispatchEvent(new CustomEvent("customModelChanged"));
	}

	async function addModels(ids: string[], caps?: Record<string, any>) {
		const added = await attempt("Could not add the model.", async () => {
			for (const id of ids) {
				await post("/api/models/custom", {
					providerAlias: providerAlias(),
					id,
					type: kind(),
					...(caps && { caps }),
				});
			}
		});
		await reload();
		return added;
	}

	async function removeModel(id: string) {
		const query = new URLSearchParams({
			providerAlias: providerAlias(),
			id,
			type: kind(),
		});
		const removed = await attempt("Could not delete the model.", () =>
			del(`/api/models/custom?${query}`),
		);
		if (removed) await reload();
	}

	async function removeAlias(alias: string) {
		const removed = await attempt("Could not delete the alias.", () =>
			del(`/api/models/alias?${new URLSearchParams({ alias })}`),
		);
		if (removed) await load();
	}

	async function testModel(id: string) {
		if (testingModelIds.value.has(id)) return;
		testingModelIds.value.add(id);
		try {
			const result = (await post(
				"/api/models/test",
				{ model: `${providerAlias()}/${id}`, kind: kind() },
				{ timeoutMs: MODEL_TEST_TIMEOUT_MS },
			)) as { ok?: boolean; error?: string };
			testResults.value[id] = result.ok ? "ok" : "error";
			testError.value = result.ok
				? ""
				: result.error || "The model did not answer.";
		} catch (error) {
			testResults.value[id] = "error";
			testError.value = (error as Error).message || "The model did not answer.";
		} finally {
			testingModelIds.value.delete(id);
		}
	}

	return {
		modelAliases,
		customModels,
		testResults,
		testError,
		testingModelIds,
		load,
		addModels,
		removeModel,
		removeAlias,
		testModel,
	};
}
