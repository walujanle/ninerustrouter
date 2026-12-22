//! Capacity-adapter pools.
//!
//! Each input modality (vision / pdf / audioInput / videoInput) can have a pool
//! of fallback models. A pool is only used when no configured route, nested
//! combos included, can take all the inputs a request carries — so an adapter
//! never overrides a combo that already covers the capability.
//!
//! The second half of the module trims history when the request falls through
//! to an adapter model with a smaller context window.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::catalog::catalog::{Capabilities, get_capabilities_for_model};
use crate::translator::schema::{claude_block, responses_item, role};

/// `CAPABILITY_KEYS`.
const CAPABILITY_KEYS: [&str; 4] = ["vision", "pdf", "audioInput", "videoInput"];

/// `DEFAULT_FALLBACK_MODEL`.
pub const DEFAULT_FALLBACK_MODEL: &str = "oc/mimo-v2.6-flash-free";

/// `CHARS_PER_TOKEN` — a rough estimate, deliberately not a tokenizer.
const CHARS_PER_TOKEN: f64 = 4.0;
/// `HEAD_KEEP`: turns kept verbatim after the system block, rounded up to a
/// whole tool exchange.
const HEAD_KEEP: usize = 6;

/// `upgradeLegacyModel(m)`.
fn upgrade_legacy_model(model: &str) -> String {
    if model == "oc/mimo-v2.5-free" {
        DEFAULT_FALLBACK_MODEL.to_string()
    } else {
        model.to_string()
    }
}

/// One normalized `capacityAdapter[cap]` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapEntry {
    pub enabled: bool,
    pub round_robin: bool,
    pub models: Vec<String>,
}

/// `normalizeCapEntry(entry)`: accepts the object form and the legacy array
/// form (`[{model, enabled}]`, treated as enabled with the `fallback` strategy).
fn normalize_cap_entry(entry: Option<&Value>) -> CapEntry {
    match entry {
        Some(Value::Array(items)) => CapEntry {
            enabled: true,
            round_robin: false,
            models: items
                .iter()
                .map(|e| {
                    let name = e
                        .get("model")
                        .and_then(Value::as_str)
                        .or_else(|| e.as_str())
                        .unwrap_or("");
                    upgrade_legacy_model(name)
                })
                .filter(|m| !m.is_empty())
                .collect(),
        },
        Some(Value::Object(obj)) => CapEntry {
            // `entry.enabled !== false`: absent means enabled.
            enabled: obj.get("enabled").and_then(Value::as_bool) != Some(false),
            round_robin: obj
                .get("roundRobin")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            models: obj
                .get("models")
                .and_then(Value::as_array)
                .map(|models| {
                    models
                        .iter()
                        .filter_map(Value::as_str)
                        .map(upgrade_legacy_model)
                        .collect()
                })
                .unwrap_or_default(),
        },
        _ => CapEntry {
            enabled: false,
            round_robin: false,
            models: Vec::new(),
        },
    }
}

/// `getCapacityAdapterConfig(cap, settings)`: an enabled pool with no models
/// falls back to `DEFAULT_FALLBACK_MODEL`, so the toggle is never a no-op.
pub fn get_capacity_adapter_config(cap: &str, settings: &Value) -> CapEntry {
    let entry = normalize_cap_entry(settings.get("capacityAdapter").and_then(|c| c.get(cap)));
    if entry.enabled && entry.models.is_empty() {
        return CapEntry {
            models: vec![DEFAULT_FALLBACK_MODEL.to_string()],
            ..entry
        };
    }
    entry
}

/// `getCapacityAdapterModels(settings)`: enabled pools flattened in priority
/// order, deduped.
pub fn get_capacity_adapter_models(settings: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for cap in CAPABILITY_KEYS {
        let entry = get_capacity_adapter_config(cap, settings);
        if !entry.enabled {
            continue;
        }
        for m in entry.models {
            if seen.insert(m.clone()) {
                models.push(m);
            }
        }
    }
    models
}

/// `getCapacityAdapterStrategy(cap, settings)`.
pub fn get_capacity_adapter_strategy(cap: &str, settings: &Value) -> &'static str {
    let entry = get_capacity_adapter_config(cap, settings);
    if entry.enabled && entry.round_robin {
        "round-robin"
    } else {
        "fallback"
    }
}

