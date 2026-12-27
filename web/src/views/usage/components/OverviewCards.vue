<script setup lang="ts">
import { computed } from "vue";

const props = defineProps<{ stats: Record<string, number> }>();
const numbers = new Intl.NumberFormat("en-US");
const metrics = computed(() => [
	{ label: "Requests", value: numbers.format(props.stats.totalRequests || 0) },
	{ label: "Input tokens", value: numbers.format(props.stats.totalPromptTokens || 0) },
	{ label: "Cached tokens", value: numbers.format(props.stats.totalCachedTokens || 0) },
	{ label: "Output tokens", value: numbers.format(props.stats.totalCompletionTokens || 0) },
	{ label: "Estimated cost", value: `$${(props.stats.totalCost || 0).toFixed(2)}` },
]);
</script>

<template>
  <dl class="grid grid-cols-2 gap-px overflow-hidden rounded-xl border border-border bg-border sm:grid-cols-5">
    <div
      v-for="item in metrics"
      :key="item.label"
      class="bg-surface p-4 last:col-span-2 sm:last:col-span-1 xl:px-6 xl:py-5"
    >
      <dt class="text-xs font-medium text-text-muted">{{ item.label }}</dt>
      <dd class="mt-2 wrap-anywhere text-lg font-semibold tabular-nums xl:text-xl">{{ item.value }}</dd>
    </div>
  </dl>
</template>
