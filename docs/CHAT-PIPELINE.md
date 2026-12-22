# Chat Pipeline

The engine in `crates/router-sse/src/`: detect the client wire format, translate the request to the
provider's format, call the provider, translate the response back, stream it.
`handlers/chat_core.rs::handle_chat_core` is the orchestrator; `handlers/chat.rs::handle_chat` is the
app-side entry that authenticates, resolves an account and expands combos. The engine does not depend on axum, so
the pipeline returns a status, a header list and a body; `crates/router-server/src/routes/v1.rs`
turns that into an axum response. That route also checks the client's API key first: its expiry, usage
limit and allowed models (`routes/key_access.rs`).

`POST /v1/api/chat` runs the same pipeline and answers in the Ollama format
(`utils/ollama_transform.rs`), as NDJSON lines or, with `stream: false`, one object.

Two constraints shape it: it serves on port 20129, and the database is shared with 9router and the
schema is byte-identical, so a row ninerustrouter does not recognise is left untouched.

## Stage order in `handle_chat_core`

Order is load-bearing. Every step below assumes the previous one ran.

1. Provider thinking injection.
2. `TOKEN_SAVER_HEADER` opt-out check.
3. Stream determination: the transport's `force_stream` wins, then the client's `stream` flag and
   `accept` header decide.
