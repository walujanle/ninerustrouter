import assert from "node:assert/strict";
import test from "node:test";
import { sortProviderCards } from "../src/utils/providerCards.ts";

const card = (
	name: string,
	{
		active = false,
		disabled = false,
		noAuth = false,
		priority = undefined,
	} = {},
) => ({
	info: { name, noAuth, priority },
	stats: { hasActiveConnection: active, allDisabled: disabled },
});

test("usable providers come first, then priority, then name", () => {
	const cards = [
		card("Unconfigured", { priority: 1 as any }),
		card("Zed", { active: true }),
		card("Turned off", { noAuth: true, disabled: true }),
		card("Free", { noAuth: true }),
		card("Main", { active: true, priority: 5 as any }),
	];
	const order = sortProviderCards(cards).map((c) => c.info.name);
	assert.deepEqual(order, [
		"Main",
		"Free",
		"Zed",
		"Unconfigured",
		"Turned off",
	]);
	assert.equal(
		cards[0].info.name,
		"Unconfigured",
		"the input is not reordered",
	);
});
