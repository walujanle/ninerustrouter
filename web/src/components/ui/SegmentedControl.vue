<script setup lang="ts">
import { cn } from "@/utils/cn";

const props = withDefaults(
	defineProps<{
		options?: Array<{ value: string; label: string; icon?: string }>;
		modelValue?: string;
		size?: "sm" | "md" | "lg";
		className?: string;
	}>(),
	{ options: () => [], size: "md" },
);

defineEmits<{ "update:modelValue": [value: string] }>();

const sizes: Record<string, string> = {
	sm: "h-8 pointer-coarse:h-10 text-xs",
	md: "h-9 pointer-coarse:h-10 text-sm",
	lg: "h-11 text-base",
};
</script>

<template>
  <fieldset :class="cn('inline-flex min-w-0 items-center gap-1 p-1 rounded-lg overflow-x-auto', 'border border-border bg-surface-2', props.className)">
    <button
      v-for="option in props.options"
      :key="option.value"
      type="button"
      :aria-pressed="props.modelValue === option.value"
      :class="cn(
        'shrink-0 grow px-2 sm:px-4 rounded-md font-medium transition-colors',
        sizes[props.size],
        props.modelValue === option.value ? 'bg-surface text-text-main shadow-sm' : 'text-text-muted hover:text-text-main',
      )"
      @click="$emit('update:modelValue', option.value)"
    >
      <AppIcon v-if="option.icon" :name="option.icon" class="text-[16px] mr-1.5" />
      {{ option.label }}
    </button>
  </fieldset>
</template>
