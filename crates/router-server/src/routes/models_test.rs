//! `POST /api/models/test` — probe one model through this server's own `/v1`
//! surface.
//!
//! The probe calls back into the running server over loopback with the caller's
//! API key and the CLI token, so the request goes through the full pipeline
//! (executor, translator, credentials) exactly as a client would.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use super::key_access::{self, Target};
use crate::error::{ApiError, JsonBody};
use crate::state::AppState;

/// Prefer a key that permits the request through the local route.
pub(crate) async fn internal_headers(state: &AppState, model: &str) -> Vec<(String, String)> {
    let mut headers = Vec::new();
    if let Ok(keys) = state.read(router_db::repos::api_keys::get_api_keys).await {
        let mut active = keys
            .iter()
            .filter(|key| key["isActive"] != false)
            .filter_map(|key| key["key"].as_str().filter(|s| !s.is_empty()));
        let first = active.clone().next();
        let resolved = super::v1::resolve_model_info(state, model).await;
        // When every key denies this model, use the first one, so the inference
        // route reports its normal authorization error.
        let chosen = loop {
            let Some(key) = active.next() else {
                break first;
            };
            let target = if resolved.provider.is_empty() {
                Target::Combo
            } else {
                Target::Model(&resolved)
            };
            if key_access::gate(state, Some(key), model, target)
                .await
                .is_none()
            {
                break Some(key);
            }
        };
        if let Some(key) = chosen {
            headers.push(("Authorization".to_string(), format!("Bearer {key}")));
        }
    }
    headers.push(("x-9r-cli-token".to_string(), state.cli_token().to_string()));
    headers
}

/// `POST /api/models/test`.
pub async fn test(State(state): State<AppState>, JsonBody(payload): JsonBody) -> Response {
    let Some(model) = payload
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return ApiError::bad_request("Model required").into_response();
    };
    let kind = payload.get("kind").and_then(Value::as_str).unwrap_or("llm");

    let base = state.local_url();
    let headers = internal_headers(&state, model).await;
    let result = router_sse::services::ping::ping_model_by_kind(model, kind, &base, &headers).await;
    Json(result).into_response()
}