/// `getActiveAdapterStrategy(requiredCapabilities, settings)`: the first hard
/// capability with a usable pool decides the strategy.
pub fn get_active_adapter_strategy(
    required_capabilities: &HashSet<String>,
    settings: &Value,
) -> &'static str {
    for cap in CAPABILITY_KEYS {
        if !required_capabilities.contains(cap) {
            continue;
        }
        let entry = get_capacity_adapter_config(cap, settings);
        if !entry.enabled || entry.models.is_empty() {
            continue;
        }
        return get_capacity_adapter_strategy(cap, settings);
    }
    "fallback"
}

/// How well a route fits the inputs a request carries. Orders best first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CapabilityTier {
    /// Every input modality and every soft feature.
    Full,
    /// Every input modality; a soft feature (web search) degrades.
    HardOnly,
    /// An input would be stripped from the request.
    Unsupported,
}

fn has_capability(caps: &Capabilities, name: &str) -> bool {
    match name {
        "vision" => caps.vision,
        "pdf" => caps.pdf,
        "audioInput" => caps.audio_input,
        "videoInput" => caps.video_input,
        "search" => caps.search,
        _ => false,
    }
}

/// `createCapabilityRanker(required, comboLookup, ancestors)`.
///
/// A nested combo ranks as its best reachable leaf. Leaves are scored one by
/// one: a member that sees images and another that hears audio do not add up to
/// a route for a request carrying both.
pub struct CapabilityRanker<'a> {
    required: &'a HashSet<String>,
    combos: &'a [Value],
    /// Combos already being expanded; a back edge to one leads nowhere.
    ancestors: &'a [String],
    leaf_capabilities: &'a dyn Fn(&str) -> Capabilities,
    tiers: HashMap<String, CapabilityTier>,
}

impl<'a> CapabilityRanker<'a> {
    pub fn new(
        required: &'a HashSet<String>,
        combos: &'a [Value],
        ancestors: &'a [String],
        leaf_capabilities: &'a dyn Fn(&str) -> Capabilities,
    ) -> Self {
        Self {
            required,
            combos,
            ancestors,
            leaf_capabilities,
            tiers: HashMap::new(),
        }
    }

    fn leaf_tier(&self, id: &str) -> CapabilityTier {
        let caps = (self.leaf_capabilities)(id);
        let missing = |cap: &&String| !has_capability(&caps, cap);
        match self
            .required
            .iter()
            .filter(missing)
            .fold((false, false), |(hard, soft), cap| {
                let is_hard = CAPABILITY_KEYS.contains(&cap.as_str());
                (hard || is_hard, soft || !is_hard)
            }) {
            (true, _) => CapabilityTier::Unsupported,
            (false, true) => CapabilityTier::HardOnly,
            (false, false) => CapabilityTier::Full,
        }
    }

    pub fn tier(&mut self, id: &str) -> CapabilityTier {
        if let Some(tier) = self.tiers.get(id) {
            return *tier;
        }
        let mut best = CapabilityTier::Unsupported;
        // A shared child is visited once, and only final ranks are cached: a
        // partial one from inside a cycle would be wrong for other callers.
        let mut pending = vec![id.to_string()];
        let mut seen: HashSet<String> = HashSet::from([id.to_string()]);
        let mut next = 0;
        while next < pending.len() {
            let member = pending[next].clone();
            next += 1;
            if member.is_empty() || self.ancestors.contains(&member) {
                continue;
            }
            let tier = match self.tiers.get(&member) {
                Some(tier) => *tier,
                None => {
                    if let Some(combo) = find_combo(self.combos, &member) {
                        for child in combo["models"].as_array().into_iter().flatten() {
                            if let Some(child) = child.as_str()
                                && seen.insert(child.to_string())
                            {
                                pending.push(child.to_string());
                            }
                        }
                        continue;
                    }
                    let tier = self.leaf_tier(&member);
                    self.tiers.insert(member, tier);
                    tier
                }
            };
            best = best.min(tier);
            if best == CapabilityTier::Full {
                break;
            }
        }
        self.tiers.insert(id.to_string(), best);
        best
    }
}

/// A combo by its bare name. `provider/model` strings never name one.
pub fn find_combo<'a>(combos: &'a [Value], name: &str) -> Option<&'a Value> {
    if name.contains('/') {
        return None;
    }
    combos
        .iter()
        .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
}

