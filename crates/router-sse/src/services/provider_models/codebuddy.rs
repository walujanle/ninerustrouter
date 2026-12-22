//! CodeBuddy's product config: the model list and its real limits.
//!
//! `/v3/config` publishes every model's token limits, image and tool support and
//! accepted efforts. The committed table is a snapshot of it, so a synced copy
//! goes ahead of that table in the capability lookup.

use serde_json::{Map, Value, json};

use crate::catalog::set_live_codebuddy_caps;

pub(super) const PROVIDER: &str = "codebuddy-intl";
pub(super) const CONFIG_URL: &str = "https://www.codebuddy.ai/v3/config";

/// Listed by the config, refused by the chat endpoint as "service info not found".
const UNAVAILABLE: [&str; 3] = ["glm-5.0", "glm-4.7", "hy4-preview-x"];

/// Ids the gateway still accepts under a model's current name.
const LEGACY_ALIASES: [(&str, &str); 2] = [("hy4", "hy4std"), ("hy4-flash", "hy4flash")];

/// Working ids the config stopped listing. Someone may have them selected.
const LEGACY_MODELS: [(&str, &str); 13] = [
    ("glm-5.2", "GLM-5.2"),
    ("glm-5.1", "GLM-5.1"),
    ("glm-5.0-turbo", "GLM-5.0-Turbo"),
    ("glm-5v-turbo", "GLM-5v-Turbo"),
    ("minimax-m3", "MiniMax-M3"),
    ("minimax-m2.7", "MiniMax-M2.7"),
    ("kimi-k2.7", "Kimi-K2.7-Code"),
    ("kimi-k2.6", "Kimi-K2.6"),
    ("kimi-k2.5", "Kimi-K2.5"),
    ("hy3-preview", "Hy3 Preview"),
    ("deepseek-v4-pro", "DeepSeek-V4-Pro"),
    ("deepseek-v4.1-flash", "DeepSeek-V4.1-Flash"),
    ("deepseek-v3-2-volc", "DeepSeek-V3.2"),
];

/// This model publishes a 1M ceiling but serves 300k unless the request opts in,
/// which ours never does.
const KIMI_DEFAULT_WINDOW: (&str, i64) = ("kimi-k2.8-preview", 300_000);

fn positive(value: &Value) -> Option<i64> {
    value.as_i64().filter(|n| *n > 0)
}

/// Media entries carry no token limits, which is what tells them apart.
fn is_chat_model(raw: &Value) -> bool {
    raw["id"]
        .as_str()
        .is_some_and(|id| !id.is_empty() && id != "default" && !UNAVAILABLE.contains(&id))
        && raw["supportsToolCall"] == true
        && positive(&raw["maxInputTokens"]).is_some()
        && positive(&raw["maxOutputTokens"]).is_some()
}

fn strings(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .collect()
}

