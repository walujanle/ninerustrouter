/** What a provider grid sorts by. */
export interface SortableCard {
	info: { name?: string; priority?: number; noAuth?: boolean };
	stats: { allDisabled: boolean; hasActiveConnection: boolean };
}

const isReady = ({ info, stats }: SortableCard) =>
	!stats.allDisabled && Boolean(info.noAuth || stats.hasActiveConnection);

/** Providers that can serve a request now, then catalog priority, then name. */
export function sortProviderCards<T extends SortableCard>(cards: T[]): T[] {
	return [...cards].sort(
		(a, b) =>
			Number(isReady(b)) - Number(isReady(a)) ||
			(a.info.priority ?? 999) - (b.info.priority ?? 999) ||
			(a.info.name || "").localeCompare(b.info.name || ""),
	);
}

/** Extract error code from an error message (401, 429, 503…). */
export function getErrorCode(
	lastError: string | null | undefined,
): string | null {
	if (!lastError) return null;
	const match = lastError.match(/\b([45]\d{2})\b/);
	return match ? match[1] : "ERR";
}
