# Testing Strategy

`cargo test --workspace --locked` runs colocated Rust unit tests and the
combo-cycle and header-override integration tests under `crates/router-sse/tests/`.
Most tests construct their own payloads and use an in-memory or temporary SQLite database.

The async tests cover the axum handlers. A route test assembles the real `Router` and drives it with `tower::ServiceExt::oneshot`, so the route table is exercised, not just the handler function. `router-db` tests open an in-memory connection and apply the real `PRAGMA_SQL`.

The route table is also asserted by construction: `Router::route` panics when a path and method are registered twice, and that panic fires only when the router is assembled, so a unit test on a handler never catches it. `app::tests::router_builds_without_duplicate_routes` builds the real `Router` from an `AppState` over a scratch database and fails CI if two registrations collide.

Two modules named `*_test.rs` are production code, not test files: `router-server/src/routes/models_test.rs` (the `/api/models/test` route) and `router-sse/src/services/proxy_test.rs` (the proxy reachability check behind `/api/settings/proxy-test`).

The `router-server` listener tests use real TCP sockets. They cover an IPv6
loopback bind alongside `127.0.0.1` on the same OS-assigned port, peer
addresses, wildcard handling and cleanup after a conflicting loopback bind.

## What the tests read

Two committed JSON files are embedded in the binary with `include_str!` and parsed once into `LazyLock` statics: `router-sse/src/providers/registry.json` (the provider registry, the source of truth) and `router-sse/src/catalog/catalog.json` (pricing and model metadata). Tests assert against the parsed data, not a separate fixture file.

## Test approaches

### 1. Golden fixtures

Assert the exact bytes the code emits.

- `json_col::stringify_json` is the byte-level JSON writer; its tests pin insertion order, `null` handling, and the rule that a missing value becomes `null` with the key kept.
- `schema` tests pin the literal `CREATE TABLE` text for `settings`, `kv` and `usageHistory`.
- `time` tests pin the RFC 3339 millisecond form (`2026-01-01T00:00:00.000Z`).
- `primitives::js_json_number` writes a finite whole number as an integer. `serde_json` renders the `f64` `35.0` as `35.0`, where `JSON.stringify(35)` writes `35`, so every whole-valued number that is byte-compared against the client (quota bars, percentages, thinking budgets, embedding dimensions) goes through this helper rather than `json!`.

**Requires `preserve_order`.** Every crate enables the `serde_json` feature, because key insertion order and the `null`-versus-omitted distinction are part of the wire and storage contract. A test that compares JSON compares bytes, not values.

### 2. DB round trip

The database is shared with 9router and the schema is byte-identical, so a round trip proves the file is readable by both installs. This is not a value assertion, it is an actual round trip:

1. Create a fresh DB.
2. Write through ninerustrouter: a settings update, a connection upsert, a combo, an API key, a usage record.
3. Reopen it and confirm the same `schemaVersion`, with every value read back.
4. `sqlite3 <file> .schema` from both installs must be identical after step 1 and again after step 2.
5. Compare the raw TEXT of one settings row and one connection row written by each side. **Byte equality, not JSON equality.**

Step 5 is the one that catches key ordering and date precision; steps 1 to 4 pass with a sorted-key serializer and a second-precision clock.

The in-crate tests cover the parts that need no second process: `driver` tests assert the PRAGMAs (`journal_mode = wal`, `busy_timeout = 5000`), transaction rollback, commit, and pool reuse; `migrations` tests assert `ensure_schema` creates every table, stamps `schemaVersion` and is idempotent; every repo round-trips its own rows. Opening a real shared file from two processes is the manual step.

### Gateway regression checks

The Rust suite checks assembly across split UTF-8 and CRLF boundaries, open connections
after `[DONE]`, retry cancellation, cumulative response limits, DNS validation and
same-origin redirects. The server tests cover API cache defaults and key precedence.

For a local parser comparison, build each revision in release mode. Pass the same
4,096 Chat Completions SSE events to `parse_sse_to_openai_response` with one eight-byte
content delta per event. Repeat with eight-byte argument fragments for one tool call.
Check that each result has 32,768 bytes. Discard four warm-ups, time 100 iterations
per case and report median and p95 separately from HTTP timings.

### 3. Differential harness

The way to catch a translation regression end to end: record real request bodies, replay them, and diff the upstream request ninerustrouter produces and the SSE frame sequence it returns against the recording. The `/api/translator/*` debug routes (`console-logs`, `load`, `save`, `send`, `translate`) record and replay a single translation and can seed the corpus.

This is not automated today. The translator tests in `router-sse` cover the individual format pairs.

### 4. Pinned cross-implementation vectors

