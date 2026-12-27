<script setup lang="ts">
import { computed } from "vue";
import { cn } from "@/utils/cn";

defineOptions({ inheritAttrs: false });

const props = withDefaults(
	defineProps<{
		variant?: "primary" | "secondary" | "outline" | "ghost" | "danger" | "danger-ghost" | "success";
		size?: "sm" | "md" | "lg";
		type?: "button" | "submit" | "reset";
		icon?: string;
		iconRight?: string;
		disabled?: boolean;
		loading?: boolean;
		// A switched-on state, for buttons that carry `aria-pressed`.
		active?: boolean;
		fullWidth?: boolean;
		className?: string;
	}>(),
	{ variant: "primary", size: "md", type: "button", disabled: false, loading: false, active: false, fullWidth: false },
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
	"danger-ghost": "text-danger hover:bg-danger/10",
	success:
		"bg-green-700 hover:bg-green-800 text-white shadow-sm disabled:bg-surface-3 disabled:text-text-muted",
};

const sizes: Record<string, string> = {
	sm: "min-h-8 pointer-coarse:min-h-10 px-3 py-1 text-xs",
	md: "min-h-9 pointer-coarse:min-h-11 px-4 py-1.5 text-sm",
	lg: "min-h-11 px-6 py-2 text-sm",
};

const look = computed(() => {
	if (!props.active) return variants[props.variant];
	return cn("bg-primary/10 text-primary hover:bg-primary/15", props.variant === "outline" && "border border-primary/40");
});

const iconSize = computed(() => (props.size === "sm" ? "text-[16px]" : "text-[18px]"));
</script>

<template>
  <button
    v-bind="$attrs"
    :type="props.type"
    :class="cn(
      'inline-flex items-center justify-center gap-2 rounded-lg font-semibold transition-colors duration-150 ease-out cursor-pointer',
      'disabled:opacity-60 disabled:cursor-not-allowed',
      look,
      sizes[props.size],
      props.fullWidth && 'w-full',
      props.className,
    )"
    :aria-busy="props.loading"
    :disabled="props.disabled || props.loading"
  >
    <AppIcon v-if="props.loading" name="progress_activity" :class="['animate-spin', iconSize]" />
    <AppIcon v-else-if="props.icon" :name="props.icon" :class="iconSize" />
    <slot />
    <AppIcon v-if="props.iconRight && !props.loading" :name="props.iconRight" :class="iconSize" />
  </button>
</template>
