//! Ask one account's provider which models it serves.
//!
//! Providers answer in several shapes. [`normalize_rows`] reduces them to the row
//! the pickers read (`id`, `name`, `kind`, `contextLength`, `maxOutputTokens`,
//! `isVL`, `isReasoning`), then fills what the provider left out from the local
//! capability tables.

use std::collections::HashSet;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use reqwest::StatusCode;
use router_db::Db;
use serde_json::{Map, Value, json};

use super::codebuddy;
use crate::catalog::{catalog::get_thinking_levels, get_capabilities_for_model};
use crate::executors::http::{ProxyOptions, metadata_json, prepare_send_no_redirect};
use crate::providers::registry::{raw_models_for, registry};
use crate::services::auth::credentials_from_connection;
use crate::services::connection_proxy::resolve_connection_proxy_config;
use crate::services::nous;
use crate::services::token_refresh::{check_and_refresh_token, update_provider_credentials};
use crate::translator::concerns::primitives::js_truthy_opt;

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

/// The public catalog CommandCode's own CLI polls.
const COMMANDCODE_MODELS_URL: &str = "https://api.commandcode.ai/provider/v1/models?view=client";

/// What one fetch produced.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Discovery {
    pub models: Vec<Value>,
    /// CodeBuddy's capability rows, saved beside the models.
    pub metadata: Vec<Value>,
}

/// A failed fetch, with the status the dashboard route answers with. The message
/// is ours: an upstream body can echo the credential it rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveryError {
    pub status: u16,
    pub message: String,
}

