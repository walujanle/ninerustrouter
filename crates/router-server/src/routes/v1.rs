//! The OpenAI-compatible LLM surface: `/v1/**` and `/v1beta/**`.
//!
//! The chat routes are thin. Everything real — the API-key gate, bypass
//! requests, combo rotation, the account loop — lives inside
//! [`router_sse::handlers::chat::handle_chat`], so a chat handler only parses
//! JSON, builds the lower-cased header map, and maps a `ChatResult` onto an
//! axum response. The client-facing path travels as `endpoint` because
//! `detectFormatByEndpoint` keys off it.
//!
//! The modality routes are the reverse: the engine cores are auth-free and take
//! resolved credentials, so this layer owns the `requireApiKey` gate, credential
//! selection, the multi-account fallback loop, the capability-scoped lock keys
//! and the two usage writes.
//!
//! CORS is `CorsLayer::permissive()` on the router (`docs/MODALITIES.md`), so
//! handlers do not add `Access-Control-*` themselves; the chat mapper drops the
//! ones the engine sets, because two `Access-Control-Allow-Origin` headers on
//! one response is a browser network error.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};

use axum::Json;
use axum::body::{Body, Bytes};
use axum::extract::{FromRequest, Path, Query, Request, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

use router_sse::credentials::Credentials;
use router_sse::executors::http::ProxyOptions;
use router_sse::executors::oauth::merge_refreshed_credentials;
use router_sse::handlers::chat::{ChatRequest, handle_chat, routed_model_name};
use router_sse::handlers::chat_core::{ChatBody, ChatResult};
use router_sse::modalities::ssrf::assert_public_url_resolved;
use router_sse::modalities::{
    ModalityError, ModalityResponse, embeddings_core, fetch_core, search_core, systemone_core,
    webfetch_lock_key, websearch_lock_key,
};
use router_sse::providers::registry::registry;
use router_sse::services::auth::{
    AccountSelection, AllRateLimited, SelectedAccount, clear_account_error,
    get_provider_credentials, is_valid_api_key, mark_account_unavailable, resolve_provider_id,
};
use router_sse::services::combo::{
    ComboAttempt, ComboOutcome, combo_strategy, get_combo_models_from_data, handle_combo_chat,
};
use router_sse::services::model::{ModelInfo, get_model_info};
use router_sse::services::model_catalog::{
    INTERNAL_MODELS_FETCH_HEADER, build_models_list, estimate_anthropic_input_tokens,
    gemini_models_list, kind_slug_map, model_info_lookup,
};
use router_sse::services::token_refresh::{
    apply_refresh_patch, check_and_refresh_token, refresh_with_retry, update_provider_credentials,
};
use router_sse::services::usage_record::record_usage;
use router_sse::translator::concerns::primitives::js_truthy;
use router_sse::utils::error::{build_error_body, unavailable_response};
use router_sse::utils::gemini_bridge::{
    convert_gemini_to_internal, convert_openai_response_to_gemini,
    transform_openai_sse_to_gemini_sse,
};
use router_sse::utils::ollama_transform::{completion_to_ollama, transform_to_ollama};

use super::key_access::{self, Target, extract_client_api_key};
use crate::state::AppState;

// ─── response mapping ─────────────────────────────────────────────────────

fn status(code: u16) -> StatusCode {
    StatusCode::from_u16(code).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// The standard error envelope produced by `build_error_body`.
pub(crate) fn json_err(code: u16, message: &str) -> Response {
    (status(code), Json(build_error_body(code, message))).into_response()
}

/// The combo loop's no-retry failure: a bare `{ error: { message } }`, which is
/// deliberately not the standard `build_error_body` envelope.
fn bare_error(code: u16, message: &str) -> Response {
    (
        status(code),
        Json(json!({ "error": { "message": message } })),
    )
        .into_response()
}

/// `unavailableResponse(...)`, retry-after header included.
fn unavailable(code: u16, message: &str, retry_after: &str, human: &str) -> Response {
    let (code, body, retry_sec) = unavailable_response(code, message, retry_after, human);
    let mut response = (status(code), Json(body)).into_response();
    if let Ok(value) = HeaderValue::from_str(&retry_sec) {
        response.headers_mut().insert("retry-after", value);
    }
    response
}

/// A `ChatResult` on the wire. Engine-set CORS headers are dropped: the router's
/// `CorsLayer` owns them.
fn chat_response(result: ChatResult) -> Response {
    let mut response = Response::new(match result.body {
        ChatBody::Json(text) => Body::from(text),
        ChatBody::Bytes(bytes) => Body::from(bytes),
        ChatBody::Stream(stream) => Body::from_stream(crate::reclaim::tracked(stream)),
    });
    *response.status_mut() = status(result.status);
    for (name, value) in result.headers {
        if name.to_ascii_lowercase().starts_with("access-control-") {
            continue;
        }
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&value),
        ) {
            response.headers_mut().insert(name, value);
        }
    }
    response
}

fn modality_ok(response: ModalityResponse) -> Response {
    let content_type = response.content_type.clone();
    let bytes = response.body_bytes();
    let mut out = Response::new(Body::from(bytes));
    if let Ok(value) = HeaderValue::from_str(&content_type) {
        out.headers_mut().insert("content-type", value);
    }
    out
}

fn modality_err(error: ModalityError) -> Response {
    (status(error.status), Json(error.body)).into_response()
}

/// The core's own status, with a 502 fallback for a zero.
fn upstream_err(status: u16, message: &str) -> Response {
    json_err(if status == 0 { 502 } else { status }, message)
}

