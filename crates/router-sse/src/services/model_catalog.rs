//! The `/v1/models`, `/v1/models/{kind}`, `/v1/models/info` and
//! `/v1beta/models` catalog builders.
//!
//! These live in the engine rather than the route layer because they read the
//! registry, the DB and — for the compatible providers — the network. The axum
//! handlers are thin: parse the query, call one of these, serialize.

use crate::executors::http::metadata_json;
use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};

use router_db::Db;

use crate::catalog::{
    aggregate_combo_capabilities, capabilities_from_service_kind, combo_seat_limits,
    get_capabilities_for_model,
};
use crate::executors::http::{ProxyOptions, prepare_send};
use crate::providers::model::Model;
use crate::providers::registry::registry;
use crate::providers::ui::{is_anthropic_compatible_provider, is_openai_compatible_provider};
use crate::services::model_catalog_sync::{OPENCODE, opencode_models};
use crate::services::provider_models::{saved_models_by_provider, select_catalog_account};

/// LLM kind sentinel — combos and models with no explicit kind default to LLM.
const LLM_KIND: &str = "llm";

/// Sent by `fetch_compatible_model_ids` so a
/// second 9router instance recognises the request as its own and skips its own
/// dynamic fetch, breaking the recursive loop between two instances pointed at
/// each other.
pub const INTERNAL_MODELS_FETCH_HEADER: &str = "x-9r-internal-models-fetch";

/// Map the per-model `type` field onto a service kind.
fn model_kind(model: &Model) -> &'static str {
    match model.kind() {
        "image" => "image",
        "tts" => "tts",
        "embedding" => "embedding",
        "stt" => "stt",
        "imageToText" => "imageToText",
        "video" => "video",
        _ => LLM_KIND,
    }
}

/// `kind || type || fallback`, with no kind mapping. Used for custom models
/// and `models/info`.
pub fn raw_model_kind(value: &Value, fallback: Option<&str>) -> Option<String> {
    value
        .get("kind")
        .or_else(|| value.get("type"))
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| fallback.map(str::to_string))
}

/// Guess a kind from the model id when the registry has no entry.
fn infer_kind_from_unknown_model_id(model_id: &str) -> &'static str {
    let lower = model_id.to_lowercase();
    if lower.contains("embed") {
        return "embedding";
    }
    if ["tts", "speech", "audio", "voice"]
        .iter()
        .any(|t| lower.contains(t))
    {
        return "tts";
    }
    if [
        "image",
        "imagen",
        "dall-",
        "dalle",
        "flux",
        "sdxl",
        "sd-",
        "stable-diffusion",
    ]
    .iter()
    .any(|t| lower.contains(t))
    {
        return "image";
    }
    LLM_KIND
}

