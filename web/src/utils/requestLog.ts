/** One row of `GET /api/usage/request-logs`. */
export interface RequestLogEntry {
	id: number;
	timestamp: string;
	model: string | null;
	provider: string | null;
	account: string | null;
	promptTokens: number | null;
	completionTokens: number | null;
	status: string | null;
}

export type LogTone = "success" | "danger" | "pending" | "neutral";

/** This server stores `ok`. A database from 9router also has `FAILED 502` and `PENDING`. */
export function logTone(status: string | null): LogTone {
	if (!status) return "neutral";
	if (/pending/i.test(status)) return "pending";
	if (/fail|error/i.test(status)) return "danger";
	return /\bok\b/i.test(status) ? "success" : "neutral";
}

/** `DD-MM-YYYY HH:MM:SS` in the browser's time zone, so the column lines up. */
export function formatLogTime(timestamp: string): string {
	const time = new Date(timestamp);
	if (Number.isNaN(time.getTime())) return timestamp;
	const pad = (value: number) => String(value).padStart(2, "0");
	const date = [
		pad(time.getDate()),
		pad(time.getMonth() + 1),
		time.getFullYear(),
	];
	const clock = [time.getHours(), time.getMinutes(), time.getSeconds()];
	return `${date.join("-")} ${clock.map(pad).join(":")}`;
}