fn lower_headers(headers: &HeaderMap) -> HashMap<String, String> {
    headers
        .iter()
        .filter_map(|(name, value)| {
            value
                .to_str()
                .ok()
                .map(|value| (name.as_str().to_ascii_lowercase(), value.to_string()))
        })
        .collect()
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// A JSON request body. Unlike `axum::Json` it ignores the content type, which
/// many clients leave out, and it fails with the API's own error envelope.
pub struct JsonBody(pub Value);

impl<S: Send + Sync> FromRequest<S> for JsonBody {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Response> {
        let bytes = Bytes::from_request(request, state)
            .await
            .map_err(|error| json_err(error.status().as_u16(), &error.body_text()))?;
        serde_json::from_slice(&bytes)
            .map(Self)
            .map_err(|_| json_err(400, "Invalid JSON body"))
    }
}

/// The request's API key, from every place the dashboard guard accepts one. The
/// gate, the limit and the usage record must all see the same key.
fn client_key(headers: &HeaderMap, params: &HashMap<String, String>) -> Option<String> {
    extract_client_api_key(headers, params.get("key").map(String::as_str))
}

/// `settings.requireApiKey` gate shared by the modality handlers.
///
/// A settings read that fails is an error, not a licence to skip the check:
/// treating it like `requireApiKey: false` would open the gate exactly when
/// the database is unhealthy. Answer 503 instead.
async fn api_key_gate(state: &AppState, api_key: Option<&str>) -> Option<Response> {
    let settings = match state.read(router_db::repos::settings::get_settings).await {
        Ok(settings) => settings,
        Err(error) => {
            tracing::error!(%error, "api key gate: settings read failed");
            return Some(json_err(503, "Settings unavailable"));
        }
    };
    if !settings.get("requireApiKey").is_some_and(js_truthy) {
        return None;
    }
    let Some(api_key) = api_key.filter(|k| !k.is_empty()) else {
        return Some(json_err(401, "Missing API key"));
    };
    if !is_valid_api_key(&state.db, api_key) {
        return Some(json_err(401, "Invalid API key"));
    }
    None
}

/// `getModelInfo(modelStr)` with the DB-backed alias table, combos and nodes.
/// Shared with `translator.rs`.
pub(crate) async fn resolve_model_info(state: &AppState, model_str: &str) -> ModelInfo {
    let config = state.db.config_snapshot().await.ok().unwrap_or_default();
    let combo_lookup = |name: &str| -> Option<Value> {
        config
            .combos
            .iter()
            .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
            .cloned()
    };
    get_model_info(
        model_str,
        Some(&config.aliases),
        combo_lookup,
        &config.nodes,
    )
}

fn proxy_options(credentials: &Credentials) -> ProxyOptions {
    ProxyOptions::from_value(Some(&Value::Object(
        credentials.provider_specific_data.clone(),
    )))
}

/// Record a request served outside the chat pipeline.
async fn save_usage(
    state: &AppState,
    provider: &str,
    model: &str,
    connection_id: &str,
    api_key: Option<&str>,
    endpoint: &str,
    tokens: Value,
) {
    let row = json!({
        "provider": provider,
        "model": model,
        "connectionId": connection_id,
        "apiKey": api_key,
        "endpoint": endpoint,
        "tokens": tokens,
        "status": "success",
    });
    let db = state.db.clone();
    match tokio::task::spawn_blocking(move || record_usage(&db, &row)).await {
        Ok(Ok(_)) => {}
        Ok(Err(error)) => tracing::warn!("usage write failed: {error}"),
        Err(error) => tracing::warn!("usage write failed: {error}"),
    }
}

/// `a ?? b` over object keys: fall through only on `null`/absent.
fn nullish<'a>(obj: &'a Map<String, Value>, a: &str, b: &str) -> Option<&'a Value> {
    match obj.get(a) {
        Some(v) if !v.is_null() => Some(v),
        _ => obj.get(b),
    }
}

/// `exactEmbeddingUsage(raw)`.
fn exact_embedding_usage(raw: Option<&Value>) -> Option<Value> {
    let raw = raw?.as_object()?;
    if raw.get("estimated") == Some(&Value::Bool(true)) {
        return None;
    }
    // `as_i64` rejects floats and strings, which is the safe-integer check.
    let prompt = nullish(raw, "prompt_tokens", "input_tokens")?.as_i64()?;
    let completion = nullish(raw, "completion_tokens", "output_tokens")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let total = raw.get("total_tokens")?.as_i64()?;
    if prompt <= 0 || completion != 0 || total != prompt {
        return None;
    }
    Some(json!({
        "prompt_tokens": prompt,
        "completion_tokens": 0,
        "total_tokens": total,
    }))
}

// ─── chat family ──────────────────────────────────────────────────────────

/// Gate the request's key, then run the chat pipeline.
///
/// The key is checked on the requested target before combo expansion, so an
/// allowed combo does not implicitly allow calling its members directly.
async fn run_chat(
    state: &AppState,
    headers: &HeaderMap,
    params: &HashMap<String, String>,
    endpoint: &str,
    body: Value,
) -> Result<ChatResult, Response> {
    let api_key = client_key(headers, params);
    let access = key_access::load(state, api_key.as_deref()).await?;
    let requested = body.get("model").and_then(Value::as_str).unwrap_or("");
    let requested = routed_model_name(requested);
    let info = resolve_model_info(state, requested).await;
    let target = if info.provider.is_empty() {
        Target::Combo
    } else {
        Target::Model(&info)
    };
    if let Some(response) = access.check(requested, target) {
        return Err(response);
    }
    let request = ChatRequest {
        body,
        headers: &lower_headers(headers),
        endpoint: Some(endpoint),
        api_key,
        allowed_models: access.into_allowed_models().map(Arc::new),
    };
    Ok(handle_chat(&state.db, request).await)
}

