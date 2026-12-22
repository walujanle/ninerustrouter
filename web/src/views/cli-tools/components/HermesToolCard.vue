<script setup lang="ts">
import { computed, onMounted, ref } from "vue";

import ModelField, { type ModelChoices } from "./ModelField.vue";
import ToolSetupCard from "./ToolSetupCard.vue";
import { type CliStatus, type SavedKey, useCliTool } from "./useCliTool";

/** The model slots Hermes has besides its default model. */
const ROLES = [
	{ id: "delegation", label: "Subagents" },
	{ id: "vision", label: "Vision" },
	{ id: "web_extract", label: "Web extract" },
	{ id: "compression", label: "Compression" },
	{ id: "title_generation", label: "Titles" },
	{ id: "approval", label: "Approval" },
	{ id: "skills_hub", label: "Skills hub" },
	{ id: "mcp", label: "MCP" },
	{ id: "memory_query_rewrite", label: "Memory queries" },
	{ id: "background_review", label: "Background review" },
	{ id: "curator", label: "Curator" },
	{ id: "monitor", label: "Monitor" },
];

interface HermesStatus extends CliStatus {
	settings?: {
		model?: { base_url?: string; default?: string } | null;
		delegation?: { model?: string } | null;
		auxiliary?: Record<string, { model?: string }>;
	} | null;
}

const props = defineProps<{ apiKeys: SavedKey[]; choices: ModelChoices }>();

const model = ref("");
const roleModels = ref<Record<string, string>>({});

const cli = useCliTool<HermesStatus>("/api/cli-tools/hermes-settings", props.apiKeys, ({ settings }) => {
	model.value = settings?.model?.default ?? "";
	roleModels.value = {
		delegation: settings?.delegation?.model ?? "",
		...Object.fromEntries(
			Object.entries(settings?.auxiliary ?? {}).map(([role, slot]) => [role, slot?.model ?? ""]),
		),
	};
});
const currentUrl = computed(() => cli.status.value?.settings?.model?.base_url ?? "");

onMounted(cli.check);

const chosenRoles = computed(() =>
	Object.entries(roleModels.value)
		.map(([role, name]) => ({ role, model: name.trim() }))
		.filter((choice) => choice.model),
);

function apply() {
	return cli.apply({
		baseUrl: cli.endpointUrl(),
		apiKey: cli.keyToUse(),
		selections: [{ role: "default", model: model.value.trim() }, ...chosenRoles.value],
	});
}

function manualConfigs() {
	const slot = (name: string, indent: string, modelKey = "model") =>
		[
			`${modelKey}: "${name}"`,
			'provider: "custom"',
			`base_url: "${cli.endpointUrl()}"`,
			`api_key: \${OPENAI_API_KEY}`,
		].map((line) => `${indent}${line}\n`).join("");
	const delegation = chosenRoles.value.find(({ role }) => role === "delegation");
	const auxiliary = chosenRoles.value.filter(({ role }) => role !== "delegation");

	let yaml = `model:\n${slot(model.value.trim() || "provider/model-id", "  ", "default")}`;
	if (delegation) yaml += `delegation:\n${slot(delegation.model, "  ")}`;
	if (auxiliary.length) {
		yaml += `auxiliary:\n${auxiliary.map((choice) => `  ${choice.role}:\n${slot(choice.model, "    ")}`).join("")}`;
	}
	return [
		{ filename: "~/.hermes/config.yaml", content: yaml },
		{ filename: "~/.hermes/.env", content: `OPENAI_API_KEY=${cli.keyToUse()}\n` },
	];
}
</script>

<template>
  <ToolSetupCard
    :cli="cli"
    name="Hermes Agent"
    :current-url="currentUrl"
    install-command="curl -fsSL https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.sh | bash"
    :manual-configs="manualConfigs"
    :can-apply="model.trim() !== ''"
    @apply="apply"
  >
    <ModelField v-model="model" label="Default model" :choices="choices" />
    <details>
      <summary class="cursor-pointer text-sm font-medium text-text-main">Models for single tasks ({{ chosenRoles.length }} set)</summary>
      <div class="mt-4 flex flex-col gap-4">
        <ModelField
          v-for="role in ROLES"
          :key="role.id"
          :label="role.label"
          placeholder="Same as the default model"
          :choices="choices"
          :model-value="roleModels[role.id] ?? ''"
          @update:model-value="roleModels[role.id] = $event"
        />
      </div>
    </details>
  </ToolSetupCard>
</template>
