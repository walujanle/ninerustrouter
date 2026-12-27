<script setup lang="ts">
import { computed } from "vue";
import { RouterLink, useRoute } from "vue-router";

import HeaderMenu from "@/components/HeaderMenu.vue";
import ProviderIcon from "@/components/ui/ProviderIcon.vue";
import ThemeToggle from "@/components/ui/ThemeToggle.vue";
import { useProviders } from "@/constants/providers";
import { useHeaderSearchStore } from "@/stores/headerSearch";
import { getProviderIconSrc } from "@/utils/providerIcon";

defineProps<{ menuOpen: boolean }>();
const emit = defineEmits<{ menuClick: [] }>();

const route = useRoute();
const headerSearch = useHeaderSearchStore();
const { OAUTH_PROVIDERS, APIKEY_PROVIDERS, AI_PROVIDERS, MEDIA_PROVIDER_KINDS } = useProviders();

interface Breadcrumb {
	label: string;
	href?: string;
	image?: string | null;
}

const pageInfo = computed<{
	title: string;
	description: string;
	icon?: string;
	breadcrumbs: Breadcrumb[];
}>(() => {
	const pathname = route.path;

	// Media provider detail: /dashboard/media-providers/[kind]/[id]. Checked
	// before the generic "/providers" branch, which would otherwise match.
	const mediaDetailMatch = pathname.match(/\/media-providers\/(?!combo\/)([^/]+)\/([^/]+)$/);
	if (mediaDetailMatch) {
		const kindId = mediaDetailMatch[1];
		const providerId = mediaDetailMatch[2];
		const kindConfig = MEDIA_PROVIDER_KINDS.find((k) => k.id === kindId);
		const provider = AI_PROVIDERS[providerId];
		return {
			title: provider?.name || providerId,
			description: "",
			breadcrumbs: [
				{ label: "Media Providers", href: `/dashboard/media-providers/${kindId}` },
				{ label: kindConfig?.label || kindId, href: `/dashboard/media-providers/${kindId}` },
				{ label: provider?.name || providerId, image: getProviderIconSrc(providerId) },
			],
		};
	}

	// Media combo editor: /dashboard/media-providers/combo/[id].
	const mediaComboMatch = pathname.match(/\/media-providers\/combo\/[^/]+$/);
	if (mediaComboMatch) {
		return {
			title: "Media Combo",
			description: "Fallback order for a media provider combo",
			icon: "layers",
			breadcrumbs: [],
		};
	}

	// Media provider kind: /dashboard/media-providers/[kind]. The combined /web
	// page has no kind config, so it falls back to a generic title.
	const mediaKindMatch = pathname.match(/\/media-providers\/([^/]+)$/);
	if (mediaKindMatch) {
		const kindId = mediaKindMatch[1];
		if (kindId === "web")
			return {
				title: "Web Fetch & Search",
				description: "Search and fetch providers",
				icon: "travel_explore",
				breadcrumbs: [],
			};
		const kindConfig = MEDIA_PROVIDER_KINDS.find((k) => k.id === kindId);
		return {
			title: kindConfig?.label || kindId,
			description: `Manage your ${kindConfig?.label || kindId} providers`,
			icon: kindConfig?.icon || "perm_media",
			breadcrumbs: [],
		};
	}

	const providerMatch = pathname.match(/\/providers\/([^/]+)$/);
	if (providerMatch) {
		const providerId = providerMatch[1];
		const providerInfo = OAUTH_PROVIDERS[providerId] || APIKEY_PROVIDERS[providerId];
		if (providerInfo) {
			const breadcrumbs: Breadcrumb[] = [
				{ label: "Providers", href: "/dashboard/providers" },
				{ label: providerInfo.name, image: getProviderIconSrc(providerInfo.id) },
			];
			return { title: providerInfo.name, description: "", breadcrumbs };
		}
	}

	if (route.name === "basic-chat")
		return { title: "Chat", description: "Talk to a combo, with web search when it helps", icon: "chat", breadcrumbs: [] };
	if (route.name === "pricing")
		return {
			title: "Prices",
			description: "",
			breadcrumbs: [{ label: "Usage", href: "/dashboard/usage" }, { label: "Prices" }],
		};
	if (pathname.includes("/providers"))
		return { title: "Providers", description: "Accounts and API keys", icon: "dns", breadcrumbs: [] };
	if (pathname.includes("/combos"))
		return { title: "Combos", description: "Several models behind one name", icon: "layers", breadcrumbs: [] };
	if (pathname.includes("/usage"))
		return {
			title: "Usage",
			description: "Tokens, cost and requests",
			icon: "bar_chart",
			breadcrumbs: [],
		};
	if (pathname.includes("/quota"))
		return { title: "Quota tracker", description: "What is left on each account", icon: "data_usage", breadcrumbs: [] };
	if (pathname.includes("/token-saver"))
		return { title: "Token saver", description: "Send and receive fewer tokens", icon: "savings", breadcrumbs: [] };
	if (pathname.includes("/cli-tools"))
		return { title: "CLI tools", description: "Connect a coding agent to this server", icon: "terminal", breadcrumbs: [] };
	if (pathname.includes("/proxy-pools"))
		return { title: "Proxy pools", description: "Proxies for provider requests", icon: "lan", breadcrumbs: [] };
	if (pathname.includes("/skills"))
		return {
			title: "Agent Skills",
			description: "Links that teach an agent to use this server",
			icon: "extension",
			breadcrumbs: [],
		};
	if (route.name === "endpoint" || route.name === "dashboard")
		return { title: "Endpoint & keys", description: "Connect clients and manage API access", icon: "api", breadcrumbs: [] };
	if (pathname.includes("/profile"))
		return { title: "Settings", description: "Security, routing, network and backups", icon: "settings", breadcrumbs: [] };
	if (pathname.includes("/translator"))
		return { title: "Translator", description: "Follow one request between formats", icon: "translate", breadcrumbs: [] };
	if (pathname.includes("/console-log"))
		return { title: "Console log", description: "What the server is doing now", icon: "monitor", breadcrumbs: [] };
	return { title: "", description: "", breadcrumbs: [] };
});