async fn chat_route(
    state: AppState,
    headers: HeaderMap,
    params: HashMap<String, String>,
    endpoint: &str,
    mut body: Value,
) -> Response {
    if endpoint == COMPACT_ENDPOINT
        && let Some(obj) = body.as_object_mut()
    {
        obj.insert("_compact".into(), json!(true));
    }
    match run_chat(&state, &headers, &params, endpoint, body).await {
        Ok(result) => chat_response(result),
        Err(response) => response,
    }
}

const COMPACT_ENDPOINT: &str = "/v1/responses/compact";

pub async fn chat_completions(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    chat_route(state, headers, params, "/v1/chat/completions", body).await
}

pub async fn messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    chat_route(state, headers, params, "/v1/messages", body).await
}

/// `/v1/responses`, and `/codex/*`, which Codex posts to.
pub async fn responses(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    chat_route(state, headers, params, "/v1/responses", body).await
}

/// `/v1/responses/compact`: the same pipeline, with `body._compact = true`.
pub async fn responses_compact(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    chat_route(state, headers, params, COMPACT_ENDPOINT, body).await
}

/// `POST /v1/api/chat`: the chat pipeline, in Ollama's wire format.
pub async fn ollama_chat(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(mut body): JsonBody,
) -> Response {
    let model = body
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("llama3.2")
        .to_string();
    // Ollama streams unless told otherwise; the pipeline defaults the other way.
    if let Some(obj) = body.as_object_mut() {
        obj.entry("stream").or_insert(json!(true));
    }

    let result = match run_chat(&state, &headers, &params, "/v1/api/chat", body).await {
        Ok(result) => result,
        Err(response) => return response,
    };
    let bytes = match result.body {
        ChatBody::Stream(stream) if result.status < 400 => {
            let stream = crate::reclaim::tracked(transform_to_ollama(stream, &model));
            let content_type = [("content-type", "application/x-ndjson")];
            return (content_type, Body::from_stream(stream)).into_response();
        }
        ChatBody::Stream(_) => Vec::new(),
        ChatBody::Json(text) => text.into_bytes(),
        ChatBody::Bytes(bytes) => bytes.to_vec(),
    };
    let reply: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    if result.status < 400 {
        return Json(completion_to_ollama(&reply, &model)).into_response();
    }
    let message = reply["error"]["message"]
        .as_str()
        .unwrap_or("The upstream request failed");
    (status(result.status), Json(json!({ "error": message }))).into_response()
}

// ─── models family ────────────────────────────────────────────────────────

/// `GET /v1` and `GET /v1/models`.
pub async fn models(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let skip = header(&headers, INTERNAL_MODELS_FETCH_HEADER) == Some("1");
    let data = build_models_list(&state.db, &["llm"], skip).await;
    let api_key = client_key(&headers, &params);
    let access = match key_access::load(&state, api_key.as_deref()).await {
        Ok(access) => access,
        Err(response) => return response,
    };
    let data = access.filter_models(&state, data).await;
    Json(json!({ "object": "list", "data": data })).into_response()
}

/// `GET /v1/models/{kind}` and `GET /v1/models/{provider}/{model}`.
pub async fn model_by_id(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(rest): Path<String>,
    Query(params): Query<HashMap<String, String>>,
) -> Response {
    let segments: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let identifier = segments.join("/");

    let api_key = client_key(&headers, &params);
    let access = match key_access::load(&state, api_key.as_deref()).await {
        Ok(access) => access,
        Err(response) => return response,
    };

    if segments.len() == 1
        && let Some(kinds) = kind_slug_map(&identifier)
    {
        let data = build_models_list(&state.db, kinds, false).await;
        let data = access.filter_models(&state, data).await;
        return Json(json!({ "object": "list", "data": data })).into_response();
    }

    let models = build_models_list(&state.db, &["llm"], false).await;
    let models = access.filter_models(&state, models).await;
    let matched = models
        .into_iter()
        .find(|candidate| candidate.get("id").and_then(Value::as_str) == Some(identifier.as_str()));
    match matched {
        Some(model) => Json(model).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": {
                    "message": format!("The model '{identifier}' does not exist or you do not have access to it."),
                    "type": "invalid_request_error",
                    "code": "model_not_found",
                }
            })),
        )
            .into_response(),
    }
}

/// `GET /v1/models/info?id=&kind=`.
pub async fn model_info(Query(params): Query<HashMap<String, String>>) -> Response {
    let Some(id) = params.get("id").filter(|s| !s.is_empty()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error": {
                    "message": "Missing required query param: id (e.g. ?id=openai/dall-e-3)",
                    "type": "invalid_request_error",
                }
            })),
        )
            .into_response();
    };
    let kind = params.get("kind").map(String::as_str);
    match model_info_lookup(id, kind) {
        Some(info) => Json(info).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({
                "error": { "message": format!("Model not found: {id}"), "type": "not_found" }
            })),
        )
            .into_response(),
    }
}

/// `POST /v1/messages/count_tokens`.
pub async fn count_tokens(JsonBody(body): JsonBody) -> Response {
    Json(json!({ "input_tokens": estimate_anthropic_input_tokens(&body) })).into_response()
}

// ─── v1beta (Gemini facade) ───────────────────────────────────────────────

/// `GET /v1beta/models`.
pub async fn gemini_models() -> Response {
    Json(gemini_models_list()).into_response()
}

