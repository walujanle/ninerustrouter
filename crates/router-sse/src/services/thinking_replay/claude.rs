//! Replay for the Claude Messages API: whole `thinking` and
//! `redacted_thinking` blocks at the positions they were issued in.

use serde_json::{Value, json};

use super::{
    MAX_FRAME, MAX_ITEMS, Observer, ReasoningScope, Step, block_type, change, claude_signature,
    claude_signature_key, digest, is_claude_thinking, is_signature, observe,
};
use crate::executors::executor::UpstreamResponse;
use crate::translator::schema::{claude_block, claude_stop, role};

const TURN: &str = "claude-turn";

/// Extend the history chain by one message. Cache breakpoints move between
/// turns, so they do not count.
fn advance(prefix: &str, message_role: &Value, content: &Value) -> Option<String> {
    let text;
    let parts = match content {
        Value::String(s) => {
            text = [json!({ "type": claude_block::TEXT, "text": s })];
            &text[..]
        }
        Value::Array(parts) => parts,
        _ => return None,
    };
    if !parts.iter().all(Value::is_object) {
        return None;
    }
    let visible: Vec<Value> = parts
        .iter()
        .filter(|block| !is_claude_thinking(block))
        .map(|block| match block_type(block) {
            claude_block::TOOL_USE => {
                json!([block["type"], block["id"], block["name"], block["input"]])
            }
            claude_block::TEXT => json!([block["type"], block["text"]]),
            _ => {
                let mut block = block.clone();
                if let Some(fields) = block.as_object_mut() {
                    fields.shift_remove("cache_control");
                }
                block
            }
        })
        .collect();
    Some(digest(&json!([prefix, message_role, visible])))
}

/// A turn is named by its history and its complete, ordered tool call ids.
fn turn_id(scope: &ReasoningScope, prefix: &str, content: &[Value]) -> Option<Value> {
    let mut ids: Vec<&str> = Vec::new();
    for block in content {
        if block_type(block) != claude_block::TOOL_USE {
            continue;
        }
        let id = block["id"].as_str().filter(|id| !id.is_empty())?;
        if ids.contains(&id) {
            return None;
        }
        ids.push(id);
    }
    Some(json!([scope.owner, prefix, ids]))
}

/// All thinking blocks with their positions, or `None`. A turn that ends on
/// thinking was cut short and is not worth keeping.
fn collect_blocks(content: &[Value], text_only: bool) -> Option<Vec<Value>> {
    let mut blocks: Vec<Value> = Vec::new();
    let mut skipped = 0;
    let mut last = 0;
    for (index, part) in content.iter().enumerate() {
        let Some(key) = claude_signature_key(part) else {
            continue;
        };
        let thinking = part["thinking"].as_str().unwrap_or_default();
        let block = if text_only {
            if thinking.trim().is_empty() {
                skipped += 1;
                continue;
            }
            json!({ "type": part["type"], "thinking": thinking })
        } else {
            let value = claude_signature(part).filter(|v| is_signature(v))?;
            if block_type(part) == claude_block::THINKING {
                json!({ "type": part["type"], "thinking": thinking, key: value })
            } else {
                json!({ "type": part["type"], key: value })
            }
        };
        last = index - skipped;
        blocks.push(json!({ "index": last, "block": block }));
    }
    let complete = !blocks.is_empty() && last + 1 != content.len() - skipped;
    (complete && json!(blocks).to_string().len() <= MAX_FRAME).then_some(blocks)
}

fn remember(scope: &ReasoningScope, content: Value) {
    let (Some(prefix), Some(parts)) = (&scope.prefix, content.as_array()) else {
        return;
    };
    if parts.len() > MAX_ITEMS {
        return;
    }
    let text_only = scope.policy.text_only;
    let signatures: Vec<&str> = parts
        .iter()
        .filter(|_| !text_only)
        .filter_map(claude_signature)
        .filter(|value| is_signature(value))
        .collect();
    let Some(mut changes) = scope.issuer_changes(&signatures) else {
        return;
    };
    let id = advance(prefix, &json!(role::ASSISTANT), &content)
        .and_then(|prefix| turn_id(scope, &prefix, parts));
    if let Some(id) = id {
        match collect_blocks(parts, text_only) {
            // `tools` keeps the row readable by 9router on a shared database.
            Some(blocks) => {
                let tools: Vec<usize> = (0..parts.len())
                    .filter(|i| block_type(&parts[*i]) == claude_block::TOOL_USE)
                    .collect();
                let turn = json!({ "blocks": blocks, "tools": tools });
                changes.push(change(TURN, id, Some(turn)));
            }
            None if scope.read(TURN, &id).is_some() => changes.push(change(TURN, id, None)),
            None => {}
        }
    }
    scope.write(&changes);
}

