# CODEBASE-MAP.md

A file-level index of the ninerustrouter repository: what each crate and module owns, where the
entry points are, and how the pieces connect. It is a map, not a replacement for the design
docs — `docs/PLAN.md` is still the architecture record, and `AGENTS.md` holds the editing
rules. Use this when you know roughly what you want to change and need the exact file. It lists
files, not symbols; search the file for those.

See `PROJECT_VERSION` for the release and `Cargo.toml` for the compiler floor.

## The two hard constraints

Everything below is shaped by two contracts. Violating either is a bug even when the code
"works".

1. **Port 20129.** Default. `resolve_port`/`resolve_host` in `router-server/src/state.rs`, overridable
   by `-p`/`-H` or `PORT`/`HOSTNAME`.
2. **The SQLite file is shared with 9router, schema byte-identical.** Tables, column order, types,
   defaults, indexes and the PRAGMA set must match byte for byte. A row ninerustrouter does not
   recognise is left untouched, never deleted.

Two byte-level rules fall out of (2) and apply across `router-db` and the wire layers:

- **JSON columns are byte-compared.** `serde_json` runs with `preserve_order`; values are built as
  `Value`; insertion order is preserved; an absent/`undefined` field becomes `null` **with the key
  kept** (`JSON.stringify(v ?? null)`). Only `null`/`false`/`0`/`""` are falsy.
- **Timestamps are UTC RFC 3339 with milliseconds and a trailing `Z`**
  (`router_db::time::to_iso`), compared as strings. The one exception is
  `usageDaily.dateKey`, which is **local** `YYYY-MM-DD`. The two columns use different clocks on
  purpose.

## Repo at a glance

```
crates/
  router-db/       SQLite: schema, migrations, repos. The shared-schema boundary. No HTTP, no registry.
  router-sse/      Registry data, translators, executors, chat pipeline, modality cores. Outbound HTTP.
  router-server/   axum: /v1* LLM surface, dashboard /api/*, auth, OAuth flows, CLI-tool writers, static assets.
  ninerustrouter/      bin: clap (serve | start | stop | backup | update-check) + interactive TUI.
web/               Vue 3 + Vite + Tailwind v4 + Biome dashboard, built into the binary.
scripts/           set-version.mjs, extract-changelog.mjs (release helpers).
docs/              Design docs. Start at docs/PLAN.md.
```

Dependency direction is one-way: `ninerustrouter` (bin) → `router-server` → `router-sse` →
`router-db`. `router-db` holds no registry knowledge (pricing and catalog are injected), which is
what keeps the graph acyclic.

## The request path

```
client → router-server/routes/v1.rs
           → router-sse/handlers/chat.rs        (auth, combo/fusion/capacity dispatch, account loop)
             → router-sse/handlers/chat_core.rs (format+transport resolution, token-saver, executor call)
               → router-sse/executors/*          (upstream HTTP, retry, URL fallback)
                 → response split:
                     chat_core/streaming.rs      live SSE
                     chat_core/non_streaming.rs  whole JSON body
                     chat_core/sse_to_json.rs    forced-streaming provider, JSON client
```

Format translation sits inside that path: `translator/` converts the client body to the target
wire format before the executor call and converts streamed chunks back on the way out.
`providers/registry.json` and `catalog/catalog.json` supply the routing identity, capabilities and
pricing that the pipeline resolves against.

---

## crate `router-db` — SQLite persistence

Declarative schema, versioned migrations plus additive sync, a small connection pool, and one repo
module per table group. This crate is the shared-schema boundary: it must stay byte-compatible with
9router.

| File | Purpose |
|---|---|
| `src/lib.rs` | Crate root: module declarations and public re-exports. |
| `src/schema.rs` | Declarative, byte-identical table/index definitions and the PRAGMA sets. Column order is load-bearing. |
| `src/migrations.rs` | Versioned migration chain, additive schema sync (never drops/renames), pre-change backup gate at boot. |
| `src/driver.rs` | Connection pool: PRAGMA set, `BEGIN IMMEDIATE` write transactions, busy retry, periodic WAL checkpoint. |
| `src/paths.rs` | Data-directory resolution and the fixed filesystem layout shared with 9router. |
| `src/time.rs` | Timestamp and date-key helpers matching JavaScript byte-for-byte. |
| `src/json_col.rs` | JSON-in-TEXT helpers enforcing `JSON.stringify(v ?? null)`. |
| `src/kv_store.rs` | Scoped key/value access over the single `kv` table (composite PK). |
| `src/meta_store.rs` | Key/value access over the `_meta` table. |
| `src/identity.rs` | Machine identity and API-key derivation reproduced exactly so existing keys stay valid. Byte-critical: a wrong byte changes every client's key. |
| `src/backup.rs` | Lite safety backups taken before a schema change, plus mtime-based pruning. |
| `src/export.rs` | Configuration export and restore. Payload shape and field order are a frontend contract. A scoped export carries only the API-key connections of named providers. |
| `src/stats.rs` | Process-global live-request state (pending counts, error marker, connection cache) behind one `OnceLock`. |
| `src/config_cache.rs` | One `Arc<ConfigSnapshot>` per connection pool for the tables the chat path reads on every request. Dropped by the SQLite update hook and by a 2 s TTL. |
| `src/error.rs` | Error type for the persistence layer. |
| `src/repos/mod.rs` | Lists the repository modules, one per table group. |
| `src/repos/settings.rs` | The `settings` singleton; `DEFAULT_SETTINGS` declares every stored key and its order. |
| `src/repos/thinking.rs` | The `thinkingCache` table: encrypted provider reasoning with a seven-day lifetime and a size cap. Every failure is a miss. |
| `src/repos/aliases.rs` | Model aliases, custom models and disabled models over `kv` scopes. |
| `src/repos/api_keys.rs` | The `apiKeys` table: CRUD, the validity check, and the access record the LLM API reads per request. |
| `src/repos/key_limits.rs` | Usage limit, reset period and expiry of an API key: parsing, the period boundaries, and the usage counted against it. |
| `src/repos/combos.rs` | The `combos` table; `models` is JSON-in-TEXT on every path. |
| `src/repos/connections.rs` | The `providerConnections` table: fixed columns plus a free-form `data` blob, with create-time dedup. |
| `src/repos/nodes.rs` | The `providerNodes` table. |
| `src/repos/pricing.rs` | User pricing overrides in the `pricing` kv scope; built-in catalog injected as `&Value`. |
| `src/repos/provider_catalogs.rs` | Saved provider model lists in the `providerModels` kv scope, dropped when the account behind one changes. |
| `src/repos/proxy_pools.rs` | The `proxyPools` table. |
| `src/repos/quota_tracker.rs` | ninerustrouter-only auto quota tracker: pure decision logic plus its own auto-disable marker. |
| `src/repos/usage.rs` | Usage tracking: the hot save path (dedup + history + daily aggregate + lifetime counter) and all stats/chart/log reads. |

