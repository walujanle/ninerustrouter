<script setup lang="ts">
import { ref } from "vue";

import ModelSelectModal from "@/components/ModelSelectModal.vue";
import Button from "@/components/ui/UiButton.vue";
import ToolFieldRow from "./ToolFieldRow.vue";

export interface ModelChoices {
	activeProviders: Array<Record<string, any>>;
	modelAliases: Record<string, string>;
}

withDefaults(
	defineProps<{
		label: string;
		choices: ModelChoices;
		placeholder?: string;
	}>(),
	{ placeholder: "provider/model-id" },
);

const model = defineModel<string>({ required: true });
const picking = ref(false);
</script>

<template>
  <ToolFieldRow :label="label">
    <div class="relative min-w-0 flex-1 basis-48">
      <input
        v-model="model"
        type="text"
        :aria-label="label"
        :placeholder="placeholder"
        spellcheck="false"
        class="form-field pr-10 focus:border-primary/50 focus:outline-none focus:ring-1 focus:ring-primary/30"
      />
      <button
        v-if="model"
        type="button"
        :aria-label="`Clear ${label}`"
        class="absolute right-1 top-1/2 grid size-7 -translate-y-1/2 place-items-center rounded-md text-text-muted hover:text-danger"
        @click="model = ''"
      >
        <AppIcon name="close" class="text-[14px]" />
      </button>
    </div>
    <Button variant="secondary" :aria-label="`Choose ${label}`" @click="picking = true">Choose</Button>
    <ModelSelectModal
      v-if="picking"
      is-open
      :selected-model="model"
      :active-providers="choices.activeProviders"
      :model-aliases="choices.modelAliases"
      :title="label"
      @close="picking = false"
      @select="model = $event.value; picking = false"
    />
  </ToolFieldRow>
</template>
