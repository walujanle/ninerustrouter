<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import { readCodexConfig } from "./codexConfig";
import ModelField, { type ModelChoices } from "./ModelField.vue";
import ToolSetupCard from "./ToolSetupCard.vue";
import { type CliStatus, type SavedKey, useCliTool } from "./useCliTool";

interface CodexStatus extends CliStatus {
	config?: string | null;
}

const props = defineProps<{ apiKeys: SavedKey[]; choices: ModelChoices }>();

const model = ref("");
const subagentModel = ref("");

const cli = useCliTool<CodexStatus>("/api/cli-tools/codex-settings", props.apiKeys, (status) => {
	const config = readCodexConfig(status.config);
	model.value = config.model;
	subagentModel.value = config.subagentModel;
	if (config.apiKey) cli.apiKey.value = config.apiKey;
});
const currentUrl = computed(() => readCodexConfig(cli.status.value?.config).baseUrl);

onMounted(cli.check);

function apply() {
	return cli.apply({
		baseUrl: cli.endpointUrl(),
		apiKey: cli.keyToUse(),
		model: model.value.trim(),
		subagentModel: subagentModel.value.trim() || model.value.trim(),
	});
}

function manualConfigs() {
	const main = model.value.trim() || "provider/model-id";
	return [
		{
			filename: "~/.codex/config.toml",
			content: `model = "${main}"
model_provider = "9router"

[model_providers.9router]
name = "NineRustRouter"
base_url = "${cli.endpointUrl()}"
wire_api = "responses"

[model_providers.9router.http_headers]
Authorization = "Bearer ${cli.keyToUse()}"

[agents]
default_subagent_model = "${subagentModel.value.trim() || main}"
`,
		},
	];
}
</script>

<template>
  <ToolSetupCard
    :cli="cli"
    name="Codex"
    :current-url="currentUrl"
    install-command="npm install -g @openai/codex"
    :manual-configs="manualConfigs"
    :can-apply="model.trim() !== ''"
    @apply="apply"
  >
    <ModelField v-model="model" label="Model" :choices="choices" />
    <ModelField v-model="subagentModel" label="Subagent model" placeholder="Same as the model above" :choices="choices" />
  </ToolSetupCard>
</template>