Where a function only has to agree with an implementation outside this repo, the
test pins vectors produced by that implementation rather than by a second copy of
the same logic here.

The case that motivated the rule was the DeepSeek browser-session proof-of-work,
a port of upstream's `deepseek-pow-hash.js` whose digests were generated from
upstream's own solver. That provider and its executor were removed along with the
`webCookie` category, so the vectors went with them; the rule stands for any
future port of an external algorithm.

A vector test earns its place only when the reference is genuinely external. Two
copies of the same Rust function prove nothing about either.

## Known-bugs decision

A bug that is confirmed but not fixed in the same change stays visible in the suite. Either the test asserts the correct behaviour and the fix lands with it, or the test is `#[ignore = "..."]` with the reason. Hiding a bug by deleting its test is not an option, and every fix updates the `docs/` page that owns the area, like any other behaviour change.

## Test isolation

Tests run in parallel in one process, so two kinds of shared state need care.

A test that opens the database gets its own data directory — `router-server` builds one under the OS temp dir keyed by process id and label — because SQLite refuses two writers on one file.

A test that mutates a process-global store serializes with the other tests that touch it. One such store is cleared between cases: the combo rotation cursor (`rotation_guard` in `services/combo.rs`). The guard is a process-wide `Mutex` whose lock recovers from poisoning, so one failing test does not cascade into false failures in the rest.

## The gate

```
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
cargo audit
node scripts/set-version.mjs --check

(cd web && npm ci && npm run build && ./node_modules/.bin/biome ci && npm test && npm audit)
cargo build --release --locked
```

Use the local Biome binary to run its CI checks. Read audit output even if the
commands succeed. RustSec can report maintenance warnings without a failing exit code.

## Registry registration

`crates/router-sse/src/translator/mod.rs` builds the translator registry from one `register_all()` that lists every `(from, to)` pair in a single place. `registry()` wraps it in a `LazyLock`, so it is built once per process and cannot be half-initialised.

A translator that is not registered never runs, and the failure is silent: translation is skipped and the request goes out untranslated. Three tests guard the invariant.

- `every_kept_pair_is_registered` asserts every pair resolves to a function.
- `registry_lookup_respects_pair_order` pins the key as the exact ordered pair, so `claude→openai` and `openai→claude` are separate registrations.
- `unregistered_provider_pairs_return_none` pins that an unknown pair returns `None` rather than falling back to a bridge.

Add a pair by editing `register_all`. Do not introduce an import that registers on a side effect.

## Real-provider tests

Live-provider tests make network calls and are opt-in, never part of required CI. Gate them behind an environment variable and mark them `#[ignore]` so `cargo test --workspace` skips them by default. They read active connections from the shared database under the 9router data directory (`~/.9router`, or `%APPDATA%\9router` on Windows) and treat 401, 402, 403 and 429 as credential problems to skip, not failures.

No such test ships today; the executor tests use local inputs.

## Coverage gaps

- The frontend unit suite (`web/test/*.test.ts`) runs via `npm test` in Node's built-in test runner. `npm run build` checks the Vue app and Vite config with TypeScript 7.1 RC before running Biome and Vite. Browser interactions and the production CSP need a browser check against the Rust server.
  - Use an isolated data directory. Check phone and desktop sizes, both themes, keyboard focus in
    the navigation drawer and nested dialogs, and the browser console for CSP violations. Include
    populated quota and usage tables. Wide tables should scroll within their own panels.
  - Switch between Usage, Console Log, Quota Tracker and Endpoint. Check that streams close on
    exit and scheduled refreshes pause in hidden tabs. Stop a streaming chat reply and verify the
    partial message survives navigation. A failed key-list request must never provision a key.
  - With more than 50 model groups, verify that the Usage table can find a group on a later
    page, expand it with the keyboard and sort all groups by total cost. Test an unavailable
    reporting period and confirm that the previous totals disappear.
  - In the pricing editor, enter fractional rates across two providers before saving. Check
    that an unsuccessful reset shows an error and keeps the pending edits.
- Cross-application DB parity and the differential harness still need manual checks. Repository tests use in-memory SQLite and server tests exercise temporary files.


## Release smoke test

Start the binary with a new `DATA_DIR`, an unused port and test credentials.
Confirm `/api/health`, `/api/version` and the JavaScript-disabled login page.
Try a wrong password followed by the correct one. Inspect Profile on a phone
and desktop. Press Enter in **Export Provider Keys** with no selection and
verify that the dialog stays open. Download a backup with a non-ASCII password,
compare it with `ninerustrouter backup` and restore it into a test instance.
Try an invalid section and check that previous data survives. Disable local
login, open a fresh browser session and repeat the backup. A request through
a forwarding proxy must still require login.
