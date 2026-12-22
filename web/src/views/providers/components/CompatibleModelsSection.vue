<script setup lang="ts">
import { computed, ref } from "vue";

import Button from "@/components/ui/UiButton.vue";
import { useNotificationStore } from "@/stores/notification";
import { get } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import { getProviderCustomModelRows } from "@/utils/providerCustomModels";

const props = withDefaults(
	defineProps<{
		providerStorageAlias: string;
		providerDisplayAlias: string;
		modelAliases: Record<string, string>;
		customModels?: Array<Record<string, any>>;
		copied?: string | null;
		testResults: Record<string, "ok" | "error">;
		testingModelIds: Set<string>;
		connections: Array<Record<string, any>>;
		isAnthropic?: boolean;
	}>(),
	{ customModels: () => [], copied: null, isAnthropic: false },
);

const emit = defineEmits<{
	copy: [text: string, id: string];
	deleteAlias: [alias: string];
	addModels: [modelIds: string[]];
	testModel: [modelId: string];
	deleteCustomModel: [modelId: string];
}>();

const newModel = ref("");
const importing = ref(false);
const notify = useNotificationStore();

const allModels = computed(() =>
	getProviderCustomModelRows({
		customModels: props.customModels,
		modelAliases: props.modelAliases,
		providerAlias: props.providerStorageAlias,
		type: "llm",
	}),
);

const canImport = computed(() => props.connections.some((conn) => conn.isActive !== false));

const knownIds = computed(() => new Set(allModels.value.map((model) => model.id)));

function handleAdd() {
	const modelId = newModel.value.trim();
	if (!modelId) return;
	if (knownIds.value.has(modelId)) {
		notify.warning("This provider already has that model.");
		return;
	}
	emit("addModels", [modelId]);
	newModel.value = "";
}

async function handleImport() {
	const connection = props.connections.find((conn) => conn.isActive !== false);
	if (!connection || importing.value) return;
	importing.value = true;
	await attempt("Could not import the models.", async () => {
		const data = (await get(`/api/providers/${connection.id}/models`)) as {
			models?: Array<Record<string, any>>;
		};
		const ids = new Set<string>(
			(data.models || []).map((model) => model.id || model.name || model.model).filter(Boolean),
		);
		const added = [...ids].filter((id) => !knownIds.value.has(id));
		if (added.length > 0) emit("addModels", added);
		else notify.info(ids.size > 0 ? "Every model is already in the list." : "The provider listed no models.");
	});
	importing.value = false;
}

function borderColor(testStatus?: "ok" | "error") {
	return testStatus === "ok"
		? "border-green-500/40"
		: testStatus === "error"
			? "border-red-500/40"
			: "border-border";
}

function iconColor(testStatus?: "ok" | "error") {
	return testStatus === "ok" ? "#22c55e" : testStatus === "error" ? "#ef4444" : undefined;
}

function iconName(testStatus?: "ok" | "error") {
	return testStatus === "ok" ? "check_circle" : testStatus === "error" ? "cancel" : "smart_toy";
}
</script>

<template>
  <div class="flex flex-col gap-4">
    <p class="text-sm text-text-muted">
      Add {{ props.isAnthropic ? "Anthropic" : "OpenAI" }}-compatible models manually or import them from the /models endpoint.
    </p>

    <div class="flex items-end gap-2 flex-wrap">
      <div class="flex-1 min-w-60">
        <label for="new-compatible-model-input" class="text-xs text-text-muted mb-1 block">Model ID</label>
        <input
          id="new-compatible-model-input"
          v-model="newModel"
          type="text"
          :placeholder="props.isAnthropic ? 'claude-3-opus-20240229' : 'gpt-4o'"
          class="w-full px-3 py-2 text-sm border border-border rounded-lg bg-surface focus:outline-none focus:border-primary"
          @keydown.enter.prevent="handleAdd"
        />
      </div>
      <Button size="sm" icon="add" :disabled="!newModel.trim()" @click="handleAdd">
        Add
      </Button>
      <Button size="sm" variant="secondary" icon="download" :disabled="!canImport || importing" @click="handleImport">
        {{ importing ? "Importing..." : "Import from /models" }}
      </Button>
    </div>

    <p v-if="!canImport" class="text-xs text-text-muted">
      Add a connection to enable importing models.
    </p>

    <div v-if="allModels.length > 0" class="flex flex-col gap-3">
      <div
        v-for="model in allModels"
        :key="`${model.source}-${props.providerStorageAlias}/${model.id}`"
        :class="`flex items-center gap-3 p-3 rounded-lg border ${borderColor(props.testResults[model.id])} hover:bg-sidebar/50`"
      >
        <AppIcon
          :name="iconName(props.testResults[model.id])"
          class="text-base text-text-muted"
          :style="iconColor(props.testResults[model.id]) ? { color: iconColor(props.testResults[model.id]) } : undefined"
        />
        <div class="flex-1 min-w-0">
          <p class="text-sm font-medium truncate">{{ model.id }}</p>
          <div class="flex items-center gap-1 mt-1">
            <code class="text-xs text-text-muted font-mono bg-sidebar px-1.5 py-0.5 rounded">{{ props.providerDisplayAlias }}/{{ model.id }}</code>
            <div class="relative group/btn">
              <button
                type="button"
                aria-label="Copy model ID"
                class="p-0.5 hover:bg-sidebar rounded text-text-muted hover:text-primary"
                @click="emit('copy', `${props.providerDisplayAlias}/${model.id}`, `model-${model.id}`)"
              >
                <AppIcon :name="props.copied === `model-${model.id}` ? 'check' : 'content_copy'" class="text-sm" />
              </button>
              <span class="pointer-events-none absolute top-5 left-1/2 -translate-x-1/2 text-[10px] text-text-muted whitespace-nowrap opacity-0 group-hover/btn:opacity-100 transition-opacity">
                {{ props.copied === `model-${model.id}` ? "Copied!" : "Copy" }}
              </span>
            </div>
            <div v-if="props.connections.length > 0" class="relative group/btn">
              <button
                type="button"
                aria-label="Test model"
                :disabled="props.testingModelIds.has(model.id)"
                class="p-0.5 hover:bg-sidebar rounded text-text-muted hover:text-primary transition-colors"
                @click="emit('testModel', model.id)"
              >
                <AppIcon
                  :name="props.testingModelIds.has(model.id) ? 'progress_activity' : 'science'"
                  class="text-sm"
                  :style="props.testingModelIds.has(model.id) ? { animation: 'spin 1s linear infinite' } : undefined"
                />
              </button>
              <span class="pointer-events-none absolute top-5 left-1/2 -translate-x-1/2 text-[10px] text-text-muted whitespace-nowrap opacity-0 group-hover/btn:opacity-100 transition-opacity">
                {{ props.testingModelIds.has(model.id) ? "Testing..." : "Test" }}
              </span>
            </div>
          </div>
        </div>
        <button
          type="button"
          class="p-1 hover:bg-red-500/10 rounded text-red-500"
          :aria-label="`Remove model ${model.id}`"
          title="Remove model"
          @click="model.source === 'custom' ? emit('deleteCustomModel', model.id) : emit('deleteAlias', model.alias)"
        >
          <AppIcon name="delete" class="text-sm" />
        </button>
      </div>
    </div>
  </div>
</template>
