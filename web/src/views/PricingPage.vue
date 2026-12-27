<script setup lang="ts">
import { computed, onMounted, ref } from "vue";
import { onBeforeRouteLeave } from "vue-router";

import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import Input from "@/components/ui/UiInput.vue";
import Select from "@/components/ui/UiSelect.vue";
import { del, get, patch } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { confirmAction } from "@/utils/confirm";

type Rates = Record<string, number>;
type Pricing = Record<string, Record<string, Rates>>;

const FIELDS = [
	{ id: "input", label: "Input" },
	{ id: "output", label: "Output" },
	{ id: "cached", label: "Cached input" },
	{ id: "cache_creation", label: "Cache write" },
	{ id: "reasoning", label: "Reasoning" },
];

const pricing = ref<Pricing>({});
/** Edited rows only, so a save never turns today's defaults into overrides. */
const edits = ref<Pricing>({});
const loading = ref(true);
const failed = ref(false);
const saving = ref(false);
const provider = ref("");
const filter = ref("");

const providerOptions = computed(() =>
	Object.keys(pricing.value).sort().map((id) => ({ value: id, label: id })),
);
const models = computed(() => {
	const query = filter.value.trim().toLowerCase();
	return Object.keys(pricing.value[provider.value] ?? {})
		.filter((model) => model.toLowerCase().includes(query))
		.sort();
});
const editedCount = computed(() =>
	Object.values(edits.value).reduce((sum, rows) => sum + Object.keys(rows).length, 0),
);

function show(data: Pricing) {
	pricing.value = data;
	edits.value = {};
	if (!data[provider.value]) provider.value = providerOptions.value[0]?.value ?? "";
}

async function load() {
	loading.value = true;
	failed.value = false;
	try {
		show(await get("/api/pricing", { cache: "no-store" }) as Pricing);
	} catch {
		failed.value = true;
	} finally {
		loading.value = false;
	}
}

function rates(model: string): Rates {
	return edits.value[provider.value]?.[model] ?? pricing.value[provider.value][model];
}

function edit(model: string, field: string, input: HTMLInputElement) {
	const value = input.valueAsNumber;
	if (!Number.isFinite(value) || value < 0) {
		input.value = String(rates(model)[field] ?? 0);
		return;
	}
	const rows = edits.value[provider.value] ?? {};
	rows[model] = { ...rates(model), [field]: value };
	edits.value = { ...edits.value, [provider.value]: rows };
}

async function save() {
	saving.value = true;
	await attempt("Could not save the prices.", async () => {
		await patch("/api/pricing", edits.value);
		show(await get("/api/pricing", { cache: "no-store" }) as Pricing);
	});
	saving.value = false;
}

async function resetAll() {
	const confirmed = await confirmAction({
		title: "Reset all prices",
		message: "Replace every price you changed with the built-in one? Costs already recorded stay the same.",
		confirmText: "Reset",
	});
	if (!confirmed) return;
	saving.value = true;
	await attempt("Could not reset the prices.", async () => {
		show(await del("/api/pricing") as Pricing);
	});
	saving.value = false;
}

onMounted(load);
onBeforeRouteLeave(() =>
	editedCount.value === 0 ||
	confirmAction({
		title: "Discard changes",
		message: "Leave without saving the prices you changed?",
		confirmText: "Discard",
	}),
);
</script>

<template>
  <CardSkeleton v-if="loading" />
  <Card v-else-if="failed">
    <div role="alert" class="flex flex-wrap items-center justify-between gap-3 text-sm text-danger">
      Could not load the prices.
      <Button variant="outline" size="sm" @click="load">Retry</Button>
    </div>
  </Card>
  <Card v-else>
    <p class="text-sm text-text-muted">
      Dollars per million tokens, used to estimate the cost of each new request. Recorded costs do not change.
    </p>
    <div class="mt-6 grid gap-4 sm:grid-cols-2">
      <Select v-model="provider" label="Provider" :options="providerOptions" />
      <Input v-model="filter" label="Find a model" type="search" />
    </div>

    <section class="mt-6 max-h-[60dvh] overflow-auto rounded-lg border border-border" aria-label="Prices">
      <table class="w-full text-sm">
        <thead class="sticky top-0 z-10 bg-surface-2 text-xs text-text-muted">
          <tr>
            <th scope="col" class="px-3 py-2 text-left font-medium">Model</th>
            <th v-for="field in FIELDS" :key="field.id" scope="col" class="whitespace-nowrap px-3 py-2 text-right font-medium">{{ field.label }}</th>
          </tr>
        </thead>
        <tbody class="divide-y divide-border">
          <tr v-for="model in models" :key="`${provider}/${model}`">
            <th scope="row" class="min-w-40 px-3 py-2 text-left font-medium wrap-anywhere">
              {{ model }}
              <span v-if="edits[provider]?.[model]" class="ml-1 text-xs font-normal text-warning">Edited</span>
            </th>
            <td v-for="field in FIELDS" :key="field.id" class="px-3 py-2 text-right">
              <input
                type="number"
                step="any"
                min="0"
                :disabled="saving"
                :aria-label="`${field.label} price of ${model}`"
                :value="rates(model)[field.id] ?? 0"
                class="h-8 w-24 rounded-lg border border-border bg-surface-2 px-2 text-right tabular-nums focus:border-primary focus:outline-none"
                @change="edit(model, field.id, $event.target as HTMLInputElement)"
              />
            </td>
          </tr>
        </tbody>
      </table>
      <p v-if="!models.length" class="p-6 text-center text-sm text-text-muted">No model matches.</p>
    </section>

    <div class="mt-6 flex flex-wrap items-center gap-2">
      <Button :disabled="editedCount === 0" :loading="saving" @click="save">Save</Button>
      <Button variant="outline" :disabled="editedCount === 0 || saving" @click="edits = {}">Discard</Button>
      <span v-if="editedCount" role="status" class="text-sm text-text-muted">{{ editedCount }} edited</span>
      <Button variant="ghost" class-name="ml-auto" :disabled="saving" @click="resetAll">Reset all prices</Button>
    </div>
  </Card>
</template>
