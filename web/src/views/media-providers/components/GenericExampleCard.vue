<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import Card from "@/components/ui/UiCard.vue";
import { getModelKind, useModels } from "@/constants/models";
import { useProviders } from "@/constants/providers";
import { get } from "@/utils/api";
import ExampleRequest from "./ExampleRequest.vue";
import { KIND_EXAMPLE_CONFIG } from "./exampleShared";
import Row from "./MediaRow.vue";
import { useExampleRun } from "./useExampleRun";

const props = defineProps<{ providerId: string; kind: string }>();

const { getProviderAlias, resolveProviderId, MEDIA_PROVIDER_KINDS } = useProviders();
const { getModelsByProviderId } = useModels();
const { apiKey, running, error, result, run } = useExampleRun();

const kindConfig = computed(() => MEDIA_PROVIDER_KINDS.find((k) => k.id === props.kind));
const exConfig = computed(() => KIND_EXAMPLE_CONFIG[props.kind] || null);

// A provider alias that round-trips through resolveProviderId is the safe one to
// put in the request; otherwise fall back to the raw id.
const safeProviderAlias = computed(() => {
	const alias = getProviderAlias(props.providerId);
	return resolveProviderId(alias) === props.providerId ? alias : props.providerId;
});

const kindModels = computed(() =>
	getModelsByProviderId(props.providerId).filter((m) => getModelKind(m) === props.kind),
);
// Kinds that carry a model identifier in the request.
const KIND_NEEDS_MODEL = new Set(["systemone"]);
const needsModel = computed(() => KIND_NEEDS_MODEL.has(props.kind));
const allowManualModel = computed(() => needsModel.value && kindModels.value.length === 0);

const selectedModel = ref("");
const input = ref("");
const question = ref("Does this request require urgent attention?");
const extraValues = ref<Record<string, any>>({});
const connections = ref<Array<Record<string, any>>>([]);
const pinnedConnectionId = ref("");

const apiPath = computed(() => kindConfig.value?.endpoint?.path || "");
const modelFull = computed(() => {
	if (!needsModel.value) return safeProviderAlias.value;
	if (selectedModel.value) return `${safeProviderAlias.value}/${selectedModel.value}`;
	return allowManualModel.value ? "" : safeProviderAlias.value;
});

const requestBody = computed<Record<string, any>>(() => {
	const cfg = exConfig.value;
	if (!cfg) return {};
	const extras: Record<string, any> = {};
	for (const [k, v] of Object.entries(extraValues.value)) {
		if (v === "" || v === null || v === undefined) continue;
		if (typeof v === "number" && Number.isNaN(v)) continue;
		extras[k] = v;
	}
	const systemoneQuestions =
		props.kind === "systemone"
			? {
					questions: {
						is_urgent: {
							type: "noul",
							instructions: question.value.trim() || "Does this request require urgent attention?",
						},
					},
				}
			: {};
	return {
		model: modelFull.value,
		[cfg.bodyKey]: input.value,
		...cfg.extraBody,
		...extras,
		...systemoneQuestions,
	};
});

const requestHeaders = computed((): Record<string, string> => {
	if (!pinnedConnectionId.value) return {};
	return { "x-connection-id": pinnedConnectionId.value };
});

onMounted(() => {
	selectedModel.value = kindModels.value[0]?.id ?? "";
	input.value = exConfig.value?.defaultInput || "";
	extraValues.value = (exConfig.value?.extraFields || []).reduce<Record<string, any>>((acc, f) => {
		acc[f.key] = f.default ?? "";
		return acc;
	}, {});
	get("/api/providers/client")
		.then((data) => {
			connections.value = ((data as Record<string, any>).connections || []).filter(
				(c: Record<string, any>) => c.provider === props.providerId && c.isActive !== false,
			);
		})
		.catch(() => {
			// Without the list the request goes to the account with the best priority.
		});
});

const response = computed(() =>
	result.value ? JSON.stringify(result.value.data, null, 2) : (exConfig.value?.defaultResponse ?? ""),
);

// Extra fields are filtered by the selected model's declared params, if any.
const visibleExtraFields = computed(() => {
	const fields = exConfig.value?.extraFields || [];
	const selected = kindModels.value.find((m) => m.id === selectedModel.value);
	if (kindModels.value.length === 0) return fields;
	return fields.filter((f) => Array.isArray(selected?.params) && selected.params.includes(f.key));
});
</script>

<template>
  <Card v-if="kindConfig && exConfig">
    <h2 class="text-lg font-semibold mb-4">Example</h2>
    <div class="flex flex-col gap-2.5">
      <Row v-slot="{ id }" v-if="kindModels.length > 0" label="Model">
        <select
          :id="id"
          v-model="selectedModel"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
        >
          <option v-for="m in kindModels" :key="m.id" :value="m.id">{{ m.name || m.id }}</option>
        </select>
      </Row>
      <Row v-slot="{ id }" v-else-if="allowManualModel" label="Model">
        <input
          :id="id"
          v-model="selectedModel"
          placeholder="Enter model id (provider-specific)"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary font-mono"
        />
      </Row>

      <Row v-slot="{ id }" v-if="connections.length > 0" label="Connection">
        <select
          :id="id"
          v-model="pinnedConnectionId"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
        >
          <option value="">Auto (by priority)</option>
          <option v-for="c in connections" :key="c.id" :value="c.id">
            {{ c.email || c.name || String(c.id).slice(0, 8) }}
          </option>
        </select>
      </Row>

      <Row v-slot="{ id }" :label="exConfig.inputLabel">
        <div class="relative">
          <input
            :id="id"
            v-model="input"
            :placeholder="exConfig.inputPlaceholder"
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

      <Row v-slot="{ id }" v-if="kind === 'systemone'" label="Question">
        <input
          :id="id"
          v-model="question"
          placeholder="Enter evaluation question or criteria"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
        />
      </Row>

      <Row v-slot="{ id }" v-for="f in visibleExtraFields" :key="f.key" :label="f.label">
        <select
          :id="id"
          v-if="f.type === 'select'"
          :value="extraValues[f.key] ?? ''"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
          @change="extraValues[f.key] = ($event.target as HTMLSelectElement).value"
        >
          <option v-for="opt in f.options || []" :key="opt" :value="opt">{{ opt === "" ? "(default)" : opt }}</option>
        </select>
        <input
          :id="id"
          v-else-if="f.type === 'text'"
          type="text"
          :value="extraValues[f.key] ?? ''"
          :placeholder="f.placeholder"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
          @input="extraValues[f.key] = ($event.target as HTMLInputElement).value"
        />
        <input
          :id="id"
          v-else
          type="number"
          :value="extraValues[f.key] ?? ''"
          :min="f.min"
          :max="f.max"
          class="w-full px-3 py-1.5 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
          @input="
            extraValues[f.key] =
              ($event.target as HTMLInputElement).value === '' ? '' : Number(($event.target as HTMLInputElement).value)
          "
        />
      </Row>

      <ExampleRequest
        :path="apiPath"
        :body="requestBody"
        :headers="requestHeaders"
        :api-key="apiKey"
        :can-run="!!input.trim() && !!modelFull"
        :running="running"
        :error="error"
        :response="response"
        :latency-ms="result?.latencyMs"
        @run="run(apiPath, requestBody, requestHeaders)"
      />
    </div>
  </Card>
</template>
