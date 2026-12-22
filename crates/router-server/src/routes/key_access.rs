//! Per-key access control for the `/v1/*` inference surface.
//!
//! Two modes per key: unrestricted (the default) and restricted, where the key
//! may call only the combos and models named in its allow list. Matching is
//! exact and case-insensitive on **resolved** identities, so every spelling that
//! routes to the same target is treated the same, and a string that merely looks
//! like a listed entry but routes elsewhere is not.
//!
//! An allowed combo grants its members when they are reached *through* that
//! combo. The check runs on the requested target before combo expansion, so a
//! member reached directly still needs its own entry.
//!
//! Any key, restricted or not, may also carry an expiry and a usage limit. An
//! expired key gets a 401 and a key over its limit a 429, both marked
//! `x-should-retry: false` so SDK clients do not hammer a hard limit.
//!
//! The gate runs before any credential lookup: a denied request never touches a
//! provider account. A failed database read answers 503, never "unrestricted".

use std::collections::HashSet;

use axum::Json;
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use router_db::repos::api_keys::KeyRecord;
use router_db::repos::key_limits;
use router_db::time::Timestamp;
use router_sse::services::auth::resolve_provider_id;
use router_sse::services::model::ModelInfo;
use serde_json::{Value, json};

use super::v1::{json_err, resolve_model_info};
use crate::state::AppState;

/// What the presented key may do. The default is an unrestricted key.
#[derive(Default)]
pub struct KeyAccess {
    label: String,
    allow: Option<AllowSets>,
    denied: Option<LimitDenial>,
}

/// A restricted key's allow list, resolved to routing identities.
#[derive(Default)]
struct AllowSets {
    combos: HashSet<String>,
    /// `provider/model`, lower-cased.
    models: HashSet<String>,
    providers: HashSet<String>,
}

struct LimitDenial {
    status: StatusCode,
    kind: &'static str,
    code: &'static str,
    message: String,
    retry_after: Option<i64>,
}

/// What a request wants to call, as routing resolved it.
pub enum Target<'a> {
    Combo,
    Model(&'a ModelInfo),
    /// Search and fetch, where the provider is the model.
    Provider,
}

/// The client key, read from the same four places the dashboard guard reads:
/// `Bearer`, `x-api-key`, `x-goog-api-key`, `?key=`.
///
/// Handlers' own two-source extraction is not enough here: a restricted key sent
/// as `x-goog-api-key` would look like "no key" and be treated as unrestricted.
pub fn extract_client_api_key(headers: &HeaderMap, query_key: Option<&str>) -> Option<String> {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string)
    };
    if let Some(auth) = header("authorization")
        && let Some(rest) = auth.strip_prefix("Bearer ")
        && !rest.is_empty()
    {
        return Some(rest.to_string());
    }
    if let Some(value) = header("x-api-key").filter(|s| !s.is_empty()) {
        return Some(value);
    }
    if let Some(value) = header("x-goog-api-key").filter(|s| !s.is_empty()) {
        return Some(value);
    }
    query_key.filter(|s| !s.is_empty()).map(str::to_string)
}

/// The access record of the request's key. No key and an unknown key read as
/// unrestricted: authentication happens elsewhere, this only decides what an
/// identified key may call.
#[allow(clippy::result_large_err)] // `Response` is the natural error here.
pub async fn load(state: &AppState, api_key: Option<&str>) -> Result<KeyAccess, Response> {
    let Some(key) = api_key.filter(|k| !k.is_empty()).map(str::to_string) else {
        return Ok(KeyAccess::default());
    };
    let now = Timestamp::now();
    let loaded = state
        .read(move |conn| {
            let Some(record) = router_db::repos::api_keys::get_key_record(conn, &key)? else {
                return Ok(None);
            };
            let used = match record.limit {
                Some(limit) => key_limits::period_usage(conn, &key, limit, now)?,
                None => 0.0,
            };
            Ok(Some((record, used)))
        })
        .await;
    let (record, used) = match loaded {
        Ok(Some(loaded)) => loaded,
        Ok(None) => return Ok(KeyAccess::default()),
        Err(error) => {
            tracing::error!(%error, "key access: read failed");
            return Err(json_err(503, "API key settings unavailable"));
        }
    };
    let denied = limit_denial(&record, used, now);
    let allow = match &record.allow {
        Some(entries) => Some(AllowSets::resolve(state, entries).await?),
        None => None,
    };
    Ok(KeyAccess {
        label: record.label,
        allow,
        denied,
    })
}

/// [`load`], then [`KeyAccess::check`]. `None` means the request may proceed.
pub async fn gate(
    state: &AppState,
    api_key: Option<&str>,
    requested: &str,
    target: Target<'_>,
) -> Option<Response> {
    match load(state, api_key).await {
        Ok(access) => access.check(requested, target),
        Err(response) => Some(response),
    }
}