**Tables and their owners.** `_meta` → `meta_store.rs` (also stamped by `migrations.rs`, written by
`repos/usage.rs`); `settings` → `repos/settings.rs`; `providerConnections` → `repos/connections.rs`
(plus `repos/quota_tracker.rs`, `export.rs`, `stats.rs`); `providerNodes` → `repos/nodes.rs`;
`proxyPools` → `repos/proxy_pools.rs`; `apiKeys` → `repos/api_keys.rs`; `combos` → `repos/combos.rs`;
`kv` → `kv_store.rs` with scopes owned by `repos/aliases.rs`, `repos/pricing.rs` and
`repos/provider_catalogs.rs`; `thinkingCache` → `repos/thinking.rs`;
`usageHistory` / `usageDaily` / `requestDetails` → `repos/usage.rs`. `requestDetails` and
`thinkingCache` are excluded from lite backups by `backup.rs::BACKUP_EXCLUDE_TABLES`.

**Row mappers** (`row_to_conn`, `row_to_node`, `row_to_pool`, `export_db`) spread the `data` blob
first, then overlay the fixed columns — a fixed column wins a name clash but keeps the blob key's
position.

---

## crate `router-sse` — the routing engine

The engine takes parsed JSON and credentials and returns values or byte streams, leaving status
mapping, route wiring and scheduler lifecycle to `router-server`. It is the largest crate and is
best read in five parts.

### 1. Registry and catalog — routing identity, capabilities, pricing

Two committed JSON files parsed once into `LazyLock` tables, plus the lookup modules. No
HTTP. `registry.json` is the source of truth for providers/models; `catalog.json` for capabilities
and pricing. Both are edited directly — never duplicate the data in Rust.

| File | Purpose |
|---|---|
| `src/providers/registry.json` | Committed registry dump: providers, transports, per-alias model lists, OAuth and media config. The `providers` map is the **built** transport the executors read; an entry's own `transport` block is the source it is built from, so an edit belongs in both. |
| `src/providers/registry.rs` | Parses `registry.json` once into `REGISTRY` plus alias/id/models indexes; the per-request lookup surface. |
| `src/providers/model.rs` | Typed shapes for a registry entry's model rows and transport blocks. |
| `src/providers/lookup.rs` | Model-string parsing and per-model lookups (validity, target format, upstream id, thinking suffix). |
| `src/providers/service.rs` | Per-request provider resolution: body-shape format detection, target format, transport matching. |
| `src/providers/normalize.rs` | Canonicalizes a user-typed provider id and provider-specific-data blob. |
| `src/providers/overrides.rs` | Validates and reads the per-provider user header overrides stored in `settings.providerOverrides`. |
| `src/providers/ui.rs` | JSON projection of the registry for the dashboard. |
| `src/providers/shared.rs` | Shared provider constants; Anthropic beta-flag selection/merge. |
| `src/providers/mod.rs` | Module wiring and public re-exports. |
| `src/catalog/catalog.json` | Committed capability + pricing catalog: defaults, exact/pattern caps, model and pattern pricing. |
| `src/catalog/catalog.rs` | Resolves capabilities, thinking levels and pricing from `catalog.json`, with a synced-catalog hook and cost math. |
| `src/catalog/mod.rs` | Module wiring and public re-exports. |
| `src/constants.rs` | Fixed thinking-signature blobs and the Claude Code system prompt, copied verbatim. |
| `src/credentials.rs` | The credential view carried through translation into every executor. |
| `src/runtime_config.rs` | Code-owned runtime constants: statuses, TTLs, timeouts, retry table, media-fetch limits, image signatures. |

**Capability and pricing lookups are memoised.** A model missing from the exact tables walks every
glob pattern, and one request resolves capabilities several times. The capability memo is keyed by a
source generation that `set_catalog_source` and `invalidate_catalog` bump, so an answer from before
a catalog sync is never served after it. The sync computes its baseline with
`capabilities_without_catalog_source`, so requests running at the same time keep the synced data.

### 2. Translator — wire-format conversion

A pair-keyed registry plus a "concerns" library of format-agnostic helpers. Requests and streaming
responses pivot through OpenAI Chat: a `source:target` pair with a direct registered function wins
(lossless), otherwise the body goes source → openai → target. Response routing is keyed
`(provider_format, client_format)` and selected by `translate_response(target_format, source_format, …)`.
Whole-format conversion lives in `request/` and `response/`; everything cross-cutting (tool-call id
hygiene, usage folding, finish-reason spelling, modality stripping, image prefetch, param stripping)
lives in `concerns/` and is called by the pipeline.

Note: `formats.rs` defines wire-format constants for the whole family the pipeline can see
(including gemini and codex), but the translator registry registers **direct
routes only for Claude / OpenAI Chat / OpenAI Responses / CommandCode**. The Gemini family is
handled outside the registry, in `utils/gemini_bridge.rs` and `rtk/system_inject.rs`.

