//! Replay for Chat Completions: signatures beside the message, on its tool
//! calls or inside `reasoning_details`, and plain `reasoning_content` for
//! providers that need the text itself.

use std::collections::HashMap;

use serde_json::{Map, Value, json};

use super::{
    MAX_FRAME, MAX_ITEMS, Observer, ReasoningScope, ReplayPolicy, Step, block_type, change,
    claude_signature, digest, is_claude_thinking, is_signature, observe, parsed_arguments,
    signature, truthy,
};
use crate::executors::executor::UpstreamResponse;
use crate::translator::formats;
use crate::translator::schema::{claude_block, openai_block, openai_finish, role};

const TURN: &str = "signed-turn";
pub(super) const DETAILS: &str = "reasoning_details";
pub(super) const BLOCKS: &str = "thinking_blocks";
const REASONING: &str = "reasoning_content";
const THOUGHT: &str = "thought_signature";
pub(super) const ID_DELIMITER: &str = "__thought__";

/// Signature fields on the message. The last two are only valid together with
/// the reasoning text they sign.
const FIELDS: [&str; 3] = [
    "reasoning_signature",
    "reasoning_opaque",
    "encrypted_content",
];
/// Where a tool call can carry a signature, as `(outer, inner)` objects.
const TOOL_PATHS: [(&str, Option<&str>); 3] = [
    ("extra_content", Some("google")),
    ("provider_specific_fields", None),
    ("function", None),
];
const DETAIL_TEXT_FIELDS: [&str; 4] = ["text", "signature", "data", "summary"];

pub(super) fn is_signed_detail(detail: &Value) -> bool {
    block_type(detail) == "reasoning.encrypted" || !detail["signature"].is_null()
}

/// Whether the client's own details may go back to the provider untouched.
pub(super) fn keeps_details(message: &Value, scope: &ReasoningScope) -> bool {
    let Some(details) = message[DETAILS].as_array() else {
        return false;
    };
    scope.policy.preserve_details
        && scope.source_format == formats::OPENAI
        && scope.format == formats::OPENAI
        && scope.allow_history
        && details.iter().any(is_signed_detail)
        && detail_signatures(details).is_some_and(|values| {
            values
                .iter()
                .all(|value| scope.issued_here(value) != Some(false))
        })
}

/// Every signature in the list, or `None` when one is unusable.
fn detail_signatures(details: &[Value]) -> Option<Vec<&str>> {
    if details.len() > MAX_ITEMS || !details.iter().all(Value::is_object) {
        return None;
    }
    details
        .iter()
        .filter(|detail| is_signed_detail(detail))
        .map(|detail| {
            let key = match detail["type"].as_str() {
                Some("reasoning.encrypted") => "data",
                Some("reasoning.text") | None => "signature",
                Some(_) => return None,
            };
            signature(detail, key)
        })
        .collect()
}

fn tool_metadata(call: &Value) -> Map<String, Value> {
    let mut found = Map::new();
    for (outer, inner) in TOOL_PATHS {
        let holder = match inner {
            Some(inner) => &call[outer][inner],
            None => &call[outer],
        };
        if let Some(value) = signature(holder, THOUGHT) {
            found.insert(outer.to_string(), json!(value));
        }
    }
    found
}

/// Replace a tool call's signatures with `metadata`, or remove them.
pub(super) fn set_tool_metadata(call: &mut Value, metadata: Option<&Value>) {
    let Some(fields) = call.as_object_mut() else {
        return;
    };
    for (outer, inner) in TOOL_PATHS {
        let value = metadata.and_then(|m| m.get(outer));
        let holder = match (fields.get(outer), inner) {
            (Some(o), Some(inner)) => &o[inner],
            (Some(o), None) => o,
            (None, _) => &Value::Null,
        };
        if value.is_none() && holder[THOUGHT].is_null() {
            continue;
        }
        let entry = fields.entry(outer).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        let target = match inner {
            Some(inner) => &mut entry[inner],
            None => &mut *entry,
        };
        if !target.is_object() {
            *target = json!({});
        }
        if let Some(target) = target.as_object_mut() {
            match value {
                Some(value) => target.insert(THOUGHT.into(), value.clone()),
                None => target.shift_remove(THOUGHT),
            };
        }
        let empty = |v: &Value| v.as_object().is_some_and(Map::is_empty);
        if let Some(inner) = inner
            && empty(&entry[inner])
            && let Some(entry) = entry.as_object_mut()
        {
            entry.shift_remove(inner);
        }
        if empty(entry) {
            fields.shift_remove(outer);
        }
    }
}

