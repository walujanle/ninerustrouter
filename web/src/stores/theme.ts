import { defineStore } from "pinia";

import { THEME_CONFIG } from "@/constants/config";

/**
 * Theme store. Persists to localStorage under the `theme` key in the
 * `{state:{theme}}` envelope. The pre-paint script reads that
 * exact shape, so the envelope must not change.
 */
export const useThemeStore = defineStore("theme", {
	state: () => ({
		theme: THEME_CONFIG.defaultTheme,
		isDark: false,
	}),
	actions: {
		applyTheme() {
			this.isDark =
				this.theme === "dark" ||
				(this.theme === "system" &&
					window.matchMedia("(prefers-color-scheme: dark)").matches);
			document.documentElement.classList.toggle("dark", this.isDark);
		},
		persist() {
			try {
				localStorage.setItem(
					THEME_CONFIG.storageKey,
					JSON.stringify({ state: { theme: this.theme } }),
				);
			} catch {
				// The theme still applies for this page when storage is blocked.
			}
		},
		setTheme(theme: "light" | "dark" | "system") {
			this.theme = theme;
			this.applyTheme();
			this.persist();
		},
		toggleTheme() {
			this.setTheme(this.isDark ? "light" : "dark");
		},
		initTheme() {
			try {
				const raw = localStorage.getItem(THEME_CONFIG.storageKey);
				const saved = raw && JSON.parse(raw)?.state?.theme;
				if (saved === "light" || saved === "dark" || saved === "system") {
					this.theme = saved;
				}
			} catch {
				// Keep the default when storage is blocked or the value is invalid.
			}
			this.applyTheme();
		},
	},
});
