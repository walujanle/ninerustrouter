<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import EditConnectionModal from "@/components/EditConnectionModal.vue";
import ProviderIcon from "@/components/ui/ProviderIcon.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import IconButton from "@/components/ui/UiIconButton.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Select from "@/components/ui/UiSelect.vue";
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
const providerFilterOptions = computed(() => [
	{ value: "all", label: "All providers" },
	...providerOptions.value.map((provider) => ({ value: provider, label: providerLabel(provider) })),
]);
const pageSizeOptions = [
	...ACCOUNT_PAGE_SIZE_OPTIONS.map((size) => ({ value: String(size), label: `${size} / page` })),
	{ value: "custom", label: "Custom" },
];
const pagerBusy = computed(() => connectionsLoading.value || refreshingAll.value);
const atFirstPage = computed(() => pagination.value.page <= 1 || pagerBusy.value);
const atLastPage = computed(() => pagination.value.page >= pagination.value.totalPages || pagerBusy.value);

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

function handlePageSizeSelect(nextValue: string) {
	if (nextValue === "custom") return;
	const nextPageSize = Number.parseInt(nextValue, 10);
	if (Number.isFinite(nextPageSize)) {
		page.value = 1;
		pageSize.value = nextPageSize;
		customPageSizeInput.value = String(nextPageSize);
	}
}