4. `detect_client_tool`.
5. Native passthrough check (`is_native_passthrough`).
6. `strip_unsupported_modalities`, then `isolate_thinking_blocks`: reasoning the target did not
   issue leaves the body here. See [Reasoning replay](#reasoning-replay).
7. `prefetch_remote_images`.
8. `translate_request` — see the translator registry below for what it runs. A request it cannot
   express answers 400.
9. `clean_chat_message`: the translator keeps `encrypted_content` on assistant messages for a later
   trip back to Responses, and Chat providers reject the unknown field.
10. `strip_unsupported_params` (`translator/concerns/param_support.rs`) — a rule table, not scattered
   deletes. A rule may `drop` top-level params, `drop_message_fields` from assistant turns, or
   `rename_message_fields` on them (applied before the drops, and never overwriting a value the
   client already sent). The nvidia rule renames `reasoning` to `reasoning_content`, because NIM
   treats the two names as one field and rejects a message carrying both.
11. Token savers: RTK, Caveman, Ponytail.
12. Reasoning replay `prepare`, then `add_default_thinking` for Claude targets. It runs after
    everything that can rewrite history, so a changed history cannot match a stored turn.
13. `anchor_claude_cache`.
14. `executor.execute`.
15. On 401/403: `refresh_with_retry`, then retry once, mutating rotated refresh tokens **in place**.
16. `parse_upstream_error` on failure.
17. Reasoning replay `capture` wraps the upstream body.
18. Dispatch: forced-SSE-to-JSON / non-streaming / streaming.

## Translator registry

`translator/mod.rs` owns `Registry`, a string-keyed map with two `HashMap`s keyed `"from:to"`.
`register(from, to, req_fn, res_fn)` takes either function; `register_all` lists every pair in one
place, so there is no import-order hazard and a translator that is not registered there never runs.
The process-wide registry is built once into a `LazyLock` by `registry()`.

**The engine pivots through OpenAI as the intermediate format.** `translate_request` and
`translate_response` look up the exact `source:target` pair first and run it as a **direct route**,
skipping the lossy double hop; only when no pair is registered does the pivot run — source → OpenAI,
then OpenAI → target. Prefer a direct route for fragile pairs: thinking blocks, tool ids, non-base64
images, `is_error`.

The registered pairs:

- requests — `claude:openai`, `openai:claude`, `openai-responses:openai`, `openai:openai-responses`,
  `openai:commandcode`
- responses — `claude:openai`, `openai:claude`, `openai:openai-responses`,
  `openai-responses:openai`, `commandcode:openai`

`RequestFn` is a plain `fn` pointer (`fn(&mut RequestContext<'_>, Value) -> Value`) and `ResponseFn`
returns `Vec<Value>`; translators carry no state, so trait objects would be the wrong shape.

`translate_request` runs: `strip_content_types`, `normalize_thinking_config`, `ensure_tool_call_ids`,
`fix_missing_tool_responses`, `capture_thinking`, `resolve_session_id`, `apply_thinking`,
`filter_to_openai_format`, and `prepare_claude_request`.

`apply_thinking` carries per-provider quirks that must not be flattened (`thinking.rs`). The `zai`
arm disables reasoning with `enable_thinking: false`, because Z.ai ignores `thinking.disabled`, and
sends `reasoning_effort` only when the model's capability row reports the effort is supported. The
Gemini arms raise `maxOutputTokens` to a floor keyed to the budget or level, capped by the model's
max output, so the thinking budget fits.

**Responses tools survive the trip through Chat Completions.** Chat knows only flat function tools. A
Responses client can also declare *custom* (freeform) tools and *namespaced* ones, which is how
Codex groups its own. `translator/responses_tools.rs` flattens both to names within the 64
characters providers accept and records how to rebuild each call. The record travels beside the
body as `ResponsesTools`, never on the wire. Two declarations that collide, or a `tool_choice` that
names an undeclared tool, answer 400 instead of calling the wrong tool.

`translate_response` has a **null-chunk flush contract**: a translator may return an empty `Vec` (or
a `Value::Null` item) to mean "nothing to emit yet", and the stream must not treat that as
end-of-stream. Get this wrong and SSE streams truncate intermittently.

`ResponseState` carries per-request translator state, passed as `&mut ResponseState` alongside the
chunk. Anything a translator invents beyond the typed fields lives in `ResponseState::extra`, so the
state struct does not need editing for every new translator.

## Executors

`executors/mod.rs` holds the special-executor map: `Arc<dyn Executor>` entries for the providers that
need custom code — `codex`, `commandcode`, `opencode`, `opencode-go` and `codebuddy-intl`.
`get_executor` falls back to a per-provider cached `DefaultExecutor`, which serves every
OpenAI-compatible provider.

The `Executor` trait's default methods provide the URL fallback loop, per-status retry with backoff,
connect-timeout abort, and the `should_retry` / `parse_error` / `refresh_credentials` /
`retry_delay` hooks. The loop borrows the provider's overrides and uses the runtime
defaults for missing entries. Each URL has one attempt counter across statuses. Advancing
to the next fallback resets the counter. Backoff drops the rejected response and wakes on
cancellation, including Codex overload retries. Debug logging omits the outbound URL and
the full JSON reply.

`DefaultExecutor` provides: registry-driven auth descriptors, OpenAI/Anthropic-compatible URL
building, `anthropic-beta` selection, generic OAuth refresh grants.

The `Anthropic-Beta` header **merges** the selected flag list with any `anthropic-beta` the client
sent (`merge_anthropic_beta` in `providers/shared.rs`); it never overwrites the client's. A client
carrying a beta the selector does not know must keep it on the request, so a `claude` /
`anthropic-compatible-*` call writes the union, deduplicated and trimmed.

Claude OAuth aligns `x-claude-code-session-id` with the session the client already announced. When
the header is absent and the bearer token is an `sk-ant-oat` token, `DefaultExecutor` derives it from
`metadata.user_id.session_id` (`session_manager.rs::extract_claude_code_session`), accepting either a
JSON `{session_id}` object or a plain string with a leading `claude:` stripped. The `sk-ant-oat` gate
keeps this to OAuth connections.

Binary upstreams decode **inside their own executor** and emit OpenAI-shaped SSE. They never go
through the translator:

- **CommandCode**: AI-SDK v5 NDJSON → OpenAI `chat.completion.chunk` SSE, re-framed by the executor.
  An upstream `error` event emits an error frame and ends the stream, matching the openai-responses
  translator. A generator that panicked here instead dropped the connection, so the client saw a
  truncated stream with no reason.

**CodeBuddy Intl sends the plugin's channel headers.** `www.codebuddy.ai` runs a per-request
channel check and rejects a call without the official plugin's identifiers — HTTP 400, code 11128
"request illegal", which never reaches the model. The transport declares
`auth.hooks: ["codebuddyHeaders"]`, and `apply_header_hooks` (`executors/default.rs`) implements the
hook: one fresh `X-Request-ID` reused as `X-Conversation-Request-ID` and `X-Conversation-Message-ID`,
plus an independent `X-Conversation-ID`. The header set has one definition, in the hook, so the
executor carries no second copy.

The hook runs **before** auth, which matters: a hook that ran after would be free to clobber the
bearer token. Adding a hook means adding a match arm *and* the registry key — a registry `hooks`
entry with no arm is a silent no-op.

**`DefaultExecutor` builds every outbound client through `http::tls_builder`.** A `reqwest` client
built directly would take reqwest's default verifier, which panics on Termux (see `RUNTIME.md`).
The same applies to credential-refresh and OAuth calls: those are bounded (a 30 s budget for OAuth,
the streaming first-chunk budget for a non-streaming body read) so a stalled upstream surfaces a
gateway timeout instead of holding the task open forever.

**OpenCode tool names are renamed on the way out and restored on the way back.**
`utils/fingerprint.rs` spells the tools OpenCode checks the way it expects. When two tools differ
only by case, the exact spelling keeps its name and the variant travels under an alias. The rename
map leaves the executor as `renamed_tools` and is applied to streams, whole JSON bodies, history and
`tool_choice` allowlists. A client therefore only ever sees names it declared.

## Reasoning replay

Some providers sign or encrypt their reasoning and expect it back on the next turn. Many clients
drop it, and a combo can hand one provider's opaque data to another, which rejects the request.
`services/thinking_replay.rs` handles both cases. It has one submodule per wire format: `chat`,
`claude` and `responses`.

- **Isolate.** `isolate_thinking_blocks` drops signed reasoning that belongs to another provider,
  account or conversation. Plain text reasoning stays where the target accepts it.
- **Capture.** When a turn finishes, its reasoning is stored under a digest chain over the owner, the
  prompt, the tools and every visible message. A turn that was cut off is not stored.
- **Prepare.** The next request of that conversation walks the same chain and restores each match.
  An edited or reordered history matches nothing.

Replay needs a conversation the client names itself, through a session header or body field. A
guessed session would mix unrelated conversations, so those requests are not stored. Requests that
continue with `previous_response_id` or `conversation` are not stored either.

`transport.thinkingReplay` in `registry.json` holds the provider rules. Endpoint settings win over
the provider's:

| Key | Meaning |
|---|---|
| `scope: "session"` | The provider accepts its reasoning back on another of the user's accounts |
| `recovery: "retry"` | Resend once without the reasoning when the provider refuses it |
| `protocol: "codex"`, `captureInExecutor` | Codex rules, applied inside its executor |
| `textOnly`, `textOnlyModels` | Reasoning is plain text here and nothing is signed |
| `preserveDetails` | Keep OpenRouter's `reasoning_details` |

**Codex recovery.** `invalid_encrypted_content`, as a status or inside the stream's first events,
marks the refused items as rejected and resends once without them. The account is not cooled for it.

`repos/thinking.rs` in `router-db` owns the storage: encrypted rows, a seven-day lifetime and a size
cap. Only reasoning is stored, not message text or tool arguments. Every storage failure is a miss,
and the request goes out as it would without the cache. See [`DB-PARITY.md`](DB-PARITY.md).

## Streaming

`utils/stream.rs` owns `SseStream`, with two modes:

- **Passthrough** (source format == target format): normalise chunks, extract usage.
- **Translate**: every upstream chunk through `translate_response`, plus the null-chunk flush,
  Responses terminal synthesis, and `[DONE]` emission.

`utils/stream_handler.rs` owns `pipe_with_disconnect` — abort, disconnect detection, the stall
watchdog and the idle keepalive frame.

**Pending counts follow the request lifetime.** The guard starts before the upstream call and moves
into the SSE body when streaming. Completion, errors and disconnects release it. The dashboard can
keep showing a live request past 60 seconds, and recent completed requests consume no tracking
memory. Dropping the SSE body also drops the upstream read timer.

**SSE framing borrows complete lines from the upstream bytes.** Only lines split across reads need
a buffer. The parser decodes UTF-8 after reassembling a line and writes each line's output before
processing the next one. The router ends the stream with a format-appropriate error when an
upstream line exceeds 16 MiB.

**A lane that thinks in the OpenRouter aliases needs a lift, and it is opt-in.** OpenCode Free's
MiMo route streams thinking as `reasoning` and `reasoning_details[]`, not `reasoning_content`, and
the response pipeline and usage accounting only read `reasoning_content`. The registry's
`quirks.reasoningAliasFields` turns on a passthrough lift that adds `reasoning_content` to a delta
carrying an alias, without touching the alias itself so a client that reads it still sees it. The
lift only ever adds: a delta already carrying `reasoning_content` is left alone.

**The stall timer runs while a raw upstream read is pending.** Each read has
`stall_timeout_ms` to complete. A client can take longer to consume a transformed frame without
being reported as an upstream stall.

**Idle keepalive.** The router's own stall budget is far longer than some clients'. Claude Code
aborts an SSE connection after roughly 10 s with no bytes, so a slow first token or a long reasoning
pause surfaced as a truncated stream and a fallback retry. After `SSE_KEEPALIVE_INTERVAL_MS` (5 s)
without a frame for the client, `stream_handler.rs` writes the SSE comment `: keepalive`.
Setting the interval to `0` disables it.

On abort, terminal bytes are written before closing; a completed stream is never followed by a
synthetic error frame.

The transform is an `FnOnce(ByteStream) -> ByteStream`. The response body owns the transform and
read timer, so dropping the body releases both. A `CancellationToken` also lets callers abort
the stream explicitly.

**Usage estimation is bounded work, not accumulation.** `build_transform_stream`
(`chat_core/streaming.rs`) estimates input tokens once from the request body when the stream is
built, so a full request `Value` is not held for the stream's life. The transform counts emitted
content and thinking length — in UTF-16 code units, matching JS `String.length` — instead of
retaining the text, and derives the output-token estimate (`length / 4`, minimum 1) when the upstream
sends no usage.

`handlers/chat_core/streaming.rs` also guards against a non-SSE upstream body (HTML error page) by
converting it to a sanitised JSON error.

`build_on_stream_complete` persists the final usage row and logs the done line.

The Codex executor waits through startup metadata and queue heartbeats before
it commits the SSE response. It can route a startup overload through the retry
and fallback path. The peek scans up to 256 KiB and stops after four minutes.

## Non-streaming and forced-SSE-to-JSON

When assembling SSE for a JSON client, both Chat Completions and Responses allow
120 seconds per upstream read and 128 MiB across the full stream. A timeout returns 504
so the next candidate can serve the request. Invalid or oversized streams return 502.
Chat Completions consumes complete lines as they arrive, keeps a partial line across
reads, and stops at `[DONE]` or EOF. It keeps the first event's identity, the latest
usage, accumulated text and reasoning, and up to 4,096 tool calls in index order.
Tool argument fragments append directly to each call's string. Live forwarding keeps
its own per-record and stall checks without an aggregate byte cap.

For ordinary buffered upstream replies the decoded JSON limit is 64 MiB. Error bodies
and unexpected HTML pages have a 256 KiB diagnostic limit and a ten-second read budget.
A missing or misleading Content-Length cannot disable the limit. A successful HTTP
status with an unexpected non-stream content type now yields 502 on the streaming path.
The account loop clears old errors only when the handler returns success. For a live
stream this happens at handoff, after the content-type check. A failed buffered
conversion marks the pending request as failed and returns to account fallback.

`handlers/chat_core/non_streaming.rs` holds hand-written whole-body response converters for Claude /
Responses → OpenAI, used when no registry entry exists — the registry's response translators
are streaming-shaped, and a non-streaming body needs one whole-body conversion instead.

`handlers/chat_core/sse_to_json.rs` handles the case where the provider forces streaming but the
client wants JSON: `parse_sse_to_openai_response` plus the Responses → Chat conversion. The branch
keys on the *upstream* format, not the client's.

`handlers/chat_core/responses_convert.rs` holds the Chat Completions → Responses converter that both
the non-streaming and forced-SSE handlers call (`completion_to_responses`). The two callers differ
only in the terminal `status`: `None` derives it from `finish_reason`, `Some("completed")` pins it.
One module holds the logic because a third module both siblings depend on has no import cycle, so two
near-identical copies are not needed.

`parse_sse_to_openai_response` always yields a `chat.completion`, so a forced-SSE request whose
client is Claude must be re-shaped with `open_ai_completion_to_claude_message` before it is returned.
Without that step a `/v1/messages` request comes back as HTTP 200 with an OpenAI `{"choices":[…]}`,
which Claude Code rejects as a malformed response. Both forced-SSE branches — the standard one and
the non-Responses tail of the Codex path — convert when the client format is Claude, through the same
helper the normal non-streaming path uses.

## Data model

Keep `serde_json::Value` as the hub format. The formats are lossy, provider-shaped, and mutated in
place; typed structs would mean a struct per wire format plus every provider quirk, and the pipeline
relies on unknown-field passthrough (`extend_fields`, vendor reasoning shapes). Type only the binary
boundaries.

Whole-valued floats serialize without a decimal point. `serde_json` writes an `f64` `35.0` where
`JSON.stringify(35)` writes `35`, and payloads here are byte-compared, so every whole number that
reaches a response goes through `js_json_number` (`translator/concerns/primitives.rs`). The
thinking-budget emission sites (`thinking.rs`) and the usage/quota builders are the callers in this
pipeline.

Private side channels stay out of the wire `Value`. `RequestMeta` carries `_toolNameMap` and
`_customToolNames`, and `ResponseState` carries its own scratch — if those keys were smuggled into the
body they would leak into the upstream request.

**Session identity.** `session_manager.rs` resolves the per-request session id from the client's
headers or body, falling back to an id derived from the connection. Three process-global stores
(runtime, assistant-text, continuation) are `LazyLock<Mutex<HashMap>>` with lazy TTL eviction on read
rather than a timer thread, a 2-hour TTL (`SESSION_TTL_MS`) and hard caps of 1000 / 5000 / 5000
entries. The generated id is `randomUUID() + Date.now()`, scoped per connection.

## Format detection

`translator/formats.rs` defines the format identifiers as `&str` constants rather than an enum,
because the same strings are registry keys (`"claude:openai"`) and model `targetFormat` values that
arrive as data; an enum would need a fallible parse at every boundary. The set is closed and is the
wire vocabulary the shared `concerns/`, `thinking` and `providers/service.rs` modules branch on. The
transports in this build declare `openai`, `openai-responses`, `claude` and `commandcode`.

`detect_format_by_endpoint(pathname, body)` picks the source format from the endpoint plus body shape:
`/v1/responses` → `openai-responses`, `/v1/messages` → `claude`, and a `/v1/chat/completions` body
carrying an `input[]` array → `openai`. `get_target_format` picks the provider's format;
`resolve_transport` prefers a multi-endpoint transport whose format matches the source, to avoid
translating at all.

A model may declare a `supportedFormats` list, which limits which transport applies. When the list is
present, `handle_chat_core` uses the runtime transport only if the list contains the source format;
otherwise it drops the transport and translates to the model's target format. This stops a
Claude-format request from routing an OpenAI-only model to `/messages`.

## Known translator limitations

The converters are deliberately lossy in a few places. A new maintainer should know these before
changing a translator:

| Limitation | Owner |
|---|---|
| A Claude image converts only when `source.type` is `base64`; a `url` source is skipped | `translator/request/claude_to_openai.rs` |
| A Claude `thinking` / `redacted_thinking` block has no conversion arm; replay restores what the target issued | `translator/request/claude_to_openai.rs` |
| `is_error` on a `tool_result` block is not carried into the OpenAI tool message | `translator/request/claude_to_openai.rs` |
| A `tool_result` image is moved to the following user turn — the OpenAI tool role is text-only | `translator/request/claude_to_openai.rs` |
| OpenAI→Claude always injects the "You are Claude Code" system prompt | `translator/request/openai_to_claude.rs`, `constants.rs` |
| `tool_choice:"none"` becomes `auto` | `translator/request/openai_to_claude.rs` |
| An `input_audio` part has no conversion arm | `translator/request/openai_to_claude.rs` |
| A Responses `function_call` with an empty name is skipped, which can leave an assistant turn with `tool_calls: []` | `translator/request/openai_responses.rs` |
| A Responses `input_image` falls back to using `file_id` as the image URL | `translator/request/openai_responses.rs` |

**Changing one of these is a behaviour change, not a cleanup.** Give it its own changelog entry and a
test that pins the new output, so a future reader can tell an intentional fix from a regression.

## Account selection and fallback

`handlers/chat.rs` is the app-side entry: parse body, strip the 1M-context marker, expand combos, loop
over accounts.

- `get_provider_credentials(db, provider, exclude_connection_ids, model, preferred_connection_id)`
  returns an `AccountSelection` — `Selected`, `AllRateLimited` or `None` (`services/auth.rs`).
- `check_and_refresh_token` refreshes before the call.
- On failure: `mark_account_unavailable(db, connection_id, status, error_text, provider, model,
  resets_at_ms)` returns `should_fallback`. Per-model cooldown is stored as `modelLock_<model>` in the
  connection's `data` blob, with exponential backoff (`BACKOFF_BASE_MS` 2s doubling, capped at
  `BACKOFF_MAX_MS` 5 min and `BACKOFF_MAX_LEVEL` 15) and a provider-reported rate-limit cooldown
  capped at `MAX_RATE_LIMIT_COOLDOWN_MS` (30 min). `ERROR_RULES` in `services/account_fallback.rs`
  classifies statuses and error text, text rules first. An unclassified client error
  (400/405/406/409/413/422) comes back `should_fallback: false, request_scoped: true`: the account is
  healthy and stays in rotation, and a combo advances to the next member rather than ending. Combos
  return the first such member's own status and message when no member can serve the request.
