<script setup lang="ts">
import { defineAsyncComponent, ref } from "vue";

import Button from "@/components/ui/UiButton.vue";
import Modal from "@/components/ui/UiModal.vue";
import { put } from "@/utils/api";
import { attempt } from "@/utils/attempt";
import type { ApiKey } from "../apiKeys";

const ModelSelectModal = defineAsyncComponent(() => import("@/components/ModelSelectModal.vue"));

const props = defineProps<{ apiKey: ApiKey }>();
const emit = defineEmits<{ close: []; saved: [] }>();

const allow = ref([...props.apiKey.access.allow]);
const picking = ref(false);
const saving = ref(false);

function modelValue(model: any): string {
	return String(model?.value ?? model?.id ?? model ?? "");
}

function add(models: any[]) {
	allow.value = [...new Set([...allow.value, ...models.map(modelValue)])].filter(Boolean);
}

function remove(models: any[]) {
	const removed = new Set(models.map(modelValue));
	allow.value = allow.value.filter((entry) => !removed.has(entry));
}

async function save(restricted: boolean) {
	saving.value = true;
	const saved = await attempt("Could not save the access rules.", () =>
		put(`/api/keys/${encodeURIComponent(props.apiKey.id)}`, {
			access: { restricted, allow: restricted ? allow.value : [] },
		}),
	);
	saving.value = false;
	if (saved) emit("saved");
}
</script>

<template>
  <Modal is-open :title="`Models for ${apiKey.name}`" @close="emit('close')">
    <div class="flex flex-col gap-4">
      <p class="text-sm text-text-muted">
        A restricted key may use only the models and combos you choose. A chosen combo may use all of its models.
      </p>
      <p v-if="allow.length === 0" class="rounded-lg border border-dashed border-border px-4 py-3 text-sm text-text-muted">
        Nothing is chosen. Saved like this, the key cannot use any model.
      </p>
      <ul v-else class="flex max-h-60 flex-wrap gap-2 overflow-y-auto">
        <li v-for="entry in allow" :key="entry" class="flex min-w-0 items-center gap-1 rounded-lg border border-border bg-surface-2 py-1 pl-3 pr-1 text-xs wrap-anywhere">
          {{ entry }}
          <button type="button" :aria-label="`Remove ${entry}`" class="grid place-items-center rounded-md text-text-muted hover:text-danger" @click="remove([entry])">
            <AppIcon name="close" class="text-[14px]" />
          </button>
        </li>
      </ul>
      <Button variant="secondary" full-width @click="picking = true">Choose models and combos</Button>
    </div>
    <template #footer>
      <Button v-if="apiKey.access.restricted" variant="outline" :disabled="saving" @click="save(false)">Allow every model</Button>
      <Button v-else variant="outline" @click="emit('close')">Cancel</Button>
      <Button :loading="saving" @click="save(true)">Restrict the key</Button>
    </template>
  </Modal>
  <ModelSelectModal
    v-if="picking"
    is-open
    title="Allowed models and combos"
    :active-providers="[]"
    :added-model-values="allow"
    :close-on-select="false"
    size="lg"
    @close="picking = false"
    @select="add([$event])"
    @deselect="remove([$event])"
    @select-batch="add"
    @deselect-batch="remove"
  />
</template>
