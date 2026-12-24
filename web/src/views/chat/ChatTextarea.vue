<script setup lang="ts">
import { ref } from "vue";

const props = defineProps<{ label: string; placeholder?: string }>();
const text = defineModel<string>({ required: true });
const emit = defineEmits<{ submit: [] }>();
const field = ref<HTMLTextAreaElement | null>(null);

/** An on-screen keyboard has no easy Shift+Enter, so Enter adds a line there. */
const onTouch = () => window.matchMedia("(pointer: coarse)").matches;

function onKeydown(event: KeyboardEvent) {
	if (event.key !== "Enter" || event.isComposing || event.shiftKey) return;
	if (onTouch() && !event.ctrlKey && !event.metaKey) return;
	event.preventDefault();
	emit("submit");
}

defineExpose({
	focus() {
		// Focus on a touch screen would open the keyboard over the page.
		if (!onTouch()) field.value?.focus();
	},
});
</script>

<template>
  <!-- The hidden copy of the text gives the field its height. -->
  <div
    :data-text="text"
    class="grid max-h-[35dvh] grid-cols-1 text-base leading-6 after:invisible after:col-start-1 after:row-start-1 after:max-h-[35dvh] after:overflow-hidden after:px-2 after:py-1 after:whitespace-pre-wrap after:wrap-anywhere after:content-[attr(data-text)_'_']"
  >
    <textarea
      ref="field"
      v-model="text"
      :aria-label="props.label"
      :placeholder="props.placeholder"
      :rows="1"
      class="col-start-1 row-start-1 h-full min-h-0 w-full resize-none overflow-y-auto bg-transparent px-2 py-1 text-text-main outline-none placeholder:text-text-muted"
      @keydown="onKeydown"
    />
  </div>
</template>
