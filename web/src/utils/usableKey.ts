import { get } from "./api.ts";

export interface StoredKey {
	key: string;
	isActive?: boolean;
	access?: { restricted?: boolean };
	limit?: unknown;
	limitStatus?: { expired?: boolean; blocked?: boolean } | null;
}

/** A key that works now. One without a budget or a model list goes first. */
export function pickUsableKey(keys: StoredKey[]): string {
	const usable = keys.filter(
		({ isActive, limitStatus }) =>
			isActive !== false && !limitStatus?.expired && !limitStatus?.blocked,
	);
	const open = usable.filter(({ access }) => !access?.restricted);
	return (open.find(({ limit }) => !limit) ?? open[0] ?? usable[0])?.key ?? "";
}

/** The key the dashboard's own requests use, or empty when there is none. */
export async function loadUsableKey(): Promise<string> {
	try {
		const { keys = [] } = (await get("/api/keys")) as { keys?: StoredKey[] };
		return pickUsableKey(keys);
	} catch {
		// Without a key a request still works while keys are optional.
		return "";
	}
}
