//! `settings/*`: the settings, database and proxy-test routes.
//!
//! `GET` and `PATCH` never emit the stored password hash or the OIDC client
//! secret; they emit `hasPassword` and `oidcConfigured` instead. Both carry
//! `Cache-Control: no-store`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

use router_sse::executors::http::apply_outbound_proxy_settings;
use router_sse::modalities::ssrf;
use router_sse::services::combo::reset_combo_rotation;
use router_sse::services::proxy_test::test_proxy_url;

use crate::auth::guard::CLI_TOKEN_HEADER;
use crate::auth::session::{
    DEFAULT_PASSWORD, hash_password, password_job, uses_default_password, verify_dashboard_password,
};
use crate::error::ApiError;
use crate::state::AppState;

const PASSWORD_HEADER: &str = "x-9r-password";
/// Secrets must never be mass-assigned from a request body (CWE-915).
const PROTECTED_SETTING_KEYS: [&str; 2] = ["password", "mitmSudoEncrypted"];

fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert("cache-control", "no-store".parse().unwrap());
    response
}

/// The response projection: drop the two secrets, add the two derived flags.
///
/// `has_password` is only added by `GET`.
fn safe_settings(settings: &Value, has_password: bool) -> Value {
    let mut out = match settings {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    let has_password_stored = !uses_default_password()
        || out
            .get("password")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty());
    out.shift_remove("password");
    out.shift_remove("currentPassword");
    out.shift_remove("newPassword");
    let oidc_client_secret = out
        .get("oidcClientSecret")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    out.shift_remove("oidcClientSecret");
    let oidc_configured = out
        .get("oidcIssuerUrl")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.is_empty())
        && out
            .get("oidcClientId")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.is_empty())
        && !oidc_client_secret.is_empty();
    out.insert("oidcConfigured".into(), json!(oidc_configured));
    if has_password {
        out.insert("hasPassword".into(), json!(has_password_stored));
    }
    Value::Object(out)
}

