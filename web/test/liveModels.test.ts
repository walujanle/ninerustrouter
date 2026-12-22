import assert from "node:assert/strict";
import test from "node:test";

import { liveModelCaps } from "../src/utils/liveModels.ts";

test("a provider row becomes the capability shape the badges read", () => {
	const caps = liveModelCaps({
		id: "new",
		isVL: true,
		isReasoning: false,
		contextLength: 1000,
		maxOutputTokens: 10,
		thinking_levels: ["low"],
	});
	assert.deepEqual(caps, {
		vision: true,
		search: false,
		reasoning: false,
		contextWindow: 1000,
		maxOutput: 10,
		thinkingLevels: ["low"],
	});
});

test("a committed row carries no live capabilities", () => {
	assert.equal(liveModelCaps({ id: "a", name: "A" }), null);
	assert.equal(liveModelCaps(undefined), null);
});