/// `augmentModelsWithCapacityAdapter(models, requiredCapabilities, settings)`.
///
/// Adapter models go **first** (priority); the originals follow as fallback.
/// Returns `models` untouched when the originals already cover the requirement,
/// or when no pool model does.
pub fn augment_models_with_capacity_adapter(
    models: &[String],
    settings: &Value,
    ranker: &mut CapabilityRanker<'_>,
) -> Vec<String> {
    let needs_input = CAPABILITY_KEYS
        .iter()
        .any(|cap| ranker.required.contains(*cap));
    let mut supports = |m: &String| ranker.tier(m) != CapabilityTier::Unsupported;
    if !needs_input || models.is_empty() || models.iter().any(&mut supports) {
        return models.to_vec();
    }
    let mut out: Vec<String> = get_capacity_adapter_models(settings)
        .into_iter()
        .filter(|m| !models.contains(m) && supports(m))
        .collect();
    out.extend(models.iter().cloned());
    out
}

/// `String.length` of a value: its text, its blocks, or its JSON.
fn value_length(value: Option<&Value>) -> usize {
    match value {
        Some(Value::String(s)) => js_len(s),
        Some(Value::Array(_)) => block_length(value),
        Some(object @ Value::Object(_)) => js_len(&object.to_string()),
        _ => 0,
    }
}

fn js_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn name_length(holder: &Value) -> usize {
    holder.get("name").and_then(Value::as_str).map_or(0, js_len)
}

/// `blockLength(content)`: string length, or the sum over blocks with a flat 50
/// for media.
fn block_length(content: Option<&Value>) -> usize {
    match content {
        Some(Value::String(s)) => js_len(s),
        Some(Value::Array(blocks)) => blocks
            .iter()
            .filter(|b| b.is_object())
            .map(|b| {
                if let Some(text) = b.get("text").and_then(Value::as_str) {
                    return js_len(text);
                }
                match b.get("type").and_then(Value::as_str) {
                    Some(claude_block::TOOL_USE) => {
                        return name_length(b) + value_length(b.get("input"));
                    }
                    Some(claude_block::TOOL_RESULT) => return value_length(b.get("content")),
                    _ => {}
                }
                if let Some(call) = b.get("functionCall") {
                    return name_length(call) + value_length(call.get("args"));
                }
                if let Some(result) = b.get("functionResponse") {
                    return name_length(result) + value_length(result.get("response"));
                }
                50
            })
            .sum(),
        _ => 0,
    }
}

fn str_field<'a>(item: &'a Value, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or("")
}

fn is_call_item(item: &Value) -> bool {
    matches!(
        str_field(item, "type"),
        responses_item::FUNCTION_CALL | responses_item::CUSTOM_TOOL_CALL
    )
}

fn is_output_item(item: &Value) -> bool {
    matches!(
        str_field(item, "type"),
        responses_item::FUNCTION_CALL_OUTPUT | responses_item::CUSTOM_TOOL_CALL_OUTPUT
    )
}

/// `a ?? b` over two keys.
fn either<'a>(item: &'a Value, a: &str, b: &str) -> Option<&'a Value> {
    item.get(a).filter(|v| !v.is_null()).or_else(|| item.get(b))
}

/// `itemLength(m)`: everything a turn puts in the window, tool traffic included.
fn item_length(item: &Value) -> usize {
    let mut len = block_length(either(item, "content", "parts"));
    for call in array(item, "tool_calls") {
        if let Some(function) = call.get("function") {
            len += name_length(function) + value_length(function.get("arguments"));
        }
    }
    if is_call_item(item) {
        len += name_length(item) + value_length(either(item, "arguments", "input"));
    }
    if is_output_item(item) {
        len += value_length(item.get("output"));
    }
    if str_field(item, "type") == responses_item::REASONING {
        len += block_length(item.get("summary"));
    }
    len
}

fn array<'a>(item: &'a Value, key: &str) -> &'a [Value] {
    item.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn is_assistant_item(item: &Value) -> bool {
    matches!(str_field(item, "role"), role::ASSISTANT | "model")
        || is_call_item(item)
        || str_field(item, "type") == responses_item::REASONING
}

fn blocks_of<'a>(item: &'a Value, type_: &'static str) -> impl Iterator<Item = &'a Value> {
    array(item, "content")
        .iter()
        .filter(move |b| str_field(b, "type") == type_)
}

