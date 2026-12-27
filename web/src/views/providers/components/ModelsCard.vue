<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import Card from "@/components/ui/UiCard.vue";
import { getModelKind, useModels } from "@/constants/models";
import { useProviders } from "@/constants/providers";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import { useProviderModels } from "@/hooks/useProviderModels";
import { getProviderCustomModelRows } from "@/utils/providerCustomModels";
import AddCustomModelModal from "./AddCustomModelModal.vue";
import ModelRow from "./ModelRow.vue";

// The models a provider offers for one media kind.
const props = defineProps<{
	providerId: string;
	kindFilter: string;
	providerAliasOverride?: string;
}>();

const { copied, copy } = useCopyToClipboard();
const { getModelsByProviderId } = useModels();
const { getProviderAlias } = useProviders();

const providerAlias = computed(
	() => props.providerAliasOverride || getProviderAlias(props.providerId),
);
const {
	customModels,
	testResults,
	testError,
	testingModelIds,
	load,
	addModels,
	removeModel,
	testModel,
} = useProviderModels(
	() => providerAlias.value,
	() => props.kindFilter,
);
const showAddCustomModel = ref(false);

onMounted(load);

const builtInModels = computed<Array<Record<string, any>>>(() =>
	getModelsByProviderId(props.providerId).filter((model: Record<string, any>) =>
		model.kinds
			? model.kinds.includes(props.kindFilter)
			: getModelKind(model, "llm") === props.kindFilter,
	),
);

const ownModels = computed(() =>
	getProviderCustomModelRows({
		customModels: customModels.value,
		providerAlias: providerAlias.value,
		builtInModels: builtInModels.value,
		type: props.kindFilter,
	}),
);

async function handleAdd(modelId: string) {
	if (await addModels([modelId])) showAddCustomModel.value = false;
}
</script>

<template>
  <Card>
    <div class="flex items-center justify-between mb-4">
      <h2 class="text-lg font-semibold">Models</h2>
    </div>
    <p v-if="testError" class="mb-3 text-xs text-danger wrap-break-word">{{ testError }}</p>

    <div class="grid grid-cols-[repeat(auto-fill,minmax(min(100%,22rem),1fr))] gap-3">
      <ModelRow
        v-for="model in builtInModels"
        :key="model.id"
        :model="model"
        :full-model="`${providerAlias}/${model.id}`"
        :copied="copied"
        :test-status="testResults[model.id]"
        :is-testing="testingModelIds.has(model.id)"
        :is-free="model.isFree"
        @copy="copy"
        @test="testModel(model.id)"
      />

      <ModelRow
        v-for="model in ownModels"
        :key="model.fullModel"
        :model="{ id: model.id, name: model.name }"
        :full-model="`${providerAlias}/${model.id}`"
        :copied="copied"
        :test-status="testResults[model.id]"
        :is-testing="testingModelIds.has(model.id)"
        is-custom
        @copy="copy"
        @remove="removeModel(model.id)"
        @test="testModel(model.id)"
      />

      <button
        type="button"
        class="flex min-h-14 items-center justify-center gap-2 rounded-lg border border-dashed border-primary/40 px-4 py-3 text-sm font-medium text-primary transition-colors hover:border-primary hover:bg-primary/5"
        @click="showAddCustomModel = true"
      >
        <AppIcon name="add" class="text-[16px]" />
        Add Model
      </button>
    </div>
  </Card>

  <AddCustomModelModal
    :is-open="showAddCustomModel"
    :provider-alias="providerAlias"
    :kind="props.kindFilter"
    @save="handleAdd"
    @close="showAddCustomModel = false"
  />
</template>
