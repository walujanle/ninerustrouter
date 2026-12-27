import { shallowRef, watch } from "vue";
import { useThemeStore } from "@/stores/theme";

export function hexToRgba(hex: string, alpha: number) {
	const n = Number.parseInt(hex.slice(1), 16);
	return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`;
}

// The canvas does not inherit CSS changes after the chart has been drawn. Each chart shows one series,
// so its axis names the bars and the brand colour is enough.
export function useChartColors() {
	const theme = useThemeStore();
	const tickColor = shallowRef("");
	const seriesColor = shallowRef("");
	watch(
		() => theme.isDark,
		() => {
			const style = getComputedStyle(document.documentElement);
			tickColor.value = style.getPropertyValue("--color-text-muted").trim();
			seriesColor.value = style.getPropertyValue("--color-brand-500").trim();
		},
		{ immediate: true },
	);
	return { tickColor, seriesColor };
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