| File | Purpose |
|---|---|
| `src/translator/mod.rs` | Registry + the three public entry points and the shared streaming `ResponseState` bag. |
| `src/translator/schema.rs` | Pure-data string constants for every format's roles, block types, finish reasons. |
| `src/translator/formats.rs` | Wire-format id constants (the registry keys) and endpoint→format detection. |
| `src/translator/formats/claude.rs` | Claude request prep: cache-control anchoring, empty-message filtering, tool_use/tool_result ordering, thinking blocks and placeholders, image hoisting, OAuth cloaking. |
| `src/translator/formats/gemini.rs` | One Gemini text helper used by combo text strategy and the OpenAI→Claude system builder. |
| `src/translator/formats/max_tokens.rs` | `max_tokens` defaulting/auto-raise/clamping against a ceiling. |
| `src/translator/formats/openai.rs` | Final pass before an OpenAI request leaves: fold developer→system, drop thinking blocks, normalize tools. |
| `src/translator/responses_tools.rs` | Flattens the custom and namespaced tools of a Responses request and rebuilds their call items on the way back. |
| `src/translator/formats/responses_api.rs` | Flatten the Responses shape (`input[]` + `instructions`) into chat `messages[]`. |
| `src/translator/request/claude_to_openai.rs` | claude→openai request: system folding, block conversion, tool mapping, missing-tool-response backfill. |
| `src/translator/request/openai_to_claude.rs` | openai→claude request: system extraction, turn assembly, tool_choice sanitizing, `max_tokens` vs model `maxOutput`. |
| `src/translator/request/openai_responses.rs` | Both openai-responses↔openai request legs; reverse leg re-emits reasoning items for `store:false` continuity. |
| `src/translator/request/openai_to_commandcode.rs` | openai→commandcode request: Anthropic-shaped `/alpha/generate` body, top-level system string, threadId/config stub. |
| `src/translator/response/claude_to_openai.rs` | claude→openai response: SSE event→chat.chunk; cache tokens captured at `message_start`, merged at `message_delta`. |
| `src/translator/response/openai_to_claude.rs` | openai→claude response: chat chunk→Claude SSE; tool args buffered/sanitized then emitted as one `input_json_delta`. |
| `src/translator/response/commandcode_to_openai.rs` | commandcode→openai response: AI-SDK v5 NDJSON events→chat chunks. |
| `src/translator/response/openai_responses.rs` | Both openai↔openai-responses response legs; only framed `{event,data}` translator. |
| `src/translator/concerns/primitives.rs` | JS-semantics primitives every translator relies on. |
| `src/translator/concerns/tool_call.rs` | Tool-call id sanitizing/generation and missing tool-result repair, run in place on the request body. |
| `src/translator/concerns/usage.rs` | Per-provider raw usage→OpenAI usage folding (claude/commandcode differ). |
| `src/translator/concerns/finish_reason.rs` | `finish_reason`/`stop_reason` spelling both ways. |
| `src/translator/concerns/modality.rs` | Strip multimodal blocks a model cannot read, replacing each with a turn placeholder. |
| `src/translator/concerns/prefetch.rs` | Fetch remote image URLs into inline base64 for targets that require it. |
| `src/translator/concerns/param_support.rs` | Config-driven strip of request params a provider/model rejects. |
| `src/translator/concerns/image.rs` | Security-sensitive remote-image fetch (SSRF guards) plus data-URI helpers. |

### 3. Executors and the chat pipeline

The executor layer is a strategy pattern: `executor.rs` defines the `Executor` trait with one shared
async send/retry/URL-fallback loop plus overridable hooks (`build_url`, `build_headers`,
`transform_request`, `parse_error`, `refresh_credentials`). `mod.rs` resolves a provider to a fresh
special executor (`SPECIAL`) or a cached `DefaultExecutor` (`DEFAULT_CACHE`). Most special executors
delegate to an inner `DefaultExecutor` and re-dispatch hooks through a `BaseLoop`/`LoopRunner`
adapter, so the default loop stays single-sourced.

The pipeline is `handlers/chat.rs` (HTTP entry, combo/fusion/account loop) → `handlers/chat_core.rs`
(orchestrator) → one of three response paths. The split is keyed on `client_requested_streaming` vs
`provider_requires_streaming` vs `stream`, not on the client format alone.

| File | Purpose |
|---|---|
| `src/executors/executor.rs` | The `Executor` contract: request/response types and the shared send-retry-URL-fallback loop. |
| `src/executors/mod.rs` | Executor resolution: special executors built fresh per call, everything else cached. |
| `src/executors/default.rs` | Registry-driven default transport: auth application, compat URL building, header hooks, credential refresh. |
| `src/executors/http.rs` | Outbound HTTP plumbing: proxy config, per-key client cache, redirect policy, MITM DoH bypass. |
| `src/executors/oauth.rs` | Credential freshness and refresh-result merge: lead windows, staleness, error classification. |
| `src/executors/retry.rs` | Per-status retry policy (attempts + backoff) merged from defaults and provider overrides. |
| `src/executors/identity.rs` | Cross-provider auth identity headers (kilocode org, registry oauth clientId). |
| `src/executors/simple.rs` | CodeBuddyIntl special executor: forces streaming, reasoning summary, leading system prompt, and maps the `6004` frequency-limit envelope to `429` + `resetsAtMs`. |
| `src/executors/codex.rs` | Codex Responses executor: request-shape invariants, session/account headers, image prefetch, SSE-peek retry, and the ECMAScript `\p{...}` pattern sanitizer Codex rejects with a 400. |
| `src/executors/commandcode.rs` | CommandCode executor: forces stream, re-frames upstream NDJSON as SSE, retries transient statuses. |
| `src/executors/opencode.rs` | OpenCode free-tier executor plus shared session/request-id derivation and responses-tool normalization. |
| `src/executors/opencode_go.rs` | OpenCode Go executor: hashed session ids, responses-model routing, delegates to the default loop. |
| `src/handlers/chat.rs` | HTTP `/v1` chat entry: auth and bypass, combo/fusion/capacity dispatch, per-account selection loop with cooldown and fallback. |
| `src/handlers/chat_core.rs` | Orchestrator: resolves source/target format and transport, applies token-saver chain, calls the executor, handles refresh-retry, dispatches. |
| `src/handlers/chat_core/streaming.rs` | Live SSE path: transform-stream selection, non-SSE guard, disconnect/abort terminal bytes, usage save on completion. |
| `src/handlers/chat_core/non_streaming.rs` | Whole-body JSON path: reads the body, parses SSE if upstream streamed anyway, unwraps the Cline envelope, translates shapes. |
| `src/handlers/chat_core/sse_to_json.rs` | Forced-streaming-provider to JSON-client fold; DB-free, rides payloads back on `ChatResult`. |
| `src/handlers/chat_core/request_detail.rs` | Usage extraction from the three provider shapes, done-line formatting, canonical usage row construction. |
| `src/handlers/chat_core/responses_convert.rs` | Shared chat-completion→Responses conversion plus custom-tool input extraction. |

