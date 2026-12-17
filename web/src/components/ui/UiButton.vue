<script setup lang="ts">
import { cn } from "@/utils/cn";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
	defineProps<{
		variant?: "primary" | "secondary" | "outline" | "ghost" | "danger" | "success";
		size?: "sm" | "md" | "lg";
		type?: "button" | "submit" | "reset";
		icon?: string;
		iconRight?: string;
		disabled?: boolean;
		loading?: boolean;
		fullWidth?: boolean;
		className?: string;
	}>(),
	{ variant: "primary", size: "md", type: "button", disabled: false, loading: false, fullWidth: false },
);

const variants: Record<string, string> = {
	primary:
		"bg-brand-700 hover:bg-brand-800 text-white shadow-sm disabled:bg-surface-3 disabled:text-text-muted",
	secondary:
		"bg-surface-2 hover:bg-surface-3 text-text-main border border-border disabled:opacity-50",
	outline: "border border-border text-text-main hover:bg-surface-2 hover:border-brand-500/40",
	ghost: "text-text-muted hover:bg-surface-2 hover:text-text-main",
	danger:
		"bg-red-700 hover:bg-red-800 text-white shadow-sm disabled:bg-surface-3 disabled:text-text-muted",
	success:
		"bg-green-700 hover:bg-green-800 text-white shadow-sm disabled:bg-surface-3 disabled:text-text-muted",
};

const sizes: Record<string, string> = {
	sm: "min-h-8 px-3 py-1 text-xs rounded-lg",
	md: "min-h-9 px-4 py-1.5 text-sm rounded-lg",
	lg: "min-h-11 px-6 py-2 text-sm rounded-lg",
};
</script>

<template>
  <button
    v-bind="$attrs"
    :type="props.type"
    :class="cn(
      'inline-flex items-center justify-center gap-2 font-semibold transition-colors duration-150 ease-out cursor-pointer',
      'disabled:opacity-60 disabled:cursor-not-allowed',
      variants[props.variant],
      sizes[props.size],
      props.fullWidth && 'w-full',
      props.className,
    )"
    :aria-busy="props.loading"
    :disabled="props.disabled || props.loading"
  >
    <AppIcon v-if="props.loading" name="progress_activity" class="animate-spin text-[18px]" />
    <AppIcon v-else-if="props.icon" :name="props.icon" class="text-[18px]" />
    <slot />
    <AppIcon v-if="props.iconRight && !props.loading" :name="props.iconRight" class="text-[18px]" />
  </button>
</template>
