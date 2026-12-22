import assert from "node:assert/strict";
import test from "node:test";

import {
	type ApiKey,
	blockedReason,
	formFromKey,
	payloadFromForm,
	usageText,
} from "../src/views/endpoint/apiKeys.ts";

const key: ApiKey = {
	id: "1",
	name: "ci",
	key: "sk-1",
	note: null,
	createdAt: "2026-12-01T00:00:00.000Z",
	isActive: true,
	access: { restricted: false, allow: [] },
	limit: { type: "usd", value: 10, reset: "monthly" },
	expiresAt: "2027-01-15T12:30:00.000Z",
	limitStatus: null,
};
const { name, note, limit, expiresAt } = key;

test("saving an unchanged key changes nothing", () => {
	assert.deepEqual(payloadFromForm(formFromKey(key), key), {
		name,
		note,
		limit,
		expiresAt,
	});
});

test("a new key has no limit and no expiry", () => {
	const form = { ...formFromKey(null), name: " laptop ", note: " mine " };
	assert.deepEqual(payloadFromForm(form), {
		name: "laptop",
		note: "mine",
		limit: null,
		expiresAt: null,
	});
});

test("an expiry is days from now or the end of a local day", () => {
	const now = new Date("2026-12-23T00:00:00.000Z");
	const form = { ...formFromKey(null), name: "a" };
	assert.equal(
		payloadFromForm({ ...form, expiry: "7" }, null, now).expiresAt,
		"2026-12-30T00:00:00.000Z",
	);
	const end = new Date(
		payloadFromForm({ ...form, expiry: "date", expiryDate: "2027-02-03" })
			.expiresAt ?? "",
	);
	assert.deepEqual([end.getDate(), end.getHours()], [3, 23]);
});

test("a wrong value is refused with what to correct", () => {
	const form = { ...formFromKey(null), name: "a" };
	assert.throws(() => payloadFromForm({ ...form, name: " " }), /name/);
	assert.throws(
		() => payloadFromForm({ ...form, limitType: "usd", limitValue: "0" }),
		/above zero/,
	);
	assert.throws(
		() => payloadFromForm({ ...form, limitType: "tokens", limitValue: "1.5" }),
		/whole number/,
	);
	assert.throws(() => payloadFromForm({ ...form, expiry: "date" }), /date/);
});

test("usage and the reason a key is refused read as plain text", () => {
	const limitStatus = {
		expired: false,
		expiresAt: null,
		limit: { type: "tokens", value: 2_000_000, reset: "daily" } as const,
		used: 2_000_000,
		ratio: 1,
		blocked: true,
	};
	assert.equal(usageText(limitStatus), "2.0M tokens of 2.0M tokens today");
	assert.equal(blockedReason({ ...key, limitStatus }), "Limit reached");
	assert.equal(blockedReason({ ...key, isActive: false }), "Paused");
	assert.equal(blockedReason(key), "");
});
