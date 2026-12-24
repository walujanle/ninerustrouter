<script setup lang="ts">
import ChatCodeBlock from "./ChatCodeBlock.vue";
import { renderMarkdown } from "./markdown";
import "./markdown.css";

const props = defineProps<{ text: string }>();

function Reply() {
	try {
		return renderMarkdown(props.text, ChatCodeBlock);
	} catch {
		// Text that the parser cannot take is still worth reading.
		return props.text;
	}
}
</script>

<template>
  <div class="chat-markdown"><Reply /></div>
</template>
