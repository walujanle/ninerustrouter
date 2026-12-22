<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import EditConnectionModal from "@/components/EditConnectionModal.vue";
import ProviderIcon from "@/components/ui/ProviderIcon.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Modal from "@/components/ui/UiModal.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import Tooltip from "@/components/ui/UiTooltip.vue";
import { useProviders } from "@/constants/providers";
import { AUTO_PING_TOOLTIP, useAutoPing } from "@/hooks/useAutoPing";
import { usePageVisible } from "@/hooks/usePageVisible";
import { useNotificationStore } from "@/stores/notification";
import { useSettingsStore } from "@/stores/settings";
import { del, get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";
import QuotaTable from "./QuotaTable.vue";
import type { Connection, NormalizedQuota, Pagination, QuotaData, QuotaRow } from "./utils";
import {
	ACCOUNT_FILTER_OPTIONS,
	ACCOUNT_PAGE_SIZE_MAX,
	ACCOUNT_PAGE_SIZE_OPTIONS,
	AUTO_REFRESH_STORAGE_KEY,
	buildLoadingState,
	CONNECTIONS_PAGE_SIZE,
	calculatePercentage,
	DEPLETED_QUOTA_THRESHOLD,
	filterQuotaStateByConnections,
	filterQuotasByVisibility,
	getConnectionLabel,
	getConnectionsEmptyMessage,
	getConnectionsPaginationSummary,
	getHiddenQuotaRows,
	getPaginationPageValue,
	getProviderOptions,
	getQuotaVisibilityKey,
	getSafePagination,
	getSafeTotals,
	parseQuotaData,
	QUOTA_SORT_OPTIONS,
	REFRESH_INTERVAL_MS,
	shouldResetPage,
	sortVisibleConnections,
} from "./utils";

const { AI_PROVIDERS, USAGE_SUPPORTED_PROVIDERS } = useProviders();
const settingsStore = useSettingsStore();
const { canAutoPing, isAutoPinged, setAutoPing } = useAutoPing();

function getConnectionSecondaryLabel(connection: Connection) {
	if (
		connection.name?.trim() &&
		connection.email?.trim() &&
		connection.name.trim() !== connection.email.trim()
	) {
		return connection.email.trim();
	}

	if (
		connection.name?.trim() &&
		connection.displayName?.trim() &&
		connection.name.trim() !== connection.displayName.trim()
	) {
		return connection.displayName.trim();
	}

	return null;
}

function getCodexResetCreditCount(quota: any) {
	const value = quota?.resetCredits?.availableCount;
	const count = typeof value === "number" ? value : Number(value);
	return Number.isFinite(count) ? Math.max(0, count) : 0;
}

function providerLabel(providerId: string) {
	return AI_PROVIDERS[providerId]?.name || providerId;
}

function formatCreditDate(value: string | null | undefined) {
	if (!value) return "N/A";
	const date = new Date(value);
	if (!Number.isFinite(date.getTime())) return "N/A";
	return date.toLocaleString("en-US", {
		month: "short",
		day: "numeric",
		year: "numeric",
		hour: "numeric",
		minute: "2-digit",
	});
}

function formatTimeRemaining(value: string | null | undefined) {
	if (!value) return "N/A";
	const diffMs = new Date(value).getTime() - Date.now();
	if (!Number.isFinite(diffMs)) return "N/A";
	if (diffMs <= 0) return "Expired";
	const totalHours = Math.ceil(diffMs / (60 * 60 * 1000));
	const days = Math.floor(totalHours / 24);
	const hours = totalHours % 24;
	return days > 0 ? `${days}d ${hours}h` : `${hours}h`;
}

const connections = ref<Connection[]>([]);
const quotaData = ref<QuotaData>({});
const loading = ref<Record<string, boolean>>({});
const errors = ref<Record<string, string | null>>({});
const autoRefresh = ref(true);
const hasHydratedAutoRefresh = ref(false);
const refreshingAll = ref(false);
const connectionsLoading = ref(true);
const loadError = ref(false);
/** The connection being deleted, toggled or reset, and which of those it is. */
const busy = ref<{ id: string; action: "delete" | "toggle" | "reset" } | null>(null);
const resetCreditsState = ref<any>(null);
const showEditModal = ref(false);
const selectedConnection = ref<Connection | null>(null);
const notify = useNotificationStore();
const proxyPools = ref<Array<{ id: string; name: string }>>([]);
const providerFilter = ref("all");
const providerOptions = ref<string[]>([]);
const accountFilter = ref("all");
const quotaSortMode = ref("default");
const quotaVisibility = computed<Record<string, any>>(() => settingsStore.settings?.quotaVisibility ?? {});
const expiringFirst = ref(false);
const bulkToggling = ref(false);
const page = ref(1);
const pageSize = ref(CONNECTIONS_PAGE_SIZE);
const customPageSizeInput = ref(String(CONNECTIONS_PAGE_SIZE));
const pagination = ref<Pagination>({
	page: 1,
	pageSize: CONNECTIONS_PAGE_SIZE,
	total: 0,
	totalPages: 1,
});
const totals = ref({ eligibleConnections: 0, providerFilteredConnections: 0 });
// Auto quota tracker (server-side): default off.
const quotaAutoTrackerEnabled = computed(() => settingsStore.settings?.quotaAutoTrackerEnabled === true);

/** Each quota call asks the provider, which can be slow. */
const QUOTA_TIMEOUT_MS = 60_000;

const lifetime = new AbortController();
let pageRequest = new AbortController();

async function fetchConnections(targetPage = page.value, signal = pageRequest.signal) {
	if (signal.aborted) return [];
	try {
		const params = new URLSearchParams({
			page: String(targetPage),
			pageSize: String(pageSize.value),
			accountStatus: accountFilter.value,
			sort: "priority",
		});

		if (providerFilter.value !== "all") {
			params.set("provider", providerFilter.value);
		}

		const data = await get(`/api/providers/client?${params}`, { signal }) as Record<string, any>;
		if (signal.aborted) return [];
		loadError.value = false;
		const connectionList = data.connections || [];
		const nextPagination = getSafePagination(data.pagination, pageSize.value);
		const nextTotals = getSafeTotals(data.totals, connectionList.length);

		connections.value = connectionList;
		providerOptions.value = getProviderOptions(data.providerOptions);
		pagination.value = nextPagination;
		totals.value = nextTotals;
		page.value = getPaginationPageValue(data.pagination, targetPage);
		return connectionList as Connection[];
	} catch {
		// Keep the rows already on screen: an outage is not an empty list.
		if (!signal.aborted) loadError.value = true;
		return connections.value;
	}
}

async function fetchQuota(connectionId: string, provider: string, force = false) {
	const { signal } = pageRequest;
	if (signal.aborted) return;
	loading.value[connectionId] = true;
	errors.value[connectionId] = null;

	try {
		const url = `/api/usage/${connectionId}${force ? "?force=1" : ""}`;
		const data = await get(url, { signal, timeoutMs: QUOTA_TIMEOUT_MS }) as Record<string, any>;
		if (signal.aborted) return;
		quotaData.value[connectionId] = {
			quotas: parseQuotaData(provider, data),
			plan: data.plan || null,
			message: data.message || null,
			resetCredits: data.resetCredits,
		};
	} catch (error) {
		if (signal.aborted) return;
		const { status, message } = error as Error & { status?: number };
		// An expired login is a state of the account, not a failed request.
		if (status === 401) quotaData.value[connectionId] = { quotas: [], message };
		else if (status !== 404) errors.value[connectionId] = message;
	} finally {
		if (!signal.aborted) loading.value[connectionId] = false;
	}
}

async function handleResetCodexLimit(connection: Connection) {
	const available = getCodexResetCreditCount(quotaData.value[connection.id]);
	const confirmed = await confirmAction({
		title: "Reset the Codex limit",
		message: `Use 1 of ${available} reset credits for ${getConnectionLabel(connection) || "this account"}? A used credit cannot be returned.`,
		confirmText: "Reset limit",
	});
	if (!confirmed) return;
	await whileBusy(connection.id, "reset", "Could not reset the limit.", async () => {
		await post(`/api/usage/${connection.id}/codex-reset-credits`, {});
		await fetchQuota(connection.id, connection.provider ?? "", true);
	});
}

/** One change to one connection, with its row disabled until it ends. */
async function whileBusy(
	id: string,
	action: "delete" | "toggle" | "reset",
	failure: string,
	change: () => Promise<unknown>,
) {
	busy.value = { id, action };
	await attempt(failure, change);
	busy.value = null;
}

let creditRequest: AbortController | undefined;

function closeCredits() {
	creditRequest?.abort();
	resetCreditsState.value = null;
}

async function handleViewCodexResetCredits(connection: Connection) {
	creditRequest?.abort();
	creditRequest = new AbortController();
	const { signal } = creditRequest;
	resetCreditsState.value = { connection, loading: true, error: null, data: null };
	try {
		const result = await get(`/api/usage/${connection.id}/codex-reset-credits`, {
			cache: "no-store",
			signal,
		}) as Record<string, any>;
		if (signal.aborted) return;
		const credits = Array.isArray(result.credits) ? [...result.credits] : [];
		credits.sort((a: any, b: any) => {
			const aTime = a.expiresAt ? new Date(a.expiresAt).getTime() : Number.POSITIVE_INFINITY;
			const bTime = b.expiresAt ? new Date(b.expiresAt).getTime() : Number.POSITIVE_INFINITY;
			return aTime - bTime;
		});
		resetCreditsState.value = {
			connection,
			loading: false,
			error: null,
			data: { ...result, credits },
		};
	} catch (error) {
		if (signal.aborted) return;
		resetCreditsState.value = {
			connection,
			loading: false,
			error: (error as Error).message || "Failed to load Codex reset credits",
			data: null,
		};
	}
}

async function handleDeleteConnection(connection: Connection) {
	const { id } = connection;
	const confirmed = await confirmAction({
		title: "Delete connection",
		message: `Delete ${getConnectionLabel(connection) || "this connection"}? Its stored credentials are removed too.`,
		confirmText: "Delete",
	});
	if (!confirmed) return;
	await whileBusy(id, "delete", "Could not delete the connection.", async () => {
		await del(`/api/providers/${id}`);
		delete quotaData.value[id];
		delete loading.value[id];
		delete errors.value[id];
		await fetchConnections();
	});
}

async function handleToggleConnectionActive(id: string, isActive: boolean) {
	await whileBusy(id, "toggle", "Could not update the connection.", async () => {
		await put(`/api/providers/${id}`, { isActive });
		await fetchConnections();
	});
}

async function handleUpdateConnection(formData: Record<string, any>) {
	const connection = selectedConnection.value;
	if (!connection) return;
	const saved = await attempt("Could not save the connection.", () =>
		put(`/api/providers/${connection.id}`, formData),
	);
	if (!saved) return;
	showEditModal.value = false;
	selectedConnection.value = null;
	await fetchConnections();
	if (connection.provider && USAGE_SUPPORTED_PROVIDERS.includes(connection.provider)) {
		await fetchQuota(connection.id, connection.provider);
	}
}

async function refreshAll() {
	if (refreshingAll.value || connectionsLoading.value) return;
	refreshingAll.value = true;
	try {
		await loadPage(pageRequest.signal);
	} finally {
		refreshingAll.value = false;
	}
}

async function loadPage(signal: AbortSignal) {
	const visibleConnections = await fetchConnections(page.value, signal);
	if (signal.aborted) return;
	connectionsLoading.value = false;
	loading.value = buildLoadingState(visibleConnections);
	errors.value = filterQuotaStateByConnections(errors.value, visibleConnections);
	quotaData.value = filterQuotaStateByConnections(quotaData.value, visibleConnections);
	await Promise.all(visibleConnections.map((conn) => fetchQuota(conn.id, conn.provider ?? "")));
}

function setQuotaHidden(provider: string, quota: QuotaRow, hide: boolean) {
	const key = getQuotaVisibilityKey(quota);
	if (!provider || !key) return;
	settingsStore.patchSettingsEntry("quotaVisibility", provider, (entry) => {
		const hidden = new Set<string>(entry.hidden || []);
		if (hide) hidden.add(key);
		else hidden.delete(key);
		return { ...entry, hidden: [...hidden] };
	});
}

const sortedConnections = computed(() =>
	sortVisibleConnections(
		connections.value,
		quotaData.value,
		expiringFirst.value,
		providerFilter.value,
		quotaSortMode.value,
	),
);

// Connection is depleted when any quota entry hit the threshold
function isConnectionDepleted(conn: Connection) {
	const quotas = quotaData.value[conn.id]?.quotas;
	if (!quotas?.length) return false;
	return quotas.some((q: QuotaRow) => {
		if (!q.total || q.total <= 0) return false;
		return calculatePercentage(q.used, q.total) <= DEPLETED_QUOTA_THRESHOLD;
	});
}

async function bulkSetActive(targetIds: string[], isActive: boolean) {
	if (bulkToggling.value) return;
	if (!targetIds.length) {
		notify.info(isActive ? "No disabled connection on this page has quota left." : "No active connection on this page is out of quota.");
		return;
	}
	bulkToggling.value = true;
	const results = await Promise.allSettled(
		targetIds.map((id) => put(`/api/providers/${id}`, { isActive })),
	);
	const failed = results.filter((result) => result.status === "rejected").length;
	if (failed) notify.error(`Could not update ${failed} of ${targetIds.length} connections.`);
	await fetchConnections();
	bulkToggling.value = false;
}

function handleDisableDepleted() {
	const ids = sortedConnections.value
		.filter((c) => (c.isActive ?? true) && isConnectionDepleted(c))
		.map((c) => c.id);
	bulkSetActive(ids, false);
}

function handleEnableAvailable() {
	const ids = sortedConnections.value
		.filter((c) => !(c.isActive ?? true) && !isConnectionDepleted(c))
		.map((c) => c.id);
	bulkSetActive(ids, true);
}

const hasEligibleConnections = computed(() => totals.value.eligibleConnections > 0);
const hasVisibleConnections = computed(() => sortedConnections.value.length > 0);
const emptyState = computed(() =>
	getConnectionsEmptyMessage(totals.value, providerFilter.value, accountFilter.value),
);
const connectionsPageSummary = computed(() => getConnectionsPaginationSummary(pagination.value));
const isCustomPageSize = computed(() => !ACCOUNT_PAGE_SIZE_OPTIONS.includes(pageSize.value));

function applyCustomPageSize() {
	const parsedValue = Number.parseInt(customPageSizeInput.value, 10);
	if (!Number.isFinite(parsedValue)) {
		customPageSizeInput.value = String(pageSize.value);
		return;
	}
	const nextPageSize = Math.min(ACCOUNT_PAGE_SIZE_MAX, Math.max(1, parsedValue));
	page.value = 1;
	pageSize.value = nextPageSize;
	customPageSizeInput.value = String(nextPageSize);
}

function handlePageSizeSelect(event: Event) {
	const nextValue = (event.target as HTMLSelectElement).value;
	if (nextValue === "custom") return;
	const nextPageSize = Number.parseInt(nextValue, 10);
	if (Number.isFinite(nextPageSize)) {
		page.value = 1;
		pageSize.value = nextPageSize;
		customPageSizeInput.value = String(nextPageSize);
	}
}

function handleAccountFilterChange(event: Event) {
	const nextValue = (event.target as HTMLSelectElement).value;
	if (shouldResetPage(accountFilter.value, nextValue)) page.value = 1;
	accountFilter.value = nextValue;
}

function selectProvider(value: string) {
	if (shouldResetPage(providerFilter.value, value)) page.value = 1;
	providerFilter.value = value;
}

const visible = usePageVisible();
watch([autoRefresh, visible, hasHydratedAutoRefresh], ([enabled, shown, ready], _, onCleanup) => {
	if (!enabled || !shown || !ready) return;
	const interval = setInterval(refreshAll, REFRESH_INTERVAL_MS);
	onCleanup(() => clearInterval(interval));
});

watch([page, accountFilter, pageSize, providerFilter], () => {
	pageRequest.abort();
	pageRequest = new AbortController();
	connectionsLoading.value = true;
	void loadPage(pageRequest.signal);
}, { immediate: true });

onMounted(() => {
	const { signal } = lifetime;
	try {
		const stored = window.localStorage.getItem(AUTO_REFRESH_STORAGE_KEY);
		autoRefresh.value = stored === null || stored === "true";
	} catch {
		// Keep the default preference when storage is blocked.
	}
	hasHydratedAutoRefresh.value = true;

	get("/api/proxy-pools?isActive=true", { cache: "no-store", signal })
		.then((data) => {
			proxyPools.value = (data as { proxyPools?: typeof proxyPools.value }).proxyPools ?? [];
		})
		.catch(() => {});
	settingsStore.fetchSettings();
});

// Persist auto-refresh preference
watch([autoRefresh, hasHydratedAutoRefresh], () => {
	if (!hasHydratedAutoRefresh.value) return;
	try {
		window.localStorage.setItem(AUTO_REFRESH_STORAGE_KEY, String(autoRefresh.value));
	} catch {
		// The toggle still applies to the current page.
	}
});

onBeforeUnmount(() => {
	creditRequest?.abort();
	lifetime.abort();
	pageRequest.abort();
});
</script>

<template>
  <Card v-if="!connectionsLoading && !hasEligibleConnections" padding="lg">
    <div v-if="loadError" role="alert" class="flex flex-wrap items-center justify-between gap-3 text-sm text-danger">
      Could not load the connections.
      <Button variant="outline" @click="refreshAll">Retry</Button>
    </div>
    <div v-else class="text-center py-12">
      <AppIcon name="cloud_off" class="text-[64px] text-text-muted opacity-20" />
      <h2 class="mt-4 text-lg font-semibold text-text-main">No providers connected</h2>
      <p class="mt-2 text-sm text-text-muted max-w-md mx-auto">
        Connect a provider account to see its quota here.
      </p>
    </div>
  </Card>

  <div v-else class="space-y-6">
    <p v-if="loadError" role="alert" class="text-sm text-danger">Could not refresh the connections. The list may be out of date.</p>
    <!-- Header Controls -->
    <div class="flex flex-col gap-4 sm:flex-row sm:items-center sm:justify-end">
      <div class="flex flex-wrap items-center gap-1.5">
        <select
          :value="providerFilter"
          class="h-8 max-w-full rounded-lg border border-border bg-surface px-2 text-xs text-text-main"
          aria-label="Filter quota providers"
          @change="selectProvider(($event.target as HTMLSelectElement).value)"
        >
          <option value="all">All providers</option>
          <option v-for="provider in providerOptions" :key="provider" :value="provider">
            {{ providerLabel(provider) }}
          </option>
        </select>

        <select
          :value="accountFilter"
          class="h-8 rounded-lg border border-black/10 bg-black/2 px-2 text-xs text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 transition-colors hover:bg-black/5 dark:border-white/10 dark:bg-white/3 dark:hover:bg-white/10"
          aria-label="Filter accounts by status"
          @change="handleAccountFilterChange"
        >
          <option v-for="option in ACCOUNT_FILTER_OPTIONS" :key="option.value" :value="option.value">
            {{ option.label }}
          </option>
        </select>

        <select
          v-if="providerFilter === 'codex'"
          :value="quotaSortMode"
          class="h-8 rounded-lg border border-black/10 bg-black/2 px-2 text-xs text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 transition-colors hover:bg-black/5 dark:border-white/10 dark:bg-white/3 dark:hover:bg-white/10"
          aria-label="Sort Codex quotas by remaining"
          @change="quotaSortMode = ($event.target as HTMLSelectElement).value"
        >
          <option v-for="option in QUOTA_SORT_OPTIONS" :key="option.value" :value="option.value">
            {{ option.label }}
          </option>
        </select>

        <button
          type="button"
          :aria-pressed="expiringFirst"
          :class="`flex h-8 shrink-0 items-center gap-1 rounded-lg border px-2 text-xs transition-colors ${expiringFirst ? 'border-amber-500/40 bg-amber-500/10 text-warning' : 'border-black/10 text-text-main hover:bg-black/5 dark:border-white/10 dark:hover:bg-white/5'}`"
          title="Sort accounts by earliest quota reset time"
          @click="expiringFirst = !expiringFirst"
        >
          <AppIcon name="hourglass_top" class="text-[14px]" />
          <span class="hidden sm:inline">Expiring first</span>
        </button>

        <!-- Bulk: disable depleted -->
        <button
          type="button"
          :disabled="bulkToggling"
          class="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-red-500/30 px-2 text-xs text-danger transition-colors hover:bg-red-500/10 disabled:opacity-50"
          title="Disable connections with depleted quota on the current page"
          @click="handleDisableDepleted"
        >
          <AppIcon name="block" class="text-[14px]" />
          <span class="hidden sm:inline">Turn off empty</span>
        </button>

        <!-- Bulk: enable available -->
        <button
          type="button"
          :disabled="bulkToggling"
          class="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-emerald-500/30 px-2 text-xs text-success transition-colors hover:bg-emerald-500/10 disabled:opacity-50"
          title="Enable connections that still have quota on the current page"
          @click="handleEnableAvailable"
        >
          <AppIcon name="check_circle" class="text-[14px]" />
          <span class="hidden sm:inline">Turn on available</span>
        </button>

        <!-- Auto quota tracker (server-side, default off) -->
        <button
          type="button"
          :aria-pressed="quotaAutoTrackerEnabled"
          class="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-black/10 px-2 text-xs transition-colors hover:bg-black/5 dark:border-white/10 dark:hover:bg-white/5"
          :title="quotaAutoTrackerEnabled ? 'Disable auto quota tracker' : 'Enable auto quota tracker'"
          :disabled="!settingsStore.settings"
          @click="settingsStore.patchSettings({ quotaAutoTrackerEnabled: !quotaAutoTrackerEnabled })"
        >
          <AppIcon
            :name="quotaAutoTrackerEnabled ? 'toggle_on' : 'toggle_off'"
            :class="`text-[14px] ${quotaAutoTrackerEnabled ? 'text-primary' : 'text-text-muted'}`"
          />
          <span class="hidden text-text-main sm:inline">Auto quota tracker</span>
        </button>

        <!-- Auto-refresh toggle -->
        <button
          type="button"
          class="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-black/10 px-2 text-xs transition-colors hover:bg-black/5 dark:border-white/10 dark:hover:bg-white/5"
          :aria-pressed="autoRefresh"
          aria-label="Auto-refresh every minute"
          :title="autoRefresh ? 'Disable auto-refresh' : 'Enable auto-refresh'"
          @click="autoRefresh = !autoRefresh"
        >
          <AppIcon
            :name="autoRefresh ? 'toggle_on' : 'toggle_off'"
            :class="`text-[14px] ${autoRefresh ? 'text-primary' : 'text-text-muted'}`"
          />
          <span class="hidden text-text-main sm:inline">Auto-refresh</span>
          <span v-if="autoRefresh" class="text-[10px] text-text-muted tabular-nums">
            (1 min)
          </span>
        </button>

        <!-- Refresh all button -->
        <button
          type="button"
          :disabled="refreshingAll"
          class="flex h-8 shrink-0 items-center gap-1 rounded-lg border border-black/10 px-2 text-xs text-text-main transition-colors hover:bg-black/5 dark:border-white/10 dark:hover:bg-white/5 disabled:opacity-50"
          title="Refresh all"
          @click="refreshAll()"
        >
          <AppIcon name="refresh" :class="`text-[14px] ${refreshingAll ? 'animate-spin' : ''}`" />
        </button>
      </div>
    </div>

    <!-- Eligible but nothing on this page/filter -->
    <Card v-if="!connectionsLoading && !hasVisibleConnections" padding="lg">
      <div class="text-center py-12">
        <AppIcon :name="emptyState.icon" class="text-[64px] text-text-muted opacity-20" />
        <h2 class="mt-4 text-lg font-semibold text-text-main">{{ emptyState.title }}</h2>
        <p class="mt-2 text-sm text-text-muted max-w-md mx-auto">{{ emptyState.description }}</p>
      </div>
    </Card>

    <div
      v-if="expiringFirst"
      class="rounded-xl border border-amber-500/20 bg-amber-500/10 px-3 py-2 text-xs text-amber-700 dark:text-amber-300"
    >
      Expiring-first currently reorders accounts inside the current page. Cross-page ordering still
      follows backend pagination.
    </div>

    <div class="grid grid-cols-1 md:grid-cols-2 gap-3">
      <Card
        v-for="conn in sortedConnections"
        :key="conn.id"
        padding="none"
        :class-name="`min-w-0 ${conn.isActive === false ? 'border-dashed' : ''}`"
      >
        <div class="px-3 py-2 border-b border-black/10 dark:border-white/10">
          <div class="flex flex-wrap items-center justify-between gap-2">
            <div class="flex flex-auto basis-40 items-center gap-2 min-w-0">
              <div class="w-8 h-8 shrink-0 rounded-md flex items-center justify-center overflow-hidden">
                <ProviderIcon
                  :src="`/providers/${conn.provider}.png`"
                  :alt="conn.provider"
                  :size="32"
                  class-name="object-contain"
                  :fallback-text="conn.provider?.slice(0, 2).toUpperCase() || 'PR'"
                />
              </div>
              <div class="min-w-0">
                <h2 class="text-sm font-semibold text-text-main truncate">
                  {{ providerLabel(conn.provider ?? "") }}
                </h2>
                <p v-if="getConnectionLabel(conn)" class="text-xs text-text-muted truncate">
                  {{ getConnectionLabel(conn) }}
                </p>
                <p
                  v-if="getConnectionSecondaryLabel(conn)"
                  class="text-[11px] text-text-muted truncate"
                >
                  {{ getConnectionSecondaryLabel(conn) }}
                </p>
              </div>
            </div>

            <div class="flex flex-wrap items-center gap-1">
              <template v-if="conn.provider === 'codex'">
                <Tooltip
                  :text="
                    getCodexResetCreditCount(quotaData[conn.id]) > 0
                      ? `Use one Codex reset credit. Available: ${getCodexResetCreditCount(quotaData[conn.id])}`
                      : 'No Codex reset credits available'
                  "
                >
                  <button
                    type="button"
                    :disabled="
                      getCodexResetCreditCount(quotaData[conn.id]) <= 0 ||
                      !!loading[conn.id] ||
                      busy?.id === conn.id
                    "
                    :aria-label="
                      getCodexResetCreditCount(quotaData[conn.id]) > 0
                        ? `Use one Codex reset credit. ${getCodexResetCreditCount(quotaData[conn.id])} available.`
                        : 'No Codex reset credits available'
                    "
                    :class="`flex h-8 min-w-10 items-center justify-center gap-1 rounded-lg border px-2 text-[11px] font-medium tabular-nums transition-colors focus-visible:outline focus-visible:outline-offset-2 focus-visible:outline-primary/60 disabled:cursor-not-allowed disabled:opacity-60 ${
                      getCodexResetCreditCount(quotaData[conn.id]) > 0
                        ? 'border-primary/30 bg-primary/5 text-primary hover:bg-primary/10'
                        : 'border-black/10 bg-black/2 text-text-muted dark:border-white/10 dark:bg-white/3'
                    }`"
                    @click="handleResetCodexLimit(conn)"
                  >
                    <AppIcon
                      :name="busy?.id === conn.id && busy.action === 'reset' ? 'progress_activity' : 'restart_alt'"
                      :class="`text-[15px] ${busy?.id === conn.id && busy.action === 'reset' ? 'animate-spin' : ''}`"
                    />
                    <span>{{ getCodexResetCreditCount(quotaData[conn.id]) }}</span>
                  </button>
                </Tooltip>
                <Tooltip text="View Codex reset credit expiry">
                  <button
                    type="button"
                    :disabled="!!loading[conn.id] || busy?.id === conn.id"
                    aria-label="View Codex reset credit expiry"
                    class="flex h-8 w-8 items-center justify-center rounded-lg border border-black/10 text-text-muted transition-colors hover:bg-black/5 hover:text-primary disabled:cursor-not-allowed disabled:opacity-50 dark:border-white/10 dark:hover:bg-white/5"
                    @click="handleViewCodexResetCredits(conn)"
                  >
                    <AppIcon name="schedule" class="text-[17px]" />
                  </button>
                </Tooltip>
              </template>

              <Tooltip
                v-if="canAutoPing(conn)"
                :text="AUTO_PING_TOOLTIP"
              >
                <button
                  type="button"
                  aria-label="Auto-ping"
                  :class="`flex h-8 w-8 items-center justify-center rounded-lg transition-colors hover:bg-black/5 dark:hover:bg-white/5 ${isAutoPinged(conn.id) ? 'text-primary' : 'text-text-muted'}`"
                  :aria-pressed="isAutoPinged(conn.id)"
                  @click="setAutoPing(conn.id, !isAutoPinged(conn.id))"
                >
                  <AppIcon name="bolt" class="text-[18px]" />
                </button>
              </Tooltip>

              <Tooltip text="Refresh quota">
                <button
                  type="button"
                  :disabled="!!loading[conn.id] || busy?.id === conn.id"
                  aria-label="Refresh quota"
                  class="flex h-8 w-8 items-center justify-center rounded-lg hover:bg-black/5 dark:hover:bg-white/5 transition-colors disabled:opacity-50"
                  @click="fetchQuota(conn.id, conn.provider ?? '', true)"
                >
                  <AppIcon
                    name="refresh"
                    :class="`text-[18px] text-text-muted ${loading[conn.id] ? 'animate-spin' : ''}`"
                  />
                </button>
              </Tooltip>
              <Tooltip text="Edit connection">
                <button
                  type="button"
                  :disabled="busy?.id === conn.id"
                  aria-label="Edit connection"
                  class="flex h-8 w-8 items-center justify-center rounded-lg hover:bg-black/5 dark:hover:bg-white/5 text-text-muted hover:text-primary transition-colors disabled:opacity-50"
                  @click="
                    selectedConnection = conn;
                    showEditModal = true;
                  "
                >
                  <AppIcon name="edit" class="text-[18px]" />
                </button>
              </Tooltip>
              <Tooltip text="Delete connection">
                <button
                  type="button"
                  :disabled="busy?.id === conn.id"
                  aria-label="Delete connection"
                  class="flex h-8 w-8 items-center justify-center rounded-lg hover:bg-red-500/10 text-danger transition-colors disabled:opacity-50"
                  @click="handleDeleteConnection(conn)"
                >
                  <AppIcon name="delete" :class="`text-[18px] ${busy?.id === conn.id && busy.action === 'delete' ? 'animate-pulse' : ''}`" />
                </button>
              </Tooltip>
              <div
                class="inline-flex items-center pl-0.5"
                :title="(conn.isActive ?? true) ? 'Disable connection' : 'Enable connection'"
              >
                <Toggle
                  size="sm"
                  :aria-label="`Active connection ${getConnectionLabel(conn)}`"
                  :model-value="conn.isActive ?? true"
                  :disabled="busy?.id === conn.id"
                  @update:model-value="(v: boolean) => handleToggleConnectionActive(conn.id, v)"
                />
              </div>
            </div>
          </div>
        </div>

        <div class="px-2 py-1.5">
          <div v-if="loading[conn.id]" class="text-center py-5 text-text-muted">
            <AppIcon name="progress_activity" class="text-[28px] animate-spin" />
          </div>
          <div v-else-if="errors[conn.id]" class="text-center py-5">
            <AppIcon name="error" class="text-[28px] text-red-500" />
            <p class="mt-1.5 text-xs text-text-muted">{{ errors[conn.id] }}</p>
          </div>
          <div v-else-if="quotaData[conn.id]?.message" class="text-center py-5">
            <p class="text-xs text-text-muted">{{ quotaData[conn.id]?.message }}</p>
          </div>
          <QuotaTable
            v-else
            :quotas="filterQuotasByVisibility(conn.provider ?? '', quotaData[conn.id]?.quotas || [], quotaVisibility)"
            compact
            sort-mode="default"
            :show-sort-label="conn.provider === 'codex' && quotaSortMode !== 'default'"
            :on-hide-quota="(quotaRow: NormalizedQuota) => setQuotaHidden(conn.provider ?? '', quotaRow, true)"
          />
          <p
            v-if="quotaData[conn.id]?.message && !errors[conn.id] && !loading[conn.id]"
            class="mt-2 px-1 text-[10px] leading-relaxed text-text-muted"
          >
            {{ quotaData[conn.id]?.message }}
          </p>
          <div
            v-if="getHiddenQuotaRows(conn.provider ?? '', quotaData[conn.id]?.quotas || [], quotaVisibility).length > 0"
            class="mt-2 flex min-w-0 items-center gap-1 border-t border-black/5 pt-2 text-[10px] text-text-muted dark:border-white/5"
          >
            <AppIcon name="visibility_off" class="shrink-0 text-[14px]" />
            <span class="shrink-0">Hidden:</span>
            <div class="flex min-w-0 flex-1 items-center gap-1 overflow-x-auto whitespace-nowrap pb-2">
              <button
                v-for="quotaRow in getHiddenQuotaRows(
                  conn.provider ?? '',
                  quotaData[conn.id]?.quotas || [],
                  quotaVisibility,
                )"
                :key="getQuotaVisibilityKey(quotaRow)"
                type="button"
                class="shrink-0 rounded-md border border-black/10 px-1.5 py-0.5 transition-colors hover:bg-black/5 hover:text-text-main dark:border-white/10 dark:hover:bg-white/5"
                title="Show this quota row"
                @click="setQuotaHidden(conn.provider ?? '', quotaRow, false)"
              >
                {{ quotaRow.name }}
              </button>
            </div>
          </div>
        </div>
      </Card>
    </div>

    <div
      class="rounded-xl border border-black/10 bg-black/2 px-3 py-2 dark:border-white/10 dark:bg-white/3"
    >
      <div class="flex flex-wrap items-center justify-between gap-2">
        <span class="text-xs text-text-muted">{{ connectionsPageSummary }}</span>
        <div class="flex flex-wrap items-center gap-2">
          <select
            :value="isCustomPageSize ? 'custom' : String(pageSize)"
            class="h-8 rounded-lg border border-black/10 bg-black/2 px-2 text-xs text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 transition-colors hover:bg-black/5 dark:border-white/10 dark:bg-white/3 dark:hover:bg-white/10"
            aria-label="Accounts per page"
            @change="handlePageSizeSelect"
          >
            <option v-for="option in ACCOUNT_PAGE_SIZE_OPTIONS" :key="option" :value="String(option)">
              {{ option }} / page
            </option>
            <option value="custom">Custom</option>
          </select>
          <input
            v-model="customPageSizeInput"
            type="number"
            min="1"
            :max="String(ACCOUNT_PAGE_SIZE_MAX)"
            inputmode="numeric"
            class="h-8 w-20 rounded-lg border border-black/10 bg-black/2 px-2 text-xs text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40 transition-colors hover:bg-black/5 dark:border-white/10 dark:bg-white/3 dark:hover:bg-white/10"
            aria-label="Custom accounts per page"
            placeholder="Custom"
            @blur="applyCustomPageSize"
            @keydown.enter="applyCustomPageSize"
          />
          <span class="text-xs text-text-muted">
            Page {{ pagination.page }} / {{ pagination.totalPages }}
          </span>
        </div>
        <div class="flex items-center gap-1.5">
          <button
            type="button"
            :disabled="pagination.page <= 1 || connectionsLoading || refreshingAll"
            class="flex h-8 items-center rounded-lg border border-black/10 px-3 text-xs text-text-main transition-colors hover:bg-black/5 disabled:cursor-not-allowed disabled:opacity-40 dark:border-white/10 dark:hover:bg-white/5"
            @click="page = 1"
          >
            First Page
          </button>
          <button
            type="button"
            :disabled="pagination.page <= 1 || connectionsLoading || refreshingAll"
            class="flex h-8 w-8 items-center justify-center rounded-lg border border-black/10 text-text-main transition-colors hover:bg-black/5 disabled:cursor-not-allowed disabled:opacity-40 dark:border-white/10 dark:hover:bg-white/5"
            aria-label="Previous accounts page"
            @click="page = Math.max(1, page - 1)"
          >
            <AppIcon name="chevron_left" class="text-[16px]" />
          </button>
          <button
            type="button"
            :disabled="
              pagination.page >= pagination.totalPages || connectionsLoading || refreshingAll
            "
            class="flex h-8 w-8 items-center justify-center rounded-lg border border-black/10 text-text-main transition-colors hover:bg-black/5 disabled:cursor-not-allowed disabled:opacity-40 dark:border-white/10 dark:hover:bg-white/5"
            aria-label="Next accounts page"
            @click="page = Math.min(pagination.totalPages, page + 1)"
          >
            <AppIcon name="chevron_right" class="text-[16px]" />
          </button>
          <button
            type="button"
            :disabled="
              pagination.page >= pagination.totalPages || connectionsLoading || refreshingAll
            "
            class="flex h-8 items-center rounded-lg border border-black/10 px-3 text-xs text-text-main transition-colors hover:bg-black/5 disabled:cursor-not-allowed disabled:opacity-40 dark:border-white/10 dark:hover:bg-white/5"
            @click="page = pagination.totalPages"
          >
            Last Page
          </button>
        </div>
      </div>
    </div>


    <Modal v-if="resetCreditsState" is-open title="Codex reset credit expiry" size="full" @close="closeCredits">
      <p class="mb-3 wrap-anywhere text-xs text-text-muted">
        {{ getConnectionLabel(resetCreditsState.connection) || "Codex account" }}
      </p>
      <div
        v-if="resetCreditsState.loading"
        class="flex items-center justify-center gap-2 py-10 text-sm text-text-muted"
      >
        <AppIcon name="progress_activity" class="animate-spin text-[20px]" />
        Loading reset credits...
      </div>
      <div
        v-else-if="resetCreditsState.error"
        class="rounded-xl border border-red-500/20 bg-red-500/10 px-3 py-2 text-sm text-red-800 dark:text-red-300"
      >
        {{ resetCreditsState.error }}
      </div>
      <div v-else-if="resetCreditsState.data?.credits?.length" class="space-y-3">
        <div
          class="flex items-center justify-between rounded-xl border border-black/10 bg-black/2 px-3 py-2 text-xs text-text-muted dark:border-white/10 dark:bg-white/3"
        >
          <span>
            {{ resetCreditsState.data.credits.length }} reset credit{{
              resetCreditsState.data.credits.length === 1 ? "" : "s"
            }}
          </span>
          <span>{{ resetCreditsState.data.availableCount ?? 0 }} available</span>
        </div>
        <div class="overflow-x-auto rounded-xl border border-black/10 dark:border-white/10">
          <table class="w-full min-w-140 text-left text-sm">
            <thead
              class="bg-black/3 text-xs uppercase tracking-wide text-text-muted dark:bg-white/4"
            >
              <tr>
                <th class="px-3 py-2 font-medium">Status</th>
                <th class="px-3 py-2 font-medium">Granted At</th>
                <th class="px-3 py-2 font-medium">Expires At</th>
                <th class="px-3 py-2 font-medium">Remaining</th>
              </tr>
            </thead>
            <tbody>
              <tr
                v-for="(credit, index) in resetCreditsState.data.credits"
                :key="`${credit.status}-${credit.expiresAt || index}`"
                class="border-t border-black/5 dark:border-white/5"
              >
                <td class="px-3 py-2">
                  <span
                    class="rounded-full bg-primary/10 px-2 py-0.5 text-xs font-medium text-primary"
                  >
                    {{ credit.status || "unknown" }}
                  </span>
                </td>
                <td class="px-3 py-2 text-text-muted">{{ formatCreditDate(credit.grantedAt) }}</td>
                <td class="px-3 py-2 text-text-main">{{ formatCreditDate(credit.expiresAt) }}</td>
                <td class="px-3 py-2 font-medium text-text-main">
                  {{ formatTimeRemaining(credit.expiresAt) }}
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>
      <div
        v-else
        class="rounded-xl border border-black/10 bg-black/2 px-3 py-8 text-center text-sm text-text-muted dark:border-white/10 dark:bg-white/3"
      >
        No reset credit details returned for this account.
      </div>
    </Modal>

    <EditConnectionModal
      :is-open="showEditModal"
      :connection="selectedConnection"
      :proxy-pools="proxyPools"
      @save="handleUpdateConnection"
      @close="
        () => {
          showEditModal = false;
          selectedConnection = null;
        }
      "
    />
  </div>
</template>
