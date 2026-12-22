<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import Card from "@/components/ui/UiCard.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { usePageVisible } from "@/hooks/usePageVisible";
import { get } from "@/utils/api";

const logs = shallowRef<string[]>([]);
const loading = ref(true);
const failed = ref(false);
const autoRefresh = ref(true);
const visible = usePageVisible();
let pending: AbortController | null = null;

async function fetchLogs(showLoading = true) {
	if (pending) return;
	pending = new AbortController();
	const { signal } = pending;
	if (showLoading) loading.value = true;
	try {
		const next = (await get("/api/usage/request-logs", { signal })) as string[];
		if (!signal.aborted && Array.isArray(next)) logs.value = next;
		failed.value = false;
	} catch {
		if (!signal.aborted) failed.value = true;
	} finally {
		pending = null;
		if (showLoading && !signal.aborted) loading.value = false;
	}
}

onMounted(() => fetchLogs());
watch([autoRefresh, visible], ([enabled, shown], _, onCleanup) => {
	if (!enabled || !shown) return;
	const interval = setInterval(() => fetchLogs(false), 3000);
	onCleanup(() => clearInterval(interval));
}, { immediate: true });
onBeforeUnmount(() => pending?.abort());

interface ParsedLog {
	key: number;
	parts: string[];
	status: string;
	isPending: boolean;
	isFailed: boolean;
	isSuccess: boolean;
}

const parsedLogs = computed<ParsedLog[]>(() => {
	const out: ParsedLog[] = [];
	logs.value.forEach((log, i) => {
		const parts = log.split(" | ");
		if (parts.length < 7) return;
		const status = parts[6];
		out.push({
			key: i,
			parts,
			status,
			isPending: status.includes("PENDING"),
			isFailed: status.includes("FAILED"),
			isSuccess: status.includes("OK"),
		});
	});
	return out;
});
</script>

<template>
  <div class="flex flex-col gap-4">
    <div class="flex flex-wrap gap-2 items-center justify-between">
      <h2 class="text-xl font-semibold">Request log</h2>
      <Toggle v-model="autoRefresh" label="Refresh every 3 seconds" />
    </div>

    <p v-if="failed" role="alert" class="text-sm text-danger">
      Could not load the request log.
      <button type="button" class="underline" @click="fetchLogs()">Retry</button>
    </p>
    <Card class="overflow-hidden bg-black/5 dark:bg-black/20">
      <div class="p-0 overflow-x-auto max-h-150 overflow-y-auto font-mono text-xs">
        <div v-if="loading && logs.length === 0" class="p-8 text-center text-text-muted">Loading…</div>
        <div v-else-if="logs.length === 0" class="p-8 text-center text-text-muted">{{ failed ? "Nothing to show." : "No requests yet." }}</div>
        <table v-else class="w-full text-left border-collapse whitespace-nowrap">
          <thead class="sticky top-0 bg-surface-2 border-b border-border z-10">
            <tr>
              <th class="px-3 py-2 border-r border-border">Time</th>
              <th class="px-3 py-2 border-r border-border">Model</th>
              <th class="px-3 py-2 border-r border-border">Provider</th>
              <th class="px-3 py-2 border-r border-border">Account</th>
              <th class="px-3 py-2 border-r border-border">In</th>
              <th class="px-3 py-2 border-r border-border">Out</th>
              <th class="px-3 py-2">Status</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border/50">
            <tr
              v-for="log in parsedLogs"
              :key="log.key"
              :class="`hover:bg-primary/5 transition-colors ${log.isPending ? 'bg-primary/5' : ''}`"
            >
              <td class="px-3 py-1.5 border-r border-border text-text-muted">{{ log.parts[0] }}</td>
              <td class="px-3 py-1.5 border-r border-border font-medium">{{ log.parts[1] }}</td>
              <td class="px-3 py-1.5 border-r border-border">
                <span class="px-1.5 py-0.5 rounded bg-surface-2 border border-border text-[10px] uppercase font-bold">
                  {{ log.parts[2] }}
                </span>
              </td>
              <td class="px-3 py-1.5 border-r border-border truncate max-w-37.5" :title="log.parts[3]">{{ log.parts[3] }}</td>
              <td class="px-3 py-1.5 border-r border-border text-right text-primary">{{ log.parts[4] }}</td>
              <td class="px-3 py-1.5 border-r border-border text-right text-success">{{ log.parts[5] }}</td>
              <td
                :class="`px-3 py-1.5 font-bold ${log.isSuccess ? 'text-success' : log.isFailed ? 'text-danger' : 'text-primary animate-pulse'}`"
              >
                {{ log.status }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </Card>
  </div>
</template>
