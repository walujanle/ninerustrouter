<script setup lang="ts">
import { ref, useId, watch } from "vue";
import { VueDraggable } from "vue-draggable-plus";

import ModelSelectModal from "@/components/ModelSelectModal.vue";
import Button from "@/components/ui/UiButton.vue";
import IconButton from "@/components/ui/UiIconButton.vue";
import Input from "@/components/ui/UiInput.vue";
import Modal from "@/components/ui/UiModal.vue";

const VALID_NAME_REGEX = /^[a-zA-Z0-9_.-]+$/;

interface Combo {
	name?: string;
	models?: string[];
}

const props = withDefaults(
	defineProps<{
		isOpen: boolean;
		combo?: Combo | null;
		activeProviders?: Array<Record<string, any>>;
		kindFilter?: string | null;
		forcePrefix?: string;
		title?: string;
	}>(),
	{ forcePrefix: "", kindFilter: null, activeProviders: () => [] },
);

const emit = defineEmits<{ close: []; save: [data: { name: string; models: string[] }] }>();

// Strip prefix when editing an existing combo so the user only edits the suffix.
const initialName = props.combo?.name
	? props.forcePrefix && props.combo.name.startsWith(props.forcePrefix)
		? props.combo.name.slice(props.forcePrefix.length)
		: props.combo.name
	: "";

const uid = useId();
const name = ref(initialName);
const models = ref<string[]>(props.combo?.models || []);
const showModelSelect = ref(false);
const saving = ref(false);
const nameError = ref("");
const modelAliases = ref<Record<string, string>>({});

// Inline model-item editing state (one item at a time).
const editingIndex = ref<number | null>(null);
const draft = ref("");

watch(
	() => props.isOpen,
	(open) => {
		if (!open) return;
		fetch("/api/models/alias")
			.then((r) => (r.ok ? r.json() : null))
			.then((d) => {
				if (d) modelAliases.value = d.aliases || {};
			})
			.catch(() => {});
	},
	{ immediate: true },
);

function validateName(value: string) {
	if (!value.trim()) {
		nameError.value = "Name is required";
		return false;
	}
	const full = props.forcePrefix + value;
	if (!VALID_NAME_REGEX.test(full)) {
		nameError.value = "Only letters, numbers, -, _ and . allowed";
		return false;
	}
	nameError.value = "";
	return true;
}

function handleNameChange(value: string) {
	let next = value;
	// If the user types the prefix manually, strip it (we always prepend)
	if (props.forcePrefix && next.startsWith(props.forcePrefix)) next = next.slice(props.forcePrefix.length);
	name.value = next;
	if (next) validateName(next);
	else nameError.value = "";
}

function startEdit(index: number) {
	editingIndex.value = index;
	draft.value = models.value[index];
}

function commitEdit() {
	const index = editingIndex.value;
	if (index === null) return;
	const trimmed = draft.value.trim();
	if (trimmed && trimmed !== models.value[index]) {
		const a = [...models.value];
		a[index] = trimmed;
		models.value = a;
	} else {
		draft.value = models.value[index];
	}
	editingIndex.value = null;
}

function handleItemKeyDown(e: KeyboardEvent) {
	if (e.key === "Enter") commitEdit();
	if (e.key === "Escape") {
		const index = editingIndex.value;
		if (index !== null) draft.value = models.value[index];
		editingIndex.value = null;
	}
}

function handleAddModel(model: any) {
	if (!models.value.includes(model.value)) models.value = [...models.value, model.value];
}

function handleDeselectModel(model: any) {
	models.value = models.value.filter((m) => m !== model.value);
}

function handleAddModels(selected: any[]) {
	const next = [...models.value];
	for (const model of selected) {
		if (model?.value && !next.includes(model.value)) next.push(model.value);
	}
	models.value = next;
}

function handleDeselectModels(selected: any[]) {
	const removed = new Set(selected.map((model) => model?.value));
	models.value = models.value.filter((m) => !removed.has(m));
}

function handleRemoveModel(i: number) {
	models.value = models.value.filter((_, idx) => idx !== i);
}

function handleMoveUp(i: number) {
	if (i === 0) return;
	const a = [...models.value];
	[a[i - 1], a[i]] = [a[i], a[i - 1]];
	models.value = a;
}

function handleMoveDown(i: number) {
	if (i === models.value.length - 1) return;
	const a = [...models.value];
	[a[i], a[i + 1]] = [a[i + 1], a[i]];
	models.value = a;
}

async function handleSave() {
	if (!validateName(name.value)) return;
	saving.value = true;
	emit("save", { name: props.forcePrefix + name.value.trim(), models: models.value });
	saving.value = false;
}

const isEdit = !!props.combo;
</script>

