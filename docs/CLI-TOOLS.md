# CLI-Tool Writers

ninerustrouter ships three CLI-tool writers: **Codex**, **Claude Code**, **Hermes Agent**. Each mutates files in the user's real home directory, so each is local-only guarded and serialises writes per resolved path.

All three live under `/api/cli-tools/` — `codex-settings`, `claude-settings`, `hermes-settings`, each GET/POST/DELETE. Handlers are in `crates/router-server/src/routes/cli_tools.rs`.

## Codex

The terminal Quick Setup suggests `cx/gpt-6.3-astra`.

Writes `~/.codex/config.toml` and `~/.codex/auth.json`.

- TOML is edited with `toml_edit`, so unknown keys and comments survive. A parse/serialize round-trip through a plain TOML value destroys both.
- Sets `model`, `model_provider = "9router"`, `[model_providers.9router]` with `name = "NineRustRouter"`, `base_url` (normalised to end in `/v1`), `wire_api = "responses"`, `http_headers.Authorization`; plus `agents.default_subagent_model`, which falls back to `model` when `subagentModel` is absent.
- GET reports `has9Router` by looking for `model_provider = "9router"` or the `[model_providers.9router]` table.
- DELETE removes only the 9router fields, plus `OPENAI_API_KEY` and `auth_mode` from `auth.json` (removing the file when nothing else is left in it).
- The wire identifiers stay `9router` — `model_provider = "9router"` and the `[model_providers.9router]` table — because an already-configured Codex CLI reads them back; only the provider's display `name` is `"NineRustRouter"`. POST deletes the legacy `agents.subagent` key before writing `agents.default_subagent_model`; DELETE removes both.

POST writes the API key only to `config.toml`, as a static `Authorization` header. DELETE also cleans `auth.json`, where older versions stored the key.

## Claude Code

Writes `~/.claude/settings.json` and `~/.claude.json` (`mcpServers`).

- A trailing comma is accepted when reading. The file is written back as plain JSON.
- Checks for the `claude` binary with `which`, falling back to a settings-file existence check.
- The `exa` MCP entry is a single inlined constant (`https://mcp.exa.ai/mcp`); `write_claude_json_mcp` merges or removes it and leaves the rest of `~/.claude.json` alone.
- POST merges `env` and sets `hasCompletedOnboarding`. A posted value replaces the stored one, and an empty value removes its key. The auto-compact window and the Exa entry change only when the request carries them. Key order is kept.
- DELETE removes `ANTHROPIC_BASE_URL`, `ANTHROPIC_AUTH_TOKEN`, the four `ANTHROPIC_DEFAULT_*_MODEL` keys, `API_TIMEOUT_MS` and `CLAUDE_CODE_AUTO_COMPACT_WINDOW`, dropping the `env` object when it empties.

### The doubled `/v1` prefix, and GET detection

Claude Code appends `/v1/messages` to whatever `ANTHROPIC_BASE_URL` holds, and the writer normalises
that URL to end in `/v1`, so the client requests `POST /v1/v1/messages`. The LLM API is mounted at
`/v1`, `/v1/v1` and `/api/v1` through one `llm_api(prefix)` helper, so the doubled prefix reaches the
same handlers; dropping any of the three makes a configured Claude Code report the selected model as
unavailable.

GET reports `has9Router` when `env.ANTHROPIC_BASE_URL` is present, and `exaMcpEnabled` when
`~/.claude.json` carries an `mcpServers.exa` entry.

## Hermes Agent

Writes `~/.hermes/config.yaml` and `~/.hermes/.env`.

- `config.yaml` carries `model:` (default/provider/base_url/api_key), an optional `delegation:` block, and an `auxiliary:` block of per-role entries — all with `provider: "custom"`.
- `~/.hermes/.env` carries `OPENAI_API_KEY=`.
- Editing is regex-based on purpose. Routing the file through a YAML serializer would reorder keys and strip comments from a file the user also hand-edits; use the `regex` crate, never a YAML library.
- POST takes a `selections` array of `{role, model}` (a bare `model` is the older single-role shape) and requires a `default` role. Roles other than `default` and `delegation` become `auxiliary` entries.
- `has9Router` is true when a block has `provider: "custom"` and a `base_url` pointing at `localhost`, `127.0.0.1`, `[::1]`, `0.0.0.0` or the active local address and port.
- DELETE removes the `model:` and `delegation:` blocks and every `auxiliary` role whose provider is `custom`.
- A role is used as a YAML key and inside a pattern, so the endpoint accepts only `[A-Za-z0-9_]` and the code escapes it with `regex::escape`.

## Shared helpers

- Install probe (`which`-style), `dirs`-crate path resolution with a `HOME` override for tests.
- `/v1` normalisation of the base URL.
- A file that exists but cannot be read or parsed is left alone and the request fails with the reason. A writer never treats it as empty.
- Writes go to a temporary file that then replaces the original, so a crash cannot leave half a file. Symlinks and permissions are kept.
- Per-path `tokio::Mutex` keyed by resolved path, so two concurrent writes to the same file serialise.

## Frontend

One card per tool (`ClaudeToolCard.vue`, `CodexToolCard.vue`, `HermesToolCard.vue`) under `web/src/views/cli-tools/components/`. They share `useCliTool.ts` (load, apply, reset) and `ToolSetupCard.vue` (status, endpoint, key, buttons). `ModelField.vue`, `BaseUrlSelect.vue` and `ApiKeySelect.vue` are the inputs. `cliEndpointPresets.ts` stores presets in the browser, `claudeModels.ts` lists the Claude model slots and `codexConfig.ts` builds the Codex preview.

Keep the storage keys stable so a user's browser presets survive: `9router.cliToolEndpointPresets` and `9router.cliToolApiKeyPresets` (change events `9router:endpoint-presets-changed` and `9router:api-key-presets-changed`).

`BaseUrlSelect.vue` and `cliEndpointPresets.ts` use `localEndpoint()` in `src/constants/config.ts`. A dashboard opened at a numeric IPv4 or IPv6 address uses that origin. For DNS names the local preset uses `127.0.0.1` and the page port, defaulting to 20129. `web/src/utils/knownEndpoint.ts` checks the parsed loopback host or the current dashboard origin.

## Guarding

Every handler needs the local-only guard, because they mutate the user's real dotfiles. In `crates/router-server/src/auth/guard.rs`, `LOCAL_ONLY_PATHS` holds `/api/auth/reset-password` and the three `cli-tools/*-settings` routes, and `/api/cli-tools` is part of the protected API prefix list.