/// `POST /v1beta/models/{provider}/{model}:generateContent`.
///
/// The native Gemini TTS branch (`responseModalities: ["AUDIO"]`) left with the
/// media subsystems, so every request goes through the translator.
pub async fn gemini_generate(
    State(state): State<AppState>,
    Path(path): Path<String>,
    Query(params): Query<HashMap<String, String>>,
    headers: HeaderMap,
    JsonBody(body): JsonBody,
) -> Response {
    let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let Some(action_segment) = segments.last() else {
        return json_err(400, "Invalid model path");
    };
    let stream = action_segment.contains(":streamGenerateContent");
    let model = if segments.len() >= 2 {
        format!("{}/{}", segments[0], strip_gemini_action(segments[1]))
    } else {
        strip_gemini_action(segments[0])
    };

    let converted = convert_gemini_to_internal(&body, &model, stream);
    let endpoint = format!("/v1beta/models/{path}");
    let result = match run_chat(&state, &headers, &params, &endpoint, converted).await {
        Ok(result) => result,
        Err(response) => return response,
    };

    if stream {
        chat_response(transform_openai_sse_to_gemini_sse(result, &model))
    } else {
        chat_response(convert_openai_response_to_gemini(result, &model))
    }
}

fn strip_gemini_action(segment: &str) -> String {
    segment
        .replace(":streamGenerateContent", "")
        .replace(":generateContent", "")
}

// ─── shared modality plumbing ─────────────────────────────────────────────

/// What one credential-loop iteration decided.
enum Attempt {
    /// Success — this response wins.
    Done(Response),
    /// `shouldFallback` — exclude the account and try the next, carrying the
    /// failure forward so the all-rate-limited exit reports the last cause.
    Next { status: u16, message: String },
    /// No fallback — this response is final.
    Terminal(Response),
}

/// The `{allRateLimited}` / `{no credentials}` / `{no more accounts}` triple.
fn selection_failure(
    provider: &str,
    label: &str,
    exclude_empty: bool,
    last_error: Option<&str>,
    last_status: Option<u16>,
    limited: Option<&AllRateLimited>,
) -> Response {
    if let Some(limited) = limited {
        let message = last_error
            .or(limited.last_error.as_deref())
            .unwrap_or("Unavailable");
        let code = last_status
            .or_else(|| {
                limited
                    .last_error_code
                    .as_ref()
                    .and_then(Value::as_u64)
                    .map(|n| n.clamp(100, 599) as u16)
            })
            .unwrap_or(503);
        return unavailable(
            code,
            &format!("[{label}] {message}"),
            &limited.retry_after,
            &limited.retry_after_human,
        );
    }
    if exclude_empty {
        return json_err(400, &format!("No credentials for provider: {provider}"));
    }
    json_err(
        last_status.unwrap_or(503),
        last_error.unwrap_or("All accounts unavailable"),
    )
}

/// The account loop: exclusion, `getProviderCredentials`, the three exits.
/// `attempt` receives a fresh `AppState` clone and the selected account, so the
/// returned future owns everything it needs and the `FnMut` can be called again.
async fn account_loop<F, Fut>(
    state: AppState,
    provider: &str,
    model: Option<&str>,
    label: &str,
    mut attempt: F,
) -> Response
where
    F: FnMut(SelectedAccount) -> Fut,
    Fut: Future<Output = Attempt>,
{
    let mut exclude: HashSet<String> = HashSet::new();
    let mut last_error: Option<String> = None;
    let mut last_status: Option<u16> = None;

    loop {
        let selection =
            get_provider_credentials(&state.db, provider, Some(&exclude), model, None).await;
        let selected = match selection {
            AccountSelection::Selected(account) => *account,
            AccountSelection::AllRateLimited(limited) => {
                return selection_failure(
                    provider,
                    label,
                    false,
                    last_error.as_deref(),
                    last_status,
                    Some(&limited),
                );
            }
            AccountSelection::None => {
                return selection_failure(
                    provider,
                    label,
                    exclude.is_empty(),
                    last_error.as_deref(),
                    last_status,
                    None,
                );
            }
        };

        let connection_id = selected
            .credentials
            .connection_id
            .clone()
            .unwrap_or_default();
        match attempt(selected).await {
            Attempt::Done(response) | Attempt::Terminal(response) => return response,
            Attempt::Next { status, message } => {
                exclude.insert(connection_id);
                last_error = Some(message);
                last_status = Some(status);
            }
        }
    }
}

/// `checkAndRefreshToken` + persist, shared by every credentialed modality.
async fn refreshed_credentials(
    state: &AppState,
    provider: &str,
    selected: &SelectedAccount,
) -> Credentials {
    let proxy = proxy_options(&selected.credentials);
    let outcome = check_and_refresh_token(provider, &selected.credentials, &proxy, false).await;
    if let Some(patch) = &outcome.patch {
        let connection_id = selected
            .credentials
            .connection_id
            .clone()
            .unwrap_or_default();
        update_provider_credentials(&state.db, &connection_id, patch);
    }
    outcome.credentials
}

/// `markAccountUnavailable` and its `shouldFallback` flag.
fn should_fallback(
    state: &AppState,
    selected: &SelectedAccount,
    provider: &str,
    model: Option<&str>,
    error: &ModalityError,
) -> bool {
    let connection_id = selected
        .credentials
        .connection_id
        .clone()
        .unwrap_or_default();
    mark_account_unavailable(
        &state.db,
        &connection_id,
        error.status,
        &error.message,
        Some(provider),
        model,
        None,
    )
    .should_fallback
}

