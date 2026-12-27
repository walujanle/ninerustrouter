<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";

import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import IconButton from "@/components/ui/UiIconButton.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import Tooltip from "@/components/ui/UiTooltip.vue";
import { AUTO_PING_TOOLTIP, useAutoPing } from "@/hooks/useAutoPing";
import CooldownTimer from "./CooldownTimer.vue";

type BadgeVariant = "default" | "primary" | "success" | "warning" | "error" | "info";

// Maps a connection's effective status to a badge variant.
function getConnectionStatusVariant(
	isActive: boolean | undefined,
	effectiveStatus: string | undefined,
): BadgeVariant {
	if (isActive === false) return "default";
	if (effectiveStatus === "active" || effectiveStatus === "success") return "success";
	if (
		effectiveStatus === "error" ||
		effectiveStatus === "expired" ||
		effectiveStatus === "unavailable"
	)
		return "error";
	return "default";
}

const props = withDefaults(
	defineProps<{
		connection: Record<string, any>;
		proxyPools?: Array<Record<string, any>>;
		isOAuth: boolean;
		isFirst: boolean;
		isLast: boolean;
		oneByOneStatus?: { state: string; error?: string | null } | null;
	}>(),
	{ proxyPools: () => [], oneByOneStatus: null },
);

const { canAutoPing, isAutoPinged, setAutoPing } = useAutoPing();

const emit = defineEmits<{
	moveUp: [];
	moveDown: [];
	toggleActive: [isActive: boolean];
	updateProxy: [poolId: string | null];
	edit: [];
	delete: [];
}>();

const showProxyDropdown = ref(false);
const proxyButtonRef = ref<HTMLElement | null>(null);
const proxyDropdownPos = ref({ top: 0, left: 0, openUp: false });
const proxyDropdownRef = ref<HTMLElement | null>(null);
// The menu is teleported to `body`, so it is not a descendant of
// `proxyDropdownRef`; the outside-click test has to know about it separately.
const proxyMenuRef = ref<HTMLElement | null>(null);

const proxyPoolMap = computed(
	() => new Map((props.proxyPools || []).map((pool) => [pool.id, pool])),
);
const boundProxyPoolId = computed(
	() => props.connection.providerSpecificData?.proxyPoolId || null,
);
const boundProxyPool = computed(() =>
	boundProxyPoolId.value ? proxyPoolMap.value.get(boundProxyPoolId.value) : null,
);
const hasLegacyProxy = computed(
	() =>
		props.connection.providerSpecificData?.connectionProxyEnabled === true &&
		!!props.connection.providerSpecificData?.connectionProxyUrl,
);
const hasAnyProxy = computed(() => !!boundProxyPoolId.value || hasLegacyProxy.value);

const proxyDisplayText = computed(() => {
	if (boundProxyPool.value) return `Pool: ${boundProxyPool.value.name}`;
	if (boundProxyPoolId.value) return `Pool: ${boundProxyPoolId.value} (inactive/missing)`;
	if (hasLegacyProxy.value)
		return `Legacy: ${props.connection.providerSpecificData?.connectionProxyUrl}`;
	return "";
});

const maskedProxyUrl = computed(() => {
	const rawProxyUrl =
		boundProxyPool.value?.proxyUrl ||
		props.connection.providerSpecificData?.connectionProxyUrl;
	if (!rawProxyUrl) return "";
	try {
		const parsed = new URL(rawProxyUrl);
		return `${parsed.protocol}//${parsed.hostname}${parsed.port ? `:${parsed.port}` : ""}`;
	} catch {
		return rawProxyUrl;
	}
});

const noProxyText = computed(
	() =>
		boundProxyPool.value?.noProxy ||
		props.connection.providerSpecificData?.connectionNoProxy ||
		"",
);

const proxyBadgeVariant = computed<BadgeVariant>(() => {
	if (boundProxyPool.value?.isActive === true) return "success";
	if (boundProxyPoolId.value || hasLegacyProxy.value) return "error";
	return "default";
});

const rowAuthType = computed(
	() => props.connection.authType || (props.isOAuth ? "oauth" : "apikey"),
);
const isOAuthConnection = computed(() => rowAuthType.value === "oauth");
const authIcon = computed(() => (isOAuthConnection.value ? "lock" : "key"));
const authLabel = computed(() => (isOAuthConnection.value ? "OAuth" : "API Key"));
const displayName = computed(
	() =>
		props.connection.name?.trim() ||
		props.connection.email?.trim() ||
		props.connection.displayName?.trim() ||
		(isOAuthConnection.value ? "OAuth Account" : "API Key"),
);
const secondaryDisplayName = computed(() => {
	const name = props.connection.name?.trim();
	const email = props.connection.email?.trim();
	const display = props.connection.displayName?.trim();
	if (name && email && name !== email) return email;
	if (name && display && name !== display) return display;
	return null;
});

