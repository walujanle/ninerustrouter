<script setup lang="ts">
import { computed, ref } from "vue";

import ManualConfigModal from "@/components/ManualConfigModal.vue";
import CardSkeleton from "@/components/ui/CardSkeleton.vue";
import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import { matchKnownEndpoint } from "@/utils/knownEndpoint";
import ApiKeySelect from "./ApiKeySelect.vue";
import BaseUrlSelect from "./BaseUrlSelect.vue";
import ToolFieldRow from "./ToolFieldRow.vue";
import type { CliToolState } from "./useCliTool";

const props = defineProps<{
	cli: CliToolState;
	name: string;
	/** The base URL in the tool's config file, or an empty string. */
	currentUrl: string;
	installCommand: string;
	/** The files to write by hand, built when the dialog opens. */
	manualConfigs: () => Array<{ filename: string; content: string }>;
	canApply?: boolean;
}>();

const emit = defineEmits<{ apply: [] }>();

const { status, checking, checkError, running, message, baseUrl, apiKey, apiKeys, check, reset } = props.cli;
const showManual = ref(false);

const badge = computed<{ text: string; variant: "success" | "warning" | "info" }>(() => {
	if (!props.currentUrl) return { text: "Not set up", variant: "warning" };
	return matchKnownEndpoint(props.currentUrl)
		? { text: "Connected", variant: "success" }
		: { text: "Uses another endpoint", variant: "info" };
});
</script>

<template>
  <CardSkeleton v-if="checking && !status" />

  <Card v-else-if="checkError && !status">
    <div role="alert" class="flex flex-wrap items-center justify-between gap-3 text-sm text-danger">
      Could not read the {{ name }} settings. {{ checkError }}
      <Button variant="outline" size="sm" @click="check">Retry</Button>
    </div>
  </Card>

  <Card v-else-if="!status?.installed">
    <h2 class="font-semibold">{{ name }} was not found on this server</h2>
    <p class="mt-1 text-sm text-text-muted">Install it here, or set it up by hand on the computer that has it.</p>
    <pre class="mt-4 whitespace-pre-wrap wrap-anywhere rounded-lg border border-border bg-surface-2 p-4 font-mono text-xs">{{ installCommand }}</pre>
    <div class="mt-4 flex flex-wrap gap-2">
      <Button size="sm" @click="showManual = true">Set up by hand</Button>
      <Button variant="outline" size="sm" :loading="checking" @click="check">Check again</Button>
    </div>
  </Card>

  <Card v-else>
    <form class="flex flex-col gap-5" @submit.prevent="emit('apply')">
      <div class="flex flex-wrap items-center justify-between gap-2">
        <h2 class="text-lg font-semibold">Setup</h2>
        <Badge :variant="badge.variant" size="sm">{{ badge.text }}</Badge>
      </div>

      <ToolFieldRow label="Endpoint">
        <BaseUrlSelect v-model="baseUrl" :current-url="currentUrl" />
      </ToolFieldRow>
      <ToolFieldRow label="API key">
        <ApiKeySelect v-model="apiKey" :api-keys="apiKeys" />
      </ToolFieldRow>
      <slot />

      <p v-if="message" :role="message.failed ? 'alert' : 'status'" class="text-sm" :class="message.failed ? 'text-danger' : 'text-success'">
        {{ message.text }}
      </p>

      <div class="flex flex-wrap items-center gap-2 border-t border-border pt-6">
        <Button type="submit" :disabled="canApply === false || running !== null" :loading="running === 'apply'">Apply</Button>
        <Button variant="outline" :disabled="!status.has9Router || running !== null" :loading="running === 'reset'" @click="reset">Reset</Button>
        <Button variant="ghost" class-name="sm:ml-auto" @click="showManual = true">Set up by hand</Button>
      </div>
    </form>
  </Card>

  <ManualConfigModal
    v-if="showManual"
    is-open
    :title="`Set up ${name} by hand`"
    :configs="manualConfigs()"
    @close="showManual = false"
  />
</template>
