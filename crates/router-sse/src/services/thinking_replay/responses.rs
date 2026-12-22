//! Replay for the Responses API, including Codex.
//!
//! A Responses client returns the provider's `reasoning` items itself, so most
//! of the work is deciding which of them the target issued. A Chat or Claude
//! client cannot carry them, so those turns are stored and put back.

use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use super::{
    CODEX_PREFIX, ISSUER, MAX_ITEMS, MAX_NATIVE, Observer, PRIVATE_FIELDS, ReasoningScope, Step,
    block_type, change, digest, digest_text, is_signature, is_signature_within, is_thought,
    observe, parsed_arguments, truthy,
};
use crate::executors::executor::UpstreamResponse;
use crate::translator::schema::{responses_item, role};

const ANCHOR: &str = "responses-turn";
const REJECTED: &str = "responses-rejected";
const THOUGHT: &str = "thought_signature";

/// Item ids only another vendor's Responses API produces.
static FOREIGN_ITEM: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:tco_|rs_[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$)").expect("static")
});

fn is_call(item: &Value) -> bool {
    [
        responses_item::FUNCTION_CALL,
        responses_item::CUSTOM_TOOL_CALL,
    ]
    .contains(&block_type(item))
}

fn is_call_output(item: &Value) -> bool {
    [
        responses_item::FUNCTION_CALL_OUTPUT,
        responses_item::CUSTOM_TOOL_CALL_OUTPUT,
    ]
    .contains(&block_type(item))
}

fn is_reasoning(item: &Value) -> bool {
    block_type(item) == responses_item::REASONING
}

fn can_carry_thought(item: &Value) -> bool {
    is_call(item) || block_type(item) == "mcp_approval_request"
}

/// The provider's opaque value on an item.
fn opaque(item: &Value) -> Option<&str> {
    let value = if is_reasoning(item) {
        item["encrypted_content"]
            .as_str()
            .filter(|v| !v.is_empty())
            .or(item["signature"].as_str())
    } else if can_carry_thought(item) {
        item[THOUGHT].as_str()
    } else {
        None
    };
    value.filter(|v| !v.is_empty())
}

/// A blob nobody recorded may still be Codex's own. This checks its shape: a
/// version byte, a timestamp, an IV, whole cipher blocks and a MAC.
fn looks_like_codex(value: &str) -> bool {
    let body = value.trim_end_matches('=');
    let padding = value.len() - body.len();
    let url_safe = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    if !value.starts_with(CODEX_PREFIX)
        || padding > 2
        || !body.bytes().all(url_safe)
        || body.len() % 4 == 1
        || (padding > 0 && !value.len().is_multiple_of(4))
    {
        return false;
    }
    let cipher = (body.len() * 3 / 4).saturating_sub(1 + 8 + 16 + 32);
    cipher > 0 && cipher.is_multiple_of(16)
}

fn rejection_id(scope: &ReasoningScope, value_digest: &str) -> Value {
    json!([scope.owner, scope.connection_id, value_digest])
}

/// Whether the target will accept this value back.
fn can_keep(value: &str, scope: &ReasoningScope, item_id: Option<&str>) -> bool {
    let codex = scope.policy.codex;
    let limit = if scope.native && codex {
        MAX_NATIVE
    } else {
        super::MAX_FRAME
    };
    if !scope.allow_history || !(scope.native || scope.replay) || !is_signature_within(value, limit)
    {
        return false;
    }
    if codex
        && scope.capture
        && scope
            .read(REJECTED, &rejection_id(scope, &digest_text(value)))
            .is_some()
    {
        return false;
    }
    if let Some(known) = scope.issued_here(value) {
        return known;
    }
    if !scope.native || item_id.is_some_and(|id| FOREIGN_ITEM.is_match(id)) {
        return false;
    }
    if codex {
        looks_like_codex(value)
    } else {
        !value.starts_with(CODEX_PREFIX)
    }
}

/// Digest of what survives a client round trip.
fn item_hash(item: &Value) -> Option<String> {
    if is_call(item) && item["call_id"].as_str().is_some_and(|id| !id.is_empty()) {
        let arguments = if item["arguments"].is_null() {
            &item["input"]
        } else {
            &item["arguments"]
        };
        let arguments = parsed_arguments(arguments);
        return Some(digest(&json!([
            item["type"],
            item["call_id"],
            item["name"],
            arguments
        ])));
    }
    if is_call_output(item) {
        return Some(digest(&json!([
            item["type"],
            item["call_id"],
            item["output"]
        ])));
    }
    if item["role"] != role::USER && item["role"] != role::ASSISTANT {
        return (!item.is_null()).then(|| digest(item));
    }
    let content = match &item["content"] {
        Value::String(text) if !text.is_empty() => json!(text),
        Value::Array(parts) if !parts.is_empty() => {
            let mut parts: Vec<Value> = parts
                .iter()
                .map(|part| {
                    if part["text"].is_string() {
                        &part["text"]
                    } else {
                        part
                    }
                })
                .cloned()
                .collect();
            if parts.len() == 1 {
                parts.remove(0)
            } else {
                Value::Array(parts)
            }
        }
        _ => return None,
    };
    Some(digest(&json!([item["role"], content])))
}

