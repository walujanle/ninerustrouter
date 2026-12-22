<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import Select from "@/components/ui/UiSelect.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import { useSettingsStore } from "@/stores/settings";
import { setContextMarker } from "./claudeModels";
import ModelField, { type ModelChoices } from "./ModelField.vue";
import ToolFieldRow from "./ToolFieldRow.vue";
import ToolSetupCard from "./ToolSetupCard.vue";
import { type CliStatus, type SavedKey, useCliTool } from "./useCliTool";

const MODELS = [
	{ label: "Fable model", env: "ANTHROPIC_DEFAULT_FABLE_MODEL" },
	{ label: "Opus model", env: "ANTHROPIC_DEFAULT_OPUS_MODEL" },
	{ label: "Sonnet model", env: "ANTHROPIC_DEFAULT_SONNET_MODEL" },
	{ label: "Haiku model", env: "ANTHROPIC_DEFAULT_HAIKU_MODEL" },
];

/** Written 2K under the round number, to stay below the provider's hard cap. */
const COMPACT_WINDOWS = [
	{ label: "Claude Code default", value: "default" },
	{ label: "200K tokens", value: "198000" },
	{ label: "300K tokens", value: "298000" },
	{ label: "500K tokens", value: "498000" },
	{ label: "700K tokens", value: "698000" },
];

interface ClaudeStatus extends CliStatus {
	exaMcpEnabled?: boolean;
	settings?: { env?: Record<string, string> } | null;
}

const props = defineProps<{ apiKeys: SavedKey[]; choices: ModelChoices }>();

const settingsStore = useSettingsStore();
const models = ref<Record<string, string>>({});
const oneMContext = ref(false);
const compactWindow = ref("default");
const exaMcpEnabled = ref(false);

const cli = useCliTool<ClaudeStatus>("/api/cli-tools/claude-settings", props.apiKeys, (status) => {
	const env = status.settings?.env ?? {};
	models.value = Object.fromEntries(MODELS.map((model) => [model.env, env[model.env] ?? ""]));
	oneMContext.value = Object.values(models.value).some((model) => model.endsWith("[1m]"));
	compactWindow.value = env.CLAUDE_CODE_AUTO_COMPACT_WINDOW || "default";
	exaMcpEnabled.value = status.exaMcpEnabled === true;
	if (env.ANTHROPIC_AUTH_TOKEN) cli.apiKey.value = env.ANTHROPIC_AUTH_TOKEN;
});
const currentUrl = computed(() => cli.status.value?.settings?.env?.ANTHROPIC_BASE_URL ?? "");
const compactOptions = computed(() =>
	COMPACT_WINDOWS.some(({ value }) => value === compactWindow.value)
		? COMPACT_WINDOWS
		: [...COMPACT_WINDOWS, { label: `${compactWindow.value} tokens`, value: compactWindow.value }],
);

onMounted(() => {
	cli.check();
	settingsStore.fetchSettings();
});

/** Show the marker in the fields at once, so they match what gets written. */
function toggleOneMContext(enabled: boolean) {
	oneMContext.value = enabled;
	for (const [env, model] of Object.entries(models.value)) {
		models.value[env] = setContextMarker(model, enabled);
	}
}

/** An empty model is sent too: the server then removes it from the file. */
function buildEnv(): Record<string, string> {
	return {
		ANTHROPIC_BASE_URL: cli.endpointUrl(),
		ANTHROPIC_AUTH_TOKEN: cli.keyToUse(),
		...models.value,
	};
}

function apply() {
	return cli.apply({
		env: buildEnv(),
		exaMcpEnabled: exaMcpEnabled.value,
		autoCompactWindow: compactWindow.value === "default" ? "" : compactWindow.value,
	});
}

function manualConfigs() {
	const env = Object.fromEntries(Object.entries(buildEnv()).filter(([, value]) => value));
	if (compactWindow.value !== "default") env.CLAUDE_CODE_AUTO_COMPACT_WINDOW = compactWindow.value;
	return [
		{
			filename: "~/.claude/settings.json",
			content: JSON.stringify({ hasCompletedOnboarding: true, env }, null, 2),
		},
	];
}
</script>

<template>
  <ToolSetupCard
    :cli="cli"
    name="Claude Code"
    :current-url="currentUrl"
    install-command="npm install -g @anthropic-ai/claude-code"
    :manual-configs="manualConfigs"
    @apply="apply"
  >
    <ModelField
      v-for="model in MODELS"
      :key="model.env"
      :label="model.label"
      :choices="choices"
      :model-value="models[model.env] ?? ''"
      @update:model-value="models[model.env] = $event"
    />
    <ToolFieldRow label="Compact at">
      <Select v-model="compactWindow" aria-label="Compact the conversation at" class-name="flex-1" :options="compactOptions" />
    </ToolFieldRow>
    <Toggle
      :model-value="oneMContext"
      label="1M context"
      description="Adds [1m] to every model name above. Turn it on only when those models accept 1M tokens."
      @update:model-value="toggleOneMContext"
    />
    <Toggle
      v-model="exaMcpEnabled"
      label="Exa web search"
      description="Adds the Exa MCP server to ~/.claude.json, so other models can search the web."
    />
    <Toggle
      :model-value="settingsStore.settings?.ccFilterNaming === true"
      :disabled="!settingsStore.settings"
      label="Answer naming requests locally"
      description="Claude Code asks a model to name each topic. The server answers these itself, which saves tokens. Saved at once."
      @update:model-value="settingsStore.patchSettings({ ccFilterNaming: $event })"
    />
  </ToolSetupCard>
</template>