- `clear_account_error` on success resets `testStatus`/`lastError` **only when no active locks
  remain**, clears the succeeded model's lock, and drops expired locks. Getting this wrong permanently
  disables an account.

A relay-generated status never cools the account. When a request goes through the Vercel relay
(`proxy_options.vercel_relay_url` is set) and the response carries a `520`–`527`,
`is_relay_edge_error` returns true and `call_provider` skips
`mark_account_unavailable`, returning the status as-is: Cloudflare's edge generated it, the provider
never saw the request, and a healthy credential must not leave rotation. Direct provider 5xx
handling, including the 429 URL fallback, is unchanged.

Combos: `handle_combo_chat` (fallback / round-robin with sticky limit) and `handle_fusion_chat`
(fan-out to N models with quorum grace plus a judge pass), both in `services/combo.rs`. Strategy comes
from per-combo `comboStrategies[name].fallbackStrategy`, else the global `comboStrategy`, defaulting
to `fallback`. Rotation state is a process-global map — not persisted, lost on restart.

**A cycle is rejected while expanding, not discovered by exhausting the stack.** Expansion carries
the chain of combo names being resolved; a name already in the chain answers 400 `Combo cycle:
a -> b -> a`, and a chain longer than `MAX_COMBO_DEPTH` (16) answers `Combo nesting exceeds 16
levels`. Without the chain, a combo naming itself re-entered expansion until the stack ran out — the
abort surfaced as `thread 'tokio-rt-worker' (...) has overflowed its stack`, and raising the stack
size only moved the failure. A member that leads back into the chain is skipped while a sibling
can still answer. `POST`/`PUT /api/combos` also reject a cycle at save time, so the stored
graph never holds one. The 16-level cap is for a deep but acyclic nest, which is legitimate.

