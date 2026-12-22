import assert from "node:assert/strict";
import test from "node:test";

import { dashboardRedirect } from "../src/utils/redirect.ts";

test("only a dashboard path is followed after signing in", () => {
	assert.equal(
		dashboardRedirect("/dashboard/usage?tab=logs"),
		"/dashboard/usage?tab=logs",
	);
	assert.equal(dashboardRedirect("/dashboard"), "/dashboard");
	for (const bad of [
		undefined,
		["/dashboard/usage"],
		"https://evil.example/dashboard",
		"//evil.example",
		"/dashboard.evil.example",
		"/login",
	]) {
		assert.equal(dashboardRedirect(bad), "/dashboard");
	}
});
