import { computed, ref } from "vue";

import { useSettingsStore } from "@/stores/settings";
import { del, get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";

type Connection = Record<string, any>;

/** One provider's accounts, and how requests are spread across them. */
export function useProviderConnections(providerId: () => string) {
	const settingsStore = useSettingsStore();
	const connections = ref<Connection[]>([]);
	const proxyPools = ref<Array<Record<string, any>>>([]);
	const loading = ref(true);

	const strategy = computed<Record<string, any>>(
		() => settingsStore.settings?.providerStrategies?.[providerId()] ?? {},
	);
	const roundRobin = computed(
		() => strategy.value.fallbackStrategy === "round-robin",
	);
	const stickyLimit = computed(() =>
		String(strategy.value.stickyRoundRobinLimit ?? 1),
	);

	async function load() {
		const id = providerId();
		await attempt("Could not load the connections.", async () => {
			const [accounts, pools] = (await Promise.all([
				get("/api/providers", { cache: "no-store" }),
				get("/api/proxy-pools?isActive=true", { cache: "no-store" }),
				settingsStore.fetchSettings({ force: true }),
			])) as Array<Record<string, any>>;
			if (id !== providerId()) return;
			connections.value = (accounts.connections || []).filter(
				(connection: Connection) => connection.provider === id,
			);
			proxyPools.value = pools.proxyPools || [];
		});
		if (id === providerId()) loading.value = false;
	}

	/** Throws on failure, so the form that asked can show the reason. */
	async function addConnection(data: Record<string, any>) {
		await post("/api/providers", { provider: providerId(), ...data });
		await load();
	}

	async function updateConnection(id: string, change: Record<string, any>) {
		return attempt("Could not update the connection.", async () => {
			const { connection } = (await put(`/api/providers/${id}`, change)) as {
				connection: Connection;
			};
			connections.value = connections.value.map((existing) =>
				existing.id === id ? { ...existing, ...connection } : existing,
			);
		});
	}

	async function removeConnections(ids: string[]) {
		const removed = new Set<string>();
		for (const id of ids) {
			const done = await attempt("Could not delete the connection.", () =>
				del(`/api/providers/${id}`),
			);
			if (done) removed.add(id);
		}
		connections.value = connections.value.filter(
			(connection) => !removed.has(connection.id),
		);
	}

	/**
	 * Swap the account at `index` with the one above it. One write is enough: on
	 * equal priorities the server puts the most recently changed account first.
	 */
	async function moveUp(index: number) {
		const above = connections.value[index - 1];
		const moving = connections.value[index];
		if (!above || !moving) return;
		const reordered = [...connections.value];
		reordered[index - 1] = moving;
		reordered[index] = above;
		connections.value = reordered;
		await attempt("Could not change the priority.", () =>
			put(`/api/providers/${moving.id}`, { priority: above.priority }),
		);
		await load();
	}

	/** Turning round robin off removes the override, so the global setting applies. */
	function saveStrategy(enabled: boolean, limit: string) {
		return settingsStore.patchSettingsEntry(
			"providerStrategies",
			providerId(),
			({ fallbackStrategy, stickyRoundRobinLimit, ...rest }) =>
				enabled
					? {
							...rest,
							fallbackStrategy: "round-robin",
							stickyRoundRobinLimit: Math.max(
								1,
								Number.parseInt(limit, 10) || 1,
							),
						}
					: rest,
		);
	}

	return {
		connections,
		proxyPools,
		loading,
		roundRobin,
		stickyLimit,
		load,
		addConnection,
		updateConnection,
		removeConnections,
		moveUp,
		setRoundRobin: (enabled: boolean) =>
			saveStrategy(enabled, stickyLimit.value),
		setStickyLimit: (limit: string) => saveStrategy(true, limit),
	};
}
