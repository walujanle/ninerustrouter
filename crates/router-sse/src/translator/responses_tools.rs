//! What a Responses client declared, for the response side.
//!
//! Chat Completions knows only flat function tools. A Responses request can also
//! declare *custom* tools (freeform input) and *namespaced* tools (Codex groups
//! its tools under `functions`, `multi_tool_use` and MCP server names). The
//! request translator flattens both and records here how to rebuild the call
//! item the client expects. None of it goes on the wire.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use crate::translator::concerns::primitives::{js_string_or_empty, js_truthy};
use crate::translator::schema::{openai_block, responses_item};

/// The namespace whose tools may be called by their bare name.
const DEFAULT_NAMESPACE: &str = "functions";
/// `ns_` + 28 + `_` + 24 stays inside the 64-character limit providers enforce.
const READABLE_NAME_LENGTH: usize = 28;
const DIGEST_LENGTH: usize = 24;

/// The declaration a flattened name stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolIdentity {
    pub namespace: String,
    pub name: String,
    /// `type: "custom"` rather than `"function"`.
    pub custom: bool,
}

/// Request-local lookups, keyed by the name sent upstream.
#[derive(Debug, Clone, Default)]
pub struct ResponsesTools {
    pub custom: HashSet<String>,
    /// Sent alias, plus every unambiguous spelling a provider may echo.
    pub namespaces: HashMap<String, ToolIdentity>,
}

impl ResponsesTools {
    pub fn is_custom(&self, name: &str) -> bool {
        match self.namespaces.get(name) {
            Some(identity) => identity.custom,
            None => !name.is_empty() && self.custom.contains(name),
        }
    }

    /// `responsesToolCall(callId, name, args, …)`: one finished (or just opened)
    /// call as a Responses output item.
    pub fn call_item(&self, call_id: &str, name: &str, arguments: Option<&Value>) -> Value {
        let identity = self.namespaces.get(name);
        let custom = self.is_custom(name);
        let (type_, prefix) = if custom {
            (responses_item::CUSTOM_TOOL_CALL, "ctc")
        } else {
            (responses_item::FUNCTION_CALL, "fc")
        };
        let mut item = Map::new();
        item.insert("type".into(), json!(type_));
        item.insert("id".into(), json!(format!("{prefix}_{call_id}")));
        item.insert("call_id".into(), json!(call_id));
        item.insert("name".into(), json!(identity.map_or(name, |i| &i.name)));
        if let Some(identity) = identity {
            item.insert("namespace".into(), json!(identity.namespace));
        }
        if custom {
            item.insert("input".into(), json!(custom_tool_input(arguments)));
        } else {
            item.insert("arguments".into(), json!(stringify(arguments)));
        }
        Value::Object(item)
    }
}

/// `typeof v === "string" ? v : JSON.stringify(v ?? {})`.
fn stringify(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => "{}".to_string(),
        Some(other) => other.to_string(),
    }
}

/// `extractCustomToolInput(value)`: unwrap the `{"input": "…"}` object Chat
/// carries a freeform program in, else the raw text.
pub fn custom_tool_input(value: Option<&Value>) -> String {
    let text = stringify(value);
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|parsed| parsed.get("input")?.as_str().map(str::to_string))
        .unwrap_or(text)
}

fn valid_name(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
}

/// `"custom"` → true, `"function"` → false, anything else is not callable.
fn callable_kind(value: &Value) -> Option<bool> {
    match value.get("type").and_then(Value::as_str) {
        Some("custom") => Some(true),
        Some("function") => Some(false),
        _ => None,
    }
}

/// Declared tools with every namespace group flattened.
#[derive(Debug, Default)]
pub struct PreparedTools {
    pub tools: Vec<Value>,
    pub namespaces: HashMap<String, ToolIdentity>,
    /// The Chat `tool_choice`, when the client forced one named tool.
    pub tool_choice: Option<Value>,
    aliases: HashMap<String, Option<String>>,
    names: HashMap<String, String>,
    reserved: HashSet<String>,
}