### 4. Services and modalities — routing policy, credentials, non-chat cores

`services/` owns model/combo resolution, multi-account fallback policy, credential selection, OAuth
and token refresh, usage lookups and the daily catalog sync. `modalities/` owns the four non-chat
cores (embeddings, web-search, web-fetch, systemone) plus the SSRF guard they route through.
`router-server` is the only consumer, calling in from `routes/v1.rs`, `routes/oauth.rs`,
`routes/usage.rs`, `routes/catalog_sync.rs` and `services/schedulers.rs`.

| File | Purpose |
|---|---|
| `src/services/account_fallback.rs` | Pure multi-account fallback policy: `ERROR_RULES`, cooldown/backoff math, model-lock helpers. DB writes stay in the caller. |
| `src/services/auth.rs` | DB-facing account selection and cooldown bookkeeping: free virtual, pinning, round-robin, fill-first; locks/unlocks `modelLock` on failure/success. |
| `src/services/background_token_refresh.rs` | Pure predicate for the proactive refresh tick (30-minute or provider lead). Scheduler lifecycle lives in `router-server`. |
| `src/services/token_refresh.rs` | Per-provider token refreshers behind single-flight, with rotating-refresh-token retry. |
| `src/services/oauth_flow.rs` | OAuth flows for the providers with a registry `providerOauth` entry (codex, kilocode, codebuddy-intl, nous). |
| `src/services/single_flight.rs` | Generic single-flight map shared by token refresh, OAuth refresh locks and usage caches. |
| `src/services/model.rs` | Model-string resolution over `providers::lookup`: splits provider/model, resolves aliases, signals a combo via an empty provider. |
| `src/services/combo.rs` | Combo strategies (fallback, sticky round-robin and fusion) and the setting that picks one. Seats a nested combo defers go back to its parent. |
| `src/services/combo_presets.rs` | Claude default combo presets; the source is accepted but yields nothing, so the route answers empty rather than 400. |
| `src/services/capacity_adapter.rs` | Ranks models and nested combos by the inputs a request carries, adds adapter models when none fits, and trims history to an adapter's window. |
| `src/services/connection_proxy.rs` | Resolves a connection's `providerSpecificData` into executor proxy config: pool row > legacy inline fields > none, with relay rewrites. |
| `src/services/model_catalog.rs` | Builds the `/v1/models`, `/v1/models/{kind}`, `/v1/models/info`, `/v1beta/models` catalogs. |
| `src/services/model_catalog_sync.rs` | Daily models.dev catalog sync (download, diff, write, swallow failures) and the reader half installed into `catalog::catalog`. |
| `src/services/provider_models.rs` | Each provider's own model list, fetched every six hours through one working account and saved. |
| `src/services/provider_models/discovery.rs` | Asks one account for its models and reduces the reply shapes to one row shape. |
| `src/services/provider_models/codebuddy.rs` | CodeBuddy's product config: its model list and real token limits. |
| `src/services/thinking_replay.rs` | Removes reasoning the target did not issue and restores what it did, per conversation. |
| `src/services/thinking_replay/{chat,claude,responses}.rs` | `prepare` and `capture` for each wire format. |
| `src/services/usage.rs` | Per-provider usage/quota dispatch; missing and numeric-zero differ, only Codex propagates errors. |
| `src/services/usage_record.rs` | Writes one usage row: prices the tokens, saves it and notifies the stats stream. Shared by chat and the other modalities. |
| `src/services/usage/openrouter.rs` | OpenRouter credits, key budget and free-model requests. |
| `src/services/usage/codex.rs` | Codex usage lookup: the one handler that throws instead of returning `{message}`; merges three rate-limit key shapes. |
| `src/services/usage/codebuddy.rs` | CodeBuddy-intl usage over Tencent's doubly-wrapped billing payload. |
| `src/services/ping.rs` | Model probe that loops back through the local `/api/v1` surface. |
| `src/services/proxy_test.rs` | Single-HEAD proxy reachability probe; transport failures are returned as bodies, never `Err`. |
| `src/services/stats_emitter.rs` | Process-wide broadcast emitter for debounced stats Update/Pending SSE frames. |
| `src/modalities/mod.rs` | Modality core contract: response/error envelopes, the outbound helper, lock keys, header sanitizers. |
| `src/modalities/embeddings.rs` | Embeddings core for mistral/nvidia/openrouter through one registry `embeddingConfig` read. |
| `src/modalities/search.rs` | Web-search core for brave-search/exa/linkup/tavily/tinyfish/youcom with a single 15s global deadline. |
| `src/modalities/fetch.rs` | Web-fetch core for firecrawl/tavily/exa/tinyfish; the target URL is SSRF-validated by the app layer before dispatch. |
| `src/modalities/systemone.rs` | System One (Jev) decision-payload pass-through for opencode/openrouter. |
| `src/modalities/ssrf.rs` | Three-layer SSRF guard: literal host/IP checks, DNS-resolved checks, manual redirect re-validation. |

### 5. Utils, RTK, transformer, and crate-level helpers

`utils/` is the cross-cutting toolbox the translators and executors lean on. `rtk/` is the
**token saver** — a real feature, not plumbing: it rewrites `tool_result` text in place before and
after translation, is fail-open (any error or panic leaves the text untouched), and also injects
the caveman/ponytail system prompts. `transformer/` folds a Responses SSE stream back to one JSON
object. Everything here is byte-compare sensitive.