/// `GET /api/settings`.
pub async fn get(State(state): State<AppState>) -> Response {
    let settings = state.read(router_db::repos::settings::get_settings).await;
    let Ok(settings) = settings else {
        return ApiError::internal("Failed to get settings").into_response();
    };
    let mut body = match safe_settings(&settings, true) {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    body.insert(
        "enableRequestLogs".into(),
        json!(std::env::var("ENABLE_REQUEST_LOGS").as_deref() == Ok("true")),
    );
    body.insert(
        "enableTranslator".into(),
        json!(std::env::var("ENABLE_TRANSLATOR").as_deref() == Ok("true")),
    );
    no_store(Json(Value::Object(body)).into_response())
}

/// `PATCH /api/settings`.
pub async fn patch(
    State(state): State<AppState>,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(Json(payload)) = body else {
        return ApiError::internal("Failed to update settings").into_response();
    };
    let mut updates = match payload {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    for key in PROTECTED_SETTING_KEYS {
        updates.shift_remove(key);
    }

    // Form fields are never settings, even on malformed requests.
    let current = updates.shift_remove("currentPassword");
    let mut verified_hash = None;
    if let Some(new) = updates.shift_remove("newPassword") {
        let Some(new) = new
            .as_str()
            .filter(|s| !s.trim().is_empty() && *s != DEFAULT_PASSWORD)
        else {
            return ApiError::bad_request("Choose a non-empty password different from the default")
                .into_response();
        };
        let new = new.to_owned();
        let Ok(stored) = stored_password(&state).await else {
            return ApiError::internal("Failed to read settings").into_response();
        };
        let supplied = current
            .as_ref()
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if (stored.is_some() || !uses_default_password()) && supplied.is_none() {
            return ApiError::bad_request("Current password required").into_response();
        }
        verified_hash = Some(stored.clone());
        let supplied = supplied.map(str::to_owned);
        let result = password_job(move || {
            if supplied.is_some_and(|s| !verify_dashboard_password(stored.as_deref(), &s)) {
                return Err(ApiError::unauthorized("Invalid current password"));
            }
            hash_password(&new).map_err(|_| ApiError::internal("Failed to hash password"))
        })
        .await;
        match result {
            Some(Ok(hash)) => {
                updates.insert("password".into(), json!(hash));
            }
            Some(Err(error)) => return error.into_response(),
            _ => return ApiError::internal("Failed to update password").into_response(),
        }
    }

    // An empty OIDC client secret is deleted, not stored.
    if updates
        .get("oidcClientSecret")
        .and_then(Value::as_str)
        .is_none_or(|s| s.trim().is_empty())
        && updates.contains_key("oidcClientSecret")
    {
        updates.shift_remove("oidcClientSecret");
    }

    let touched_proxy = updates.contains_key("outboundProxyEnabled")
        || updates.contains_key("outboundProxyUrl")
        || updates.contains_key("outboundNoProxy");
    let touched_combo = updates.contains_key("comboStrategy")
        || updates.contains_key("comboStickyRoundRobinLimit")
        || updates.contains_key("comboStrategies");
    let touched_quota_ping =
        updates.contains_key("codexAutoPing") || updates.contains_key("quotaAutoTrackerEnabled");
    let touched_update_check = updates.contains_key("autoUpdateCheck");
    let updates = Value::Object(updates);

    let settings = state
        .write(move |tx| {
            if let Some(expected) = &verified_hash {
                let settings = router_db::repos::settings::read_raw(tx)?;
                if password_hash(&settings) != *expected {
                    return Err(router_db::DbError::Invalid(
                        "Password changed during update".into(),
                    ));
                }
            }
            router_db::repos::settings::update_settings(tx, updates.clone())
        })
        .await;
    let Ok(settings) = settings else {
        return ApiError::internal("Failed to update settings").into_response();
    };

    if touched_proxy {
        apply_outbound_proxy_settings(&settings);
    }
    if touched_combo {
        reset_combo_rotation(None);
    }
    if touched_quota_ping {
        crate::services::schedulers::configure_quota_auto_ping(state.clone(), &settings);
    }
    if touched_update_check {
        crate::services::update_check::configure(state, &settings);
    }

    no_store(Json(safe_settings(&settings, false)).into_response())
}

/// HTTP text headers cannot represent every password. Keep the original
/// header for clients that only send printable ASCII.
fn export_password(headers: &HeaderMap) -> Option<String> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    if let Some(encoded) = headers.get("x-9r-password-base64") {
        return String::from_utf8(STANDARD.decode(encoded.as_bytes()).ok()?).ok();
    }
    crate::routes::misc::header(headers, PASSWORD_HEADER).map(str::to_owned)
}

fn is_cli_request(state: &AppState, headers: &HeaderMap) -> bool {
    state.has_valid_cli_token(crate::routes::misc::header(headers, CLI_TOKEN_HEADER))
}

/// `GET /api/settings/database`: export, gated by CLI token or the password.
///
/// `?providers=a,b` narrows the backup to the API-key connections of those
/// providers, so a user can carry one provider's keys without holding a copy
/// of every credential in the database.
pub async fn database_export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ExportQuery>,
) -> Response {
    if !is_cli_request(&state, &headers) {
        let password = export_password(&headers);
        if !password_ok(&state, password.as_deref()).await {
            return ApiError::unauthorized("Invalid password").into_response();
        }
    }

    let providers: Vec<String> = query
        .providers
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    if query.providers.is_some() && providers.is_empty() {
        return ApiError::bad_request("Select at least one provider").into_response();
    }
    if providers.is_empty() {
        return match state.read(router_db::export::export_backup_json).await {
            Ok(json) => ([(header::CONTENT_TYPE, "application/json")], json).into_response(),
            Err(_) => ApiError::internal("Failed to export database").into_response(),
        };
    }

    let payload = state
        .read(move |conn| {
            let names: Vec<&str> = providers.iter().map(String::as_str).collect();
            router_db::export::export_db_scoped(conn, &names)
        })
        .await;
    match payload {
        Ok(payload) => Json(payload).into_response(),
        Err(_) => ApiError::internal("Failed to export database").into_response(),
    }
}

/// The `?providers=` selector on an export.
#[derive(Debug, Default, serde::Deserialize)]
pub struct ExportQuery {
    pub providers: Option<String>,
}