impl DiscoveryError {
    fn new(status: u16, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

/// Where a provider lists its models.
struct Endpoint {
    url: String,
    /// The list is public, so the account's token stays home.
    public: bool,
    headers: Vec<(String, String)>,
}

/// Every provider here lists models at one fixed URL. Compatible nodes have a
/// URL of their own and are read where they are used.
fn endpoint(provider: &str) -> Option<Endpoint> {
    let private = |url: &str| Endpoint {
        url: url.to_string(),
        public: false,
        headers: Vec::new(),
    };
    let transport_headers = || -> Vec<(String, String)> {
        registry()
            .transport(provider)
            .and_then(|t| t.headers.as_ref())
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
            .collect()
    };
    Some(match provider {
        "agnes" => private("https://apihub.agnes-ai.com/v1/models"),
        "atria" => private("https://api.atria-asi.ai/v1/models"),
        "bai" => private("https://api.b.ai/v1/models"),
        "bazaarlink" => private("https://bazaarlink.ai/api/v1/models"),
        "dahl" => private("https://inference.dahl.global/v1/models"),
        "deepseek" => private("https://api.deepseek.com/models"),
        "mistral" => private("https://api.mistral.ai/v1/models"),
        "nous" => private(nous::NOUS_MODELS_URL),
        "nvidia" => private("https://integrate.api.nvidia.com/v1/models"),
        "openrouter" => private("https://openrouter.ai/api/v1/models"),
        "tokenharbor" => private("https://tokenharbor.ai/v1/models"),
        "codex" => {
            let version = registry()
                .transport("codex")
                .and_then(|t| t.cli_version.as_deref())?;
            Endpoint {
                headers: vec![("originator".into(), "codex_cli_rs".into())],
                ..private(&format!(
                    "https://chatgpt.com/backend-api/codex/models?client_version={version}"
                ))
            }
        }
        codebuddy::PROVIDER => Endpoint {
            headers: transport_headers(),
            ..private(codebuddy::CONFIG_URL)
        },
        "commandcode" => Endpoint {
            url: COMMANDCODE_MODELS_URL.to_string(),
            public: true,
            headers: transport_headers(),
        },
        "kilocode" | "opencode-go" => {
            let fetcher = registry().get(provider)?.extra.get("modelsFetcher")?;
            Endpoint {
                url: fetcher["url"].as_str()?.to_string(),
                public: true,
                headers: Vec::new(),
            }
        }
        _ => return None,
    })
}

/// Whether the provider has a model list worth syncing.
pub fn supports_live_catalog(provider: &str) -> bool {
    endpoint(provider).is_some()
}

/// Fetch and normalize the list `connection` can see, refreshing its token once
/// when the provider rejects it.
pub async fn discover(db: Db, connection: Value) -> Result<Discovery, DiscoveryError> {
    let provider = connection["provider"].as_str().unwrap_or_default();
    let endpoint = endpoint(provider)
        .ok_or_else(|| DiscoveryError::new(400, "Model listing unavailable for this connection"))?;
    let proxy =
        resolve_connection_proxy_config(&db, connection["providerSpecificData"].as_object());
    if proxy.source == "error" {
        return Err(DiscoveryError::new(
            502,
            "Could not resolve connection proxy",
        ));
    }
    let data = fetch(&db, provider, &connection, &endpoint, &proxy.to_options()).await?;
    Ok(parse(provider, &data))
}

async fn fetch(
    db: &Db,
    provider: &str,
    connection: &Value,
    endpoint: &Endpoint,
    proxy: &ProxyOptions,
) -> Result<Value, DiscoveryError> {
    let token = |key: &str| connection[key].as_str().filter(|s| !s.is_empty());
    let api_key = token("apiKey");
    let bearer = api_key.or_else(|| token("accessToken"));
    if bearer.is_none() && !endpoint.public {
        return Err(DiscoveryError::new(401, "No valid token found"));
    }
    let account = connection["providerSpecificData"]["chatgptAccountId"]
        .as_str()
        .filter(|id| provider == "codex" && !id.is_empty());

    let mut response = send(endpoint, bearer, account, proxy).await?;
    let rejected = matches!(
        response.status(),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    );
    if rejected && !endpoint.public && api_key.is_none() {
        let credentials = credentials_from_connection(connection);
        let refreshed = check_and_refresh_token(provider, &credentials, proxy, true).await;
        if let Some(patch) = refreshed.patch {
            let id = connection["id"].as_str().unwrap_or_default();
            update_provider_credentials(db, id, &patch);
            let bearer = refreshed.credentials.access_token.as_deref();
            response = send(endpoint, bearer, account, proxy).await?;
        }
    }

    let status = response.status();
    if !status.is_success() {
        return Err(DiscoveryError::new(
            status.as_u16(),
            format!("Failed to fetch models: {}", status.as_u16()),
        ));
    }
    metadata_json(response)
        .await
        .map_err(|_| DiscoveryError::new(502, "Invalid models response"))
}

async fn send(
    endpoint: &Endpoint,
    bearer: Option<&str>,
    account: Option<&str>,
    proxy: &ProxyOptions,
) -> Result<reqwest::Response, DiscoveryError> {
    let failed = || DiscoveryError::new(502, "Failed to fetch models");
    let target = prepare_send_no_redirect(&endpoint.url, proxy)
        .await
        .map_err(|_| failed())?;
    let mut request = target
        .client
        .get(&target.url)
        .timeout(REQUEST_TIMEOUT)
        .header("Accept", "application/json");
    for (name, value) in endpoint.headers.iter().chain(&target.extra_headers) {
        request = request.header(name, value);
    }
    if let Some(bearer) = bearer.filter(|_| !endpoint.public) {
        request = request.bearer_auth(bearer);
    }
    if let Some(account) = account {
        request = request.header("ChatGPT-Account-Id", account);
    }
    request.send().await.map_err(|_| failed())
}

/// Turn a provider's reply into rows.
fn parse(provider: &str, data: &Value) -> Discovery {
    let mut metadata = Vec::new();
    let rows = match provider {
        codebuddy::PROVIDER => {
            let (models, rows) = codebuddy::parse_config(data);
            metadata = rows;
            models
        }
        "codex" => append_codex_review_models(listed_models(data)),
        "commandcode" => parse_commandcode_models(data),
        "nous" => nous::normalize_models(data),
        _ => listed_models(data),
    };
    Discovery {
        models: normalize_rows(provider, &rows),
        metadata,
    }
}

/// An array, or the first of `data`, `models` and `results` that holds one.
fn listed_models(data: &Value) -> Vec<Value> {
    if let Some(list) = data.as_array() {
        return list.clone();
    }
    ["data", "models", "results"]
        .iter()
        .find_map(|key| data.get(key).and_then(Value::as_array))
        .cloned()
        .unwrap_or_default()
}

/// The first of `keys` holding a non-blank string.
fn text<'a>(row: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| row.get(key).and_then(Value::as_str))
        .map(str::trim)
        .find(|s| !s.is_empty())
}

/// Every Codex chat model also has a review variant billed to its own quota.
fn append_codex_review_models(models: Vec<Value>) -> Vec<Value> {
    let mut out = Vec::with_capacity(models.len() * 2);
    for model in models {
        let Some(id) = text(&model, &["id", "slug", "model", "name"]).map(str::to_string) else {
            continue;
        };
        if model["visibility"] == "hide" {
            continue;
        }
        let name = text(&model, &["display_name", "displayName", "name"])
            .unwrap_or(&id)
            .to_string();
        let mut row = model.as_object().cloned().unwrap_or_default();
        row.shift_remove("display_name");
        row.shift_remove("displayName");
        row.insert("id".into(), json!(id));
        row.insert("name".into(), json!(name));
        let has_review = non_chat_kind(&model, &id).is_none() && !id.ends_with("-review");
        out.push(Value::Object(row.clone()));
        if has_review {
            row.insert("id".into(), json!(format!("{id}-review")));
            row.insert("name".into(), json!(format!("{name} Review")));
            row.insert("upstreamModelId".into(), json!(id));
            row.insert("quotaFamily".into(), json!("review"));
            out.push(Value::Object(row));
        }
    }
    out
}

/// CommandCode nests its labels and names its limits its own way.
fn parse_commandcode_models(data: &Value) -> Vec<Value> {
    let non_empty = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty());
    data["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| text(row, &["id"]).is_some())
        .filter_map(|row| {
            let mut out = row.as_object()?.clone();
            if let Some(label) = text(&row["display"], &["label"]) {
                out.insert("name".into(), json!(label));
            }
            if let Some(description) = text(&row["display"], &["description"]) {
                out.insert("description".into(), json!(description));
            }
            let vision = row["inputModalities"]
                .as_array()
                .is_some_and(|m| m.iter().any(|v| v == "image"));
            out.insert("isVL".into(), json!(vision));
            out.insert(
                "isReasoning".into(),
                json!(non_empty(&row["reasoningEfforts"])),
            );
            Some(Value::Object(out))
        })
        .collect()
}

/// Declared by the row, or readable off the id, when it is not a chat model.
fn non_chat_kind(row: &Value, id: &str) -> Option<String> {
    static BY_ID: LazyLock<[(&str, Regex); 4]> = LazyLock::new(|| {
        let regex = |pattern| Regex::new(pattern).expect("static pattern");
        [
            ("embedding", regex(r"(?i)embed")),
            ("stt", regex(r"(?i)^(whisper|gpt-.*-transcribe)")),
            ("tts", regex(r"(?i)^(tts-|gpt-.*-tts)")),
            (
                "image",
                regex(r"(?i)^(gpt-image|dall-e|imagen-|flux-)|-image(-preview)?$"),
            ),
        ]
    });
    const KINDS: [&str; 7] = [
        "image",
        "embedding",
        "stt",
        "tts",
        "video",
        "systemone",
        "imageToText",
    ];
    if let Some(kind) = text(row, &["kind", "type"]).filter(|kind| KINDS.contains(kind)) {
        return Some(kind.to_string());
    }
    BY_ID
        .iter()
        .find(|(_, pattern)| pattern.is_match(id))
        .map(|(kind, _)| kind.to_string())
}

/// Passed through from a provider's row when present.
const ROW_FIELDS: [&str; 8] = [
    "upstreamModelId",
    "quotaFamily",
    "contextLength",
    "maxOutputTokens",
    "description",
    "isVL",
    "isReasoning",
    "isFree",
];

/// Models a chat or media endpoint cannot serve.
static UNSERVED_ID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(omni-moderation|text-moderation|sora-|gpt-.*-realtime)")
        .expect("static pattern")
});