impl PreparedTools {
    /// `prepareTools(tools, choice)`. `None` rejects the request: one alias
    /// declared as two kinds of tool, or a forced choice naming no such tool.
    pub fn new(tools: &[Value], choice: Option<&Value>) -> Option<Self> {
        let is_group = |t: &Value| t.get("type").and_then(Value::as_str) == Some("namespace");
        let mut prepared = Self {
            reserved: tools
                .iter()
                .filter(|t| !is_group(t))
                .filter_map(|t| {
                    let nested = t.pointer("/function/name").filter(|v| js_truthy(v));
                    valid_name(nested.or_else(|| t.get("name"))).map(str::to_string)
                })
                .collect(),
            ..Self::default()
        };

        for group in tools {
            if !is_group(group) {
                prepared.tools.push(group.clone());
                continue;
            }
            let (Some(namespace), Some(children)) = (
                valid_name(group.get("name")),
                group.get("tools").and_then(Value::as_array),
            ) else {
                continue;
            };
            for tool in children {
                let (Some(custom), Some(name)) =
                    (callable_kind(tool), valid_name(tool.get("name")))
                else {
                    continue;
                };
                let alias = prepared.flatten_name(Some(namespace), name);
                if let Some(previous) = prepared.namespaces.get(&alias) {
                    if previous.custom != custom {
                        return None;
                    }
                    continue;
                }
                prepared.namespaces.insert(
                    alias.clone(),
                    ToolIdentity {
                        namespace: namespace.to_string(),
                        name: name.to_string(),
                        custom,
                    },
                );
                prepared.remember(format!("{namespace}.{name}"), Some(alias.clone()));
                prepared.remember(
                    name.to_string(),
                    (namespace == DEFAULT_NAMESPACE).then(|| alias.clone()),
                );
                prepared
                    .tools
                    .push(flat_tool(group, tool, namespace, &alias));
            }
        }

        // Only unambiguous spellings are accepted back from the provider.
        let reserved = &prepared.reserved;
        prepared
            .aliases
            .retain(|spelling, alias| alias.is_some() && !reserved.contains(spelling));
        for (spelling, alias) in &prepared.aliases {
            if let Some(identity) = alias.as_ref().and_then(|a| prepared.namespaces.get(a)) {
                let identity = identity.clone();
                prepared.namespaces.insert(spelling.clone(), identity);
            }
        }

        if let Some((choice, custom)) = choice.and_then(|c| Some((c, callable_kind(c)?))) {
            let requested = choice
                .get("name")
                .filter(|v| js_truthy(v))
                .or_else(|| choice.pointer("/function/name"));
            let requested = valid_name(requested)?;
            let namespace = choice.get("namespace").filter(|v| js_truthy(v));
            let name = prepared.flatten_name(namespace.and_then(Value::as_str), requested);
            let known = prepared.namespaces.get(&name);
            if (namespace.is_some() || known.is_some()) && known.map(|i| i.custom) != Some(custom) {
                return None;
            }
            prepared.tool_choice =
                Some(json!({"type": openai_block::FUNCTION, "function": {"name": name}}));
        }
        Some(prepared)
    }

    /// The name sent upstream. The alias is a digest of the declaration, so a
    /// call in history keeps its name even when this turn does not declare it.
    pub fn flatten_name(&mut self, namespace: Option<&str>, name: &str) -> String {
        let Some(namespace) = namespace.filter(|n| !n.trim().is_empty()) else {
            return self
                .aliases
                .get(name)
                .cloned()
                .flatten()
                .unwrap_or_else(|| name.to_string());
        };
        let key = json!([namespace, name]).to_string();
        if let Some(alias) = self.names.get(&key) {
            return alias.clone();
        }
        let label: String = name
            .encode_utf16()
            .take(READABLE_NAME_LENGTH)
            .map(|unit| match u8::try_from(unit) {
                Ok(b) if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' => b as char,
                _ => '_',
            })
            .collect();
        let mut attempt = 0;
        let alias = loop {
            let digest = Sha256::digest(format!("{key}:{attempt}").as_bytes());
            let hash: String = digest
                .iter()
                .take(DIGEST_LENGTH / 2)
                .map(|b| format!("{b:02x}"))
                .collect();
            let alias = format!("ns_{label}_{hash}");
            if !self.reserved.contains(&alias) {
                break alias;
            }
            attempt += 1;
        };
        self.reserved.insert(alias.clone());
        self.names.insert(key, alias.clone());
        alias
    }