| File | Purpose |
|---|---|
| `src/utils/sse.rs` | **Load-bearing.** SSE wire constants and framing; byte-exact because frames are byte-compared downstream. |
| `src/utils/stream.rs` | **Load-bearing (largest, ~40K).** The single SSE transform state machine with two modes: Passthrough and Translate. Per-stream incremental UTF-8 decoder. |
| `src/utils/stream_handler.rs` | **Load-bearing.** `pipe_with_disconnect`: one cancellation token for abort+disconnect, stall watchdog taps raw upstream bytes (not transform output), idle keepalive frame. |
| `src/utils/stream_helpers.rs` | SSE line parse/format helpers. |
| `src/utils/responses_stream_helpers.rs` | Responses-API stream termination: event-name resolution, terminal detection, synthetic failure frame for an aborted stream. |
| `src/utils/usage_tracking.rs` | **Load-bearing (money/context).** Extract, normalize, canonicalize (idempotent fold of cache counts into `prompt_tokens`), max-merge, estimate, format usage. |
| `src/utils/claude_cloaking.rs` | **Load-bearing (anti-ban).** Claude OAuth cloaking: injects the Claude Code billing header and a deterministic fake `metadata.user_id`. |
| `src/utils/fingerprint.rs` | **Load-bearing (provider gate).** OpenCode tool names: rename client spellings to the ones it accepts, alias what would collide, and restore the caller's names on the response side. |
| `src/utils/in_flight.rs` | **Load-bearing (small).** `InFlightGuard` claims a static `AtomicBool` and clears it on `Drop`, so a panicking scheduled task does not leak the flag. |
| `src/utils/bypass_handler.rs` | Answers Claude Code bookkeeping requests (warmup, token count, title, terminal-clear) locally with canned responses. |
| `src/utils/error.rs` | Client-facing OpenAI-compatible error shapes: status→(type,code) table and body builder. |
| `src/utils/client_detector.rs` | Detects the calling CLI tool and whether the request is native to a provider (a native passthrough skips the translator). |
| `src/utils/claude_signature.rs` | Claude thinking-signature validation (E-form and R-form). |
| `src/utils/model_markers.rs` | Strips Claude Code's `[1m]` 1M-context model annotation (client-side only). |
| `src/utils/chat_log.rs` | The pipeline's logger: one `[REQn]` tag per request, with keys masked. |
| `src/utils/gemini_bridge.rs` | Gemini CLI wire facade: Gemini GenerateContent → internal OpenAI shape, run the pipeline, convert back. Native Gemini TTS unsupported. |
| `src/utils/ollama_transform.rs` | Turns a Chat Completions reply into the Ollama format for `POST /v1/api/chat`, streamed or whole. |
| `src/utils/reasoning_injector.rs` | Injects a single-space `reasoning_content` placeholder into assistant tool-call turns for providers that reject it without one. |
| `src/utils/tool_deduper.rs` | Drops built-in client tools when an equivalent MCP tool is present. |
| `src/rtk/mod.rs` | **Token saver entry.** `compress_messages` runs in place on the source-format body before translation (and again post-translate); fail-open; never grows, never empties. Also `inject_caveman`/`inject_ponytail`/`inject_custom_prompt`. |
| `src/rtk/autodetect.rs` | Picks a filter from the text shape; detection order is load-bearing (build-output before porcelain). |
| `src/rtk/filters/mod.rs` | Filter registry + shared caps and `safe_apply` (panic-catch). |
| `src/rtk/filters/git.rs` | git-diff, git-status, git-log compressors. |
| `src/rtk/filters/misc.rs` | dedup-log, smart-truncate, read-numbered, build-output compressors. |
| `src/rtk/filters/search.rs` | grep, find, ls, tree, search-list compressors. |
| `src/rtk/system_inject.rs` | `inject_system_prompt`: appends an instruction into the system slot, dispatching by format (Kiro, Claude, Gemini, OpenAI). |
| `src/rtk/prompts.rs` | Prompt text for the caveman/ponytail injectors. |
| `src/transformer/stream_to_json.rs` | Folds a Responses-API SSE stream back into one response object when the client asked for JSON but the provider forced streaming. |
| `src/config/codex_instructions.rs` | `CODEX_DEFAULT_INSTRUCTIONS`: byte-identical copy of the Codex backend's default instruction prompt. |
| `src/session_manager.rs` | Session-id resolution: three `LazyLock<Mutex<HashMap>>` stores with lazy TTL eviction and size caps. |
| `src/thinking.rs` | Thinking/reasoning normalization: reads client intent and rewrites it into the target provider's wire shape. |
| `src/lib.rs` | Crate root: the module tree. No logic. |

---

## crate `router-server` — axum HTTP surface

`app.rs` builds one `Router<AppState>`: all dashboard `/api/*` routes, the LLM surface merged at
`/v1`, `/v1/v1`, `/api/v1` (the doubled prefix is deliberate, for Claude Code), plus `/v1beta`,
`/codex`, `/responses`, `/systemone`, then a static-asset fallback. A single deny-by-default
`middleware::guard` layer wraps everything, so a route is protected unless listed in the guard's
public tables. Every HTTP method+path is registered centrally in `app.rs`; the files under `routes/`
only export handler functions (there is no per-file router/nest).

### Core: app assembly, auth, schedulers, embedded dashboard

