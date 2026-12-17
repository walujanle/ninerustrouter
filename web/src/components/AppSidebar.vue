<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from "vue";
import { RouterLink, useRoute } from "vue-router";
import BrandMark from "@/components/BrandMark.vue";
import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { APP_CONFIG } from "@/constants/config";
import { useProviders } from "@/constants/providers";
import { useSettingsStore } from "@/stores/settings";

const emit = defineEmits<{ close: [] }>();

const route = useRoute();
const settingsStore = useSettingsStore();
const { MEDIA_PROVIDER_KINDS } = useProviders();

const updateInfo = ref<{
	latestVersion?: string;
	releaseUrl?: string | null;
} | null>(null);

const releaseUrl = computed(() => updateInfo.value?.releaseUrl ?? null);
const showUpdateModal = ref(false);
const enableTranslator = computed(() => settingsStore.settings?.enableTranslator);
let versionTimer: ReturnType<typeof setTimeout> | null = null;

const navItems = [
	{ href: "/dashboard/endpoint", label: "Endpoint & keys", icon: "api" },
	{ href: "/dashboard/providers", label: "Providers", icon: "dns" },
	{ href: "/dashboard/combos", label: "Combos & vision", icon: "layers" },
	{ href: "/dashboard/usage", label: "Usage", icon: "bar_chart" },
	{ href: "/dashboard/quota", label: "Quota Tracker", icon: "data_usage" },
	{ href: "/dashboard/token-saver", label: "Token Saver", icon: "savings" },
	{ href: "/dashboard/cli-tools", label: "CLI Tools", icon: "terminal" },
];

const debugItems = [
	{ href: "/dashboard/console-log", label: "Console Log", icon: "terminal" },
	{ href: "/dashboard/translator", label: "Translator", icon: "translate" },
];

const systemItems = [
	{ href: "/dashboard/proxy-pools", label: "Proxy Pools", icon: "lan" },
	{ href: "/dashboard/skills", label: "Skills", icon: "extension" },
];

// Media kinds with a listing page of their own. webSearch and webFetch share
// the combined /web page instead.
const VISIBLE_MEDIA_KINDS = ["embedding", "systemone"];
const COMBINED_WEB_ITEM = { id: "web", label: "Web Fetch & Search", icon: "travel_explore", href: "/dashboard/media-providers/web" };

const mediaOpen = ref(route.path.startsWith("/dashboard/media-providers"));
watch(
	() => route.path,
	(path) => {
		if (path.startsWith("/dashboard/media-providers")) mediaOpen.value = true;
	},
);
const visibleMediaKinds = computed(() =>
	MEDIA_PROVIDER_KINDS.filter((k) => VISIBLE_MEDIA_KINDS.includes(k.id)),
);
const mediaItems = computed(() => [
	...visibleMediaKinds.value.map((kind) => ({ label: kind.label, icon: kind.icon, href: `/dashboard/media-providers/${kind.id}` })),
	COMBINED_WEB_ITEM,
]);

const visibleDebugItems = computed(() =>
	debugItems.filter((item) => item.href !== "/dashboard/translator" || enableTranslator.value),
);

function isActive(href: string): boolean {
	const path = route.path;
	if (href === "/dashboard/endpoint") return path === "/dashboard" || path.startsWith("/dashboard/endpoint");
	return path.startsWith(href);
}

const sections = computed(() => [
	{ title: "Routing", items: navItems, media: false },
	{ title: "System", items: [...systemItems, ...visibleDebugItems.value, { href: "/dashboard/profile", label: "Settings", icon: "settings" }], media: true },
]);

const versionRequest = new AbortController();
onMounted(async () => {
	const settings = await settingsStore.fetchSettings();
	const { signal } = versionRequest;
	if (signal.aborted || !settings || settings.autoUpdateCheck === false) return;
	versionTimer = setTimeout(async () => {
		try {
			const res = await fetch("/api/version", { signal });
			if (!res.ok) return;
			const data = await res.json();
			if (data.updateAvailable && data.releaseUrl?.startsWith("https://") && settingsStore.settings?.autoUpdateCheck !== false) {
				updateInfo.value = data;
			}
		} catch {
			// Version information is optional when offline.
		}
	}, 2500);
});

