<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";
import Modal from "@/components/ui/UiModal.vue";
import { del, get, patch } from "@/utils/api";

type PricingData = Record<string, Record<string, Record<string, number>>>;

const emit = defineEmits<{ close: []; save: [] }>();

const pricingData = ref<PricingData>({});
const loading = ref(true);
const saving = ref(false);
const saveError = ref("");
const controller = new AbortController();
const { signal } = controller;
const providers = computed(() => Object.keys(pricingData.value).sort());
const selected = ref("");
const loadError = ref(false);

onMounted(loadPricing);
onBeforeUnmount(() => controller.abort());

async function loadPricing() {
	loading.value = true;
	loadError.value = false;
	try {
		const data = await get("/api/pricing", { signal }) as PricingData;
		if (signal.aborted) return;
		pricingData.value = data;
		selected.value = providers.value[0] ?? "";
	} catch {
		if (!signal.aborted) loadError.value = true;
	} finally {
		if (!signal.aborted) loading.value = false;
	}
}

function changeRate(model: string, field: string, input: HTMLInputElement) {
	const value = input.valueAsNumber;
	if (!Number.isFinite(value) || value < 0) return;
	pricingData.value[selected.value][model][field] = value;
	saveError.value = "";
}

function validateRate(model: string, field: string, input: HTMLInputElement) {
	if (input.validity.valid) return;
	input.value = String(pricingData.value[selected.value][model][field] ?? 0);
	saveError.value = "Rates must be zero or greater. The last valid value was restored.";
}

async function updatePricing(reset = false) {
	if (reset && !confirm("Reset all pricing to defaults? This cannot be undone.")) return;
	saving.value = true;
	saveError.value = "";
	try {
		if (reset) await del("/api/pricing", { signal });
		else await patch("/api/pricing", pricingData.value, { signal });
		if (signal.aborted) return;
		emit("save");
		if (reset) await loadPricing();
		else emit("close");
	} catch (error) {
		if (!signal.aborted) {
			saveError.value = error instanceof Error ? error.message : "Could not update pricing.";
		}
	} finally {
		saving.value = false;
	}
}

const pricingFields = ["input", "output", "cached", "reasoning", "cache_creation"];
</script>

<template>
  <Modal :is-open="true" title="Pricing configuration" size="full" :close-on-overlay="false" @close="!saving && emit('close')">
    <p v-if="loading" role="status" class="py-8 text-center text-text-muted">Loading pricing data…</p>
    <p v-else-if="loadError" role="alert" class="text-danger">Could not load pricing. Close and reopen to retry.</p>
    <div v-else-if="providers.length" class="space-y-4">
      <label class="flex flex-wrap items-center gap-3 text-sm font-medium">
        Provider
        <select v-model="selected" class="min-w-0 max-w-full rounded-lg border border-border bg-surface px-3 py-2">
          <option v-for="provider in providers" :key="provider" :value="provider">{{ provider }}</option>
        </select>
      </label>
      <p class="text-sm text-text-muted">Rates are in dollars per million tokens. Saving applies edits across all providers.</p>
      <div class="overflow-x-auto">
        <table class="w-full text-sm">
          <thead class="bg-surface-3 text-text-muted uppercase text-xs">
            <tr>
              <th class="px-3 py-2 text-left">Model</th>
              <th class="px-3 py-2 text-right">Input</th>
              <th class="px-3 py-2 text-right">Output</th>
              <th class="px-3 py-2 text-right">Cached</th>
              <th class="px-3 py-2 text-right">Reasoning</th>
              <th class="px-3 py-2 text-right">Cache Creation</th>
            </tr>
          </thead>
          <tbody class="divide-y divide-border">
            <tr
              v-for="model in Object.keys(pricingData[selected]).sort()"
              :key="model"
              class="hover:bg-surface-2/50"
            >
              <td class="px-3 py-2 font-medium">{{ model }}</td>
              <td v-for="field in pricingFields" :key="field" class="px-3 py-2">
                <input
                  type="number"
                  step="any"
                  :disabled="saving"
                  min="0"
                  required
                  :aria-label="`${field} price for ${model}`"
                  :value="pricingData[selected][model][field] || 0"
                  class="w-20 px-2 py-1 text-right bg-surface border border-border rounded focus:outline-none focus:border-primary"
                  @input="changeRate(model, field, $event.target as HTMLInputElement)"
                  @change="validateRate(model, field, $event.target as HTMLInputElement)"
                />
              </td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>
    <p v-else class="py-8 text-center text-text-muted">No pricing data available.</p>
    <template #footer>
      <p v-if="saveError" role="alert" class="w-full break-words text-sm text-danger">{{ saveError }}</p>
      <button
        type="button"
        class="px-4 py-2 text-sm text-danger hover:bg-red-500/10 rounded border border-red-500/20 transition-colors"
        :disabled="saving || loading || loadError"
        @click="updatePricing(true)"
      >
        Reset to Defaults
      </button>
      <div class="flex gap-2">
        <button
          type="button"
          class="px-4 py-2 text-sm text-text-muted hover:text-text border border-border rounded transition-colors"
          :disabled="saving"
          @click="emit('close')"
        >
          Cancel
        </button>
        <button
          type="button"
          class="px-4 py-2 text-sm bg-brand-700 text-white rounded hover:bg-brand-800 transition-colors disabled:opacity-50"
          :disabled="saving || loading || loadError || !providers.length"
          @click="updatePricing()"
        >
          {{ saving ? "Saving..." : "Save Changes" }}
        </button>
      </div>
    </template>
  </Modal>
</template>