| File | Purpose |
|---|---|
| `src/listener.rs` | Accepts connections on the selected address and IPv4 loopback with a shared port. |
| `src/app.rs` | Assembles the axum router and runs the server; owns route wiring, layer order and the LLM-prefix aliases. |
| `src/lib.rs` | Crate root: module declarations and public re-exports. |
| `src/state.rs` | Process-wide `AppState` (DB, paths, session signer, limiter, CLI-token cache) plus blocking-pool helpers and env-resolved host/port. |
| `src/middleware.rs` | The guard middleware: builds `RequestFacts`, drives `auth::guard::evaluate`, converts the verdict to a response. |
| `src/error.rs` | The uniform JSON error type every dashboard route returns. |
| `src/reclaim.rs` | Idle-gated memory reclaim: trims the C/mimalloc heaps once the process has been quiet for a few ticks. |
| `src/static_assets.rs` | Embeds `web/dist` via `rust-embed` and serves the SPA: real files, else `index.html` for client routes, 404 for unmatched API paths. |
| `src/auth/guard.rs` | Pure, tested auth policy: the public/protected/local-only path tables, client-IP/loopback trust rules, API-key extraction, the `evaluate` verdict. |
| `src/auth/jwt.rs` | Hand-rolled HS256 JWS encode/decode, byte-compatible with `jose`. |
| `src/auth/session.rs` | The `auth_token` session cookie: token mint/verify, bcrypt password check, cookie header construction. |
| `src/auth/login_limiter.rs` | In-memory login lockout keyed by client IP: 5 failures lock for 30 s, then 2, 10 and 30 minutes. |
| `src/services/schedulers.rs` | The process-level timers: OAuth token refresh sweep (5 min), Codex quota auto-ping (60 s tick), the auto quota tracker; starts the catalog sync, the provider model lists and the replay-cache cleanup. |
| `src/services/codex_proxy.rs` | Second axum listener on the fixed Codex OAuth callback port 1455: registers pending exchanges, completes token exchange, writes the connection row. |
| `src/services/console_log.rs` | The in-memory console log (200 lines, each with its level), fed by a `tracing` layer and sent to viewers in batches. |
| `src/services/update_check.rs` | Daily GitHub-Releases update check (release tag vs running version), cached for `/api/version`. |

### Routes

| File | Purpose |
|---|---|
| `src/routes/v1.rs` | The public OpenAI-compatible LLM surface (`/v1`, `/v1/v1`, `/api/v1`, `/v1beta`, `/codex`): chat, messages, responses, embeddings, search, web-fetch, models, gemini. Handlers delegate to `router_sse::handlers::chat::handle_chat`. |
| `src/routes/key_access.rs` | Per-key rules of the LLM API: allowed models and combos, expiry and usage limit. |
| `src/routes/auth.rs` | Dashboard session auth: login, logout, status, reset-password. |
| `src/routes/misc.rs` | Public health, init, version and login policy endpoints, plus protected shutdown. |
| `src/routes/settings.rs` | Settings GET/PATCH (never emits password hash or OIDC secret), database export/import, proxy-test. |
| `src/routes/keys.rs` | API-key CRUD, including note, limit, expiry and allowed models. The machine id is always taken server-side. |
| `src/routes/combos.rs` | Model-combo CRUD plus presets. Renaming or deleting a combo moves or drops its strategy setting and clears its rotation state. |
| `src/routes/models.rs` | Model list, alias, disabled-model, custom-model and availability routes. |
| `src/routes/models_test.rs` | `POST /api/models/test` — probes one model by calling back into the server's own `/v1` pipeline over loopback. |
| `src/routes/registry.rs` | `GET /api/registry` — the client-side constants contract (providers, models, capabilities, icons) served once at SPA boot. |
| `src/routes/pricing.rs` | Pricing table read/patch/reset: merges built-in defaults with user overrides in the `pricing` kv scope. |
| `src/routes/providers.rs` | The dashboard connection routes: list/create/get/update/delete, client, suggested-models, test, test-batch, test-models, validate, models (GET saved, POST refresh), and the per-provider header `overrides` (GET/PUT). |
| `src/routes/provider_nodes.rs` | Provider-node (self-hosted OpenAI/Anthropic-compatible or embedding endpoint) CRUD and validate; node id is the provider id. |
| `src/routes/proxy_pools.rs` | Proxy-pool CRUD, test, and relay deploys (Vercel, Cloudflare, Deno, Netlify). |
| `src/routes/oauth.rs` | OAuth action route for the kept providers plus codex bulk-import and token-import actions. |
| `src/routes/usage.rs` | Dashboard usage routes: stats (optionally per key), per-key totals, chart, history, providers, the request log as text (`logs`) or objects (`request-logs`), stream, per-connection usage, codex reset-credits. |
| `src/routes/catalog_sync.rs` | Model-catalog sync status + trigger, delegating to `router_sse::services::model_catalog_sync`. |
| `src/routes/cli_tools.rs` | Writers for the three CLI tools' settings files (Claude Code, Codex, Hermes) under a per-path write lock; local-only. |
| `src/routes/skills.rs` | `GET /api/skills/{id}/SKILL.md` — bundled agent-skill markdown (`include_str!`), on the public allow-list. |
| `src/routes/tags.rs` | Static Ollama-shaped model tag list and OPTIONS; no DB, no upstream call. |
| `src/routes/translator.rs` | Debug routes: console-log get/delete/stream, trace-file load/save, translate/send pipeline introspection. |
| `src/routes/version_update.rs` | `POST /api/version/update` — always refuses with 403 (a static binary cannot self-update). |
| `src/routes/mod.rs` | Module declarations only. |

**Bundled agent skills.** `src/skills/9router{,-chat,-embeddings,-web-search,-web-fetch}/SKILL.md`
are served verbatim by `routes/skills.rs` on the public allow-list. They are the agent-facing
instructions for the modality endpoints.

---

## crate `ninerustrouter` — binary, CLI and TUI

The binary entry point. clap exposes five subcommands (`serve`, `start`, `stop`, `backup`, `update-check`).
`start` runs the axum server on a background thread and drives an interactive TUI (Providers, API
Keys, Combos, CLI Tools, Settings) over the same HTTP API the dashboard uses.

