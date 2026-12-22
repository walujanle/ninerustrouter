<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { useProviders } from "@/constants/providers";
import { useHeaderSearchStore } from "@/stores/headerSearch";
import { useNotificationStore } from "@/stores/notification";
import { getErrorCode, getRelativeTime } from "@/utils";
import { sortProviderCards } from "@/utils/providerCards";
import AddCompatibleModal from "./providers/components/AddCompatibleModal.vue";
import ProviderCard from "./providers/components/ProviderCard.vue";

const STATUS_FILTER_OPTIONS = [
	{ value: "all", label: "All" },
	{ value: "active", label: "Active" },
	{ value: "inactive", label: "Inactive" },
	{ value: "none", label: "No connection" },
];

// noAuth providers (e.g. free proxies) are always usable even though they
// never have a stored connection record, so they never fall into "none".
function getConnectionStatus(
	stats: Record<string, any> | null | undefined,
	isNoAuth = false,
): string {
	if (isNoAuth) return "active";
	if (!stats || stats.total === 0) return "none";
	return stats.allDisabled ? "inactive" : "active";
}

function matchesStatusFilter(
	statusFilter: string,
	stats: Record<string, any> | null | undefined,
	isNoAuth = false,
): boolean {
	if (statusFilter === "all") return true;
	return getConnectionStatus(stats, isNoAuth) === statusFilter;
}

const APIKEY_INITIAL_VISIBLE = 20;

const {
	OAUTH_PROVIDERS,
	FREE_PROVIDERS,
	FREE_TIER_PROVIDERS,
	APIKEY_PROVIDERS,
} = useProviders();

const connections = ref<Array<Record<string, any>>>([]);
const providerNodes = ref<Array<Record<string, any>>>([]);
const loading = ref(true);
const showAllApikey = ref(false);
const showAddCompatibleModal = ref(false);
const showAddAnthropicCompatibleModal = ref(false);
const testingMode = ref<string | null>(null);
const testResults = ref<Record<string, any> | null>(null);
const statusFilter = ref("all");

const notify = useNotificationStore();
const headerSearch = useHeaderSearchStore();

const searchQuery = computed(() => headerSearch.query.trim().toLowerCase());
const requests = new AbortController();

onMounted(() => {
	headerSearch.register("Search providers...");
	fetchData();
});

onBeforeUnmount(() => {
	requests.abort();
	headerSearch.unregister();
});

function matchSearch(name: string | undefined): boolean {
	if (!searchQuery.value) return true;
	if (!name) return false;
	return name.toLowerCase().includes(searchQuery.value);
}

function getConnectionErrorTag(connection: Record<string, any> | null): string | null {
	if (!connection) return null;

	const explicitType = connection.lastErrorType;
	if (explicitType === "runtime_error") return "RUNTIME";
	if (
		explicitType === "upstream_auth_error" ||
		explicitType === "auth_missing" ||
		explicitType === "token_refresh_failed" ||
		explicitType === "token_expired"
	)
		return "AUTH";
	if (explicitType === "upstream_rate_limited") return "429";
	if (explicitType === "upstream_unavailable") return "5XX";
	if (explicitType === "network_error") return "NET";

	const numericCode = Number(connection.errorCode);
	if (Number.isFinite(numericCode) && numericCode >= 400) return String(numericCode);

	const fromMessage = getErrorCode(connection.lastError);
	if (fromMessage === "401" || fromMessage === "403") return "AUTH";
	if (fromMessage && fromMessage !== "ERR") return fromMessage;

	const msg = (connection.lastError || "").toLowerCase();
	if (
		msg.includes("runtime") ||
		msg.includes("not runnable") ||
		msg.includes("not installed")
	)
		return "RUNTIME";
	if (
		msg.includes("invalid api key") ||
		msg.includes("token invalid") ||
		msg.includes("revoked") ||
		msg.includes("unauthorized")
	)
		return "AUTH";

	return "ERR";
}

