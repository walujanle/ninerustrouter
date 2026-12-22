<script lang="ts">
const numberFormat = new Intl.NumberFormat();
export const fmt = (n?: number) => numberFormat.format(n || 0);
export const fmtCost = (n?: number) => `$${(n || 0).toFixed(2)}`;

export function fmtTime(iso?: string | null): string {
	if (!iso) return "Never";
	const diffMins = Math.floor((Date.now() - new Date(iso).getTime()) / 60000);
	if (diffMins < 1) return "Just now";
	if (diffMins < 60) return `${diffMins}m ago`;
	if (diffMins < 1440) return `${Math.floor(diffMins / 60)}h ago`;
	return new Date(iso).toLocaleDateString();
}
</script>

<script setup lang="ts">
import { computed, defineComponent, h, onMounted, ref, watch } from "vue";

import Card from "@/components/ui/UiCard.vue";

interface Column {
	field: string;
	label: string;
	align?: string;
}

const props = withDefaults(
	defineProps<{
		title: string;
		columns: Column[];
		groupedData: Array<Record<string, any>>;
		sortBy: string;
		sortOrder: string;
		viewMode: string;
		storageKey: string;
		emptyMessage: string;
	}>(),
	{},
);

const emit = defineEmits<{ "toggle-sort": [field: string] }>();

const ValueCells = defineComponent({
	props: {
		item: { type: Object as () => Record<string, any>, required: true },
		viewMode: { type: String, required: true },
		isSummary: { type: Boolean, default: false },
	},
	setup(p) {
		return () => {
			const item = p.item;
			if (p.viewMode === "tokens") {
				return [
					h("td", { class: "px-4 py-3 text-right text-text-muted" }, p.isSummary && item.promptTokens === undefined ? "—" : fmt(item.promptTokens)),
					h("td", { class: "px-4 py-3 text-right text-text-muted" }, item.cachedTokens ? fmt(item.cachedTokens) : "—"),
					h("td", { class: "px-4 py-3 text-right text-text-muted" }, p.isSummary && item.completionTokens === undefined ? "—" : fmt(item.completionTokens)),
					h("td", { class: "px-4 py-3 text-right font-medium" }, fmt(item.totalTokens)),
				];
			}
			return [
				h("td", { class: "px-4 py-3 text-right text-text-muted" }, p.isSummary && item.inputCost === undefined ? "—" : fmtCost(item.inputCost)),
				h("td", { class: "px-4 py-3 text-right text-text-muted" }, item.cachedCost ? fmtCost(item.cachedCost) : "—"),
				h("td", { class: "px-4 py-3 text-right text-text-muted" }, p.isSummary && item.outputCost === undefined ? "—" : fmtCost(item.outputCost)),
				h("td", { class: "px-4 py-3 text-right font-medium text-warning" }, fmtCost(item.totalCost || item.cost)),
			];
		};
	},
});

const pageSize = 50;
const page = ref(1);
const search = ref("");
const filtered = computed(() => {
	const term = search.value.trim().toLowerCase();
	if (!term) return props.groupedData;
	return props.groupedData.filter((group) => group.groupKey.toLowerCase().includes(term));
});
const pages = computed(() => Math.max(1, Math.ceil(filtered.value.length / pageSize)));
const rows = computed(() => filtered.value.slice((page.value - 1) * pageSize, page.value * pageSize));
watch([search, () => props.sortBy, () => props.sortOrder], () => { page.value = 1; });
watch(pages, (count) => { page.value = Math.min(page.value, count); });

const expanded = ref<Set<string>>(new Set());

onMounted(() => {
	try {
		const saved = localStorage.getItem(props.storageKey);
		if (saved) expanded.value = new Set(JSON.parse(saved));
	} catch {
		// Blocked or unreadable storage: start with every group closed.
	}
});

watch(
	() => expanded.value,
	(value) => {
		try {
			localStorage.setItem(props.storageKey, JSON.stringify([...value]));
		} catch {
			// Blocked storage only means the open groups are not remembered.
		}
	},
);

function toggleGroup(groupKey: string) {
	const next = new Set(expanded.value);
	next.has(groupKey) ? next.delete(groupKey) : next.add(groupKey);
	expanded.value = next;
}

function ariaSort(field: string): "ascending" | "descending" | "none" {
	if (props.sortBy !== field) return "none";
	return props.sortOrder === "asc" ? "ascending" : "descending";
}

