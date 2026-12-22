import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import { getModelKind, useModels } from "@/constants/models";
import {
	isAnthropicCompatibleProvider,
	isOpenAICompatibleProvider,
} from "@/constants/providers";
import { get } from "@/utils/api";
import type { ChatModel } from "./chatSessions";

export interface ChatProvider {
	id: string;
	name: string;
	models: ChatModel[];
}

type Json = Record<string, any>;

const isCompatible = (providerId: string) =>
	isOpenAICompatibleProvider(providerId) ||
	isAnthropicCompatibleProvider(providerId);

/** A provider lists a model as an object or as a bare id. */
function toChatModel(entry: Json | string, connection: Json): ChatModel | null {
	const model: Json = typeof entry === "string" ? { id: entry } : entry;
	const kind = getModelKind(model);
	if (kind && kind !== "llm" && kind !== "imageToText") return null;
	const id: string = model.id || model.name || model.model || "";
	if (!id) return null;

	const { provider } = connection;
	const prefixed = isCompatible(provider)
		? id.includes("/")
		: id.startsWith(`${provider}/`);
	return {
		id: prefixed ? id : `${provider}/${id}`,
		name: model.name || model.displayName || id,
		providerId: provider,
		providerName: connection.name || provider,
	};
}

/** The chat models of every active connection, grouped by provider. */
export function useChatModels() {
	const { getModelsByProviderId } = useModels();
	const providers = ref<ChatProvider[]>([]);
	const loading = ref(true);
	const error = ref("");
	const requests = new AbortController();
	const { signal } = requests;

	const byId = computed(
		() =>
			new Map(
				providers.value.flatMap(({ models }) =>
					models.map((model) => [model.id, model] as const),
				),
			),
	);

	async function modelsOf(connection: Json, saved?: Json[]) {
		if (saved?.length) return saved;
		if (!isCompatible(connection.provider)) {
			return getModelsByProviderId(connection.provider);
		}
		// A compatible node has no saved list, so its own endpoint answers.
		try {
			const data = (await get(`/api/providers/${connection.id}/models`, {
				signal,
			})) as Json | null;
			return (data?.models ?? data?.data ?? []) as Json[];
		} catch {
			return [];
		}
	}

	async function load() {
		loading.value = true;
		error.value = "";
		try {
			const data = (await get("/api/providers?include=models", {
				signal,
				cache: "no-store",
			})) as Json;
			// One account answers for each provider.
			const connections = new Map<string, Json>();
			for (const connection of (data.connections ?? []) as Json[]) {
				if (
					connection.isActive !== false &&
					!connections.has(connection.provider)
				) {
					connections.set(connection.provider, connection);
				}
			}
			const loaded = await Promise.all(
				[...connections.values()].map(async (connection) => {
					const listed = await modelsOf(
						connection,
						data.liveModels?.[connection.provider],
					);
					const models = listed
						.map((model) => toChatModel(model, connection))
						.filter((model) => model !== null);
					return {
						id: connection.provider as string,
						name: (connection.name || connection.provider) as string,
						models: [
							...new Map(models.map((model) => [model.id, model])).values(),
						].sort((a, b) => a.name.localeCompare(b.name)),
					};
				}),
			);
			if (signal.aborted) return;
			providers.value = loaded
				.filter(({ models }) => models.length > 0)
				.sort((a, b) => a.name.localeCompare(b.name));
			if (connections.size === 0) error.value = "No provider is connected yet.";
			else if (providers.value.length === 0)
				error.value = "The connected providers list no chat models.";
		} catch (cause) {
			if (!signal.aborted) {
				error.value = `Could not load the models. ${(cause as Error).message}`;
			}
		} finally {
			if (!signal.aborted) loading.value = false;
		}
	}

	onMounted(load);
	onBeforeUnmount(() => requests.abort());

	return { providers, byId, loading, error, load };
}
