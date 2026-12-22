<script setup lang="ts">
import { computed, ref, watch } from "vue";

import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Select from "@/components/ui/UiSelect.vue";
import { post } from "@/utils/api";

const props = withDefaults(
	defineProps<{
		isOpen: boolean;
		node?: Record<string, any> | null;
		isAnthropic?: boolean;
	}>(),
	{ node: null, isAnthropic: false },
);

const emit = defineEmits<{
	save: [payload: Record<string, any>];
	close: [];
}>();

const formData = ref({
	name: "",
	prefix: "",
	apiType: "chat",
	baseUrl: "https://api.openai.com/v1",
});
const checkKey = ref("");
const checkModelId = ref("");
const validating = ref(false);
const validationResult = ref<string | null>(null);

const apiTypeOptions = [
	{ value: "chat", label: "Chat Completions" },
	{ value: "responses", label: "Responses API" },
];

watch(
	() => [props.node, props.isAnthropic] as const,
	() => {
		if (!props.node) return;
		formData.value = {
			name: props.node.name || "",
			prefix: props.node.prefix || "",
			apiType: props.node.apiType || "chat",
			baseUrl:
				props.node.baseUrl ||
				(props.isAnthropic ? "https://api.anthropic.com/v1" : "https://api.openai.com/v1"),
		};
	},
	{ immediate: true },
);

const canSave = computed(
	() =>
		!!formData.value.name.trim() &&
		!!formData.value.prefix.trim() &&
		!!formData.value.baseUrl.trim(),
);

function handleSubmit() {
	const { apiType, ...fields } = formData.value;
	emit("save", props.isAnthropic ? fields : { ...fields, apiType });
}

async function handleValidate() {
	validating.value = true;
	try {
		const data = await post("/api/provider-nodes/validate", {
			baseUrl: formData.value.baseUrl,
			apiKey: checkKey.value,
			type: props.isAnthropic ? "anthropic-compatible" : "openai-compatible",
			modelId: checkModelId.value.trim() || undefined,
		}) as { valid?: boolean };
		validationResult.value = data.valid ? "success" : "failed";
	} catch {
		validationResult.value = "failed";
	} finally {
		validating.value = false;
	}
}

// A result describes what was checked, not what was typed after it.
watch([() => formData.value.baseUrl, checkKey, checkModelId, () => props.isOpen], () => {
	validationResult.value = null;
});
</script>

<template>
  <Modal
    v-if="props.node"
    :is-open="props.isOpen"
    :title="`Edit ${props.isAnthropic ? 'Anthropic' : 'OpenAI'} Compatible`"
    @close="emit('close')"
  >
    <div class="flex flex-col gap-4">
      <Input
        v-model="formData.name"
        label="Name"
        :placeholder="`${props.isAnthropic ? 'Anthropic' : 'OpenAI'} Compatible (Prod)`"
        hint="Required. A friendly label for this node."
      />
      <Input
        v-model="formData.prefix"
        label="Prefix"
        :placeholder="props.isAnthropic ? 'ac-prod' : 'oc-prod'"
        hint="Required. Used as the provider prefix for model IDs."
      />
      <Select
        v-if="!props.isAnthropic"
        v-model="formData.apiType"
        label="API Type"
        :options="apiTypeOptions"
      />
      <Input
        v-model="formData.baseUrl"
        label="Base URL"
        :placeholder="props.isAnthropic ? 'https://api.anthropic.com/v1' : 'https://api.openai.com/v1'"
        :hint="`Use the base URL (ending in /v1) for your ${props.isAnthropic ? 'Anthropic' : 'OpenAI'}-compatible API.`"
      />
      <div class="flex gap-2">
        <Input
          v-model="checkKey"
          label="API Key (for Check)"
          type="password"
          class="flex-1"
        />
        <div class="pt-6">
          <Button
            :disabled="!checkKey || validating || !formData.baseUrl.trim()"
            variant="secondary"
            @click="handleValidate"
          >
            {{ validating ? "Checking..." : "Check" }}
          </Button>
        </div>
      </div>
      <Input
        v-model="checkModelId"
        label="Model ID (optional)"
        placeholder="e.g. my-model-id"
        hint="If provider lacks /models endpoint, enter a model ID to validate via chat/completions instead."
      />
      <Badge v-if="validationResult" :variant="validationResult === 'success' ? 'success' : 'error'">
        {{ validationResult === "success" ? "Valid" : "Invalid" }}
      </Badge>
      <div class="flex gap-2">
        <Button :disabled="!canSave" full-width @click="handleSubmit">
          Save
        </Button>
        <Button variant="ghost" full-width @click="emit('close')">Cancel</Button>
      </div>
    </div>
  </Modal>
</template>
