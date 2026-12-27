//! The auth guard, path tables included.
//!
//! The tables are data, not policy invented here: an existing deployment's
//! client depends on exactly these classifications. `PROTECTED_API_PATHS` is
//! kept as a documented constant even though nothing reads it, because the
//! published contract includes it.
//!
//! Three jobs are covered here: derive the client IP from the TCP socket,
//! strip client-supplied forwarding headers, and trust them only from a
//! loopback peer. `RequestFacts` is built from `ConnectInfo`, and
//! `is_loopback_addr` below does the loopback test.

use std::borrow::Cow;
use std::net::IpAddr;

use axum::http::HeaderMap;

use crate::auth::login_limiter::{is_loopback_addr, is_loopback_hostname};

/// The header the CLI sends to prove it is the local tool.
pub const CLI_TOKEN_HEADER: &str = "x-9r-cli-token";
/// `CLI_TOKEN_SALT`.
pub const CLI_TOKEN_SALT: &str = "9r-cli-auth";

/// No auth required; the LLM API has its own key check inside the handler.
pub const PUBLIC_API_PATHS: &[&str] = &[
    "/api/health",
    "/api/init",
    "/api/auth/login",
    "/api/auth/logout",
    "/api/auth/status",
    "/api/version",
    "/api/settings/require-login",
    // Public documentation: the skills page copies this URL for the user to
    // paste into an external AI, which holds no session cookie. See
    // `routes/skills.rs`.
    "/api/skills",
];

/// LLM endpoints that carry their own API-key auth. Kept as root-level
/// rewrites too, because the guard runs before the rewrites.
///
/// `/systemone` is a deliberate hardening divergence: it is not in the root
/// rewrite list, so without this entry its handler's key gate would be the
/// only check and a remote keyless caller would get through whenever that
/// setting is off. Listing it here gives it the same guard-level key
/// requirement as `/v1`.
pub const PUBLIC_PREFIXES: &[&str] = &[
    "/v1",
    "/v1beta",
    "/api/v1",
    "/codex",
    "/responses",
    "/systemone",
];

/// Always require a JWT or the local CLI token, regardless of `requireLogin`.
pub const ALWAYS_PROTECTED: &[&str] = &[
    "/api/shutdown",
    "/api/settings/database",
    "/api/version/shutdown",
    "/api/version/update",
];

/// Routes that spawn child processes or write the user's real dotfiles. The
/// tunnel, headroom, cowork, MCP and cursor/kiro auto-import entries left with
/// those subsystems; the three kept CLI-tool writers stay because they mutate
/// `~/.codex`, `~/.claude` and `~/.hermes`.
pub const LOCAL_ONLY_PATHS: &[&str] = &[
    "/api/auth/reset-password",
    "/api/cli-tools/claude-settings",
    "/api/cli-tools/codex-settings",
    "/api/cli-tools/hermes-settings",
];

/// What the guard decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuardKind {
    Allow,
    /// A JSON body `{ "error": <message> }` at `status`.
    Deny {
        status: u16,
        error: &'static str,
    },
    /// Send the browser to `location`.
    Redirect {
        location: &'static str,
    },
}

/// The request facts the guard needs, already derived from the socket by the
/// caller. Anything the client could have forged has been dropped by then.
#[derive(Debug, Clone, Default)]
pub struct RequestFacts {
    /// TCP peer address, from axum's `ConnectInfo`.
    pub peer: Option<IpAddr>,
    /// `x-forwarded-for`, only meaningful when `peer` is loopback.
    pub x_forwarded_for: Option<String>,
    /// `x-real-ip`, likewise.
    pub x_real_ip: Option<String>,
    /// `origin`, absent on legitimate OAuth redirects.
    pub origin: Option<String>,
    /// `host`, when present, must be a loopback host for local access.
    pub host: Option<String>,
    /// The `auth_token` cookie.
    pub auth_token: Option<String>,
    /// The `x-9r-cli-token` header.
    pub cli_token: Option<String>,
}

