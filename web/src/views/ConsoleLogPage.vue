<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch } from "vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import { CONSOLE_LOG_CONFIG } from "@/constants/config";
import { usePageVisible } from "@/hooks/usePageVisible";
import { del } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { type ConsoleEntry, splitConsoleLine } from "@/utils/consoleLine";

const LEVEL_COLORS: Record<string, string> = {
	log: "text-[#23D18B]",
	info: "text-[#23D18B]",
	warn: "text-[#E5E510]",
	error: "text-[#F87171]",
	debug: "text-[#D9A9EC]",
};
const NAMED_LEVELS = ["warn", "error"];

const logs = shallowRef<ConsoleEntry[]>([]);
const rows = computed(() =>
	logs.value.map(({ line, level }) => ({
		...splitConsoleLine(line),
		color: LEVEL_COLORS[level] || LEVEL_COLORS.log,
		level: NAMED_LEVELS.includes(level) ? level : "",
	})),
);
const connected = ref(false);
const logRef = ref<HTMLElement | null>(null);
const visible = usePageVisible();

/** The stream's "clear" event empties the list. */
function handleClear() {
	return attempt("Could not clear the log.", () => del("/api/translator/console-logs"));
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

// Follow new lines only while the reader is at the bottom.
watch(logs, async () => {
	const el = logRef.value;
	if (!el) return;
	const following = el.scrollHeight - el.scrollTop - el.clientHeight < 40;
	await nextTick();
	if (following) el.scrollTop = el.scrollHeight;
});
</script>

<template>
  <div>
    <Card padding="none" class="overflow-hidden">
      <div class="flex items-center justify-between gap-4 px-4 py-3 sm:px-6">
        <span
          class="inline-flex items-center gap-2 text-sm"
          :class="connected ? 'text-green-800 dark:text-green-400' : 'text-red-800 dark:text-red-400'"
        >
          <span class="size-2 rounded-full" :class="connected ? 'bg-green-500' : 'bg-red-500'" />
          {{ connected ? "Connected" : "Reconnecting…" }}
        </span>
        <Button size="sm" variant="outline" icon="delete" @click="handleClear">
          Clear
        </Button>
      </div>
      <!-- Focusable, because a keyboard scrolls only what has focus. -->
      <div
        ref="logRef"
        :tabindex="0"
        role="log"
        aria-label="Console log"
        aria-live="off"
        class="bg-[#38383A] p-4 text-xs leading-relaxed sm:px-6 font-mono wrap-anywhere h-[max(10rem,calc(100dvh-14rem))] overflow-y-auto"
      >
        <span v-if="logs.length === 0 && connected" class="text-gray-300">Nothing logged yet.</span>
        <span v-else-if="logs.length === 0" class="text-gray-300">Connecting to the log…</span>
        <div v-else class="space-y-1">
          <div v-for="(row, i) in rows" :key="i" class="whitespace-pre-wrap" :class="row.color">
            <!-- Colour alone would hide the level from a screen reader. -->
            <span v-if="row.level" class="sr-only">{{ row.level }}: </span>
            <span class="text-[#9CA3AF]">{{ row.time }}</span>{{ row.symbol
            }}<span class="text-[#7FB4CA]">{{ row.context }}</span>{{ row.message }}
          </div>
        </div>
      </div>
    </Card>
  </div>
</template>
