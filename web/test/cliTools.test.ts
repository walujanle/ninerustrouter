import assert from "node:assert/strict";
import test from "node:test";

import { matchKnownEndpoint } from "../src/utils/knownEndpoint.ts";
import { maskKey } from "../src/utils/maskKey.ts";
import { setContextMarker } from "../src/views/cli-tools/components/claudeModels.ts";
import { readCodexConfig } from "../src/views/cli-tools/components/codexConfig.ts";

test("the 1M marker is added once and removed cleanly", () => {
	assert.equal(setContextMarker("cx/gpt-5", true), "cx/gpt-5[1m]");
	assert.equal(setContextMarker("cx/gpt-5[1m]", true), "cx/gpt-5[1m]");
	assert.equal(setContextMarker("cx/gpt-5[1m][1M]", false), "cx/gpt-5");
	assert.equal(setContextMarker("", true), "");
});

test("the Codex form reads only the active provider", () => {
	const config = `model = "cx/gpt-5" # main
model_provider = "9router"

[model_providers.other]
base_url = "https://other.example/v1"

[model_providers.9router]
base_url = 'http://127.0.0.1:20129/v1'

[model_providers.9router.http_headers]
Authorization = "Bearer sk-1"

[agents]
default_subagent_model = "cx/mini"
`;
	assert.deepEqual(readCodexConfig(config), {
		model: "cx/gpt-5",
		subagentModel: "cx/mini",
		baseUrl: "http://127.0.0.1:20129/v1",
		apiKey: "sk-1",
	});
	assert.deepEqual(readCodexConfig(null), {
		model: "",
		subagentModel: "",
		baseUrl: "",
		apiKey: "",
	});
});

test("a host that only contains localhost is not this server", () => {
	assert.equal(matchKnownEndpoint("http://127.0.0.1:20129/v1"), true);
	assert.equal(matchKnownEndpoint("https://localhost.evil.example/v1"), false);
	assert.equal(matchKnownEndpoint("not a url"), false);
});

test("a masked key never shows the whole secret", () => {
	assert.equal(maskKey("sk-abcdefghijkl"), "sk-••••••••ijkl");
	assert.equal(maskKey("short"), "••••••••");
});
