<script setup lang="ts">
import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";

interface ManualConfig {
	filename: string;
	content: string;
}

const props = withDefaults(
	defineProps<{
		isOpen: boolean;
		title?: string;
		configs?: ManualConfig[];
	}>(),
	{ title: "Manual Configuration", configs: () => [] },
);

const emit = defineEmits<{ close: [] }>();

const { copied, copy } = useCopyToClipboard();
</script>

<template>
  <Modal :is-open="props.isOpen" :title="props.title" size="xl" @close="emit('close')">
    <div class="flex flex-col gap-6">
      <div v-for="config in props.configs" :key="config.filename" class="flex flex-col gap-2">
        <div class="flex items-center justify-between gap-4">
          <span class="text-sm font-medium text-text-main">{{ config.filename }}</span>
          <Button variant="outline" size="sm" :icon="copied === config.filename ? 'check' : 'content_copy'" @click="copy(config.content, config.filename)">
            {{ copied === config.filename ? "Copied" : "Copy" }}
          </Button>
        </div>
        <pre class="max-h-60 overflow-auto whitespace-pre-wrap break-all rounded-lg border border-border bg-surface-2 p-4 font-mono text-xs leading-relaxed">{{ config.content }}</pre>
      </div>
    </div>
  </Modal>
</template>
