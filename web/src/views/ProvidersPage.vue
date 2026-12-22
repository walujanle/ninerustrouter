<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { useProviders } from "@/constants/providers";
import { useHeaderSearchStore } from "@/stores/headerSearch";
import { get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { getErrorCode, sortProviderCards } from "@/utils/providerCards";
import { getRelativeTime } from "@/utils/relativeTime";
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
const failed = ref(false);
const showAllApikey = ref(false);
/** The kind of custom endpoint being added. */
const adding = ref<"openai" | "anthropic" | null>(null);
const testingMode = ref<string | null>(null);
const testResults = ref<Record<string, any> | null>(null);
const statusFilter = ref("all");

const headerSearch = useHeaderSearchStore();

const searchQuery = computed(() => headerSearch.query.trim().toLowerCase());
const requests = new AbortController();

onMounted(() => {
	headerSearch.register("Search providers");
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

function getProviderStats(providerId: string, authTypes: string[]) {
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
	failed.value = false;
	const options = { signal: requests.signal };
	const loaded = await attempt("Could not load the providers.", async () => {
		const [accounts, nodes] = await Promise.all([
			get("/api/providers", options),
			get("/api/provider-nodes", options),
		]) as Array<Record<string, any>>;
		connections.value = accounts.connections || [];
		providerNodes.value = nodes.nodes || [];
	});
	if (requests.signal.aborted) return;
	failed.value = !loaded;
	loading.value = false;
}

/** Switch every account of a provider on or off. */
async function handleToggleProvider({ key, authTypes }: ProviderCardData, isActive: boolean) {
	const accounts = connections.value.filter(
		(c) => c.provider === key && authTypes.includes(c.authType),
	);
	await attempt("Could not change every account.", async () => {
		const changes = await Promise.allSettled(
			accounts.map(async (account) => {
				await put(`/api/providers/${account.id}`, { isActive });
				account.isActive = isActive;
			}),
		);
		const refused = changes.find((change) => change.status === "rejected");
		if (refused) throw refused.reason;
	});
}

/** A test calls every provider in the group, so it may take minutes. */
const TEST_TIMEOUT_MS = 10 * 60_000;

async function handleBatchTest(mode: string) {
	testingMode.value = mode;
	testResults.value = null;
	await attempt("Could not run the test.", async () => {
		const data = await post("/api/providers/test-batch", { mode }, { timeoutMs: TEST_TIMEOUT_MS }) as Record<string, any>;
		testResults.value = data;
	});
	testingMode.value = null;
}

// Dual-auth providers (oauth + apikey) store API keys as authType "apikey"
// (and sometimes "api_key"). Card stats must count both so totals match detail.
function dualAuthTypes(info: Record<string, any>, key: string): string[] {
	// Free-tier and API-key providers accept a key even when the registry entry
	// has no `authModes`. Without this their accounts would not be counted.
	const takesKey = Array.isArray(info.authModes)
		? info.authModes.includes("apikey")
		: key in FREE_TIER_PROVIDERS || key in APIKEY_PROVIDERS;
	return takesKey ? ["oauth", "apikey", "api_key"] : ["oauth"];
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
	authTypes: string[];
	stats: ReturnType<typeof getProviderStats>;
	apiKey: boolean;
}

/** The cards of one provider table that match the search and status filters. */
function getCards(
	entries: Array<[string, Record<string, any>]>,
	authTypesOf: (info: Record<string, any>, key: string) => string[],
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
			() => ["apikey"],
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

interface ProviderSection {
	/** The test mode of the section, or `custom`. */
	id: string;
	title: string;
	cards: ProviderCardData[];
}

const sections = computed<ProviderSection[]>(() => [
	{ id: "custom", title: "Custom providers", cards: customCards.value },
	...[
		{ id: "oauth", title: "OAuth providers", cards: oauthCards.value },
		{ id: "free", title: "Free tier providers", cards: freeCards.value },
		{ id: "apikey", title: "API key providers", cards: visibleApikeyCards.value },
	].filter(({ cards }) => cards.length > 0),
]);
const hasAnyResult = computed(() => sections.value.some(({ cards }) => cards.length > 0));

function onCompatibleCreated(node: Record<string, any>) {
	providerNodes.value = [...providerNodes.value, node];
	adding.value = null;
}
</script>

<template>
  <div v-if="loading" class="flex flex-col gap-8">
    <CardSkeleton />
    <CardSkeleton />
  </div>

  <div v-else-if="failed" role="alert" class="flex flex-wrap items-center gap-3 text-sm text-danger">
    Could not load the providers.
    <Button variant="outline" @click="fetchData">Retry</Button>
  </div>

  <div v-else class="flex min-w-0 flex-col gap-6 px-1 sm:px-0">
    <div class="flex items-center justify-end">
      <select
        v-model="statusFilter"
        class="h-8 rounded-lg border border-black/10 bg-black/2 px-2 text-xs text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 transition-colors hover:bg-black/5 dark:border-white/10 dark:bg-white/3 dark:hover:bg-white/10"
        aria-label="Filter providers by connection status"
      >
        <option v-for="option in STATUS_FILTER_OPTIONS" :key="option.value" :value="option.value">
          {{ option.label }}
        </option>
      </select>
    </div>

    <div v-if="!hasAnyResult" class="text-center py-8 border border-dashed border-border rounded-xl">
      <AppIcon name="search_off" class="text-[32px] text-text-muted mb-2" />
      <p class="text-text-muted text-sm">No provider matches.</p>
    </div>

    <section v-for="section in sections" :key="section.id" class="flex flex-col gap-4">
      <div class="flex flex-col gap-3 sm:flex-row sm:items-center sm:justify-between">
        <h2 class="text-lg font-semibold">{{ section.title }}</h2>
        <div v-if="section.id === 'custom'" class="grid gap-2 sm:flex sm:flex-wrap">
          <Button variant="outline" icon="add" @click="adding = 'anthropic'">Add Anthropic compatible</Button>
          <Button variant="outline" icon="add" @click="adding = 'openai'">Add OpenAI compatible</Button>
        </div>
        <Button
          v-else
          size="sm"
          variant="outline"
          icon="play_arrow"
          :loading="testingMode === section.id"
          :disabled="!!testingMode"
          :aria-label="`Test all ${section.title}`"
          @click="handleBatchTest(section.id)"
        >
          Test all
        </Button>
      </div>
      <p v-if="section.cards.length === 0" class="rounded-xl border border-dashed border-border p-4 text-center text-sm text-text-muted">
        {{ providerNodes.length ? "No custom provider matches." : "No custom providers yet." }}
      </p>
      <div v-else class="grid grid-cols-1 gap-3 sm:grid-cols-2 sm:gap-4 xl:grid-cols-3 2xl:grid-cols-4">
        <ProviderCard
          v-for="card in section.cards"
          :key="card.key"
          :provider-id="card.key"
          :provider="card.info"
          :stats="card.stats"
          :api-key="card.apiKey"
          @toggle="handleToggleProvider(card, $event)"
        />
      </div>
      <Button
        v-if="section.id === 'apikey' && !isApikeySearching && !showAllApikey && hiddenApikeyCount > 0"
        variant="outline"
        icon="expand_more"
        full-width
        @click="showAllApikey = true"
      >
        Show all {{ apikeyCards.length }} providers
      </Button>
    </section>

    <AddCompatibleModal
      :variant="adding ?? 'openai'"
      :is-open="adding !== null"
      @close="adding = null"
      @created="onCompatibleCreated"
    />

    <Modal v-if="testResults" is-open title="Test results" size="xl" @close="testResults = null">
      <div class="flex min-w-0 flex-col gap-3">
        <div
          v-if="testResults.summary"
          class="flex flex-wrap items-center gap-2 text-xs mb-1 sm:gap-3"
        >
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
            :class="`shrink-0 text-xs font-medium px-1.5 py-0.5 rounded ${
              r.valid ? 'bg-emerald-500/15 text-emerald-800 dark:text-emerald-300' : 'bg-red-500/15 text-red-800 dark:text-red-300'
            }`"
          >
            {{ r.valid ? "OK" : r.diagnosis?.type || "Error" }}
          </span>
        </div>
        <div
          v-if="(testResults.results || []).length === 0"
          class="text-center py-4 text-text-muted text-sm"
        >
          This group has no active connections.
        </div>
      </div>
    </Modal>
  </div>
</template>