/// `markAccountUnavailable` + the fallback decision, in the loop's vocabulary.
fn mark_failure(
    state: &AppState,
    selected: &SelectedAccount,
    provider: &str,
    model: Option<&str>,
    error: &ModalityError,
) -> Attempt {
    if should_fallback(state, selected, provider, model, error) {
        Attempt::Next {
            status: error.status,
            message: error.message.clone(),
        }
    } else {
        Attempt::Terminal(modality_err(error.clone()))
    }
}

// ─── embeddings ───────────────────────────────────────────────────────────

/// `POST /v1/embeddings`.
pub async fn embeddings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    let api_key = client_key(&headers, &params);
    if let Some(response) = api_key_gate(&state, api_key.as_deref()).await {
        return response;
    }

    let Some(model_str) = body
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return json_err(400, "Missing model");
    };
    if !body.get("input").is_some_and(js_truthy) {
        return json_err(400, "Missing required field: input");
    }

    let info = resolve_model_info(&state, model_str).await;
    if info.provider.is_empty() {
        return json_err(400, "Invalid model format");
    }
    let target = Target::Model(&info);
    if let Some(response) = key_access::gate(&state, api_key.as_deref(), model_str, target).await {
        return response;
    }
    let (provider, model) = (info.provider, info.model);
    let label = format!("{provider}/{model}");

    // The core receives the fully-qualified model, as `{...body, model}`.
    let mut core_body = body.clone();
    if let Some(obj) = core_body.as_object_mut() {
        obj.insert("model".into(), json!(label));
    }

    account_loop(state.clone(), &provider, Some(&model), &label, |selected| {
        let state = state.clone();
        let core_body = core_body.clone();
        let provider = provider.clone();
        let model = model.clone();
        let api_key = api_key.clone();
        async move {
            let mut credentials = refreshed_credentials(&state, &provider, &selected).await;
            let proxy = proxy_options(&credentials);

            let mut result =
                embeddings_core(&core_body, &provider, &model, Some(&credentials), &proxy).await;

            // The 401/403 refresh-and-retry half lives here, not in the core.
            if let Err(error) = &result
                && matches!(error.status, 401 | 403)
            {
                result = refresh_and_retry_embeddings(
                    &state,
                    &provider,
                    &model,
                    &core_body,
                    &mut credentials,
                    &proxy,
                    &selected,
                )
                .await;
            }

            match result {
                Ok(response) => {
                    let connection_id = selected
                        .credentials
                        .connection_id
                        .clone()
                        .unwrap_or_default();
                    clear_account_error(
                        &state.db,
                        &connection_id,
                        &selected.connection,
                        Some(&model),
                    )
                    .await;
                    if let Some(tokens) = exact_embedding_usage(response.usage.as_ref()) {
                        save_usage(
                            &state,
                            &provider,
                            &model,
                            &connection_id,
                            api_key.as_deref(),
                            "/v1/embeddings",
                            tokens,
                        )
                        .await;
                    }
                    Attempt::Done(modality_ok(response))
                }
                Err(error) => mark_failure(&state, &selected, &provider, Some(&model), &error),
            }
        }
    })
    .await
}

/// `refreshWithRetry` around the executor's `refreshCredentials`, then one more
/// core call. Mirrors `chat_core.rs`'s 401/403 block.
async fn refresh_and_retry_embeddings(
    state: &AppState,
    provider: &str,
    model: &str,
    core_body: &Value,
    credentials: &mut Credentials,
    proxy: &ProxyOptions,
    selected: &SelectedAccount,
) -> Result<ModalityResponse, ModalityError> {
    let executor = router_sse::executors::get_executor(provider);
    if executor.no_auth() {
        return embeddings_core(core_body, provider, model, Some(credentials), proxy).await;
    }

    let refreshed = refresh_with_retry(credentials, 3, |creds| {
        let creds = creds.clone();
        let executor = Arc::clone(&executor);
        let proxy = proxy.clone();
        async move { executor.refresh_credentials(&creds, None, &proxy).await }
    })
    .await;

    let Some(refreshed) = refreshed else {
        return embeddings_core(core_body, provider, model, Some(credentials), proxy).await;
    };
    if refreshed.access_token.is_none() && refreshed.api_key.is_none() {
        return embeddings_core(core_body, provider, model, Some(credentials), proxy).await;
    }

    let patch =
        merge_refreshed_credentials(provider, credentials, &refreshed, router_db::time::now_ms());
    if let Some(patch) = &patch {
        apply_refresh_patch(credentials, patch);
    }
    if let Some(mut patch) = patch {
        if let Some(obj) = patch.as_object_mut() {
            obj.insert(
                "existingProviderSpecificData".into(),
                Value::Object(selected.credentials.provider_specific_data.clone()),
            );
            obj.insert("testStatus".into(), json!("active"));
        }
        let connection_id = selected
            .credentials
            .connection_id
            .clone()
            .unwrap_or_default();
        update_provider_credentials(&state.db, &connection_id, &patch);
    }

    embeddings_core(core_body, provider, model, Some(credentials), proxy).await
}

// ─── systemone ────────────────────────────────────────────────────────────

