<script setup lang="ts">
import { BarElement, CategoryScale, Chart as ChartJS, Tooltip as ChartTooltip, LinearScale } from "chart.js";
import { computed, ref } from "vue";
import { Bar } from "vue-chartjs";

import SegmentedControl from "@/components/ui/SegmentedControl.vue";
import Card from "@/components/ui/UiCard.vue";
import { fmtCompactTokens } from "@/utils/formatTokens";
import { hexToRgba, tooltipStyle, useTickColor } from "./chartStyle";

ChartJS.register(CategoryScale, LinearScale, BarElement, ChartTooltip);

const COLORS = ["#6366f1", "#14b8a6", "#f59e0b", "#ef4444", "#8b5cf6", "#06b6d4", "#10b981", "#f97316"];
const MEASURES = [
	{ value: "tokens", label: "Tokens" },
	{ value: "requests", label: "Requests" },
];

const props = defineProps<{
	title: string;
	rows: { name: string; tokens: number; requests: number }[];
	/** Show only this many of the largest rows. */
	limit?: number;
	/** Long names fit beside a horizontal bar. */
	horizontal?: boolean;
}>();

const measure = ref("tokens");
const tickColor = useTickColor();

const bars = computed(() =>
	props.rows
		.map((row) => ({ name: row.name, value: measure.value === "tokens" ? row.tokens : row.requests }))
		.filter(({ value }) => value > 0)
		.sort((a, b) => b.value - a.value)
		.slice(0, props.limit),
);
const summary = computed(() =>
	`${props.title}: ${bars.value.map(({ name, value }) => `${name} ${format(value)}`).join(", ")}`,
);

function format(value: number): string {
	return measure.value === "tokens" ? fmtCompactTokens(value) : String(value);
}

function shorten(name: string): string {
	const max = props.horizontal ? 22 : 10;
	return name.length > max ? `${name.slice(0, max)}…` : name;
}

const chartData = computed(() => ({
	labels: bars.value.map(({ name }) => name),
	datasets: [
		{
			data: bars.value.map(({ value }) => value),
			backgroundColor: bars.value.map((_, i) => hexToRgba(COLORS[i % COLORS.length], 0.85)),
			hoverBackgroundColor: bars.value.map((_, i) => COLORS[i % COLORS.length]),
			borderRadius: 4,
		},
	],
}));

const chartOptions = computed(() => {
	const ticks = { color: tickColor.value, font: { size: 10 } };
	const names = {
		grid: { display: false },
		border: { display: false },
		ticks: {
			...ticks,
			autoSkip: false,
			maxRotation: 0,
			callback: (_: unknown, index: number) => shorten(bars.value[index]?.name ?? ""),
		},
	};
	const values = {
		grid: { color: "rgba(128,128,128,0.1)" },
		border: { display: false },
		ticks: { ...ticks, callback: (value: number | string) => format(Number(value)) },
	};
	return {
		indexAxis: props.horizontal ? ("y" as const) : ("x" as const),
		responsive: true,
		animation: false as const,
		maintainAspectRatio: false,
		plugins: {
			legend: { display: false },
			tooltip: {
				...tooltipStyle,
				callbacks: { label: ({ raw }: { raw: unknown }) => format(Number(raw)) },
			},
		},
		scales: props.horizontal ? { x: values, y: names } : { x: names, y: values },
	};
});
</script>

<template>
  <Card class="flex min-w-0 flex-col gap-3 p-3 sm:p-4">
    <div class="flex flex-wrap items-center justify-between gap-2">
      <h2 class="text-sm font-semibold">{{ title }}</h2>
      <SegmentedControl v-model="measure" size="sm" :aria-label="`${title} measure`" :options="MEASURES" />
    </div>
    <p v-if="!bars.length" class="flex h-45 items-center justify-center text-sm text-text-muted">No usage yet.</p>
    <div v-else class="h-45 w-full">
      <Bar role="img" :aria-label="summary" :data="chartData" :options="chartOptions" />
    </div>
  </Card>
</template>