impl RequestFacts {
    /// Whether the request arrived through a reverse proxy.
    fn via_proxy(&self) -> bool {
        self.x_forwarded_for.is_some() || self.x_real_ip.is_some()
    }

    /// The peer address after the proxy-trust rule.
    fn peer_is_loopback(&self) -> bool {
        self.peer.is_some_and(is_loopback_addr)
    }

    pub fn is_local(&self) -> bool {
        if self.via_proxy() {
            return false;
        }
        if !self.peer_is_loopback()
            || self
                .host
                .as_deref()
                .is_some_and(|host| !is_loopback_hostname(host))
        {
            return false;
        }
        match self.origin.as_deref() {
            // An absent Origin is allowed: OAuth redirects send none.
            None => true,
            Some(origin) => origin_hostname(origin).is_some_and(|h| is_loopback_hostname(&h)),
        }
    }
}

/// The origin's hostname, or `None` for an unparseable origin.
fn origin_hostname(origin: &str) -> Option<String> {
    url::Url::parse(origin).ok()?.host_str().map(str::to_string)
}

/// The host-side state the guard consults. A trait so the decision can be
/// tested without a database.
pub trait GuardState {
    /// Whether the token matches the local CLI token.
    fn has_valid_cli_token(&self, token: Option<&str>) -> bool;
    /// Only direct loopback callers can opt out of login.
    fn require_login(&self) -> impl Future<Output = bool> + Send;
    /// A valid JWT, with no `requireLogin` fallback. The always-protected
    /// routes need a real credential even when login is off.
    fn has_valid_session(&self, auth_token: Option<&str>) -> bool;
    /// Whether the key matches a stored API key.
    fn has_valid_api_key(&self, key: &str) -> impl Future<Output = bool> + Send;
}

pub fn is_public_llm_api(pathname: &str) -> bool {
    matches_prefix(PUBLIC_PREFIXES, pathname)
}

pub fn is_public_api(pathname: &str) -> bool {
    is_public_llm_api(pathname) || matches_prefix(PUBLIC_API_PATHS, pathname)
}

/// The client's API key: `Authorization: Bearer`, `x-api-key`, `x-goog-api-key`,
/// then `?key=` in the raw query string. An empty source falls through.
///
/// The guard and the `/v1` handlers both call this. A second reading of the same
/// request could pick another key, and an unknown key carries no restrictions.
pub fn extract_api_key<'a>(headers: &'a HeaderMap, query: Option<&'a str>) -> Option<Cow<'a, str>> {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    [
        header("authorization").and_then(|value| value.strip_prefix("Bearer ")),
        header("x-api-key"),
        header("x-goog-api-key"),
    ]
    .into_iter()
    .flatten()
    .find(|key| !key.is_empty())
    .map(Cow::Borrowed)
    .or_else(|| {
        url::form_urlencoded::parse(query?.as_bytes())
            .find(|(name, value)| name == "key" && !value.is_empty())
            .map(|(_, value)| value)
    })
}

pub async fn can_access_public_llm_api<S: GuardState>(
    facts: &RequestFacts,
    state: &S,
    api_key: Option<&str>,
) -> bool {
    if facts.is_local() {
        return true;
    }
    if state.has_valid_cli_token(facts.cli_token.as_deref()) {
        return true;
    }
    match api_key {
        Some(key) => state.has_valid_api_key(key).await,
        None => false,
    }
}

async fn dashboard_access<S: GuardState>(facts: &RequestFacts, state: &S) -> bool {
    state.has_valid_session(facts.auth_token.as_deref())
        || (facts.is_local() && !state.require_login().await)
}

pub async fn can_access_local_only_route<S: GuardState>(facts: &RequestFacts, state: &S) -> bool {
    if state.has_valid_cli_token(facts.cli_token.as_deref()) {
        return true;
    }
    facts.is_local() && dashboard_access(facts, state).await
}