/// `POST /v1/systemone`.
pub async fn systemone(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    let api_key = client_key(&headers, &params);
    if let Some(response) = api_key_gate(&state, api_key.as_deref()).await {
        return response;
    }

    let Some(model_str) = body
        .get("model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return json_err(400, "Missing model");
    };
    if body.get("state").is_none_or(Value::is_null) {
        return json_err(400, "Missing required field: state");
    }
    if !matches!(body.get("questions"), Some(Value::Object(_))) {
        return json_err(400, "Missing required field: questions");
    }

    let info = resolve_model_info(&state, model_str).await;
    if info.provider.is_empty() {
        return json_err(400, "Invalid model format");
    }
    let target = Target::Model(&info);
    if let Some(response) = key_access::gate(&state, api_key.as_deref(), model_str, target).await {
        return response;
    }
    let (provider, model) = (info.provider, info.model);
    let label = format!("{provider}/{model}");

    account_loop(state.clone(), &provider, Some(&model), &label, |selected| {
        let state = state.clone();
        let body = body.clone();
        let provider = provider.clone();
        let model = model.clone();
        let api_key = api_key.clone();
        async move {
            // The systemone core never refreshes; only the proactive
            // `checkAndRefreshToken` in the handler runs.
            let credentials = refreshed_credentials(&state, &provider, &selected).await;
            let proxy = proxy_options(&credentials);

            match systemone_core(&body, &provider, &model, Some(&credentials), &proxy).await {
                Ok(response) => {
                    let connection_id = selected
                        .credentials
                        .connection_id
                        .clone()
                        .unwrap_or_default();
                    clear_account_error(
                        &state.db,
                        &connection_id,
                        &selected.connection,
                        Some(&model),
                    )
                    .await;
                    if let Some(usage) = response.usage.as_ref().and_then(Value::as_object) {
                        let prompt = usage
                            .get("prompt_tokens")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let completion = usage
                            .get("completion_tokens")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        let mut tokens = usage.clone();
                        tokens.insert("total_tokens".into(), json!(prompt + completion));
                        save_usage(
                            &state,
                            &provider,
                            &model,
                            &connection_id,
                            api_key.as_deref(),
                            "/v1/systemone",
                            Value::Object(tokens),
                        )
                        .await;
                    }
                    Attempt::Done(modality_ok(response))
                }
                Err(error) => mark_failure(&state, &selected, &provider, Some(&model), &error),
            }
        }
    })
    .await
}

// ─── search ───────────────────────────────────────────────────────────────

/// `POST /v1/search`.
pub async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    let api_key = client_key(&headers, &params);
    if let Some(response) = api_key_gate(&state, api_key.as_deref()).await {
        return response;
    }

    let Some(provider_input) = body
        .get("provider")
        .or_else(|| body.get("model"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return json_err(400, "Missing required field: provider (or model)");
    };
    if body
        .get("query")
        .and_then(Value::as_str)
        .is_none_or(|q| q.trim().is_empty())
    {
        return json_err(400, "Missing required field: query");
    }

    let settings = state
        .read(router_db::repos::settings::get_settings)
        .await
        .unwrap_or(Value::Null);
    let combos = state
        .read(router_db::repos::combos::get_combos)
        .await
        .unwrap_or_default();

    let combo_models = get_combo_models_from_data(&provider_input, &Value::Array(combos));
    let target = match combo_models {
        Some(_) => Target::Combo,
        None => Target::Provider,
    };
    if let Some(response) =
        key_access::gate(&state, api_key.as_deref(), &provider_input, target).await
    {
        return response;
    }

    if let Some(models) = combo_models {
        return run_modality_combo(
            &state,
            &body,
            &settings,
            &provider_input,
            &models,
            |state, provider| {
                let body = body.clone();
                async move { single_provider_search(&state, body, provider).await }
            },
        )
        .await;
    }

    single_provider_search(&state, body, provider_input).await
}

async fn single_provider_search(state: &AppState, body: Value, provider_input: String) -> Response {
    let provider_id = resolve_provider_id(&provider_input);
    let Some(provider) = registry().get(&provider_id) else {
        return json_err(400, &format!("Unknown provider: {provider_input}"));
    };
    if !provider.extra.contains_key("searchConfig") {
        return json_err(
            400,
            &format!("Provider {provider_id} does not support web search"),
        );
    }

    let core_body = json!({
        "query": body.get("query").and_then(Value::as_str).unwrap_or("").trim(),
        "provider": provider_id,
        "max_results": body.get("max_results").cloned().unwrap_or(Value::Null),
        "search_type": body.get("search_type").cloned().unwrap_or(Value::Null),
        "country": body.get("country").cloned().unwrap_or(Value::Null),
        "language": body.get("language").cloned().unwrap_or(Value::Null),
        "time_range": body.get("time_range").cloned().unwrap_or(Value::Null),
        "offset": body.get("offset").cloned().unwrap_or(Value::Null),
        "domain_filter": body.get("domain_filter").cloned().unwrap_or(Value::Null),
        "content_options": body.get("content_options").cloned().unwrap_or(Value::Null),
        "provider_options": body.get("provider_options").cloned().unwrap_or(Value::Null),
    });

    if provider.no_auth == Some(true) {
        return match search_core(&core_body, &provider_id, None, &ProxyOptions::default()).await {
            Ok(response) => modality_ok(response),
            Err(error) => modality_err(error),
        };
    }

    // The lock scope, not the model: a failed search must not take the shared
    // chat key offline.
    let lock_key = websearch_lock_key(&provider_id);
    let label = provider_id.clone();

    account_loop(
        state.clone(),
        &provider_id,
        Some(&lock_key),
        &label,
        |selected| {
            let state = state.clone();
            let core_body = core_body.clone();
            let provider_id = provider_id.clone();
            let lock_key = lock_key.clone();
            async move {
                let credentials = refreshed_credentials(&state, &provider_id, &selected).await;
                let proxy = proxy_options(&credentials);
                match search_core(&core_body, &provider_id, Some(&credentials), &proxy).await {
                    Ok(response) => {
                        let connection_id = selected
                            .credentials
                            .connection_id
                            .clone()
                            .unwrap_or_default();
                        clear_account_error(
                            &state.db,
                            &connection_id,
                            &selected.connection,
                            Some(&lock_key),
                        )
                        .await;
                        Attempt::Done(modality_ok(response))
                    }
                    Err(error) => {
                        mark_failure(&state, &selected, &provider_id, Some(&lock_key), &error)
                    }
                }
            }
        },
    )
    .await
}