| File | Purpose |
|---|---|
| `src/main.rs` | Binary entry point, CLI, runtime sizing and logging setup. |
| `src/host.rs` | Local interface discovery and address selection. |
| `src/backup.rs` | Save a JSON configuration snapshot from the existing SQLite database. |
| `src/launcher.rs` | Startup/stop behaviours: platform-specific port-holder kill and crash-restart supervision. |
| `src/mem_report.rs` | Env-gated resident-memory sampler (`NINERUSTROUTER_MEM_REPORT=1`), diagnostic only. |
| `src/cli/mod.rs` | TUI shared surface: ANSI colours, `Ctx` (Api + port), key masking, truncation, time formatting, clipboard/browser helpers. |
| `src/cli/interface.rs` | Launcher first screen: `Choose Interface` (Web / Terminal / Exit) and dashboard open+wait. |
| `src/cli/term.rs` | Terminal primitives on crossterm: raw-mode key input, arrow-key select menu, prompt/confirm/pause, status lines. |
| `src/cli/menu.rs` | The two menu drivers the TUI is built on. |
| `src/cli/api.rs` | Blocking reqwest client the TUI drives the server with over `x-9r-cli-token`; typed methods for every menu endpoint. |
| `src/cli/tui.rs` | Terminal UI main menu: header with endpoint and first key, five rows routing to the menus module. |
| `src/cli/model_selector.rs` | Pick a model from the live catalog grouped by `/v1/models` `owned_by`, filtered to active connections. |
| `src/cli/menus/providers.rs` | Provider list, per-provider connections, connection actions, custom provider-node management; OAuth login flows. |
| `src/cli/menus/api_keys.rs` | API Keys menu: list, create, copy, delete. |
| `src/cli/menus/combos.rs` | Combos menu: list, create, edit, delete model-fallback chains. |
| `src/cli/menus/cli_tools.rs` | CLI-tools menu configuring Claude Code, Codex CLI and Hermes to point at this server. |
| `src/cli/menus/settings.rs` | Settings menu: RTK Token Saver toggle, password reset to default, auth-mode reset. |

---

## `web/` — Vue 3 dashboard

A Vue 3, Vite, Tailwind v4 and Biome app, embedded into the binary from `web/dist`. Pages call the
API through `utils/api.ts`; streams and a few raw replies use `fetch` directly. Vite proxies `/api`
and `/v1` to `localhost:20129` during development. `docs/FRONTEND.md` explains the behaviour; this
section only says where things are.

### Scaffold

| File | Purpose |
|---|---|
| `package.json` | Dependencies, scripts and the pinned Node and npm versions. |
| `vite.config.ts` | `@` alias to `src`, Tailwind plugin, HTML minifier, dev proxy. |
| `biome.json` | Tab indent, double quotes, organised imports. `noExplicitAny` and `noUnusedVariables` are off on purpose (see `AGENTS.md`). |
| `tsconfig.json` | Solution file for `tsconfig.app.json` (the app) and `tsconfig.node.json` (the Vite config). |
| `index.html` | App shell and the notice shown without JavaScript. |
| `public/theme-init.js` | Applies the saved theme before first paint. |
| `src/main.ts` | Applies the theme, then mounts the app with Pinia and the router. |
| `src/App.vue` | Router outlet, system theme listener and the one confirmation dialog. |
| `src/style.css` | Tailwind import, self-hosted fonts, theme tokens. |
| `src/router/index.ts` | Routes, lazy page chunks and the login guard. |

### Shared code

| File | Purpose |
|---|---|
| `src/stores/registry.ts` | Providers and models from `GET /api/registry`. |
| `src/stores/settings.ts` | Server settings: cached read, patch, invalidate. |
| `src/stores/theme.ts` | Light, dark or system theme. |
| `src/stores/notification.ts` | Toast queue. |
| `src/stores/headerSearch.ts` | The search box in the header; a page registers it while mounted. |
| `src/utils/api.ts` | HTTP client: timeout, errors, shared in-flight GETs. |
| `src/utils/attempt.ts` | Runs an action and shows a toast when it fails. |
| `src/utils/confirm.ts` | `confirmAction`: asks in the shared dialog and resolves to yes or no. |
| `src/utils/session.ts` | Log out and stop the server. |
| `src/utils/redirect.ts` | Checks the page to return to after login. |
| `src/utils/overlayStack.ts` | Scroll lock, Escape, Tab and focus for stacked dialogs and drawers. |
| `src/utils/cn.ts` | Joins class names. |
| `src/utils/relativeTime.ts`, `formatTokens.ts`, `maskKey.ts` | Text formatting. |
| `src/utils/chatStream.ts` | Reads a streamed chat reply. |
| `src/utils/consoleLine.ts` | Splits a console line into time, tag and message. |
| `src/utils/groupUsage.ts` | Groups and sorts usage rows. |
| `src/utils/bulkAdd.ts` | Parses pasted API keys and names them. |
| `src/utils/usableKey.ts` | Picks the API key for the dashboard's own requests. |
| `src/utils/providerKeys.ts` | Checks a provider key with the server. |
| `src/utils/requestLog.ts` | Row type, time format and status tone of the request log. |
| `src/utils/providerCards.ts` | Order of the provider cards, and the short error code they show. |
| `src/utils/connectionStatus.ts` | Providers whose accounts are all turned off. |
| `src/utils/providerIcon.ts` | Icon path of a provider; remembers missing files. |
| `src/utils/providerCustomModels.ts` | Rows for custom and aliased models. |
| `src/utils/providerModelsFetcher.ts` | Suggested models from a provider's public list. |
| `src/utils/liveModels.ts` | Capabilities from a provider's own model list. |
| `src/utils/modelSearchFilter.ts` | Search syntax of the model picker. |
| `src/utils/thinkingLevels.ts` | Reasoning levels a model accepts. |
| `src/utils/proxyPoolSelection.ts` | Filter and bulk selection of proxy pools. |
| `src/utils/knownEndpoint.ts` | Tells whether a tool already points at this server. |
| `src/constants/*` | App name and version, provider and model accessors, CLI tools, agent skills. |
| `src/hooks/useProviderConnections.ts` | Accounts of one provider: load, add, edit, delete, reorder. |
| `src/hooks/useProviderModels.ts` | Models added to one provider: load, add, remove, test. |
| `src/hooks/useModelCaps.ts` | Model capabilities from `GET /api/models`. |
| `src/hooks/useAutoPing.ts`, `useCopyToClipboard.ts`, `usePageVisible.ts` | Quota ping toggle, copy button, tab visibility. |

### Pages

Each route is a `*Page.vue` in `src/views/`; the endpoint page is
`views/endpoint/EndpointPageClient.vue` and the media pages are in `views/media-providers/`.
Parts that belong to one page sit in its folder:

