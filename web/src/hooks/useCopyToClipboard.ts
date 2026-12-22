import { onBeforeUnmount, ref } from "vue";
import { useNotificationStore } from "@/stores/notification";

/** Copy-to-clipboard with a per-target "copied" flag that resets after `resetDelay` ms. */
export function useCopyToClipboard(resetDelay = 2000) {
	let generation = 0;
	const copied = ref<string | null>(null);
	let timer: ReturnType<typeof setTimeout> | null = null;

	async function write(text: string) {
		if (navigator?.clipboard?.writeText) {
			await navigator.clipboard.writeText(text);
			return;
		}
		const textarea = document.createElement("textarea");
		textarea.value = text;
		textarea.style.position = "fixed";
		textarea.style.opacity = "0";
		const previous = document.activeElement;
		document.body.appendChild(textarea);
		try {
			textarea.select();
			if (!document.execCommand("copy")) throw new Error("Copy failed");
		} finally {
			textarea.remove();
			if (previous instanceof HTMLElement) previous.focus();
		}
	}

	async function copy(text: string, id = "default") {
		const current = ++generation;
		try {
			await write(text);
		} catch {
			if (current !== generation) return;
			copied.value = null;
			useNotificationStore().error(
				"Could not copy. Select the text and copy it yourself.",
			);
			return;
		}
		if (current !== generation) return;
		copied.value = id;
		if (timer) clearTimeout(timer);
		timer = setTimeout(() => {
			copied.value = null;
		}, resetDelay);
	}

	onBeforeUnmount(() => {
		generation++;
		if (timer) clearTimeout(timer);
	});

	return { copied, copy };
}
