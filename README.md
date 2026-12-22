# NineRustRouter

NineRustRouter runs an AI gateway and a browser dashboard on your computer.
Connect providers with API keys or OAuth, then use one OpenAI-compatible
base URL. The gateway translates requests, tries fallback models and accounts,
and records usage in SQLite. Automatic quota tracking is optional.

The project follows [9router](https://github.com/decolua/9router) by decolua.
The two apps use the same data directory and schema. Back up your data before
switching and avoid concurrent writers. See [database compatibility](docs/DB-PARITY.md)
and the attribution in [LICENSE](LICENSE).

## Install and run

1. Download the archive for your platform and its `.sha256` file from
   [Releases](https://github.com/walujanle/ninerustrouter/releases/latest).
   Check the archive digest before extracting it. Windows uses ZIP. Linux,
   macOS and Android use tar.gz. On Termux, choose Android aarch64.
2. Put the executable on your `PATH` and run `ninerustrouter serve`.
   The release includes the dashboard. No Node.js installation is needed to run it.
3. Open [the dashboard](http://127.0.0.1:20129/dashboard). On first use,
   sign in with `INITIAL_PASSWORD` if set, otherwise use `123456` locally.
   Set a unique password in **Profile** before adding credentials.
4. Add a provider, choose a model, then configure your client with
   `http://127.0.0.1:20129/v1` and an API key from the dashboard.
   A key can be limited to certain models, to a budget and to an expiry date.

**Upgrading from 0.1.15 or earlier?** The default listener is now
`127.0.0.1:20129`. For a network bind, explicitly set `--host` or a numeric
`HOSTNAME`. Remote and forwarded requests still require dashboard login when
local login is off. The gateway serves plain HTTP. For remote access, use a
TLS reverse proxy and follow the [security checklist](SECURITY.md).

## Commands

| Command | Behavior |
|---|---|
| `ninerustrouter serve` | Run in the foreground. An occupied port causes startup to fail. |
| `ninerustrouter serve --port 8080` | Choose another port. |
| `ninerustrouter interfaces` | List interface names and IP addresses. |
| `ninerustrouter resolve-host wlan0` | Check the local address without starting the gateway. |
| `ninerustrouter serve --host wlan0` | Bind in the foreground to the selected interface's current address. |
| `ninerustrouter --host "Wi-Fi"` | Run `start` with a Windows adapter name. |
| `ninerustrouter start` | Stop the port holder, start the gateway and supervise restarts. Also the default with no command. |
| `ninerustrouter stop` | Stop the process holding the selected port. |
| `ninerustrouter backup` | Prompt to save a JSON configuration backup. |
| `ninerustrouter update-check` | Print the installed version and the releases link. |

**Check port ownership before using `start` or `stop`.** These commands can
terminate unrelated processes. Use `serve` when a service manager handles restarts.

Use the exact name printed by `interfaces`, such as `wlan0`, `swlan0` or
`tun0` on Android or Linux, `en0` on macOS, or `"Ethernet 2"` on Windows.
You can also pass a local IPv4 or IPv6 address, such as `--host 192.168.1.20`
or `--host ::1`. A specific network address keeps `127.0.0.1` available on
the same port. For example, if `wlan0` has address `192.168.1.20`, running
`ninerustrouter serve --host wlan0` serves the same dashboard at both
`http://127.0.0.1:20129/dashboard` and `http://192.168.1.20:20129/dashboard`.
The API is available under `/v1` at both addresses. Restart after the network IP
changes. See [address selection](docs/RUNTIME.md#port-and-host-overrides).

## Data and recovery

The default database is `%APPDATA%\9router\db\data.sqlite` on Windows and
`~/.9router/db/data.sqlite` elsewhere. Set `DATA_DIR` to choose a separate
directory. Export environment settings in the shell or service manager.
[.env.example](.env.example) lists the options.

**Protect backup files like passwords.** A JSON backup contains configuration
and credentials. Importing it in **Profile** replaces the included sections.
Usage history, disabled models and identity files are outside this backup.
For full recovery, keep a private copy of the entire data directory with both
apps stopped. See [backup destinations and restore steps](docs/RUNTIME.md#cli-data-backups).

Without JavaScript, use [health](http://127.0.0.1:20129/api/health),
[version](http://127.0.0.1:20129/api/version), the CLI or an API client.
Interactive dashboard controls require JavaScript.

## Build and verify

Use `build.bat` on Windows, `./build.sh` on Linux or macOS, or
`./build-android.sh` for Android. The scripts write to `ninerustrouter-binary/`.
For a manual build, use the pinned Rust toolchain, Node.js 26.15.1
and npm 12.2.3.
Build the dashboard first so Cargo embeds it.

```sh
(cd web && npm ci && npm run build && npm test && npm audit)
cargo build --release --locked
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo fmt --all --check
cargo audit
node scripts/set-version.mjs --check
```

The workspace declares Rust 1.89 as its minimum. TypeScript 7.1.2 checks
Vue templates and the Vite configuration. Keep the compiler and mapper pins
in [web/package.json](web/package.json) during routine upgrades.

See [Maintenance](docs/MAINTENANCE.md), [Testing](docs/TESTING.md),
[Architecture](docs/PLAN.md) and [Releasing](docs/RELEASING.md).
Report security issues [privately](SECURITY.md#reporting-a-vulnerability).
Licensed under the MIT license.
