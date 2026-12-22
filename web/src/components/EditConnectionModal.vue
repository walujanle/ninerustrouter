<script setup lang="ts">
import { computed, reactive, ref, watch } from "vue";

import Badge from "@/components/ui/UiBadge.vue";
import Button from "@/components/ui/UiButton.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";
import Select from "@/components/ui/UiSelect.vue";
import {
	isAnthropicCompatibleProvider,
	isOpenAICompatibleProvider,
	useProviders,
} from "@/constants/providers";
import { post } from "@/utils/api";
import { isProviderKeyValid } from "@/utils/providerKeys";

interface Connection {
	id?: string;
	name?: string;
	email?: string;
	priority?: number;
	authType?: string;
	provider?: string;
	providerSpecificData?: Record<string, any>;
}

const props = defineProps<{
	isOpen: boolean;
	connection?: Connection | null;
	proxyPools?: Array<Record<string, any>>;
}>();

const emit = defineEmits<{ save: [updates: Record<string, any>]; close: [] }>();

const { AI_PROVIDERS } = useProviders();

const formData = reactive({
	name: "",
	priority: 1,
	apiKey: "",
});
const region = ref("");
const testing = ref(false);
const testResult = ref<string | null>(null);
const validating = ref(false);
const validationResult = ref<string | null>(null);
const saving = ref(false);

watch(
	() => props.connection,
	(connection) => {
		if (!connection) return;
		formData.name = connection.name || "";
		formData.priority = connection.priority || 1;
		formData.apiKey = "";
		// Load region for providers that support it
		const providerCfg = AI_PROVIDERS?.[connection.provider ?? ""];
		if (providerCfg?.regions) {
			region.value =
				connection.providerSpecificData?.region ||
				providerCfg.defaultRegion ||
				providerCfg.regions[0]?.id ||
				"";
		}
		testResult.value = null;
		validationResult.value = null;
	},
	// The modal can be opened with a connection already set, so the first run
	// must populate the form rather than wait for a change.
	{ immediate: true },
);

const isOAuth = computed(() => props.connection?.authType === "oauth");
const isCompatible = computed(() =>
	props.connection
		? isOpenAICompatibleProvider(props.connection.provider) ||
			isAnthropicCompatibleProvider(props.connection.provider)
		: false,
);
const providerRegions = computed(() =>
	props.connection ? AI_PROVIDERS?.[props.connection.provider ?? ""]?.regions || null : null,
);
const regionOptions = computed(() =>
	(providerRegions.value || []).map((r: Record<string, any>) => ({
		value: r.id,
		label: r.label,
	})),
);

// Build providerSpecificData for region-aware providers
function buildRegionSpecificData() {
	if (providerRegions.value && region.value) {
		return { ...(props.connection?.providerSpecificData || {}), region: region.value };
	}
	return undefined;
}

async function handleTest() {
	if (!props.connection?.id) return;
	testing.value = true;
	testResult.value = null;
	try {
		const data = (await post(`/api/providers/${props.connection.id}/test`, {})) as { valid?: boolean };
		testResult.value = data.valid ? "success" : "failed";
	} catch {
		testResult.value = "failed";
	} finally {
		testing.value = false;
	}
}

async function validateKey(): Promise<boolean> {
	if (!props.connection?.provider || !formData.apiKey) return false;
	validating.value = true;
	validationResult.value = null;
	const valid = await isProviderKeyValid(
		props.connection.provider,
		formData.apiKey,
		buildRegionSpecificData(),
	);
	validationResult.value = valid ? "success" : "failed";
	validating.value = false;
	return valid;
}

async function handleSubmit() {
	if (!props.connection) return;
	const updates: Record<string, any> = {
		name: formData.name,
		priority: formData.priority,
	};
	if (!isOAuth.value && formData.apiKey) {
		updates.apiKey = formData.apiKey;
		saving.value = true;
		const isValid = validationResult.value === "success" || (await validateKey());
		saving.value = false;
		if (isValid) {
			updates.testStatus = "active";
			updates.lastError = null;
			updates.lastErrorAt = null;
		}
	}
	const providerSpecificData = buildRegionSpecificData();
	if (providerSpecificData) updates.providerSpecificData = providerSpecificData;
	emit("save", updates);
}
</script>

<template>
  <Modal v-if="props.connection" :is-open="props.isOpen" title="Edit Connection" @close="emit('close')">
    <div class="flex flex-col gap-4">
      <Input
        v-model="formData.name"
        label="Name"
        :placeholder="isOAuth ? 'Account name' : 'Production Key'"
      />
      <div v-if="isOAuth && props.connection.email" class="bg-sidebar/50 p-3 rounded-lg">
        <p class="text-sm text-text-muted mb-1">Email</p>
        <p class="font-medium">{{ props.connection.email }}</p>
      </div>
      <Input
        :model-value="formData.priority"
        label="Priority"
        type="number"
        @update:model-value="formData.priority = Number.parseInt($event, 10) || 1"
      />

      <template v-if="!isOAuth">
        <div class="flex gap-2">
          <Input
            v-model="formData.apiKey"
            label="API Key"
            type="password"
            placeholder="Enter new API key"
            hint="Leave blank to keep the current API key."
            class="flex-1"
          />
          <div class="pt-6">
            <Button
              variant="secondary"
              :disabled="!formData.apiKey || validating || saving"
              @click="validateKey"
            >
              {{ validating ? "Checking..." : "Check" }}
            </Button>
          </div>
        </div>
        <Badge v-if="validationResult" :variant="validationResult === 'success' ? 'success' : 'error'">
          {{ validationResult === "success" ? "Valid" : "Invalid" }}
        </Badge>
      </template>

      <Select
        v-if="providerRegions"
        v-model="region"
        label="Region"
        :options="regionOptions"
      />

      <div v-if="!isCompatible" class="flex items-center gap-3">
        <Button variant="secondary" :disabled="testing" @click="handleTest">
          {{ testing ? "Testing..." : "Test Connection" }}
        </Button>
        <Badge v-if="testResult" :variant="testResult === 'success' ? 'success' : 'error'">
          {{ testResult === "success" ? "Valid" : "Failed" }}
        </Badge>
      </div>

      <div class="flex gap-2">
        <Button full-width :disabled="saving" @click="handleSubmit">{{ saving ? "Saving..." : "Save" }}</Button>
        <Button variant="ghost" full-width @click="emit('close')">Cancel</Button>
      </div>
    </div>
  </Modal>
</template>
