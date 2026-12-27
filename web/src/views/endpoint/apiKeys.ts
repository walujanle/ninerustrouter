import { fmtCompactTokens } from "../../utils/formatTokens.ts";

export type LimitType = "usd" | "tokens";
export type LimitReset = "never" | "daily" | "weekly" | "monthly";

export interface KeyLimit {
	type: LimitType;
	value: number;
	reset: LimitReset;
}

export interface LimitStatus {
	expired: boolean;
	expiresAt: string | null;
	limit: KeyLimit | null;
	used?: number;
	ratio?: number;
	blocked?: boolean;
	resetsAt?: string | null;
}

export interface ApiKey {
	id: string;
	name: string;
	key: string;
	note: string | null;
	createdAt: string;
	isActive: boolean;
	access: { restricted: boolean; allow: string[] };
	limit: KeyLimit | null;
	expiresAt: string | null;
	limitStatus: LimitStatus | null;
}

export interface KeyForm {
	name: string;
	note: string;
	/** A `LimitType`, or `none`. A select gives plain strings. */
	limitType: string;
	limitValue: string;
	limitReset: string;
	/** `never`, a number of days from now, or `date`. */
	expiry: string;
	expiryDate: string;
}

/** `2026-12-31` in the browser's time zone, as a date input expects. */
function localDay(iso: string): string {
	const date = new Date(iso);
	const pad = (part: number) => String(part).padStart(2, "0");
	return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

export function formFromKey(key: ApiKey | null): KeyForm {
	return {
		name: key?.name ?? "",
		note: key?.note ?? "",
		limitType: key?.limit?.type ?? "none",
		limitValue: key?.limit ? String(key.limit.value) : "",
		limitReset: key?.limit?.reset ?? "monthly",
		expiry: key?.expiresAt ? "date" : "never",
		expiryDate: key?.expiresAt ? localDay(key.expiresAt) : "",
	};
}

function expiresAt(form: KeyForm, key: ApiKey | null, now: Date) {
	if (form.expiry === "never") return null;
	if (form.expiry !== "date") {
		return new Date(
			now.getTime() + Number(form.expiry) * 86_400_000,
		).toISOString();
	}
	if (key?.expiresAt && localDay(key.expiresAt) === form.expiryDate) {
		return key.expiresAt;
	}
	// The key works until the end of the chosen day.
	const end = new Date(`${form.expiryDate}T23:59:59.999`);
	if (Number.isNaN(end.getTime())) throw new Error("Choose an expiry date.");
	return end.toISOString();
}

/** The request body for a create or an update. Throws what to correct. */
export function payloadFromForm(
	form: KeyForm,
	key: ApiKey | null = null,
	now = new Date(),
) {
	const name = form.name.trim();
	if (!name) throw new Error("Enter a name.");
	let limit: KeyLimit | null = null;
	if (form.limitType !== "none") {
		const value = Number(form.limitValue);
		if (!(value > 0)) throw new Error("Enter a limit above zero.");
		if (form.limitType === "tokens" && !Number.isInteger(value)) {
			throw new Error("Enter a whole number of tokens.");
		}
		limit = {
			type: form.limitType as LimitType,
			value,
			reset: form.limitReset as LimitReset,
		};
	}
	return {
		name,
		note: form.note.trim() || null,
		limit,
		expiresAt: expiresAt(form, key, now),
	};
}

function amount(type: LimitType, value: number): string {
	return type === "usd"
		? `$${value.toFixed(2)}`
		: `${fmtCompactTokens(value)} tokens`;
}

const PERIODS: Record<LimitReset, string> = {
	never: "in total",
	daily: "today",
	weekly: "this week",
	monthly: "this month",
};

/** For example `$3.20 of $10.00 this month`. */
export function usageText(status: LimitStatus): string {
	if (!status.limit) return "";
	const { type, value, reset } = status.limit;
	return `${amount(type, status.used ?? 0)} of ${amount(type, value)} ${PERIODS[reset]}`;
}

/** Why the server refuses this key, or an empty string when it works. */
export function blockedReason(key: ApiKey): string {
	if (!key.isActive) return "Paused";
	if (key.limitStatus?.expired) return "Expired";
	return key.limitStatus?.blocked ? "Limit reached" : "";
}

/** What the key may call, as its button says it. */
export function modelsText({ access }: ApiKey): string {
	return access.restricted ? `Models (${access.allow.length})` : "All models";
}
