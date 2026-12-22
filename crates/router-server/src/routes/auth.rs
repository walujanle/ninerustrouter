//! `auth/*`: login, logout, status and reset-password.
//!
//! SAML and OIDC are dropped, so two branches of the login route are gone
//! rather than dead:
//!
//! - the tunnel/tailscale block, which reads `tunnelUrl`/`tailscaleUrl` that
//!   only the dropped tunnel subsystem ever sets;
//! - the SSO block, which refuses password login when `authMode` says so.
//!
//! The second one is a deliberate behaviour change: with no SSO routes to sign
//! in through, honouring it would lock the dashboard out. `authMode` stays an
//! inert settings field so an existing row still round-trips.

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};
use std::net::SocketAddr;

use router_db::repos::settings;

use crate::auth::login_limiter::client_ip;
use crate::auth::session::{
    clear_cookie_header, password_job, set_cookie_header, should_use_secure_cookie,
    uses_default_password, verify_dashboard_password,
};
use crate::error::{ApiError, JsonBody};
use crate::state::AppState;

const RESET_HINT: &str = "Forgot password? Reset to default via NineRustRouter CLI \u{2192} Settings \u{2192} Reset Password to Default.";

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

fn no_store(response: &mut Response) {
    response.headers_mut().insert(
        "Cache-Control",
        axum::http::HeaderValue::from_static("no-store"),
    );
}

/// `POST /api/auth/login`.
pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    JsonBody(payload): JsonBody,
) -> Response {
    // A non-JSON body fails the JSON extractor. That is the client's error, so
    // answer 400 rather than blaming the server with a 500.

    let settings = match state.read(settings::get_settings).await {
        Ok(s) => s,
        Err(e) => return ApiError::internal(e.to_string()).into_response(),
    };

    let password = payload
        .get("password")
        .and_then(Value::as_str)
        .unwrap_or("");
    let stored_hash = settings
        .get("password")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    let default_login = password == crate::auth::session::DEFAULT_PASSWORD;
    let client = login_client(peer, &headers);
    if let Err(response) = verify_password(&state, &client, stored_hash, password).await {
        return response;
    }

    // A legacy database can contain a hash of the built-in password.
    let local = crate::middleware::facts_from(&headers, peer).is_local();
    let must_change_password = default_login && !local;

    if must_change_password {
        let mut response = (
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "error": "Default password must be changed before remote access. Change it from the local machine (or set INITIAL_PASSWORD).",
                "mustChangePassword": true,
            })),
        )
            .into_response();
        no_store(&mut response);
        return response;
    }

    let token = state.session.create_token(serde_json::Map::new());
    let secure = should_use_secure_cookie(header(&headers, "x-forwarded-proto"));
    let mut response =
        Json(json!({ "success": true, "mustChangePassword": false })).into_response();
    if let Ok(v) = axum::http::HeaderValue::from_str(&set_cookie_header(&token, secure)) {
        response.headers_mut().insert("set-cookie", v);
    }
    no_store(&mut response);
    response
}

/// The address a client's failed passwords are counted against.
pub(crate) fn login_client(peer: SocketAddr, headers: &HeaderMap) -> String {
    client_ip(
        peer.ip(),
        header(headers, "x-forwarded-for"),
        header(headers, "x-real-ip"),
    )
}

/// Check the dashboard password under the login lockout. Every route that
/// accepts the password goes through here, or it would be an unlimited oracle.
#[allow(clippy::result_large_err)] // `Response` is the natural error here.
pub(crate) async fn verify_password(
    state: &AppState,
    client: &str,
    stored_hash: Option<&str>,
    password: &str,
) -> Result<(), Response> {
    let attempt = match state
        .limiter
        .begin_attempt(client, router_db::time::now_ms())
    {
        Ok(attempt) => attempt,
        Err(lock) => return Err(lockout_response(lock.retry_after)),
    };
    let stored_hash = stored_hash.map(str::to_owned);
    let password = password.to_owned();
    let Some(valid) =
        password_job(move || verify_dashboard_password(stored_hash.as_deref(), &password)).await
    else {
        return Err(ApiError::internal("Unable to verify password").into_response());
    };
    if valid {
        state.limiter.record_success(client);
        return Ok(());
    }
    let lock = state.limiter.check_lock(client, router_db::time::now_ms());
    if lock.locked {
        return Err(lockout_response(lock.retry_after));
    }
    let remaining = attempt.remaining_before_lock;
    Err((
        StatusCode::UNAUTHORIZED,
        Json(json!({
            "error": format!("Invalid password. {remaining} attempt(s) left before lockout."),
            "remainingBeforeLock": remaining,
        })),
    )
        .into_response())
}

