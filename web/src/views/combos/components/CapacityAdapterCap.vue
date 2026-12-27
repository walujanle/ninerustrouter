<script setup lang="ts">
import { ref, useId } from "vue";

import ModelSelectModal from "@/components/ModelSelectModal.vue";
import CapacityBadges from "@/components/ui/CapacityBadges.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import IconButton from "@/components/ui/UiIconButton.vue";
import Toggle from "@/components/ui/UiToggle.vue";
import type { CapEntry, ModelCaps } from "../utils";
import { DEFAULT_FALLBACK_MODEL } from "../utils";

const props = defineProps<{
	cap: { key: string; label: string; icon: string; desc: string };
	entry: CapEntry;
	activeProviders: Array<Record<string, any>>;
	getCaps?: (key: string) => ModelCaps | null;
}>();

const emit = defineEmits<{ change: [entry: CapEntry] }>();

const showModelSelect = ref(false);

const uid = useId();

function patch(p: Partial<CapEntry>) {
	emit("change", { ...props.entry, ...p });
}

function handleAdd(model: { value?: string; name?: string } | string) {
	const value = typeof model === "string" ? model : model?.value || model?.name;
	if (!value || props.entry.models.includes(value)) return;
	patch({ models: [...props.entry.models, value] });
}

function handleDeselect(model: { value?: string; name?: string } | string) {
	const value = typeof model === "string" ? model : model?.value || model?.name;
	const next = props.entry.models.filter((m) => m !== value);
	patch({ models: next.length === 0 ? [DEFAULT_FALLBACK_MODEL] : next });
}

function handleRemove(index: number) {
	const next = props.entry.models.filter((_, i) => i !== index);
	patch({ models: next.length === 0 ? [DEFAULT_FALLBACK_MODEL] : next });
}

function handleMove(index: number, delta: number) {
	const target = index + delta;
	if (target < 0 || target >= props.entry.models.length) return;
	const next = [...props.entry.models];
	[next[index], next[target]] = [next[target], next[index]];
	patch({ models: next });
}
</script>

<template>
  <Card padding="sm" :class="`${!props.entry.enabled ? 'opacity-50' : ''}`">
    <div class="flex min-w-0 flex-wrap items-center justify-between gap-x-8 gap-y-4">
      <!-- Master toggle + icon + label -->
      <div class="flex min-w-0 items-center gap-4">
        <Toggle
          :aria-label="props.cap.label"
          :model-value="props.entry.enabled"
          @update:model-value="patch({ enabled: $event })"
        />
        <div class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary/10">
          <AppIcon :name="props.cap.icon" class="text-primary text-[18px]" />
        </div>
        <div class="min-w-0">
          <h3 class="text-sm font-medium">{{ props.cap.label }}</h3>
          <p class="text-xs text-text-muted">{{ props.cap.desc }}</p>
        </div>
      </div>

      <!-- Actions: Round-robin toggle + Add Model -->
      <div class="flex items-center gap-6 max-sm:w-full max-sm:justify-between">
        <label class="flex cursor-pointer select-none items-center gap-3 text-sm text-text-muted" :for="`round-${uid}`">
          <Toggle
            :id="`round-${uid}`"
            :aria-label="`Round robin for ${props.cap.label}`"
            :model-value="props.entry.roundRobin"
            :disabled="!props.entry.enabled"
            @update:model-value="patch({ roundRobin: $event })"
          />
          <span>Round Robin</span>
        </label>
        <Button
          icon="add"
          variant="outline"
          size="sm"
          :disabled="!props.entry.enabled"
          :title="`Add ${props.cap.label} model`"
          @click="showModelSelect = true"
        >
          Add Model
        </Button>
      </div>
    </div>

    <!-- Model pool list/table -->
    <div
      v-if="props.entry.models.length === 0"
      class="mt-4 rounded-lg border border-dashed border-border px-4 py-4 text-center text-sm text-text-muted"
    >
      No models yet. Requests go to {{ DEFAULT_FALLBACK_MODEL }}.
    </div>
    <div v-else class="mt-4 overflow-x-auto rounded-lg border border-border">
      <table class="w-full text-left text-xs">
        <thead>
          <tr class="border-b border-border bg-surface-2 text-text-muted">
            <th class="w-12 px-4 py-2 font-medium text-center">#</th>
            <th class="px-4 py-2 font-medium">Model</th>
            <th class="w-24 px-4 py-2 font-medium text-center">Order</th>
            <th class="w-12 px-4 py-2 font-medium text-right" />
          </tr>
        </thead>
        <tbody class="divide-y divide-border-subtle font-mono">
          <tr
            v-for="(model, index) in props.entry.models"
            :key="`${model}-${index}`"
            class="align-middle"
          >
            <td class="px-4 py-2 text-center text-text-muted text-xs font-sans">#{{ index + 1 }}</td>
            <td class="px-4 py-2 text-text-main">
              <div class="flex flex-wrap items-center gap-2">
                <span class="truncate">{{ model }}</span>
                <CapacityBadges :caps="props.getCaps?.(model)" />
                <span
                  v-if="model === DEFAULT_FALLBACK_MODEL"
                  class="rounded-md bg-emerald-500/10 px-2 py-0.5 font-sans text-xs font-medium text-success"
                >
                  free default
                </span>
              </div>
            </td>
            <td class="px-4 py-2 text-center">
              <div class="inline-flex items-center gap-2">
                <IconButton icon="arrow_upward" size="sm" :label="`Move ${model} up`" :disabled="!props.entry.enabled || index === 0" @click="handleMove(index, -1)" />
                <IconButton
                  icon="arrow_downward"
                  size="sm"
                  :label="`Move ${model} down`"
                  :disabled="!props.entry.enabled || index === props.entry.models.length - 1"
                  @click="handleMove(index, 1)"
                />
              </div>
            </td>
            <td class="px-4 py-2 text-right">
              <IconButton icon="close" size="sm" variant="danger" :label="`Remove ${model}`" :disabled="!props.entry.enabled" @click="handleRemove(index)" />
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <ModelSelectModal
      v-if="showModelSelect"
      :is-open="showModelSelect"
      :active-providers="props.activeProviders"
      :title="`Add ${props.cap.label} Model`"
      :added-model-values="props.entry.models"
      :cap-filter="props.cap.key"
      :close-on-select="false"
      @close="showModelSelect = false"
      @select="handleAdd"
      @deselect="handleDeselect"
    />
  </Card>
</template>
