<script setup lang="ts">
import {
	CategoryScale,
	Chart as ChartJS,
	Tooltip as ChartTooltip,
	Filler,
	Legend,
	LinearScale,
	LineElement,
	PointElement,
} from "chart.js";
import { computed, ref, shallowRef, watch } from "vue";
import { Line } from "vue-chartjs";
import Card from "@/components/ui/UiCard.vue";
import { get } from "@/utils/api";
import { fmtCompactTokens } from "@/utils/formatTokens";
import { hexToRgba, tooltipStyle, useTickColor } from "./chartStyle";

ChartJS.register(CategoryScale, LinearScale, LineElement, PointElement, ChartTooltip, Legend, Filler);

const props = withDefaults(defineProps<{ period?: string }>(), { period: "7d" });

const data = shallowRef<Array<Record<string, any>>>([]);
const loading = ref(true);
const failed = ref(false);
const viewMode = ref("tokens");

const fmtTokens = (n: number) => fmtCompactTokens(n);
const fmtCost = (n: number) => `$${(n || 0).toFixed(4)}`;
const fmtRequests = (n: number) => String(n || 0);

const VIEW_MODES = [
	{ value: "tokens", label: "Tokens" },
	{ value: "requests", label: "Requests" },
	{ value: "cost", label: "Cost" },
];

const VIEW_CONFIG: Record<string, { dataKey: string; color: string; formatter: (n: number) => string; label: string }> = {
	tokens: { dataKey: "tokens", color: "#6366f1", formatter: fmtTokens, label: "Tokens" },
	requests: { dataKey: "requests", color: "#14b8a6", formatter: fmtRequests, label: "Requests" },
	cost: { dataKey: "cost", color: "#f59e0b", formatter: fmtCost, label: "Cost" },
};

watch(() => props.period, async (period, _oldPeriod, onCleanup) => {
	const controller = new AbortController();
	const { signal } = controller;
	onCleanup(() => controller.abort());
	loading.value = true;
	failed.value = false;
	try {
		const next = (await get(`/api/usage/chart?period=${period}`, { signal })) as Array<Record<string, any>>;
		if (!Array.isArray(next)) throw new Error("Invalid chart data");
		if (!signal.aborted) data.value = next;
	} catch {
		if (!signal.aborted) {
			failed.value = true;
			data.value = [];
		}
	} finally {
		if (!signal.aborted) loading.value = false;
	}
}, { immediate: true });

const cfg = computed(() => VIEW_CONFIG[viewMode.value]);
const hasData = computed(() => data.value.some((d) => (d[cfg.value.dataKey] || 0) > 0));

const tickColor = useTickColor();

const chartData = computed(() => ({
	labels: data.value.map((d) => d.label),
	datasets: [
		{
			data: data.value.map((d) => d[cfg.value.dataKey] || 0),
			borderColor: cfg.value.color,
			borderWidth: 2,
			pointRadius: 0,
			pointHoverRadius: 4,
			tension: 0.4,
			fill: true,
			backgroundColor: (context: any) => {
				const { ctx, chartArea } = context.chart;
				if (!chartArea) return "transparent";
				const g = ctx.createLinearGradient(0, chartArea.top, 0, chartArea.bottom);
				g.addColorStop(0.05, hexToRgba(cfg.value.color, 0.25));
				g.addColorStop(0.95, hexToRgba(cfg.value.color, 0));
				return g;
			},
		},
	],
}));

const chartOptions = computed(() => {
	const c = cfg.value;
	return {
		responsive: true,
		animation: false as const,
		maintainAspectRatio: false,
		plugins: {
			legend: { display: false },
			tooltip: {
				...tooltipStyle,
				callbacks: {
					label: (ctx: any) => `${c.label}: ${c.formatter(ctx.parsed.y)}`,
				},
			},
		},
		scales: {
			x: {
				grid: { color: "rgba(128,128,128,0.1)" },
				border: { display: false },
				ticks: { color: tickColor.value, font: { size: 10 }, maxRotation: 0 },
			},
			y: {
				grid: { color: "rgba(128,128,128,0.1)" },
				border: { display: false },
				ticks: { color: tickColor.value, font: { size: 10 }, callback: (v: any) => c.formatter(Number(v)) },
			},
		},
	};
});
</script>

<template>
  <Card class="flex min-w-0 flex-col gap-3 p-3 sm:p-4">
    <div
      class="grid w-full items-center gap-1 rounded-lg border border-border bg-surface-2 p-1 sm:w-auto sm:self-start"
      :style="{ gridTemplateColumns: `repeat(${VIEW_MODES.length}, minmax(0, 1fr))` }"
    >
      <button
        v-for="m in VIEW_MODES"
        :key="m.value"
        type="button"
        :class="`px-3 py-1 rounded-md text-sm font-medium transition-colors ${viewMode === m.value ? 'bg-brand-700 text-white shadow-sm' : 'text-text-muted hover:text-text-main hover:bg-surface-3'}`"
        :aria-pressed="viewMode === m.value"
        @click="viewMode = m.value"
      >
        {{ m.label }}
      </button>
    </div>

    <div v-if="loading" class="h-48 flex items-center justify-center text-text-muted text-sm">Loading...</div>
    <p v-else-if="failed" role="alert" class="py-8 text-center text-sm text-danger">Could not load the chart for this period.</p>
    <div v-else-if="!hasData" class="h-48 flex items-center justify-center text-text-muted text-sm">No data for this period</div>
    <div v-else class="h-55 w-full">
      <Line aria-label="Usage over time" :data="chartData" :options="chartOptions" />
    </div>
  </Card>
</template>