/// `POST /api/settings/database`: import, gated the same way.
pub async fn database_import(
    State(state): State<AppState>,
    headers: HeaderMap,
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Json(payload) = match body {
        Ok(json) => json,
        Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
            return ApiError::new(error.status(), "Backup exceeds the request size limit")
                .into_response();
        }
        Err(_) => {
            return ApiError::bad_request("Expected a JSON configuration backup").into_response();
        }
    };
    let mut payload = match payload {
        Value::Object(m) => m,
        _ => Map::new(),
    };
    let password = payload
        .shift_remove("password")
        .and_then(|v| v.as_str().map(str::to_string));
    if !is_cli_request(&state, &headers) && !password_ok(&state, password.as_deref()).await {
        return ApiError::unauthorized("Invalid password").into_response();
    }
    let payload = Value::Object(payload);

    let result = state
        .write(move |tx| router_db::export::restore_config(tx, &payload))
        .await;
    match result {
        Ok(_) => {
            if let Ok(settings) = state.read(router_db::repos::settings::get_settings).await {
                apply_outbound_proxy_settings(&settings);
                reset_combo_rotation(None);
                crate::services::schedulers::configure_quota_auto_ping(state.clone(), &settings);
                crate::services::update_check::configure(state, &settings);
            }
            Json(json!({ "success": true })).into_response()
        }
        Err(e) => ApiError::new(StatusCode::BAD_REQUEST, e.to_string()).into_response(),
    }
}

fn password_hash(settings: &Value) -> Option<String> {
    settings
        .get("password")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

async fn stored_password(state: &AppState) -> router_db::DbResult<Option<String>> {
    state
        .read(|conn| router_db::repos::settings::read_raw(conn).map(|raw| password_hash(&raw)))
        .await
}

async fn password_ok(state: &AppState, password: Option<&str>) -> bool {
    let Some(password) = password.map(str::to_owned) else {
        return false;
    };
    let Ok(stored) = stored_password(state).await else {
        return false;
    };
    password_job(move || verify_dashboard_password(stored.as_deref(), &password))
        .await
        .unwrap_or(false)
}

/// `POST /api/settings/proxy-test`.
pub async fn proxy_test(
    body: Result<Json<Value>, axum::extract::rejection::JsonRejection>,
) -> Response {
    let Ok(Json(payload)) = body else {
        return Json(json!({ "ok": false, "error": "Proxy test failed" })).into_response();
    };
    // `testUrl` is caller-supplied and is fetched through the caller's own
    // proxy, so it goes through the SSRF guard: a public URL only. Absent, the
    // helper uses its own default.
    if let Some(test_url) = payload
        .get("testUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        && ssrf::assert_public_url_resolved(test_url).await.is_err()
    {
        return Json(json!({ "ok": false, "error": "URL not allowed" })).into_response();
    }
    let result = test_proxy_url(
        payload.get("proxyUrl").and_then(Value::as_str),
        payload.get("testUrl").and_then(Value::as_str),
        payload.get("timeoutMs").and_then(Value::as_u64),
    )
    .await;

    if result.get("ok") == Some(&Value::Bool(true)) {
        return Json(result).into_response();
    }
    let status = result
        .get("status")
        .and_then(Value::as_u64)
        .unwrap_or(500)
        .clamp(100, 599) as u16;
    let error = result
        .get("error")
        .cloned()
        .unwrap_or_else(|| json!("Proxy test failed"));
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(json!({ "ok": false, "error": error })),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_password_preserves_utf8_and_spaces() {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut headers = HeaderMap::new();
        headers.insert(PASSWORD_HEADER, "legacy".parse().unwrap());
        assert_eq!(export_password(&headers).as_deref(), Some("legacy"));
        let password = " café ☕ ";
        headers.insert(
            "x-9r-password-base64",
            STANDARD.encode(password).parse().unwrap(),
        );
        assert_eq!(export_password(&headers).as_deref(), Some(password));
        headers.insert("x-9r-password-base64", "!".parse().unwrap());
        assert_eq!(export_password(&headers), None);
    }

    #[test]
    fn safe_settings_strips_secrets_and_derives_flags() {
        let settings = json!({
            "password": "$2b$10$hash",
            "oidcIssuerUrl": "https://idp",
            "oidcClientId": "client",
            "oidcClientSecret": "shh",
            "requireLogin": true,
        });
        let out = safe_settings(&settings, true);
        assert!(out.get("password").is_none());
        assert!(out.get("oidcClientSecret").is_none());
        assert_eq!(out["oidcConfigured"], json!(true));
        assert_eq!(out["hasPassword"], json!(true));
        let keys: Vec<&String> = out.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            vec![
                "oidcIssuerUrl",
                "oidcClientId",
                "requireLogin",
                "oidcConfigured",
                "hasPassword"
            ]
        );
    }

    #[test]
    fn oidc_not_configured_without_a_secret() {
        let out = safe_settings(
            &json!({ "oidcIssuerUrl": "https://idp", "oidcClientId": "c" }),
            false,
        );
        assert_eq!(out["oidcConfigured"], json!(false));
        assert!(out.get("hasPassword").is_none());
    }
}