/// Ids of the calls a turn makes, or `None` when it makes none. A call without
/// an id (Gemini) contributes nothing to the list.
fn tool_call_ids(item: &Value) -> Option<Vec<&str>> {
    let assistant = str_field(item, "role") == role::ASSISTANT;
    let mut calls: Vec<&str> = Vec::new();
    if is_call_item(item) {
        calls.push(str_field(item, "call_id"));
    }
    if assistant {
        calls.extend(array(item, "tool_calls").iter().map(|c| str_field(c, "id")));
        calls.extend(blocks_of(item, claude_block::TOOL_USE).map(|b| str_field(b, "id")));
    }
    if str_field(item, "role") == "model" {
        let parts = array(item, "parts").iter();
        calls.extend(
            parts
                .filter(|p| p.get("functionCall").is_some())
                .map(|_| ""),
        );
    }
    non_empty_ids(calls)
}

/// Ids of the results a turn carries, or `None` when it carries none.
fn tool_result_ids(item: &Value) -> Option<Vec<&str>> {
    let mut results: Vec<&str> = Vec::new();
    match str_field(item, "role") {
        role::TOOL | "function" => results.push(str_field(item, "tool_call_id")),
        role::USER => {
            let blocks = blocks_of(item, claude_block::TOOL_RESULT);
            results.extend(blocks.map(|b| str_field(b, "tool_use_id")));
            let parts = array(item, "parts").iter();
            results.extend(
                parts
                    .filter(|p| p.get("functionResponse").is_some())
                    .map(|_| ""),
            );
        }
        _ => {}
    }
    if is_output_item(item) {
        results.push(str_field(item, "call_id"));
    }
    non_empty_ids(results)
}

fn non_empty_ids(ids: Vec<&str>) -> Option<Vec<&str>> {
    (!ids.is_empty()).then(|| ids.into_iter().filter(|id| !id.is_empty()).collect())
}

/// Where the current turn starts: after the last assistant turn, or earlier
/// when that turn carries tool results, so the calls they answer stay with them.
fn tail_start(rest: &[Value]) -> usize {
    let mut start = rest
        .iter()
        .rposition(is_assistant_item)
        .map_or(0, |last| last + 1);
    let results: Vec<Vec<&str>> = rest[start..].iter().filter_map(tool_result_ids).collect();
    if results.is_empty() {
        return start;
    }

    let has_idless_result = results.iter().any(Vec::is_empty);
    let mut needed: HashSet<&str> = results.into_iter().flatten().collect();
    let mut satisfied: HashSet<&str> = HashSet::new();
    let mut absorbed_call = false;
    while start > 0 {
        let item = &rest[start - 1];
        let unresolved = !needed.is_empty() || (has_idless_result && !absorbed_call);
        if !unresolved && !is_assistant_item(item) {
            break;
        }
        start -= 1;
        if let Some(ids) = tool_call_ids(item) {
            absorbed_call = true;
            for id in ids {
                satisfied.insert(id);
                needed.remove(id);
            }
        }
        for id in tool_result_ids(item).into_iter().flatten() {
            if !satisfied.contains(id) {
                needed.insert(id);
            }
        }
    }
    start
}

/// Older turns in units that must be kept or dropped together: a run of
/// assistant turns that calls tools owns the results after it.
fn atomic_units(older: &[Value]) -> Vec<&[Value]> {
    let mut units = Vec::new();
    let mut start = 0;
    while start < older.len() {
        let mut end = start;
        while end < older.len() && is_assistant_item(&older[end]) {
            end += 1;
        }
        if older[start..end].iter().any(|m| tool_call_ids(m).is_some()) {
            while end < older.len() && tool_result_ids(&older[end]).is_some() {
                end += 1;
            }
        }
        end = end.max(start + 1);
        units.push(&older[start..end]);
        start = end;
    }
    units
}

