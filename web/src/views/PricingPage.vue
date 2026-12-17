<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from "vue";

import PricingModal from "@/components/PricingModal.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";

import { get } from "@/utils/api";

const showModal = ref(false);
const providers = ref<{ name: string; count: number }[]>([]);
const modelCount = computed(() => providers.value.reduce((sum, item) => sum + item.count, 0));
const loading = ref(true);
const loadError = ref(false);
let request: AbortController | undefined;

async function loadPricing() {
	request?.abort();
	request = new AbortController();
	const { signal } = request;
	loading.value = true;
	loadError.value = false;
	try {
		const data = await get("/api/pricing", { signal }) as Record<string, object>;
		if (signal.aborted) return;
		providers.value = Object.entries(data).map(([name, models]) => ({
			name,
			count: Object.keys(models).length,
		}));
	} catch {
		if (!signal.aborted) {
			providers.value = [];
			loadError.value = true;
		}
	} finally {
		if (!signal.aborted) loading.value = false;
	}
}

onMounted(loadPricing);
onBeforeUnmount(() => request?.abort());
</script>

<template>
  <div class="max-w-6xl mx-auto space-y-6">
    <!-- Header -->
    <div class="flex flex-wrap items-center justify-between gap-3">
      <div>
        <h1 class="text-3xl font-bold">Pricing Settings</h1>
        <p class="text-text-muted mt-1">
          Configure pricing rates for cost tracking and calculations
        </p>
      </div>
      <button
        type="button"
        class="px-4 py-2 bg-brand-700 text-white rounded hover:bg-brand-800 transition-colors"
        @click="showModal = true"
      >
        Edit Pricing
      </button>
    </div>

    <!-- Load failure -->
    <div
      v-if="loadError"
      class="flex flex-wrap items-center justify-between gap-3 rounded-lg border border-border bg-surface p-4 text-sm text-danger"
    >
      <span role="alert">Could not load pricing.</span>
      <Button size="sm" variant="outline" @click="loadPricing">Retry</Button>
    </div>

    <!-- Quick Stats -->
    <div class="grid grid-cols-1 md:grid-cols-3 gap-4">
      <Card class-name="p-4">
        <div class="text-text-muted text-sm uppercase font-semibold">
          Total Models
        </div>
        <div class="text-2xl font-bold mt-1">
          {{ loading ? "..." : loadError ? "-" : modelCount }}
        </div>
      </Card>
      <Card class-name="p-4">
        <div class="text-text-muted text-sm uppercase font-semibold">
          Providers
        </div>
        <div class="text-2xl font-bold mt-1">
          {{ loading ? "..." : loadError ? "-" : providers.length }}
        </div>
      </Card>
      <Card class-name="p-4">
        <div class="text-text-muted text-sm uppercase font-semibold">
          Status
        </div>
        <div
          class="text-2xl font-bold mt-1"
          :class="loadError ? 'text-danger' : 'text-success'"
        >
          {{ loading ? "..." : loadError ? "Unavailable" : "Active" }}
        </div>
      </Card>
    </div>

    <!-- Info Section -->
    <Card class-name="p-6">
      <h2 class="text-xl font-semibold mb-4">How Pricing Works</h2>
      <div class="space-y-3 text-sm text-text-muted">
        <p>
          <strong>Cost Calculation:</strong> Costs are calculated based on token usage and pricing rates.
          Each request's cost is determined by: (input_tokens × input_rate) + (output_tokens × output_rate) + (cached_tokens × cached_rate)
        </p>
        <p>
          <strong>Pricing Format:</strong> All rates are in <strong>dollars per million tokens</strong> ($/1M tokens).
          Example: An input rate of 2.50 means $2.50 per 1,000,000 input tokens.
        </p>
        <p>
          <strong>Token Types:</strong>
        </p>
        <ul class="list-disc list-inside ml-4 space-y-1">
          <li><strong>Input:</strong> Standard prompt tokens</li>
          <li><strong>Output:</strong> Completion/response tokens</li>
          <li><strong>Cached:</strong> Cached input tokens (typically 50% of input rate)</li>
          <li><strong>Reasoning:</strong> Special reasoning/thinking tokens (fallback to output rate)</li>
          <li><strong>Cache Creation:</strong> Tokens used to create cache entries (fallback to input rate)</li>
        </ul>
        <p>
          <strong>Custom Pricing:</strong> You can override default pricing for specific models.
          Reset to defaults anytime to restore standard rates.
        </p>
      </div>
    </Card>

    <!-- Current Pricing Preview -->
    <Card class-name="p-6">
      <div class="flex flex-wrap items-center justify-between gap-3 mb-4">
        <h2 class="text-xl font-semibold">Current Pricing Overview</h2>
        <button
          type="button"
          class="text-primary hover:underline text-sm"
          @click="showModal = true"
        >
          View Full Details
        </button>
      </div>

      <div v-if="loading" class="text-center py-4 text-text-muted">Loading pricing data...</div>
      <div v-else-if="providers.length" class="space-y-3">
        <div v-for="provider in providers.slice(0, 5)" :key="provider.name" class="text-sm">
          <span class="font-semibold">{{ provider.name.toUpperCase() }}:</span>{{ " " }}
          <span class="text-text-muted">
            {{ provider.count }} models
          </span>
        </div>
        <div v-if="providers.length > 5" class="text-sm text-text-muted">
          + {{ providers.length - 5 }} more providers
        </div>
      </div>
      <div v-else class="text-text-muted">No pricing data available</div>
    </Card>

    <!-- Pricing Modal -->
    <PricingModal
      v-if="showModal"
      @close="showModal = false"
      @save="loadPricing"
    />
  </div>
</template>
