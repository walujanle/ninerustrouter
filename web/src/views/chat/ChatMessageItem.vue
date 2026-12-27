<script setup lang="ts">
import { computed, nextTick, ref } from "vue";

import Button from "@/components/ui/UiButton.vue";
import { useCopyToClipboard } from "@/hooks/useCopyToClipboard";
import ChatMarkdown from "./ChatMarkdown.vue";
import ChatTextarea from "./ChatTextarea.vue";
import ChatWebSteps from "./ChatWebSteps.vue";
import type { ChatMessage } from "./chatSessions";
import type { WebStep } from "./webTools";

const props = defineProps<{
	message: ChatMessage;
	/** The state of a running reply. The saved message has it when it ends. */
	live: { text: string; steps: WebStep[] } | null;
	/** The last question can be edited and the last reply asked for again. */
	canRedo: boolean;
}>();
const emit = defineEmits<{ retry: []; edit: [text: string] }>();

const { copied, copy } = useCopyToClipboard();
const editing = ref(false);
const edited = ref("");
const field = ref<InstanceType<typeof ChatTextarea> | null>(null);

const fromUser = computed(() => props.message.role === "user");
const text = computed(() => props.live?.text ?? props.message.content);
const steps = computed(() => props.live?.steps ?? props.message.steps ?? []);
const waiting = computed(
	() => !!props.live && !text.value && !steps.value.some(({ status }) => status === "running"),
);
const note = computed(() => {
	if (props.live) return "";
	return props.message.status === "streaming" ? "This reply did not finish." : (props.message.note ?? "");
});
const canSave = computed(() => edited.value.trim() !== "" || !!props.message.attachments?.length);

async function startEdit() {
	edited.value = props.message.content;
	editing.value = true;
	await nextTick();
	field.value?.focus();
}

function saveEdit() {
	if (!props.canRedo || !canSave.value) return;
	editing.value = false;
	emit("edit", edited.value.trim());
}

const action =
	"flex h-9 items-center gap-1.5 rounded-lg px-2 text-xs font-medium text-text-muted hover:bg-surface-2 hover:text-text-main sm:h-8";
</script>

<template>
  <article :aria-label="fromUser ? 'You' : 'Reply'" class="group flex min-w-0 flex-col" :class="fromUser ? 'items-end' : 'items-stretch'">
    <div v-if="editing" class="w-full rounded-xl border border-border bg-surface p-2 focus-within:border-text-muted">
      <ChatTextarea ref="field" v-model="edited" label="Edit your message" @submit="saveEdit" @keydown.esc="editing = false" />
      <div class="mt-2 flex flex-wrap items-center justify-end gap-3">
        <p class="mr-auto px-2 text-xs text-text-muted">The new reply replaces the old one.</p>
        <Button variant="outline" @click="editing = false">Cancel</Button>
        <Button :disabled="!props.canRedo || !canSave" @click="saveEdit">Send</Button>
      </div>
    </div>

    <template v-else>
      <div v-if="props.message.attachments?.length" class="mb-2 flex max-w-full flex-wrap justify-end gap-2">
        <img
          v-for="attachment in props.message.attachments"
          :key="attachment.id"
          :src="attachment.dataUrl"
          :alt="attachment.name"
          class="max-h-64 max-w-full rounded-lg border border-border object-contain"
          decoding="async"
        />
      </div>
      <p
        v-if="fromUser && text"
        class="max-w-[88%] rounded-xl bg-surface-3 px-4 py-2.5 text-base leading-7 whitespace-pre-wrap wrap-anywhere text-text-main sm:max-w-[80%]"
      >{{ text }}</p>

      <template v-if="!fromUser">
        <ChatWebSteps v-if="steps.length" :steps="steps" />
        <ChatMarkdown v-if="text" :text="text" />
        <p v-if="waiting" role="status" class="flex items-center gap-2 text-sm text-text-muted">
          <AppIcon name="progress_activity" class="animate-spin text-[16px]" />
          Waiting for the model…
        </p>
        <p
          v-if="note"
          class="flex items-start gap-2 rounded-lg border border-border bg-surface px-3 py-2.5 text-sm text-text-main"
          :class="{ 'mt-3': text }"
        >
          <AppIcon name="error" class="mt-0.5 text-[16px] text-danger" />
          <span class="min-w-0 whitespace-pre-wrap wrap-anywhere">{{ note }}</span>
        </p>
      </template>

      <!-- With a mouse, only the last exchange shows its actions all the time. -->
      <div
        v-if="!props.live"
        class="mt-2 flex gap-2 transition-opacity"
        :class="[!fromUser && '-ml-2', !props.canRedo && '[@media(hover:hover)]:opacity-0 group-hover:opacity-100 group-focus-within:opacity-100']"
      >
        <button v-if="text" type="button" :class="action" @click="copy(text)">
          <AppIcon :name="copied ? 'check' : 'content_copy'" class="text-[14px]" />
          {{ copied ? "Copied" : "Copy" }}
        </button>
        <span role="status" class="sr-only">{{ copied ? "Copied" : "" }}</span>
        <button v-if="props.canRedo && fromUser" type="button" :class="action" @click="startEdit">
          <AppIcon name="edit" class="text-[14px]" />
          Edit
        </button>
        <button v-if="props.canRedo && !fromUser" type="button" :class="action" @click="emit('retry')">
          <AppIcon name="refresh" class="text-[14px]" />
          Retry
        </button>
      </div>
    </template>
  </article>
</template>