/// Whether the provider's `serviceKinds` intersect the filter.
fn provider_matches_kinds(provider_id: &str, kind_filter: &[&str]) -> bool {
    let kinds: Vec<String> = registry()
        .get(provider_id)
        .and_then(|p| p.extra.get("serviceKinds"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .filter(|k: &Vec<String>| !k.is_empty())
        .unwrap_or_else(|| vec![LLM_KIND.to_string()]);
    kind_filter
        .iter()
        .any(|k| kinds.iter().any(|candidate| candidate == k))
}

/// Whether the combo's kind is in the filter.
fn combo_matches_kinds(combo: &Value, kind_filter: &[&str]) -> bool {
    let kind = combo
        .get("kind")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(LLM_KIND);
    kind_filter.contains(&kind)
}

/// The provider's UI alias, else its alias, else the id.
fn get_provider_alias(provider_id: &str) -> String {
    registry()
        .get(provider_id)
        .and_then(|p| p.ui_alias_or_alias())
        .unwrap_or(provider_id)
        .to_string()
}

/// Map each built transport's alias to its provider id.
fn alias_to_provider_id() -> std::collections::HashMap<String, String> {
    registry()
        .transport_ids()
        .map(|id| (registry().alias_for(id).to_string(), id.to_string()))
        .collect()
}

/// The `{data|models|results}` array an OpenAI-style listing returns, or the
/// value itself when it is already an array.
fn parse_openai_style_models(data: &Value) -> &[Value] {
    if let Some(array) = data.as_array() {
        return array;
    }
    for key in ["data", "models", "results"] {
        if let Some(array) = data.get(key).and_then(Value::as_array) {
            return array;
        }
    }
    &[]
}

/// Fetch model ids from an OpenAI- or Anthropic-compatible `/models` endpoint.
///
/// Needs `connection.apiKey` and a string `providerSpecificData.baseUrl`; any
/// other provider shape returns empty. Five-second timeout, and a plain fetch:
/// no connection proxy is applied on this path.
pub async fn fetch_compatible_model_ids(connection: &Value) -> Vec<String> {
    let Some(api_key) = connection
        .get("apiKey")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    else {
        return Vec::new();
    };
    let provider = connection
        .get("provider")
        .and_then(Value::as_str)
        .unwrap_or("");
    let base_url = connection
        .get("providerSpecificData")
        .and_then(|p| p.get("baseUrl"))
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .unwrap_or_default();
    if base_url.is_empty() {
        return Vec::new();
    }

    let mut url = format!("{base_url}/models");
    let mut headers: Vec<(String, String)> =
        vec![("Content-Type".to_string(), "application/json".to_string())];

    if is_openai_compatible_provider(provider) {
        headers.push(("Authorization".to_string(), format!("Bearer {api_key}")));
    } else if is_anthropic_compatible_provider(provider) {
        if url.ends_with("/messages/models") {
            url.truncate(url.len() - 9);
        } else if url.ends_with("/messages") {
            let base = url[..url.len() - 9].to_string();
            url = format!("{base}/models");
        }
        headers.push(("x-api-key".to_string(), api_key.to_string()));
        headers.push(("anthropic-version".to_string(), "2023-06-01".to_string()));
        headers.push(("Authorization".to_string(), format!("Bearer {api_key}")));
    } else {
        return Vec::new();
    }

    headers.push((INTERNAL_MODELS_FETCH_HEADER.to_string(), "1".to_string()));

    let Ok(target) = prepare_send(&url, &ProxyOptions::default()).await else {
        return Vec::new();
    };
    let mut request = target.client.get(&target.url);
    for (name, value) in headers.iter().chain(target.extra_headers.iter()) {
        request = request.header(name.as_str(), value.as_str());
    }
    let Ok(response) = request
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
    else {
        return Vec::new();
    };
    if !response.status().is_success() {
        return Vec::new();
    }
    let Ok(data) = metadata_json(response).await else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for model in parse_openai_style_models(&data) {
        let id = model
            .get("id")
            .or_else(|| model.get("name"))
            .or_else(|| model.get("model"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(id) = id
            && seen.insert(id.to_string())
        {
            out.push(id.to_string());
        }
    }
    out
}

/// Limits and features off a saved provider row, laid over the local table.
fn apply_live_capabilities(caps: &mut Value, live: &Value) {
    for (from, to) in [
        ("contextLength", "contextWindow"),
        ("maxOutputTokens", "maxOutput"),
    ] {
        if live[from].is_number() {
            caps[to] = live[from].clone();
        }
    }
    for (from, to) in [("isVL", "vision"), ("isReasoning", "reasoning")] {
        if live[from].is_boolean() {
            caps[to] = live[from].clone();
        }
    }
}

/// Build the catalog: combos first, then each active connection's models, or
/// the static registry plus custom models when there are no connections.
pub async fn build_models_list(
    db: &Db,
    kind_filter: &[&str],
    skip_dynamic_fetch: bool,
) -> Vec<Value> {
    let mut connections: Vec<Value> = db
        .with_conn(|conn| router_db::repos::connections::get_provider_connections(conn, None, None))
        .unwrap_or_default();
    connections.retain(|c| c.get("isActive") != Some(&Value::Bool(false)));

    let combos: Vec<Value> = db
        .with_conn(router_db::repos::combos::get_combos)
        .unwrap_or_default();
    let custom_models: Vec<Value> = db
        .with_conn(router_db::repos::aliases::get_custom_models)
        .unwrap_or_default();
    let model_aliases: Value = db
        .with_conn(router_db::repos::aliases::get_model_aliases)
        .unwrap_or(Value::Null);
    let disabled_by_alias: Value = db
        .with_conn(router_db::repos::aliases::get_disabled_models)
        .unwrap_or(Value::Null);

    let is_disabled = |alias: &str, model_id: &str| -> bool {
        disabled_by_alias
            .get(alias)
            .and_then(Value::as_array)
            .is_some_and(|ids| ids.iter().any(|v| v == "*" || v == model_id))
    };
    let mut saved_models = db
        .with_conn(|conn| saved_models_by_provider(conn, &connections))
        .unwrap_or_default();

    let mut active_by_provider: Vec<(String, Value)> = Vec::new();
    for conn in &connections {
        let Some(provider) = conn.get("provider").and_then(Value::as_str) else {
            continue;
        };
        if !active_by_provider.iter().any(|(p, _)| p == provider) {
            active_by_provider.push((provider.to_string(), conn.clone()));
        }
    }

    // A no-auth free provider (opencode) has no connection row, so the branch
    // below would drop it entirely once any other provider is connected. Seed a
    // synthetic one so its models stay listed.
    for entry in registry().entries() {
        if entry.category.as_deref() != Some("free") || entry.no_auth != Some(true) {
            continue;
        }
        if active_by_provider.iter().any(|(p, _)| p == &entry.id) {
            continue;
        }
        active_by_provider.push((
            entry.id.clone(),
            json!({ "id": "noauth", "provider": entry.id, "isActive": true }),
        ));
    }

    let mut models: Vec<Value> = Vec::new();
    let opencode_live = (!skip_dynamic_fetch && kind_filter.contains(&LLM_KIND))
        .then(opencode_models)
        .flatten();

    // Combos first (filtered by kind). Web combos expose `kind` so the caller can
    // tell search from fetch.
    let combo_by_name: Map<String, Value> = combos
        .iter()
        .filter_map(|c| {
            let name = c.get("name").and_then(Value::as_str)?;
            Some((
                name.to_string(),
                c.get("models").cloned().unwrap_or(json!([])),
            ))
        })
        .collect();
    let combo_lookup = |name: &str| -> Option<Vec<String>> {
        combo_by_name.get(name).and_then(Value::as_array).map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
    };

    for combo in &combos {
        if !combo_matches_kinds(combo, kind_filter) {
            continue;
        }
        let mut entry = Map::new();
        entry.insert(
            "id".into(),
            combo.get("name").cloned().unwrap_or(Value::Null),
        );
        entry.insert("object".into(), json!("model"));
        entry.insert("owned_by".into(), json!("combo"));
        let kind = combo.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind == "webSearch" || kind == "webFetch" {
            entry.insert("kind".into(), json!(kind));
        } else {
            let combo_models: Vec<String> = combo
                .get("models")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if let Some(caps) = aggregate_combo_capabilities(&combo_models, combo_lookup) {
                entry.insert("capabilities".into(), caps);
            }
            // Any seat can serve the request, so the only window a combo can
            // promise is its smallest. Publishing nothing leaves a client to
            // guess from the name — and it guesses high.
            let combo_name = combo.get("name").and_then(Value::as_str);
            let (window, output) = combo_seat_limits(combo_name, &combo_models, combo_lookup);
            if let Some(window) = window {
                entry.insert("context_length".into(), json!(window));
            }
            if let Some(output) = output {
                entry.insert("max_completion_tokens".into(), json!(output));
            }
        }
        models.push(Value::Object(entry));
    }

    if connections.is_empty() {
        // An empty DB still lists committed models and free models that need no connection.
        let alias_to_provider = alias_to_provider_id();
        for (alias, provider_models) in registry().models_iter() {
            let provider_id = alias_to_provider
                .get(alias)
                .map(String::as_str)
                .unwrap_or(alias);
            if !provider_matches_kinds(provider_id, kind_filter) {
                continue;
            }
            let registered = provider_models
                .iter()
                .map(|model| (model.id.as_str(), model_kind(model)));
            let discovered = opencode_live
                .as_deref()
                .filter(|_| provider_id == OPENCODE)
                .into_iter()
                .flat_map(|live| live.keys())
                .filter(|id| !provider_models.iter().any(|model| model.id == **id))
                .map(|id| (id.as_str(), LLM_KIND));
            for (model_id, kind) in registered.chain(discovered) {
                if !kind_filter.contains(&kind)
                    || is_disabled(alias, model_id)
                    || is_disabled(provider_id, model_id)
                {
                    continue;
                }
                let caps = get_capabilities_for_model(Some(alias), model_id);
                let mut entry = Map::new();
                entry.insert("id".into(), json!(format!("{alias}/{model_id}")));
                entry.insert("object".into(), json!("model"));
                entry.insert("owned_by".into(), json!(alias));
                entry.insert("capabilities".into(), json!(caps));
                // The OpenAI/OpenRouter convention puts the limits at the top
                // level; not every client recurses into `capabilities`.
                if kind == LLM_KIND {
                    entry.insert("context_length".into(), json!(caps.context_window));
                    entry.insert("max_completion_tokens".into(), json!(caps.max_output));
                }
                add_thinking_levels(&mut entry, Some(alias), model_id);
                models.push(Value::Object(entry));
            }
        }

        for custom in &custom_models {
            let Some(id) = custom.get("id").and_then(Value::as_str) else {
                continue;
            };
            if custom
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t != "llm")
            {
                continue;
            }
            if !kind_filter.contains(&LLM_KIND) {
                continue;
            }
            let Some(provider_alias) = custom.get("providerAlias").and_then(Value::as_str) else {
                continue;
            };
            let model_id = id.trim();
            if model_id.is_empty() {
                continue;
            }
            models.push(json!({
                "id": format!("{provider_alias}/{model_id}"),
                "object": "model",
                "owned_by": provider_alias,
            }));
        }
    } else {
        for (provider_id, conn) in &active_by_provider {
            if !provider_matches_kinds(provider_id, kind_filter) {
                continue;
            }
            let static_alias = registry().alias_for(provider_id).to_string();
            let output_alias = conn
                .get("providerSpecificData")
                .and_then(|p| p.get("prefix"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| get_provider_alias(provider_id))
                .trim()
                .to_string();
            // `"*"` hides the whole provider. Checked here, ahead of the listing
            // call a compatible node needs.
            if [&output_alias, &static_alias, provider_id]
                .iter()
                .any(|alias| is_disabled(alias, "*"))
            {
                continue;
            }
            let provider_models = registry().models_for(&static_alias);
            let enabled_models = conn
                .get("providerSpecificData")
                .and_then(|p| p.get("enabledModels"))
                .and_then(Value::as_array)
                .cloned();
            let has_explicit_enabled_models =
                enabled_models.as_ref().is_some_and(|list| !list.is_empty());
            let is_compatible = is_openai_compatible_provider(provider_id)
                || is_anthropic_compatible_provider(provider_id);

            let static_kind_by_id: std::collections::HashMap<String, &'static str> =
                provider_models
                    .iter()
                    .map(|m| (m.id.clone(), model_kind(m)))
                    .collect();

            let mut raw_model_ids: Vec<String> = if has_explicit_enabled_models {
                let mut seen = HashSet::new();
                enabled_models
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|v| v.as_str().map(str::trim).map(str::to_string))
                    .filter(|s| !s.is_empty())
                    .filter(|s| seen.insert(s.clone()))
                    .collect()
            } else {
                provider_models.iter().map(|m| m.id.clone()).collect()
            };

            if is_compatible && raw_model_ids.is_empty() && !skip_dynamic_fetch {
                let accounts: Vec<Value> = connections
                    .iter()
                    .filter(|c| c["provider"] == provider_id.as_str())
                    .cloned()
                    .collect();
                let account = select_catalog_account(&accounts, None);
                raw_model_ids = fetch_compatible_model_ids(account.unwrap_or(conn)).await;
            }
            let saved = saved_models
                .remove(provider_id)
                .filter(|_| !has_explicit_enabled_models)
                .unwrap_or_default();
            if !saved.is_empty() {
                raw_model_ids = saved
                    .iter()
                    .filter_map(|m| m["id"].as_str().map(str::to_string))
                    .collect();
            }
            let saved_by_id: HashMap<&str, &Value> = saved
                .iter()
                .filter_map(|m| Some((m["id"].as_str()?, m)))
                .collect();
            let live_models = opencode_live.as_deref().filter(|_| provider_id == OPENCODE);
            if !has_explicit_enabled_models && let Some(live) = live_models {
                raw_model_ids.extend(live.keys().cloned());
            }

            let strip_prefix = |model_id: &str| -> String {
                for prefix in [&output_alias, &static_alias, provider_id] {
                    let with_slash = format!("{prefix}/");
                    if model_id.starts_with(&with_slash) {
                        return model_id[with_slash.len()..].to_string();
                    }
                }
                model_id.to_string()
            };
            let model_ids: Vec<String> = raw_model_ids
                .iter()
                .map(|id| strip_prefix(id))
                .filter(|id| !id.trim().is_empty())
                .collect();

            let mut custom_kind_by_id: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            let custom_model_ids: Vec<String> = custom_models
                .iter()
                .filter(|m| {
                    let Some(_) = m.get("id").and_then(Value::as_str) else {
                        return false;
                    };
                    let kind =
                        raw_model_kind(m, Some(LLM_KIND)).unwrap_or_else(|| LLM_KIND.to_string());
                    let kind_allowed = kind_filter.contains(&kind.as_str())
                        || (kind == "imageToText" && kind_filter.contains(&LLM_KIND));
                    if !kind_allowed {
                        return false;
                    }
                    let alias = m.get("providerAlias").and_then(Value::as_str).unwrap_or("");
                    alias == static_alias || alias == output_alias || alias == provider_id
                })
                .map(|m| {
                    let id = m
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !id.is_empty() {
                        let kind = raw_model_kind(m, Some(LLM_KIND))
                            .unwrap_or_else(|| LLM_KIND.to_string());
                        custom_kind_by_id.insert(id.clone(), kind);
                    }
                    id
                })
                .filter(|id| !id.is_empty())
                .collect();

            let alias_model_ids: Vec<String> = model_aliases
                .as_object()
                .map(|m| m.values().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .filter(|full| {
                    full.contains('/')
                        && (full.starts_with(&format!("{output_alias}/"))
                            || full.starts_with(&format!("{static_alias}/"))
                            || full.starts_with(&format!("{provider_id}/")))
                })
                .map(|full| strip_prefix(&full))
                .filter(|id| !id.trim().is_empty())
                .collect();

            let mut merged: Vec<String> = Vec::new();
            let mut seen_ids = HashSet::new();
            for id in model_ids
                .into_iter()
                .chain(custom_model_ids)
                .chain(alias_model_ids)
            {
                if seen_ids.insert(id.clone()) {
                    merged.push(id);
                }
            }

            for model_id in merged {
                let custom_kind = custom_kind_by_id.get(&model_id).map(String::as_str);
                let static_kind = static_kind_by_id.get(&model_id).copied().or_else(|| {
                    live_models
                        .filter(|live| live.contains_key(&model_id))
                        .map(|_| LLM_KIND)
                });
                let saved_model = saved_by_id.get(model_id.as_str()).copied();
                let saved_kind = saved_model.map(|m| m["kind"].as_str().unwrap_or(LLM_KIND));
                let kind: &str = custom_kind
                    .or(static_kind)
                    .or(saved_kind)
                    .unwrap_or_else(|| infer_kind_from_unknown_model_id(&model_id));
                let allow_as_llm = kind == "imageToText" && kind_filter.contains(&LLM_KIND);
                if !kind_filter.contains(&kind) && !allow_as_llm {
                    continue;
                }
                if is_disabled(&output_alias, &model_id)
                    || is_disabled(&static_alias, &model_id)
                    || is_disabled(provider_id, &model_id)
                {
                    continue;
                }

                let mut model = Map::new();
                model.insert("id".into(), json!(format!("{output_alias}/{model_id}")));
                model.insert("object".into(), json!("model"));
                model.insert("owned_by".into(), json!(output_alias));

                let catalog_provider = if is_compatible {
                    output_alias.as_str()
                } else {
                    provider_id
                };
                let service_caps = capabilities_from_service_kind(custom_kind.unwrap_or(""));
                let mut caps = service_caps.or_else(|| {
                    (kind == LLM_KIND).then(|| {
                        json!(get_capabilities_for_model(
                            Some(catalog_provider),
                            &model_id
                        ))
                    })
                });
                if let Some(mut caps_value) = caps.take() {
                    if kind == LLM_KIND
                        && let Some(live) = saved_model
                    {
                        apply_live_capabilities(&mut caps_value, live);
                    }
                    model.insert("capabilities".into(), caps_value.clone());
                    if kind == LLM_KIND || allow_as_llm {
                        let mut context_window =
                            caps_value.get("contextWindow").and_then(Value::as_f64);
                        let mut max_output = caps_value.get("maxOutput").and_then(Value::as_f64);
                        if context_window.is_none() || max_output.is_none() {
                            let fallback =
                                get_capabilities_for_model(Some(catalog_provider), &model_id);
                            if context_window.is_none() {
                                context_window = Some(fallback.context_window as f64);
                            }
                            if max_output.is_none() {
                                max_output = Some(fallback.max_output as f64);
                            }
                        }
                        if let Some(v) = context_window {
                            model.insert("context_length".into(), json!(v));
                        }
                        if let Some(v) = max_output {
                            model.insert("max_completion_tokens".into(), json!(v));
                        }
                    }
                }
                add_thinking_levels(&mut model, Some(provider_id), &model_id);
                models.push(Value::Object(model));
            }

            // Web search/fetch — the provider IS the model, so expose
            // `{alias}/search` and `{alias}/fetch` as explicit-kind entries.
            if kind_filter.contains(&"webSearch")
                && crate::modalities::provider_config(provider_id, "searchConfig").is_some()
            {
                models.push(json!({
                    "id": format!("{output_alias}/search"),
                    "object": "model",
                    "kind": "webSearch",
                    "owned_by": output_alias,
                }));
            }
            if kind_filter.contains(&"webFetch")
                && crate::modalities::provider_config(provider_id, "fetchConfig").is_some()
            {
                models.push(json!({
                    "id": format!("{output_alias}/fetch"),
                    "object": "model",
                    "kind": "webFetch",
                    "owned_by": output_alias,
                }));
            }
        }
    }

    let mut deduped = Vec::new();
    let mut seen = HashSet::new();
    for model in models {
        let Some(id) = model.get("id").and_then(Value::as_str) else {
            continue;
        };
        if id.is_empty() || !seen.insert(id.to_string()) {
            continue;
        }
        deduped.push(model);
    }
    deduped
}

/// `model.thinking_levels`: the selectable effort set the dashboard picker shows,
/// so a client can build its own effort selector instead of keeping a per-model
/// table. Omitted when the model has no reasoning.
fn add_thinking_levels(entry: &mut Map<String, Value>, provider: Option<&str>, model: &str) {
    if let Some(levels) = crate::catalog::catalog::get_thinking_levels(provider, model)
        && !levels.is_empty()
    {
        entry.insert("thinking_levels".into(), json!(levels));
    }
}

/// Map a catalog kind slug to the service kinds it covers.
pub fn kind_slug_map(slug: &str) -> Option<&'static [&'static str]> {
    Some(match slug {
        "image" => &["image"],
        "tts" => &["tts"],
        "stt" => &["stt"],
        "embedding" => &["embedding"],
        "image-to-text" => &["imageToText"],
        "web" => &["webSearch", "webFetch"],
        _ => return None,
    })
}

/// The endpoint each model kind is served from.
fn kind_endpoint(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "llm" => "/v1/chat/completions",
        "image" => "/v1/images/generations",
        "tts" => "/v1/audio/speech",
        "stt" => "/v1/audio/transcriptions",
        "embedding" => "/v1/embeddings",
        "imageToText" => "/v1/chat/completions",
        "webSearch" => "/v1/search",
        "webFetch" => "/v1/fetch",
        _ => return None,
    })
}

/// Resolve a `provider/model` id against the registry, optionally pinned to a
/// requested kind.
pub fn model_info_lookup(full_id: &str, requested_kind: Option<&str>) -> Option<Value> {
    let (alias, model_id) = full_id.split_once('/')?;
    let provider_id = crate::providers::ui::alias_maps()
        .0
        .get(alias)
        .and_then(Value::as_str)
        .unwrap_or(alias)
        .to_string();
    let provider_name = registry()
        .get(&provider_id)
        .and_then(|p| p.display.as_ref())
        .and_then(|d| d.get("name"))
        .and_then(Value::as_str)
        .unwrap_or(&provider_id)
        .to_string();

    let list = {
        let by_alias = registry().models_for(alias);
        if by_alias.is_empty() && alias != provider_id {
            registry().models_for(&provider_id)
        } else {
            by_alias
        }
    };

    let found = list
        .iter()
        .find(|m| m.id == model_id && requested_kind.is_none_or(|k| m.kind() == k));
    if let Some(m) = found {
        let kind = m.kind();
        let mut out = Map::new();
        out.insert("id".into(), json!(format!("{alias}/{}", m.id)));
        out.insert(
            "name".into(),
            json!(m.name.clone().unwrap_or_else(|| m.id.clone())),
        );
        out.insert("kind".into(), json!(kind));
        out.insert("owned_by".into(), json!(alias));
        out.insert(
            "endpoint".into(),
            kind_endpoint(kind).map_or(Value::Null, |e| json!(e)),
        );
        if let Some(params) = &m.params {
            out.insert("params".into(), params.clone());
        }
        if let Some(caps) = &m.capabilities {
            out.insert("capabilities".into(), caps.clone());
        }
        if let Some(options) = m.extra.get("options") {
            out.insert("options".into(), options.clone());
        }
        if let Some(dimensions) = &m.dimensions {
            out.insert("dimensions".into(), dimensions.clone());
        }
        if let Some(window) = m.extra.get("contextWindow") {
            out.insert("contextWindow".into(), window.clone());
        }
        return Some(Value::Object(out));
    }

    // Web search/fetch — the virtual `search` / `fetch` ids.
    let search_config = crate::modalities::provider_config(&provider_id, "searchConfig");
    if model_id == "search" && search_config.is_some() {
        let mut out = Map::new();
        out.insert("id".into(), json!(format!("{alias}/search")));
        out.insert("name".into(), json!(format!("{provider_name} Search")));
        out.insert("kind".into(), json!("webSearch"));
        out.insert("owned_by".into(), json!(alias));
        out.insert("endpoint".into(), json!("/v1/search"));
        out.insert(
            "params".into(),
            json!([
                "query",
                "max_results",
                "country",
                "language",
                "time_range",
                "domain_filter",
                "search_type"
            ]),
        );
        if let Some(cfg) = search_config {
            if let Some(v) = cfg.get("searchTypes") {
                out.insert("searchTypes".into(), v.clone());
            }
            if let Some(v) = cfg.get("maxMaxResults") {
                out.insert("maxResults".into(), v.clone());
            }
            if let Some(v) = cfg.get("requiredOptions") {
                out.insert("required".into(), v.clone());
            }
        }
        return Some(Value::Object(out));
    }
    if model_id == "fetch"
        && crate::modalities::provider_config(&provider_id, "fetchConfig").is_some()
    {
        let mut out = Map::new();
        out.insert("id".into(), json!(format!("{alias}/fetch")));
        out.insert("name".into(), json!(format!("{provider_name} Fetch")));
        out.insert("kind".into(), json!("webFetch"));
        out.insert("owned_by".into(), json!(alias));
        out.insert("endpoint".into(), json!("/v1/fetch"));
        out.insert("params".into(), json!(["url", "format", "max_characters"]));
        return Some(Value::Object(out));
    }
    None
}

/// `GET /v1beta/models`: the Gemini-format catalog. Bare `models/{id}` rows for
/// a `gemini` provider are not emitted — no `gemini` provider is registered.
pub fn gemini_models_list() -> Value {
    let mut models: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for (provider, provider_models) in registry().models_iter() {
        for model in provider_models {
            let name = format!("models/{provider}/{}", model.id);
            if !seen.insert(name.clone()) {
                continue;
            }
            let display_name = model.name.clone().unwrap_or_else(|| model.id.clone());
            models.push(json!({
                "name": name,
                "displayName": display_name,
                "description": format!("{provider} model: {display_name}"),
                "supportedGenerationMethods": ["generateContent"],
                "inputTokenLimit": 128000,
                "outputTokenLimit": 8192,
            }));
        }
    }
    json!({ "models": models })
}

/// A character-count estimate of the request's input size.
pub fn estimate_anthropic_input_tokens(body: &Value) -> i64 {
    fn count_value_chars(value: &Value) -> i64 {
        match value {
            Value::Null => 0,
            Value::String(s) => s.chars().count() as i64,
            Value::Number(n) => n.to_string().chars().count() as i64,
            Value::Bool(b) => b.to_string().chars().count() as i64,
            Value::Array(items) => items.iter().map(count_value_chars).sum(),
            Value::Object(map) => map
                .iter()
                .map(|(k, v)| k.chars().count() as i64 + count_value_chars(v))
                .sum(),
        }
    }

    fn count_content_block_chars(block: &Value) -> i64 {
        match block {
            Value::Null => 0,
            Value::String(s) => s.chars().count() as i64,
            Value::Object(map) => match map.get("type").and_then(Value::as_str) {
                Some("text") => count_value_chars(map.get("text").unwrap_or(&Value::Null)),
                Some("tool_use") => {
                    count_value_chars(map.get("name").unwrap_or(&Value::Null))
                        + count_value_chars(map.get("input").unwrap_or(&Value::Null))
                }
                Some("tool_result") => {
                    count_value_chars(map.get("content").unwrap_or(&Value::Null))
                }
                Some("thinking") => count_value_chars(map.get("thinking").unwrap_or(&Value::Null)),
                _ => count_value_chars(block),
            },
            _ => count_value_chars(block),
        }
    }

    fn count_message_chars(message: &Value) -> i64 {
        let Some(map) = message.as_object() else {
            return 0;
        };
        match map.get("content") {
            Some(Value::String(s)) => s.chars().count() as i64,
            Some(Value::Array(blocks)) => blocks.iter().map(count_content_block_chars).sum(),
            Some(other) => count_value_chars(other),
            None => 0,
        }
    }

    let mut total_chars = count_value_chars(body.get("system").unwrap_or(&Value::Null))
        + count_value_chars(body.get("tools").unwrap_or(&Value::Null));
    if let Some(messages) = body.get("messages").and_then(Value::as_array) {
        for msg in messages {
            total_chars += count_message_chars(msg);
        }
    }
    // Ceiling division by 4, integer-only.
    (total_chars + 3) / 4
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_map_matches_the_expected_table() {
        let model = |v: Value| -> Model { serde_json::from_value(v).unwrap() };
        assert_eq!(model_kind(&model(json!({"id": "x"}))), "llm");
        assert_eq!(
            model_kind(&model(json!({"id": "x", "type": "embedding"}))),
            "embedding"
        );
        assert_eq!(
            model_kind(&model(json!({"id": "x", "type": "imageToText"}))),
            "imageToText"
        );
        // No kind mapping for `systemone`, so it falls through to llm.
        assert_eq!(
            model_kind(&model(json!({"id": "x", "type": "systemone"}))),
            "llm"
        );
    }

    #[test]
    fn unknown_model_ids_infer_a_kind() {
        assert_eq!(
            infer_kind_from_unknown_model_id("text-embedding-3"),
            "embedding"
        );
        assert_eq!(infer_kind_from_unknown_model_id("gpt-4o-mini-tts"), "tts");
        assert_eq!(infer_kind_from_unknown_model_id("dall-e-3"), "image");
        assert_eq!(infer_kind_from_unknown_model_id("gpt-4o"), "llm");
    }

    #[test]
    fn count_tokens_matches_the_expected_estimator() {
        // system "abcd" (4) + one user message "abcd" (4) = 8 chars / 4 = 2.
        let body = json!({"system": "abcd", "messages": [{"role": "user", "content": "abcd"}]});
        assert_eq!(estimate_anthropic_input_tokens(&body), 2);

        // Object keys count: {"a":"bb"} is 1 + 2 = 3 chars.
        let body = json!({"messages": [{"role": "user", "content": {"a": "bb"}}]});
        assert_eq!(estimate_anthropic_input_tokens(&body), 1);

        // tool_use counts name + input.
        let body = json!({"messages": [{"role": "user", "content": [
            {"type": "tool_use", "name": "abcd", "input": {"x": "abcd"}}
        ]}]});
        // name 4 + input key 1 + value 4 = 9 chars → ceil(9/4) = 3.
        assert_eq!(estimate_anthropic_input_tokens(&body), 3);
    }

    #[test]
    fn kind_slug_map_covers_the_kept_kinds() {
        assert_eq!(kind_slug_map("embedding"), Some(&["embedding"][..]));
        assert_eq!(kind_slug_map("web"), Some(&["webSearch", "webFetch"][..]));
        assert_eq!(kind_slug_map("image"), Some(&["image"][..]));
        assert_eq!(kind_slug_map("nope"), None);
    }

    /// A scratch database, removed with its folder when the test ends.
    struct Scratch(Db, std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            self.0.close();
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }

    fn scratch(name: &str, connection: Value) -> (Scratch, Value) {
        let dir = std::env::temp_dir().join(format!("nrr-models-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Db::open(dir.join("data.sqlite"), 2).unwrap();
        db.with_conn(router_db::migrations::ensure_schema).unwrap();
        let row = db
            .write(|tx| router_db::repos::connections::create_provider_connection(tx, &connection))
            .unwrap();
        (Scratch(db, dir), row)
    }

    fn find<'a>(models: &'a [Value], id: &str) -> Option<&'a Value> {
        models.iter().find(|m| m["id"] == id)
    }

    #[tokio::test]
    async fn a_saved_list_replaces_the_committed_one_with_its_own_limits() {
        let account = json!({
            "provider": "deepseek", "authType": "apikey", "name": "one", "apiKey": "k",
        });
        let (scratch, connection) = scratch("saved", account);
        let committed = build_models_list(&scratch.0, &["llm"], false).await;
        assert!(find(&committed, "ds/brand-new").is_none());

        let catalog = json!({ "provider": "deepseek", "syncedAt": 1, "models": [{
            "id": "brand-new", "name": "Brand New", "contextLength": 123_456,
            "maxOutputTokens": 789, "isVL": true, "isReasoning": false,
        }, { "id": "brand-new-embed", "name": "E", "kind": "embedding" }] });
        scratch
            .0
            .write(|tx| {
                router_db::repos::provider_catalogs::save_provider_catalog(
                    tx,
                    &connection,
                    &catalog,
                )
            })
            .unwrap();
        let live = build_models_list(&scratch.0, &["llm"], false).await;
        let model = find(&live, "ds/brand-new").expect("listed from the saved catalog");
        assert_eq!(model["context_length"], json!(123_456.0));
        assert_eq!(model["max_completion_tokens"], json!(789.0));
        assert_eq!(model["capabilities"]["contextWindow"], 123_456);
        assert_eq!(model["capabilities"]["vision"], true);
        assert!(find(&live, "ds/brand-new-embed").is_none());
        let of_deepseek = live.iter().filter(|m| m["owned_by"] == "ds").count();
        assert_eq!(of_deepseek, 1);
    }

    #[tokio::test]
    async fn a_disabled_provider_is_neither_listed_nor_asked() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let node = json!({
            "provider": "openai-compatible-chat-x", "authType": "apikey", "name": "node",
            "apiKey": "k", "providerSpecificData": { "prefix": "mynode", "baseUrl": base },
        });
        let (scratch, _) = scratch("wildcard", node);
        scratch
            .0
            .write(|tx| router_db::repos::aliases::disable_models(tx, "mynode", &["*".into()]))
            .unwrap();
        let models = build_models_list(&scratch.0, &["llm"], false).await;
        assert!(!models.iter().any(|m| m["owned_by"] == "mynode"));
        let asked = tokio::time::timeout(std::time::Duration::from_millis(50), listener.accept());
        assert!(asked.await.is_err(), "no request reached the node");
    }
}
