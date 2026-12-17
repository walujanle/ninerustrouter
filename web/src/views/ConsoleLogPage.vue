<script setup lang="ts">
import { ref, shallowRef, watch } from "vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import { CONSOLE_LOG_CONFIG } from "@/constants/config";
import { usePageVisible } from "@/hooks/usePageVisible";

const LOG_LEVEL_COLORS: Record<string, string> = {
	LOG: "text-green-400",
	INFO: "text-blue-400",
	WARN: "text-yellow-400",
	ERROR: "text-red-400",
	DEBUG: "text-purple-400",
};

function lineColor(line: string): string {
	const match = line.match(/\[(\w+)\]/g);
	const levelTag = match ? match[1]?.replace(/\[|\]/g, "") : null;
	return LOG_LEVEL_COLORS[levelTag ?? ""] || "text-green-400";
}

const logs = shallowRef<string[]>([]);
const connected = ref(false);
const logRef = ref<HTMLElement | null>(null);
const visible = usePageVisible();

async function handleClear() {
	try {
		await fetch("/api/translator/console-logs", { method: "DELETE" });
		// UI cleared via SSE "clear" event
	} catch (err) {
		console.error("Failed to clear console logs:", err);
	}
}

watch(visible, (shown, _, onCleanup) => {
	if (!shown) return;
	const es = new EventSource("/api/translator/console-logs/stream");
	onCleanup(() => {
		es.close();
		connected.value = false;
	});

	es.onopen = () => {
		connected.value = true;
	};

	es.onmessage = (e) => {
		const msg = JSON.parse(e.data);
		if (msg.type === "init") {
			logs.value = msg.logs.slice(-CONSOLE_LOG_CONFIG.maxLines);
		} else if (msg.type === "line" || msg.type === "lines") {
			const lines = msg.type === "line" ? [msg.line] : msg.lines;
			const limit = CONSOLE_LOG_CONFIG.maxLines;
			logs.value = lines.length >= limit
				? lines.slice(-limit)
				: logs.value.slice(lines.length - limit).concat(lines);
		} else if (msg.type === "clear") {
			logs.value = [];
		}
	};

	es.onerror = () => {
		connected.value = false;
	};
}, { immediate: true });

// Auto-scroll to bottom on new logs
watch(logs, () => {
	if (!logRef.value) return;
	logRef.value.scrollTop = logRef.value.scrollHeight;
}, { flush: "post" });
</script>

<template>
  <div>
    <Card>
      <div class="flex items-center justify-between px-4 pt-3 pb-2">
        <span
          class="inline-flex items-center gap-1.5 text-xs"
          :class="connected ? 'text-green-800 dark:text-green-400' : 'text-red-800 dark:text-red-400'"
        >
          <span class="size-2 rounded-full" :class="connected ? 'bg-green-500' : 'bg-red-500'" />
          {{ connected ? "Connected" : "Disconnected" }}
        </span>
        <Button size="sm" variant="outline" icon="delete" @click="handleClear">
          Clear
        </Button>
      </div>
      <div
        ref="logRef"
        class="bg-black rounded-b-lg p-4 text-xs font-mono wrap-anywhere h-[max(10rem,calc(100dvh-14rem))] overflow-y-auto"
      >
        <span v-if="logs.length === 0 && connected" class="text-gray-300">No console logs yet.</span>
        <span v-else-if="logs.length === 0" class="text-red-400">
          Log stream disconnected. Reload the page to reconnect.
        </span>
        <div v-else class="space-y-0.5">
          <div v-for="(line, i) in logs" :key="i">
            <span :class="lineColor(line)">{{ line }}</span>
          </div>
        </div>
      </div>
    </Card>
  </div>
</template>