| Folder | Holds |
|---|---|
| `views/endpoint/` | API keys: `apiKeys.ts` (form and limit logic), the settings and access dialogs, the security warning. |
| `views/chat/` | For `BasicChatPage.vue`: `chatSessions.ts` (stored conversations), `useChatCombos.ts` (combos by kind), `chatReply.ts` (one reply, with its tool calls), `webTools.ts` (web search and fetch) and `markdown.ts` (a reply as Vue nodes). `ChatHistory.vue`, `ChatMessageItem.vue` and `ChatComposer.vue` are the parts of the page. |
| `views/providers/components/` | Provider cards, account rows, model rows and their dialogs. |
| `views/combos/` | Combo cards, the capacity adapter and `utils.ts`. |
| `views/cli-tools/components/` | One card per tool on top of `useCliTool.ts` and `ToolSetupCard.vue`, plus the field components. |
| `views/media-providers/components/` | Provider cards and the runnable examples (`ExampleRequest.vue`, `useExampleRun.ts`). |
| `views/proxy-pools/` | `relays.ts` (what each relay host needs) and the deploy dialog. |
| `views/usage/components/` | Charts, usage table, provider graph, and `ProviderLimits/` for the Quota page. |
| `views/landing/components/` | Sections of the landing page. |

`src/components/` holds what several pages share: the layout, header and sidebar, the model picker,
the combo form, the OAuth dialog and the usage overview. `src/components/ui/` holds the basic
controls. `AppIcon.ts` there maps icon names to SVGs.

`web/test/` holds the unit tests. Node's test runner cannot resolve the `@/` alias, so the files
under test import relatively.

---

## Build, CI and release tooling

| File | Purpose |
|---|---|
| `build.sh` | Linux/macOS production build: frontend first then backend, memory-sized cargo jobs, emits `ninerustrouter-binary/ninerustrouter` (plus the versioned `.tar.gz` with `--release-name`). |
| `build.bat` | Windows production build: `npm run build` then `cargo build --release`, emits `ninerustrouter-binary\ninerustrouter.exe` and the versioned zip. |
| `build-android.sh` | Android aarch64 build (Termux native or NDK cross), memory-sized, emits `ninerustrouter-binary/ninerustrouter-linux-android-aarch64` and, with `--release-name`, its `.tar.gz`. |
| `.github/workflows/ci.yml` | CI on push/PR: fmt, clippy `-D warnings`, workspace tests, MSRV 1.89 check, frontend build, cargo/npm audit. |
| `.github/workflows/release.yml` | `v*` tag release: verify version, build web-dist, six platform archives (+sha256) incl. Android, create GitHub Release from CHANGELOG. Publishes nothing to a registry. |
| `scripts/set-version.mjs` | Propagates `PROJECT_VERSION` into every manifest (Cargo.toml, Cargo.lock, web package+lock); `--check` verifies without writing. |
| `scripts/extract-changelog.mjs` | Prints the CHANGELOG section for a version (falls back to Unreleased) for the GitHub Release body. |
| `rust-toolchain.toml` | Pins the verified toolchain (1.100.1) with rustfmt + clippy; MSRV floor stays 1.89. |
| `PROJECT_VERSION` | Single version source. |
| `Cargo.toml` | Workspace root: four members, shared dependency versions, release profile (thin LTO, codegen-units=1, stripped). |
| `crates/*/Cargo.toml` | Per-crate manifests. Feature flags live here, versions in the workspace. |

---

## Documentation index

| File | Read it when |
|---|---|
| `docs/PLAN.md` | Anything structural. The architecture record; every other doc expands a section of it. |
| `docs/DB-PARITY.md` | Touching `router-db` — schema, byte-exact JSON and date handling, repo semantics, the shared-file concurrency verdict. |
| `docs/CHAT-PIPELINE.md` | Translation, executors, streaming, or account fallback. |
| `docs/OAUTH-AND-CREDENTIALS.md` | OAuth flows, token refresh, cooldowns, combos. |
| `docs/MODALITIES.md` | Embeddings, search, web-fetch. |
| `docs/FRONTEND.md` | Working in `web/`. |
| `docs/CLI-TOOLS.md` | The Codex, Claude Code, Hermes config writers. |
| `docs/RUNTIME.md` | Startup, schedulers, outbound proxy, launcher behaviour. |
| `docs/TESTING.md` | Setting up tests or the test harness. |
| `docs/RELEASING.md` | Cutting a release: the version, the changelog, the archives. |
| `docs/MAINTENANCE.md` | Updating dependencies and provider data, and what breaks without a code change. |
| `docs/USAGE-BY-KEY.md` | Reading usage per API key from a script, and setting key limits. |
| `README.md` | Installing, running, evaluating the project. |
| `AGENTS.md` | Editing rules and the "easy to get wrong" list. `CLAUDE.md` is a one-line import of it. |
| `SECURITY.md` | Threat model, trust boundaries, deployment checklist. |
| `CHANGELOG.md` | Release-visible changes only (security fixes, breaking changes, added or removed capability); everything else lands in the `docs/` page that owns the area. |
| `.env.example` | Every env var ninerustrouter reads, all optional. |

---

## Coverage notes

This map was produced by reading the source tree directly. Known gaps and deliberate exclusions:

- Some `mod.rs` files are omitted. Check module roots for shared logic and exports.
- **Web components are listed by bare filename** under their folder heading in the `web/` section,
  not by full `web/src/...` path. Resolve them against the heading, e.g. `UiButton` under
  `src/components/ui/`.
- **Not indexed:** `.git/`, `target/`, `web/node_modules/`, `web/dist/`. Generated/derived, not
  source.
- **Static assets** (`web/public/fonts`, `web/public/icons`, `web/public/providers`) are binary
  assets served as-is; the code that resolves them is `web/src/utils/providerIcon.ts`.
- The Gemini wire family is visible in `translator/formats.rs` and the `concerns/` modules but has
  no direct registry route; it is handled in `utils/gemini_bridge.rs` and `rtk/system_inject.rs`.
- Kiro survives only as a body-shape probe (`rtk::compress_kiro_format`,
  `rtk::system_inject::is_kiro_body`); no format constant or registry provider produces it.
