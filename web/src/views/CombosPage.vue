<script setup lang="ts">
import { computed, onMounted, ref, watch, watchEffect } from "vue";

import ComboFormModal from "@/components/ComboFormModal.vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Select from "@/components/ui/UiSelect.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { useModelCaps } from "@/hooks/useModelCaps";
import { useSettingsStore } from "@/stores/settings";
import { del, get, post, put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";
import CapacityAdapterSection from "@/views/combos/components/CapacityAdapterSection.vue";
import ComboCard from "@/views/combos/components/ComboCard.vue";
import type { CapEntry, Combo } from "@/views/combos/utils";
import {
	CAPACITY_ADAPTER_CAPS,
	normalizeCapEntry,
	STRATEGY_OPTIONS,
} from "@/views/combos/utils";

type ComboStrategy = { fallbackStrategy?: string; judgeModel?: string };

const combos = ref<Combo[]>([]);
const loading = ref(true);
const showCreateModal = ref(false);
const editingCombo = ref<Combo | null>(null);
const activeProviders = ref<Array<Record<string, any>>>([]);
const settingsStore = useSettingsStore();
const comboStrategies = computed<Record<string, ComboStrategy>>(
	() => settingsStore.settings?.comboStrategies ?? {},
);
const capacityAdapter = computed<Record<string, CapEntry>>(() =>
	Object.fromEntries(
		CAPACITY_ADAPTER_CAPS.map((cap) => [
			cap.key,
			normalizeCapEntry(settingsStore.settings?.capacityAdapter?.[cap.key]),
		]),
	),
);
const selectedIds = ref<string[]>([]);
const bulkBusy = ref(false);
const { copied, copy } = useCopyToClipboard();
const { getCaps } = useModelCaps();
const selectAllBox = ref<HTMLInputElement | null>(null);

onMounted(() => {
	fetchData();
});

// Drop stale selection when the combo list changes (delete / refresh).
watch(combos, () => {
	const alive = new Set(combos.value.map((c) => c.id));
	selectedIds.value = selectedIds.value.filter((id) => alive.has(id));
});

const selectedCombos = computed(() => combos.value.filter((c) => selectedIds.value.includes(c.id)));
const allSelected = computed(() => combos.value.length > 0 && selectedIds.value.length === combos.value.length);
const someSelected = computed(() => selectedIds.value.length > 0);

watchEffect(() => {
	if (selectAllBox.value) selectAllBox.value.indeterminate = someSelected.value && !allSelected.value;
});

function toggleSelect(id: string) {
	selectedIds.value = selectedIds.value.includes(id)
		? selectedIds.value.filter((x) => x !== id)
		: [...selectedIds.value, id];
}

function toggleSelectAll() {
	selectedIds.value = allSelected.value ? [] : combos.value.map((c) => c.id);
}

function clearSelection() {
	selectedIds.value = [];
}

async function fetchData() {
	await attempt("Could not load the combos.", async () => {
		const [combosData, providersData] = (await Promise.all([
			get("/api/combos", { cache: "no-store" }),
			get("/api/providers", { cache: "no-store" }),
			settingsStore.fetchSettings({ force: true }),
		])) as Array<Record<string, any>>;
		// Search and fetch combos have their own page.
		combos.value = (combosData.combos || []).filter((c: Combo) => !c.kind || c.kind === "llm");
		// The route returns every connection, inactive ones included.
		activeProviders.value = (providersData.connections || []).filter(
			(conn: Record<string, any>) => conn?.isActive !== false,
		);
	});
	loading.value = false;
}

function handleSetCapacityAdapter(next: Record<string, CapEntry>) {
	return settingsStore.patchSettings({ capacityAdapter: next });
}

async function handleCreate(data: { name: string; models: string[] }) {
	if (!(await attempt("Could not create the combo.", () => post("/api/combos", data)))) return;
	showCreateModal.value = false;
	await fetchData();
}

async function handleUpdate(id: string, data: { name: string; models: string[] }) {
	if (!(await attempt("Could not save the combo.", () => put(`/api/combos/${id}`, data)))) return;
	editingCombo.value = null;
	await fetchData();
}

async function deleteCombos(targets: Combo[]) {
	const message =
		targets.length === 1
			? `Delete combo "${targets[0].name}"?`
			: `Delete ${targets.length} combos? This cannot be undone.`;
	if (!(await confirmAction({ title: "Delete combos", message, confirmText: "Delete" }))) return;
	bulkBusy.value = true;
	for (const combo of targets) {
		await attempt(`Could not delete "${combo.name}".`, () => del(`/api/combos/${combo.id}`));
	}
	bulkBusy.value = false;
	await fetchData();
}

/** The default strategy is stored as no entry at all. */
function mergeStrategy(entry: ComboStrategy, patch: ComboStrategy): ComboStrategy {
	const next = { ...entry, ...patch };
	return !next.fallbackStrategy || next.fallbackStrategy === "fallback" ? {} : next;
}

function handleSetComboStrategy(comboName: string, patch: ComboStrategy) {
	return settingsStore.patchSettingsEntry("comboStrategies", comboName, (entry) =>
		mergeStrategy(entry, patch),
	);
}

async function handleBulkSetStrategy(fallbackStrategy: string) {
	if (!fallbackStrategy) return;
	const names = selectedCombos.value.map((combo) => combo.name);
	bulkBusy.value = true;
	await settingsStore.patchSettingsMap("comboStrategies", (map) => {
		for (const name of names) {
			const next = mergeStrategy(map[name] ?? {}, { fallbackStrategy });
			if (next.fallbackStrategy) map[name] = next;
			else delete map[name];
		}
		return map;
	});
	bulkBusy.value = false;
}

const comboByName = computed(() => Object.fromEntries(combos.value.map((c) => [c.name, c.models])));

function onEditSave(data: { name: string; models: string[] }) {
	const combo = editingCombo.value;
	if (combo) handleUpdate(combo.id, data);
}

</script>

<template>
  <div v-if="loading" class="flex flex-col gap-6">
    <CardSkeleton />
    <CardSkeleton />
  </div>

  <div v-else class="flex min-w-0 flex-col gap-6 px-1 sm:px-0">
    <!-- Header -->
    <div class="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
      <div class="min-w-0">
        <p class="mt-1 text-sm text-text-muted">
          A combo groups models under one name. Pick how each one uses its models:
        </p>
        <ul class="text-sm text-text-muted mt-2 flex flex-col gap-1">
          <li><span class="font-medium text-text-main">Fallback</span>: tries the models in order until one answers.</li>
          <li><span class="font-medium text-text-main">Round Robin</span>: gives each request the next model.</li>
          <li><span class="font-medium text-text-main">Fusion</span>: asks every model, then a judge model writes one answer. Each request pays for all of them plus the judge.</li>
        </ul>
      </div>
      <div class="flex w-full flex-col gap-2 sm:w-auto sm:items-stretch">
        <Button icon="add" class="w-full sm:w-auto whitespace-nowrap" @click="showCreateModal = true">
          Create Combo
        </Button>
      </div>
    </div>

    <!-- Combos List -->
    <Card v-if="combos.length === 0">
      <div class="text-center py-12">
        <div class="inline-flex items-center justify-center w-16 h-16 rounded-full bg-primary/10 text-primary mb-4">
          <AppIcon name="layers" class="text-[32px]" />
        </div>
        <p class="text-text-main font-medium mb-1">No combos yet</p>
        <p class="text-sm text-text-muted mb-4">Put a few models in one so a failed request moves to the next.</p>
        <Button icon="add" class="w-full sm:w-auto" @click="showCreateModal = true">
          Create Combo
        </Button>
      </div>
    </Card>
    <div v-else class="flex flex-col gap-3">
      <!-- Selection toolbar -->
      <div class="flex min-w-0 flex-col gap-2 rounded-lg border border-black/5 bg-black/1.5 px-3 py-2 dark:border-white/5 dark:bg-white/2 sm:flex-row sm:items-center sm:justify-between">
        <label class="flex cursor-pointer items-center gap-2 text-xs text-text-muted hover:text-primary select-none">
          <input
            ref="selectAllBox"
            type="checkbox"
            :checked="allSelected"
            class="h-3.5 w-3.5 rounded border-gray-300 text-primary focus:ring-primary"
            @change="toggleSelectAll"
          />
          <span>
            {{ someSelected ? `${selectedIds.length} selected` : `Select all (${combos.length})` }}
          </span>
        </label>

        <div class="flex min-w-0 flex-wrap items-center gap-2">
          <template v-if="someSelected">
            <div class="w-full min-w-40 sm:w-50">
              <Select
                :options="STRATEGY_OPTIONS"
                :model-value="''"
                placeholder="Set strategy…"
                aria-label="Strategy for the selected combos"
                :disabled="bulkBusy"
                select-class-name="py-1.5 text-xs"
                @update:model-value="handleBulkSetStrategy"
              />
            </div>
            <Button
              size="sm"
              variant="danger"
              icon="delete"
              :disabled="bulkBusy"
              :loading="bulkBusy"
              class="whitespace-nowrap"
              @click="deleteCombos(selectedCombos)"
            >
              Delete ({{ selectedIds.length }})
            </Button>
            <Button size="sm" variant="ghost" :disabled="bulkBusy" @click="clearSelection">
              Clear
            </Button>
          </template>
        </div>
      </div>

      <div class="flex flex-col gap-3">
        <ComboCard
          v-for="combo in combos"
          :key="combo.id"
          :combo="combo"
          :get-caps="getCaps"
          :combo-by-name="comboByName"
          :active-providers="activeProviders"
          :copied="copied"
          :strategy="comboStrategies[combo.name] || {}"
          :selected="selectedIds.includes(combo.id)"
          @copy="copy"
          @edit="editingCombo = combo"
          @delete="deleteCombos([combo])"
          @toggle-select="toggleSelect(combo.id)"
          @set-strategy="(patch) => handleSetComboStrategy(combo.name, patch)"
        />
      </div>
    </div>

    <!-- Capacity Adapter -->
    <CapacityAdapterSection
      :capacity-adapter="capacityAdapter"
      :active-providers="activeProviders"
      :get-caps="getCaps"
      @change="handleSetCapacityAdapter"
    />

    <!-- Create Modal - Use key to force remount and reset state -->
    <ComboFormModal
      v-if="showCreateModal"
      key="create"
      :is-open="showCreateModal"
      :active-providers="activeProviders"
      @close="showCreateModal = false"
      @save="handleCreate"
    />

    <ComboFormModal
      v-if="editingCombo"
      :key="editingCombo.id"
      :is-open="!!editingCombo"
      :combo="editingCombo"
      :active-providers="activeProviders"
      @close="editingCombo = null"
      @save="onEditSave"
    />

  </div>
</template>
