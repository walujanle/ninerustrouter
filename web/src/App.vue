<script setup lang="ts">
import { watch } from "vue";

import ConfirmModal from "@/components/ui/ConfirmModal.vue";
import { useThemeStore } from "@/stores/theme";

const theme = useThemeStore();
watch(() => theme.theme, (mode, _, onCleanup) => {
	if (mode !== "system") return;
	const media = window.matchMedia("(prefers-color-scheme: dark)");
	const update = () => theme.applyTheme();
	media.addEventListener("change", update);
	onCleanup(() => media.removeEventListener("change", update));
}, { immediate: true });
</script>

<template>
  <RouterView />
  <ConfirmModal />
</template>