/// `api_key` is the value `extract_api_key` returned, if any.
pub async fn evaluate<S: GuardState>(
    pathname: &str,
    facts: &RequestFacts,
    state: &S,
    api_key: Option<&str>,
) -> GuardKind {
    if matches_prefix(LOCAL_ONLY_PATHS, pathname) {
        if can_access_local_only_route(facts, state).await {
            return GuardKind::Allow;
        }
        return GuardKind::Deny {
            status: 403,
            error: "Local only: CLI token required",
        };
    }

    if matches_prefix(ALWAYS_PROTECTED, pathname) {
        if state.has_valid_cli_token(facts.cli_token.as_deref())
            || state.has_valid_session(facts.auth_token.as_deref())
        {
            return GuardKind::Allow;
        }
        return GuardKind::Deny {
            status: 401,
            error: "Unauthorized",
        };
    }

    if is_public_llm_api(pathname) {
        if can_access_public_llm_api(facts, state, api_key).await {
            return GuardKind::Allow;
        }
        return GuardKind::Deny {
            status: 401,
            error: "API key required for remote API access",
        };
    }

    // Deny by default for /api/*: the public allow-list bypasses, everything
    // else needs auth.
    if pathname.starts_with("/api/") {
        if is_public_api(pathname) {
            return GuardKind::Allow;
        }
        if state.has_valid_cli_token(facts.cli_token.as_deref())
            || dashboard_access(facts, state).await
        {
            return GuardKind::Allow;
        }
        return GuardKind::Deny {
            status: 401,
            error: "Unauthorized",
        };
    }

    if pathname.starts_with("/dashboard") {
        if dashboard_access(facts, state).await {
            return GuardKind::Allow;
        }
        return GuardKind::Redirect { location: "/login" };
    }

    if pathname == "/" {
        return GuardKind::Redirect {
            location: "/dashboard",
        };
    }

    GuardKind::Allow
}

