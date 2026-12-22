<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import Card from "@/components/ui/UiCard.vue";
import { getModelKind, useModels } from "@/constants/models";
import { isCustomEmbeddingProvider, useProviders } from "@/constants/providers";
import ExampleRequest from "./ExampleRequest.vue";
import Row from "./MediaRow.vue";
import { useExampleRun } from "./useExampleRun";

const DEFAULT_RESPONSE_EXAMPLE = `{
  "object": "list",
  "data": [{
    "object": "embedding",
    "index": 0,
    "embedding": [0.002301, -0.019212, 0.004815, -0.031249, ...]
  }],
  "model": "...",
  "usage": { "prompt_tokens": 9, "total_tokens": 9 }
}`;

const props = defineProps<{ providerId: string; customAlias?: string }>();

const { getProviderAlias } = useProviders();
const { getModelsByProviderId } = useModels();
const { apiKey, running, error, result, run } = useExampleRun();

const isCustom = computed(() => isCustomEmbeddingProvider(props.providerId));
const providerAlias = computed(() =>
	isCustom.value ? props.customAlias || props.providerId : getProviderAlias(props.providerId),
);
const embeddingModels = computed(() =>
	isCustom.value
		? []
		: getModelsByProviderId(props.providerId).filter((m) => getModelKind(m) === "embedding"),
);

const selectedModel = ref("");
const inputTypeOptions = ["query", "passage"] as const;
const inputType = ref<(typeof inputTypeOptions)[number]>("query");
const supportsInputType = computed(() => {
	const params = embeddingModels.value.find((model) => model.id === selectedModel.value)?.params;
	return Array.isArray(params) && params.includes("input_type");
});
const input = ref("The quick brown fox jumps over the lazy dog");
const dimensions = ref("");
const modelFull = computed(() => (selectedModel.value ? `${providerAlias.value}/${selectedModel.value}` : ""));

const body = computed(() => {
	const dim = Number(dimensions.value);
	return {
		model: modelFull.value,
		input: input.value.trim(),
		...(dimensions.value && Number.isFinite(dim) && dim > 0 ? { dimensions: dim } : {}),
		...(supportsInputType.value ? { input_type: inputType.value } : {}),
	};
});

onMounted(() => {
	selectedModel.value = embeddingModels.value[0]?.id ?? "";
});

function formatResultJson(data: unknown): string {
	if (!data) return DEFAULT_RESPONSE_EXAMPLE;
	const response = data as { data?: unknown };
	if (!Array.isArray(response.data)) return JSON.stringify(data, null, 2);
	const preview = response.data.map((item) => {
		const embedding: unknown = item?.embedding;
		if (!Array.isArray(embedding) || embedding.length <= 4) return item;
		return {
			...item,
			embedding: [
				...embedding.slice(0, 4).map((value) =>
					typeof value === "number" ? Number.parseFloat(value.toFixed(6)) : value,
				),
				`... (${embedding.length} dims)`,
			],
		};
	});
	return JSON.stringify({ ...response, data: preview }, null, 2);
}

const resultPreview = computed(() =>
	result.value ? formatResultJson(result.value.data) : DEFAULT_RESPONSE_EXAMPLE,
);
</script>

<template>
  <Card>
    <h2 class="text-lg font-semibold mb-4">Example</h2>
    <div class="flex flex-col gap-2.5">
      <Row v-slot="{ id }" label="Model">
        <input
          :id="id"
          v-if="isCustom"
          v-model="selectedModel"
          placeholder="e.g. voyage-3, embed-english-v3.0, text-embedding-3-small"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary font-mono"
        />
        <select
          :id="id"
          v-else
          v-model="selectedModel"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
        >
          <option v-for="m in embeddingModels" :key="m.id" :value="m.id">{{ m.name || m.id }}</option>
        </select>
      </Row>

      <Row v-slot="{ id }" label="Input">
        <div class="relative">
          <input
            :id="id"
            v-model="input"
            class="w-full px-3 py-1.5 pr-7 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
          />
          <button
            v-if="input"
            type="button"
            aria-label="Clear input"
            title="Clear input"
            class="absolute right-2 top-1/2 -translate-y-1/2 text-text-muted hover:text-primary transition-colors"
            @click="input = ''"
          >
            <AppIcon name="close" class="text-[14px]" />
          </button>
        </div>
      </Row>

      <Row v-if="supportsInputType" v-slot="{ id }" label="Input type">
        <select
          :id="id"
          v-model="inputType"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
        >
          <option v-for="option in inputTypeOptions" :key="option" :value="option">{{ option }}</option>
        </select>
      </Row>

      <Row v-slot="{ id }" label="Dimensions">
        <input
          :id="id"
          v-model="dimensions"
          type="number"
          min="1"
          placeholder="optional, e.g. 512, 1024 (leave empty for default)"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
        />
      </Row>

      <ExampleRequest
        path="/v1/embeddings"
        :body="body"
        :api-key="apiKey"
        :can-run="!!input.trim() && !!modelFull"
        :running="running"
        :error="error"
        :response="resultPreview"
        :full-response="JSON.stringify(result?.data, null, 2)"
        :latency-ms="result?.latencyMs"
        @run="run('/v1/embeddings', body)"
      />
    </div>
  </Card>
</template>
