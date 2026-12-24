import assert from "node:assert/strict";
import test from "node:test";

import { formatLogTime, logTone } from "../src/utils/requestLog.ts";

test("statuses from both servers get the right tone", () => {
	assert.equal(logTone("ok"), "success");
	assert.equal(logTone("200 OK"), "success");
	assert.equal(logTone("FAILED 502"), "danger");
	assert.equal(logTone("PENDING"), "pending");
	assert.equal(logTone("token"), "neutral");
	assert.equal(logTone(null), "neutral");
});

test("a log time has a fixed width in local time", () => {
	const local = new Date(2026, 0, 5, 4, 3, 2);
	assert.equal(formatLogTime(local.toISOString()), "05-01-2026 04:03:02");
	assert.equal(formatLogTime("not a date"), "not a date");
});