**A 2xx with nothing in it does not win the combo.** `is_zero_content_response` (`services/combo.rs`)
treats a response with no assistant text, no tool call and no reasoning as a non-answer, so the next
model gets a turn instead — unless this was the last seat, where the empty response is returned
rather than nothing at all.

**The runtime stack is pinned to 8 MiB.** `server_runtime` in `main.rs` sets it explicitly
(`RUNTIME_STACK_SIZE`). Tokio otherwise leaves the choice to `std::thread`, which uses 2 MiB on both
Unix and Windows. This is headroom for the recursive JSON walkers, not a fix for the cycle above.

**Members are ordered by what the request carries.** `CapabilityRanker`
(`services/capacity_adapter.rs`) puts each member in a tier: it takes every input and feature, it
takes every input, or it would lose one. A nested combo ranks as its best single model, because one
member that reads PDFs and another that hears audio cannot serve a request carrying both. Ordering
is stable, so fallback and round-robin order survive within a tier.

**A nested combo hands its last resorts back.** `ComboQueue` runs the members of a nested combo that
fit the request, then returns the ones that would drop an image or file. The parent tries them after
its own capable members. An image request reaches a sibling that can see before a nested model that
cannot.

**The capacity adapter only fills a gap.** `augment_models_with_capacity_adapter` adds adapter models
ahead of the rest when no configured route, nested combos included, takes the inputs.
`strip_for_adapter_model` then trims history to the adapter's window. It drops whole tool exchanges
from the middle, because a result without its call is a 400 on strict providers. System messages and
the current user turn always stay.