// Filtering and sorting reuse the same provider groups for the current snapshot.
const byProvider = computed(() => {
	const groups = new Map<string, Record<string, any>[]>();
	for (const connection of connections.value) {
		const group = groups.get(connection.provider);
		if (group) group.push(connection);
		else groups.set(connection.provider, [connection]);
	}
	return groups;
});

function getProviderStats(providerId: string, authType: string | string[]) {
	const authTypes = Array.isArray(authType) ? authType : [authType];
	const providerConnections = (byProvider.value.get(providerId) ?? []).filter(
		(c) => authTypes.includes(c.authType),
	);

	const getEffectiveStatus = (conn: Record<string, any>) => {
		const isCooldown = Object.entries(conn).some(
			([k, v]) =>
				k.startsWith("modelLock_") && v && new Date(v as string).getTime() > Date.now(),
		);
		return conn.testStatus === "unavailable" && !isCooldown
			? "active"
			: conn.testStatus;
	};

	const connectedAccounts = providerConnections.filter((c) => {
		const status = getEffectiveStatus(c);
		return status === "active" || status === "success";
	});
	const connected = connectedAccounts.length;
	const hasActiveConnection = connectedAccounts.some((c) => c.isActive !== false);

	const errorConns = providerConnections.filter((c) => {
		const status = getEffectiveStatus(c);
		return status === "error" || status === "expired" || status === "unavailable";
	});

	const error = errorConns.length;
	const total = providerConnections.length;
	const allDisabled =
		total > 0 && providerConnections.every((c) => c.isActive === false);

	const latestError = [...errorConns].sort(
		(a, b) =>
			new Date(b.lastErrorAt || 0).getTime() - new Date(a.lastErrorAt || 0).getTime(),
	)[0];
	const errorCode = latestError ? getConnectionErrorTag(latestError) : null;
	const errorTime = latestError?.lastErrorAt
		? getRelativeTime(latestError.lastErrorAt)
		: null;

	return { connected, hasActiveConnection, error, total, errorCode, errorTime, allDisabled };
}

function matchStatus(
	stats: Record<string, any>,
	isNoAuth?: boolean,
): boolean {
	return matchesStatusFilter(statusFilter.value, stats, isNoAuth);
}

async function fetchData() {
	try {
		const [connectionsRes, nodesRes] = await Promise.all([
			fetch("/api/providers", { signal: requests.signal }),
			fetch("/api/provider-nodes", { signal: requests.signal }),
		]);
		const connectionsData = await connectionsRes.json();
		const nodesData = await nodesRes.json();
		if (connectionsRes.ok) connections.value = connectionsData.connections || [];
		if (nodesRes.ok) providerNodes.value = nodesData.nodes || [];
	} catch {
		if (!requests.signal.aborted) notify.error("Could not load provider connections.");
	} finally {
		loading.value = false;
	}
}

// Toggle all connections for a provider on/off. authType may be a single
// string or an array.
async function handleToggleProvider(
	providerId: string,
	authType: string | string[],
	newActive: boolean,
) {
	const authTypes = Array.isArray(authType) ? authType : [authType];
	const matches = (c: Record<string, any>) =>
		c.provider === providerId && authTypes.includes(c.authType);
	const providerConns = connections.value.filter(matches);
	connections.value = connections.value.map((c) =>
		matches(c) ? { ...c, isActive: newActive } : c,
	);
	await Promise.allSettled(
		providerConns.map((c) =>
			fetch(`/api/providers/${c.id}`, {
				method: "PUT",
				headers: { "Content-Type": "application/json" },
				body: JSON.stringify({ isActive: newActive }),
			}),
		),
	);
}