</script>

<template>
  <header class="z-20 flex shrink-0 items-center gap-2 border-b border-border bg-surface px-3 py-2 sm:px-6 lg:min-h-18 lg:px-8">
    <button
      type="button"
      aria-label="Open navigation menu"
      aria-controls="dashboard-nav"
      :aria-expanded="menuOpen"
      class="grid size-10 shrink-0 place-items-center rounded-lg hover:bg-surface-2 lg:hidden"
      @click="emit('menuClick')"
    >
      <AppIcon name="menu" class="text-xl" />
    </button>
    <div class="min-w-0 flex-1" :class="{ 'max-sm:sr-only': headerSearch.visible }">
      <div v-if="pageInfo.breadcrumbs.length > 0" class="flex min-w-0 items-center gap-2">
        <div v-for="(crumb, index) in pageInfo.breadcrumbs" :key="`${crumb.label}-${crumb.href || 'current'}`" class="min-w-0 items-center gap-2" :class="crumb.href ? 'hidden md:flex' : 'flex'">
          <AppIcon v-if="index > 0" name="chevron_right" class="hidden md:block text-text-muted text-base" />
          <RouterLink v-if="crumb.href" :to="crumb.href" class="text-text-muted hover:text-primary transition-colors">
            {{ crumb.label }}
          </RouterLink>
          <div v-else class="flex min-w-0 items-center gap-2">
            <ProviderIcon
              v-if="crumb.image"
              :src="crumb.image"
              :alt="crumb.label"
              :size="28"
              class="object-contain rounded max-w-7 max-h-7"
              :fallback-text="crumb.label.slice(0, 2).toUpperCase()"
            />
            <h1 class="text-base lg:text-xl font-semibold text-text-main tracking-tight truncate">{{ crumb.label }}</h1>
          </div>
        </div>
      </div>
      <div v-else-if="pageInfo.title">
        <div class="flex items-center gap-2">
          <AppIcon v-if="pageInfo.icon" :name="pageInfo.icon" class="hidden sm:block text-primary text-xl" />
          <h1 class="text-base lg:text-xl font-semibold tracking-tight truncate">{{ pageInfo.title }}</h1>
        </div>
        <p v-if="pageInfo.description" class="hidden lg:block text-sm text-text-muted truncate">{{ pageInfo.description }}</p>
      </div>
    </div>

    <div class="flex min-w-0 items-center gap-2" :class="{ 'max-sm:flex-1': headerSearch.visible }">
      <div v-if="headerSearch.visible" class="relative min-w-0 flex-1 sm:flex-none sm:w-55">
        <AppIcon
          name="search"
          class="absolute left-3 top-1/2 -translate-y-1/2 text-text-muted text-[16px] pointer-events-none"
        />
        <input
          type="text"
          aria-label="Search"
          :value="headerSearch.query"
          :placeholder="headerSearch.placeholder"
          :class="headerSearch.query ? 'pr-10' : 'pr-3'"
          class="w-full h-10 pl-9 rounded-lg border border-border bg-surface/60 text-sm focus:outline-none focus:border-primary/50 transition-colors"
          @input="headerSearch.setQuery(($event.target as HTMLInputElement).value)"
        />
        <button
          v-if="headerSearch.query"
          type="button"
          class="absolute right-1 top-1/2 grid size-8 -translate-y-1/2 place-items-center rounded-lg text-text-muted hover:bg-surface-2 hover:text-text-main"
          aria-label="Clear search"
          @click="headerSearch.setQuery('')"
        >
          <AppIcon name="close" class="text-[16px]" />
        </button>
      </div>
      <ThemeToggle />
      <HeaderMenu />
    </div>
  </header>
</template>
