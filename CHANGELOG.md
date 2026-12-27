# Changelog

All notable changes to this project are documented here. Format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versioning is semantic.

## [Unreleased]

## [0.1.26] - 2026-12-27

A clearer dashboard, with more space between controls and one layout for every
dialog.

### Changed

- Buttons and fields have standard sizes, and related controls sit in groups with
  space between them. Delete stands apart from the other actions.
- On a touch screen, buttons, fields and switches have a larger tap area.
- Labels and notes are at least 12 px. Some were 9 px.
- Dialogs show Cancel first and the main action last, on the right.
- The quota tracker separates filters, actions on accounts and refresh. Its
  buttons keep their labels on a phone.
- The models of a provider line up in a grid, and long model IDs wrap instead of
  being cut off.
- The usage charts use one colour.

### Fixed

- The API key field in the connection dialogs fills the width next to Check.

## [0.1.25] - 2026-12-27

Fixes for accounts, proxies and API keys, with refactors and optimizations in
usage statistics and token refresh.

### Security

- A request that repeats `key` in its address can no longer get around the allowed
  models and usage limit of its API key. This affected the list of models, and
  other requests when Require API key was off.
- Image links to a private address in NAT64 form are blocked.
- The dashboard loads images only from the gateway itself.

### Fixed

- The auto quota tracker switches an account back on when its quota returns. It
  used to leave the account off.
- A new sign-in token is saved when the client disconnects during a refresh, and
  other changes to the account no longer overwrite it.
- Token refresh works through relay proxies. It always failed there.
- Codex requests that fail together share one token refresh. CodeBuddy accounts
  now refresh after a rejected request.
- The outbound proxy now covers key checks, relay deployment, the model catalog
  and the update check.
- Strict Proxy now applies to chat requests.
- A relay proxy keeps the port of a provider address that has its own.
- Gemini addresses accept model names that contain a slash.
- With automatic update checks off, a visitor can no longer start one.
- A database from a newer 9router keeps its version number.
- Error, warning and success text is easier to read in both themes. More buttons,
  fields and scroll areas work with a keyboard and a screen reader.

### Changed

- API key limits no longer slow down requests as the usage history grows. With
  400,000 records, a request took 2 ms instead of 162 ms in our test.
- Statistics for one API key load faster and use much less memory.

## [0.1.24] - 2026-12-24

A new Chat page, and a key export form that fits its content.

### Added

- Chat shows Markdown: tables, lists, links and code blocks with a copy button.
  HTML in a reply stays text, and an image shows as a link instead of loading.
- You can copy a reply, ask for it again, and edit your last question.
- You can paste or drop images into Chat.
- You can search your chats, and start or delete one from the list.
- The provider key export has a Select all box and shows how many providers are
  selected.

### Changed

- Chat has a new layout for phones, tablets and wide screens. Your chats are in a
  side panel, or in a drawer on smaller screens. You choose the combo and the web
  combos in the message box.
- On a touch screen, Enter adds a line in Chat. Use the send button to send.

### Fixed

- The provider key export form no longer scrolls sideways or cuts off the number
  of keys.
- Chat no longer pulls you back to the end when you scroll up during a reply.

## [0.1.23] - 2026-12-24

A test fix. The gateway and the dashboard behave as in 0.1.22, which was not
tagged, so this release also delivers the changes listed under 0.1.22.

### Fixed

- The usage event test no longer fails at random when another test records usage
  at the same time.

## [0.1.22] - 2026-12-24

Web search in Chat, and clearer names across the dashboard.

### Added

- Chat can search the web and read pages through your web search and web fetch
  combos. The model decides when to look something up, and the reply lists its
  sources. A Web button turns this off. If a combo refuses the web tools, it
  answers without them.

### Changed

- Chat lists your combos instead of the models of every account. Saved chats stay,
  and continue with the combo you choose.