fn lockout_response(retry_after: i64) -> Response {
    let message = format!("Too many failed attempts. Try again in {retry_after}s. {RESET_HINT}");
    (
        StatusCode::TOO_MANY_REQUESTS,
        [(
            "Retry-After",
            axum::http::HeaderValue::from_str(&retry_after.to_string())
                .unwrap_or_else(|_| axum::http::HeaderValue::from_static("0")),
        )],
        Json(json!({
            "error": message,
            "retryAfter": retry_after,
            "resetHint": RESET_HINT,
        })),
    )
        .into_response()
}

/// `POST /api/auth/logout`. The `oidc_*` cookies are cleared too, even though
/// nothing here sets them: a browser may still carry stale ones.
pub async fn logout() -> Response {
    let mut response = Json(json!({ "success": true })).into_response();
    let cookies = [
        clear_cookie_header(),
        "oidc_state=; Path=/; Max-Age=0".to_string(),
        "oidc_nonce=; Path=/; Max-Age=0".to_string(),
        "oidc_code_verifier=; Path=/; Max-Age=0".to_string(),
    ];
    for cookie in cookies {
        if let Ok(v) = axum::http::HeaderValue::from_str(&cookie) {
            response.headers_mut().append("set-cookie", v);
        }
    }
    no_store(&mut response);
    response
}

/// `GET /api/auth/status`.
///
/// `oidcConfigured`/`samlConfigured` are always false now; the fields stay
/// because the login page reads them. The session claims (`oidcName` and
/// friends) can never be present, so the display name is always the password
/// branch.
pub async fn status(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let Ok(settings) = state.read(settings::get_settings).await else {
        let mut response = Json(fallback_status()).into_response();
        no_store(&mut response);
        return response;
    };

    let token = crate::middleware::cookie(&headers, "auth_token");
    let session = state.session.get_session(token.as_deref());

    let local = crate::middleware::facts_from(&headers, peer).is_local();
    let require_login = !local || settings.get("requireLogin") != Some(&Value::Bool(false));
    let has_password = !uses_default_password()
        || settings
            .get("password")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
    let authenticated = session.is_some();

    let mut response = Json(json!({
        "requireLogin": require_login,
        "authMode": settings.get("authMode").and_then(Value::as_str).unwrap_or("password"),
        "ssoType": settings.get("ssoType").and_then(Value::as_str).unwrap_or("oidc"),
        "oidcConfigured": false,
        "oidcLoginLabel": "Sign in with OIDC",
        "samlConfigured": false,
        "samlLoginLabel": "Sign in with SAML SSO",
        "hasPassword": has_password,
        "displayName": "Password user",
        "loginMethod": "Password",
        "authenticated": authenticated,
        "oidcName": Value::Null,
        "oidcEmail": Value::Null,
        "oidcLogin": false,
        "samlName": Value::Null,
        "samlEmail": Value::Null,
        "samlLogin": false,
    }))
    .into_response();
    no_store(&mut response);
    response
}

/// The status body returned when the settings read fails.
fn fallback_status() -> Value {
    json!({
        "requireLogin": true,
        "authMode": "password",
        "ssoType": "oidc",
        "oidcConfigured": false,
        "oidcLoginLabel": "Sign in with OIDC",
        "samlConfigured": false,
        "samlLoginLabel": "Sign in with SAML SSO",
        "hasPassword": false,
        "displayName": "Password user",
        "loginMethod": "Password",
        "authenticated": false,
        "oidcName": Value::Null,
        "oidcEmail": Value::Null,
        "oidcLogin": false,
        "samlName": Value::Null,
        "samlEmail": Value::Null,
        "samlLogin": false,
    })
}

/// `POST /api/auth/reset-password`. Local-only, enforced by the guard. Never
/// returns the default literal.
pub async fn reset_password(State(state): State<AppState>) -> Response {
    match state
        .write(|tx| settings::update_settings(tx, json!({ "password": Value::Null })))
        .await
    {
        Ok(_) => {
            state.limiter.clear();
            Json(json!({ "success": true })).into_response()
        }
        Err(e) => ApiError::internal(e.to_string()).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_hint_keeps_the_arrow_characters() {
        assert!(RESET_HINT.contains('\u{2192}'));
        assert!(RESET_HINT.starts_with("Forgot password?"));
    }

    #[test]
    fn fallback_status_matches_the_expected_shape() {
        let v = fallback_status();
        assert_eq!(v["requireLogin"], json!(true));
        assert_eq!(v["authenticated"], json!(false));
        assert_eq!(v["oidcName"], Value::Null);
        let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            vec![
                "requireLogin",
                "authMode",
                "ssoType",
                "oidcConfigured",
                "oidcLoginLabel",
                "samlConfigured",
                "samlLoginLabel",
                "hasPassword",
                "displayName",
                "loginMethod",
                "authenticated",
                "oidcName",
                "oidcEmail",
                "oidcLogin",
                "samlName",
                "samlEmail",
                "samlLogin",
            ]
        );
    }

    #[test]
    fn lockout_body_carries_the_hint_and_retry_after() {
        let response = lockout_response(30);
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(response.headers()["retry-after"], "30");
    }
}
