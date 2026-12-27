<script setup lang="ts">
import { ref, watch } from "vue";
import { logOut, stopServer } from "@/utils/session";


const trigger = ref<HTMLButtonElement | null>(null);

const isOpen = ref(false);
const menuRef = ref<HTMLElement | null>(null);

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
      class="flex size-10 items-center justify-center rounded-lg text-text-muted transition-colors hover:bg-surface-2 hover:text-text-main"
      title="Menu"
      aria-label="Menu"
      ref="trigger"
      :aria-expanded="isOpen"
      @click="isOpen = !isOpen"
    >
      <AppIcon name="grid_view" class="text-[20px]" />
    </button>

    <div
      v-if="isOpen"
      class="absolute right-0 top-full mt-2 z-50 w-60 rounded-xl border border-border bg-surface p-2 shadow-elev"
    >
      <button
        type="button"
        class="flex items-center min-h-10 w-full gap-3 rounded-lg px-3 py-2 text-sm text-danger hover:bg-red-500/10"
        @click="close(); stopServer()"
      >
        <AppIcon name="power_settings_new" class="text-[20px]" />
        <span class="flex-1 text-left">Stop the server</span>
      </button>
      <button
        type="button"
        class="flex items-center min-h-10 w-full gap-3 rounded-lg px-3 py-2 text-sm transition-colors text-danger hover:bg-red-500/10"
        @click="close(); logOut()"
      >
        <AppIcon name="logout" class="text-[20px]" />
        <span class="flex-1 text-left">Log out</span>
      </button>
    </div>
  </div>

</template>
