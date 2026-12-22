<script setup lang="ts">
import { computed, onBeforeUnmount, ref } from "vue";

import { maskKey } from "@/utils/maskKey";
import {
	deleteKeyPreset,
	readKeyPresets,
	subscribeKeyPresets,
	upsertKeyPreset,
} from "./cliEndpointPresets";
import type { SavedKey } from "./useCliTool";

const CUSTOM = "__custom__";
const SAVE = "__save__";

const props = defineProps<{ apiKeys: SavedKey[] }>();
const apiKey = defineModel<string>({ required: true });

const presets = ref(readKeyPresets());
const custom = ref(false);
onBeforeUnmount(subscribeKeyPresets(() => { presets.value = readKeyPresets(); }));

const options = computed(() => {
	const own = props.apiKeys.map(({ key, name }) => ({
		value: key,
		label: name ? `${name} (${maskKey(key)})` : maskKey(key),
	}));
	const saved = presets.value
		.filter(({ key }) => !props.apiKeys.some((existing) => existing.key === key))
		.map(({ key }) => ({ value: key, label: maskKey(key) }));
	return [...own, ...saved];
});
const isKnown = computed(() => !custom.value && options.value.some(({ value }) => value === apiKey.value));
const nothingChosen = computed(() => !custom.value && !apiKey.value);
const savedPreset = computed(() =>
	isKnown.value && !props.apiKeys.some(({ key }) => key === apiKey.value)
		? presets.value.find(({ key }) => key === apiKey.value)
		: undefined,
);
const selected = computed(() => (isKnown.value ? apiKey.value : nothingChosen.value ? "" : CUSTOM));

function select(event: Event) {
	const { value } = event.target as HTMLSelectElement;
	if (value === SAVE) {
		upsertKeyPreset(apiKey.value.trim());
		custom.value = false;
	} else if (value === CUSTOM) {
		custom.value = true;
		apiKey.value = "";
	} else {
		custom.value = false;
		apiKey.value = value;
	}
}

function removeSaved() {
	if (savedPreset.value) deleteKeyPreset(savedPreset.value.name);
	apiKey.value = props.apiKeys[0]?.key ?? "";
}
</script>

<template>
  <div class="flex min-w-0 flex-1 flex-col gap-2">
    <div class="flex items-center gap-2">
      <select
        :value="selected"
        aria-label="API key"
        class="min-w-0 flex-1 rounded-lg border border-border bg-surface-2 px-3 py-2 text-sm focus:border-primary/50 focus:outline-none focus:ring-1 focus:ring-primary/30"
        @change="select"
      >
        <option value="">No key</option>
        <option v-for="option in options" :key="option.value" :value="option.value">{{ option.label }}</option>
        <option :value="CUSTOM">Another key</option>
        <option v-if="!isKnown && apiKey.trim()" :value="SAVE">Save this key in this browser</option>
      </select>
      <button
        v-if="savedPreset"
        type="button"
        aria-label="Remove this key from the list"
        title="Remove this key from the list"
        class="shrink-0 rounded p-1.5 text-text-muted hover:text-danger"
        @click="removeSaved"
      >
        <AppIcon name="delete" class="text-[16px]" />
      </button>
    </div>
    <input
      v-if="selected === CUSTOM"
      v-model="apiKey"
      type="text"
      aria-label="Custom API key"
      placeholder="sk-..."
      autocomplete="off"
      spellcheck="false"
      class="w-full rounded-lg border border-border bg-surface-2 px-3 py-2 text-sm focus:border-primary/50 focus:outline-none focus:ring-1 focus:ring-primary/30"
      @input="custom = true"
    />
  </div>
</template>