    /// A spelling two declarations share stands for neither.
    fn remember(&mut self, spelling: String, alias: Option<String>) {
        self.aliases
            .entry(spelling)
            .and_modify(|known| *known = None)
            .or_insert(alias);
    }
}

/// One child of a namespace group as a top-level declaration.
fn flat_tool(group: &Value, tool: &Value, namespace: &str, alias: &str) -> Value {
    let mut flat = Map::new();
    flat.insert("type".into(), tool["type"].clone());
    flat.insert("name".into(), json!(alias));
    for key in ["parameters", "strict", "format"] {
        if let Some(value) = tool.get(key) {
            flat.insert(key.into(), value.clone());
        }
    }
    let description = [group, tool]
        .iter()
        .filter_map(|v| v.get("description").map(js_string_or_empty))
        .filter(|text| !text.is_empty())
        .fold(format!("Namespace: {namespace}."), |all, text| {
            format!("{all}\n\n{text}")
        });
    flat.insert("description".into(), json!(description));
    Value::Object(flat)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::Credentials;
    use crate::handlers::chat_core::non_streaming::translate_non_streaming_response;
    use crate::translator::{
        TranslateRequestArgs, TranslatedRequest, formats, init_state, translate_request,
        translate_response,
    };

    fn spawn(name: &str) -> Value {
        json!({"type": "function", "name": name, "description": "Spawn an agent",
               "parameters": {"type": "object", "properties": {"message": {"type": "string"}},
                              "required": ["message"]}, "strict": true})
    }
    fn exec() -> Value {
        json!({"type": "custom", "name": "exec",
               "format": {"syntax": "lark", "definition": "start: /.+/"}})
    }
    fn group(name: &str, tools: &[Value]) -> Value {
        json!({"type": "namespace", "name": name, "tools": tools})
    }
    fn user() -> Value {
        json!({"role": "user", "content": "Test"})
    }
    /// Codex Lite declares its tools as an input item.
    fn lite() -> Value {
        json!({"type": "additional_tools", "role": "developer",
               "tools": [group("functions", &[exec()])]})
    }
    fn translate(body: Value, target: &str) -> TranslatedRequest {
        translate_request(
            &TranslateRequestArgs {
                source_format: formats::OPENAI_RESPONSES,
                target_format: target,
                model: "test",
                stream: true,
                provider: None,
                strip_list: &[],
                connection_id: None,
                reasoning: None,
            },
            body,
            &mut Credentials::default(),
        )
    }
    fn chat(body: Value) -> TranslatedRequest {
        translate(body, formats::OPENAI)
    }
    fn names(out: &TranslatedRequest) -> Vec<String> {
        let tools = out.body["tools"].as_array().unwrap();
        tools
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap().to_string())
            .collect()
    }
    fn answer(out: &TranslatedRequest, name: &str) -> Value {
        let body = json!({"choices": [{"message": {"tool_calls": [
            {"id": "call_1", "function": {"name": name, "arguments": "{\"input\":\"text(1);\"}"}},
        ]}}]});
        translate_non_streaming_response(
            body,
            formats::OPENAI,
            formats::OPENAI_RESPONSES,
            &out.responses_tools,
        )["output"][0]
            .clone()
    }
    fn expected() -> Value {
        json!({"type": "custom_tool_call", "id": "ctc_call_1", "call_id": "call_1",
               "name": "exec", "namespace": "functions", "input": "text(1);"})
    }

    #[test]
    fn both_declaration_locations_keep_schema_description_and_grammar() {
        let out = chat(
            json!({"tools": [group("collaboration", &[spawn("spawn_agent")])],
                              "input": [lite(), user()]}),
        );
        let tools = out.body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0]["function"]["strict"], true);
        assert_eq!(tools[0]["function"]["parameters"]["required"][0], "message");
        assert_eq!(
            tools[0]["function"]["description"],
            "Namespace: collaboration.\n\nSpawn an agent"
        );
        let grammar = tools[1]["function"]["description"].as_str().unwrap();
        assert!(grammar.contains("start: /.+/"));
    }

    #[test]
    fn malformed_hosted_and_spoofed_declarations_are_ignored() {
        let mut nameless = exec();
        nameless["name"] = json!(" ");
        let mut deferred = spawn("spawn_agent");
        deferred["defer_loading"] = json!(true);
        let out = chat(json!({"input": [null, user()], "tools": [
            group("bad", &[Value::Null, nameless]), {"type": "web_search", "name": "hosted"},
            {"type": "tool_search"}, group("tools", &[deferred])],
            "_customToolNames": ["spawn_agent"], "_namespaceToolMap": {"size": 1}}));
        let sent = names(&out);
        assert_eq!(sent.len(), 1);
        assert!(
            out.body["tools"][0]["function"]
                .get("defer_loading")
                .is_none()
        );
        assert!(out.body.get("_customToolNames").is_none());
        assert!(out.body.get("_namespaceToolMap").is_none());
        let item = answer(&out, &sent[0]);
        assert_eq!(item["type"], "function_call");
        assert_eq!(item["namespace"], "tools");
    }

    #[test]
    fn aliases_are_stable_bounded_and_reversible() {
        let long = "y".repeat(200);
        let originals = ["a.b", "a/b", "\u{6f22}\u{5b57}", long.as_str()];
        let tools = group(&"x".repeat(200), &originals.map(spawn));
        let out = chat(json!({"input": [], "tools": [tools]}));
        let sent = names(&out);
        assert_eq!(sent, names(&chat(json!({"input": [], "tools": [tools]}))));
        for (alias, original) in sent.iter().zip(originals) {
            assert!(alias.len() <= 64, "{alias}");
            assert!(
                alias
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            );
            assert_eq!(answer(&out, alias)["name"], original);
        }
        // A plain tool already holding an alias keeps it.
        let mixed = chat(json!({"input": [], "tools": [tools, spawn(&sent[0])]}));
        assert_eq!(names(&mixed).iter().collect::<HashSet<_>>().len(), 5);
        assert!(answer(&mixed, &sent[0]).get("namespace").is_none());
    }

    #[test]
    fn the_alias_matches_the_upstream_digest() {
        // sha256('["functions","exec"]:0'), so histories move between installs.
        let out = chat(json!({"input": [lite(), user()]}));
        let digest = Sha256::digest(br#"["functions","exec"]:0"#);
        let hash: String = digest.iter().take(12).map(|b| format!("{b:02x}")).collect();
        assert_eq!(names(&out), [format!("ns_exec_{hash}")]);
    }

    #[test]
    fn provider_spellings_are_accepted_only_when_unambiguous() {
        let out = chat(json!({"input": [lite(), user()]}));
        for spelling in ["functions.exec", "exec"] {
            assert_eq!(answer(&out, spelling), expected());
        }
        let out = chat(json!({"input": [lite(), user()], "tools": [
            group("functions", &[exec()]), group("other", &[exec()]), spawn("functions.exec")]}));
        let sent = names(&out);
        assert_eq!(sent.len(), 3, "the repeated group is declared once");
        assert_eq!(answer(&out, &sent[0]), expected());
        assert_eq!(answer(&out, &sent[1])["namespace"], "other");
        assert!(answer(&out, "exec").get("namespace").is_none());
        assert_eq!(answer(&out, "functions.exec")["type"], "function_call");
    }

    #[test]
    fn choices_and_history_resolve_before_the_declaration() {
        for (tool, kind) in [
            (exec(), "custom_tool_call"),
            (spawn("spawn_agent"), "function_call"),
        ] {
            let out = chat(json!({
                "tool_choice": {"type": tool["type"], "namespace": "functions", "name": tool["name"]},
                "input": [
                    {"type": kind, "namespace": "functions", "name": tool["name"],
                     "call_id": "old", "input": "x", "arguments": "{}"},
                    {"type": format!("{kind}_output"), "call_id": "old", "output": "ok"},
                    {"type": "additional_tools", "tools": [group("functions", &[tool])]}, user()],
            }));
            let name = names(&out)[0].clone();
            assert_eq!(
                out.body["tool_choice"],
                json!({"type": "function", "function": {"name": name}})
            );
            assert_eq!(
                out.body["messages"][0]["tool_calls"][0]["function"]["name"],
                json!(name)
            );
            assert_eq!(out.body["messages"][1]["tool_call_id"], "old");
        }
    }

    #[test]
    fn history_never_declares_a_tool() {
        let input = json!([expected(), user()]);
        let out = chat(json!({"input": input, "tools": [group("a", &[spawn("b")])]}));
        let old = out.body["messages"][0]["tool_calls"][0]["function"]["name"].clone();
        assert!(
            answer(&out, old.as_str().unwrap())
                .get("namespace")
                .is_none()
        );
        // `exec` was custom in history; this turn declares it as a function.
        let out = chat(json!({"input": input, "tools": [group("functions", &[spawn("exec")])]}));
        assert_eq!(answer(&out, &names(&out)[0])["type"], "function_call");
    }

    #[test]
    fn conflicts_and_unknown_choices_reject_the_request() {
        for target in [formats::OPENAI, formats::CLAUDE] {
            let body = json!({"input": [lite(), user()],
                              "tools": [group("functions", &[spawn("exec")])]});
            assert!(translate(body, target).body.is_null());
            for name in ["", "missing", "exec"] {
                let choice = json!({"type": "function", "namespace": "functions", "name": name});
                let body = json!({"input": [lite(), user()], "tool_choice": choice});
                assert!(translate(body, target).body.is_null(), "{target} {name:?}");
            }
        }
    }

    #[test]
    fn native_responses_requests_are_not_flattened() {
        let body = json!({"input": [lite(), user()], "tools": [group("a", &[spawn("b")])]});
        let out = translate(body.clone(), formats::OPENAI_RESPONSES);
        assert_eq!(out.body["tools"], body["tools"]);
        assert!(out.responses_tools.namespaces.is_empty());
    }

    #[test]
    fn a_claude_answer_rebuilds_the_namespaced_call() {
        let out = translate(json!({"input": [lite(), user()]}), formats::CLAUDE);
        let body = json!({"type": "message", "content": [{"type": "tool_use", "id": "call_1",
            "name": out.body["tools"][0]["name"], "input": {"input": "text(1);"}}]});
        let response = translate_non_streaming_response(
            body,
            formats::CLAUDE,
            formats::OPENAI_RESPONSES,
            &out.responses_tools,
        );
        assert_eq!(response["output"][0], expected());
    }

    #[test]
    fn a_fragmented_alias_is_joined_and_arguments_stay_verbatim() {
        for tool in [spawn("spawn_agent"), exec()] {
            let out = chat(
                json!({"input": [user()], "tools": [group("demo", std::slice::from_ref(&tool))]}),
            );
            let alias = names(&out)[0].clone();
            let raw = json!({"name": alias, "namespace": "other"}).to_string();
            let custom = tool["type"] == "custom";
            let args = if custom {
                json!({"input": raw}).to_string()
            } else {
                raw.clone()
            };

            let mut state = init_state(formats::OPENAI_RESPONSES);
            state.target_format = Some(formats::OPENAI.to_string());
            state.responses_tools = out.responses_tools.clone();
            let mut events = Vec::new();
            for (name, arguments) in [
                (&alias[..5], ""),
                (&alias[5..], &args[..5]),
                ("", &args[5..]),
            ] {
                let chunk = json!({"choices": [{"delta": {"tool_calls": [{"index": 0,
                    "id": "call_1", "function": {"name": name, "arguments": arguments}}]}}]});
                events.extend(
                    translate_response(
                        formats::OPENAI,
                        formats::OPENAI_RESPONSES,
                        &chunk,
                        &mut state,
                    )
                    .chunks,
                );
            }
            events.extend(
                translate_response(
                    formats::OPENAI,
                    formats::OPENAI_RESPONSES,
                    &Value::Null,
                    &mut state,
                )
                .chunks,
            );
            let item = |event: &str| {
                events.iter().find(|e| e["event"] == event).unwrap()["data"]["item"].clone()
            };
            let added = item("response.output_item.added");
            assert_eq!(added["namespace"], "demo");
            assert_eq!(added["name"], tool["name"]);
            let done = item("response.output_item.done");
            assert_eq!(done["namespace"], "demo");
            assert_eq!(done[if custom { "input" } else { "arguments" }], json!(raw));
        }
    }
}