fn limit_denial(record: &KeyRecord, used: f64, now: Timestamp) -> Option<LimitDenial> {
    let label = &record.label;
    if key_limits::is_expired(record.expires_at.as_deref(), now) {
        let at = record.expires_at.as_deref().unwrap_or_default();
        return Some(LimitDenial {
            status: StatusCode::UNAUTHORIZED,
            kind: "authentication_error",
            code: "key_expired",
            message: format!("API key \"{label}\" expired at {at}."),
            retry_after: None,
        });
    }
    let limit = record.limit.filter(|limit| used >= limit.value)?;
    let period = match limit.reset {
        key_limits::LimitReset::Never => "total",
        reset => reset.as_str(),
    };
    let resets_at = limit.reset.period(now).map(|(_, end)| end);
    let next = match resets_at {
        Some(at) => format!("Resets at {}.", router_db::time::to_iso(at)),
        None => "Raise the limit in the dashboard to continue.".into(),
    };
    Some(LimitDenial {
        status: StatusCode::TOO_MANY_REQUESTS,
        kind: "rate_limit_error",
        code: "quota_exceeded",
        message: format!(
            "API key \"{label}\" reached its {period} limit of {} ({} used). {next}",
            limit.unit.format(limit.value),
            limit.unit.format(used),
        ),
        retry_after: resets_at.map(|at| (at.as_second() - now.as_second()).max(1)),
    })
}

impl LimitDenial {
    /// An OpenAI-compatible error body that Anthropic SDKs also parse.
    fn response(&self) -> Response {
        let body = json!({
            "type": "error",
            "error": { "type": self.kind, "code": self.code, "message": self.message },
        });
        let mut response = (self.status, Json(body)).into_response();
        let headers = response.headers_mut();
        headers.insert("x-should-retry", HeaderValue::from_static("false"));
        if let Some(seconds) = self.retry_after {
            headers.insert("retry-after", HeaderValue::from(seconds));
        }
        response
    }
}

impl AllowSets {
    #[allow(clippy::result_large_err)] // `Response` is the natural error here.
    async fn resolve(state: &AppState, entries: &[String]) -> Result<Self, Response> {
        let config = state.db.config_snapshot().await.map_err(|error| {
            tracing::error!(%error, "key access: combo read failed");
            json_err(503, "API key settings unavailable")
        })?;
        let combos: HashSet<String> = config
            .combos
            .iter()
            .filter_map(|c| c.get("name").and_then(Value::as_str))
            .map(str::to_lowercase)
            .collect();
        let mut sets = Self::default();
        for entry in entries {
            let name = entry.to_lowercase();
            if combos.contains(&name) {
                sets.combos.insert(name);
                continue;
            }
            let info = resolve_model_info(state, entry).await;
            if !info.provider.is_empty() && !info.model.is_empty() {
                sets.models.insert(model_key(&info));
            }
            // A bare name can also be a provider used as a model.
            if !entry.contains('/') {
                sets.providers
                    .insert(resolve_provider_id(entry).to_lowercase());
            }
        }
        Ok(sets)
    }

    fn allows(&self, requested: &str, target: &Target<'_>) -> bool {
        match target {
            Target::Combo => self.combos.contains(&requested.to_lowercase()),
            // A target that did not resolve cannot be verified, so it is denied.
            Target::Model(info) => {
                !info.provider.is_empty()
                    && !info.model.is_empty()
                    && self.models.contains(&model_key(info))
            }
            Target::Provider => self
                .providers
                .contains(&resolve_provider_id(requested).to_lowercase()),
        }
    }
}

fn model_key(info: &ModelInfo) -> String {
    format!("{}/{}", info.provider, info.model).to_lowercase()
}

impl KeyAccess {
    /// Run before combo expansion, on the target the client named.
    pub fn check(&self, requested: &str, target: Target<'_>) -> Option<Response> {
        if let Some(denied) = &self.denied {
            tracing::warn!("AUTH | {}", denied.message);
            return Some(denied.response());
        }
        let allow = self.allow.as_ref()?;
        if !requested.is_empty() && allow.allows(requested, &target) {
            return None;
        }
        tracing::warn!("AUTH | key \"{}\" denied \"{requested}\"", self.label);
        // Names only what the client itself sent.
        Some(json_err(
            403,
            &format!("This API key is not allowed to use model \"{requested}\""),
        ))
    }

    /// The `provider/model` pairs a restricted key may call directly, or `None`
    /// for an unrestricted key.
    pub fn into_allowed_models(self) -> Option<HashSet<String>> {
        self.allow.map(|allow| allow.models)
    }