Bypass handling runs **before** combo rotation so naming/warmup requests do not consume rotation slots.

Claude Code marks a 1M-context request as `<model>[1m]`; `strip_model_context_marker` removes the
marker before resolution (`utils/model_markers.rs`).

## Provider prompt caching

Codex derives a cache-routing key from the conversation when the client omits one. The key and
the upstream session header come from the same request. Per-request correlation IDs are excluded
from cache routing, and concurrent compact requests each keep their own upstream path.

Direct Anthropic Messages requests preserve the client's cache controls. Set
`NINERUSTROUTER_ANTHROPIC_AUTO_CACHE=1` to opt unmarked requests into Anthropic's automatic
five-minute prompt cache. The provider applies cache-write pricing. Block-level anchors apply to
compatible gateways.

Responses SSE is folded one event at a time when the caller requests JSON. The terminal usage
preserves the provider's cached-input details. OpenAI-style totals already include this subset.
The fold returns a gateway error on a transport failure, an event over 16 MiB or an output index
outside the 4,096 supported positions. Responses tool-call IDs that exceed 64 bytes are shortened
at a UTF-8 character boundary.

## Token savers

All fail-open: any error returns `None` and leaves the body untouched, and none may throw out of the
hook.

- **RTK** (`rtk/`): compresses `tool_result` content in place. Skips results flagged as errors
  (`is_error`) and file reads identified by their tool calls. Diffs, grep
  matches and numbered source listings pass through automatic detection.
  Build progress is compacted in place while diagnostic lines retain their order.
