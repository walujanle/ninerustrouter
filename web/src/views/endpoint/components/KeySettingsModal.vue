<script setup lang="ts">
import { computed, ref } from "vue";

import Button from "@/components/ui/UiButton.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Select from "@/components/ui/UiSelect.vue";
import { post, put } from "@/utils/api";
import { type ApiKey, formFromKey, payloadFromForm } from "../apiKeys";

const LIMIT_TYPES = [
	{ value: "none", label: "No limit" },
	{ value: "usd", label: "US dollars" },
	{ value: "tokens", label: "Tokens" },
];
const RESETS = [
	{ value: "daily", label: "Every day" },
	{ value: "weekly", label: "Every week" },
	{ value: "monthly", label: "Every month" },
	{ value: "never", label: "Never" },
];
const EXPIRIES = [
	{ value: "never", label: "Never" },
	{ value: "7", label: "In 7 days" },
	{ value: "30", label: "In 30 days" },
	{ value: "90", label: "In 90 days" },
	{ value: "date", label: "On a date" },
];

const props = defineProps<{
	/** The key to change, or null to create one. */
	apiKey: ApiKey | null;
}>();
const emit = defineEmits<{ close: []; created: [key: string]; saved: [] }>();

const form = ref(formFromKey(props.apiKey));
const saving = ref(false);
const error = ref("");
const title = computed(() => (props.apiKey ? `Edit ${props.apiKey.name}` : "Create API key"));

async function submit() {
	saving.value = true;
	error.value = "";
	try {
		const payload = payloadFromForm(form.value, props.apiKey);
		if (props.apiKey) {
			await put(`/api/keys/${encodeURIComponent(props.apiKey.id)}`, payload);
			emit("saved");
		} else {
			const { key } = await post("/api/keys", payload) as { key: string };
			emit("created", key);
		}
	} catch (cause) {
		error.value = (cause as Error).message;
	} finally {
		saving.value = false;
	}
}
</script>

<template>
  <Modal is-open :title="title" @close="emit('close')">
    <form id="key-settings" class="flex flex-col gap-4" @submit.prevent="submit">
      <Input v-model="form.name" label="Name" placeholder="Laptop" maxlength="100" required />
      <Input v-model="form.note" label="Note" placeholder="Who or what uses this key" maxlength="500" />

      <Select v-model="form.limitType" label="Usage limit" :options="LIMIT_TYPES" />
      <div v-if="form.limitType !== 'none'" class="grid gap-4 sm:grid-cols-2">
        <Input
          v-model="form.limitValue"
          type="number"
          min="0"
          :step="form.limitType === 'usd' ? '0.01' : '1'"
          :label="form.limitType === 'usd' ? 'Dollars' : 'Tokens'"
          required
        />
        <Select v-model="form.limitReset" label="Starts again" :options="RESETS" />
      </div>
      <p v-if="form.limitType === 'usd'" class="-mt-2 text-xs text-text-muted">Dollar amounts are estimates from the price list.</p>

      <Select v-model="form.expiry" label="Expires" :options="EXPIRIES" />
      <Input v-if="form.expiry === 'date'" v-model="form.expiryDate" type="date" label="Last day" required />

      <p v-if="error" role="alert" class="text-sm text-danger">{{ error }}</p>
    </form>
    <template #footer>
      <Button variant="outline" @click="emit('close')">Cancel</Button>
      <Button type="submit" form="key-settings" :loading="saving">{{ apiKey ? "Save" : "Create" }}</Button>
    </template>
  </Modal>
</template>
