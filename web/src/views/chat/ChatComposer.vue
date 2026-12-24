<script setup lang="ts">
import { ref } from "vue";

import type { Combo } from "@/views/combos/utils";
import ChatComboPicker, { type WebChoice } from "./ChatComboPicker.vue";
import ChatTextarea from "./ChatTextarea.vue";
import type { ChatAttachment } from "./chatSessions";

const props = defineProps<{
	combos: Combo[];
	combo: string;
	loading: boolean;
	webChoices: WebChoice[];
	hasWeb: boolean;
	startsNewChat: boolean;
	attachments: ChatAttachment[];
	canSend: boolean;
	sending: boolean;
}>();
const draft = defineModel<string>("draft", { required: true });
const webOn = defineModel<boolean>("webOn", { required: true });
const emit = defineEmits<{
	send: [];
	stop: [];
	selectCombo: [name: string];
	attach: [files: File[]];
	detach: [id: string];
}>();

const fileInput = ref<HTMLInputElement | null>(null);
const field = ref<InstanceType<typeof ChatTextarea> | null>(null);

function onFiles(event: Event) {
	const input = event.target as HTMLInputElement;
	emit("attach", [...(input.files ?? [])]);
	input.value = "";
}

function onPaste({ clipboardData }: ClipboardEvent) {
	// Office apps add a picture of the text they copy. Then the text is meant.
	if (!clipboardData?.files.length || clipboardData.types.includes("text/plain")) return;
	emit("attach", [...clipboardData.files]);
}

defineExpose({ focus: () => field.value?.focus() });
</script>

<template>
  <div class="relative rounded-xl border border-border bg-surface p-2 shadow-soft transition-colors focus-within:border-text-muted">
    <ul v-if="props.attachments.length" class="flex max-h-[20dvh] flex-wrap gap-2 overflow-y-auto p-1 pb-2">
      <li v-for="attachment in props.attachments" :key="attachment.id" class="relative">
        <img :src="attachment.dataUrl" :alt="attachment.name" class="size-16 rounded-lg border border-border object-cover" />
        <button
          type="button"
          class="absolute top-1 right-1 grid size-6 place-items-center rounded-md bg-surface text-text-main shadow-soft hover:bg-surface-3"
          :aria-label="`Remove ${attachment.name}`"
          @click="emit('detach', attachment.id)"
        >
          <AppIcon name="close" class="text-[14px]" />
        </button>
      </li>
    </ul>

    <ChatTextarea
      ref="field"
      v-model="draft"
      label="Message"
      :placeholder="props.combo ? `Message ${props.combo}` : 'Write a message'"
      @submit="emit('send')"
      @paste="onPaste"
    />

    <div class="mt-1.5 flex items-center gap-1">
      <button
        type="button"
        aria-label="Attach images"
        title="Attach images"
        class="grid size-10 shrink-0 place-items-center rounded-lg text-text-muted hover:bg-surface-2 hover:text-text-main sm:size-9"
        @click="fileInput?.click()"
      >
        <AppIcon name="attach_file" class="text-[18px]" />
      </button>
      <input ref="fileInput" type="file" accept="image/*" multiple class="hidden" @change="onFiles" />
      <button
        v-if="props.hasWeb"
        type="button"
        :aria-pressed="webOn"
        :title="webOn ? 'Web is on. The model can search and read pages.' : 'Web is off.'"
        class="flex h-10 shrink-0 items-center gap-1.5 rounded-lg px-2.5 text-sm font-medium text-text-muted hover:bg-surface-2 hover:text-text-main aria-pressed:bg-primary/10 aria-pressed:text-primary sm:h-9"
        @click="webOn = !webOn"
      >
        <AppIcon name="travel_explore" class="text-[16px]" />
        Web
      </button>
      <ChatComboPicker
        class="ml-auto"
        :combos="props.combos"
        :selected="props.combo"
        :loading="props.loading"
        :web-choices="props.webChoices"
        :starts-new-chat="props.startsNewChat"
        @select="emit('selectCombo', $event)"
      />
      <button
        v-if="props.sending"
        type="button"
        aria-label="Stop the reply"
        title="Stop the reply"
        class="grid size-10 shrink-0 place-items-center rounded-lg bg-surface-3 text-text-main hover:bg-surface-2 sm:size-9"
        @click="emit('stop')"
      >
        <AppIcon name="stop" class="text-[16px]" />
      </button>
      <button
        v-else
        type="button"
        aria-label="Send message"
        title="Send message"
        :disabled="!props.canSend"
        class="grid size-10 shrink-0 place-items-center rounded-lg bg-brand-700 text-white hover:bg-brand-800 disabled:bg-surface-3 disabled:text-text-muted sm:size-9"
        @click="emit('send')"
      >
        <AppIcon name="arrow_upward" class="text-[18px]" />
      </button>
    </div>
  </div>
</template>
