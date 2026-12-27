# Maintenance

## Routine checks

Run these checks after a dependency or data update, when an advisory arrives,
and periodically while the project is idle. Use a separate `DATA_DIR` for testing.

1. Read the installed version from `PROJECT_VERSION`. Keep the previous binary
   and a verified, private backup. See [Recovery](#recovery).
2. Run `cargo audit` at the repository root. In `web/` run `npm ci`,
   `npm audit` and `npm outdated`. Review warnings separately from vulnerabilities.
   The frontend uses npm and a committed package lock.
3. Update only what you intend to ship. For example, use `cargo update -p NAME`
   or, from `web/`, `npm update NAME`. Review lockfile changes, sources, new
   install scripts and any increase in the compiler requirement. Use the npm version
   named in `web/package.json`. If a plain `npm update` stops with `EALLOWREMOTE` for
   `@tailwindcss/oxide-wasm32-wasi`, name the packages, or add `--allow-remote=all` and
   check that every new `resolved` address is on `registry.npmjs.org`. Keep TypeScript
   and the Vue content mapper pinned together until you deliberately test an upgrade.
4. Run the [verification commands](TESTING.md#the-gate). Rebuild the dashboard
   **before** building the release binary. Open the binary's dashboard, test
   login and a configuration restore, then make a small request with a test provider.
5. Follow [Releasing](RELEASING.md) for a release. Update the changelog before
   setting `PROJECT_VERSION`. Run `node scripts/set-version.mjs` and verify
   with `node scripts/set-version.mjs --check`.

## Recovery

A dashboard or CLI JSON export restores configuration and credentials.
It omits usage history, disabled models, saved model lists, stored reasoning and identity files. Keep a separate
private copy of the complete data directory for disaster recovery.

- Stop all processes writing to the shared database before copying the directory.
  Include the entire `db/` folder and identity files. Protect any external
  `JWT_SECRET` and other service environment settings separately.
- Test restoration in a new directory with `DATA_DIR` set explicitly and a
  different port. Avoid running two instances with the same real refresh
  tokens. Prefer a test account or an offline copy.
- Check the expected providers, key restrictions and usage dates. Keep the
  original directory intact until the restored instance is verified.
- To roll back an incompatible migration, restore the matching data snapshot
  and binary together. A newer shared schema needs a compatibility check.
  See [database parity](DB-PARITY.md).

## What can require code changes

| Symptom | Check |
|---|---|
| One provider starts returning errors | Verify endpoints, auth flow, required headers and response format. Data edits may be enough for model changes. Wire changes often need executor or translator work. |
| Tokens stop refreshing | Check client registration, token rotation and clock skew. See [credentials](OAUTH-AND-CREDENTIALS.md). |
| Multiple TLS failures | Check system time and OS trust roots. Android also uses bundled roots and Termux certificates. |
| Daily usage shifts to the wrong date | Verify the host time zone and time zone data. UTC timestamps and local daily buckets have different purposes. |
| An upgrade breaks the build | Check `rust-toolchain.toml` and the workspace `rust-version`. Recheck both frontend projects after a compiler change. |
| A network client stops connecting after 0.1.15 | The default listener is loopback. See [bind settings](RUNTIME.md#port-and-host-overrides) and [security](../SECURITY.md). |

Provider definitions live in `crates/router-sse/src/providers/registry.json`.
Keep the entries, transport lookup and model aliases consistent. Pricing and
metadata live in `crates/router-sse/src/catalog/catalog.json`. The dashboard
reads the registry from the server. See [architecture](PLAN.md) and
[the code map](CODEBASE-MAP.md) before changing a provider's protocol.