/// What the client can see of a message, or `None` when it cannot be compared.
///
/// Tool calls are bound as one ordered group with their arguments. An id alone
/// is not enough: some clients reuse them.
fn marker(message: &Value) -> Option<Value> {
    if message["role"] != role::ASSISTANT {
        return Some(json!([
            message["role"],
            message["tool_call_id"],
            message["name"],
            message["content"]
        ]));
    }
    let calls = match &message["tool_calls"] {
        Value::Null => &[][..],
        Value::Array(calls) if calls.len() <= MAX_ITEMS => calls,
        _ => return None,
    };
    let mut visible: Vec<Value> = Vec::with_capacity(calls.len());
    for call in calls {
        let id = call["id"].as_str().filter(|id| !id.is_empty())?;
        let id = id.split(ID_DELIMITER).next().unwrap_or(id);
        let name = call["function"]["name"]
            .as_str()
            .filter(|n| !n.is_empty())?;
        if visible.iter().any(|seen| seen[0] == id) {
            return None;
        }
        let arguments = match &call["function"]["arguments"] {
            Value::Null => json!({}),
            other => parsed_arguments(other),
        };
        visible.push(json!([id, name, arguments]));
    }
    let text = match &message["content"] {
        Value::Array(parts) => {
            let is_text = |p: &&Value| block_type(p) == openai_block::TEXT;
            if parts.iter().any(|p| !is_text(&p) && !is_claude_thinking(p)) {
                return None;
            }
            let texts = parts.iter().filter(is_text);
            json!(texts.filter_map(|p| p["text"].as_str()).collect::<String>())
        }
        content if truthy(content) => content.clone(),
        _ => json!(""),
    };
    (truthy(&text) || !visible.is_empty()).then(|| json!([role::ASSISTANT, text, visible]))
}

struct Captured {
    signatures: Vec<String>,
    payload: Value,
}

/// The reasoning a message carries, without its text or tool arguments.
fn payload(message: &Value, policy: &ReplayPolicy) -> Option<Captured> {
    let reasoning = message[REASONING].as_str();
    if policy.text_only {
        let text = reasoning.filter(|text| !text.trim().is_empty())?;
        return Some(Captured {
            signatures: vec![],
            payload: json!({ "fields": { REASONING: text }, "calls": [], "blocks": [] }),
        });
    }
    let mut fields = Map::new();
    let mut signatures: Vec<String> = Vec::new();
    for key in FIELDS {
        if let Some(value) = signature(message, key) {
            fields.insert(key.into(), json!(value));
            signatures.push(value.to_string());
        }
    }
    if let Some(details) = message[DETAILS].as_array().filter(|d| !d.is_empty())
        && (policy.preserve_details || details.iter().any(is_signed_detail))
    {
        signatures.extend(detail_signatures(details)?.into_iter().map(str::to_string));
        fields.insert(DETAILS.into(), message[DETAILS].clone());
    }
    if let Some(blocks) = message[BLOCKS].as_array().filter(|b| !b.is_empty()) {
        for block in blocks {
            let value = claude_signature(block).filter(|v| is_signature(v))?;
            signatures.push(value.to_string());
        }
        fields.insert(BLOCKS.into(), message[BLOCKS].clone());
    }
    let mut calls: Vec<Value> = Vec::new();
    for call in message["tool_calls"].as_array().into_iter().flatten() {
        let mut found = tool_metadata(call);
        if let Some((_, value)) = call["id"].as_str().and_then(|i| i.split_once(ID_DELIMITER))
            && is_signature(value)
        {
            found.insert("suffix".into(), json!(value));
        }
        signatures.extend(found.values().filter_map(Value::as_str).map(str::to_string));
        calls.push(Value::Object(found));
    }
    let mut blocks: Vec<Value> = Vec::new();
    for (index, part) in message["content"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        if block_type(part) == claude_block::THINKING
            && part["thinking"].is_array()
            && let Some(value) = signature(part, "signature")
        {
            signatures.push(value.to_string());
            blocks.push(json!({ "index": index, "block": part }));
        }
    }
    if signatures.is_empty() && !fields.contains_key(DETAILS) {
        return None;
    }
    if let Some(text) = reasoning
        && FIELDS[1..].iter().any(|key| fields.contains_key(*key))
    {
        fields.insert(REASONING.into(), json!(text));
    }
    Some(Captured {
        signatures,
        payload: json!({ "fields": fields, "calls": calls, "blocks": blocks }),
    })
}

