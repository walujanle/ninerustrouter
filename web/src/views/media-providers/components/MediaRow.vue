<script setup lang="ts">
import { useId } from "vue";

defineProps<{ label: string }>();
defineSlots<{
	/** The control takes `:id="id"`, so the label names it for a screen reader. */
	default(props: { id: string }): unknown;
}>();
const id = useId();
</script>

<template>
  <div class="flex min-w-0 flex-col gap-1.5 sm:flex-row sm:items-center sm:gap-3">
    <label :for="id" class="w-full text-xs font-medium text-text-muted sm:w-20 sm:shrink-0">{{ label }}</label>
    <div class="w-full min-w-0 flex-1">
      <slot :id="id" />
    </div>
  </div>
</template>