fn normalize_rows(provider: &str, rows: &[Value]) -> Vec<Value> {
    let known = static_provider_models(provider);
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for row in rows {
        let row = match row {
            Value::String(id) => json!({ "id": id }),
            _ => row.clone(),
        };
        let Some(id) = text(&row, &["id", "slug", "model", "name"]) else {
            continue;
        };
        let hidden = ["isDisabled", "disabled", "hidden"]
            .iter()
            .any(|key| js_truthy_opt(row.get(key)));
        if hidden || id.chars().any(char::is_control) || !seen.insert(id.to_string()) {
            continue;
        }
        let original = known.iter().find(|m| m["id"] == id);
        let kind = original
            .and_then(|m| text(m, &["kind", "type"]).map(str::to_string))
            .or_else(|| non_chat_kind(&row, id));
        if kind.is_none() && !serves_text(&row) {
            continue;
        }
        if original.is_none() && UNSERVED_ID.is_match(id) {
            continue;
        }

        let name = text(&row, &["display_name", "displayName", "name"])
            .or_else(|| text(original?, &["name"]))
            .unwrap_or(id);
        let mut model = Map::new();
        model.insert("id".into(), json!(id));
        model.insert("name".into(), json!(name));
        if let Some(kind) = kind {
            model.insert("kind".into(), json!(kind));
        }
        for key in ROW_FIELDS {
            if let Some(value) = row.get(key).filter(|v| !v.is_null()) {
                model.insert(key.into(), value.clone());
            }
        }
        if provider == "nous" {
            model.insert("upstreamModelId".into(), json!(id));
        }
        fill_capabilities(provider, id, &row, &mut model);
        out.push(Value::Object(model));
    }
    out
}

