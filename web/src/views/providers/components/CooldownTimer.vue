<script setup lang="ts">
import { ref, watch } from "vue";
import { usePageVisible } from "@/hooks/usePageVisible";

const props = defineProps<{ until: string }>();

const remaining = ref("");
const visible = usePageVisible();

watch([() => props.until, visible], ([until, shown], _, onCleanup) => {
	if (!shown) return;
	const deadline = Date.parse(until);
	let timer: ReturnType<typeof setTimeout>;
	function update() {
		const diff = deadline - Date.now();
		if (!Number.isFinite(diff) || diff <= 0) {
			remaining.value = "";
			return;
		}
		const seconds = Math.ceil(diff / 1000);
		const minutes = Math.floor(seconds / 60);
		if (seconds < 60) remaining.value = `${seconds}s`;
		else if (minutes < 60) remaining.value = `${minutes}m ${seconds % 60}s`;
		else remaining.value = `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
		// Long cooldowns only display minutes.
		const delay = minutes >= 60 ? diff - minutes * 60_000 + 1000 : Math.min(1000, diff);
		timer = setTimeout(update, delay);
	}
	update();
	onCleanup(() => clearTimeout(timer));
}, { immediate: true });
</script>

<template>
  <span v-if="remaining" class="inline-flex items-center gap-1 text-xs text-warning tabular-nums">
    <AppIcon name="schedule" class="text-[14px]" />
    <span class="sr-only">Ready in </span>{{ remaining }}
  </span>
</template>
