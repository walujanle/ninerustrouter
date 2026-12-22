//! Putting provider reasoning back into a conversation.
//!
//! Several providers sign or encrypt their reasoning and want it returned
//! unchanged on the next turn. Many clients drop it, and a combo can hand one
//! provider's opaque data to another, which rejects it. This module does both
//! halves: it removes reasoning the target did not issue, and restores what the
//! target did issue for this exact conversation.
//!
//! A restored turn must match on everything the client can see. History is
//! reduced to a chain of digests over the owner, the prompt, the tools and each
//! visible message, so an edited or reordered history finds nothing. Only
//! reasoning is stored, encrypted, in [`ThinkingStore`]; message text and tool
//! arguments never are.
//!
//! One submodule per wire format: [`chat`], [`claude`] and [`responses`].

pub mod chat;
pub mod claude;
pub mod responses;

use std::collections::HashMap;
use std::sync::Arc;

use futures::StreamExt;
use reqwest::header::CONTENT_TYPE;
use router_db::repos::thinking::{ThinkingChange, ThinkingStore};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::constants::DEFAULT_THINKING_CLAUDE_SIGNATURE;
use crate::credentials::Credentials;
use crate::executors::executor::{ByteStream, UpstreamBody, UpstreamResponse};
use crate::providers::registry::registry;
use crate::translator::concerns::primitives::js_truthy as truthy;
use crate::translator::formats;
use crate::translator::schema::{claude_block, responses_item, role};
use crate::utils::stream_helpers::parse_sse_line;

/// The largest single frame, signature or stored turn.
const MAX_FRAME: usize = 2 * 1024 * 1024;
const MAX_STREAM: usize = 4 * MAX_FRAME;
/// Codex returns its whole reasoning history as one blob.
const MAX_NATIVE: usize = 32 * 1024 * 1024;
/// Items, blocks or tool calls in one turn.
const MAX_ITEMS: usize = 256;

/// Every Codex blob starts with this Fernet header.
const CODEX_PREFIX: &str = "gAAAA";
const ISSUER: &str = "thinking-issuer";

/// Message fields that carry opaque reasoning, in every spelling clients send.
const PRIVATE_FIELDS: [&str; 11] = [
    "reasoning_signature",
    "reasoning_opaque",
    "encrypted_content",
    "thoughtSignature",
    "thought_signature",
    "signature",
    "reasoning_encrypted_content",
    "redactedContent",
    "reasoningOpaque",
    "reasoningEncryptedContent",
    "redactedData",
];

// ─── policy ───────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Adapter {
    Chat,
    Responses,
    Claude,
}

/// A provider's `thinkingReplay` settings, resolved for one endpoint and model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReplayPolicy {
    pub adapter: Option<Adapter>,
    /// The provider accepts its reasoning back on another account.
    shared: bool,
    pub retry: bool,
    pub codex: bool,
    pub in_executor: bool,
    /// Reasoning is plain text here: nothing is signed.
    pub text_only: bool,
    preserve_details: bool,
}

/// Endpoint settings win over the provider's.
pub fn replay_policy(provider: Option<&str>, format: &str, model: &str) -> ReplayPolicy {
    let transport = provider.and_then(|id| registry().transport(id));
    let endpoint = transport.and_then(|t| {
        t.transports
            .iter()
            .find(|e| e.format.as_deref() == Some(format))
    });
    let setting = |key: &str| {
        [endpoint, transport]
            .into_iter()
            .flatten()
            .find_map(|t| t.extra.get("thinkingReplay")?.get(key))
    };
    let flag = |key: &str| setting(key).and_then(Value::as_bool).unwrap_or(false);
    let is = |key: &str, value: &str| setting(key).and_then(Value::as_str) == Some(value);
    let model = model.rsplit('/').next().unwrap_or(model).to_lowercase();
    ReplayPolicy {
        adapter: match format {
            formats::OPENAI => Some(Adapter::Chat),
            formats::OPENAI_RESPONSES => Some(Adapter::Responses),
            formats::CLAUDE => Some(Adapter::Claude),
            _ => None,
        },
        shared: is("scope", "session"),
        retry: is("recovery", "retry"),
        codex: is("protocol", "codex"),
        in_executor: flag("captureInExecutor"),
        text_only: flag("textOnly")
            || setting("textOnlyModels")
                .and_then(Value::as_str)
                .is_some_and(|prefix| model.starts_with(prefix)),
        preserve_details: flag("preserveDetails"),
    }
}