const lockTimes = computed(() => Object.entries(props.connection)
	.filter(([key]) => key.startsWith("modelLock_"))
	.map(([, value]) => Date.parse(String(value)))
	.filter(Number.isFinite)
	.sort((a, b) => a - b));

const modelLockUntil = ref<string | null>(null);
const isCooldown = computed(() => !!modelLockUntil.value);

watch(lockTimes, (locks, _, onCleanup) => {
	let timer: ReturnType<typeof setTimeout>;
	function schedule() {
		const now = Date.now();
		const until = locks.find((time) => time > now);
		modelLockUntil.value = until ? new Date(until).toISOString() : null;
		if (until) timer = setTimeout(schedule, Math.min(until - now, 2_147_483_647));
	}
	schedule();
	onCleanup(() => clearTimeout(timer));
}, { immediate: true });

const effectiveStatus = computed(() =>
	props.connection.testStatus === "unavailable" && !isCooldown.value
		? "active"
		: props.connection.testStatus,
);

const statusVariant = computed(() =>
	getConnectionStatusVariant(props.connection.isActive, effectiveStatus.value),
);

const oneByOneVariant = computed<BadgeVariant>(() => {
	const state = props.oneByOneStatus?.state;
	if (!state) return "default";
	if (state === "success") return "success";
	if (state === "failed") return "error";
	if (state === "testing") return "primary";
	return "default";
});

const oneByOneLabel = computed(() => {
	const status = props.oneByOneStatus;
	if (!status) return null;
	if (status.state === "queued") return "queued";
	if (status.state === "testing") return "testing";
	if (status.state === "success") return "success";
	if (status.state === "failed")
		return status.error ? `failed: ${status.error}` : "failed";
	return null;
});

function handleProxyOutsideClick(e: MouseEvent) {
	const target = e.target as Node;
	if (proxyDropdownRef.value?.contains(target)) return;
	// The menu lives under `body` via Teleport, so without this the first
	// mousedown on a pool option closes the dropdown before `click` fires and
	// the selection is never emitted.
	if (proxyMenuRef.value?.contains(target)) return;
	showProxyDropdown.value = false;
}

/**
 * The dropdown is teleported to `body`: the connection list sits in a
 * scroll container, and an absolutely positioned menu is clipped by it.
 * The estimated height flips the menu up when there is no room below.
 */
function positionProxyDropdown() {
	const el = proxyButtonRef.value;
	if (!el) return;
	const rect = el.getBoundingClientRect();
	const menuHeight = 40 + (props.proxyPools?.length ?? 0) * 32;
	const openUp = rect.bottom + menuHeight > window.innerHeight && rect.top > menuHeight;
	proxyDropdownPos.value = {
		top: openUp ? rect.top - 4 : rect.bottom + 4,
		openUp,
		left: Math.max(8, Math.min(rect.right - 176, window.innerWidth - 184)),
	};
}

function closeOnScrollOrResize() {
	showProxyDropdown.value = false;
}

watch(showProxyDropdown, (open) => {
	if (open) {
		positionProxyDropdown();
		document.addEventListener("mousedown", handleProxyOutsideClick);
		window.addEventListener("scroll", closeOnScrollOrResize, true);
		window.addEventListener("resize", closeOnScrollOrResize);
	} else {
		document.removeEventListener("mousedown", handleProxyOutsideClick);
		window.removeEventListener("scroll", closeOnScrollOrResize, true);
		window.removeEventListener("resize", closeOnScrollOrResize);
	}
});

onBeforeUnmount(() => {
	document.removeEventListener("mousedown", handleProxyOutsideClick);
	window.removeEventListener("scroll", closeOnScrollOrResize, true);
	window.removeEventListener("resize", closeOnScrollOrResize);
});

function handleSelectProxy(poolId: string | null) {
	showProxyDropdown.value = false;
	emit("updateProxy", poolId);
}
</script>