function selectAccountFilter(nextValue: string) {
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
    <div class="flex flex-col gap-4">
      <div class="flex flex-wrap items-center justify-between gap-x-6 gap-y-4">
        <div class="flex w-full flex-wrap items-center gap-2 sm:w-auto">
          <Select
            class-name="flex-1 basis-36 sm:w-44 sm:flex-none"
            aria-label="Filter quota providers"
            :options="providerFilterOptions"
            :model-value="providerFilter"
            @update:model-value="selectProvider"
          />
          <Select
            class-name="flex-1 basis-36 sm:w-40 sm:flex-none"
            aria-label="Filter accounts by status"
            :options="ACCOUNT_FILTER_OPTIONS"
            :model-value="accountFilter"
            @update:model-value="selectAccountFilter"
          />
          <Select
            v-if="providerFilter === 'codex'"
            v-model="quotaSortMode"
            class-name="flex-1 basis-48 sm:w-52 sm:flex-none"
            aria-label="Sort Codex quotas by remaining"
            :options="QUOTA_SORT_OPTIONS"
          />
          <Button
            variant="outline"
            icon="hourglass_top"
            :aria-pressed="expiringFirst"
            :active="expiringFirst"
            title="Sort accounts by earliest quota reset time"
            @click="expiringFirst = !expiringFirst"
          >
            Expiring first
          </Button>
        </div>
        <div class="flex items-center gap-4 max-sm:w-full max-sm:justify-between">
          <Toggle v-model="autoRefresh" label="Refresh every minute" />
          <IconButton icon="refresh" label="Refresh all" variant="outline" :loading="refreshingAll" @click="refreshAll()" />
        </div>
      </div>

      <div class="flex flex-wrap items-center justify-between gap-x-6 gap-y-4 border-t border-border pt-4">
        <div class="flex flex-wrap items-center gap-2 max-sm:w-full max-sm:*:flex-1 max-sm:*:px-2">
          <Button
            variant="outline"
            icon="block"
            :disabled="bulkToggling"
            title="Disable connections with depleted quota on the current page"
            @click="handleDisableDepleted"
          >
            Turn off empty
          </Button>
          <Button
            variant="outline"
            icon="check_circle"
            :disabled="bulkToggling"
            title="Enable connections that still have quota on the current page"
            @click="handleEnableAvailable"
          >
            Turn on available
          </Button>
        </div>
        <Toggle
          label="Auto quota tracker"
          :title="quotaAutoTrackerEnabled ? 'Disable auto quota tracker' : 'Enable auto quota tracker'"
          :disabled="!settingsStore.settings"
          :model-value="quotaAutoTrackerEnabled"
          @update:model-value="settingsStore.patchSettings({ quotaAutoTrackerEnabled: $event })"
        />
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
      class="rounded-lg border border-amber-500/20 bg-amber-500/10 px-4 py-3 text-sm text-warning"
    >
      Expiring-first currently reorders accounts inside the current page. Cross-page ordering still
      follows backend pagination.
    </div>

    <div class="grid grid-cols-1 gap-4 lg:grid-cols-2 lg:gap-6">
      <Card
        v-for="conn in sortedConnections"
        :key="conn.id"
        padding="none"
        :class-name="`min-w-0 ${conn.isActive === false ? 'border-dashed' : ''}`"
      >
        <div class="border-b border-border px-4 py-3">
          <div class="flex flex-wrap items-center justify-between gap-x-4 gap-y-3">
            <div class="flex min-w-0 flex-auto basis-40 items-center gap-3">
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
                  class="text-xs text-text-muted truncate"
                >
                  {{ getConnectionSecondaryLabel(conn) }}
                </p>
              </div>
            </div>

            <div class="flex flex-wrap items-center gap-2 max-sm:w-full max-sm:justify-between">
              <template v-if="conn.provider === 'codex'">
                <Tooltip
                  :text="
                    getCodexResetCreditCount(quotaData[conn.id]) > 0
                      ? `Use one Codex reset credit. Available: ${getCodexResetCreditCount(quotaData[conn.id])}`
                      : 'No Codex reset credits available'
                  "
                >
                  <Button
                    variant="outline"
                    size="sm"
                    icon="restart_alt"
                    class-name="min-h-9 tabular-nums"
                    :loading="busy?.id === conn.id && busy.action === 'reset'"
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
                    @click="handleResetCodexLimit(conn)"
                  >
                    {{ getCodexResetCreditCount(quotaData[conn.id]) }}
                  </Button>
                </Tooltip>
                <IconButton
                  icon="schedule"
                  label="View Codex reset credit expiry"
                  :disabled="!!loading[conn.id] || busy?.id === conn.id"
                  @click="handleViewCodexResetCredits(conn)"
                />
              </template>

              <Tooltip
                v-if="canAutoPing(conn)"
                :text="AUTO_PING_TOOLTIP"
              >
                <IconButton
                  icon="bolt"
                  label="Auto-ping"
                  :active="isAutoPinged(conn.id)"
                  :aria-pressed="isAutoPinged(conn.id)"
                  @click="setAutoPing(conn.id, !isAutoPinged(conn.id))"
                />
              </Tooltip>

              <IconButton
                icon="refresh"
                label="Refresh quota"
                :loading="loading[conn.id]"
                :disabled="busy?.id === conn.id"
                @click="fetchQuota(conn.id, conn.provider ?? '', true)"
              />
              <IconButton
                icon="edit"
                label="Edit connection"
                :disabled="busy?.id === conn.id"
                @click="
                  selectedConnection = conn;
                  showEditModal = true;
                "
              />
              <Toggle
                size="sm"
                class-name="ml-1"
                :aria-label="`Active connection ${getConnectionLabel(conn)}`"
                :title="(conn.isActive ?? true) ? 'Disable connection' : 'Enable connection'"
                :model-value="conn.isActive ?? true"
                :disabled="busy?.id === conn.id"
                @update:model-value="(v: boolean) => handleToggleConnectionActive(conn.id, v)"
              />
              <IconButton
                icon="delete"
                label="Delete connection"
                variant="danger"
                class="ml-1"
                :loading="busy?.id === conn.id && busy.action === 'delete'"
                :disabled="busy?.id === conn.id"
                @click="handleDeleteConnection(conn)"
              />
            </div>
          </div>
        </div>

        <div class="p-4">
          <div v-if="loading[conn.id]" class="py-6 text-center text-text-muted">
            <AppIcon name="progress_activity" class="text-[28px] animate-spin" />
          </div>
          <div v-else-if="errors[conn.id]" class="py-6 text-center">
            <AppIcon name="error" class="text-[28px] text-danger" />
            <p class="mt-2 text-sm text-text-muted">{{ errors[conn.id] }}</p>
          </div>
          <div v-else-if="quotaData[conn.id]?.message" class="py-6 text-center">
            <p class="text-sm text-text-muted">{{ quotaData[conn.id]?.message }}</p>
          </div>
          <QuotaTable
            v-else
            :quotas="filterQuotasByVisibility(conn.provider ?? '', quotaData[conn.id]?.quotas || [], quotaVisibility)"
            compact
            sort-mode="default"
            :show-sort-label="conn.provider === 'codex' && quotaSortMode !== 'default'"
            :on-hide-quota="(quotaRow: NormalizedQuota) => setQuotaHidden(conn.provider ?? '', quotaRow, true)"
          />
          <div
            v-if="getHiddenQuotaRows(conn.provider ?? '', quotaData[conn.id]?.quotas || [], quotaVisibility).length > 0"
            class="mt-4 flex min-w-0 items-center gap-2 border-t border-border pt-4 text-xs text-text-muted"
          >
            <AppIcon name="visibility_off" class="shrink-0 text-[14px]" />
            <span class="shrink-0">Hidden:</span>
            <div class="flex min-w-0 flex-1 flex-wrap items-center gap-2">
              <button
                v-for="quotaRow in getHiddenQuotaRows(
                  conn.provider ?? '',
                  quotaData[conn.id]?.quotas || [],
                  quotaVisibility,
                )"
                :key="getQuotaVisibilityKey(quotaRow)"
                type="button"
                class="min-h-7 max-w-full truncate rounded-lg border border-border px-2.5 transition-colors hover:bg-surface-2 hover:text-text-main"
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

    <div class="flex flex-wrap items-center justify-between gap-x-6 gap-y-4">
      <span class="text-sm text-text-muted">{{ connectionsPageSummary }}</span>
      <div class="flex flex-wrap items-center gap-2">
        <Select
          class-name="w-32"
          aria-label="Accounts per page"
          :options="pageSizeOptions"
          :model-value="isCustomPageSize ? 'custom' : String(pageSize)"
          @update:model-value="handlePageSizeSelect"
        />
        <Input
          v-model="customPageSizeInput"
          class-name="w-20"
          type="number"
          min="1"
          :max="String(ACCOUNT_PAGE_SIZE_MAX)"
          inputmode="numeric"
          aria-label="Custom accounts per page"
          placeholder="Custom"
          @blur="applyCustomPageSize"
          @keydown.enter="applyCustomPageSize"
        />
      </div>
      <div class="flex flex-wrap items-center gap-2">
        <Button variant="outline" :disabled="atFirstPage" @click="page = 1">First</Button>
        <IconButton icon="chevron_left" label="Previous accounts page" variant="outline" :disabled="atFirstPage" @click="page = Math.max(1, page - 1)" />
        <span class="px-2 text-sm tabular-nums text-text-muted">Page {{ pagination.page }} / {{ pagination.totalPages }}</span>
        <IconButton icon="chevron_right" label="Next accounts page" variant="outline" :disabled="atLastPage" @click="page = Math.min(pagination.totalPages, page + 1)" />
        <Button variant="outline" :disabled="atLastPage" @click="page = pagination.totalPages">Last</Button>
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
          class="flex items-center justify-between rounded-xl border border-border bg-surface-2 px-3 py-2 text-xs text-text-muted"
        >
          <span>
            {{ resetCreditsState.data.credits.length }} reset credit{{
              resetCreditsState.data.credits.length === 1 ? "" : "s"
            }}
          </span>
          <span>{{ resetCreditsState.data.availableCount ?? 0 }} available</span>
        </div>
        <div class="overflow-x-auto rounded-xl border border-border">
          <table class="w-full min-w-140 text-left text-sm">
            <thead
              class="bg-surface-2 text-xs text-text-muted"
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
        class="rounded-xl border border-border bg-surface-2 px-3 py-8 text-center text-sm text-text-muted"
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