// ─── scope ────────────────────────────────────────────────────────────────

/// Whose reasoning this request may use and what it may store.
#[derive(Clone)]
pub struct ReasoningScope {
    store: Option<Arc<ThinkingStore>>,
    provider: String,
    connection_id: Option<String>,
    source_format: String,
    format: String,
    owner: String,
    pub policy: ReplayPolicy,
    /// This turn can be stored: it belongs to a named conversation.
    pub capture: bool,
    pub track_issuer: bool,
    /// Stored turns may be put back.
    replay: bool,
    /// Reasoning already in the request may be kept.
    allow_history: bool,
    /// A Chat or Claude request on its way to a Responses provider.
    translated: bool,
    /// The client speaks the Responses API itself.
    pub native: bool,
    /// Digest of the history sent, once a prepare step has walked it.
    prefix: Option<String>,
}

pub struct ScopeInput<'a> {
    pub store: Option<Arc<ThinkingStore>>,
    pub provider: &'a str,
    pub model: &'a str,
    pub connection_id: Option<&'a str>,
    pub credentials: &'a Credentials,
    pub headers: &'a HashMap<String, String>,
    pub body: &'a Value,
    pub api_key: Option<&'a str>,
    pub source_format: &'a str,
    pub target_format: &'a str,
    /// An earlier account of the same provider already failed this request.
    pub account_changed: bool,
}

impl ReasoningScope {
    /// Only a conversation the client names qualifies for replay. An
    /// account-wide or guessed session would mix unrelated conversations.
    pub fn new(input: ScopeInput<'_>) -> Self {
        let ScopeInput {
            store,
            provider,
            model,
            credentials,
            headers,
            body,
            ..
        } = input;
        let session = crate::session_manager::conversation_session_id(headers, body);
        let connection = input.connection_id.filter(|id| !id.is_empty());
        let account = &credentials.provider_specific_data;
        let workspace = ["workspaceId", "chatgptAccountId", "accountId"]
            .iter()
            .find_map(|key| account.get(*key)?.as_str().filter(|s| !s.is_empty()));
        let policy = replay_policy(Some(provider), input.target_format, model);
        let native = body["input"].is_array();
        let shared = policy.shared && session.is_some() && policy.adapter.is_some();
        let client = json!([
            input.api_key,
            session,
            headers.get("x-claude-code-session-id"),
            headers.get("x-claude-code-agent-id"),
        ]);
        let conversation = match &session {
            Some(_) if shared => json!(digest(&client)),
            Some(_) => json!(digest(&json!([
                workspace,
                client,
                account.get("projectId")
            ]))),
            None => json!([workspace, input.api_key, body["prompt_cache_key"]]),
        };
        let owner = digest(&json!([
            provider,
            connection.filter(|_| !shared),
            model,
            conversation,
            input.target_format
        ]));
        let usable = store.is_some()
            && policy.adapter.is_some()
            && connection.is_some()
            && !model.is_empty()
            && !truthy(&body["_compact"]);
        let continues_elsewhere = [
            "previous_response_id",
            "previous_interaction_id",
            "conversation",
        ]
        .iter()
        .any(|key| truthy(&body[*key]));
        let capture = usable
            && session.is_some()
            && !continues_elsewhere
            && body["n"].as_f64().is_none_or(|n| n <= 1.0);
        let allow_history = !input.account_changed || shared;
        Self {
            store,
            provider: provider.to_string(),
            connection_id: connection.map(str::to_string),
            source_format: input.source_format.to_string(),
            format: input.target_format.to_string(),
            owner,
            capture,
            track_issuer: usable && policy.adapter == Some(Adapter::Responses),
            replay: capture && allow_history,
            allow_history,
            translated: policy.adapter == Some(Adapter::Responses)
                && !native
                && [formats::CLAUDE, formats::OPENAI].contains(&input.source_format),
            native,
            prefix: None,
            policy,
        }
    }