onBeforeUnmount(() => {
	if (versionTimer) clearTimeout(versionTimer);
	versionRequest.abort();
});
</script>

<template>
  <aside class="flex w-[min(18rem,92vw)] lg:w-64 flex-col border-r border-border bg-sidebar">
    <div class="flex min-h-18 items-center justify-between px-4 lg:px-5">
      <RouterLink to="/dashboard" class="flex items-center gap-3" @click="emit('close')">
        <span class="grid size-9 place-items-center rounded-lg bg-brand-700">
          <BrandMark class="size-6 text-white" />
        </span>
        <span>
          <span class="block text-base font-semibold tracking-tight">{{ APP_CONFIG.name }}</span>
          <span class="block font-mono text-xs text-text-muted">v{{ APP_CONFIG.version }}</span>
        </span>
      </RouterLink>
      <button type="button" class="size-10 lg:hidden" aria-label="Close navigation" @click="emit('close')">
        <AppIcon name="close" class="text-xl" />
      </button>
    </div>

    <nav aria-label="Dashboard" class="flex-1 min-h-0 overflow-y-auto overscroll-contain px-3 pb-5">
      <div v-for="section in sections" :key="section.title" class="border-t border-border-subtle pt-4 pb-3">
        <p class="mb-2 px-3 text-xs font-semibold text-text-muted">{{ section.title }}</p>
        <template v-if="section.media">
          <button
            type="button"
            class="nav-item"
            :aria-expanded="mediaOpen"
            @click="mediaOpen = !mediaOpen"
          >
            <AppIcon name="perm_media" class="text-[18px]" />
            Media providers
            <AppIcon name="expand_more" class="ml-auto text-base" :class="{ 'rotate-180': mediaOpen }" />
          </button>
          <div v-if="mediaOpen" class="pl-4">
            <RouterLink
              v-for="kind in mediaItems"
              :key="kind.href"
              :to="kind.href"
              class="nav-item"
              :aria-current="isActive(kind.href) ? 'page' : undefined"
              @click="emit('close')"
            >
              <AppIcon :name="kind.icon" class="text-base" />
              {{ kind.label }}
            </RouterLink>
          </div>
        </template>
        <RouterLink
          v-for="item in section.items"
          :key="item.href"
          :to="item.href"
          class="nav-item"
          :aria-current="isActive(item.href) ? 'page' : undefined"
          @click="emit('close')"
        >
          <AppIcon :name="item.icon" class="text-[18px]" />
          {{ item.label }}
        </RouterLink>
      </div>
    </nav>
    <button v-if="updateInfo" type="button" class="border-t border-border p-3 text-sm text-primary" @click="showUpdateModal = true">
      Update available · v{{ updateInfo.latestVersion }}
    </button>
  </aside>

  <Modal :is-open="showUpdateModal" title="Update NineRustRouter" @close="showUpdateModal = false">
    <p class="text-sm">Download v{{ updateInfo?.latestVersion }} for your platform, unpack the archive, replace the binary and restart NineRustRouter.</p>
    <template #footer>
      <Button variant="secondary" @click="showUpdateModal = false">Close</Button>
      <a v-if="releaseUrl" :href="releaseUrl" target="_blank" rel="noopener noreferrer" class="text-sm font-medium text-primary underline">Open release page</a>
    </template>
  </Modal>
</template>

<style scoped>
.nav-item {
	display: flex;
	align-items: center;
	gap: 0.75rem;
	width: 100%;
	min-height: 2.5rem;
	padding: 0.5rem 0.75rem;
	border-radius: 0.5rem;
	font-size: 0.875rem;
	font-weight: 500;
	text-align: left;
}
.nav-item:hover {
	background: var(--color-surface-2);
}
.nav-item[aria-current="page"] {
	background: color-mix(in srgb, var(--color-primary) 10%, transparent);
	color: var(--color-primary);
	font-weight: 600;
}
</style>
