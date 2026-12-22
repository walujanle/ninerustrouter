import assert from "node:assert/strict";
import test from "node:test";
import { splitConsoleLine } from "../src/utils/consoleLine.ts";

test("a line splits into time, tag and message without losing text", () => {
	assert.deepEqual(splitConsoleLine("[9:05:07] > [TOKEN] refresh failed"), {
		time: "[9:05:07] ",
		symbol: "> ",
		context: "[TOKEN]",
		message: " refresh failed",
	});
	assert.equal(splitConsoleLine("[ProxyFetch] direct").context, "[ProxyFetch]");
	for (const line of ["", "plain", "[1] not a tag", "a [TAG] later\nline"]) {
		assert.equal(Object.values(splitConsoleLine(line)).join(""), line);
	}
});