    /// The same scope with nothing from the past, for the one retry after a
    /// provider refused what was sent.
    pub fn without_history(&self) -> Self {
        Self {
            replay: false,
            allow_history: false,
            ..self.clone()
        }
    }

    /// Claude turns are bound to a conversation only when they can be stored.
    pub fn claude_binding(&self) -> Option<&Self> {
        (self.policy.adapter == Some(Adapter::Claude) && self.capture).then_some(self)
    }

    fn read(&self, kind: &str, id: &Value) -> Option<Value> {
        self.store.as_ref()?.read(kind, id)
    }

    fn write(&self, changes: &[ThinkingChange]) -> bool {
        self.store.as_ref().is_some_and(|s| s.write(changes))
    }

    /// `None` when this value was never seen, otherwise whether it was issued
    /// for this scope.
    pub fn issued_here(&self, value: &str) -> Option<bool> {
        let record = self.read(ISSUER, &json!(digest_text(value)))?;
        let owner = record["owner"].as_str().or(record.as_str());
        Some(!truthy(&record["rejected"]) && owner == Some(self.owner.as_str()))
    }

    /// Records claiming `values` for this scope, or `None` when one of them
    /// already belongs to another.
    fn issuer_changes(&self, values: &[&str]) -> Option<Vec<ThinkingChange>> {
        let mut changes: Vec<ThinkingChange> = Vec::new();
        for value in values {
            if self.issued_here(value) == Some(false) {
                return None;
            }
            let id = json!(digest_text(value));
            if !changes.iter().any(|c| c.id == id) {
                changes.push(change(ISSUER, id, Some(json!(self.owner))));
            }
        }
        Some(changes)
    }

    /// The start of the history chain: everything ahead of the first message.
    fn history_seed(&self, body: &Value) -> String {
        digest(&json!([
            self.owner,
            body["system"],
            body["systemInstruction"],
            body["instructions"],
            body["tools"],
            body["tool_choice"],
            body["response_format"],
            body["text"]["format"],
        ]))
    }
}

fn change(kind: &'static str, id: Value, value: Option<Value>) -> ThinkingChange {
    ThinkingChange { kind, id, value }
}

fn digest(value: &Value) -> String {
    digest_text(&value.to_string())
}

fn digest_text(text: &str) -> String {
    hex::encode(Sha256::digest(text))
}

/// Opaque data worth keeping: the public placeholder is not anyone's.
fn is_signature(value: &str) -> bool {
    is_signature_within(value, MAX_FRAME)
}

fn is_signature_within(value: &str, limit: usize) -> bool {
    value.len() <= limit && !value.trim().is_empty() && value != DEFAULT_THINKING_CLAUDE_SIGNATURE
}

fn signature<'a>(owner: &'a Value, key: &str) -> Option<&'a str> {
    owner[key].as_str().filter(|value| is_signature(value))
}

fn block_type(block: &Value) -> &str {
    block["type"].as_str().unwrap_or_default()
}

/// Where a Claude thinking block keeps its opaque value.
fn claude_signature_key(block: &Value) -> Option<&'static str> {
    match block_type(block) {
        claude_block::THINKING => Some("signature"),
        claude_block::REDACTED_THINKING => Some("data"),
        _ => None,
    }
}

fn is_claude_thinking(block: &Value) -> bool {
    claude_signature_key(block).is_some()
}

fn claude_signature(block: &Value) -> Option<&str> {
    block[claude_signature_key(block)?]
        .as_str()
        .filter(|s| !s.is_empty())
}

fn is_thought(block: &Value) -> bool {
    is_claude_thinking(block) || block_type(block) == responses_item::REASONING
}

/// JSON tool arguments compare by value, so spacing does not change a digest.
fn parsed_arguments(arguments: &Value) -> Value {
    match arguments.as_str() {
        Some(text) => serde_json::from_str(text).unwrap_or_else(|_| arguments.clone()),
        None => arguments.clone(),
    }
}

// ─── removing foreign reasoning ───────────────────────────────────────────