fn serves_text(row: &Value) -> bool {
    let declares_other_output = row["architecture"]["output_modalities"]
        .as_array()
        .is_some_and(|outputs| !outputs.iter().any(|v| v == "text"));
    let other_type = matches!(
        row["type"].as_str(),
        Some("rerank" | "moderation" | "audio" | "realtime" | "fine-tuning")
    );
    !declares_other_output && !other_type
}

/// Limits and features: what the provider said, else what the local tables know.
fn fill_capabilities(provider: &str, id: &str, row: &Value, model: &mut Map<String, Value>) {
    let caps = get_capabilities_for_model(Some(provider), id);
    let positive = |paths: &[&str]| {
        paths
            .iter()
            .filter_map(|path| row.pointer(path).and_then(Value::as_i64))
            .find(|n| *n > 0)
    };
    let window = positive(&[
        "/contextLength",
        "/context_length",
        "/context_window",
        "/maxInputTokens",
        "/limit/context",
    ]);
    model.insert(
        "contextLength".into(),
        json!(window.unwrap_or(caps.context_window)),
    );
    match positive(&[
        "/maxOutputTokens",
        "/max_output_tokens",
        "/top_provider/max_completion_tokens",
        "/limit/output",
    ]) {
        Some(output) => model.insert("maxOutputTokens".into(), json!(output)),
        None => model.shift_remove("maxOutputTokens"),
    };
    let flag = |keys: &[&str], fallback: bool| {
        keys.iter()
            .find_map(|key| row.get(key).and_then(Value::as_bool))
            .unwrap_or(fallback)
    };
    model.insert(
        "isVL".into(),
        json!(flag(&["isVL", "supportsImages"], caps.vision)),
    );
    model.insert(
        "isReasoning".into(),
        json!(flag(
            &["isReasoning", "supportsThinking", "supportsReasoning"],
            caps.reasoning
        )),
    );
    if let Some(levels) = get_thinking_levels(Some(provider), id).filter(|l| !l.is_empty()) {
        model.insert("thinking_levels".into(), json!(levels));
    }
}

/// The committed rows for a provider, every one with an `id` and a `name`.
pub fn static_provider_models(provider: &str) -> Vec<Value> {
    raw_models_for(registry().alias_for(provider))
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let mut row = row.as_object()?.clone();
            let id = row.get("id")?.as_str()?.to_string();
            if row.get("name").is_none_or(Value::is_null) {
                row.insert("name".into(), json!(id));
            }
            Some(Value::Object(row))
        })
        .collect()
}