- `GET /api/usage/request-logs` returns one object per request instead of a line
  of text. `GET /api/usage/logs` still returns text.

### Fixed

- The request log no longer shifts its columns when an account name contains `|`.
- Successful requests show in green in the request log. They looked unfinished.
- The request log and the provider key export show the names of custom providers
  instead of their IDs.
- `tool_choice: "none"` now reaches Claude models. It was sent as `auto`, so the
  model could still call tools.

## [0.1.21] - 2026-12-23

Improvements, refactors and optimizations across the gateway and the dashboard.

### Security

- Changing the password and exporting or importing a backup now count towards the
  login lockout. Before, those forms accepted unlimited password guesses.
- Password attempts sent in parallel share one budget, so they can no longer get
  past the limit of five.
- A key limited to certain models no longer reaches other models through the
  capacity adapter.

### Added

- API keys can have a note, a usage limit in dollars or tokens (total, daily,
  weekly or monthly) and an expiry date. The Endpoint page shows how much of the
  limit is used. See `docs/USAGE-BY-KEY.md`.
- Chat is in the sidebar, and the Usage page links to the price editor.
- `serve`, and `start` without a terminal, write logs to stderr for service managers.

### Changed

- The LLM API accepts requests up to 64 MB, up from 8 MB, for images and documents.
- An expired key answers 401 `key_expired`. A key over its limit answers 429
  `quota_exceeded`.
- Claude Code, Codex and Hermes settings are written in one step. A file that
  cannot be parsed is left alone and reported. It used to be treated as empty.
- Saving Claude Code settings replaces the stored key with the one you chose.
- The price editor saves only the rows you changed.
- The dashboard asks before every delete and shows the server's reason when a
  change fails.
- Invalid JSON sent to the dashboard API answers 400 instead of 500.

### Fixed

- Replies that are not streamed now count in usage, cost and key limits. They were
  never recorded.
- The Chat page works while API keys are required, which is the default.
- Your own prices are used when the cost of a request is recorded. They were
  saved but ignored.
- Renaming a combo keeps its strategy. A new combo no longer inherits the
  strategy of a deleted one with the same name.
- The Ollama endpoint `/v1/api/chat` keeps tool calls, reports errors with their
  status and supports `stream: false`.
- Chat no longer sends failed or empty replies back to the model, shows errors
  that arrive during a reply, and keeps long conversations that contain images.
- A request that times out in the dashboard shows an error instead of nothing.
- A provider account that has not been tested yet shows as added. The Providers
  page used to say "No connections".

### Removed

- The `ENABLE_REQUEST_LOGS` and `ENABLE_TRANSLATOR` variables, which had no effect.
  The Translator page is always available.

## [0.1.20] - 2026-12-23

Brings over the changes from 9router 0.6.5 that apply to the providers shipped here.

### Security

- The gateway now stores the reasoning that providers sign or encrypt, so a
  conversation can continue when the client drops it. It is encrypted in the
  database, kept for seven days and left out of backups. The key is a new file,
  `auth/thinking-cache.key`, in the data directory.
- The Cloudflare relay no longer forwards headers that identify the caller, such
  as `x-forwarded-for` and `cf-connecting-ip`. Redeploy existing relays to get this.
- A malformed upstream stream line is logged by its length only. The log used to
  include up to 100 characters of it.

### Added

- Model lists come from each connected provider and refresh every six hours. If a
  refresh fails, the last saved list stays. The provider page shows the last sync
  and has a Refresh button.
- `GET /api/usage/keys` reports usage for every API key, including unused ones.
  It and `GET /api/usage/stats` accept `keyId`. See `docs/USAGE-BY-KEY.md`.
- OpenRouter accounts show credits, budget and the free requests left today.
- New models for Mistral, NVIDIA, OpenCode Go, CodeBuddy and BazaarLink, with
  limits and prices. Prices and limits for Claude Opus and Sonnet 5.6.
