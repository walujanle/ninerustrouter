<script setup lang="ts">
import { ref, watch } from "vue";

import ConfirmModal from "@/components/ui/ConfirmModal.vue";

const emit = defineEmits<{ logout: [] }>();

const trigger = ref<HTMLButtonElement | null>(null);

const isOpen = ref(false);
const shutdownOpen = ref(false);
const isShuttingDown = ref(false);
const menuRef = ref<HTMLElement | null>(null);

async function handleShutdown() {
	isShuttingDown.value = true;
	try {
		await fetch("/api/version/shutdown", { method: "POST" });
	} catch {
		// Expected to fail as the server shuts down.
	}
	isShuttingDown.value = false;
	shutdownOpen.value = false;
}

watch(isOpen, (open, _, onCleanup) => {
	if (!open) return;
	const controller = new AbortController();
	const { signal } = controller;
	function dismissOutside(event: Event) {
		if (!menuRef.value?.contains(event.target as Node)) isOpen.value = false;
	}
	document.addEventListener("pointerdown", dismissOutside, { signal });
	document.addEventListener("focusin", dismissOutside, { signal });
	document.addEventListener("keydown", (event) => {
		if (event.key === "Escape") close();
	}, { signal });
	onCleanup(() => controller.abort());
});

function close() {
	trigger.value?.focus();
	isOpen.value = false;
}
</script>

<template>
  <div ref="menuRef" class="relative">
    <button
      type="button"
      class="flex items-center justify-center p-2 rounded-lg text-text-muted hover:text-text-main hover:bg-black/5 dark:hover:bg-white/5 transition-all"
      title="Menu"
      aria-label="Menu"
      ref="trigger"
      :aria-expanded="isOpen"
      @click="isOpen = !isOpen"
    >
      <AppIcon name="grid_view" />
    </button>

    <div
      v-if="isOpen"
      class="absolute right-0 top-full mt-2 w-60 bg-surface border border-black/10 dark:border-white/10 rounded-xl shadow-2xl z-50 overflow-hidden py-1"
    >
      <button
        type="button"
        class="flex items-center gap-3 w-full px-4 py-2.5 text-sm text-danger hover:bg-red-500/10"
        @click="close(); shutdownOpen = true"
      >
        <AppIcon name="power_settings_new" class="text-[20px]" />
        <span class="flex-1 text-left">Shutdown</span>
      </button>
      <button
        type="button"
        class="flex items-center gap-3 w-full px-4 py-2.5 text-sm transition-colors text-danger hover:bg-red-500/10"
        @click="close(); emit('logout')"
      >
        <AppIcon name="logout" class="text-[20px]" />
        <span class="flex-1 text-left">Logout</span>
      </button>
    </div>
  </div>

  <ConfirmModal
    :is-open="shutdownOpen"
    title="Close Proxy"
    message="Are you sure you want to close the proxy server?"
    confirm-text="Close"
    cancel-text="Cancel"
    variant="danger"
    :loading="isShuttingDown"
    @close="shutdownOpen = false"
    @confirm="handleShutdown"
  />
</template>