/// `stripHistoryForContext(body, contextWindow)`: drop the middle of the
/// conversation to fit a smaller window. `None` leaves the body as it is.
///
/// Every system message stays, and so does the trailing user run carrying the
/// media the switch happened for. A tool call and its result never part: an
/// orphaned result is a 400 on strict upstreams.
pub fn strip_history_for_context(body: &Value, context_window: i64) -> Option<Value> {
    let key = ["messages", "input", "contents"]
        .into_iter()
        .find(|key| body.get(*key).is_some_and(Value::is_array))?;
    let (system, rest): (Vec<Value>, Vec<Value>) = array(body, key)
        .iter()
        .cloned()
        .partition(|m| matches!(str_field(m, "role"), role::SYSTEM | role::DEVELOPER));

    // 80% of the adapter model's window, leaving room for the response.
    let window = if context_window > 0 {
        context_window
    } else {
        200_000
    };
    let budget = (window as f64) * 0.8 * CHARS_PER_TOKEN;
    let length = |items: &[Value]| items.iter().map(item_length).sum::<usize>();
    let fixed =
        value_length(body.get("instructions")) + value_length(body.get("system")) + length(&system);
    if (fixed + length(&rest)) as f64 <= budget {
        return None;
    }

    let (older, tail) = rest.split_at(tail_start(&rest));
    let mut head: Vec<&[Value]> = Vec::new();
    let mut kept = 0;
    for unit in atomic_units(older) {
        if kept >= HEAD_KEEP {
            break;
        }
        kept += unit.len();
        head.push(unit);
    }

    // Head overflow: drop units from the end (closest to the middle) first.
    let mut total = fixed + length(tail) + head.iter().map(|u| length(u)).sum::<usize>();
    while total as f64 > budget
        && let Some(dropped) = head.pop()
    {
        total -= length(dropped);
    }
    let head = head.concat();
    if head.len() == older.len() {
        return None;
    }

    let mut out = body.clone();
    out[key] = Value::Array([system.as_slice(), &head, tail].concat());
    Some(out)
}