- Persistent reasoning effort for GPT-6.3 Astra in Codex.

### Changed

- The database gains a `thinkingCache` table (schema version 3), the same one
  9router 0.6.5 adds. A backup is taken before the upgrade, as usual.
- Providers that can serve a request now are listed first on the Providers page.
- Console Log colours each line by its log level.
- DeepSeek V4 Pro cost estimates use the current off-peak price.

### Fixed

- Combos look inside nested combos when a request carries an image, file, audio
  or video, and try every member that accepts it before one that would drop it.
- Trimming a long history no longer separates a tool call from its result.
- Codex tool namespaces and custom tools work through providers that only accept
  Chat Completions.
- OpenCode replies use the tool names the client declared. They used to come back
  renamed, so clients rejected the call. Tools that differ only by case both work.
- Reasoning from one provider or account is no longer sent to another that
  rejects it. Codex retries once without reasoning it refuses.
- Codex model discovery sends the current client version. It was stuck on an old
  one, which hid newer models.
- Muse Ember 1.1 on OpenCode Go uses the Responses API and supports `max` effort.
- Requests translated from Claude format respect the model's output limit.
- CodeBuddy uses the limits its service reports.
- NVIDIA Nemotron 3.5 Lightning no longer returns empty answers.

## [0.1.19] - 2026-12-21

### Changed

- Manual dashboard builds now use Node.js 26.15.1, npm 12.2.3 and
  TypeScript 7.1.2. The Rust build uses toolchain 1.100.1.
- Updated the dashboard and gateway dependencies, including the usage
  dashboard’s topology graph and the gateway’s async runtime.

## [0.1.18] - 2026-12-18

### Fixed

- Binding to a specific IP or interface now keeps `127.0.0.1` available on
  the same port. The launcher, terminal UI and model probes use loopback.
  If either required address cannot bind, startup reports the conflict.

## [0.1.17] - 2026-12-17

### Added

- Bind to a network interface or IP address with `ninerustrouter --host wlan0`,
  `start --host` or `serve --host`. Both bare and bracketed IPv6 addresses work.
  Use `ninerustrouter interfaces` to find names and `resolve-host NAME` to
  check the chosen address before starting.

### Fixed

- The launcher, terminal UI and model tests now connect to the selected
  address. Unknown interfaces fail before the launcher stops a port holder.

## [0.1.16] - 2026-12-17

### Security

- The gateway now listens on 127.0.0.1 by default. For network access, set
  an explicit bind address with `--host` or `HOSTNAME` and configure authentication.
- New Unix data and backup directories are private. OAuth result pages now
  set a content security policy and disable caching.
- Disabling dashboard login now applies only to direct loopback requests.
  Remote and forwarded clients still need a session or valid CLI token.
- Backup imports and exports verify the CLI token before skipping the password
  check. Dashboard sessions require an expiry and an authenticated claim.

### Changed

- Background tasks and dashboard probes limit the size of buffered upstream
  replies. Oversized responses fail instead of consuming unbounded memory.
- The login page explains how to set up remote access from the host.

### Fixed

- A provider export needs a selection, including when confirmed with Enter.
  Invalid backup scopes and malformed sections are rejected before replacement.
  A scoped restore cannot overwrite an unrelated connection with the same ID.
- Backup downloads support passwords containing Unicode and spaces. The
  password prompt can sign you in when local login is optional.
- Usage reports handle time zones that skip midnight.

## [0.1.15] - 2026-12-17

### Added

- Usage tables support filtering groups by name and paging through large reports.

### Changed

- Chat clients requesting JSON can receive assembled replies as soon as the
  upstream sends `[DONE]`. Cancelled retries stop waiting during backoff.
- Buffered upstream JSON and modality responses are limited to 64 MiB.
  SSE assembled into JSON allows 128 MiB and a 120-second idle window.
  Live streaming keeps its existing record and stall limits.

### Fixed