/// What goes back on the wire. Codex resolves nothing by id under
/// `store: false`, so an id would only be refused.
fn replay_item(item: &Value, scope: &ReasoningScope) -> Value {
    if !scope.policy.codex {
        return item.clone();
    }
    let summary = item["summary"].as_array().cloned().unwrap_or_default();
    json!({
        "type": item["type"],
        "encrypted_content": item["encrypted_content"],
        "summary": summary,
    })
}

/// A client's own reasoning item, reduced to what the target accepts.
fn own_reasoning(item: &Value, scope: &ReasoningScope) -> Option<Value> {
    let codex = scope.policy.codex;
    let encrypted = truthy(&item["encrypted_content"]);
    let value = opaque(item);
    let signature_ok = match item["signature"].as_str().filter(|s| !s.is_empty()) {
        Some(signature) if encrypted => can_keep(signature, scope, None),
        _ => true,
    };
    if let Some(value) = value
        && (!codex || encrypted)
        && signature_ok
        && can_keep(value, scope, item["id"].as_str())
    {
        return Some(replay_item(item, scope));
    }
    let foreign_field = ["reasoning_encrypted_content", "thoughtSignature", THOUGHT]
        .iter()
        .any(|key| truthy(&item[*key]));
    if !codex && value.is_none() && !foreign_field {
        return Some(item.clone());
    }
    let summary = item["summary"].as_array().filter(|s| !s.is_empty())?;
    Some(json!({ "type": item["type"], "summary": summary }))
}

/// Filter the reasoning in `body.input` and restore what a translated history
/// lost. Codex runs this inside its own request transform.
pub fn prepare(body: &mut Value, scope: &mut ReasoningScope) {
    let Some(input) = body["input"].as_array() else {
        return;
    };
    let mut outputs: HashSet<&str> = HashSet::new();
    let mut present: HashSet<String> = HashSet::new();
    if scope.translated && scope.replay {
        for item in input {
            if is_call_output(item) {
                outputs.extend(item["call_id"].as_str());
            }
            present.extend(opaque(item).map(str::to_string));
        }
    }
    let mut prefix = (scope.translated && scope.capture).then(|| scope.history_seed(body));
    let mut result: Vec<Value> = Vec::with_capacity(input.len());
    let mut has_reasoning = false;
    for item in input {
        if is_reasoning(item) {
            let kept = own_reasoning(item, scope);
            has_reasoning |= kept.as_ref().is_some_and(|k| opaque(k).is_some());
            result.extend(kept);
            continue;
        }
        if is_thought(item) {
            continue;
        }
        let mut clean = item.clone();
        if truthy(&item["role"]) || can_carry_thought(item) {
            if let Some(fields) = clean.as_object_mut() {
                for key in PRIVATE_FIELDS {
                    fields.shift_remove(key);
                }
            }
            if let Some(value) = opaque(item).filter(|v| can_keep(v, scope, None))
                && !scope.policy.codex
            {
                clean[THOUGHT] = json!(value);
            }
            if item["role"] == role::ASSISTANT
                && let Some(parts) = clean.get_mut("content").and_then(Value::as_array_mut)
            {
                let before = parts.len();
                parts.retain(|part| !is_thought(part));
                if parts.is_empty() && before > 0 {
                    continue;
                }
            }
        }
        if let Some(previous) = prefix.take()
            && let Some(marker) = item_hash(item)
        {
            let id = digest(&json!([previous, marker]));
            let complete = if is_call(item) {
                item["call_id"]
                    .as_str()
                    .is_some_and(|i| outputs.contains(i))
            } else {
                item["role"] == role::ASSISTANT
            };
            if complete && !has_reasoning && scope.replay {
                restore(&id, &mut clean, &mut result, &mut present, scope);
            }
            prefix = Some(id);
        }
        has_reasoning = false;
        result.push(clean);
    }
    body["input"] = Value::Array(result);
    scope.prefix = prefix;
}