// ─── web fetch ────────────────────────────────────────────────────────────

/// `POST /v1/web/fetch`.
pub async fn web_fetch(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<HashMap<String, String>>,
    JsonBody(body): JsonBody,
) -> Response {
    let api_key = client_key(&headers, &params);
    if let Some(response) = api_key_gate(&state, api_key.as_deref()).await {
        return response;
    }

    let Some(provider_input) = body
        .get("provider")
        .or_else(|| body.get("model"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return json_err(400, "Missing required field: provider (or model)");
    };
    let Some(target_url) = body.get("url").and_then(Value::as_str) else {
        return json_err(400, "Missing required field: url");
    };
    if url::Url::parse(target_url).is_err() {
        return json_err(400, "Invalid URL format");
    }
    if let Err(blocked) = assert_public_url_resolved(target_url).await {
        return json_err(400, &blocked.0);
    }

    let settings = state
        .read(router_db::repos::settings::get_settings)
        .await
        .unwrap_or(Value::Null);
    let combos = state
        .read(router_db::repos::combos::get_combos)
        .await
        .unwrap_or_default();

    let combo_models = get_combo_models_from_data(&provider_input, &Value::Array(combos));
    let target = match combo_models {
        Some(_) => Target::Combo,
        None => Target::Provider,
    };
    if let Some(response) =
        key_access::gate(&state, api_key.as_deref(), &provider_input, target).await
    {
        return response;
    }

    if let Some(models) = combo_models {
        return run_modality_combo(
            &state,
            &body,
            &settings,
            &provider_input,
            &models,
            |state, provider| {
                let body = body.clone();
                async move { single_provider_fetch(&state, body, provider).await }
            },
        )
        .await;
    }

    single_provider_fetch(&state, body, provider_input).await
}

async fn single_provider_fetch(state: &AppState, body: Value, provider_input: String) -> Response {
    let provider_id = resolve_provider_id(&provider_input);
    let Some(provider) = registry().get(&provider_id) else {
        return json_err(400, &format!("Unknown provider: {provider_input}"));
    };
    if !provider.extra.contains_key("fetchConfig") {
        return json_err(
            400,
            &format!("Provider {provider_id} does not support web fetch"),
        );
    }

    if provider.no_auth == Some(true) {
        return match fetch_core(&body, &provider_id, None, &ProxyOptions::default()).await {
            Ok(response) => modality_ok(response),
            Err(error) => upstream_err(error.status, &error.message),
        };
    }

    let lock_key = webfetch_lock_key(&provider_id);
    let label = provider_id.clone();

    account_loop(
        state.clone(),
        &provider_id,
        Some(&lock_key),
        &label,
        |selected| {
            let state = state.clone();
            let body = body.clone();
            let provider_id = provider_id.clone();
            let lock_key = lock_key.clone();
            async move {
                let credentials = refreshed_credentials(&state, &provider_id, &selected).await;
                let proxy = proxy_options(&credentials);
                match fetch_core(&body, &provider_id, Some(&credentials), &proxy).await {
                    Ok(response) => {
                        let connection_id = selected
                            .credentials
                            .connection_id
                            .clone()
                            .unwrap_or_default();
                        clear_account_error(
                            &state.db,
                            &connection_id,
                            &selected.connection,
                            Some(&lock_key),
                        )
                        .await;
                        Attempt::Done(modality_ok(response))
                    }
                    // The failure is rebuilt rather than forwarding the core's
                    // body.
                    Err(error) => {
                        if should_fallback(&state, &selected, &provider_id, Some(&lock_key), &error)
                        {
                            Attempt::Next {
                                status: error.status,
                                message: error.message,
                            }
                        } else {
                            Attempt::Terminal(upstream_err(error.status, &error.message))
                        }
                    }
                }
            }
        },
    )
    .await
}

// ─── combo over the modality single-provider handlers ─────────────────────

/// `handleComboChat({...})` for search/fetch. The winning `Response` rides out
/// through a slot because `ComboOutcome` only carries the index.
async fn run_modality_combo<F, Fut>(
    state: &AppState,
    body: &Value,
    settings: &Value,
    combo_name: &str,
    models: &[String],
    mut single: F,
) -> Response
where
    F: FnMut(AppState, String) -> Fut,
    Fut: Future<Output = Response>,
{
    let slot: Arc<Mutex<Option<Response>>> = Arc::new(Mutex::new(None));
    let strategy = combo_strategy(settings, combo_name).to_string();
    let sticky = settings
        .get("comboStickyRoundRobinLimit")
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let state = state.clone();
    let write_slot = Arc::clone(&slot);

    let outcome = handle_combo_chat(
        body,
        models,
        Some(combo_name),
        &strategy,
        sticky,
        true,
        move |_index, model| {
            let slot = Arc::clone(&write_slot);
            let fut = single(state.clone(), model.to_string());
            async move {
                let response = fut.await;
                if !response.status().is_success() {
                    return combo_failure(response).await;
                }
                // Search and fetch answer JSON, so a non-JSON body is either an
                // unexpected upstream shape or a proxy error page. Leave it
                // untouched rather than buffering something unclassifiable.
                let is_json = response
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| v.contains("application/json"));
                if !is_json {
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(response);
                    return ComboAttempt::ok();
                }
                // Buffer a 2xx so an empty assistant message can be rejected
                // before it becomes the combo's answer. The rebuilt response
                // goes into the slot either way, so a zero-content win on the
                // last seat still returns the original body.
                let (parts, body) = response.into_parts();
                let bytes = axum::body::to_bytes(body, 16 << 20)
                    .await
                    .unwrap_or_default();
                let zero_content = serde_json::from_slice::<Value>(&bytes)
                    .is_ok_and(|v| router_sse::services::combo::is_zero_content_response(&v));
                let response = Response::from_parts(parts, axum::body::Body::from(bytes));
                *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(response);
                if zero_content {
                    ComboAttempt::zero_content()
                } else {
                    ComboAttempt::ok()
                }
            }
        },
    )
    .await;

    match outcome {
        ComboOutcome::Success { .. } => slot
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .unwrap_or_else(|| json_err(500, "combo produced no response")),
        ComboOutcome::AllFailed {
            status,
            message,
            retry_after,
            retry_after_human,
        } => match retry_after {
            Some(retry_after) => unavailable(status, &message, &retry_after, &retry_after_human),
            None => bare_error(status, &message),
        },
    }
}

