<script setup lang="ts">
import type { CapEntry, ModelCaps } from "../utils";
import { CAPACITY_ADAPTER_CAPS, EMPTY_CAP_ENTRY } from "../utils";
import CapacityAdapterCap from "./CapacityAdapterCap.vue";

const props = defineProps<{
	capacityAdapter: Record<string, CapEntry>;
	activeProviders: Array<Record<string, any>>;
	getCaps?: (key: string) => ModelCaps | null;
}>();

const emit = defineEmits<{ change: [next: Record<string, CapEntry>] }>();

function setEntry(key: string, entry: CapEntry) {
	emit("change", { ...props.capacityAdapter, [key]: entry });
}
</script>

<template>
  <section class="mt-2 flex flex-col gap-4">
    <div>
      <h2 class="text-lg font-semibold">Vision Adapter</h2>
      <p class="mt-1 text-sm text-text-muted">
        Your model can&apos;t read image/audio? Auto-switches to a model in the pool below.
      </p>
    </div>
    <div class="flex flex-col gap-4">
      <CapacityAdapterCap
        v-for="cap in CAPACITY_ADAPTER_CAPS"
        :key="cap.key"
        :cap="cap"
        :entry="props.capacityAdapter[cap.key] || EMPTY_CAP_ENTRY"
        :active-providers="props.activeProviders"
        :get-caps="props.getCaps"
        @change="setEntry(cap.key, $event)"
      />
    </div>
  </section>
</template>