<template>
  <div
    :class="`flex min-w-0 flex-wrap items-center gap-x-6 gap-y-3 py-4 ${props.connection.isActive === false ? 'opacity-60' : ''}`"
  >
    <div class="flex min-w-0 flex-auto basis-64 items-center gap-3">
      <!-- Priority arrows -->
      <div class="flex shrink-0 flex-col gap-1">
        <IconButton icon="keyboard_arrow_up" size="xs" label="Move connection up in priority" :disabled="props.isFirst" @click="emit('moveUp')" />
        <IconButton icon="keyboard_arrow_down" size="xs" label="Move connection down in priority" :disabled="props.isLast" @click="emit('moveDown')" />
      </div>
      <AppIcon :name="authIcon" class="shrink-0 text-base text-text-muted" />
      <div class="flex-1 min-w-0">
        <p class="text-sm font-medium truncate">{{ displayName }}</p>
        <p v-if="secondaryDisplayName" class="text-xs text-text-muted truncate">{{ secondaryDisplayName }}</p>
        <div class="mt-2 flex min-w-0 flex-wrap items-center gap-2">
          <Badge :variant="statusVariant" size="sm" dot>
            {{ props.connection.isActive === false ? "disabled" : (effectiveStatus || "Unknown") }}
          </Badge>
          <Badge variant="default" size="sm">{{ authLabel }}</Badge>
          <Badge v-if="hasAnyProxy" :variant="proxyBadgeVariant" size="sm">Proxy</Badge>
          <CooldownTimer
            v-if="isCooldown && props.connection.isActive !== false && modelLockUntil"
            :until="modelLockUntil"
          />
          <span
            v-if="props.connection.lastError && props.connection.isActive !== false"
            class="max-w-full truncate text-xs text-danger sm:max-w-75"
            :title="props.connection.lastError"
          >{{ props.connection.lastError }}</span>
          <span class="text-xs text-text-muted">#{{ props.connection.priority }}</span>
          <span v-if="props.connection.globalPriority" class="text-xs text-text-muted">Auto: {{ props.connection.globalPriority }}</span>
          <Badge v-if="oneByOneLabel" :variant="oneByOneVariant" size="sm">{{ oneByOneLabel }}</Badge>
        </div>
        <div v-if="hasAnyProxy" class="mt-2 flex flex-wrap items-center gap-2">
          <span class="max-w-full truncate text-xs text-text-muted sm:max-w-105" :title="proxyDisplayText">{{ proxyDisplayText }}</span>
          <code v-if="maskedProxyUrl" class="max-w-full truncate rounded bg-black/5 px-1 py-0.5 font-mono text-xs text-text-muted dark:bg-white/5 sm:max-w-65">{{ maskedProxyUrl }}</code>
          <span v-if="noProxyText" class="max-w-full truncate text-xs text-text-muted sm:max-w-[320px]" :title="noProxyText">no_proxy: {{ noProxyText }}</span>
        </div>
      </div>
    </div>
    <div class="ml-auto flex flex-wrap items-center gap-2 max-sm:w-full max-sm:justify-between max-sm:gap-1">
      <!-- Proxy button with inline dropdown -->
      <div
        v-if="(props.proxyPools || []).length > 0 || !!boundProxyPoolId"
        ref="proxyDropdownRef"
        class="relative"
      >
        <span ref="proxyButtonRef" class="block">
          <Button
            variant="ghost"
            size="sm"
            icon="lan"
            class-name="max-sm:px-2 max-sm:[&>.app-icon]:hidden"
            :active="hasAnyProxy"
            :aria-expanded="showProxyDropdown"
            @click="showProxyDropdown = !showProxyDropdown"
          >
            Proxy
          </Button>
        </span>
        <Teleport to="body">
          <div
            v-if="showProxyDropdown"
            ref="proxyMenuRef"
            class="fixed z-[60] min-w-40 max-w-[78vw] rounded-xl border border-border bg-surface p-2 shadow-elev"
            :style="{
              top: `${proxyDropdownPos.top}px`,
              left: `${proxyDropdownPos.left}px`,
              transform: proxyDropdownPos.openUp ? 'translateY(-100%)' : undefined,
            }"
          >
          <button
            type="button"
            :class="`min-h-10 w-full rounded-lg px-3 py-2 text-left text-sm hover:bg-surface-2 ${!boundProxyPoolId ? 'text-primary font-medium' : 'text-text-main'}`"
            @click="handleSelectProxy(null)"
          >None</button>
          <button
            type="button"
            v-for="pool in (props.proxyPools || [])"
            :key="pool.id"
            :class="`min-h-10 w-full rounded-lg px-3 py-2 text-left text-sm hover:bg-surface-2 ${boundProxyPoolId === pool.id ? 'text-primary font-medium' : 'text-text-main'}`"
            @click="handleSelectProxy(pool.id)"
          >{{ pool.name }}</button>
          </div>
        </Teleport>
      </div>
      <Tooltip v-if="canAutoPing(props.connection)" :text="AUTO_PING_TOOLTIP">
        <Button
          variant="ghost"
          size="sm"
          icon="bolt"
          class-name="max-sm:px-2 max-sm:[&>.app-icon]:hidden"
          :active="isAutoPinged(props.connection.id)"
          :aria-pressed="isAutoPinged(props.connection.id)"
          @click="setAutoPing(props.connection.id, !isAutoPinged(props.connection.id))"
        >
          Auto-ping
        </Button>
      </Tooltip>
      <Button variant="ghost" size="sm" icon="edit" class-name="max-sm:px-2 max-sm:[&>.app-icon]:hidden" @click="emit('edit')">Edit</Button>
      <Toggle
        size="sm"
        class-name="sm:mx-2"
        :aria-label="`Use ${displayName}`"
        :model-value="props.connection.isActive ?? true"
        :title="(props.connection.isActive ?? true) ? 'Disable connection' : 'Enable connection'"
        @update:model-value="(v: boolean) => emit('toggleActive', v)"
      />
      <Button variant="danger-ghost" size="sm" icon="delete" class-name="max-sm:px-2 max-sm:[&>.app-icon]:hidden" @click="emit('delete')">Delete</Button>
    </div>
  </div>
</template>