- A failed chat response conversion no longer clears an account's cooldown.

### Security

- Direct search connections use validated DNS addresses. Search redirects
  must stay on the same origin to keep provider credentials private.
  Public URL checks require HTTP or HTTPS without embedded credentials.
- Dashboard API responses default to `no-store` unless the route declares
  its own cache policy. Gateway debug logs omit the full upstream chat
  response and the executor's outbound URL.
- The dashboard blocks base URL overrides and restricts stylesheets to the
  router's origin while keeping dynamic layout styles available.
- A failed key-list request no longer triggers automatic API key creation.

## [0.1.14] - 2026-12-17

### Added

- Codex serves GPT 6.3 Astra, including the extended-context variant.
  Command Code lists GLM 5.4, NVIDIA NIM lists MiniMax M3.1 Flash, and
  OpenCode Go serves Jev 1.14 through `/v1/systemone`.

### Changed

- Firecrawl uses the v2 scrape API and accepts Markdown and HTML output.
- The usage overview sorts groups by their displayed totals and preserves
  topology measurements as requests start and finish.

### Fixed

- Codex startup overloads can trigger failover after queue heartbeats.
  Stalled upstream Responses streams return a gateway timeout when the client
  requested JSON. Codex tool schemas omit unsupported keywords and patterns.
- Empty Claude tool calls stream valid JSON arguments. Token-saver prompts keep
  the Claude identity block first and preserve file-read results.
- Custom gateway model entries publish catalog limits when the connection
  prefix matches the catalog. Explicit vision and reasoning settings are
  honored for registered models.
- Dashboard model tests can use an active key that allows the selected model.
  Quota errors with provider-specific wording apply rate-limit backoff.

## [0.1.13] - 2026-12-05

### Added

- Run `ninerustrouter backup` to save a full, dashboard-compatible JSON backup
  after confirmation. Set `NINERUSTROUTER_BACKUP_DIR` to change the destination.

## [0.1.12] - 2026-12-05

### Changed

- Share routing configuration across SQLite connections and load it once when
  concurrent requests miss the cache.
- Reduce SSE buffering and copies. A slow client can consume a frame without
  triggering an upstream stall timeout between reads.

### Fixed

- Keep Responses tool-call IDs valid when truncation falls inside a UTF-8
  character.
- Return a gateway error when an upstream Responses stream fails while being
  converted to JSON.

### Security

- Bound the size of streamed SSE lines and buffered Responses events. Reject
  invalid Responses output indexes before they can expand the JSON response.

## [0.1.11] - 2026-12-05

### Fixed

- Normalize wrapped System One responses and record usage from the inner result.
- Refresh OpenCode free-model limits in the background, including the limits
  published for combo seats. OpenCode Go validation now requires a successful probe.
- Let NVIDIA asymmetric embedding examples choose query or passage input.
  Preview large embeddings without copying every vector into the display.
- Keep the dashboard usable when browser storage is blocked. Provide setup
  instructions and the API base path when JavaScript is disabled.

### Security

- Serve the dashboard with a Content Security Policy that allows its existing
  inline styles and restricts scripts to the gateway's origin.

## [0.1.10] - 2026-11-30

### Fixed

- Fixed Cargo warnings about unused workspace repository and description metadata when building NineRustRouter from source.

## [0.1.9] - 2026-11-30

### Security

- Updated the transitive `cookie` dependency to 0.18.3 (RUSTSEC-2026-0594).

## [0.1.8] - 2026-11-30

### Added

- Added an opt-in setting for five-minute prompt caching on Anthropic-compatible
  upstreams. Responses preserve upstream cached-input and cache-creation token
  counts where available.

### Changed

- Reduced router memory use during streaming, model catalog refreshes, and
  non-streaming responses assembled from upstream streams.
- The dashboard loads usage tabs on demand, revalidates cached registry and
  page assets, and stops background polling and streams when their views close.
