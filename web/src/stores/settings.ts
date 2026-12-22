import { defineStore } from "pinia";

import { CLIENT_STORE_TTL_MS } from "@/constants/config";
import { get, patch } from "@/utils/api";
import { attempt } from "@/utils/attempt";

let inflight: Promise<Record<string, any> | null> | null = null;

/**
 * Server settings blob, cached for `CLIENT_STORE_TTL_MS` and coalesced across
 * concurrent callers.
 */
export const useSettingsStore = defineStore("settings", {
	state: () => ({
		settings: null as Record<string, any> | null,
		loading: false,
		error: null as string | null,
		lastFetched: 0,
	}),
	actions: {
		invalidate() {
			this.lastFetched = 0;
		},
		async fetchSettings({
			force = false,
		} = {}): Promise<Record<string, any> | null> {
			if (
				!force &&
				this.settings &&
				Date.now() - this.lastFetched < CLIENT_STORE_TTL_MS
			) {
				return this.settings;
			}
			if (inflight) return inflight;

			this.loading = true;
			this.error = null;
			inflight = (async () => {
				try {
					const data = (await get("/api/settings")) as Record<string, any>;
					this.settings = data;
					this.lastFetched = Date.now();
					return data;
				} catch (e) {
					this.error = (e as Error).message || "Failed to fetch settings";
					return null;
				} finally {
					this.loading = false;
					inflight = null;
				}
			})();
			return inflight;
		},
		/** Save settings. A failure shows a toast and returns false. */
		async patchSettings(patchBody: Record<string, any>): Promise<boolean> {
			return attempt("Could not save settings.", async () => {
				const updated = (await patch("/api/settings", patchBody)) as Record<
					string,
					any
				>;
				this.merge(updated);
			});
		},
		/** Merge, not replace: PATCH omits GET-only fields such as hasPassword. */
		merge(changes: Record<string, any>) {
			this.settings = { ...this.settings, ...changes };
			this.lastFetched = Date.now();
		},
		/**
		 * Change a keyed setting such as `comboStrategies`. The server replaces the
		 * whole map, so it is read again first, and nothing is written when that
		 * read fails.
		 */
		async patchSettingsMap(
			field: string,
			change: (map: Record<string, any>) => Record<string, any>,
		): Promise<boolean> {
			return attempt("Could not save settings.", async () => {
				const current = (await get("/api/settings", {
					cache: "no-store",
				})) as Record<string, any>;
				const updated = (await patch("/api/settings", {
					[field]: change({ ...current[field] }),
				})) as Record<string, any>;
				this.settings = { ...current, ...updated };
				this.lastFetched = Date.now();
			});
		},
		/** Change one entry of a keyed setting. An empty entry is removed. */
		patchSettingsEntry(
			field: string,
			key: string,
			change: (entry: Record<string, any>) => Record<string, any>,
		): Promise<boolean> {
			return this.patchSettingsMap(field, (map) => {
				const entry = change({ ...map[key] });
				if (Object.keys(entry).length > 0) map[key] = entry;
				else delete map[key];
				return map;
			});
		},
	},
});