async function handleBatchTest(mode: string, providerId: string | null = null) {
	if (testingMode.value) return;
	testingMode.value = mode === "provider" ? providerId : mode;
	testResults.value = null;
	try {
		const res = await fetch("/api/providers/test-batch", {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ mode, providerId }),
		});
		const data = await res.json();
		testResults.value = data;
		if (data.summary) {
			const { passed, failed, total } = data.summary;
			if (failed === 0) notify.success(`All ${total} tests passed`);
			else notify.warning(`${passed}/${total} passed, ${failed} failed`);
		}
	} catch {
		testResults.value = { error: "Test request failed" };
		notify.error("Provider test failed");
	} finally {
		testingMode.value = null;
	}
}

// Dual-auth providers (oauth + apikey) store API keys as authType "apikey"
// (and sometimes "api_key"). Card stats must count both so totals match detail.
function dualAuthTypes(
	info: Record<string, any> | undefined,
	key: string,
): string | string[] {
	const modes = info?.authModes;
	// Free-tier and API-key providers default to supporting apikey even when the
	// registry entry omits authModes (e.g. deepseek, mistral, nvidia) — otherwise
	// their apikey connections are invisible on the grid card.
	if (!Array.isArray(modes)) {
		return key in FREE_TIER_PROVIDERS || key in APIKEY_PROVIDERS
			? ["oauth", "apikey", "api_key"]
			: "oauth";
	}
	if (!modes.includes("apikey")) return "oauth";
	return ["oauth", "apikey", "api_key"];
}

const compatibleProviders = computed(() =>
	providerNodes.value
		.filter((node) => node.type === "openai-compatible")
		.map((node) => ({
			id: node.id,
			name: node.name || "OpenAI Compatible",
			color: "#10A37F",
			textIcon: "OC",
			apiType: node.apiType,
		})),
);

const anthropicCompatibleProviders = computed(() =>
	providerNodes.value
		.filter((node) => node.type === "anthropic-compatible")
		.map((node) => ({
			id: node.id,
			name: node.name || "Anthropic Compatible",
			color: "#D97757",
			textIcon: "AC",
		})),
);

interface ProviderCardData {
	key: string;
	info: Record<string, any>;
	authTypes: string | string[];
	stats: ReturnType<typeof getProviderStats>;
	apiKey: boolean;
}

/** The cards of one provider table that match the search and status filters. */
function getCards(
	entries: Array<[string, Record<string, any>]>,
	authTypesOf: (info: Record<string, any>, key: string) => string | string[],
	{ apiKey = false, llmOnly = false } = {},
): ProviderCardData[] {
	return entries
		.filter(
			([, info]) =>
				!info.hidden &&
				matchSearch(info.name) &&
				(!llmOnly || (info.serviceKinds ?? ["llm"]).includes("llm")),
		)
		.map(([key, info]) => {
			const authTypes = authTypesOf(info, key);
			return { key, info, authTypes, apiKey, stats: getProviderStats(key, authTypes) };
		})
		.filter(({ info, stats }) => matchStatus(stats, info.noAuth));
}

const customCards = computed(() =>
	sortProviderCards(
		getCards(
			[...compatibleProviders.value, ...anthropicCompatibleProviders.value].map(
				(info) => [info.id, info],
			),
			() => "apikey",
			{ apiKey: true },
		),
	),
);

const oauthCards = computed(() =>
	sortProviderCards(getCards(Object.entries(OAUTH_PROVIDERS), dualAuthTypes)),
);

const freeCards = computed(() =>
	sortProviderCards([
		...getCards(Object.entries(FREE_PROVIDERS), dualAuthTypes),
		...getCards(Object.entries(FREE_TIER_PROVIDERS), dualAuthTypes, {
			apiKey: true,
			llmOnly: true,
		}),
	]),
);

const apikeyCards = computed(() =>
	sortProviderCards(
		getCards(Object.entries(APIKEY_PROVIDERS), dualAuthTypes, {
			apiKey: true,
			llmOnly: true,
		}),
	),
);

