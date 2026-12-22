<script setup lang="ts">
import { computed } from "vue";

import Button from "@/components/ui/UiButton.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { maskKey } from "@/utils/maskKey";

const props = defineProps<{
	/** The public path, such as `/v1/embeddings`. */
	path: string;
	body: unknown;
	headers?: Record<string, string>;
	apiKey: string;
	canRun: boolean;
	running: boolean;
	error: string;
	/** The answer, or an example of one before the first run. */
	response: string;
	/** What Copy takes when `response` is shortened. */
	fullResponse?: string;
	latencyMs?: number;
}>();
const emit = defineEmits<{ run: [] }>();

const { copied, copy } = useCopyToClipboard();

function curl(key: string): string {
	const headers = {
		"Content-Type": "application/json",
		Authorization: `Bearer ${key}`,
		...props.headers,
	};
	// A quote inside a single-quoted shell string has to leave it first.
	const data = JSON.stringify(props.body).replaceAll("'", "'\\''");
	return [
		`curl -X POST ${window.location.origin}${props.path}`,
		...Object.entries(headers).map(([name, value]) => `  -H "${name}: ${value}"`),
		`  -d '${data}'`,
	].join(" \\\n");
}

// The screen shows a masked key. Copy gives a command that works.
const shownCurl = computed(() => curl(props.apiKey ? maskKey(props.apiKey) : "YOUR_KEY"));
</script>

<template>
  <div class="mt-1">
    <div class="mb-1.5 flex items-center justify-between gap-2">
      <h3 class="text-xs font-semibold text-text-muted">Request</h3>
      <div class="flex items-center gap-2">
        <Button size="sm" variant="ghost" :icon="copied === 'curl' ? 'check' : 'content_copy'" @click="copy(curl(apiKey || 'YOUR_KEY'), 'curl')">
          {{ copied === "curl" ? "Copied" : "Copy" }}
        </Button>
        <Button size="sm" icon="play_arrow" :loading="running" :disabled="!canRun" @click="emit('run')">Run</Button>
      </div>
    </div>
    <pre class="whitespace-pre-wrap wrap-anywhere rounded-lg bg-sidebar px-3 py-2.5 font-mono text-xs text-text-main">{{ shownCurl }}</pre>
  </div>

  <p v-if="error" role="alert" class="wrap-anywhere text-xs text-danger">{{ error }}</p>

  <div>
    <div class="mb-1.5 flex items-center justify-between gap-2">
      <h3 aria-live="polite" class="text-xs font-semibold text-text-muted">
        {{ latencyMs === undefined ? "Example response" : `Response in ${latencyMs} ms` }}
      </h3>
      <Button
        v-if="latencyMs !== undefined"
        size="sm"
        variant="ghost"
        :icon="copied === 'response' ? 'check' : 'content_copy'"
        @click="copy(fullResponse ?? response, 'response')"
      >
        {{ copied === "response" ? "Copied" : "Copy" }}
      </Button>
    </div>
    <pre class="whitespace-pre-wrap wrap-anywhere rounded-lg bg-sidebar px-3 py-2.5 font-mono text-xs text-text-muted">{{ response }}</pre>
  </div>
</template>
