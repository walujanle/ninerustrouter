<script setup lang="ts">
import { type Component, computed, defineAsyncComponent, onMounted, ref } from "vue";
import { RouterLink, useRoute } from "vue-router";

import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import { CLI_TOOLS } from "@/constants/cliTools";
import { get } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import type { ModelChoices } from "./cli-tools/components/ModelField.vue";
import type { SavedKey } from "./cli-tools/components/useCliTool";

const CARDS: Record<string, Component> = {
	claude: defineAsyncComponent(() => import("./cli-tools/components/ClaudeToolCard.vue")),
	codex: defineAsyncComponent(() => import("./cli-tools/components/CodexToolCard.vue")),
	hermes: defineAsyncComponent(() => import("./cli-tools/components/HermesToolCard.vue")),
};

const route = useRoute();
const tool = computed(() => CLI_TOOLS.find(({ id }) => id === route.params.toolId));

const loading = ref(true);
const apiKeys = ref<SavedKey[]>([]);
const choices = ref<ModelChoices>({ activeProviders: [], modelAliases: {} });

onMounted(async () => {
	// The form still works with typed values when this fails.
	await attempt("Could not load your keys and models.", async () => {
		const [keys, providers, aliases] = await Promise.all([
			get("/api/keys", { cache: "no-store" }),
			get("/api/providers", { cache: "no-store" }),
			get("/api/models/alias", { cache: "no-store" }),
		]) as Array<Record<string, any>>;
		apiKeys.value = (keys.keys ?? []).filter((key: { isActive?: boolean }) => key.isActive !== false);
		choices.value = {
			activeProviders: (providers.connections ?? []).filter(
				(connection: { isActive?: boolean }) => connection.isActive !== false,
			),
			modelAliases: aliases.aliases ?? {},
		};
	});
	loading.value = false;
});
</script>

<template>
  <div class="mx-auto flex w-full max-w-3xl flex-col gap-4">
    <RouterLink
      to="/dashboard/cli-tools"
      class="inline-flex w-fit items-center gap-1 text-sm text-text-muted hover:text-primary"
    >
      <AppIcon name="arrow_back" class="text-[18px]" />
      CLI tools
    </RouterLink>

    <p v-if="!tool" class="text-sm text-text-muted">This tool is not supported.</p>
    <template v-else>
      <div class="flex items-center gap-3">
        <img :src="tool.image" alt="" width="36" height="36" class="size-9 rounded-lg object-contain" />
        <div>
          <h2 class="text-xl font-semibold text-text-main">{{ tool.name }}</h2>
          <p class="text-sm text-text-muted">{{ tool.description }}</p>
        </div>
      </div>
      <CardSkeleton v-if="loading" />
      <component :is="CARDS[tool.id]" v-else :key="tool.id" :api-keys="apiKeys" :choices="choices" />
    </template>
  </div>
</template>
