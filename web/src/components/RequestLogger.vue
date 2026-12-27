<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from "vue";
import Card from "@/components/ui/UiCard.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { usePageVisible } from "@/hooks/usePageVisible";
import { get } from "@/utils/api";
import {
	formatLogTime,
	type LogTone,
	logTone,
	type RequestLogEntry,
} from "@/utils/requestLog";

const TONE_CLASS: Record<LogTone, string> = {
	success: "text-success",
	danger: "text-danger",
	pending: "text-primary animate-pulse",
	neutral: "text-text-muted",
};

const logs = shallowRef<RequestLogEntry[]>([]);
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
		const next = (await get("/api/usage/request-logs", { signal })) as RequestLogEntry[];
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

const count = (tokens: number | null) => tokens?.toLocaleString("en-US") ?? "-";

const rows = computed(() =>
	logs.value.map((log) => ({
		id: log.id,
		time: formatLogTime(log.timestamp),
		model: log.model ?? "-",
		provider: log.provider ?? "-",
		account: log.account ?? "-",
		sent: count(log.promptTokens),
		received: count(log.completionTokens),
		status: log.status ?? "-",
		statusClass: TONE_CLASS[logTone(log.status)],
	})),
);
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
      <!-- biome-ignore lint/a11y/noNoninteractiveTabindex: keyboard users need to scroll the log. -->
      <section tabindex="0" aria-label="Request log" class="p-0 overflow-x-auto max-h-150 overflow-y-auto font-mono text-xs">
        <div v-if="loading && rows.length === 0" class="p-8 text-center text-text-muted">Loading…</div>
        <div v-else-if="rows.length === 0" class="p-8 text-center text-text-muted">{{ failed ? "Nothing to show." : "No requests yet." }}</div>
        <table v-else class="w-full text-left border-collapse whitespace-nowrap">
          <thead class="sticky top-0 bg-surface-2 border-b border-border z-10">
            <tr>
              <th scope="col" class="px-3 py-2 border-r border-border">Time</th>
              <th scope="col" class="px-3 py-2 border-r border-border">Model</th>
              <th scope="col" class="px-3 py-2 border-r border-border">Provider</th>
              <th scope="col" class="px-3 py-2 border-r border-border">Account</th>
              <th scope="col" class="px-3 py-2 border-r border-border text-right">In</th>
              <th scope="col" class="px-3 py-2 border-r border-border text-right">Out</th>
              <th scope="col" class="px-3 py-2">Status</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border/50">
            <tr v-for="row in rows" :key="row.id" class="hover:bg-primary/5 transition-colors">
              <td class="px-3 py-1.5 border-r border-border text-text-muted tabular-nums">{{ row.time }}</td>
              <td class="px-3 py-1.5 border-r border-border font-medium truncate max-w-80" :title="row.model">{{ row.model }}</td>
              <td class="px-3 py-1.5 border-r border-border">
                <span
                  class="inline-block max-w-45 truncate align-middle px-1.5 py-0.5 rounded bg-surface-2 border border-border text-[10px] font-bold"
                  :title="row.provider"
                >{{ row.provider }}</span>
              </td>
              <td class="px-3 py-1.5 border-r border-border truncate max-w-50" :title="row.account">{{ row.account }}</td>
              <td class="px-3 py-1.5 border-r border-border text-right tabular-nums text-primary">{{ row.sent }}</td>
              <td class="px-3 py-1.5 border-r border-border text-right tabular-nums text-success">{{ row.received }}</td>
              <td :class="['px-3 py-1.5 font-bold', row.statusClass]">{{ row.status }}</td>
            </tr>
          </tbody>
        </table>
      </section>
    </Card>
  </div>
</template>