/// Pull the message and the retry-after out of a failed attempt.
async fn combo_failure(response: Response) -> ComboAttempt {
    let code = response.status().as_u16();
    let (parts, body) = response.into_parts();
    let retry_after = parts
        .headers
        .get("retry-after")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let bytes = axum::body::to_bytes(body, 1 << 20)
        .await
        .unwrap_or_default();
    let message = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .cloned()
        })
        .map(|v| match v {
            Value::String(s) => s,
            other => other.to_string(),
        })
        .unwrap_or_default();
    ComboAttempt {
        ok: false,
        status: code,
        error_text: message,
        retry_after,
        zero_content: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_usage_accepts_only_the_expected_shape() {
        assert_eq!(
            exact_embedding_usage(Some(&json!({ "prompt_tokens": 12, "total_tokens": 12 }))),
            Some(json!({ "prompt_tokens": 12, "completion_tokens": 0, "total_tokens": 12 }))
        );
        assert_eq!(
            exact_embedding_usage(Some(
                &json!({ "input_tokens": 5, "output_tokens": 0, "total_tokens": 5 })
            )),
            Some(json!({ "prompt_tokens": 5, "completion_tokens": 0, "total_tokens": 5 }))
        );
        // `??` falls through on `null`, not just on absence.
        assert_eq!(
            exact_embedding_usage(Some(
                &json!({ "prompt_tokens": null, "input_tokens": 5, "total_tokens": 5 })
            )),
            Some(json!({ "prompt_tokens": 5, "completion_tokens": 0, "total_tokens": 5 }))
        );
        for rejected in [
            Value::Null,
            json!({}),
            json!({ "prompt_tokens": 0, "total_tokens": 0 }),
            json!({ "prompt_tokens": "12", "total_tokens": 12 }),
            json!({ "prompt_tokens": 12, "total_tokens": 13 }),
            json!({ "prompt_tokens": 12, "completion_tokens": 1, "total_tokens": 12 }),
            json!({ "prompt_tokens": 12, "total_tokens": 12, "estimated": true }),
            json!([1, 2]),
        ] {
            assert_eq!(exact_embedding_usage(Some(&rejected)), None, "{rejected}");
        }
        assert_eq!(exact_embedding_usage(None), None);
    }

    #[test]
    fn gemini_action_suffixes_strip_in_any_order() {
        assert_eq!(
            strip_gemini_action("gemini-2.0:streamGenerateContent"),
            "gemini-2.0"
        );
        assert_eq!(
            strip_gemini_action("gemini-2.0:generateContent"),
            "gemini-2.0"
        );
        assert_eq!(strip_gemini_action("plain"), "plain");
    }

    #[test]
    fn chat_mapper_drops_engine_cors_headers() {
        let result = ChatResult {
            status: 200,
            headers: vec![
                ("Content-Type".to_string(), "application/json".to_string()),
                ("Access-Control-Allow-Origin".to_string(), "*".to_string()),
            ],
            body: ChatBody::Json("{}".to_string()),
            log: None,
            usage_stats: None,
            error: None,
            resets_at_ms: None,
        };
        let response = chat_response(result);
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "application/json");
        assert!(
            !response
                .headers()
                .contains_key("access-control-allow-origin")
        );
    }

    /// A streaming chat response has to move the reclaim counter, or the idle
    /// gate opens mid-traffic and the trim faults pages out under load. The
    /// response is dropped at the end, which is what the counter has to see.
    #[test]
    fn a_streaming_chat_response_is_counted_while_it_lives() {
        let before = crate::reclaim::in_flight();
        let stream: router_sse::executors::executor::ByteStream =
            Box::pin(futures::stream::empty());
        let response = chat_response(ChatResult {
            status: 200,
            headers: Vec::new(),
            body: ChatBody::Stream(stream),
            log: None,
            usage_stats: None,
            error: None,
            resets_at_ms: None,
        });
        assert_eq!(crate::reclaim::in_flight(), before + 1);
        drop(response);
        assert_eq!(crate::reclaim::in_flight(), before);
    }

    #[test]
    fn unavailable_body_and_header_come_from_the_engine_helper() {
        let response = unavailable(
            503,
            "[a/b] nope",
            "2000-01-01T00:00:00.000Z",
            "reset after 1s",
        );
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(response.headers()["retry-after"], "1");
    }
}
