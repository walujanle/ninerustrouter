<script setup lang="ts">
import { computed, ref } from "vue";

import Button from "@/components/ui/UiButton.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import { useNotificationStore } from "@/stores/notification";
import { post } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import type { Relay } from "./relays";

/** The server uploads the relay and waits for the host to publish it. */
const DEPLOY_TIMEOUT_MS = 300_000;

const props = defineProps<{ relay: Relay }>();
const emit = defineEmits<{ close: []; deployed: [] }>();

const notify = useNotificationStore();
const values = ref<Record<string, string>>(
	Object.fromEntries(props.relay.fields.map((field) => [field.key, field.initial ?? ""])),
);
const deploying = ref(false);
const canDeploy = computed(() =>
	props.relay.fields.every((field) => !field.required || values.value[field.key].trim()),
);

function close() {
	if (!deploying.value) emit("close");
}

async function deploy() {
	if (!canDeploy.value || deploying.value) return;
	deploying.value = true;
	const deployed = await attempt("Could not deploy the relay.", async () => {
		const result = (await post(`/api/proxy-pools/${props.relay.id}-deploy`, values.value, {
			timeoutMs: DEPLOY_TIMEOUT_MS,
		})) as { deployUrl?: string };
		notify.success(`Deployed to ${result.deployUrl}`);
	});
	deploying.value = false;
	if (deployed) emit("deployed");
}
</script>

<template>
  <Modal is-open :title="`Deploy a ${props.relay.name} relay`" @close="close">
    <form class="flex flex-col gap-4" @submit.prevent="deploy">
      <p class="text-sm text-text-muted">
        Provider requests go through {{ props.relay.name }}, so providers see its address instead of yours.
      </p>
      <ul class="list-disc space-y-1 pl-4 text-sm text-text-muted">
        <li v-for="fact in props.relay.facts" :key="fact">{{ fact }}</li>
      </ul>
      <details v-if="props.relay.tokenSteps" class="text-sm">
        <summary class="cursor-pointer font-medium">How to create the token</summary>
        <ol class="mt-2 list-decimal space-y-1 pl-5 text-text-muted">
          <li v-for="step in props.relay.tokenSteps" :key="step">{{ step }}</li>
        </ol>
      </details>
      <Input
        v-for="field in props.relay.fields"
        :key="field.key"
        v-model="values[field.key]"
        :label="field.label"
        :placeholder="field.placeholder"
        :type="field.secret ? 'password' : 'text'"
        :required="field.required"
        :disabled="deploying"
      >
        <template #hint>
          {{ field.hint }}
          <a v-if="field.link" :href="field.link" target="_blank" rel="noopener noreferrer" class="text-primary hover:underline">Get a token</a>
        </template>
      </Input>
      <div class="grid grid-cols-1 gap-2 sm:grid-cols-2">
        <Button type="submit" full-width :loading="deploying" :disabled="!canDeploy">
          {{ deploying ? "Deploying..." : "Deploy" }}
        </Button>
        <Button full-width variant="ghost" :disabled="deploying" @click="close">Cancel</Button>
      </div>
    </form>
  </Modal>
</template>
