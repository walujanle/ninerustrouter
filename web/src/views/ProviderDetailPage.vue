<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, useId, watch } from "vue";
import { RouterLink, useRoute, useRouter } from "vue-router";
import EditConnectionModal from "@/components/EditConnectionModal.vue";
import NoAuthProxyCard from "@/components/NoAuthProxyCard.vue";
import OAuthModal from "@/components/OAuthModal.vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Modal from "@/components/ui/UiModal.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { getModelKind, useModels } from "@/constants/models";
import { isAnthropicCompatibleProvider, isOpenAICompatibleProvider, useProviders } from "@/constants/providers";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { useModelCaps } from "@/hooks/useModelCaps";
import { useProviderConnections } from "@/hooks/useProviderConnections";
import { useProviderModels } from "@/hooks/useProviderModels";
import { useNotificationStore } from "@/stores/notification";
import { useSettingsStore } from "@/stores/settings";
import { del, get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";
import { liveModelCaps } from "@/utils/liveModels";
import { getProviderCustomModelRows } from "@/utils/providerCustomModels";
import { getProviderIconSrc, markProviderIconMissing } from "@/utils/providerIcon";
import { fetchSuggestedModels } from "@/utils/providerModelsFetcher";
import { getThinkingLevels } from "@/utils/thinkingLevels";
import AddApiKeyModal from "./providers/components/AddApiKeyModal.vue";
import AddCustomModelModal from "./providers/components/AddCustomModelModal.vue";
import BulkImportCodexModal from "./providers/components/BulkImportCodexModal.vue";
import CompatibleModelsSection from "./providers/components/CompatibleModelsSection.vue";
import ConnectionRow from "./providers/components/ConnectionRow.vue";
import CustomHeadersCard from "./providers/components/CustomHeadersCard.vue";
import EditCompatibleNodeModal from "./providers/components/EditCompatibleNodeModal.vue";
import ModelRow from "./providers/components/ModelRow.vue";

const ONE_BY_ONE_DELAY_MS = 1000;

function sleep(ms: number) {
	return new Promise((resolve) => setTimeout(resolve, ms));
}

const route = useRoute();
const router = useRouter();
const notify = useNotificationStore();
const settingsStore = useSettingsStore();
const providerId = String(route.params.id || "");

const { getCaps } = useModelCaps();
const { getModelsByProviderId, hasModelList, PROVIDER_MODELS } = useModels();
const {
	OAUTH_PROVIDERS,
	APIKEY_PROVIDERS,
	FREE_PROVIDERS,
	FREE_TIER_PROVIDERS,
	getProviderAlias,
} = useProviders();
const { copied, copy } = useCopyToClipboard();
const {
	connections,
	proxyPools,
	loading: connectionsLoading,
	roundRobin,
	stickyLimit,
	load: loadConnections,
	addConnection,
	updateConnection,
	removeConnections,
	moveUp,
	setRoundRobin,
	setStickyLimit,
} = useProviderConnections(() => providerId);
const {
	modelAliases,
	customModels,
	testResults,
	testError,
	testingModelIds,
	load: loadCustomModels,
	addModels,
	removeModel,
	removeAlias,
	testModel,
} = useProviderModels(() => providerStorageAlias.value);

const nodesLoading = ref(true);
const loading = computed(() => connectionsLoading.value || nodesLoading.value);
const providerNode = ref<Record<string, any> | null>(null);
const showOAuthModal = ref(false);
const showAddApiKeyModal = ref(false);
const addConnectionError = ref("");
const showBulkImportCodex = ref(false);
const showEditModal = ref(false);
const showEditNodeModal = ref(false);
const showBulkProxyModal = ref(false);
const selectedConnection = ref<Record<string, any> | null>(null);
const headerImgError = ref(false);
const showAddCustomModel = ref(false);
const selectedConnectionIds = ref<string[]>([]);
const bulkUpdatingProxy = ref(false);
const stickyLimitId = useId();
const thinkingMode = computed<string>(
	() => settingsStore.settings?.providerThinking?.[providerId]?.mode ?? "auto",
);
const suggestedModels = ref<Array<Record<string, any>>>([]);
const disabledModelIds = ref<string[]>([]);
const oneByOneRunning = ref(false);
const oneByOneStopping = ref(false);
const oneByOneCurrentConnectionId = ref<string | null>(null);
const oneByOneResults = ref<Record<string, { state: string; error: string | null }>>({});
const oneByOneSummary = ref<{
	total: number;
	completed: number;
	passed: number;
	failed: number;
	stopped: boolean;
} | null>(null);
let stopOneByOne = false;

const providerInfo = computed(() =>
	providerNode.value
		? {
				id: providerNode.value.id,
				name:
					providerNode.value.name ||
					(providerNode.value.type === "anthropic-compatible"
						? "Anthropic Compatible"
						: "OpenAI Compatible"),
				color: providerNode.value.type === "anthropic-compatible" ? "#D97757" : "#10A37F",
				textIcon: providerNode.value.type === "anthropic-compatible" ? "AC" : "OC",
				apiType: providerNode.value.apiType,
				baseUrl: providerNode.value.baseUrl,
				type: providerNode.value.type,
			}
		: OAUTH_PROVIDERS[providerId] ||
			APIKEY_PROVIDERS[providerId] ||
			FREE_PROVIDERS[providerId] ||
			FREE_TIER_PROVIDERS[providerId],
);

const authModes = computed(() => providerInfo.value?.authModes || []);
const isOAuth = computed(
	() =>
		!!OAUTH_PROVIDERS[providerId] ||
		!!FREE_PROVIDERS[providerId] ||
		authModes.value.includes("oauth"),
);
const supportsApiKeyAuth = computed(
	() => !!APIKEY_PROVIDERS[providerId] || authModes.value.includes("apikey"),
);
const isFreeNoAuth = computed(() => !!FREE_PROVIDERS[providerId]?.noAuth);
// The provider's own list once it is synced, else the shipped catalog.
const liveModels = ref<Array<Record<string, any>>>([]);
const modelSyncedAt = ref<number | null>(null);
const modelSyncError = ref("");
const syncingModels = ref(false);
const models = computed(() =>
	liveModels.value.length > 0 ? liveModels.value : getModelsByProviderId(providerId),
);
const liveCapsById = computed(
	() => new Map(liveModels.value.map((model) => [model.id, liveModelCaps(model)])),
);
const capsFor = (modelId: string) =>
	getCaps(`${providerId}/${modelId}`) || liveCapsById.value.get(modelId) || null;
const providerAlias = computed(() => getProviderAlias(providerId));
const isOpenAICompatible = computed(() => isOpenAICompatibleProvider(providerId));
const isAnthropicCompatible = computed(() => isAnthropicCompatibleProvider(providerId));
const isCompatible = computed(() => isOpenAICompatible.value || isAnthropicCompatible.value);
const hasDualAuthModes = computed(
	() => !isCompatible.value && isOAuth.value && supportsApiKeyAuth.value,
);
const providerStorageAlias = computed(() => (isCompatible.value ? providerId : providerAlias.value));
const providerDisplayAlias = computed(() =>
	isCompatible.value ? providerNode.value?.prefix || providerId : providerAlias.value,
);
const providerModelRows = computed<Array<Record<string, any>>>(
	() => PROVIDER_MODELS[providerAlias.value] || [],
);

function resolveThinkingSuffix(modelId: string): string | null {
	if (!thinkingMode.value || thinkingMode.value === "auto") return null;
	const levels = getThinkingLevels(
		providerId,
		modelId,
		capsFor(modelId),
		providerModelRows.value,
	);
	return levels?.includes(thinkingMode.value) ? thinkingMode.value : null;
}

// Union of levels across this provider's reasoning models — drives the picker.
// Include custom models too (e.g. manually added gpt-5.6-sol → max).
const providerThinkingLevels = computed(() => {
	const set = new Set<string>();
	const seen = new Set<string>();
	const addLevels = (modelId: string) => {
		if (!modelId || seen.has(modelId)) return;
		seen.add(modelId);
		const levels = getThinkingLevels(
			providerId,
			modelId,
			capsFor(modelId),
			providerModelRows.value,
		);
		if (levels) for (const l of levels) if (l !== "none") set.add(l);
	};
	for (const m of models.value) addLevels(m.id);
	for (const entry of customModels.value) {
		if (entry.providerAlias !== providerStorageAlias.value) continue;
		if ((entry.kind || entry.type || "llm") !== "llm") continue;
		addLevels(entry.id);
	}
	return set.size ? ["auto", ...[...set]] : null;
});

const thinkingOptions = computed(() =>
	(providerThinkingLevels.value || []).map((opt) => ({
		value: opt,
		label: `Thinking: ${opt.charAt(0).toUpperCase()}${opt.slice(1)}`,
	})),
);

const activePools = computed(() => proxyPools.value.filter((p) => p.isActive === true));

function triggerAddConnection() {
	if (isOAuth.value) showOAuthModal.value = true;
	else openAddApiKeyModal();
}

async function fetchDisabledModels() {
	await attempt("Could not load the disabled models.", async () => {
		const query = new URLSearchParams({ providerAlias: providerStorageAlias.value });
		const data = (await get(`/api/models/disabled?${query}`, { cache: "no-store" })) as { ids?: string[] };
		disabledModelIds.value = data.ids || [];
	});
}

async function disableModels(ids: string[]) {
	const saved = await attempt("Could not disable the model.", () =>
		post("/api/models/disabled", { providerAlias: providerStorageAlias.value, ids }),
	);
	if (saved) await fetchDisabledModels();
}

/** Enable one model, or every model when no id is given. */
async function enableModels(id?: string) {
	const query = new URLSearchParams({ providerAlias: providerStorageAlias.value, ...(id && { id }) });
	const saved = await attempt("Could not enable the model.", () => del(`/api/models/disabled?${query}`));
	if (saved) await fetchDisabledModels();
}

async function handleDisableAll(ids: string[]) {
	const confirmed = await confirmAction({
		title: "Disable all models",
		message: `Disable all ${ids.length} models?`,
		confirmText: "Disable",
	});
	if (confirmed) await disableModels(ids);
}

// Any of the provider's accounts can answer; the server picks one that works.
const catalogConnection = computed(() =>
	isCompatible.value || !hasModelList(providerId)
		? undefined
		: connections.value.find((connection) => connection.isActive !== false),
);

let modelRequest = 0;
async function loadModels(refresh = false) {
	const request = ++modelRequest;
	modelSyncError.value = "";
	const connection = catalogConnection.value;
	if (!connection) {
		liveModels.value = [];
		modelSyncedAt.value = null;
		syncingModels.value = false;
		return;
	}
	syncingModels.value = true;
	try {
		const res = await fetch(`/api/providers/${encodeURIComponent(connection.id)}/models`, {
			method: refresh ? "POST" : "GET",
			cache: "no-store",
		});
		const data = await res.json();
		if (request !== modelRequest) return;
		if (!res.ok) throw new Error(data.error || "Could not load models");
		modelSyncError.value = data.warning || "";
		modelSyncedAt.value = data.syncedAt ?? null;
		liveModels.value = data.models || [];
	} catch (error) {
		if (request === modelRequest)
			modelSyncError.value = (error as Error).message || "Could not load models";
	} finally {
		if (request === modelRequest) syncingModels.value = false;
	}
}

// The suggested free models matter only while there is no full list.
async function loadSuggestedModels() {
	const fetcher = (
		OAUTH_PROVIDERS[providerId] ||
		APIKEY_PROVIDERS[providerId] ||
		FREE_PROVIDERS[providerId] ||
		FREE_TIER_PROVIDERS[providerId]
	)?.modelsFetcher;
	suggestedModels.value = [];
	if (!fetcher || catalogConnection.value) return;
	const list = await fetchSuggestedModels(fetcher);
	if (!catalogConnection.value) suggestedModels.value = list;
}

async function loadNode() {
	await attempt("Could not load this provider.", async () => {
		const data = (await get("/api/provider-nodes", { cache: "no-store" })) as {
			nodes?: Array<Record<string, any>>;
		};
		providerNode.value = data.nodes?.find((node) => node.id === providerId) || null;
	});
	nodesLoading.value = false;
}

async function handleUpdateNode(formData: Record<string, any>) {
	const saved = await attempt("Could not save the provider.", () =>
		put(`/api/provider-nodes/${providerId}`, formData),
	);
	if (!saved) return;
	showEditNodeModal.value = false;
	await Promise.all([loadNode(), loadConnections()]);
}

async function handleDeleteNode() {
	const confirmed = await confirmAction({
		title: "Delete provider",
		message: `Delete this ${isAnthropicCompatible.value ? "Anthropic" : "OpenAI"} compatible provider and its connections?`,
		confirmText: "Delete",
	});
	if (!confirmed) return;
	const deleted = await attempt("Could not delete the provider.", () =>
		del(`/api/provider-nodes/${providerId}`),
	);
	if (deleted) router.push("/dashboard/providers");
}

async function handleThinkingModeChange(event: Event) {
	const select = event.target as HTMLSelectElement;
	const mode = select.value;
	const saved = await settingsStore.patchSettingsEntry("providerThinking", providerId, () =>
		mode === "auto" ? {} : { mode },
	);
	if (!saved) select.value = thinkingMode.value;
}

async function handleRunOneByOneTest() {
	if (oneByOneRunning.value || connections.value.length === 0) return;

	const queuedState: Record<string, { state: string; error: string | null }> = {};
	for (const connection of connections.value) {
		queuedState[connection.id] = { state: "queued", error: null };
	}

	stopOneByOne = false;
	oneByOneRunning.value = true;
	oneByOneStopping.value = false;
	oneByOneCurrentConnectionId.value = null;
	oneByOneResults.value = queuedState;
	oneByOneSummary.value = {
		total: connections.value.length,
		completed: 0,
		passed: 0,
		failed: 0,
		stopped: false,
	};

	let passed = 0;
	let failed = 0;

	try {
		for (let index = 0; index < connections.value.length; index += 1) {
			if (stopOneByOne) {
				oneByOneSummary.value = {
					total: connections.value.length,
					completed: index,
					passed,
					failed,
					stopped: true,
				};
				break;
			}

			const connection = connections.value[index];
			oneByOneCurrentConnectionId.value = connection.id;
			oneByOneResults.value = {
				...oneByOneResults.value,
				[connection.id]: { state: "testing", error: null },
			};

			try {
				const res = await fetch(`/api/providers/${connection.id}/test`, { method: "POST" });
				const data = await res.json();
				const valid = !!data.valid;

				if (valid) {
					passed += 1;
				} else {
					failed += 1;
				}

				oneByOneResults.value = {
					...oneByOneResults.value,
					[connection.id]: {
						state: valid ? "success" : "failed",
						error: valid ? null : data.error || null,
					},
				};
			} catch (error) {
				failed += 1;
				oneByOneResults.value = {
					...oneByOneResults.value,
					[connection.id]: {
						state: "failed",
						error: (error as Error).message || "Test failed",
					},
				};
			}

			oneByOneSummary.value = {
				total: connections.value.length,
				completed: index + 1,
				passed,
				failed,
				stopped: false,
			};

			if (index < connections.value.length - 1) {
				await sleep(ONE_BY_ONE_DELAY_MS);
			}
		}
	} finally {
		oneByOneCurrentConnectionId.value = null;
		oneByOneRunning.value = false;
		oneByOneStopping.value = false;
		stopOneByOne = false;
	}
}

function handleStopOneByOneTest() {
	if (!oneByOneRunning.value) return;
	stopOneByOne = true;
	oneByOneStopping.value = true;
}

async function handleDelete(id: string) {
	const confirmed = await confirmAction({
		title: "Delete connection",
		message: "Delete this connection?",
		confirmText: "Delete",
	});
	if (confirmed) await removeConnections([id]);
}

async function handleBulkDelete() {
	const ids = [...selectedConnectionIds.value];
	const noun = `${ids.length} ${ids.length === 1 ? "connection" : "connections"}`;
	const confirmed = await confirmAction({
		title: `Delete ${noun}`,
		message: `Delete ${noun}? This cannot be undone.`,
		confirmText: "Delete",
	});
	if (confirmed) await removeConnections(ids);
}

function handleOAuthSuccess() {
	showOAuthModal.value = false;
	void loadConnections();
}

async function handleSaveApiKey(formData: Record<string, any>) {
	addConnectionError.value = "";
	try {
		await addConnection(formData);
		showAddApiKeyModal.value = false;
	} catch (error) {
		addConnectionError.value = (error as Error).message;
	}
}

async function handleUpdateConnection(formData: Record<string, any>) {
	const id = selectedConnection.value?.id;
	if (id && (await updateConnection(id, formData))) showEditModal.value = false;
}

const allSelected = computed(
	() =>
		connections.value.length > 0 &&
		selectedConnectionIds.value.length === connections.value.length,
);

function toggleSelectConnection(connectionId: string) {
	selectedConnectionIds.value = selectedConnectionIds.value.includes(connectionId)
		? selectedConnectionIds.value.filter((id) => id !== connectionId)
		: [...selectedConnectionIds.value, connectionId];
}

function toggleSelectAllConnections() {
	if (allSelected.value) {
		selectedConnectionIds.value = [];
		return;
	}
	selectedConnectionIds.value = connections.value.map((conn) => conn.id);
}

function closeBulkProxyModal() {
	if (bulkUpdatingProxy.value) return;
	showBulkProxyModal.value = false;
}

async function applyProxyAssignments(
	assignments: Array<{ connectionId: string; proxyPoolId: string | null }>,
) {
	bulkUpdatingProxy.value = true;
	for (const { connectionId, proxyPoolId } of assignments) {
		await updateConnection(connectionId, { proxyPoolId });
	}
	bulkUpdatingProxy.value = false;
	showBulkProxyModal.value = false;
}

function handleApplySinglePool(proxyPoolId: string | null) {
	const targets = connections.value.map((c) => ({ connectionId: c.id, proxyPoolId }));
	return applyProxyAssignments(targets);
}

function handleApplyOneToOne() {
	if (activePools.value.length === 0) {
		notify.warning("Add an active proxy pool first.");
		return;
	}
	const targets = connections.value.map((c, i) => ({
		connectionId: c.id,
		proxyPoolId: activePools.value[i % activePools.value.length].id,
	}));
	return applyProxyAssignments(targets);
}

function openEditModal(connection: Record<string, any>) {
	selectedConnection.value = connection;
	showEditModal.value = true;
}

function openAddApiKeyModal() {
	addConnectionError.value = "";
	showAddApiKeyModal.value = true;
}

function closeAddApiKeyModal() {
	addConnectionError.value = "";
	showAddApiKeyModal.value = false;
}

const allLlmModels = computed<Array<Record<string, any>>>(() =>
	models.value.filter((m) => {
		const k = getModelKind(m);
		return !k || k === "llm";
	}),
);
const disabledSet = computed(() => new Set(disabledModelIds.value));
const displayModels = computed(() => allLlmModels.value.filter((m) => !disabledSet.value.has(m.id)));
const disabledDisplayModels = computed(() =>
	allLlmModels.value.filter((m) => disabledSet.value.has(m.id)),
);
const customModelRows = computed(() =>
	getProviderCustomModelRows({
		customModels: customModels.value,
		modelAliases: modelAliases.value,
		providerAlias: providerStorageAlias.value,
		builtInModels: models.value as Array<{ id: string }>,
		type: "llm",
	}),
);

const activeModelIds = computed(() =>
	allLlmModels.value.map((m) => m.id).filter((id) => !disabledModelIds.value.includes(id)),
);

const suggestedNotAdded = computed(() => {
	const addedFullModels = new Set([
		...Object.values(modelAliases.value),
		...customModelRows.value.map((model) => model.fullModel),
	]);
	const hardcodedIds = new Set(models.value.map((m) => m.id));
	return suggestedModels.value.filter(
		(m) =>
			!addedFullModels.has(`${providerStorageAlias.value}/${m.id}`) && !hardcodedIds.has(m.id),
	);
});

const chinaLinkUrl = computed(() => {
	const link = testError.value.match(/https:\/\/opencode\.ai\/workspace\/[^\s"')]+/)?.[0];
	if (link) return link.endsWith("/go") ? link : `${link}/go`;
	const workspace = testError.value.match(/wrk_[0-9A-Za-z]+/)?.[0];
	return workspace ? `https://opencode.ai/workspace/${workspace}/go` : "https://opencode.ai";
});
const showChinaLink = computed(() =>
	/RegionError|hosted in China|regionNotAllowed/i.test(testError.value),
);

function getHeaderIconPath(): string | null {
	return getProviderIconSrc(providerInfo.value?.id);
}

function onHeaderImgError() {
	if (providerInfo.value) markProviderIconMissing(providerInfo.value.id);
	headerImgError.value = true;
}

async function handleAddModel(modelId: string, caps: Record<string, any>) {
	if (await addModels([modelId], caps)) showAddCustomModel.value = false;
}

onMounted(() => {
	void loadConnections();
	void loadNode();
	void loadCustomModels();
	void fetchDisabledModels();
});

onBeforeUnmount(() => {
	stopOneByOne = true;
});

// Runs once the connections are in, and again when the account behind the list
// changes.
watch(
	() => [loading.value, catalogConnection.value?.id, catalogConnection.value?.updatedAt],
	([isLoading]) => {
		if (isLoading) return;
		void loadModels();
		void loadSuggestedModels();
	},
);

// Drop selections whose connection no longer exists.
watch(connections, () => {
	selectedConnectionIds.value = selectedConnectionIds.value.filter((id) =>
		connections.value.some((conn) => conn.id === id),
	);
});
</script>

<template>
  <div v-if="loading" class="flex flex-col gap-8">
    <CardSkeleton />
    <CardSkeleton />
  </div>

  <div v-else-if="!providerInfo" class="text-center py-20">
    <p class="text-text-muted">Provider not found</p>
    <RouterLink to="/dashboard/providers" class="text-primary mt-4 inline-block">
      Back to Providers
    </RouterLink>
  </div>

  <div v-else class="flex min-w-0 flex-col gap-6 px-1 sm:gap-8 sm:px-0">
    <!-- Header -->
    <div class="min-w-0">
      <RouterLink
        to="/dashboard/providers"
        class="inline-flex items-center gap-1 text-sm text-text-muted hover:text-primary transition-colors mb-4"
      >
        <AppIcon name="arrow_back" class="text-lg" />
        Back to Providers
      </RouterLink>
      <div class="flex min-w-0 items-center gap-3 sm:gap-4">
        <div
          class="flex size-12 shrink-0 items-center justify-center rounded-lg"
          :style="{ backgroundColor: `${providerInfo.color}15` }"
        >
          <span
            v-if="headerImgError || !getHeaderIconPath()"
            class="text-sm font-bold"
            :style="{ color: providerInfo.color }"
          >{{ providerInfo.textIcon || providerInfo.id.slice(0, 2).toUpperCase() }}</span>
          <img
            v-else
            :src="getHeaderIconPath() || undefined"
            :alt="providerInfo.name"
            width="48"
            height="48"
            class="max-h-12 max-w-12 rounded-lg object-contain"
            loading="lazy"
            decoding="async"
            @error="onHeaderImgError"
          />
        </div>
        <div class="min-w-0">
          <div class="flex items-center gap-3 flex-wrap">
            <h2 class="truncate text-2xl font-semibold tracking-tight sm:text-3xl">{{ providerInfo.name }}</h2>
            <a
              v-if="providerInfo.notice?.apiKeyUrl || providerInfo.notice?.signupUrl || providerInfo.website"
              :href="providerInfo.notice?.apiKeyUrl || providerInfo.notice?.signupUrl || providerInfo.website"
              target="_blank"
              rel="noopener noreferrer"
              class="text-xs text-primary hover:underline inline-flex items-center gap-1"
            >
              <AppIcon name="open_in_new" class="text-sm" />
              {{ providerInfo.notice?.apiKeyUrl ? "Get API Key" : "Sign up / Learn more" }}
            </a>
          </div>
          <p class="text-text-muted">
            {{ connections.length }} connection{{ connections.length === 1 ? "" : "s" }}
          </p>
        </div>
      </div>
    </div>

    <div
      v-if="providerInfo.deprecated"
      class="flex items-center gap-2 px-3 py-2 rounded-lg bg-yellow-500/10 border border-yellow-500/30"
    >
      <AppIcon name="warning" class="text-[16px] text-yellow-500 mt-0.5 shrink-0" />
      <p class="text-xs text-red-800 dark:text-yellow-400 leading-relaxed">{{ providerInfo.deprecationNotice }}</p>
    </div>

    <div
      v-if="providerInfo.notice?.text && !providerInfo.deprecated"
      class="flex flex-col gap-2 rounded-lg border border-blue-500/30 bg-blue-500/10 px-3 py-2 sm:flex-row sm:items-center"
    >
      <AppIcon name="info" class="text-[16px] text-blue-500 shrink-0" />
      <p class="min-w-0 flex-1 text-xs leading-relaxed text-blue-800 dark:text-blue-300">{{ providerInfo.notice.text }}</p>
      <a
        v-if="providerInfo.notice.apiKeyUrl"
        :href="providerInfo.notice.apiKeyUrl"
        target="_blank"
        rel="noopener noreferrer"
        class="inline-flex justify-center rounded bg-blue-700 px-2 py-1 text-xs font-medium text-white transition-colors hover:bg-blue-800 sm:py-0.5"
      >
        Get API Key →
      </a>
    </div>

    <Card v-if="isCompatible && providerNode">
      <div class="mb-4 flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div class="min-w-0">
          <h2 class="text-lg font-semibold">{{ isAnthropicCompatible ? "Anthropic Compatible Details" : "OpenAI Compatible Details" }}</h2>
          <p class="break-all text-sm text-text-muted">
            {{ isAnthropicCompatible ? "Messages API" : (providerNode.apiType === "responses" ? "Responses API" : "Chat Completions") }} · {{ (providerNode.baseUrl || "").replace(/\/$/, "") }}/{{ isAnthropicCompatible ? "messages" : (providerNode.apiType === "responses" ? "responses" : "chat/completions") }}
          </p>
        </div>
        <div class="grid grid-cols-1 gap-2 sm:flex sm:items-center">
          <Button size="sm" icon="add" class="w-full sm:w-auto" @click="openAddApiKeyModal">
            Add API Key
          </Button>
          <Button
            size="sm"
            variant="secondary"
            icon="edit"
            class="w-full sm:w-auto"
            @click="showEditNodeModal = true"
          >
            Edit
          </Button>
          <Button
            size="sm"
            variant="secondary"
            icon="delete"
            class="w-full sm:w-auto"
            @click="handleDeleteNode"
          >
            Delete
          </Button>
        </div>
      </div>
    </Card>

    <!-- Connections -->
    <NoAuthProxyCard v-if="isFreeNoAuth" :provider-id="providerId" />
    <Card v-else>
      <div class="mb-4 flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 class="text-lg font-semibold">Connections</h2>
        <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:gap-4">
          <Button
            v-if="connections.length > 0 && proxyPools.length > 0"
            size="sm"
            variant="secondary"
            icon="lan"
            @click="showBulkProxyModal = true"
          >
            Apply Proxy
          </Button>
          <template v-if="connections.length > 0">
            <Button
              v-if="selectedConnectionIds.length > 0"
              size="sm"
              variant="danger"
              icon="delete"
              @click="handleBulkDelete"
            >
              Delete Selected ({{ selectedConnectionIds.length }})
            </Button>
            <Button
              size="sm"
              variant="secondary"
              icon="sync"
              :disabled="oneByOneRunning"
              @click="handleRunOneByOneTest"
            >
              {{ oneByOneRunning ? "Testing Connection One-by-One..." : "Test Connection One-by-One" }}
            </Button>
            <Button
              v-if="oneByOneRunning"
              size="sm"
              variant="ghost"
              icon="stop"
              :disabled="oneByOneStopping"
              @click="handleStopOneByOneTest"
            >
              {{ oneByOneStopping ? "Stopping..." : "Stop" }}
            </Button>
          </template>
          <!-- Round Robin toggle -->
          <div class="flex flex-wrap items-center gap-2">
            <span class="text-xs text-text-muted font-medium">Round Robin</span>
            <Toggle aria-label="Round-robin account selection"
              :model-value="roundRobin"
              @update:model-value="setRoundRobin"
            />
            <div v-if="roundRobin" class="flex items-center gap-1.5">
              <label :for="stickyLimitId" class="text-xs text-text-muted">Sticky:</label>
              <input
                :id="stickyLimitId"
                type="number"
                min="1"
                :value="stickyLimit"
                placeholder="1"
                class="w-14 px-2 py-1 text-xs border border-border rounded-md bg-surface focus:outline-none focus:border-primary"
                @change="setStickyLimit(($event.target as HTMLInputElement).value)"
              />
            </div>
          </div>
        </div>
      </div>

      <div
        v-if="connections.length === 0"
        class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between"
      >
        <div class="flex items-center gap-3">
          <div class="inline-flex items-center justify-center w-9 h-9 rounded-full bg-primary/10 text-primary shrink-0">
            <AppIcon :name="isOAuth ? 'lock' : 'key'" class="text-[18px]" />
          </div>
          <div class="min-w-0">
            <p class="text-sm text-text-muted">No connections yet</p>
            <p v-if="hasDualAuthModes" class="text-xs text-text-muted">
              Choose OAuth or API Key.
            </p>
          </div>
        </div>
        <div class="flex gap-2">
          <template v-if="hasDualAuthModes">
            <Button size="sm" icon="lock" variant="secondary" @click="showOAuthModal = true">
              OAuth
            </Button>
            <Button size="sm" icon="key" @click="openAddApiKeyModal">
              API Key
            </Button>
          </template>
          <template v-else>
            <Button
              v-if="providerId === 'codex'"
              size="sm"
              icon="playlist_add"
              variant="secondary"
              @click="showBulkImportCodex = true"
            >
              Bulk Add
            </Button>
            <Button size="sm" icon="add" @click="triggerAddConnection">
              {{ isCompatible ? "Add API Key" : "Add Connection" }}
            </Button>
          </template>
        </div>
      </div>

      <template v-else>
        <div
          v-if="oneByOneSummary"
          class="mb-4 rounded-lg border border-black/10 bg-black/2 px-3 py-2 text-xs text-text-muted dark:border-white/10 dark:bg-white/3"
        >
          <div class="flex flex-wrap items-center gap-3">
            <span>Total: {{ oneByOneSummary.total }}</span>
            <span>Completed: {{ oneByOneSummary.completed }}</span>
            <span>Passed: {{ oneByOneSummary.passed }}</span>
            <span>Failed: {{ oneByOneSummary.failed }}</span>
            <span v-if="oneByOneSummary.stopped" class="text-amber-600 dark:text-amber-400">Stopped</span>
            <span v-if="oneByOneRunning && oneByOneCurrentConnectionId">
              Running: {{ connections.find((conn) => conn.id === oneByOneCurrentConnectionId)?.name || oneByOneCurrentConnectionId }}
            </span>
          </div>
        </div>
        <div
          v-if="connections.length > 0"
          class="mb-3 flex items-center gap-2 border-b border-black/3 pb-2 dark:border-white/3"
        >
          <label class="flex cursor-pointer items-center gap-1.5 text-xs text-text-muted hover:text-primary">
            <input
              type="checkbox"
              :checked="allSelected"
              class="h-3.5 w-3.5 rounded border-gray-300 text-primary focus:ring-primary"
              @change="toggleSelectAllConnections"
            />
            Select All
          </label>
        </div>

        <div class="flex min-w-0 flex-col divide-y divide-black/3 dark:divide-white/3 max-h-125 overflow-y-auto pr-1">
          <div v-for="(conn, index) in connections" :key="conn.id" class="flex min-w-0 items-stretch">
            <div class="flex shrink-0 items-center pl-1 sm:pl-2">
              <input
                type="checkbox"
                :checked="selectedConnectionIds.includes(conn.id)"
                :aria-label="`Select ${conn.name || 'connection'}`"
                class="h-4 w-4 rounded border-gray-300 text-primary focus:ring-primary"
                @change="toggleSelectConnection(conn.id)"
              />
            </div>
            <div class="flex-1 min-w-0">
              <ConnectionRow
                :connection="conn"
                :proxy-pools="proxyPools"
                :is-o-auth="isOAuth"
                :is-first="index === 0"
                :is-last="index === connections.length - 1"
                :one-by-one-status="oneByOneResults[conn.id] || null"
                @move-up="moveUp(index)"
                @move-down="moveUp(index + 1)"
                @toggle-active="(isActive: boolean) => updateConnection(conn.id, { isActive })"
                @update-proxy="(proxyPoolId: string | null) => updateConnection(conn.id, { proxyPoolId })"
                @edit="openEditModal(conn)"
                @delete="handleDelete(conn.id)"
              />
            </div>
          </div>
        </div>

        <div v-if="!isCompatible" class="mt-4 grid grid-cols-1 gap-2 sm:flex">
          <Button
            v-if="providerId === 'codex'"
            size="sm"
            icon="playlist_add"
            variant="secondary"
            title="Bulk import codex accounts from JSON"
            class="w-full sm:w-auto"
            @click="showBulkImportCodex = true"
          >
            Bulk Add
          </Button>
          <template v-if="hasDualAuthModes">
            <Button
              size="sm"
              icon="lock"
              variant="secondary"
              class="w-full sm:w-auto"
              @click="showOAuthModal = true"
            >
              OAuth
            </Button>
            <Button size="sm" icon="key" class="w-full sm:w-auto" @click="openAddApiKeyModal">
              API Key
            </Button>
          </template>
          <Button v-else size="sm" icon="add" class="w-full sm:w-auto" @click="triggerAddConnection">
            Add
          </Button>
        </div>
      </template>
    </Card>

    <!-- Custom Headers -->
    <CustomHeadersCard v-if="!isCompatible" :provider-id="providerId" />

    <!-- Models -->
    <Card>
      <div class="mb-4 flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
        <div class="flex items-center gap-3">
          <h2 class="text-lg font-semibold">Available Models</h2>
          <select
            v-if="providerThinkingLevels"
            :value="thinkingMode"
            aria-label="Thinking mode"
            title="Appends (level) suffix to copied model names"
            class="rounded-md border border-border bg-surface px-2 py-1 text-xs focus:border-primary focus:outline-none"
            @change="handleThinkingModeChange"
          >
            <option v-for="opt in thinkingOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
          </select>
        </div>
        <div v-if="!isCompatible" class="flex flex-wrap items-center gap-2">
          <template v-if="catalogConnection">
            <span v-if="modelSyncedAt" class="text-xs text-text-muted">
              Last sync {{ new Date(modelSyncedAt).toLocaleString() }}
            </span>
            <Button size="sm" variant="secondary" icon="refresh" :disabled="syncingModels" @click="loadModels(true)">
              {{ syncingModels ? "Syncing..." : "Refresh" }}
            </Button>
          </template>
          <Button
            v-if="disabledModelIds.length > 0"
            size="sm"
            variant="secondary"
            icon="restart_alt"
            @click="enableModels()"
          >
            Enable All
          </Button>
          <Button
            v-if="activeModelIds.length > 0"
            size="sm"
            variant="secondary"
            icon="block"
            @click="handleDisableAll(activeModelIds)"
          >
            Disable All
          </Button>
        </div>
      </div>
      <p v-if="modelSyncError" role="status" class="mb-3 text-xs text-red-500 wrap-break-word">{{ modelSyncError }}</p>
      <div v-if="testError" class="mb-3">
        <p class="text-xs text-red-500 wrap-break-word">{{ testError }}</p>
        <div v-if="showChinaLink" class="mt-1.5">
          <a
            :href="chinaLinkUrl"
            target="_blank"
            rel="noreferrer"
            class="inline-flex items-center gap-1 rounded-md bg-amber-500/10 px-2 py-0.5 text-xs font-medium text-amber-600 hover:bg-amber-500/20 dark:text-amber-400 transition-colors"
          >
            <span>Allow China-hosted models</span>
            <AppIcon name="open_in_new" class="text-[13px]" />
          </a>
        </div>
      </div>

      <CompatibleModelsSection
        v-if="isCompatible"
        :provider-storage-alias="providerStorageAlias"
        :provider-display-alias="providerDisplayAlias"
        :model-aliases="modelAliases"
        :custom-models="customModels"
        :copied="copied"
        :connections="connections"
        :is-anthropic="isAnthropicCompatible"
        @copy="copy"
        :test-results="testResults"
        :testing-model-ids="testingModelIds"
        @delete-alias="removeAlias"
        @add-models="addModels"
        @delete-custom-model="removeModel"
        @test-model="testModel"
      />

      <div v-else class="flex flex-wrap gap-3">
        <!-- Custom models first -->
        <ModelRow
          v-for="model in customModelRows"
          :key="`${model.source}-${model.fullModel}`"
          :model="{ id: model.id, name: model.name }"
          :full-model="`${providerDisplayAlias}/${model.id}`"
          :copied="copied"
          :test-status="testResults[model.id]"
          :is-testing="testingModelIds.has(model.id)"
          :caps="getCaps(`${providerId}/${model.id}`)"
          :thinking-suffix="resolveThinkingSuffix(model.id)"
          is-custom
          :is-free="false"
          @copy="copy"
          @remove="model.source === 'custom' ? removeModel(model.id) : removeAlias(model.alias)"
          @test="testModel(model.id)"
        />

        <ModelRow
          v-for="model in displayModels"
          :key="model.id"
          :model="model"
          :full-model="`${providerDisplayAlias}/${model.id}`"
          :copied="copied"
          :test-status="testResults[model.id]"
          :is-testing="testingModelIds.has(model.id)"
          :is-free="model.isFree"
          :has-disable="true"
          :caps="capsFor(model.id)"
          :thinking-suffix="resolveThinkingSuffix(model.id)"
          @copy="copy"
          @test="testModel(model.id)"
          @disable="disableModels([model.id])"
        />

        <!-- Add model button — inline, same style as model chips -->
        <button
          type="button"
          class="flex w-full items-center justify-center gap-1.5 rounded-lg border border-dashed border-primary/40 px-3 py-2 text-xs text-primary transition-colors hover:border-primary hover:bg-primary/5 sm:w-auto"
          @click="showAddCustomModel = true"
        >
          <AppIcon name="add" class="text-sm" />
          Add Model
        </button>

        <!-- Suggested models from provider API — show only models not yet added -->
        <div v-if="suggestedNotAdded.length > 0" class="w-full mt-2">
          <p class="text-xs text-text-muted mb-2">Free models with at least 200k context:</p>
          <div class="flex flex-wrap gap-2">
            <button
              v-for="m in suggestedNotAdded"
              :key="m.id"
              type="button"
              class="flex items-center gap-1 px-2.5 py-1.5 rounded-lg border border-black/10 dark:border-white/10 text-xs text-text-muted hover:text-primary hover:border-primary/40 hover:bg-primary/5 transition-colors"
              :title="`${m.name} · ${(m.contextLength / 1000).toFixed(0)}k ctx`"
              @click="addModels([m.id])"
            >
              <AppIcon name="add" class="text-[13px]" />
              {{ m.id.split("/").pop() }}
            </button>
          </div>
        </div>

        <!-- Disabled models — restorable -->
        <div v-if="disabledDisplayModels.length > 0" class="w-full mt-2">
          <p class="text-xs text-text-muted mb-2">Disabled models ({{ disabledDisplayModels.length }}):</p>
          <div class="flex flex-wrap gap-2">
            <button
              v-for="m in disabledDisplayModels"
              :key="m.id"
              type="button"
              class="flex items-center gap-1 px-2.5 py-1.5 rounded-lg border border-dashed border-black/10 dark:border-white/10 text-xs text-text-muted hover:text-primary hover:border-primary/40 hover:bg-primary/5 transition-colors"
              title="Restore model"
              @click="enableModels(m.id)"
            >
              <AppIcon name="add" class="text-[13px]" />
              {{ m.id }}
            </button>
          </div>
        </div>
      </div>
    </Card>

    <!-- Bulk proxy assignment modal -->
    <Modal
      :is-open="showBulkProxyModal"
      :title="`Apply Proxy (${connections.length} connections)`"
      @close="closeBulkProxyModal"
    >
      <div class="flex flex-col gap-3">
        <div class="flex flex-col">
          <button
            type="button"
            :disabled="bulkUpdatingProxy || activePools.length === 0"
            class="flex items-center gap-2 rounded-lg px-3 py-2 text-left transition-colors hover:bg-black/4 dark:hover:bg-white/4 disabled:cursor-not-allowed disabled:opacity-50"
            @click="handleApplyOneToOne"
          >
            <AppIcon name="sync_alt" class="text-text-muted text-[18px]" />
            <span class="text-sm text-text-main">One-to-one (rotate)</span>
          </button>
          <button
            type="button"
            :disabled="bulkUpdatingProxy"
            class="flex items-center gap-2 rounded-lg px-3 py-2 text-left transition-colors hover:bg-black/4 dark:hover:bg-white/4 disabled:cursor-not-allowed disabled:opacity-50"
            @click="handleApplySinglePool(null)"
          >
            <AppIcon name="link_off" class="text-text-muted text-[18px]" />
            <span class="text-sm text-text-main">None (unbind all)</span>
          </button>
          <button
            v-for="pool in proxyPools"
            :key="pool.id"
            type="button"
            :disabled="bulkUpdatingProxy || pool.isActive !== true"
            class="flex items-center gap-2 rounded-lg px-3 py-2 text-left transition-colors hover:bg-black/4 dark:hover:bg-white/4 disabled:cursor-not-allowed disabled:opacity-50"
            @click="handleApplySinglePool(pool.id)"
          >
            <AppIcon name="lan" class="text-text-muted text-[18px]" />
            <span class="truncate text-sm text-text-main">{{ pool.name }}</span>
            <span v-if="pool.isActive !== true" class="text-[10px] text-text-muted">(inactive)</span>
          </button>
        </div>

        <p v-if="bulkUpdatingProxy" class="text-xs text-text-muted">Applying...</p>

        <Button variant="ghost" full-width :disabled="bulkUpdatingProxy" @click="closeBulkProxyModal">
          Cancel
        </Button>
      </div>
    </Modal>

    <!-- Modals -->
    <OAuthModal
      :is-open="showOAuthModal"
      :provider="providerId"
      :provider-info="providerInfo"
      @success="handleOAuthSuccess"
      @close="showOAuthModal = false"
    />

    <AddApiKeyModal
      :is-open="showAddApiKeyModal"
      :provider="providerId"
      :provider-name="providerInfo.name"
      :is-compatible="isCompatible"
      :is-anthropic="isAnthropicCompatible"
      :proxy-pools="proxyPools"
      :error="addConnectionError"
      :existing-names="connections.map((c) => c.name).filter(Boolean)"
      @save="handleSaveApiKey"
      @bulk-done="loadConnections"
      @close="closeAddApiKeyModal"
    />
    <EditConnectionModal
      :is-open="showEditModal"
      :connection="selectedConnection"
      :proxy-pools="proxyPools"
      @save="handleUpdateConnection"
      @close="showEditModal = false"
    />
    <EditCompatibleNodeModal
      v-if="isCompatible"
      :is-open="showEditNodeModal"
      :node="providerNode"
      :is-anthropic="isAnthropicCompatible"
      @save="handleUpdateNode"
      @close="showEditNodeModal = false"
    />
    <AddCustomModelModal
      v-if="!isCompatible"
      :is-open="showAddCustomModel"
      :provider-alias="providerStorageAlias"
      :provider-display-alias="providerDisplayAlias"
      @save="handleAddModel"
      @close="showAddCustomModel = false"
    />

    <BulkImportCodexModal
      v-if="providerId === 'codex'"
      :is-open="showBulkImportCodex"
      @close="showBulkImportCodex = false"
      @success="loadConnections"
    />

  </div>
</template>