- Replaced the Material Symbols Outlined font with inline SVG icons so dashboard
  controls render without waiting for an icon font download.

## [0.1.7] - 2026-11-23

### Added

- Token saver: a custom system prompt, with its own toggle and text, appended to
  every request independently of RTK, Caveman and Ponytail.
- A scoped backup: export only the providers you pick, and only their API-key
  connections, with the same password gate as the full database backup.

### Removed

- The `deepseek-web` provider and the browser-session (`webCookie`) provider
  category. Neither is reachable from the dashboard any more, and a connection
  row left over from one is inert.

### Fixed

- OpenCode Free's reasoning alias (`reasoning` / `reasoning_details[]`) is
  lifted into `reasoning_content` on the passthrough stream, so thinking reaches
  an OpenAI-shaped client instead of being dropped.
- OpenCode Go's DeepSeek models keep their thinking block on a tool-use turn
  whatever the thinking wire shape, so the Messages transport stops rejecting
  the pass-back.
- Codex reports itself as CLI 0.167.1 and Command Code as 1.88.5, so the
  upstream backends keep accepting the client identity.
- NVIDIA NIM gets its 90 s timeout and drops client metadata, which it rejects
  with a 400.

## [0.1.6] - 2026-11-23

### Added

- `/v1/models` publishes `thinking_levels` per model and `context_length` /
  `max_completion_tokens` on combo entries, so a client can build an effort
  selector and size a request from the gateway instead of a local table.

### Fixed

- A combo seat spelled `provider/model(level)` resolved to the 200k floor
  instead of the model's own window, because the `(level)` suffix and the
  provider alias were taken as part of the model id.
- The OpenCode free lane's models resolve their real context windows and
  thinking levels; ids the live catalog serves but the registry never listed
  no longer fall back to the floor.

### Security

- `url` 2.5.9 (RUSTSEC-2026-0592: a stack overflow on nested `blob:` URLs).

## [0.1.5] - 2026-11-05

### Added

- TinyFish as a web-search and web-fetch provider (`/v1/search`, `/v1/web/fetch`).
- Per-provider outbound header overrides. The registry headers each provider sends
  are now editable from the provider page, with a "Restore defaults" action that
  drops back to the built-in set.

### Removed

- The Poolside provider. Its free service has ended.

### Fixed

- Applying a proxy pool to an individual API key did nothing on a mouse click. The
  pool menu is teleported to `body`, and the outside-click handler closed it on the
  `mousedown` that preceded the option's `click`, so the selection was never sent.

## [0.1.4] - 2026-11-03

### Fixed

- The native Termux Android build compiles its bundled C. It used plain `clang`,
  so the `cc` crate passed `--target=aarch64-linux-android` with no API level,
  and Termux's `ndk-sysroot` `<sys/cdefs.h>` rejects an unversioned triple
  outright (`#error Unversioned target triples are not supported!`). Every C
  probe and the `jitterentropy` sources inside `aws-lc-sys` failed on it. The
  compiler is now `aarch64-linux-android-clang` from the same `clang` package, a
  wrapper that injects the versioned triple.

## [0.1.3] - 2026-11-03

### Fixed

- `build-android.sh` no longer aborts before building. It exported
  `CC_aarch64-linux-android`, which is not a legal shell identifier, so the
  export failed and `set -e` stopped the script at that line. The per-target
  compiler variables are now spelled with underscores, the form `cc-rs` also
  accepts.

## [0.1.2] - 2026-11-02

### Changed

- Linux, macOS and Android releases are published as `.tar.gz` instead of
  `.zip`. The tarball keeps the executable bit, so the unpacked binary runs
  without a `chmod +x` first. Windows still ships `.zip`.

## [0.1.1] - 2026-11-02

### Added

- Initial release.

### Fixed

- The declared toolchain floor is Rust 1.89. `rusqlite` 0.41 requires it, so
  the previous 1.88 claim no longer built.