fn restore(message: &Value, saved: &Value, policy: &ReplayPolicy) -> Value {
    let has_text = |v: &Value| v.as_str().is_some_and(|t| !t.trim().is_empty());
    if policy.text_only && has_text(&message[REASONING]) {
        return message.clone();
    }
    let mut result = message.clone();
    for (key, value) in saved["fields"].as_object().into_iter().flatten() {
        let own_details =
            key == DETAILS && message[DETAILS].as_array().is_some_and(|d| !d.is_empty());
        if !(policy.preserve_details && own_details) {
            result[key] = value.clone();
        }
    }
    let calls = result.get_mut("tool_calls").and_then(Value::as_array_mut);
    for (call, metadata) in calls
        .into_iter()
        .flatten()
        .zip(saved["calls"].as_array().into_iter().flatten())
    {
        set_tool_metadata(call, Some(metadata));
        if let (Some(id), Some(suffix)) = (call["id"].as_str(), metadata["suffix"].as_str()) {
            call["id"] = json!(format!("{id}{ID_DELIMITER}{suffix}"));
        }
    }
    let blocks = saved["blocks"].as_array().filter(|b| !b.is_empty());
    if let Some(blocks) = blocks {
        let mut content = match &message["content"] {
            Value::Array(parts) => parts.clone(),
            text => vec![json!({ "type": openai_block::TEXT, "text": text })],
        };
        for entry in blocks {
            let index = entry["index"].as_u64().unwrap_or(u64::MAX) as usize;
            if index > content.len() {
                return message.clone();
            }
            content.insert(index, entry["block"].clone());
        }
        result["content"] = Value::Array(content);
    }
    result
}

/// Walk the outgoing history and put stored reasoning back on the turns that
/// match. Runs after every other change to the body, so what is matched is what
/// is sent.
pub fn prepare(body: &mut Value, scope: &mut ReasoningScope) {
    if !scope.capture || !body["messages"].is_array() {
        return;
    }
    let mut prefix = Some(scope.history_seed(body));
    // Reasoning text only matters to a turn that may still call tools.
    let wanted = !scope.policy.text_only
        || (body["tools"].as_array().is_some_and(|t| !t.is_empty())
            && body["thinking"]["type"] != "disabled");
    let mut signed_ids: HashMap<String, String> = HashMap::new();
    for message in body["messages"].as_array_mut().into_iter().flatten() {
        let Some(previous) = prefix.take() else {
            break;
        };
        let Some(visible) = marker(message) else {
            break;
        };
        let id = digest(&json!([previous, visible]));
        if message["role"] == role::TOOL {
            let call = message["tool_call_id"].as_str();
            if let Some(signed) = call.and_then(|id| signed_ids.remove(id)) {
                message["tool_call_id"] = json!(signed);
            }
        } else if message["role"] == role::ASSISTANT
            && scope.replay
            && wanted
            && let Some(saved) = scope.read(TURN, &json!(id))
        {
            let restored = restore(message, &saved, &scope.policy);
            let ids = |m: &Value| -> Vec<String> {
                let calls = m["tool_calls"].as_array().into_iter().flatten();
                calls
                    .map(|c| c["id"].as_str().unwrap_or_default().to_string())
                    .collect()
            };
            signed_ids.extend(
                ids(message)
                    .into_iter()
                    .zip(ids(&restored))
                    .filter(|(old, new)| old != new),
            );
            *message = restored;
        }
        prefix = Some(id);
    }
    scope.prefix = prefix;
}

fn remember(scope: &ReasoningScope, message: &Value) {
    let (Some(prefix), Some(visible)) = (&scope.prefix, marker(message)) else {
        return;
    };
    let id = json!(digest(&json!([prefix, visible])));
    let Some(captured) = payload(message, &scope.policy) else {
        if scope.read(TURN, &id).is_some() {
            scope.write(&[change(TURN, id, None)]);
        }
        return;
    };
    if captured.signatures.len() > MAX_ITEMS || captured.payload.to_string().len() > MAX_FRAME {
        return;
    }
    let signatures: Vec<&str> = captured.signatures.iter().map(String::as_str).collect();
    if let Some(mut changes) = scope.issuer_changes(&signatures) {
        changes.push(change(TURN, id, Some(captured.payload)));
        scope.write(&changes);
    }
}

/// Store the turn once the provider finishes it.
pub fn capture(response: UpstreamResponse, scope: &ReasoningScope) -> UpstreamResponse {
    if !scope.capture || scope.prefix.is_none() {
        return response;
    }
    observe(
        response,
        ChatTurn {
            scope: scope.clone(),
            message: json!({ "role": role::ASSISTANT }),
        },
    )
}

struct ChatTurn {
    scope: ReasoningScope,
    message: Value,
}

