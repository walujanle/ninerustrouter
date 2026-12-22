<script setup lang="ts">
import { computed, defineAsyncComponent, defineComponent, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import { useRoute, useRouter } from "vue-router";
import Badge from "@/components/ui/UiBadge.vue";
import Card from "@/components/ui/UiCard.vue";
import { useProviders } from "@/constants/providers";
import { usePageVisible } from "@/hooks/usePageVisible";
import { get } from "@/utils/api";
import { groupUsage } from "@/utils/groupUsage";
import OverviewCards from "@/views/usage/components/OverviewCards.vue";
import UsageBarChart from "@/views/usage/components/UsageBarChart.vue";
import UsageChart from "@/views/usage/components/UsageChart.vue";
import UsageTable, { fmt, fmtTime } from "@/views/usage/components/UsageTable.vue";

const ProviderTopology = defineAsyncComponent(() => import("@/views/usage/components/ProviderTopology.vue"));
const now = shallowRef(Date.now());

function timeAgo(timestamp: string | number): string {
	const diff = Math.floor((now.value - new Date(timestamp).getTime()) / 1000);
	if (diff < 60) return `${diff}s ago`;
	if (diff < 3600) return `${Math.floor(diff / 60)}m ago`;
	if (diff < 86400) return `${Math.floor(diff / 3600)}h ago`;
	return `${Math.floor(diff / 86400)}d ago`;
}

// A single clock updates the visible rows without re-rendering the parent.
const TimeAgo = defineComponent({
	name: "TimeAgo",
	props: { timestamp: { type: [String, Number], required: true } },
	setup(taProps) {
		return () => timeAgo(taProps.timestamp);
	},
});

const props = defineProps<{ period: string }>();

const router = useRouter();
const route = useRoute();
const { AI_PROVIDERS, FREE_PROVIDERS } = useProviders();

const sortBy = computed(() => {
	const field = route.query.sortBy;
	if (field === "cost") return "totalCost";
	if (typeof field === "string") return field;
	return activeColumns.value[0].field;
});
const sortOrder = computed(() => (route.query.sortOrder as string) || "asc");

const stats = shallowRef<Record<string, any> | null>(null);
const activity = shallowRef<Record<string, any> | null>(null);
const pending = shallowRef<Record<string, any> | null>(null);
let pendingSnapshot = "";
const loading = ref(true);
const fetching = ref(false);
const tableView = ref("model");
const viewMode = ref("costs");
const providers = shallowRef<Array<Record<string, any>>>([]);
const period = computed(() => props.period);

// Keep providers without serviceKinds (default LLM) or with "llm" in serviceKinds
function isLLMProvider(id: string) {
	const p = AI_PROVIDERS[id];
	if (!p?.serviceKinds) return true;
	return p.serviceKinds.includes("llm");
}

const MODEL_COLUMNS = [
	{ field: "rawModel", label: "Model" },
	{ field: "provider", label: "Provider" },
	{ field: "requests", label: "Requests", align: "right" },
	{ field: "lastUsed", label: "Last Used", align: "right" },
];
const ACCOUNT_COLUMNS = [
	{ field: "rawModel", label: "Model" },
	{ field: "provider", label: "Provider" },
	{ field: "accountName", label: "Account" },
	{ field: "requests", label: "Requests", align: "right" },
	{ field: "lastUsed", label: "Last Used", align: "right" },
];
const API_KEY_COLUMNS = [
	{ field: "keyName", label: "API Key Name" },
	{ field: "rawModel", label: "Model" },
	{ field: "provider", label: "Provider" },
	{ field: "requests", label: "Requests", align: "right" },
	{ field: "lastUsed", label: "Last Used", align: "right" },
];
const ENDPOINT_COLUMNS = [
	{ field: "endpoint", label: "Endpoint" },
	{ field: "rawModel", label: "Model" },
	{ field: "provider", label: "Provider" },
	{ field: "requests", label: "Requests", align: "right" },
	{ field: "lastUsed", label: "Last Used", align: "right" },
];
const activeColumns = computed(() => {
	switch (tableView.value) {
		case "model": return MODEL_COLUMNS;
		case "account": return ACCOUNT_COLUMNS;
		case "apiKey": return API_KEY_COLUMNS;
		default: return ENDPOINT_COLUMNS;
	}
});
const TABLE_OPTIONS = [
	{ value: "model", label: "Usage by Model" },
	{ value: "account", label: "Usage by Account" },
	{ value: "apiKey", label: "Usage by API Key" },
	{ value: "endpoint", label: "Usage by Endpoint" },
];
const providersRequest = new AbortController();
onMounted(() => {
	const { signal } = providersRequest;
	Promise.all([
		fetch("/api/providers", { signal }).then((r) => (r.ok ? r.json() : null)),
		fetch("/api/provider-nodes", { signal }).then((r) => (r.ok ? r.json() : null)),
	])
		.then(([d, nodesData]) => {
			if (signal.aborted) return;
			const nodeNameMap: Record<string, string> = {};
			for (const node of nodesData?.nodes || []) {
				nodeNameMap[node.id] = node.name;
			}
			const seen = new Set<string>();
			const unique = (d?.connections || [])
				.filter((c: any) => {
					if (c.isActive === false) return false;
					if (!isLLMProvider(c.provider)) return false;
					if (seen.has(c.provider)) return false;
					seen.add(c.provider);
					return true;
				})
				.map((c: any) => ({ ...c, nodeName: nodeNameMap[c.provider] || null }));
			const noAuthProviders = Object.values(FREE_PROVIDERS)
				.filter((p: any) => p.noAuth && !seen.has(p.id) && isLLMProvider(p.id))
				.map((p: any) => ({ provider: p.id, name: p.name }));
			providers.value = [...unique, ...noAuthProviders];
		})
		.catch(() => {});
});

watch(period, async (value, _oldValue, onCleanup) => {
	const controller = new AbortController();
	const { signal } = controller;
	onCleanup(() => controller.abort());
	fetching.value = true;
	try {
		const data = (await get(`/api/usage/stats?period=${value}`, { signal })) as Record<string, any> | null;
		if (!signal.aborted) stats.value = data;
	} catch {
		// Never attribute a previous period to the newly selected range.
		if (!signal.aborted) stats.value = null;
	} finally {
		if (!signal.aborted) {
			loading.value = false;
			fetching.value = false;
		}
	}
}, { immediate: true });

const visible = usePageVisible();
onBeforeUnmount(() => providersRequest.abort());

// The server sends a current snapshot on connection, including after a hidden tab resumes.
watch(visible, (shown, _, onCleanup) => {
	if (!shown) return;
	const stream = new EventSource("/api/usage/stream");
	onCleanup(() => stream.close());
	stream.onmessage = (event) => {
		try {
			const data = JSON.parse(event.data);
			// The initial event also carries all-time aggregates. Keep only live fields.
			activity.value = {
				activeRequests: data.activeRequests,
				recentRequests: data.recentRequests,
				errorProvider: data.errorProvider,
			};
			const nextPending = JSON.stringify(data.pending || {});
			if (nextPending !== pendingSnapshot) {
				pendingSnapshot = nextPending;
				pending.value = data.pending || {};
			}
		} catch {
			// Skip an unreadable event. The next one replaces it.
		}
	};
}, { immediate: true });

const providerRows = computed(() =>
	Object.entries(stats.value?.byProvider ?? {}).map(([name, row]) => usageRow(name, row)),
);
const modelRows = computed(() =>
	Object.values(stats.value?.byModel ?? {}).map((row: any) => usageRow(row.rawModel || "Unknown", row)),
);

function usageRow(name: string, row: any) {
	return {
		name,
		tokens: (row.promptTokens || 0) + (row.completionTokens || 0),
		requests: row.requests || 0,
	};
}

const showTimestamps = computed(() => visible.value && !!(activity.value ?? stats.value)?.recentRequests?.length);
watch(showTimestamps, (shown, _, onCleanup) => {
	if (!shown) return;
	now.value = Date.now();
	const clock = setInterval(() => { now.value = Date.now(); }, 1000);
	onCleanup(() => clearInterval(clock));
});

function toggleSort(field: string) {
	const params = new URLSearchParams(route.query as Record<string, string>);
	params.set("sortBy", field);
	if (sortBy.value === field) {
		params.set("sortOrder", sortOrder.value === "asc" ? "desc" : "asc");
	} else {
		params.set("sortOrder", "asc");
	}
	router.replace(`?${params.toString()}`);
}

const activeTableConfig = computed(() => {
	const s = stats.value;
	if (!s) return null;
	switch (tableView.value) {
		case "model": {
			const pendingMap = (pending.value ?? s.pending)?.byModel || {};
			return {
				groupedData: groupUsage(s.byModel, pendingMap, "rawModel", sortBy.value, sortOrder.value),
				storageKey: "usage-stats:expanded-models",
				emptyMessage: "No usage recorded yet.",
			};
		}
		case "account": {
			const pendingMap: Record<string, number> = {};
			const accountPending = (pending.value ?? s.pending)?.byAccount;
			if (accountPending) {
				Object.entries(s.byAccount || {}).forEach(([accountKey, data]: [string, any]) => {
					const connPending = accountPending[data.connectionId];
					if (connPending) {
						const modelKey = data.provider ? `${data.rawModel} (${data.provider})` : data.rawModel;
						pendingMap[accountKey] = connPending[modelKey] || 0;
					}
				});
			}
			return {
				groupedData: groupUsage(s.byAccount, pendingMap, "accountName", sortBy.value, sortOrder.value),
				storageKey: "usage-stats:expanded-accounts",
				emptyMessage: "No account-specific usage recorded yet.",
			};
		}
		case "apiKey":
			return {
				groupedData: groupUsage(s.byApiKey, {}, "keyName", sortBy.value, sortOrder.value),
				storageKey: "usage-stats:expanded-apikeys",
				emptyMessage: "No API key usage recorded yet.",
			};
		default:
			return {
				groupedData: groupUsage(s.byEndpoint, {}, "endpoint", sortBy.value, sortOrder.value),
				storageKey: "usage-stats:expanded-endpoints",
				emptyMessage: "No endpoint usage recorded yet.",
			};
	}
});
</script>

<template>
  <div v-if="loading || (fetching && !stats)" role="status" class="py-12 text-center text-text-muted">Loading usage statistics…</div>
  <div v-else-if="!stats" role="alert" class="text-text-muted">Failed to load usage statistics.</div>

  <div v-else :aria-busy="fetching" class="flex min-w-0 flex-col gap-5">
    <!-- Overview cards -->
    <OverviewCards :stats="stats" />

    <!-- Provider topology + Recent Requests -->
    <div class="grid min-w-0 grid-cols-1 items-stretch gap-2 lg:grid-cols-[minmax(0,2fr)_minmax(280px,1fr)]">
      <ProviderTopology
        v-if="providers.length"
        :providers="providers"
        :active-requests="(activity ?? stats).activeRequests || []"
        :last-provider="(activity ?? stats).recentRequests?.[0]?.provider || ''"
        :error-provider="(activity ?? stats).errorProvider || ''"
      />
      <div v-else class="grid min-h-36 place-items-center rounded-xl border border-border bg-surface text-sm text-text-muted">No providers connected</div>
      <Card class="flex min-w-0 flex-col overflow-hidden max-h-80 sm:max-h-120" padding="sm">
        <div class="px-1 py-2 border-b border-border shrink-0">
          <h2 class="text-sm font-semibold">Recent requests</h2>
        </div>

        <div v-if="!((activity ?? stats).recentRequests || []).length" class="min-h-20 flex-1 flex items-center justify-center text-text-muted text-sm">
          No requests yet.
        </div>
        <!-- biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard users need to scroll the request list. -->
        <section v-else tabindex="0" aria-label="Recent requests" class="flex-1 overflow-y-auto">
          <table class="w-full min-w-75 border-collapse text-xs">
            <thead class="sticky top-0 bg-bg z-10">
              <tr class="border-b border-border">
                <th class="py-1.5 text-left font-semibold text-text-muted w-2"><span class="sr-only">Status</span></th>
                <th class="py-1.5 text-left font-semibold text-text-muted">Model</th>
                <th class="py-1.5 text-right font-semibold text-text-muted whitespace-nowrap">In / Out</th>
                <th class="py-1.5 text-right font-semibold text-text-muted">When</th>
              </tr>
            </thead>
            <tbody class="divide-y divide-border/50">
              <tr
                v-for="(r, i) in (activity ?? stats).recentRequests || []"
                :key="i"
                class="hover:bg-surface-2 transition-colors"
              >
                <td class="py-1.5">
                  <span class="sr-only">{{ r.status || "Success" }}</span>
                  <span :class="`block w-1.5 h-1.5 rounded-full ${!r.status || r.status === 'ok' || r.status === 'success' ? 'bg-success' : 'bg-danger'}`" />
                </td>
                <td class="py-1.5 font-mono truncate max-w-30" :title="r.model">{{ r.model }}</td>
                <td class="py-1.5 text-right whitespace-nowrap">
                  <span class="text-primary">{{ fmt(r.promptTokens) }}↑</span>
                  {{ " " }}
                  <span class="text-success">{{ fmt(r.completionTokens) }}↓</span>
                </td>
                <td class="py-1.5 text-right text-text-muted whitespace-nowrap">
                  <TimeAgo :timestamp="r.timestamp" />
                </td>
              </tr>
            </tbody>
          </table>
        </section>
      </Card>
    </div>

    <!-- Token / Cost chart - sync period -->
    <UsageChart :period="period" />

    <!-- Provider and model breakdown charts -->
    <div v-if="stats.byProvider || stats.byModel" class="grid min-w-0 grid-cols-1 gap-2 lg:grid-cols-2">
      <UsageBarChart title="By provider" :rows="providerRows" />
      <UsageBarChart title="Top models" :rows="modelRows" :limit="5" horizontal />
    </div>

    <!-- Table with dropdown selector -->
    <div class="flex flex-col gap-3">
      <div class="flex flex-col gap-2 sm:flex-row sm:items-center sm:justify-between">
        <select
          v-model="tableView"
          aria-label="Table view"
          class="w-full rounded-lg border border-border bg-surface px-3 py-1.5 text-sm font-medium text-text-main focus:outline-none focus:ring-2 focus:ring-primary/50 sm:w-auto"
          style="color-scheme: auto"
        >
          <option v-for="opt in TABLE_OPTIONS" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
        </select>
        <div class="grid grid-cols-2 items-center gap-1 rounded-lg border border-border bg-surface-2 p-1 sm:flex">
          <button
            type="button"
            :class="`px-3 py-1 rounded-md text-sm font-medium transition-colors ${viewMode === 'costs' ? 'bg-brand-700 text-white shadow-sm' : 'text-text-muted hover:text-text-main hover:bg-surface-3'}`"
            :aria-pressed="viewMode === 'costs'"
            @click="viewMode = 'costs'"
          >
            Costs
          </button>
          <button
            type="button"
            :class="`px-3 py-1 rounded-md text-sm font-medium transition-colors ${viewMode === 'tokens' ? 'bg-brand-700 text-white shadow-sm' : 'text-text-muted hover:text-text-main hover:bg-surface-3'}`"
            :aria-pressed="viewMode === 'tokens'"
            @click="viewMode = 'tokens'"
          >
            Tokens
          </button>
        </div>
      </div>
      <UsageTable
        v-if="activeTableConfig"
        :title="TABLE_OPTIONS.find(option => option.value === tableView)?.label || 'Usage'"
        :columns="activeColumns"
        :grouped-data="activeTableConfig.groupedData"
        :key="tableView"
        :sort-by="sortBy"
        :sort-order="sortOrder"
        :view-mode="viewMode"
        :storage-key="activeTableConfig.storageKey"
        :empty-message="activeTableConfig.emptyMessage"
        @toggle-sort="toggleSort"
      >
        <template #summary-cells="{ group }">
          <td v-if="tableView !== 'model'" class="px-4 py-3 text-text-muted">—</td>
          <td class="px-4 py-3 text-text-muted">—</td>
          <td class="px-4 py-3 text-right">{{ fmt(group.summary.requests) }}</td>
          <td class="px-4 py-3 text-right text-text-muted whitespace-nowrap">{{ fmtTime(group.summary.lastUsed) }}</td>
        </template>

        <template #detail-cells="{ item, groupKey }">
          <td v-if="tableView !== 'model'" class="px-4 py-3 font-medium" :class="{ 'font-mono': tableView === 'endpoint' }">{{ groupKey }}</td>
          <td class="px-4 py-3 font-medium" :class="{ 'text-primary': item.pending > 0 }">{{ item.rawModel }}</td>
          <td class="px-4 py-3"><Badge :variant="item.pending > 0 ? 'primary' : 'default'" size="sm">{{ item.provider }}</Badge></td>
          <td class="px-4 py-3 text-right">{{ fmt(item.requests) }}</td>
          <td class="px-4 py-3 text-right text-text-muted whitespace-nowrap">{{ fmtTime(item.lastUsed) }}</td>
        </template>
      </UsageTable>
    </div>
  </div>
</template>