fn matches_prefix(list: &[&str], pathname: &str) -> bool {
    list.iter().any(|p| {
        pathname == *p
            || (pathname.starts_with(p) && pathname.as_bytes().get(p.len()) == Some(&b'/'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        require_login: bool,
        cli: bool,
        authenticated: bool,
        api_key: bool,
    }

    impl Default for Fake {
        fn default() -> Self {
            Self {
                require_login: true,
                cli: false,
                authenticated: false,
                api_key: false,
            }
        }
    }

    impl GuardState for Fake {
        fn has_valid_cli_token(&self, token: Option<&str>) -> bool {
            self.cli && token.is_some()
        }
        async fn require_login(&self) -> bool {
            self.require_login
        }
        fn has_valid_session(&self, token: Option<&str>) -> bool {
            self.authenticated && token.is_some()
        }
        async fn has_valid_api_key(&self, _key: &str) -> bool {
            self.api_key
        }
    }

    fn local() -> RequestFacts {
        RequestFacts {
            peer: Some("127.0.0.1".parse().unwrap()),
            ..Default::default()
        }
    }

    fn remote() -> RequestFacts {
        RequestFacts {
            peer: Some("203.0.113.9".parse().unwrap()),
            ..Default::default()
        }
    }

    #[test]
    fn prefix_matching_needs_a_boundary() {
        assert!(matches_prefix(&["/v1"], "/v1"));
        assert!(matches_prefix(&["/v1"], "/v1/models"));
        assert!(!matches_prefix(&["/v1"], "/v1beta"));
        assert!(!matches_prefix(&["/v1"], "/v1x"));
    }

    #[test]
    fn public_paths_and_prefixes() {
        assert!(is_public_api("/api/health"));
        assert!(is_public_api("/api/auth/login"));
        assert!(is_public_api("/v1/chat/completions"));
        assert!(is_public_api("/api/v1/models"));
        assert!(is_public_api("/codex/anything"));
        assert!(is_public_api("/responses"));
        assert!(is_public_api("/api/skills/9router/SKILL.md"));
        assert!(!is_public_api("/api/keys"));
        // `/systemone` is a root rewrite not in the list above, so without the
        // entry it would fall through every branch and reach the handler
        // unauthenticated. Listing it gives it the same guard-level key
        // requirement as `/v1`.
        assert!(is_public_llm_api("/systemone"));
    }

    #[tokio::test]
    async fn local_requests_allow_the_llm_api() {
        let state = Fake::default();
        assert!(can_access_public_llm_api(&local(), &state, None).await);
        assert!(!can_access_public_llm_api(&remote(), &state, None).await);
        assert_eq!(
            evaluate("/v1/models", &local(), &state, None).await,
            GuardKind::Allow
        );
        assert_eq!(
            evaluate("/v1/models", &remote(), &state, None).await,
            GuardKind::Deny {
                status: 401,
                error: "API key required for remote API access"
            }
        );
    }

    #[tokio::test]
    async fn a_remote_llm_request_needs_a_valid_api_key() {
        let state = Fake {
            api_key: true,
            ..Default::default()
        };
        assert!(can_access_public_llm_api(&remote(), &state, Some("sk-x")).await);
        assert!(!can_access_public_llm_api(&remote(), &state, None).await);
        // A key the store rejects is no better than no key.
        assert!(!can_access_public_llm_api(&remote(), &Fake::default(), Some("sk-x")).await);
        assert_eq!(
            evaluate("/v1/models", &remote(), &state, Some("sk-x")).await,
            GuardKind::Allow
        );
    }

    #[tokio::test]
    async fn cli_token_opens_everything_local_only() {
        let state = Fake {
            cli: true,
            ..Default::default()
        };
        let mut facts = remote();
        facts.cli_token = Some("token".into());
        assert!(can_access_local_only_route(&facts, &state).await);
        assert_eq!(
            evaluate("/api/auth/reset-password", &facts, &state, None).await,
            GuardKind::Allow
        );
        assert_eq!(
            evaluate("/api/version/update", &facts, &state, None).await,
            GuardKind::Allow
        );
    }

    #[tokio::test]
    async fn local_only_route_needs_local_or_cli() {
        let state = Fake::default();
        assert_eq!(
            evaluate("/api/auth/reset-password", &remote(), &state, None).await,
            GuardKind::Deny {
                status: 403,
                error: "Local only: CLI token required"
            }
        );
        // Local but unauthenticated is still refused: localness and
        // authentication are both required.
        assert_eq!(
            evaluate("/api/auth/reset-password", &local(), &state, None).await,
            GuardKind::Deny {
                status: 403,
                error: "Local only: CLI token required"
            }
        );
        let state = Fake {
            authenticated: true,
            ..Default::default()
        };
        let mut facts = local();
        facts.auth_token = Some("jwt".into());
        assert_eq!(
            evaluate("/api/auth/reset-password", &facts, &state, None).await,
            GuardKind::Allow
        );
    }

    #[tokio::test]
    async fn always_protected_needs_a_real_token_even_with_require_login_off() {
        let state = Fake {
            require_login: false,
            ..Default::default()
        };
        assert_eq!(
            evaluate("/api/settings/database", &remote(), &state, None).await,
            GuardKind::Deny {
                status: 401,
                error: "Unauthorized"
            }
        );

        // A session cookie still opens it.
        let authed = Fake {
            require_login: false,
            authenticated: true,
            ..Default::default()
        };
        let mut facts = remote();
        facts.auth_token = Some("jwt".into());
        assert_eq!(
            evaluate("/api/settings/database", &facts, &authed, None).await,
            GuardKind::Allow
        );

        let strict = Fake::default();
        assert_eq!(
            evaluate("/api/settings/database", &remote(), &strict, None).await,
            GuardKind::Deny {
                status: 401,
                error: "Unauthorized"
            }
        );
    }

    #[tokio::test]
    async fn api_routes_deny_by_default_but_allow_the_list() {
        let state = Fake::default();
        assert_eq!(
            evaluate("/api/health", &remote(), &state, None).await,
            GuardKind::Allow
        );
        assert_eq!(
            evaluate("/api/keys", &remote(), &state, None).await,
            GuardKind::Deny {
                status: 401,
                error: "Unauthorized"
            }
        );
    }

    #[tokio::test]
    async fn dashboard_redirects_to_login_when_require_login() {
        let state = Fake::default();
        assert_eq!(
            evaluate("/dashboard", &remote(), &state, None).await,
            GuardKind::Redirect { location: "/login" }
        );
        assert_eq!(
            evaluate("/", &remote(), &state, None).await,
            GuardKind::Redirect {
                location: "/dashboard"
            }
        );
    }

    #[tokio::test]
    async fn disabling_login_only_opens_the_local_dashboard() {
        let state = Fake {
            require_login: false,
            ..Default::default()
        };
        let forwarded = RequestFacts {
            x_real_ip: Some("203.0.113.9".into()),
            ..local()
        };
        let nonlocal_host = RequestFacts {
            host: Some("external.example:20129".into()),
            ..local()
        };
        for facts in [remote(), forwarded, nonlocal_host] {
            assert_eq!(
                evaluate("/dashboard", &facts, &state, None).await,
                GuardKind::Redirect { location: "/login" }
            );
            assert!(matches!(
                evaluate("/api/keys", &facts, &state, None).await,
                GuardKind::Deny { status: 401, .. }
            ));
        }
        for path in ["/dashboard", "/api/keys"] {
            assert_eq!(
                evaluate(path, &local(), &state, None).await,
                GuardKind::Allow
            );
        }
    }

    #[tokio::test]
    async fn an_authenticated_dashboard_request_passes() {
        let state = Fake {
            authenticated: true,
            ..Default::default()
        };
        let mut facts = remote();
        facts.auth_token = Some("jwt".into());
        assert_eq!(
            evaluate("/dashboard", &facts, &state, None).await,
            GuardKind::Allow
        );
    }

    #[test]
    fn via_proxy_disables_localness() {
        let facts = RequestFacts {
            peer: Some("127.0.0.1".parse().unwrap()),
            x_forwarded_for: Some("203.0.113.9".into()),
            ..Default::default()
        };
        assert!(!facts.is_local());
    }

    #[test]
    fn a_non_loopback_origin_disables_localness() {
        let mut facts = local();
        facts.origin = Some("https://evil.example".into());
        assert!(!facts.is_local());
        facts.origin = Some("http://localhost:5173".into());
        assert!(facts.is_local());
        facts.origin = Some("http://[::1]:20129".into());
        assert!(facts.is_local());
        // An unparseable origin is a reject, not a pass.
        facts.origin = Some("not a url".into());
        assert!(!facts.is_local());
    }

    #[test]
    fn a_remote_peer_is_never_local() {
        assert!(!remote().is_local());
        let mut facts = remote();
        facts.origin = Some("http://localhost".into());
        assert!(
            !facts.is_local(),
            "loopback origin does not launder the peer"
        );
    }

    fn key(pairs: &[(&'static str, &'static str)], query: Option<&str>) -> Option<String> {
        let headers: HeaderMap = pairs
            .iter()
            .map(|(name, value)| {
                (
                    axum::http::HeaderName::from_static(name),
                    axum::http::HeaderValue::from_static(value),
                )
            })
            .collect();
        extract_api_key(&headers, query).map(Cow::into_owned)
    }

    #[test]
    fn api_key_extraction_follows_the_reference_order() {
        let (bearer, basic) = (("authorization", "Bearer a"), ("authorization", "Basic z"));
        let (api, goog) = (("x-api-key", "b"), ("x-goog-api-key", "c"));
        let query = Some("key=d");
        assert_eq!(key(&[bearer, api, goog], query).as_deref(), Some("a"));
        assert_eq!(key(&[basic, api, goog], query).as_deref(), Some("b"));
        assert_eq!(key(&[goog], query).as_deref(), Some("c"));
        assert_eq!(key(&[], query).as_deref(), Some("d"));
        assert_eq!(key(&[basic], Some("other=1")), None);
        assert_eq!(key(&[], None), None);
    }

    #[test]
    fn empty_keys_fall_through_and_the_first_query_key_wins() {
        let empty = [("authorization", "Bearer "), ("x-api-key", "")];
        assert_eq!(key(&empty, Some("key=&key=d%2B1")).as_deref(), Some("d+1"));
        assert_eq!(key(&[], Some("key=d&key=e")).as_deref(), Some("d"));
    }
}