    /// `/v1/models`: a restricted key sees only what it may call.
    pub async fn filter_models(&self, state: &AppState, list: Vec<Value>) -> Vec<Value> {
        let Some(allow) = &self.allow else {
            return list;
        };
        let mut out = Vec::new();
        for entry in list {
            let id = entry.get("id").and_then(Value::as_str).unwrap_or("");
            let owner = entry.get("owned_by").and_then(Value::as_str);
            let kind = entry.get("kind").and_then(Value::as_str);
            let visible = if owner == Some("combo") {
                allow.allows(id, &Target::Combo)
            } else if matches!(kind, Some("webSearch" | "webFetch")) {
                owner.is_some_and(|provider| allow.allows(provider, &Target::Provider))
            } else {
                // The list spells ids with aliases, so compare what they route to.
                let info = resolve_model_info(state, id).await;
                allow.allows(id, &Target::Model(&info))
            };
            if visible {
                out.push(entry);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use router_db::repos::key_limits::KeyLimit;

    fn headers(pairs: &[(&'static str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            map.insert(*name, HeaderValue::from_str(value).unwrap());
        }
        map
    }

    #[test]
    fn key_extraction_follows_the_guard_order() {
        assert_eq!(
            extract_client_api_key(&headers(&[("authorization", "Bearer a")]), Some("q"))
                .as_deref(),
            Some("a")
        );
        assert_eq!(
            extract_client_api_key(&headers(&[("x-api-key", "b")]), Some("q")).as_deref(),
            Some("b")
        );
        assert_eq!(
            extract_client_api_key(&headers(&[("x-goog-api-key", "c")]), Some("q")).as_deref(),
            Some("c")
        );
        assert_eq!(
            extract_client_api_key(&HeaderMap::new(), Some("q")).as_deref(),
            Some("q")
        );
        assert_eq!(extract_client_api_key(&HeaderMap::new(), None), None);
        // A non-Bearer authorization header does not count.
        assert_eq!(
            extract_client_api_key(&headers(&[("authorization", "Basic x")]), None),
            None
        );
    }

    fn access(combos: &[&str], models: &[&str], providers: &[&str]) -> KeyAccess {
        let lower = |list: &[&str]| list.iter().map(|s| s.to_lowercase()).collect();
        KeyAccess {
            label: "k".into(),
            allow: Some(AllowSets {
                combos: lower(combos),
                models: lower(models),
                providers: lower(providers),
            }),
            denied: None,
        }
    }

    fn info(provider: &str, model: &str) -> ModelInfo {
        ModelInfo {
            provider: provider.into(),
            model: model.into(),
        }
    }

    #[test]
    fn a_restricted_key_reaches_only_its_own_entries() {
        let a = access(&["Main"], &["codex/gpt-5.6-terra"], &["codex"]);
        assert!(a.check("MAIN", Target::Combo).is_none());
        assert!(a.check("Other", Target::Combo).is_some());
        let listed = info("Codex", "GPT-5.6-TERRA");
        assert!(
            a.check("cx/gpt-5.6-terra", Target::Model(&listed))
                .is_none()
        );
        // The spelling is irrelevant: only the resolved target counts.
        let elsewhere = info("openai", "MAIN");
        assert!(a.check("MAIN", Target::Model(&elsewhere)).is_some());
        assert!(a.check("cx", Target::Provider).is_none());
        assert!(a.check("exa", Target::Provider).is_some());
    }

    #[test]
    fn an_unverifiable_target_is_denied_for_a_restricted_key() {
        let a = access(&[], &[], &[]);
        assert!(a.check("", Target::Combo).is_some());
        assert!(a.check("x", Target::Model(&info("", ""))).is_some());
        assert!(a.check("", Target::Provider).is_some());
        assert!(
            KeyAccess::default()
                .check("x", Target::Model(&info("p", "m")))
                .is_none()
        );
    }

    fn record(limit: Option<Value>, expires_at: Option<&str>) -> KeyRecord {
        KeyRecord {
            label: "ci".into(),
            allow: None,
            limit: limit.and_then(|l| KeyLimit::from_json(&l).unwrap()),
            expires_at: expires_at.map(str::to_string),
        }
    }

    #[test]
    fn expiry_and_limits_deny_with_a_hard_stop() {
        let now: Timestamp = "2026-12-23T12:00:00.000Z".parse().unwrap();
        let expired = record(None, Some("2026-12-01T00:00:00.000Z"));
        let denied = limit_denial(&expired, 0.0, now).unwrap();
        assert_eq!(denied.status, 401);
        assert_eq!(denied.response().headers()["x-should-retry"], "false");

        let daily = json!({"type": "usd", "value": 5, "reset": "daily"});
        let capped = record(Some(daily), Some("2027-01-01T00:00:00.000Z"));
        assert!(limit_denial(&capped, 4.99, now).is_none());
        let denied = limit_denial(&capped, 5.0, now).unwrap();
        assert_eq!(denied.status, 429);
        assert!(denied.message.contains("$5.00"), "{}", denied.message);
        assert!(denied.response().headers().contains_key("retry-after"));

        let total = json!({"type": "tokens", "value": 10, "reset": "never"});
        let denied = limit_denial(&record(Some(total), None), 10.0, now).unwrap();
        assert!(denied.retry_after.is_none());
    }
}