/// `{id, name, aliases, caps, thinkingLevels}`, the row 9router saves.
fn normalize(raw: &Value) -> Value {
    let id = raw["id"].as_str().unwrap_or_default();
    let reasoning = raw["supportsReasoning"] == true;
    let can_disable = !reasoning
        || raw["reasoning"]["canDisableThinking"]
            .as_bool()
            .unwrap_or(raw["onlyReasoning"] != true);
    let window = match KIMI_DEFAULT_WINDOW {
        (model, window) if model == id => Some(window),
        _ => positive(&raw["maxInputTokens"]),
    };
    let efforts = strings(&raw["reasoning"]["supportedEfforts"]);
    json!({
        "id": id,
        "name": raw["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(id),
        "aliases": strings(&raw["aliases"]),
        "caps": {
            "tools": raw["supportsToolCall"] != false,
            "vision": raw["supportsImages"] == true,
            "reasoning": reasoning,
            "thinkingFormat": reasoning.then_some("openai"),
            "thinkingCanDisable": can_disable,
            "contextWindow": window,
            "maxOutput": positive(&raw["maxOutputTokens"]),
        },
        "thinkingLevels": (reasoning && !efforts.is_empty()).then_some(efforts),
    })
}

/// The picker rows and the metadata to save. Both are empty when the reply has
/// no usable chat model, so a bad reply never replaces a good list.
pub(super) fn parse_config(payload: &Value) -> (Vec<Value>, Vec<Value>) {
    let data = payload.get("data").filter(|d| !d.is_null());
    let metadata: Vec<Value> = data.unwrap_or(payload)["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|raw| is_chat_model(raw))
        .map(normalize)
        .collect();
    if metadata.is_empty() {
        return (Vec::new(), metadata);
    }
    let mut models: Vec<Value> = metadata
        .iter()
        .map(|entry| json!({ "id": entry["id"], "name": entry["name"] }))
        .collect();
    for (id, name) in LEGACY_MODELS {
        if !metadata.iter().any(|entry| entry["id"] == id) {
            models.push(json!({ "id": id, "name": name }));
        }
    }
    (models, metadata)
}

/// Put a fetched or saved config ahead of the committed capability table.
pub(super) fn install(metadata: &[Value]) {
    let mut rows: Map<String, Value> = Map::new();
    for entry in metadata {
        let Some(id) = entry["id"].as_str() else {
            continue;
        };
        let mut caps = entry["caps"].clone();
        if let Some(caps) = caps.as_object_mut() {
            caps.insert("thinkingLevels".into(), entry["thinkingLevels"].clone());
        }
        for alias in strings(&entry["aliases"]) {
            rows.entry(alias).or_insert_with(|| caps.clone());
        }
        rows.insert(id.to_string(), caps);
    }
    for (alias, id) in LEGACY_ALIASES {
        if let Some(caps) = rows.get(id).cloned() {
            rows.entry(alias).or_insert(caps);
        }
    }
    set_live_codebuddy_caps(rows.into_iter());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{catalog::get_thinking_levels, get_capabilities_for_model};

    fn chat(id: &str) -> Value {
        json!({
            "id": id, "name": id.to_uppercase(), "supportsToolCall": true,
            "supportsImages": true, "supportsReasoning": true,
            "maxInputTokens": 123_000, "maxOutputTokens": 4_000,
            "reasoning": { "canDisableThinking": false, "supportedEfforts": ["low", "high"] },
            "aliases": [format!("{id}-alias")],
        })
    }

    #[test]
    fn only_usable_chat_models_are_listed() {
        let mut media = chat("seedream");
        media["maxInputTokens"] = Value::Null;
        let mut no_tools = chat("plain");
        no_tools["supportsToolCall"] = json!(false);
        let payload = json!({ "code": 0, "data": { "models": [
            chat("new-model"), media, no_tools, chat("default"), chat("glm-4.7"),
        ] } });
        let (models, metadata) = parse_config(&payload);
        assert_eq!(metadata.len(), 1);
        assert_eq!(models[0], json!({ "id": "new-model", "name": "NEW-MODEL" }));
        assert_eq!(models.len(), 1 + LEGACY_MODELS.len());

        // Nothing usable means nothing at all, not a list of legacy ids.
        let empty = parse_config(&json!({ "data": { "models": [chat("default")] } }));
        assert_eq!(empty, (Vec::new(), Vec::new()));
    }

    #[test]
    fn the_published_ceiling_is_not_always_the_window() {
        let (_, metadata) = parse_config(&json!({ "models": [chat("kimi-k2.8-preview")] }));
        assert_eq!(metadata[0]["caps"]["contextWindow"], 300_000);
        assert_eq!(metadata[0]["caps"]["maxOutput"], 4_000);
    }

    #[test]
    fn live_rows_go_ahead_of_the_committed_table() {
        let _generation = crate::catalog::catalog::GENERATION_TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        // Ids no other test reads: the overlay is process-wide.
        let (_, metadata) = parse_config(&json!({ "models": [chat("overlay-test")] }));
        let before = get_capabilities_for_model(Some(PROVIDER), "glm-5.3");
        install(&metadata);
        for model in ["overlay-test", "overlay-test-alias", "overlay-test(high)"] {
            let caps = get_capabilities_for_model(Some(PROVIDER), model);
            assert_eq!(caps.context_window, 123_000, "{model}");
            assert!(caps.vision && !caps.thinking_can_disable, "{model}");
        }
        assert_eq!(
            get_thinking_levels(Some("cbai"), "overlay-test").unwrap(),
            ["low", "high"]
        );
        // A model the config leaves out keeps the committed numbers.
        let after = get_capabilities_for_model(Some(PROVIDER), "glm-5.3");
        assert_eq!(after.context_window, before.context_window);
    }
}
