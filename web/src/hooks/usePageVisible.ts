import { onBeforeUnmount, onMounted, ref } from "vue";

export function usePageVisible() {
	const visible = ref(!document.hidden);
	function sync() {
		visible.value = !document.hidden;
	}
	onMounted(() => {
		sync();
		document.addEventListener("visibilitychange", sync);
	});
	onBeforeUnmount(() => document.removeEventListener("visibilitychange", sync));
	return visible;
}