/// Put the reasoning stored for one output item ahead of it.
fn restore(
    id: &str,
    clean: &mut Value,
    result: &mut Vec<Value>,
    present: &mut HashSet<String>,
    scope: &ReasoningScope,
) {
    let Some(saved) = scope.read(ANCHOR, &json!(id)) else {
        return;
    };
    let items = saved["items"].as_array().map_or(&[][..], Vec::as_slice);
    let usable = items.iter().all(|item| {
        opaque(item)
            .is_some_and(|v| !present.contains(v) && can_keep(v, scope, item["id"].as_str()))
    });
    if !usable {
        return;
    }
    // The stored item replaces the bare summary the translator produced.
    if !items.is_empty()
        && result
            .last()
            .is_some_and(|last| is_reasoning(last) && opaque(last).is_none())
    {
        result.pop();
    }
    for item in items {
        present.extend(opaque(item).map(str::to_string));
        result.push(replay_item(item, scope));
    }
    if is_call(clean)
        && !scope.policy.codex
        && let Some(signature) = saved["signature"].as_str().filter(|s| is_signature(s))
        && scope.issued_here(signature) == Some(true)
    {
        clean[THOUGHT] = json!(signature);
    }
}

/// Digests of the encrypted reasoning in a prepared request, kept so that a
/// refusal can be recorded after the body is gone.
pub fn sent_reasoning(body: &Value) -> Vec<String> {
    let items = body["input"].as_array().into_iter().flatten();
    items
        .filter(|item| is_reasoning(item))
        .filter_map(|item| item["encrypted_content"].as_str())
        .filter(|value| is_signature_within(value, MAX_NATIVE))
        .map(digest_text)
        .collect()
}

/// Remember that this account refused these blobs. Another account of the same
/// provider may still accept them.
pub fn reject(sent: &[String], scope: &ReasoningScope) {
    if !scope.capture {
        return;
    }
    let changes: Vec<_> = sent
        .iter()
        .map(|value| change(REJECTED, rejection_id(scope, value), Some(json!(true))))
        .collect();
    scope.write(&changes);
}

fn remember(scope: &ReasoningScope, items: BTreeMap<usize, Value>) {
    let mut prefix = scope.prefix.clone();
    let mut changes = Vec::new();
    let mut pending: Vec<Value> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for item in items.into_values() {
        let value = opaque(&item).map(str::to_string);
        if let Some(value) = &value {
            if !is_signature(value)
                || scope.issued_here(value) == Some(false)
                || !seen.insert(value.clone())
            {
                return;
            }
            let owner = json!({ "owner": scope.owner, "provider": scope.provider });
            changes.push(change(ISSUER, json!(digest_text(value)), Some(owner)));
        }
        if is_reasoning(&item) {
            if value.is_some() {
                pending.push(item);
            }
            continue;
        }
        let Some(previous) = &prefix else {
            continue;
        };
        if !is_call(&item) && item["role"] != role::ASSISTANT {
            continue;
        }
        let Some(marker) = item_hash(&item) else {
            return;
        };
        let id = digest(&json!([previous, marker]));
        let signature = value.filter(|_| is_call(&item));
        if !pending.is_empty() || signature.is_some() {
            let turn = json!({ "items": std::mem::take(&mut pending), "signature": signature });
            changes.push(change(ANCHOR, json!(id), Some(turn)));
        } else if scope.read(ANCHOR, &json!(id)).is_some() {
            changes.push(change(ANCHOR, json!(id), None));
        }
        prefix = Some(id);
    }
    scope.write(&changes);
}

/// Record who issued the reasoning in this answer, and the turn itself when the
/// client cannot carry it.
pub fn capture(response: UpstreamResponse, scope: &ReasoningScope) -> UpstreamResponse {
    if !scope.track_issuer {
        return response;
    }
    observe(
        response,
        ResponsesTurn {
            scope: scope.clone(),
            items: BTreeMap::new(),
        },
    )
}

struct ResponsesTurn {
    scope: ReasoningScope,
    items: BTreeMap<usize, Value>,
}

impl Observer for ResponsesTurn {
    fn event(&mut self, mut event: Value, json: bool, kind: &str) -> Step {
        match kind {
            "response.failed" | "response.incomplete" => return Step::Stop,
            "response.output_item.done" if truthy(&event["item"]) => {
                let index = match &event["output_index"] {
                    Value::Null => Some(self.items.len()),
                    index => index.as_u64().and_then(|i| usize::try_from(i).ok()),
                };
                let Some(index) = index.filter(|i| *i < MAX_ITEMS) else {
                    return Step::Stop;
                };
                self.items.insert(index, event["item"].take());
            }
            _ => {}
        }
        if !json && kind != "response.completed" && kind != "response.done" {
            return Step::More;
        }
        let result = if json { &event } else { &event["response"] };
        let status = result["status"].as_str().unwrap_or("completed");
        if !result.is_object() || truthy(&result["error"]) || status != "completed" {
            return Step::Stop;
        }
        let output = result["output"].as_array().map_or(&[][..], Vec::as_slice);
        if output.len() > MAX_ITEMS {
            return Step::Stop;
        }
        for (index, item) in output.iter().enumerate() {
            if opaque(item).is_some() || !self.items.contains_key(&index) {
                self.items.insert(index, item.clone());
            }
        }
        let scope = self.scope.clone();
        let items = std::mem::take(&mut self.items);
        Step::Done(Box::new(move || remember(&scope, items)))
    }
}