/// Add the committed rows a provider's list leaves out by design: media models,
/// and local variants of a model it does list.
pub fn merge_static_models(provider: &str, live: &[Value]) -> Vec<Value> {
    let mut models = live.to_vec();
    if models.is_empty() {
        return models;
    }
    let mut ids: HashSet<String> = models
        .iter()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect();
    for row in static_provider_models(provider) {
        let id = row["id"].as_str().unwrap_or_default();
        let is_media = text(&row, &["kind", "type"]).is_some_and(|kind| kind != "llm");
        let base = text(&row, &["upstreamModelId"]).or_else(|| id.strip_suffix("[1m]"));
        if !ids.contains(id) && (is_media || base.is_some_and(|base| ids.contains(base))) {
            ids.insert(id.to_string());
            models.push(row);
        }
    }
    models
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(models: &[Value]) -> Vec<&str> {
        models.iter().filter_map(|m| m["id"].as_str()).collect()
    }

    #[test]
    fn every_live_provider_is_one_we_ship() {
        for provider in [
            "agnes",
            "atria",
            "bai",
            "bazaarlink",
            "codebuddy-intl",
            "codex",
            "commandcode",
            "dahl",
            "deepseek",
            "kilocode",
            "mistral",
            "nous",
            "nvidia",
            "opencode-go",
            "openrouter",
            "tokenharbor",
        ] {
            assert!(registry().get(provider).is_some(), "{provider}");
            let endpoint = endpoint(provider).unwrap_or_else(|| panic!("{provider}"));
            assert!(endpoint.url.starts_with("https://"), "{provider}");
        }
        assert!(!supports_live_catalog("tavily"));
        assert!(!supports_live_catalog("openai-compatible-x"));
    }

    #[test]
    fn rows_keep_what_the_provider_said_and_fill_the_rest() {
        let data = json!({ "data": [
            { "id": "deepseek-v4-pro", "context_length": 77, "supportsImages": true },
            { "id": "deepseek-v4-pro", "context_length": 1 },
            "bare-id",
            { "id": "off", "disabled": true },
            { "id": "bad\u{7}id" },
            { "name": "  " },
        ] });
        let models = parse("deepseek", &data).models;
        assert_eq!(ids(&models), ["deepseek-v4-pro", "bare-id"]);
        assert_eq!(models[0]["contextLength"], 77);
        assert_eq!(models[0]["isVL"], true);
        let caps = get_capabilities_for_model(Some("deepseek"), "bare-id");
        assert_eq!(models[1]["contextLength"], caps.context_window);
        assert!(models[1].get("maxOutputTokens").is_none());
    }

    #[test]
    fn models_no_endpoint_serves_are_dropped_and_media_is_labelled() {
        let data = json!({ "data": [
            { "id": "chat", "architecture": { "output_modalities": ["text"] } },
            { "id": "painter", "architecture": { "output_modalities": ["image"] } },
            { "id": "ranker", "type": "rerank" },
            { "id": "sora-3" },
            { "id": "text-embed-large" },
            { "id": "gpt-image-2" },
        ] });
        let models = parse("openrouter", &data).models;
        assert_eq!(ids(&models), ["chat", "text-embed-large", "gpt-image-2"]);
        assert_eq!(models[1]["kind"], "embedding");
        assert_eq!(models[2]["kind"], "image");
    }

    #[test]
    fn codex_chat_models_gain_a_review_variant() {
        let data = json!({ "models": [
            { "slug": "gpt-9", "display_name": "GPT-9" },
            { "slug": "secret", "visibility": "hide" },
            { "slug": "gpt-image-9", "type": "image" },
        ] });
        let models = parse("codex", &data).models;
        assert_eq!(ids(&models), ["gpt-9", "gpt-9-review", "gpt-image-9"]);
        assert_eq!(models[1]["name"], "GPT-9 Review");
        assert_eq!(models[1]["upstreamModelId"], "gpt-9");
        assert_eq!(models[1]["quotaFamily"], "review");
    }

    #[test]
    fn commandcode_labels_limits_and_hidden_rows() {
        let data = json!({ "data": [
            {
                "id": "claude-fable-5-2",
                "context_length": 1_000_000,
                "inputModalities": ["text", "image"],
                "reasoningEfforts": ["low"],
                "display": { "label": "Claude Fable 5.2" },
            },
            { "id": "stealth", "hidden": true },
            { "display": { "label": "no id" } },
            { "id": "text-only", "name": "Text Only" },
        ] });
        let models = parse("commandcode", &data).models;
        assert_eq!(ids(&models), ["claude-fable-5-2", "text-only"]);
        assert_eq!(models[0]["name"], "Claude Fable 5.2");
        assert_eq!(models[0]["contextLength"], 1_000_000);
        assert_eq!(models[0]["isVL"], true);
        assert_eq!(models[0]["isReasoning"], true);
        assert_eq!(models[1]["isVL"], false);
    }

    #[test]
    fn static_variants_follow_their_base_model() {
        assert!(merge_static_models("codex", &[]).is_empty());
        let review = static_provider_models("codex")
            .into_iter()
            .find(|m| m["id"].as_str().is_some_and(|id| id.ends_with("-review")))
            .expect("codex ships review variants");
        let base = json!({ "id": review["upstreamModelId"], "name": "base" });
        let merged = merge_static_models("codex", &[base]);
        assert!(merged.iter().any(|m| m["id"] == review["id"]));
        let other = merge_static_models("codex", &[json!({ "id": "unrelated" })]);
        assert!(!other.iter().any(|m| m["id"] == review["id"]));
    }
}