/// Walk the outgoing history and put back the thinking blocks a client lost.
pub fn prepare(body: &mut Value, scope: &mut ReasoningScope) {
    if scope.claude_binding().is_none() || !body["messages"].is_array() {
        return;
    }
    let mut prefix = Some(scope.history_seed(body));
    let text_only = scope.policy.text_only;
    let active = scope.replay
        && body["thinking"]["type"] != "disabled"
        && (!text_only || body["tools"].as_array().is_some_and(|t| !t.is_empty()));
    for message in body["messages"].as_array_mut().into_iter().flatten() {
        prefix = prefix.and_then(|p| advance(&p, &message["role"], &message["content"]));
        let Some(prefix) = &prefix else {
            break;
        };
        if active
            && message["role"] == role::ASSISTANT
            && let Some(content) = restored_content(scope, prefix, &message["content"])
        {
            message["content"] = Value::Array(content);
        }
    }
    scope.prefix = prefix;
}

fn restored_content(scope: &ReasoningScope, prefix: &str, content: &Value) -> Option<Vec<Value>> {
    let parts = match content {
        Value::Array(parts) => parts.clone(),
        text => vec![json!({ "type": claude_block::TEXT, "text": text })],
    };
    let saved = scope.read(TURN, &turn_id(scope, prefix, &parts)?)?;
    let saved: Vec<(usize, &Value)> = saved["blocks"]
        .as_array()?
        .iter()
        .map(|entry| Some((entry["index"].as_u64()? as usize, &entry["block"])))
        .collect::<Option<_>>()?;
    let has_text = |b: &Value| {
        b["thinking"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
    };
    if scope.policy.text_only && parts.iter().any(|b| is_claude_thinking(b) && has_text(b)) {
        return None;
    }
    // The client's own signed blocks must be some of the stored ones.
    let supplied = parts.iter().filter_map(claude_signature);
    for value in supplied {
        if !saved
            .iter()
            .any(|(_, block)| claude_signature(block) == Some(value))
        {
            return None;
        }
    }
    let mut content: Vec<Value> = parts
        .iter()
        .filter(|block| !is_claude_thinking(block))
        .cloned()
        .collect();
    for (index, block) in saved {
        let ours = scope.policy.text_only
            || claude_signature(block).is_some_and(|v| scope.issued_here(v) == Some(true));
        if index > content.len() || !ours {
            return None;
        }
        content.insert(index, block.clone());
    }
    (content != parts).then_some(content)
}

/// Store the turn once the provider finishes it.
pub fn capture(response: UpstreamResponse, scope: &ReasoningScope) -> UpstreamResponse {
    if scope.claude_binding().is_none() || scope.prefix.is_none() {
        return response;
    }
    observe(
        response,
        ClaudeTurn {
            scope: scope.clone(),
            blocks: Vec::new(),
            stop: None,
        },
    )
}

struct ClaudeTurn {
    scope: ReasoningScope,
    /// Each block with the JSON text of its tool input so far.
    blocks: Vec<(Value, String)>,
    stop: Option<String>,
}

impl ClaudeTurn {
    fn block(&mut self, event: &Value) -> Option<()> {
        let index = usize::try_from(event["index"].as_u64()?).ok()?;
        if event["type"] == "content_block_start" {
            // Blocks are numbered in order, so a gap means a lost event.
            let block = &event["content_block"];
            if index != self.blocks.len() || index >= MAX_ITEMS || !block.is_object() {
                return None;
            }
            self.blocks.push((block.clone(), String::new()));
            return Some(());
        }
        let (block, partial) = self.blocks.get_mut(index)?;
        let delta = &event["delta"];
        let key = match block_type(delta) {
            "thinking_delta" => "thinking",
            "signature_delta" => "signature",
            "text_delta" => "text",
            "input_json_delta" => {
                partial.push_str(delta["partial_json"].as_str()?);
                return Some(());
            }
            _ => return delta.is_object().then_some(()),
        };
        let text = delta[key].as_str()?;
        match &mut block[key] {
            Value::String(current) => current.push_str(text),
            slot => *slot = json!(text),
        }
        Some(())
    }

    fn content(&mut self) -> Option<Value> {
        std::mem::take(&mut self.blocks)
            .into_iter()
            .map(|(mut block, partial)| {
                if !partial.is_empty() {
                    block["input"] = serde_json::from_str(&partial).ok()?;
                }
                Some(block)
            })
            .collect::<Option<Vec<Value>>>()
            .map(Value::Array)
    }
}

impl Observer for ClaudeTurn {
    fn event(&mut self, mut event: Value, json: bool, kind: &str) -> Step {
        match kind {
            "content_block_start" | "content_block_delta" => {
                return match self.block(&event) {
                    Some(()) => Step::More,
                    None => Step::Stop,
                };
            }
            "message_delta" => {
                self.stop = event["delta"]["stop_reason"].as_str().map(str::to_string);
            }
            _ => {}
        }
        if !json && kind != "message_stop" {
            return Step::More;
        }
        let stop = event["stop_reason"].as_str().or(self.stop.as_deref());
        let finished = stop.is_none_or(|reason| {
            [
                claude_stop::END_TURN,
                claude_stop::TOOL_USE,
                claude_stop::STOP_SEQUENCE,
            ]
            .contains(&reason)
        });
        let content = if json {
            event.get_mut("content").map(Value::take)
        } else {
            self.content()
        };
        match content {
            Some(content) if finished => {
                let scope = self.scope.clone();
                Step::Done(Box::new(move || remember(&scope, content)))
            }
            _ => Step::Stop,
        }
    }
}