- **Caveman**: level from `cavemanLevel`; `lite` / `full` / `ultra`.
- **Ponytail**: level from `ponytailLevel`; `lite` / `full` / `ultra`.
- **Custom system prompt**: `customPromptEnabled` + `customPrompt`. Independent of the three savers
  above — its own toggle and text, appended to the same system slot — so it works with all of them
  off. Blank text is a no-op rather than an empty system message. The log line for the request
  shows it as `CUSTOMPROMPT:<chars>c`.

A request that carries `x-9router-token-saver: off` skips the whole block.

## CLI fingerprint headers

Providers that gate on client identity need a plausible CLI fingerprint. Each provider's header
block lives in `providers/registry.json` — Codex's `originator` and User-Agent, commandcode's CLI
headers, and the `Anthropic-Version` / `Anthropic-Beta` pair on the `claude` transports.

Two commandcode values are **not** registry constants and are computed per request in
`executors/commandcode.rs`: `x-project-slug` (a slug of the server's own cwd, standing in for the CLI
workspace the gateway does not have) and `x-session-id`, which is read from the **transformed body's
`threadId`** so the header and the body name one session. A fresh id is minted only when the body
carries none. `providers/shared.rs` holds the shared constants (`ANTHROPIC_API_VERSION`, the
beta list and `select_anthropic_beta`); the per-transport header values are the registry's, and are
written verbatim.

### User header overrides

Any of those headers can be replaced from the dashboard without a rebuild. The store is
`settings.providerOverrides`, keyed by canonical provider id and holding `{ headers: {..} }` per
provider — the same key 9router declares, so it is shared settings data and takes **no migration**
(`docs/DB-PARITY.md`).

Three pieces:

- `providers/overrides.rs` validates a payload (`MAX_HEADERS`, the name/value rules, and the
  `BLOCKED_HEADERS` set that refuses `authorization`, `cookie`, `content-type` and the other
  request-structure names) and exposes `builtin_headers(id)` — the registry `transport.headers` the
  UI diffs against and restores to.
- `services/auth.rs` reads the provider's slice off the shared settings snapshot when it builds the
  account's `Credentials.header_overrides`, so a failed settings read degrades to the built-in
  headers rather than failing account selection.
- `executors/executor.rs` calls `apply_header_overrides` **after** `build_headers`, so the override
  wins over the registry values, the hook-generated ids and auth. Last-wins is only safe because the
  blocked list keeps the override off the credential headers.

`GET`/`PUT /api/providers/{id}/overrides` are the dashboard surface. An empty `headers` object
deletes the provider's entry, which is what "restore defaults" sends.
