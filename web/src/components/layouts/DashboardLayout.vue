<script setup lang="ts">
import { computed, nextTick, ref, watch } from "vue";
import { RouterView, useRoute } from "vue-router";

import Header from "@/components/AppHeader.vue";
import Sidebar from "@/components/AppSidebar.vue";
import { useNotificationStore } from "@/stores/notification";

import { popOverlay, pushOverlay } from "@/utils/overlayStack";

const route = useRoute();
const notifications = useNotificationStore();
const sidebarOpen = ref(false);
const drawer = ref<HTMLElement | null>(null);
const content = ref<HTMLElement | null>(null);

function closeSidebar() {
	sidebarOpen.value = false;
}

watch(sidebarOpen, (open, _, onCleanup) => {
	if (!open) return;
	const trigger = document.activeElement;
	const desktop = window.matchMedia("(min-width: 64rem)");
	const token = pushOverlay({ container: () => drawer.value, onEscape: closeSidebar });
	desktop.addEventListener("change", closeSidebar);
	onCleanup(() => {
		desktop.removeEventListener("change", closeSidebar);
		popOverlay(token);
		if (!desktop.matches && trigger instanceof HTMLElement) void nextTick().then(() => trigger.focus());
	});
	void nextTick().then(() => drawer.value?.focus());
});

watch(() => route.path, async () => {
	closeSidebar();
	await nextTick();
	content.value?.scrollTo(0, 0);
	content.value?.focus({ preventScroll: true });
});

function getToastStyle(type: string) {
	if (type === "success")
		return { wrapper: "border-green-500/30 text-green-800 dark:text-green-400", icon: "check_circle" };
	if (type === "error")
		return { wrapper: "border-red-500/30 text-red-800 dark:text-red-400", icon: "error" };
	if (type === "warning")
		return { wrapper: "border-amber-500/30 text-amber-800 dark:text-amber-400", icon: "warning" };
	return { wrapper: "border-blue-500/30 text-blue-800 dark:text-blue-400", icon: "info" };
}

const isBasicChat = computed(() => route.name === "basic-chat");

</script>

<template>
  <div class="flex h-dvh w-full overflow-hidden bg-bg">
    <a href="#dashboard-content" class="sr-only focus:not-sr-only focus:fixed focus:z-50 focus:bg-surface focus:p-3" @click.prevent="content?.focus()">Skip to content</a>
    <!-- `aria-live` so a screen reader announces toasts; errors are assertive
         (`role="alert"`), the rest polite. -->
    <div
      class="fixed top-4 right-4 z-80 flex w-[min(92vw,380px)] flex-col gap-2"
      aria-live="polite"
      aria-atomic="false"
    >
      <div
        v-for="n in notifications.notifications"
        :key="n.id"
        :role="n.type === 'error' ? 'alert' : 'status'"
        :class="`rounded-lg border px-3 py-2 shadow-lg bg-surface ${getToastStyle(n.type).wrapper}`"
      >
        <div class="flex items-start gap-2">
          <AppIcon :name="getToastStyle(n.type).icon" class="text-[18px] leading-5" />
          <div class="min-w-0 flex-1">
            <p v-if="n.title" class="text-xs font-semibold mb-0.5">{{ n.title }}</p>
            <p class="text-xs whitespace-pre-wrap break-words">{{ n.message }}</p>
          </div>
          <button
            v-if="n.dismissible"
            type="button"
            class="text-current/70 hover:text-current"
            aria-label="Dismiss notification"
            @click="notifications.removeNotification(n.id)"
          >
            <AppIcon name="close" class="text-[16px]" />
          </button>
        </div>
      </div>
    </div>

    <button
      v-if="sidebarOpen"
      type="button"
      class="fixed inset-0 z-40 bg-black/40 lg:hidden"
      tabindex="-1"
      aria-hidden="true"
      @click="sidebarOpen = false"
    />

    <div
      id="dashboard-nav"
      ref="drawer"
      :role="sidebarOpen ? 'dialog' : undefined"
      :aria-modal="sidebarOpen || undefined"
      :aria-label="sidebarOpen ? 'Navigation' : undefined"
      tabindex="-1"
      class="fixed inset-y-0 left-0 z-50 shrink-0 lg:static lg:z-auto lg:flex"
      :class="sidebarOpen ? 'flex' : 'hidden'"
    >
      <Sidebar @close="sidebarOpen = false" />
    </div>

    <div :inert="sidebarOpen" class="flex flex-col flex-1 h-full min-w-0 relative isolate">
      <Header :menu-open="sidebarOpen" @menu-click="sidebarOpen = true" />
      <main
        id="dashboard-content"
        ref="content"
        tabindex="-1"
        class="min-h-0 flex-1"
        :class="isBasicChat ? 'flex flex-col overflow-hidden' : 'overflow-auto p-3 sm:p-6 lg:px-8 lg:py-7'"
      >
        <div :class="isBasicChat ? 'flex-1 w-full h-full flex flex-col' : 'max-w-7xl mx-auto'">
          <RouterView />
        </div>
      </main>
    </div>
  </div>
</template>
