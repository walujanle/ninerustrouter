<script setup lang="ts">
import { nextTick, onBeforeUnmount, ref, watch } from "vue";

import { cn } from "@/utils/cn";
import { popOverlay, pushOverlay } from "@/utils/overlayStack";

const props = withDefaults(
	defineProps<{
		isOpen: boolean;
		title?: string;
		size?: "sm" | "md" | "lg" | "xl" | "full";
		closeOnOverlay?: boolean;
		className?: string;
	}>(),
	{ size: "md", closeOnOverlay: true },
);

const emit = defineEmits<{ close: [] }>();

const sizes: Record<string, string> = {
	sm: "max-w-sm",
	md: "max-w-md",
	lg: "max-w-lg",
	xl: "max-w-xl",
	full: "max-w-4xl",
};

const dialogRef = ref<HTMLElement | null>(null);
let token: symbol | null = null;
let previouslyFocused: HTMLElement | null = null;

watch(
	() => props.isOpen,
	(open) => {
		if (open && !token) {
			previouslyFocused = document.activeElement as HTMLElement | null;
			token = pushOverlay({
				onEscape: () => emit("close"),
				container: () => dialogRef.value,
			});
			void nextTick().then(() => dialogRef.value?.focus());
		} else if (!open && token) {
			popOverlay(token);
			token = null;
			previouslyFocused?.focus?.();
			previouslyFocused = null;
		}
	},
	{ immediate: true },
);

onBeforeUnmount(() => {
	if (token) {
		popOverlay(token);
		previouslyFocused?.focus();
	}
});
</script>

<template>
  <Teleport to="body">
    <div v-if="props.isOpen" class="fixed inset-0 z-50 flex items-center justify-center p-2 sm:p-4">
      <button
        type="button"
        aria-hidden="true"
        tabindex="-1"
        class="absolute inset-0 bg-black/50"
        @click="props.closeOnOverlay ? emit('close') : undefined"
      />
      <div
        ref="dialogRef"
        role="dialog"
        aria-modal="true"
        :aria-label="props.title"
        tabindex="-1"
        :class="cn(
          'relative flex flex-col w-full max-h-[calc(100dvh-2rem)] bg-surface',
          'border border-border-subtle',
          'rounded-[14px] shadow-elev',
          sizes[props.size],
          props.className,
        )"
      >
        <div class="flex items-center justify-between gap-3 border-b border-border px-4 py-3 sm:px-6">
          <h2 class="text-base font-semibold wrap-anywhere">{{ props.title }}</h2>
          <button
            type="button"
            aria-label="Close"
            class="shrink-0 p-2 rounded-[10px] text-text-muted hover:bg-surface-2 hover:text-text-main transition-colors"
            @click="emit('close')"
          >
            <AppIcon name="close" class="text-[20px]" />
          </button>
        </div>
        <div class="min-h-0 overflow-y-auto overscroll-contain p-4 sm:p-6">
          <slot />
        </div>
        <div v-if="$slots.footer" class="flex flex-wrap items-center justify-end gap-3 p-4 border-t border-border-subtle">
          <slot name="footer" />
        </div>
      </div>
    </div>
  </Teleport>
</template>
