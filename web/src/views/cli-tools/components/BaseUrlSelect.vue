<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from "vue";

import { localEndpoint } from "@/constants/config";
import {
	deletePreset,
	readPresets,
	stripSlash,
	subscribePresets,
	upsertPreset,
} from "./cliEndpointPresets";

const CUSTOM = "__custom__";
const SAVE = "__save__";

const props = defineProps<{
	/** The endpoint in the tool's config file, or an empty string. */
	currentUrl: string;
}>();
const url = defineModel<string>({ required: true });

const presets = ref(readPresets());
const custom = ref(false);
onBeforeUnmount(subscribePresets(() => { presets.value = readPresets(); }));

function withV1(value: string): string {
	const trimmed = stripSlash(value);
	return !trimmed || trimmed.endsWith("/v1") ? trimmed : `${trimmed}/v1`;
}

const local = withV1(localEndpoint());
const known = computed(() => [local, ...presets.value.map((preset) => withV1(preset.baseUrl)).filter((value) => value !== local)]);
const isKnown = computed(() => !custom.value && known.value.includes(withV1(url.value)));
const selected = computed(() => (isKnown.value ? withV1(url.value) : CUSTOM));
const savedPreset = computed(() =>
	isKnown.value ? presets.value.find((preset) => withV1(preset.baseUrl) === selected.value) : undefined,
);

// Follow the config file, but never replace what is being typed.
watch(() => props.currentUrl, (current) => {
	custom.value = false;
	url.value = withV1(current) || local;
}, { immediate: true });

function select(event: Event) {
	const { value } = event.target as HTMLSelectElement;
	if (value === SAVE) {
		upsertPreset(withV1(url.value));
		custom.value = false;
	} else if (value === CUSTOM) {
		custom.value = true;
		url.value = "";
	} else {
		custom.value = false;
		url.value = value;
	}
}

function removeSaved() {
	if (savedPreset.value) deletePreset(savedPreset.value.name);
	url.value = local;
}
</script>

<template>
  <div class="flex min-w-0 flex-1 flex-col gap-2">
    <div class="flex items-center gap-2">
      <select
        :value="selected"
        aria-label="Endpoint"
        class="min-w-0 flex-1 rounded-lg border border-border bg-surface-2 px-3 py-2 text-sm focus:border-primary/50 focus:outline-none focus:ring-1 focus:ring-primary/30"
        @change="select"
      >
        <option v-for="value in known" :key="value" :value="value">{{ value }}</option>
        <option :value="CUSTOM">Another URL</option>
        <option v-if="!isKnown && url.trim()" :value="SAVE">Save this URL to the list</option>
      </select>
      <button
        v-if="savedPreset"
        type="button"
        aria-label="Remove this URL from the list"
        title="Remove this URL from the list"
        class="shrink-0 rounded p-1.5 text-text-muted hover:text-danger"
        @click="removeSaved"
      >
        <AppIcon name="delete" class="text-[16px]" />
      </button>
    </div>
    <input
      v-if="!isKnown"
      v-model="url"
      type="url"
      aria-label="Endpoint URL"
      placeholder="https://example.com/v1"
      class="w-full rounded-lg border border-border bg-surface-2 px-3 py-2 text-sm focus:border-primary/50 focus:outline-none focus:ring-1 focus:ring-primary/30"
      @input="custom = true"
    />
  </div>
</template>
