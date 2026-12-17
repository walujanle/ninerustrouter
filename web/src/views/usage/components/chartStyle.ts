import { shallowRef, watch } from "vue";
import { useThemeStore } from "@/stores/theme";

export function hexToRgba(hex: string, alpha: number) {
	const n = Number.parseInt(hex.slice(1), 16);
	return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

// Canvas labels do not inherit CSS changes after the chart has been drawn.
export function useTickColor() {
	const theme = useThemeStore();
	const color = shallowRef("");
	watch(
		() => theme.isDark,
		() => {
			color.value = getComputedStyle(document.documentElement)
				.getPropertyValue("--color-text-muted")
				.trim();
		},
		{ immediate: true },
	);
	return color;
}

export const tooltipStyle = {
	backgroundColor: "#20242c",
	titleColor: "#ffffff",
	bodyColor: "#ffffff",
	cornerRadius: 8,
	bodyFont: { size: 12 },
	titleFont: { size: 12 },
	displayColors: false,
};