<template>
  <Modal
    :is-open="props.isOpen"
    :title="props.title || (isEdit ? 'Edit Combo' : 'Create Combo')"
    size="lg"
    @close="emit('close')"
  >
    <div class="flex flex-col gap-6">
      <div>
        <template v-if="props.forcePrefix">
          <label :for="`combo-name-${uid}`" class="mb-1.5 block text-sm font-medium">Combo Name</label>
          <div class="flex items-stretch">
            <span
              class="inline-flex items-center rounded-l-lg border border-r-0 border-border bg-surface-3 px-3 text-text-muted font-mono text-sm"
              >{{ props.forcePrefix }}</span
            >
            <input
              :id="`combo-name-${uid}`"
              :value="name"
              placeholder="my-combo"
              class="h-9 min-w-0 flex-1 rounded-r-lg border border-border bg-surface-2 px-3 font-mono text-sm outline-none focus:border-primary"
              @input="handleNameChange(($event.target as HTMLInputElement).value)"
            />
          </div>
          <p v-if="nameError" class="text-xs text-danger mt-1.5">{{ nameError }}</p>
        </template>
        <template v-else>
          <Input
            :model-value="name"
            label="Combo Name"
            placeholder="my-combo"
            :error="nameError"
            @update:model-value="handleNameChange"
          />
        </template>
        <p class="mt-1.5 text-xs text-text-muted">
          <template v-if="props.forcePrefix">Auto-prefixed with "{{ props.forcePrefix }}". </template>Only letters, numbers, -, _ and . allowed
        </p>
      </div>

      <div>
        <div class="mb-2 text-sm font-medium">Models</div>
        <div
          v-if="models.length === 0"
          class="rounded-lg border border-dashed border-border py-6 text-center"
        >
          <AppIcon name="layers" class="text-text-muted text-xl mb-1" />
          <p class="mt-1 text-sm text-text-muted">No models added yet</p>
        </div>
        <!-- Drag handle only: the row body stays click-to-edit. `models` is the
             v-model, so the reordered array is what gets saved; no persistence
             change is needed. -->
        <VueDraggable
          v-else
          v-model="models"
          :animation="150"
          handle=".combo-drag-handle"
          ghost-class="opacity-40"
          class="flex max-h-[55vh] min-w-0 flex-col gap-2 overflow-y-auto sm:max-h-87.5"
        >
          <div
            v-for="(model, index) in models"
            :key="index"
            class="flex min-w-0 items-center gap-2 rounded-lg bg-surface-2 px-2 py-1.5"
          >
            <button
              type="button"
              class="combo-drag-handle grid size-8 shrink-0 cursor-grab touch-none place-items-center rounded-lg text-text-muted hover:bg-surface-3 hover:text-text-main"
              :aria-label="`Drag ${model} to reorder`"
              title="Drag to reorder"
            >
              <AppIcon name="drag_indicator" class="text-[16px]" />
            </button>
            <span class="text-xs font-medium text-text-muted w-3 text-center shrink-0">{{ index + 1 }}</span>
            <input
              v-if="editingIndex === index"
              v-model="draft"
              class="h-8 min-w-0 flex-1 rounded-lg border border-primary/40 bg-surface px-2 font-mono text-xs text-text-main outline-none focus-visible:ring-2 focus-visible:ring-primary/40"
              @blur="commitEdit"
              @keydown="handleItemKeyDown"
            />
            <button
              v-else
              type="button"
              class="min-h-8 min-w-0 flex-1 cursor-text truncate rounded-lg px-2 text-left font-mono text-xs text-text-main hover:bg-surface-3"
              :title="`${model}. Click to edit`"
              @click="startEdit(index)"
            >
              {{ model }}
            </button>
            <div class="flex shrink-0 items-center gap-1 pointer-coarse:gap-2">
              <IconButton icon="arrow_upward" size="sm" label="Move up" :disabled="index === 0" @click="handleMoveUp(index)" />
              <IconButton icon="arrow_downward" size="sm" label="Move down" :disabled="index === models.length - 1" @click="handleMoveDown(index)" />
              <IconButton icon="close" size="sm" variant="danger" label="Remove" @click="handleRemoveModel(index)" />
            </div>
          </div>
        </VueDraggable>
        <button
          type="button"
          class="mt-3 flex min-h-10 w-full items-center justify-center gap-2 rounded-lg border border-dashed border-primary/40 text-sm font-medium text-primary transition-colors hover:border-primary hover:bg-primary/5"
          @click="showModelSelect = true"
        >
          <AppIcon name="add" class="text-[16px]" />
          Add Model
        </button>
      </div>
    </div>
    <template #footer>
      <Button variant="outline" @click="emit('close')">Cancel</Button>
      <Button :disabled="!name.trim() || !!nameError || saving" @click="handleSave">
        {{ saving ? "Saving..." : isEdit ? "Save" : "Create" }}
      </Button>
    </template>
  </Modal>

  <ModelSelectModal
    v-if="showModelSelect"
    :is-open="showModelSelect"
    :active-providers="props.activeProviders"
    :model-aliases="modelAliases"
    title="Add Model to Combo"
    :kind-filter="props.kindFilter"
    :added-model-values="models"
    :close-on-select="false"
    @close="showModelSelect = false"
    @select="handleAddModel"
    @deselect="handleDeselectModel"
    @select-batch="handleAddModels"
    @deselect-batch="handleDeselectModels"
  />
</template>