/// `withCapacityAdapterStripping(handleSingleModel, adapterModels)`: the body a
/// call to an adapter model receives, after history trimming. `None` means there
/// is nothing to trim, so the caller passes the body through untouched.
pub fn strip_for_adapter_model(
    body: &Value,
    model_str: &str,
    adapter_models: &HashSet<String>,
) -> Option<Value> {
    if !adapter_models.contains(model_str) {
        return None;
    }
    let slash = model_str.find('/');
    let (provider, model) = match slash {
        Some(0) | None => ("", model_str),
        Some(i) => (&model_str[..i], &model_str[i + 1..]),
    };
    let context_window =
        get_capabilities_for_model((!provider.is_empty()).then_some(provider), model)
            .context_window;
    strip_history_for_context(body, context_window)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn static_capabilities(target: &str) -> Capabilities {
        let (provider, model) = target
            .split_once('/')
            .map_or((None, target), |(p, m)| (Some(p), m));
        crate::catalog::get_capabilities_for_model(provider, model)
    }
    fn augment(models: &[String], required: &HashSet<String>, settings: &Value) -> Vec<String> {
        let mut ranker = CapabilityRanker::new(required, &[], &[], &static_capabilities);
        augment_models_with_capacity_adapter(models, settings, &mut ranker)
    }
    fn strip(body: &Value, window: i64) -> Value {
        strip_history_for_context(body, window).unwrap_or_else(|| body.clone())
    }
    use serde_json::json;

    fn settings_with(cap: &str, entry: Value) -> Value {
        json!({ "capacityAdapter": { cap: entry } })
    }

    #[test]
    fn an_enabled_pool_with_no_models_gets_the_default() {
        let settings = settings_with("vision", json!({"enabled": true, "models": []}));
        let cfg = get_capacity_adapter_config("vision", &settings);
        assert!(cfg.enabled);
        assert_eq!(cfg.models, vec![DEFAULT_FALLBACK_MODEL]);
    }

    #[test]
    fn a_missing_entry_is_disabled() {
        let cfg = get_capacity_adapter_config("vision", &json!({}));
        assert!(!cfg.enabled);
        assert!(cfg.models.is_empty());
    }

    #[test]
    fn the_legacy_array_form_is_enabled_with_the_fallback_strategy() {
        let settings = settings_with("vision", json!([{"model": "a/1"}, "b/2"]));
        let cfg = get_capacity_adapter_config("vision", &settings);
        assert!(cfg.enabled);
        assert!(!cfg.round_robin);
        assert_eq!(cfg.models, vec!["a/1", "b/2"]);
        assert_eq!(
            get_capacity_adapter_strategy("vision", &settings),
            "fallback"
        );
    }

    #[test]
    fn the_legacy_model_name_is_upgraded() {
        let settings = settings_with("vision", json!({"models": ["oc/mimo-v2.5-free"]}));
        let cfg = get_capacity_adapter_config("vision", &settings);
        assert_eq!(cfg.models, vec![DEFAULT_FALLBACK_MODEL]);
    }

    #[test]
    fn round_robin_strategy_needs_both_flags() {
        let rr = settings_with(
            "vision",
            json!({"enabled": true, "roundRobin": true, "models": ["a/1"]}),
        );
        assert_eq!(get_capacity_adapter_strategy("vision", &rr), "round-robin");

        let disabled = settings_with(
            "vision",
            json!({"enabled": false, "roundRobin": true, "models": ["a/1"]}),
        );
        assert_eq!(
            get_capacity_adapter_strategy("vision", &disabled),
            "fallback"
        );
    }

    #[test]
    fn enabled_pools_flatten_in_capability_order_and_dedupe() {
        let settings = json!({"capacityAdapter": {
            "vision": {"enabled": true, "models": ["v/1", "shared/1"]},
            "pdf": {"enabled": false, "models": ["p/1"]},
            "audioInput": {"enabled": true, "models": ["shared/1", "a/1"]},
            "videoInput": {"enabled": true, "models": []},
        }});
        assert_eq!(
            get_capacity_adapter_models(&settings),
            vec!["v/1", "shared/1", "a/1", DEFAULT_FALLBACK_MODEL]
        );
    }

    #[test]
    fn augment_leaves_models_alone_when_nothing_is_required() {
        let models = vec!["a/1".to_string()];
        let settings = settings_with("vision", json!({"enabled": true, "models": ["v/1"]}));
        assert_eq!(augment(&models, &HashSet::new(), &settings), models);
    }

    #[test]
    fn augment_does_nothing_when_the_original_list_already_covers_the_capability() {
        // `vision` on a model the capability table marks vision-capable.
        let capable = "openrouter/google/gemini-2.5-flash".to_string();
        let models = vec![capable.clone()];
        let required: HashSet<String> = ["vision".to_string()].into_iter().collect();
        let settings = settings_with("vision", json!({"enabled": true, "models": ["v/1"]}));
        assert_eq!(augment(&models, &required, &settings), models);
    }

    #[test]
    fn augment_prepends_the_pool_when_no_original_model_covers_it() {
        let incapable = "openrouter/deepseek/deepseek-chat".to_string();
        let models = vec![incapable.clone()];
        let required: HashSet<String> = ["vision".to_string()].into_iter().collect();
        // The pool model must itself satisfy the capability to be added.
        let capable_pool = "openrouter/google/gemini-2.5-flash";
        let settings = settings_with("vision", json!({"enabled": true, "models": [capable_pool]}));
        let out = augment(&models, &required, &settings);
        assert_eq!(out, vec![capable_pool.to_string(), incapable]);
    }

    #[test]
    fn augment_skips_a_pool_model_that_cannot_satisfy_the_capability() {
        let incapable = "openrouter/deepseek/deepseek-chat".to_string();
        let models = vec![incapable.clone()];
        let required: HashSet<String> = ["vision".to_string()].into_iter().collect();
        let settings = settings_with(
            "vision",
            json!({"enabled": true, "models": [incapable.clone()]}),
        );
        assert_eq!(augment(&models, &required, &settings), models);
    }

    #[test]
    fn stripping_is_a_no_op_for_a_non_adapter_model() {
        let body = json!({"messages": [{"role": "user", "content": "x"}]});
        assert!(strip_for_adapter_model(&body, "a/1", &HashSet::new()).is_none());
    }

    #[test]
    fn history_stripping_keeps_system_head_and_tail() {
        // Build a long middle so the budget forces a drop. Budget = 200000 * 0.8 * 4
        // chars, so each message needs to be large for the trim to bite.
        let filler = "x".repeat(400_000);
        let mut messages = vec![json!({"role": "system", "content": "sys"})];
        for i in 0..10 {
            messages.push(json!({"role": "user", "content": format!("{filler}{i}")}));
            messages.push(json!({"role": "assistant", "content": "ok"}));
        }
        messages.push(json!({"role": "user", "content": "current turn"}));
        let body = json!({ "messages": messages });

        let out = strip(&body, 200_000);
        let kept = out["messages"].as_array().unwrap();
        assert_eq!(kept[0]["role"], json!("system"));
        assert_eq!(kept.last().unwrap()["content"], json!("current turn"));
        assert!(
            kept.len() < 22,
            "the middle must be dropped: kept {}",
            kept.len()
        );
    }

    #[test]
    fn history_stripping_leaves_a_short_conversation_untouched() {
        let body = json!({"messages": [
            {"role": "system", "content": "sys"},
            {"role": "user", "content": "a"},
            {"role": "assistant", "content": "b"},
            {"role": "user", "content": "c"},
        ]});
        assert_eq!(strip(&body, 200_000), body);
    }

    #[test]
    fn history_stripping_handles_the_gemini_shape() {
        let filler = "x".repeat(400_000);
        let mut contents = vec![json!({"role": "user", "parts": [{"text": "first"}]})];
        for i in 0..10 {
            contents.push(json!({"role": "model", "parts": [{"text": format!("{filler}{i}")}]}));
            contents.push(json!({"role": "user", "parts": [{"text": format!("{filler}{i}")}]}));
        }
        contents.push(json!({"role": "user", "parts": [{"text": "current"}]}));
        let body = json!({ "contents": contents });

        let out = strip(&body, 100_000);
        let kept = out["contents"].as_array().unwrap();
        assert_eq!(kept.last().unwrap()["parts"][0]["text"], json!("current"));
        assert!(kept.len() < 22);
        // No `messages` key invented.
        assert!(out.get("messages").is_none());
    }

    #[test]
    fn history_stripping_returns_the_body_when_there_is_nothing_to_trim() {
        // No message array at all.
        assert_eq!(strip(&json!({}), 1000), json!({}));
        // Only system messages.
        let only_system = json!({"messages": [{"role": "system", "content": "s"}]});
        assert_eq!(strip(&only_system, 1000), only_system);
        // Only a tail (no assistant turn before it).
        let only_tail = json!({"messages": [{"role": "user", "content": "u"}]});
        assert_eq!(strip(&only_tail, 1000), only_tail);
    }

    #[test]
    fn block_length_counts_text_blocks_and_flat_rates_the_rest() {
        assert_eq!(block_length(Some(&json!("abcd"))), 4);
        assert_eq!(
            block_length(Some(&json!([{"text": "abc"}, {"type": "image_url"}]))),
            3 + 50
        );
        assert_eq!(block_length(Some(&json!(42))), 0);
        assert_eq!(block_length(None), 0);
    }

    fn tiers(models: &[&str], required: &[&str], combos: Value) -> Vec<CapabilityTier> {
        let required = required.iter().map(|c| c.to_string()).collect();
        let combos = combos.as_array().unwrap();
        let mut ranker = CapabilityRanker::new(&required, combos, &[], &static_capabilities);
        models.iter().map(|m| ranker.tier(m)).collect()
    }

    #[test]
    fn a_nested_combo_ranks_as_its_best_single_leaf() {
        use CapabilityTier::{Full, HardOnly, Unsupported};
        let combos = json!([
            {"name": "outer", "models": ["pool"]},
            {"name": "pool", "models": ["x/deepseek-chat", "x/gemini-4-hydrogen"]},
            {"name": "gemini-4-hydrogen", "models": ["x/deepseek-chat"]},
            {"name": "mixed", "models": ["gemini/gemini-2.5-flash", "anthropic/claude-sonnet-4.6"]},
            {"name": "a", "models": ["b"]}, {"name": "b", "models": ["a"]},
            {"name": "self", "models": ["self", "x/gemini-4-hydrogen"]},
        ]);
        for cap in CAPABILITY_KEYS {
            assert_eq!(tiers(&["outer"], &[cap], combos.clone()), [Full], "{cap}");
        }
        let models = ["gemini-4-hydrogen", "a", "b", "self"];
        assert_eq!(
            tiers(&models, &["audioInput"], combos.clone()),
            [Unsupported, Unsupported, Unsupported, Full],
            "the name of a combo says nothing, and a cycle has no leaf"
        );
        // One hears audio, the other reads PDFs; neither serves both.
        assert_eq!(
            tiers(&["mixed"], &["audioInput", "pdf"], combos.clone()),
            [Unsupported]
        );
        assert_eq!(tiers(&["x/unknown-model"], &["search"], combos), [HardOnly]);
    }

    #[test]
    fn shared_subtrees_are_ranked_once() {
        let mut combos = vec![json!({"name": "root", "models": ["x/deepseek-chat"]})];
        let mut root = "root".to_string();
        for i in 0..40 {
            combos.push(json!({"name": format!("l{i}"), "models": [root]}));
            combos.push(json!({"name": format!("r{i}"), "models": [root]}));
            root = format!("g{i}");
            combos.push(json!({"name": root, "models": [format!("l{i}"), format!("r{i}")]}));
        }
        let out = tiers(&[&root], &["audioInput"], Value::Array(combos));
        assert_eq!(out, [CapabilityTier::Unsupported]);
    }

    /// Every result kept has its call before it, and every call kept is answered.
    fn assert_paired(items: &[Value]) {
        let mut calls: HashSet<&str> = HashSet::new();
        let mut results: HashSet<&str> = HashSet::new();
        for item in items {
            for id in tool_result_ids(item).into_iter().flatten() {
                assert!(calls.contains(id), "orphaned result {id}");
                results.insert(id);
            }
            calls.extend(tool_call_ids(item).into_iter().flatten());
        }
        assert_eq!(calls, results);
    }

    fn chat_tool_history(pairs: usize) -> Vec<Value> {
        let mut messages = vec![
            json!({"role": "system", "content": "sys"}),
            json!({"role": "user", "content": "go"}),
        ];
        for i in 0..pairs {
            let id = format!("call_{i}");
            messages.push(json!({"role": "assistant", "content": null, "tool_calls": [
                {"id": id, "function": {"name": "exec", "arguments": "{}"}}]}));
            messages.push(json!({"role": "tool", "tool_call_id": id, "content": "x".repeat(400)}));
        }
        messages.push(json!({"role": "assistant", "content": null, "tool_calls": [
            {"id": "final", "function": {"name": "view_image", "arguments": "{}"}}]}));
        messages.push(json!({"role": "tool", "tool_call_id": "final", "content": "loaded"}));
        messages.push(json!({"role": "user", "content": [{"type": "image_url"}]}));
        messages
    }

    #[test]
    fn a_long_history_that_fits_is_not_trimmed() {
        let body = json!({"messages": chat_tool_history(31)});
        assert_eq!(strip_history_for_context(&body, 872_000), None);
    }

    #[test]
    fn chat_tool_exchanges_are_dropped_whole() {
        let body = json!({"messages": chat_tool_history(40)});
        let out = strip_history_for_context(&body, 2000).unwrap();
        let kept = out["messages"].as_array().unwrap();
        assert!(kept.len() < 40, "kept {}", kept.len());
        assert_paired(kept);
        assert_eq!(kept[kept.len() - 3]["tool_calls"][0]["id"], "final");
    }

    #[test]
    fn claude_tool_exchanges_are_dropped_whole() {
        let mut messages = vec![json!({"role": "user", "content": "start"})];
        for i in 0..20 {
            messages.push(json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": i.to_string(), "name": "b", "input": {"c": "a".repeat(300)}}]}));
            messages.push(json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": i.to_string(), "content": "b".repeat(300)}]}));
        }
        let body = json!({"system": "sys", "messages": messages});
        let out = strip_history_for_context(&body, 1200).unwrap();
        let kept = out["messages"].as_array().unwrap();
        assert!(kept.len() < messages.len());
        assert_paired(kept);
        assert_eq!(kept.last(), messages.last());
    }

    #[test]
    fn responses_calls_keep_their_reasoning_and_output() {
        let mut input = vec![json!({"type": "message", "role": "user", "content": "go"})];
        for i in 0..20 {
            input.push(json!({"type": "reasoning", "summary": [{"text": "z".repeat(200)}]}));
            input.push(
                json!({"type": "function_call", "call_id": i.to_string(), "name": "e",
                              "arguments": "{}"}),
            );
            input.push(
                json!({"type": "function_call_output", "call_id": i.to_string(),
                              "output": "y".repeat(300)}),
            );
        }
        let out = strip_history_for_context(&json!({"input": input}), 1200).unwrap();
        let kept = out["input"].as_array().unwrap();
        assert!(kept.len() < input.len());
        assert_paired(kept);
        let tail = &kept[kept.len() - 3..];
        assert_eq!(tail, &input[input.len() - 3..]);
    }

    #[test]
    fn gemini_calls_without_ids_stay_with_their_response() {
        let mut contents = vec![json!({"role": "user", "parts": [{"text": "start"}]})];
        for _ in 0..20 {
            contents.push(json!({"role": "model", "parts": [
                {"functionCall": {"name": "e", "args": {"p": "p".repeat(250)}}}]}));
            contents.push(json!({"role": "user", "parts": [
                {"functionResponse": {"name": "e", "response": {"o": "r".repeat(250)}}}]}));
        }
        let out = strip_history_for_context(&json!({"contents": contents}), 1200).unwrap();
        let kept = out["contents"].as_array().unwrap();
        assert!(kept.len() < contents.len());
        assert!(
            kept[kept.len() - 2]["parts"][0]
                .get("functionCall")
                .is_some()
        );
    }
}