fn remove_private_fields(fields: &mut Map<String, Value>) {
    for key in PRIVATE_FIELDS {
        fields.shift_remove(key);
    }
}

/// Drop every opaque Chat extension from a message. They mean nothing after a
/// translation, and strict Chat providers reject the unknown fields.
pub fn clean_chat_message(message: &mut Value) {
    let Some(fields) = message.as_object_mut() else {
        return;
    };
    remove_private_fields(fields);
    if let Some(reasoning) = fields.get_mut("reasoning").and_then(Value::as_object_mut) {
        remove_private_fields(reasoning);
    }
    if fields
        .get(chat::DETAILS)
        .and_then(Value::as_array)
        .is_some_and(|details| details.iter().any(chat::is_signed_detail))
    {
        fields.shift_remove(chat::DETAILS);
    }
    fields.shift_remove(chat::BLOCKS);
    if let Some(calls) = fields.get_mut("tool_calls").and_then(Value::as_array_mut) {
        for call in calls {
            chat::set_tool_metadata(call, None);
            strip_signed_id(call, "id");
        }
    }
    strip_signed_id(message, "tool_call_id");
}

/// Remove a signature some gateways append to a tool call id.
fn strip_signed_id(owner: &mut Value, key: &str) {
    if let Some((id, _)) = owner[key]
        .as_str()
        .and_then(|id| id.split_once(chat::ID_DELIMITER))
    {
        owner[key] = json!(id);
    }
}

/// Remove reasoning the target cannot use before a translator can turn it into
/// visible text.
pub fn isolate_thinking_blocks(body: &mut Value, scope: &ReasoningScope) {
    let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) else {
        return;
    };
    messages.retain_mut(|message| {
        let assistant = message["role"] == role::ASSISTANT;
        let details = message
            .get(chat::DETAILS)
            .filter(|_| assistant && chat::keeps_details(message, scope))
            .cloned();
        clean_chat_message(message);
        if let Some(details) = details {
            message[chat::DETAILS] = details;
        }
        if !assistant || !(message["content"].is_array() || message["content"].is_object()) {
            return true;
        }
        let parts = match message["content"].take() {
            Value::Array(parts) => parts,
            part => vec![part],
        };
        let before = parts.len();
        let mut dropped = false;
        let mut kept: Vec<Value> = parts
            .into_iter()
            .filter(|part| {
                let keep = keeps_block(part, scope);
                dropped |= !keep && is_claude_thinking(part);
                keep
            })
            .collect();
        // Claude refuses a turn with some of its thinking blocks missing.
        if dropped && scope.format == formats::CLAUDE {
            kept.retain(|part| !is_claude_thinking(part));
        }
        let has_calls = message["tool_calls"]
            .as_array()
            .is_some_and(|c| !c.is_empty());
        let keep = !kept.is_empty() || before == 0 || has_calls;
        message["content"] = Value::Array(kept);
        keep
    });
}

fn keeps_block(part: &Value, scope: &ReasoningScope) -> bool {
    if !is_thought(part) {
        return true;
    }
    if block_type(part) == responses_item::REASONING || scope.format == formats::OPENAI_RESPONSES {
        return false;
    }
    let Some(value) = claude_signature(part) else {
        return block_type(part) == claude_block::THINKING
            && !truthy(&part["encrypted_content"])
            && !truthy(&part["thoughtSignature"]);
    };
    scope.format == formats::CLAUDE
        && scope.source_format == formats::CLAUDE
        && scope.allow_history
        && !scope.policy.text_only
        && is_signature(value)
        && !value.starts_with(CODEX_PREFIX)
        && scope.issued_here(value) != Some(false)
}

// ─── observing the answer ─────────────────────────────────────────────────

/// Storage work to run once a turn is complete.
type Store = Box<dyn FnOnce() + Send>;

enum Step {
    More,
    /// The turn cannot be stored.
    Stop,
    Done(Store),
}

trait Observer: Send + 'static {
    /// `json` marks a complete non-streaming body.
    fn event(&mut self, event: Value, json: bool, kind: &str) -> Step;
}