const valueColumns: Record<string, Column[]> = {
	tokens: [
		{ field: "promptTokens", label: "Input Tokens" },
		{ field: "cachedTokens", label: "Cached" },
		{ field: "completionTokens", label: "Output Tokens" },
		{ field: "totalTokens", label: "Total Tokens" },
	],
	costs: [
		{ field: "inputCost", label: "Input Cost" },
		{ field: "cachedCost", label: "Cached Cost" },
		{ field: "outputCost", label: "Output Cost" },
		{ field: "totalCost", label: "Total Cost" },
	],
};
</script>

<template>
  <Card class="overflow-hidden" padding="none">
    <div class="flex flex-wrap items-center justify-between gap-3 p-4 border-b border-border bg-surface-2/50">
      <h2 class="font-semibold">{{ props.title }}</h2>
      <input
        v-if="props.groupedData.length > 10 || search"
        v-model="search"
        type="search"
        :aria-label="`Filter ${props.title}`"
        :placeholder="`Filter by ${props.columns[0].label.toLowerCase()}`"
        class="w-full rounded-lg border border-border bg-surface px-3 py-2 text-sm sm:w-56"
      />
      <nav v-if="pages > 1" aria-label="Usage pages" class="flex items-center gap-2 text-sm">
        <button type="button" class="rounded-md border border-border px-2 py-1.5 disabled:opacity-50" :disabled="page === 1" @click="page--">Previous</button>
        <span role="status" class="tabular-nums">{{ page }} / {{ pages }}</span>
        <button type="button" class="rounded-md border border-border px-2 py-1.5 disabled:opacity-50" :disabled="page === pages" @click="page++">Next</button>
      </nav>
    </div>
    <div class="overflow-x-auto">
      <table :aria-label="props.title" class="w-full text-sm text-left">
        <thead class="bg-surface-2/30 text-text-muted uppercase text-xs">
          <tr>
            <th
              v-for="(col, i) in [...props.columns, ...valueColumns[props.viewMode]]"
              :key="col.field"
              class="p-0"
              :aria-sort="ariaSort(col.field)"
            >
              <button
                type="button"
                class="w-full whitespace-nowrap px-4 py-3 text-xs font-medium uppercase tracking-wide hover:bg-surface-2"
                :class="col.align === 'right' || i >= props.columns.length ? 'text-right' : 'text-left'"
                @click="emit('toggle-sort', col.field)"
              >
                {{ col.label }}
                <AppIcon :name="props.sortBy !== col.field ? 'unfold_more' : props.sortOrder === 'asc' ? 'arrow_upward' : 'arrow_downward'" class="ml-1 inline text-sm" />
              </button>
            </th>
          </tr>
        </thead>
        <tbody class="divide-y divide-border">
          <template v-for="group in rows" :key="group.groupKey">
            <tr
              class="group-summary cursor-pointer hover:bg-surface-2/50 transition-colors"
              @click="toggleGroup(group.groupKey)"
            >
              <td class="px-4 py-3">
                <button
                  type="button"
                  class="flex items-center gap-2 text-left"
                  :aria-expanded="expanded.has(group.groupKey)"
                  @click.stop="toggleGroup(group.groupKey)"
                >
                  <AppIcon
                    name="chevron_right"
                    :class="`text-[18px] text-text-muted transition-transform ${expanded.has(group.groupKey) ? 'rotate-90' : ''}`"
                  />
                  <span :class="`font-medium transition-colors ${group.summary.pending > 0 ? 'text-primary' : ''}`">
                    {{ group.groupKey }}
                  </span>
                </button>
              </td>
              <slot name="summary-cells" :group="group" />
              <ValueCells :item="group.summary" :view-mode="props.viewMode" is-summary />
            </tr>
            <template v-if="expanded.has(group.groupKey)">
              <tr
                v-for="item in group.items"
                :key="`detail-${item.key}`"
                class="group-detail hover:bg-surface-2/20 transition-colors"
              >
                <slot name="detail-cells" :item="item" :group-key="group.groupKey" />
                <ValueCells :item="item" :view-mode="props.viewMode" />
              </tr>
            </template>
          </template>
          <tr v-if="!rows.length">
            <td :colspan="props.columns.length + valueColumns[props.viewMode].length" class="px-6 py-8 text-center text-text-muted">
              {{ search ? "No matching groups." : props.emptyMessage }}
            </td>
          </tr>
        </tbody>
      </table>
    </div>
  </Card>
</template>
