<script setup lang="ts">
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";

const props = defineProps<{ code: string; language: string }>();
const { copied, copy } = useCopyToClipboard();
</script>

<template>
  <div class="overflow-hidden rounded-lg border border-border bg-surface">
    <div class="flex items-center justify-between gap-3 border-b border-border-subtle py-1 pr-1 pl-3 text-xs text-text-muted">
      <span class="min-w-0 truncate font-mono">{{ props.language || "text" }}</span>
      <button
        type="button"
        class="flex min-h-8 shrink-0 items-center gap-1.5 rounded-md px-2 hover:bg-surface-2 hover:text-text-main"
        @click="copy(props.code)"
      >
        <AppIcon :name="copied ? 'check' : 'content_copy'" class="text-[14px]" />
        {{ copied ? "Copied" : "Copy" }}
      </button>
      <span role="status" class="sr-only">{{ copied ? "Copied" : "" }}</span>
    </div>
    <pre class="overflow-x-auto p-3 font-mono text-[13px] leading-6"><code>{{ props.code }}</code></pre>
  </div>
</template>
