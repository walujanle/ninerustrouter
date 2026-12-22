/** Enough of a key to recognise it, never the whole secret. */
export function maskKey(key: string): string {
	return key.length > 10
		? `${key.slice(0, 3)}••••••••${key.slice(-4)}`
		: "••••••••";
}