/// Reads a copy of the answer's events. Anything unexpected ends the reading,
/// never the answer.
struct Tap<O> {
    observer: Option<O>,
    json: bool,
    pending: Vec<u8>,
    event_name: String,
    size: usize,
}

impl<O: Observer> Tap<O> {
    fn feed(&mut self, chunk: &[u8]) -> Option<Store> {
        self.observer.as_ref()?;
        self.pending.extend_from_slice(chunk);
        let mut store = None;
        if !self.json {
            let lines = memchr::memrchr(b'\n', &self.pending).map_or(0, |end| end + 1);
            let complete: Vec<u8> = self.pending.drain(..lines).collect();
            store = self.lines(&complete);
        }
        if self.pending.len() > MAX_FRAME {
            self.stop();
        }
        store
    }

    fn finish(&mut self) -> Option<Store> {
        let rest = std::mem::take(&mut self.pending);
        if !self.json {
            return self.lines(&rest);
        }
        let body = serde_json::from_slice(&rest).ok()?;
        self.event(body, "")
    }

    fn lines(&mut self, complete: &[u8]) -> Option<Store> {
        for line in complete.split(|b| *b == b'\n') {
            self.observer.as_ref()?;
            self.size += line.len();
            let line = std::str::from_utf8(line).ok();
            let Some(line) = line.filter(|l| l.len() <= MAX_FRAME && self.size <= MAX_STREAM)
            else {
                self.stop();
                return None;
            };
            if let Some(name) = line.strip_prefix("event:") {
                self.event_name = name.trim().to_string();
            }
            if !line.starts_with("data:") {
                continue;
            }
            let name = std::mem::take(&mut self.event_name);
            let Some(event) = parse_sse_line(line, None).filter(|_| name != "error") else {
                self.stop();
                return None;
            };
            if let Some(store) = self.event(event, &name) {
                return Some(store);
            }
        }
        None
    }

    fn event(&mut self, event: Value, name: &str) -> Option<Store> {
        let kind = event["type"].as_str().unwrap_or(name).to_string();
        let step = if truthy(&event["error"]) || truthy(&event["done"]) || kind == "error" {
            Step::Stop
        } else {
            self.observer.as_mut()?.event(event, self.json, &kind)
        };
        match step {
            Step::More => None,
            Step::Stop => {
                self.stop();
                None
            }
            Step::Done(store) => {
                self.stop();
                Some(store)
            }
        }
    }

    fn stop(&mut self) {
        self.observer = None;
        self.pending = Vec::new();
    }
}

/// Watch a successful answer without changing a byte of it.
///
/// A finished turn is stored before its last chunk is passed on: a client may
/// send the next turn the moment it sees that chunk.
fn observe<O: Observer>(mut response: UpstreamResponse, observer: O) -> UpstreamResponse {
    let kind = response
        .headers
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let json = kind.contains("application/json");
    let readable = kind.is_empty() || json || kind.contains("text/event-stream");
    if !(200..300).contains(&response.status) || !readable {
        return response;
    }
    let mut tap = Tap {
        observer: Some(observer),
        json,
        pending: Vec::new(),
        event_name: String::new(),
        size: 0,
    };
    let mut body: ByteStream = match response.take_body() {
        UpstreamBody::Stream(inner) => Box::pin(
            inner
                .bytes_stream()
                .map(|chunk| chunk.map_err(std::io::Error::other)),
        ),
        UpstreamBody::Synthesized(inner) => inner,
        UpstreamBody::Buffered(bytes) => Box::pin(futures::stream::iter([Ok(bytes)])),
    };
    response.body = UpstreamBody::Synthesized(Box::pin(async_stream::stream! {
        while let Some(chunk) = body.next().await {
            let store = match &chunk {
                Ok(bytes) => tap.feed(bytes),
                Err(_) => {
                    tap.stop();
                    None
                }
            };
            run(store).await;
            yield chunk;
        }
        run(tap.finish()).await;
    }));
    response
}

async fn run(store: Option<Store>) {
    if let Some(store) = store {
        // A failed task means a missed turn, which the next request survives.
        let _ = tokio::task::spawn_blocking(store).await;
    }
}

#[cfg(test)]
mod tests;
