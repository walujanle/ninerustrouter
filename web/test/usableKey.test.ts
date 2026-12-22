import assert from "node:assert/strict";
import { test } from "node:test";

import { pickUsableKey } from "../src/utils/usableKey.ts";

const limit = { type: "usd", value: 5, reset: "daily" };

test("skips keys that cannot be used", () => {
	const keys = [
		{ key: "paused", isActive: false },
		{ key: "expired", limitStatus: { expired: true } },
		{ key: "spent", limit, limitStatus: { blocked: true } },
	];
	assert.equal(pickUsableKey(keys), "");
	assert.equal(pickUsableKey([...keys, { key: "good" }]), "good");
});

test("prefers a key without a model list, then one without a budget", () => {
	const restricted = { key: "restricted", access: { restricted: true } };
	const budget = { key: "budget", limit };
	const plain = { key: "plain", limit: null };
	assert.equal(pickUsableKey([restricted, budget, plain]), "plain");
	assert.equal(pickUsableKey([restricted, budget]), "budget");
	assert.equal(pickUsableKey([restricted]), "restricted");
});
