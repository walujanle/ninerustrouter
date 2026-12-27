<script setup lang="ts">
import { cn } from "@/utils/cn";

const props = withDefaults(
	defineProps<{
		icon: string;
		// Names the button for assistive tech and shows as its native tooltip.
		label: string;
		variant?: "ghost" | "outline" | "danger";
		// `xs` is only for stacked reorder arrows.
		size?: "xs" | "sm" | "md";
		// A switched-on state, for buttons that carry `aria-pressed` or `aria-expanded`.
		active?: boolean;
		loading?: boolean;
		disabled?: boolean;
	}>(),
	{ variant: "ghost", size: "md", active: false, loading: false, disabled: false },
);

const variants: Record<string, string> = {
	ghost: "text-text-muted enabled:hover:bg-surface-2 enabled:hover:text-text-main",
	outline: "border border-border text-text-main enabled:hover:bg-surface-2",
	danger: "text-text-muted enabled:hover:bg-danger/10 enabled:hover:text-danger",
};

const sizes: Record<string, string> = {
	xs: "size-6 pointer-coarse:size-8 text-[14px]",
	sm: "size-8 text-[16px] pointer-coarse:after:absolute pointer-coarse:after:-inset-1",
	md: "size-9 text-[18px] pointer-coarse:after:absolute pointer-coarse:after:-inset-1",
};
</script>

<template>
  <!-- The `after` box grows the touch area to 44 px without changing the layout. It fits in the 8 px
       gap that separates two buttons. -->
  <button
    type="button"
    :aria-label="props.label"
    :title="props.label"
    :aria-busy="props.loading || undefined"
    :disabled="props.disabled || props.loading"
    :class="cn(
      'relative inline-grid shrink-0 place-items-center rounded-lg transition-colors duration-150 ease-out disabled:opacity-40',
      props.active ? 'bg-primary/10 text-primary enabled:hover:bg-primary/15' : variants[props.variant],
      sizes[props.size],
    )"
  >
    <AppIcon :name="props.loading ? 'progress_activity' : props.icon" :class="cn('text-[1em]', props.loading && 'animate-spin')" />
  </button>
</template>
