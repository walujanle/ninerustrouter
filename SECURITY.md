# Security

## Reporting a vulnerability

Use [GitHub private reporting](https://github.com/walujanle/ninerustrouter/security/advisories/new).
Include the affected version, OS, bind address, relevant settings, impact and
reproduction steps. Remove credentials, cookies and private data from examples.
Only the latest release is supported.

## Deployment checklist

- Keep the default `127.0.0.1:20129` listener unless another host needs access.
  `-H` or `--host` takes a local IP or interface name and overrides `HOSTNAME`.
  A name selects one network address at startup. The server also listens on
  `127.0.0.1` on the same port. The local login exemption still requires a
  direct loopback request. Binding `0.0.0.0` exposes every IPv4 interface.
- Set a unique `INITIAL_PASSWORD` before first use or change the password
  locally in **Profile**. The local default is public. Any process on the
  host may be able to use it. Keep local login and API key checks enabled.
- The listener uses **plain HTTP**. For remote use, terminate TLS at a trusted
  proxy, set `AUTH_COOKIE_SECURE=true`, restrict direct network access and
  have the proxy replace inbound `X-Forwarded-For` or `X-Real-IP` with the
  actual client address. A proxy on loopback that strips both headers and
  rewrites Host can make its traffic appear local.
- Protect `DATA_DIR`, backups and CLI configurations with OS permissions.
  New Unix data and backup directories request `0700` and secret files use
  `0600`. Check existing directories, SQLite files, WAL files and Windows ACLs
  separately. Keep exported JSON out of source control and shared folders.
- Use **serve** under a service manager. The launcher commands **start** and
  **stop** can terminate another application using the configured port.

## Access rules

The server enforces the rules in `crates/router-server/src/auth/guard.rs`.
The dashboard checks `/api/auth/status` to mirror them.

| Resource | Access |
|---|---|
| Public status, login, logout and bundled skill documentation | See `PUBLIC_API_PATHS` for the full list. |
| Dashboard and ordinary dashboard API | A session, or the local login exemption for direct loopback requests. The API also accepts the CLI token. |
| Database import and export | A verified CLI token, or a session plus the current password. |
| Shutdown and version actions in `ALWAYS_PROTECTED` | A session or verified CLI token even when local login is off. |
| Local settings writers and password reset | Verified CLI token or an authorized local caller. |
| Model API | The guard requires a valid API key or CLI token for nonlocal calls. Individual handlers can also enforce key settings and model access. |

The local exemption requires a loopback socket, no `X-Forwarded-For` or
`X-Real-IP`, and loopback Host and Origin when present. Keep in mind that
other programs on the machine share this trust boundary. Browser CORS is
permissive for client compatibility. It does not grant a session.
Prefer API key headers to `?key=`, which can appear in logs and URL histories.

Passwords are stored as bcrypt hashes after setup. Before setup the initial
password comes from the environment or the local default. Remote login with
the built-in password is refused. A password reset clears the stored hash
and restores this initial-password behavior.

The `auth_token` cookie is HttpOnly and SameSite=Lax. A signed dashboard
session needs `authenticated: true` and an unexpired integer `exp`. New
sessions last 24 hours. Logout clears that browser's cookie. A password change
does not invalidate copies of previously issued tokens. To revoke all sessions,
rotate the signing secret and restart every instance sharing it. A nonblank
`JWT_SECRET` overrides the generated `DATA_DIR/jwt-secret`. Keep it private.

## Stored and transmitted data

- SQLite stores provider credentials, OAuth tokens, gateway keys and settings.
  Usage rows may contain the caller's key. The database and JSON exports
  are unencrypted. Configuration exports include credentials and can include
  the dashboard password hash. Imported settings can change the login policy.
  Restore only trusted backups.
- Logs and troubleshooting output can contain identifiers, upstream errors
  and request metadata. Review them before sharing. See [runtime behavior](docs/RUNTIME.md).
- The gateway sends requests to selected providers. Token refresh, catalog
  sync, release checks and optional quota checks can contact external services
  in the background. The dashboard can also deploy relays when requested.
- Administrators can configure provider endpoints, local services, proxies
  and relays. Treat this as permission to make outbound requests from the host.
  Do not assume that public search URL checks cover administrative probes,
  private providers or proxy-side DNS. Restrict egress as appropriate.
- The dashboard uses same-origin scripts and API connections. Inline CSS
  remains available for dynamic layout. The OAuth result page permits its
  own closing script. See [frontend serving](docs/FRONTEND.md#serving).

## Updates

Verify the release archive against its SHA-256 sidecar before unpacking.
Run `cargo audit` and `npm audit` in their respective project directories
when maintaining a source build. Review warnings and lower-severity findings
even when a command succeeds. See [Maintenance](docs/MAINTENANCE.md).
