<script setup lang="ts">
import { computed } from "vue";

import type { WebStep } from "./webTools";

const props = defineProps<{ steps: WebStep[] }>();

const ICONS: Record<WebStep["status"], string> = {
	running: "progress_activity",
	done: "travel_explore",
	error: "warning",
};

/** Two searches can return the same page. */
const sources = computed(() => [
	...new Map(
		props.steps.flatMap((step) => step.sources).map((source) => [source.url, source]),
	).values(),
]);

const host = (url: string) => new URL(url).hostname.replace(/^www\./, "");
</script>

<template>
  <div class="mb-3 rounded-lg border border-border bg-surface px-3 py-2 text-xs text-text-muted">
    <ul role="status" class="space-y-1">
      <li v-for="step in props.steps" :key="step.id" class="flex min-w-0 items-start gap-2">
        <AppIcon
          :name="ICONS[step.status]"
          :class="['mt-0.5 shrink-0 text-[14px]', step.status === 'running' && 'animate-spin', step.status === 'error' && 'text-warning']"
        />
        <span class="min-w-0 wrap-anywhere">{{ step.label }}</span>
      </li>
    </ul>
    <details v-if="sources.length" class="mt-2 border-t border-border pt-2">
      <summary class="cursor-pointer font-medium text-text-main">
        {{ sources.length }} source{{ sources.length === 1 ? "" : "s" }}
      </summary>
      <ul class="mt-1">
        <li v-for="source in sources" :key="source.url">
          <a
            :href="source.url"
            target="_blank"
            rel="noopener noreferrer"
            class="flex min-w-0 items-baseline gap-2 rounded py-1 hover:text-text-main hover:underline"
          >
            <span class="min-w-0 truncate text-text-main">{{ source.title }}</span>
            <span class="max-w-[40%] shrink-0 truncate">{{ host(source.url) }}</span>
          </a>
        </li>
      </ul>
    </details>
  </div>
</template>