impl Observer for ChatTurn {
    fn event(&mut self, event: Value, json: bool, _kind: &str) -> Step {
        let choices = event["choices"].as_array().map_or(&[][..], Vec::as_slice);
        let [choice] = choices else {
            return if choices.is_empty() {
                Step::More
            } else {
                Step::Stop
            };
        };
        if choice["index"].as_i64().unwrap_or(0) > 0
            || merge_delta(&mut self.message, &choice["delta"]).is_none()
        {
            return Step::Stop;
        }
        let finish = choice["finish_reason"].as_str().filter(|r| !r.is_empty());
        match finish {
            None if !json => return Step::More,
            None | Some(openai_finish::STOP | openai_finish::TOOL_CALLS) => {}
            Some(_) => return Step::Stop,
        }
        let mut message = self.message.take();
        for (key, value) in choice["message"].as_object().into_iter().flatten() {
            message[key] = value.clone();
        }
        message["role"] = json!(role::ASSISTANT);
        let scope = self.scope.clone();
        Step::Done(Box::new(move || remember(&scope, &message)))
    }
}

fn append(owner: &mut Value, key: &str, text: &str) {
    match &mut owner[key] {
        Value::String(current) => current.push_str(text),
        slot => *slot = json!(text),
    }
}

fn push(owner: &mut Value, key: &str, items: &[Value]) -> Option<()> {
    if owner[key].is_null() {
        owner[key] = json!([]);
    }
    let list = owner[key].as_array_mut()?;
    list.extend_from_slice(items);
    (list.len() <= MAX_ITEMS).then_some(())
}

/// Fold one delta into the message. `None` when the turn cannot be rebuilt.
fn merge_delta(message: &mut Value, delta: &Value) -> Option<()> {
    for key in [FIELDS[0], REASONING] {
        if let Some(text) = delta[key].as_str() {
            append(message, key, text);
        }
    }
    // These two arrive whole, sometimes more than once.
    for key in &FIELDS[1..] {
        let Some(value) = delta[*key].as_str().filter(|v| !v.is_empty()) else {
            continue;
        };
        if *key == "encrypted_content" && truthy(&message[*key]) && message[*key] != value {
            return None;
        }
        message[*key] = json!(value);
    }
    match &delta["content"] {
        Value::String(text) => append(message, "content", text),
        Value::Array(parts) => push(message, "content", parts)?,
        _ => {}
    }
    if let Some(details) = delta[DETAILS].as_array() {
        merge_details(message, details)?;
    }
    if let Some(blocks) = delta[BLOCKS].as_array() {
        push(message, BLOCKS, blocks)?;
    }
    for part in delta["tool_calls"].as_array().into_iter().flatten() {
        let index = match &part["index"] {
            Value::Null => 0,
            index => usize::try_from(index.as_u64()?).ok()?,
        };
        if index >= MAX_ITEMS {
            return None;
        }
        push(message, "tool_calls", &[])?;
        let calls = message["tool_calls"].as_array_mut()?;
        while calls.len() <= index {
            calls.push(json!({ "function": {} }));
        }
        let call = &mut calls[index];
        if truthy(&part["id"]) {
            call["id"] = part["id"].clone();
        }
        for field in ["name", "arguments"] {
            if let Some(text) = part["function"][field].as_str() {
                append(&mut call["function"], field, text);
            }
        }
        let mut metadata = tool_metadata(call);
        metadata.extend(tool_metadata(part));
        set_tool_metadata(call, Some(&Value::Object(metadata)));
    }
    Some(())
}

/// Details stream as fragments that share an index.
fn merge_details(message: &mut Value, incoming: &[Value]) -> Option<()> {
    push(message, DETAILS, &[])?;
    let details = message[DETAILS].as_array_mut()?;
    for part in incoming {
        let fields = part.as_object()?;
        let same = |detail: &Value, key: &str| {
            !truthy(&part[key]) || !truthy(&detail[key]) || detail[key] == part[key]
        };
        let known = details.iter_mut().find(|detail| {
            !part["index"].is_null()
                && detail["index"] == part["index"]
                && same(detail, "type")
                && same(detail, "id")
        });
        let Some(detail) = known else {
            if details.len() >= MAX_ITEMS {
                return None;
            }
            details.push(part.clone());
            continue;
        };
        for (key, value) in fields.iter().filter(|(_, value)| !value.is_null()) {
            match value.as_str() {
                Some(text) if DETAIL_TEXT_FIELDS.contains(&key.as_str()) => {
                    append(detail, key, text);
                }
                _ => detail[key] = value.clone(),
            }
        }
    }
    Some(())
}
