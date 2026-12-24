<script setup lang="ts">
import { nextTick, ref, watch } from "vue";
import { RouterLink } from "vue-router";

import Select from "@/components/ui/UiSelect.vue";
import type { Combo } from "@/views/combos/utils";

export interface WebChoice {
	label: string;
	combos: Combo[];
	value: string;
	choose: (name: string) => void;
}

const props = defineProps<{
	combos: Combo[];
	selected: string;
	loading: boolean;
	webChoices: WebChoice[];
	/** The open chat belongs to the selected combo. */
	startsNewChat: boolean;
}>();
const emit = defineEmits<{ select: [name: string] }>();

/** Space kept between the panel and the top of the chat. */
const MARGIN = 16;

const open = ref(false);
const maxHeight = ref(0);
const root = ref<HTMLElement | null>(null);
const trigger = ref<HTMLButtonElement | null>(null);
const panel = ref<HTMLElement | null>(null);

function toggle() {
	// The panel opens upwards, so it can use the space above the message box.
	const box = root.value?.offsetParent?.getBoundingClientRect();
	const area = root.value?.closest("[data-chat-area]")?.getBoundingClientRect();
	maxHeight.value = box && area ? box.top - area.top - MARGIN : 0;
	open.value = !open.value;
}

function close() {
	trigger.value?.focus();
	open.value = false;
}

function choose(name: string) {
	close();
	emit("select", name);
}

watch(open, async (isOpen, _, onCleanup) => {
	if (!isOpen) return;
	const controller = new AbortController();
	const { signal } = controller;
	onCleanup(() => controller.abort());
	const dismiss = (event: Event) => {
		if (!root.value?.contains(event.target as Node)) open.value = false;
	};
	document.addEventListener("pointerdown", dismiss, { signal });
	document.addEventListener("focusin", dismiss, { signal });
	document.addEventListener("keydown", (event) => event.key === "Escape" && close(), { signal });
	await nextTick();
	(panel.value?.querySelector<HTMLElement>("[aria-pressed='true']") ?? panel.value)?.focus();
});
</script>

<template>
  <div ref="root" class="min-w-0">
    <button
      ref="trigger"
      type="button"
      aria-haspopup="dialog"
      :aria-expanded="open"
      :aria-label="`Combo: ${props.selected || 'none'}`"
      class="flex h-10 max-w-full min-w-0 items-center gap-1 rounded-lg px-2.5 text-sm font-medium text-text-main hover:bg-surface-2 sm:h-9"
      :class="{ 'bg-surface-2': open }"
      @click="toggle"
    >
      <span class="truncate">{{ props.selected || (props.loading ? "Loading…" : "No combo") }}</span>
      <AppIcon name="unfold_more" class="text-[14px] text-text-muted" />
    </button>

    <div
      v-if="open"
      ref="panel"
      role="dialog"
      aria-label="Combo and web access"
      tabindex="-1"
      :style="{ maxHeight: `${maxHeight}px` }"
      class="absolute inset-x-0 bottom-full z-10 mb-2 overflow-y-auto overscroll-contain rounded-xl border border-border bg-surface p-2 shadow-elev outline-none sm:left-auto sm:w-105"
    >
      <p v-if="props.startsNewChat" class="px-2 pt-1 pb-2 text-xs text-text-muted">
        One combo answers a whole chat. Another combo starts a new chat.
      </p>
      <p v-if="props.loading" role="status" class="px-2 py-2 text-sm text-text-muted">Loading combos…</p>
      <p v-else-if="!props.combos.length" class="px-2 py-2 text-sm text-text-muted">
        No combo can answer a chat yet.
        <RouterLink to="/dashboard/combos" class="text-primary underline">Create a combo</RouterLink>
      </p>
      <button
        v-for="option in props.combos"
        :key="option.id"
        type="button"
        :aria-pressed="option.name === props.selected"
        class="flex w-full items-start gap-2.5 rounded-lg px-2 py-2 text-left hover:bg-surface-2 aria-pressed:bg-surface-2"
        @click="choose(option.name)"
      >
        <AppIcon name="check" :class="['mt-0.5 text-[16px] text-primary', option.name !== props.selected && 'invisible']" />
        <span class="min-w-0 flex-1">
          <span class="block text-sm font-medium wrap-anywhere text-text-main">{{ option.name }}</span>
          <span class="line-clamp-2 text-xs wrap-anywhere text-text-muted">{{ option.models.join(", ") }}</span>
        </span>
      </button>

      <div v-if="!props.loading" class="mt-2 grid gap-3 border-t border-border px-2 pt-3 pb-1 sm:grid-cols-2">
        <template v-for="choice in props.webChoices" :key="choice.label">
          <Select
            v-if="choice.combos.length"
            :label="choice.label"
            :options="choice.combos.map(({ name }) => ({ value: name, label: name }))"
            :model-value="choice.value"
            @update:model-value="choice.choose"
          />
          <p v-else class="text-sm text-text-muted">
            <span class="block font-medium text-text-main">{{ choice.label }}</span>
            No combo yet.
            <RouterLink to="/dashboard/media-providers/web" class="text-primary underline">Create one</RouterLink>
          </p>
        </template>
      </div>
    </div>
  </div>
</template>
