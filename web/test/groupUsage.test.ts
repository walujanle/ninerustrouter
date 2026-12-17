import assert from "node:assert/strict";
import test from "node:test";
import { groupUsage } from "../src/utils/groupUsage.ts";

const models = {
	first: {
		rawModel: "Small",
		provider: "B",
		requests: 1,
		cost: 5,
		promptTokens: 6,
		cachedTokens: 2,
		completionTokens: 4,
		lastUsed: "2026-02-01",
	},
	second: {
		rawModel: "Small",
		provider: "A",
		requests: 2,
		cost: 2,
		promptTokens: 10,
		lastUsed: "2026-01-01",
	},
	third: {
		rawModel: "Large",
		provider: "C",
		requests: 4,
		cost: 6,
		completionTokens: 20,
	},
};

test("usage sorts by combined group costs and apportions cached tokens only once", () => {
	const groups = groupUsage(
		models,
		{ first: 1, second: 2 },
		"rawModel",
		"totalCost",
		"desc",
	);
	assert.equal(groups[0].groupKey, "Small");
	assert.deepEqual(groups[0].summary, {
		requests: 3,
		pending: 3,
		promptTokens: 16,
		cachedTokens: 2,
		completionTokens: 4,
		totalTokens: 20,
		totalCost: 7,
		inputCost: 4,
		cachedCost: 1,
		outputCost: 2,
		lastUsed: "2026-02-01",
	});
	assert.equal(
		groupUsage(models, {}, "rawModel", "outputCost", "desc")[0].groupKey,
		"Large",
	);
});

test("usage sorts details by provider without mutating source rows", () => {
	const groups = groupUsage(models, {}, "rawModel", "provider", "asc");
	assert.deepEqual(
		groups[0].items.map((item) => item.provider),
		["A", "B"],
	);
	assert.equal("pending" in models.first, false);
	assert.deepEqual(
		groupUsage(undefined, {}, "accountName", "requests", "asc"),
		[],
	);
});
