<script setup lang="ts">
import { computed, ref } from "vue";

import ModelSelectModal from "@/components/ModelSelectModal.vue";
import CapacityBadges from "@/components/ui/CapacityBadges.vue";
import Button from "@/components/ui/UiButton.vue";
import Card from "@/components/ui/UiCard.vue";
import IconButton from "@/components/ui/UiIconButton.vue";
import Select from "@/components/ui/UiSelect.vue";
import type { Combo, ModelCaps } from "../utils";
import { aggregateComboCapabilities, fmtK, STRATEGY_OPTIONS } from "../utils";

const props = withDefaults(
	defineProps<{
		combo: Combo;
		getCaps?: (key: string) => ModelCaps | null;
		comboByName?: Record<string, string[]>;
		activeProviders?: Array<Record<string, any>>;
		copied?: string | null;
		strategy?: { fallbackStrategy?: string; judgeModel?: string };
		selected?: boolean;
	}>(),
	{ comboByName: () => ({}), activeProviders: () => [], copied: null, strategy: () => ({}), selected: false },
);

const emit = defineEmits<{
	copy: [text: string, id: string];
	edit: [];
	delete: [];
	"toggle-select": [];
	"set-strategy": [patch: { fallbackStrategy?: string; judgeModel?: string }];
}>();

const showJudgeSelect = ref(false);

const current = computed(() => props.strategy.fallbackStrategy || "fallback");
const judge = computed(() => props.strategy.judgeModel || "");
const isFusion = computed(() => current.value === "fusion");

// The synced catalog is server-only, so resolving here would fall back to the
// generic patterns and under-report the limits. getCaps carries the server's
// answer for /api/models.
const comboCaps = computed(() =>
	aggregateComboCapabilities(props.combo.models, props.comboByName, props.getCaps),
);

function memberCaps(model: string): ModelCaps | null {
	return props.comboByName[model]
		? aggregateComboCapabilities(props.comboByName[model], props.comboByName, props.getCaps)
		: (props.getCaps?.(model) ?? null);
}

function onSelectJudge(m: { value?: string } | null) {
	emit("set-strategy", { judgeModel: m?.value || "" });
	showJudgeSelect.value = false;
}
</script>

<template>
  <Card padding="sm" :class="`${props.selected ? 'ring-1 ring-primary/40 bg-primary/3' : ''}`">
    <div class="flex min-w-0 flex-wrap items-center gap-x-8 gap-y-4">
      <div class="flex min-w-0 flex-auto basis-64 items-start gap-4 sm:items-center lg:basis-96">
        <label class="flex shrink-0 items-center pt-1 sm:pt-0 cursor-pointer" title="Select combo">
          <input
            type="checkbox"
            :checked="props.selected"
            class="h-4 w-4 rounded border-gray-300 text-primary focus:ring-primary"
            :aria-label="`Select ${props.combo.name}`"
            @change="emit('toggle-select')"
            @click.stop
          />
          <span class="sr-only">Select combo</span>
        </label>
        <div class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-primary/10 max-sm:hidden">
          <AppIcon name="layers" class="text-primary text-[18px]" />
        </div>
        <div class="min-w-0 flex-1">
          <code class="block truncate font-mono text-sm font-medium">{{ props.combo.name }}</code>
          <div class="mt-2 flex min-w-0 flex-wrap items-center gap-2">
            <template v-if="props.combo.models.length === 0">
              <span class="text-xs text-text-muted italic">No models</span>
            </template>
            <template v-else>
              <code
                v-for="(model, index) in props.combo.models.slice(0, 3)"
                :key="index"
                class="inline-flex max-w-full items-center gap-2 rounded-md bg-surface-2 px-2 py-1 font-mono text-xs text-text-muted"
              >
                <span class="wrap-anywhere">{{ model }}</span>
                <CapacityBadges :caps="memberCaps(model)" />
              </code>
            </template>
            <span v-if="props.combo.models.length > 3" class="text-xs text-text-muted">
              +{{ props.combo.models.length - 3 }} more
            </span>
          </div>
          <div v-if="comboCaps" class="mt-2 flex items-center gap-2 text-xs text-text-muted">
            <span>ctx {{ fmtK(comboCaps.contextWindow) }}</span>
            <span class="opacity-40">·</span>
            <span>max {{ fmtK(comboCaps.maxOutput) }}</span>
          </div>
          <!-- Fusion: judge picker (Auto = first model) -->
          <div v-if="isFusion" class="mt-3 flex min-w-0 flex-wrap items-center gap-2">
            <span class="text-xs font-medium text-text-muted">Judge</span>
            <button
              type="button"
              class="inline-flex min-h-8 max-w-full items-center gap-2 rounded-lg border border-dashed border-primary/40 px-3 py-1 font-mono text-xs text-primary hover:border-primary hover:bg-primary/5 transition-colors"
              title="Pick the model that fuses panel answers"
              @click="showJudgeSelect = true"
            >
              <AppIcon name="gavel" class="text-[14px]" />
              <span class="truncate">{{ judge || `Auto: ${props.combo.models[0] || "first model"}` }}</span>
            </button>
            <IconButton v-if="judge" icon="close" size="sm" label="Reset judge to Auto" @click="emit('set-strategy', { judgeModel: '' })" />
          </div>
        </div>
      </div>

      <!-- Actions -->
      <div class="ml-auto flex flex-wrap items-center gap-x-4 gap-y-3 max-sm:w-full">
        <Select
          class-name="w-full sm:w-52"
          :options="STRATEGY_OPTIONS"
          :model-value="current"
          :aria-label="`Strategy for ${props.combo.name}`"
          @update:model-value="emit('set-strategy', { fallbackStrategy: $event })"
        />
        <div class="flex items-center gap-2 max-sm:w-full max-sm:justify-between">
          <Button
            variant="ghost"
            size="sm"
            :icon="props.copied === `combo-${props.combo.id}` ? 'check' : 'content_copy'"
            title="Copy combo name"
            @click="emit('copy', props.combo.name, `combo-${props.combo.id}`)"
          >
            Copy
          </Button>
          <Button variant="ghost" size="sm" icon="edit" @click="emit('edit')">Edit</Button>
          <Button variant="danger-ghost" size="sm" icon="delete" class-name="sm:ml-2" @click="emit('delete')">Delete</Button>
        </div>
      </div>
    </div>

    <!-- Judge model picker (single-select; combo members make natural judges too) -->
    <ModelSelectModal
      v-if="showJudgeSelect"
      :is-open="showJudgeSelect"
      :active-providers="props.activeProviders"
      title="Select Judge Model"
      :added-model-values="judge ? [judge] : []"
      :close-on-select="true"
      @close="showJudgeSelect = false"
      @select="onSelectJudge"
    />
  </Card>
</template>