const isApikeySearching = computed(
	() => !!searchQuery.value || statusFilter.value !== "all",
);
const visibleApikeyCards = computed(() =>
	isApikeySearching.value || showAllApikey.value
		? apikeyCards.value
		: apikeyCards.value.slice(0, APIKEY_INITIAL_VISIBLE),
);
const hiddenApikeyCount = computed(
	() => apikeyCards.value.length - APIKEY_INITIAL_VISIBLE,
);

const hasAnyResult = computed(() =>
	[oauthCards, freeCards, apikeyCards, customCards].some(
		(cards) => cards.value.length > 0,
	),
);

function onCompatibleCreated(node: Record<string, any>, variant: "openai" | "anthropic") {
	providerNodes.value = [...providerNodes.value, node];
	if (variant === "openai") showAddCompatibleModal.value = false;
	else showAddAnthropicCompatibleModal.value = false;
}

const testModeLabel = computed(() => {
	const mode = testResults.value?.mode;
	const labels: Record<string, string> = {
		oauth: "OAuth",
		free: "Free",
		apikey: "API Key",
		provider: "Provider",
		all: "All",
	};
	return labels[mode] || mode;
});
</script>

<template>
  <div v-if="loading" class="flex flex-col gap-8">
    <CardSkeleton />
    <CardSkeleton />
  </div>

  <div v-else class="flex min-w-0 flex-col gap-6 px-1 sm:px-0">
    <div class="flex items-center justify-end">
      <select
        v-model="statusFilter"
        class="h-8 rounded-lg border border-black/10 bg-black/2 px-2 text-xs text-text-primary outline-none focus-visible:ring-2 focus-visible:ring-primary/40 transition-colors hover:bg-black/5 dark:border-white/10 dark:bg-white/3 dark:hover:bg-white/10"
        aria-label="Filter providers by connection status"
      >
        <option v-for="option in STATUS_FILTER_OPTIONS" :key="option.value" :value="option.value">
          {{ option.label }}
        </option>
      </select>
    </div>

    <div v-if="!hasAnyResult" class="text-center py-8 border border-dashed border-border rounded-xl">
      <AppIcon name="search_off" class="text-[32px] text-text-muted mb-2" />
      <p class="text-text-muted text-sm">No providers match your search or filters</p>
    </div>

    <!-- Custom Providers (OpenAI/Anthropic Compatible) — dynamic -->
    <div class="flex flex-col gap-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 class="text-lg font-semibold">Custom providers</h2>
        <div class="grid gap-2 sm:flex sm:flex-wrap">
          <Button icon="add" @click="showAddAnthropicCompatibleModal = true">Add Anthropic compatible</Button>
          <Button variant="outline" icon="add" @click="showAddCompatibleModal = true">Add OpenAI compatible</Button>
        </div>
      </div>
      <div
        v-if="customCards.length === 0"
        class="flex items-center justify-center gap-2 p-4 border border-dashed border-border rounded-xl text-text-muted text-sm"
      >
        <span>No custom endpoints configured.</span>
      </div>
      <div v-else class="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4 lg:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
        <ProviderCard
          v-for="{ key, info, stats, authTypes, apiKey } in customCards"
          :key="key"
          :provider-id="key"
          :provider="info"
          :stats="stats"
          :api-key="apiKey"
          @toggle="(active: boolean) => handleToggleProvider(key, authTypes, active)"
        />
      </div>
    </div>

    <!-- OAuth Providers -->
    <div v-if="oauthCards.length > 0" class="flex flex-col gap-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 class="text-lg font-semibold flex items-center gap-2 leading-tight">
          OAuth Providers
        </h2>
        <div class="flex w-full flex-col gap-2 sm:w-auto sm:flex-row sm:items-center">
          <button
            type="button"
            :disabled="!!testingMode"
            :class="`flex w-full items-center justify-center gap-1.5 rounded-lg border px-3 py-2 text-xs font-medium transition-colors sm:w-auto sm:py-1.5 ${
              testingMode === 'oauth'
                ? 'bg-primary/20 border-primary/40 text-primary animate-pulse'
                : 'bg-bg border-border text-text-muted hover:text-text-main hover:border-primary/40'
            }`"
            title="Test all OAuth connections"
            aria-label="Test all OAuth connections"
            @click="handleBatchTest('oauth')"
          >
            <AppIcon name="play_arrow" :class="`text-[14px]${testingMode === 'oauth' ? ' animate-spin' : ''}`" />
            {{ testingMode === "oauth" ? "Testing..." : "Test All" }}
          </button>
        </div>
      </div>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4 lg:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
        <ProviderCard
          v-for="{ key, info, stats, authTypes, apiKey } in oauthCards"
          :key="key"
          :provider-id="key"
          :provider="info"
          :stats="stats"
          :api-key="apiKey"
          @toggle="(active: boolean) => handleToggleProvider(key, authTypes, active)"
        />
      </div>
    </div>

    <!-- Free Tier Providers -->
    <div v-if="freeCards.length > 0" class="flex flex-col gap-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 class="text-lg font-semibold flex items-center gap-2 leading-tight">
          Free Tier Providers
        </h2>
        <button
          type="button"
          :disabled="!!testingMode"
          :class="`flex w-full items-center justify-center gap-1.5 rounded-lg border px-3 py-2 text-xs font-medium transition-colors sm:w-auto sm:py-1.5 ${
            testingMode === 'free'
              ? 'bg-primary/20 border-primary/40 text-primary animate-pulse'
              : 'bg-bg border-border text-text-muted hover:text-text-main hover:border-primary/40'
          }`"
          title="Test all Free connections"
          aria-label="Test all Free provider connections"
          @click="handleBatchTest('free')"
        >
          <AppIcon name="play_arrow" :class="`text-[14px]${testingMode === 'free' ? ' animate-spin' : ''}`" />
          {{ testingMode === "free" ? "Testing..." : "Test All" }}
        </button>
      </div>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4 lg:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
        <ProviderCard
          v-for="{ key, info, stats, authTypes, apiKey } in freeCards"
          :key="key"
          :provider-id="key"
          :provider="info"
          :stats="stats"
          :api-key="apiKey"
          @toggle="(active: boolean) => handleToggleProvider(key, authTypes, active)"
        />
      </div>
    </div>

    <!-- API Key Providers — fixed list -->
    <div v-if="apikeyCards.length > 0" class="flex flex-col gap-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 class="text-lg font-semibold flex items-center gap-2 leading-tight">
          API Key Providers{{ " " }}
        </h2>
        <button
          type="button"
          :disabled="!!testingMode"
          :class="`flex w-full items-center justify-center gap-1.5 rounded-lg border px-3 py-2 text-xs font-medium transition-colors sm:w-auto sm:py-1.5 ${
            testingMode === 'apikey'
              ? 'bg-primary/20 border-primary/40 text-primary animate-pulse'
              : 'bg-bg border-border text-text-muted hover:text-text-main hover:border-primary/40'
          }`"
          title="Test all API Key connections"
          aria-label="Test all API Key connections"
          @click="handleBatchTest('apikey')"
        >
          <AppIcon name="play_arrow" :class="`text-[14px]${testingMode === 'apikey' ? ' animate-spin' : ''}`" />
          {{ testingMode === "apikey" ? "Testing..." : "Test All" }}
        </button>
      </div>
      <div class="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4 lg:grid-cols-2 xl:grid-cols-3 2xl:grid-cols-4">
        <ProviderCard
          v-for="{ key, info, stats, authTypes, apiKey } in visibleApikeyCards"
          :key="key"
          :provider-id="key"
          :provider="info"
          :stats="stats"
          :api-key="apiKey"
          @toggle="(active: boolean) => handleToggleProvider(key, authTypes, active)"
        />
      </div>
      <button
        v-if="!isApikeySearching && !showAllApikey && hiddenApikeyCount > 0"
        type="button"
        class="flex w-full items-center justify-center gap-1.5 rounded-lg border border-dashed border-primary/40 px-3 py-2.5 text-sm font-medium text-primary transition-colors hover:border-primary hover:bg-primary/5"
        @click="showAllApikey = true"
      >
        <AppIcon name="expand_more" class="text-[16px]" />
        Show all {{ apikeyCards.length }} providers
      </button>
    </div>

    <AddCompatibleModal
      variant="openai"
      :is-open="showAddCompatibleModal"
      @close="showAddCompatibleModal = false"
      @created="(node: Record<string, any>) => onCompatibleCreated(node, 'openai')"
    />
    <AddCompatibleModal
      variant="anthropic"
      :is-open="showAddAnthropicCompatibleModal"
      @close="showAddAnthropicCompatibleModal = false"
      @created="(node: Record<string, any>) => onCompatibleCreated(node, 'anthropic')"
    />

    <Modal v-if="testResults" is-open title="Test results" size="xl" @close="testResults = null">
      <div v-if="testResults.error && !testResults.results" class="text-center py-6">
        <AppIcon name="error" class="text-red-500 text-[32px] mb-2 block" />
        <p class="text-sm text-red-800 dark:text-red-300">{{ testResults.error }}</p>
      </div>
      <div v-else class="flex min-w-0 flex-col gap-3">
        <div
          v-if="testResults.summary"
          class="flex flex-wrap items-center gap-2 text-xs mb-1 sm:gap-3"
        >
          <span class="text-text-muted">{{ testModeLabel }} Test</span>
          <span class="px-2 py-0.5 rounded bg-emerald-500/15 text-emerald-800 dark:text-emerald-300 font-medium">
            {{ testResults.summary.passed }} passed
          </span>
          <span
            v-if="testResults.summary.failed > 0"
            class="px-2 py-0.5 rounded bg-red-500/15 text-red-800 dark:text-red-300 font-medium"
          >
            {{ testResults.summary.failed }} failed
          </span>
          <span class="text-text-muted sm:ml-auto">{{ testResults.summary.total }} tested</span>
        </div>
        <div
          v-for="(r, i) in testResults.results || []"
          :key="r.connectionId || i"
          class="flex min-w-0 flex-wrap items-center gap-2 rounded-lg bg-black/3 px-3 py-2 text-xs dark:bg-white/3 sm:flex-nowrap"
        >
          <AppIcon
            :name="r.valid ? 'check_circle' : 'error'"
            :class="`text-[16px] ${r.valid ? 'text-emerald-500' : 'text-red-500'}`"
          />
          <div class="min-w-0 flex-[1_1_160px]">
            <span class="block truncate font-medium sm:inline">{{ r.connectionName }}</span>
            <span class="block truncate text-text-muted sm:ml-1.5 sm:inline">({{ r.provider }})</span>
          </div>
          <span
            v-if="r.latencyMs !== undefined"
            class="shrink-0 text-text-muted font-mono tabular-nums"
          >{{ r.latencyMs }}ms</span>
          <span
            :class="`shrink-0 text-[10px] uppercase font-bold px-1.5 py-0.5 rounded ${
              r.valid ? 'bg-emerald-500/15 text-emerald-800 dark:text-emerald-300' : 'bg-red-500/15 text-red-800 dark:text-red-300'
            }`"
          >
            {{ r.valid ? "OK" : r.diagnosis?.type || "ERROR" }}
          </span>
        </div>
        <div
          v-if="(testResults.results || []).length === 0"
          class="text-center py-4 text-text-muted text-sm"
        >
          No active connections found for this group.
        </div>
      </div>
    </Modal>
  </div>
</template>
