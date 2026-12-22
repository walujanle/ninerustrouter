import { useSettingsStore } from "@/stores/settings";

export const AUTO_PING_TOOLTIP =
	"Sends a tiny gpt-5.6-terra request when the 5-hour Codex window resets, so the next window starts at once. Uses a little quota.";

/** Codex accounts that start their next 5-hour window on their own. */
export function useAutoPing() {
	const settingsStore = useSettingsStore();

	return {
		canAutoPing: (connection: { provider?: string; authType?: string }) =>
			connection.provider === "codex" && connection.authType === "oauth",
		isAutoPinged: (id: string): boolean =>
			settingsStore.settings?.codexAutoPing?.connections?.[id] === true,
		setAutoPing: (id: string, on: boolean) =>
			settingsStore.patchSettingsEntry(
				"codexAutoPing",
				"connections",
				(connections) => ({ ...connections, [id]: on }),
			),
	};
}
