<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import Badge from "@/components/ui/UiBadge.vue";
import Card from "@/components/ui/UiCard.vue";
import Select from "@/components/ui/UiSelect.vue";
import { useSettingsStore } from "@/stores/settings";
import { get } from "@/utils/api";
import { attempt } from "@/utils/attempt";

const NONE_PROXY_POOL_VALUE = "__none__";
const STRATEGIES = [
	{ value: "none", label: "None (single pool)" },
	{ value: "round-robin", label: "Round-robin" },
	{ value: "random", label: "Random" },
];

const props = defineProps<{ providerId: string }>();

const settingsStore = useSettingsStore();
const proxyPools = ref<Array<{ id: string; name: string }>>([]);
const saving = ref(false);
const savedFlash = ref(false);

const override = computed<Record<string, any>>(
	() => settingsStore.settings?.providerStrategies?.[props.providerId] ?? {},
);
const proxyPoolId = computed<string>(() => override.value.proxyPoolId || NONE_PROXY_POOL_VALUE);
const rotateStrategy = computed<string>(() => override.value.rotateStrategy || "none");

onMounted(() => {
	settingsStore.fetchSettings();
	attempt("Could not load the proxy pools.", async () => {
		const data = await get("/api/proxy-pools?isActive=true", { cache: "no-store" }) as Record<string, any>;
		proxyPools.value = data.proxyPools || [];
	});
});

let flashTimer: ReturnType<typeof setTimeout> | undefined;
onBeforeUnmount(() => clearTimeout(flashTimer));

/** Save one field of this provider's strategy; `unset` removes it. */
async function save(field: "proxyPoolId" | "rotateStrategy", unset: string, event: Event) {
	const select = event.target as HTMLSelectElement;
	const { value } = select;
	saving.value = true;
	const saved = await settingsStore.patchSettingsEntry("providerStrategies", props.providerId, (entry) => {
		if (value === unset) delete entry[field];
		else entry[field] = value;
		return entry;
	});
	saving.value = false;
	if (!saved) {
		select.value = field === "proxyPoolId" ? proxyPoolId.value : rotateStrategy.value;
		return;
	}
	savedFlash.value = true;
	clearTimeout(flashTimer);
	flashTimer = setTimeout(() => { savedFlash.value = false; }, 1500);
}

const canRotate = computed(() => proxyPools.value.length >= 2);
const isRotation = computed(() => rotateStrategy.value !== "none");

const poolOptions = computed(() => [
	{ value: NONE_PROXY_POOL_VALUE, label: "None (direct)" },
	...proxyPools.value.map((pool) => ({ value: pool.id, label: pool.name })),
]);

const poolHint = computed(() =>
	isRotation.value ? "Rotation uses every active pool, so this choice does not apply." : undefined,
);

const rotationHint = computed(() => {
	if (!canRotate.value) return "Rotation needs at least 2 active proxy pools.";
	if (isRotation.value) {
		return rotateStrategy.value === "round-robin"
			? `Uses all ${proxyPools.value.length} active pools in turn. A server restart starts from the first.`
			: `Picks one of ${proxyPools.value.length} active pools at random for each request.`;
	}
	return "Uses the pool chosen above.";
});
</script>

<template>
  <Card>
    <div class="flex items-center gap-3 mb-4">
      <div class="inline-flex items-center justify-center w-10 h-10 rounded-full bg-green-500/10 text-green-500">
        <AppIcon name="lock_open" class="text-[20px]" />
      </div>
      <div class="flex-1">
        <p class="text-sm font-medium">No authentication required</p>
        <p class="text-xs text-text-muted">This provider works without an account. You can send its requests through a proxy pool.</p>
      </div>
      <Badge v-if="savedFlash" variant="success" size="sm">Saved</Badge>
    </div>

    <Select
      label="Proxy pool"
      :model-value="proxyPoolId"
      :disabled="saving || isRotation || !settingsStore.settings"
      :options="poolOptions"
      :hint="poolHint"
      @change="save('proxyPoolId', NONE_PROXY_POOL_VALUE, $event)"
    />

    <Select
      label="Rotation"
      class-name="mt-4"
      :model-value="rotateStrategy"
      :disabled="saving || !settingsStore.settings || (!canRotate && !isRotation)"
      :options="STRATEGIES"
      :hint="rotationHint"
      @change="save('rotateStrategy', 'none', $event)"
    />
  </Card>
</template>
