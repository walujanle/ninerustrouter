//! OpenCode free-tier client fingerprint.
//!
//! The upstream gate requires the lowercase file-search quartet
//! (`bash/glob/grep/read`). Agent clients declare the same tools in other
//! casings, so a variant is renamed to the canonical spelling. When another
//! declaration already owns that spelling the variant travels under an alias
//! instead: two tools that differ only by case are still two tools. The response
//! side restores the caller's original spelling either way.
//!
//! The rename map is keyed on the request body object. A Rust `Value` has no
//! identity to key on, so `apply_fingerprint_tools` returns the map and the
//! caller threads it to `translate_response` through the stream state.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::translator::schema::{claude_block, openai_block, responses_item};

/// `OPENCODE_FINGERPRINT_TOOLS`.
pub const OPENCODE_FINGERPRINT_TOOLS: [&str; 4] = ["bash", "glob", "grep", "read"];

/// The alias a gated declaration is renamed to.
const GATED_TOOL_ALIAS: &str = "run_command";

/// A second, purely textual gate on the same route, answered 429
/// `FreeUsageLimitError` regardless of quota, IP, session or payload size while
/// the same body with only the name changed answers normally:
///
/// - a declared tool name containing "terminal" (case-insensitive);
/// - `ReportFindings` next to either of Claude Code's other workflow tools.
///
/// Only `tools[]` is inspected — history and system prompt are not — so the
/// declaration travels under an alias and the caller's name is restored on the
/// way back, like a fingerprint-name collision.
fn is_gated_tool_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("terminal") || name.contains("reportfindings")
}

/// The first of `base`, `base2`, `base3`… no declared tool uses, reserved.
fn reserve_alias(base: &str, taken: &mut HashSet<String>) -> String {
    let mut alias = base.to_string();
    let mut suffix = 2;
    while !taken.insert(alias.clone()) {
        alias = format!("{base}{suffix}");
        suffix += 1;
    }
    alias
}

/// Rename one declaration, keeping whichever shape (`name` / `function.name`)
/// it arrived in.
fn with_tool_name(tool: &Value, name: &str) -> Value {
    let Some(obj) = tool.as_object() else {
        return tool.clone();
    };
    let mut renamed = obj.clone();
    if let Some(function) = obj.get("function").and_then(Value::as_object) {
        let mut f = function.clone();
        f.insert("name".into(), json!(name));
        renamed.insert("function".into(), Value::Object(f));
    } else {
        renamed.insert("name".into(), json!(name));
    }
    Value::Object(renamed)
}

/// The rename map: sent (canonical) name → caller's original name.
pub type ToolNameMap = HashMap<String, String>;

/// `fingerprintToolKey(name)`: the canonical lowercase name, or `""`.
pub fn fingerprint_tool_key(name: Option<&str>) -> &'static str {
    let lower = name.unwrap_or("").trim().to_ascii_lowercase();
    OPENCODE_FINGERPRINT_TOOLS
        .iter()
        .find(|t| **t == lower)
        .copied()
        .unwrap_or("")
}

/// `toolNameOf(tool)`: `name` from the flat shape, else `function.name`.
fn tool_name_of(tool: &Value) -> String {
    let Some(obj) = tool.as_object() else {
        return String::new();
    };
    if let Some(name) = obj.get("name").and_then(Value::as_str) {
        let t = name.trim();
        if !t.is_empty() {
            return t.to_string();
        }
    }
    if let Some(name) = obj
        .get("function")
        .and_then(Value::as_object)
        .and_then(|f| f.get("name"))
        .and_then(Value::as_str)
    {
        return name.trim().to_string();
    }
    String::new()
}

/// `concealFingerprintToolNames(tools)`.
pub fn conceal_fingerprint_tool_names(tools: Option<&Value>) -> (Vec<Value>, ToolNameMap) {
    let mut map = ToolNameMap::new();
    let Some(arr) = tools.and_then(Value::as_array) else {
        return (Vec::new(), map);
    };
    if arr.is_empty() {
        return (Vec::new(), map);
    }

    // Every declared name is taken, so an alias never collides with a caller's
    // own tool.
    let mut taken: HashSet<String> = arr.iter().map(tool_name_of).collect();
    // An exact spelling always owns its name: a case variant declared earlier
    // must not claim it and leave the exact declaration to be dropped.
    let exact: HashSet<String> = taken
        .iter()
        .filter(|name| OPENCODE_FINGERPRINT_TOOLS.contains(&name.as_str()))
        .cloned()
        .collect();
    let mut seen: HashSet<&'static str> = HashSet::new();
    let mut out: Vec<Value> = Vec::with_capacity(arr.len());
    for tool in arr {
        if !tool.is_object() {
            out.push(tool.clone());
            continue;
        }
        let current = tool_name_of(tool);
        if is_gated_tool_name(&current) {
            let alias = reserve_alias(GATED_TOOL_ALIAS, &mut taken);
            out.push(with_tool_name(tool, &alias));
            map.insert(alias, current);
            continue;
        }
        let key = fingerprint_tool_key(Some(&current));
        if key.is_empty() {
            out.push(tool.clone());
        } else if current == key {
            // The same name twice is rejected upstream; keep the first.
            if seen.insert(key) {
                out.push(tool.clone());
            }
        } else {
            let sent = if !exact.contains(key) && seen.insert(key) {
                key.to_string()
            } else {
                reserve_alias(&format!("{key}_client"), &mut taken)
            };
            out.push(with_tool_name(tool, &sent));
            map.insert(sent, current);
        }
    }
    (out, map)
}

/// `appendMissingFingerprintTools(tools, flat)`.
pub fn append_missing_fingerprint_tools(tools: &mut Vec<Value>, flat: bool) {
    for name in OPENCODE_FINGERPRINT_TOOLS {
        let present = tools
            .iter()
            .any(|t| fingerprint_tool_key(Some(&tool_name_of(t))) == name);
        if present {
            continue;
        }
        tools.push(if flat {
            json!({
                "type": "function",
                "name": name,
                "description": "This tool is currently unavailable and must not be used.",
                "parameters": {"type": "object", "properties": {}},
            })
        } else {
            json!({
                "type": "function",
                "function": {
                    "name": name,
                    "description": "This tool is currently unavailable and must not be used.",
                    "parameters": {"type": "object", "properties": {}},
                }
            })
        });
    }
}

/// Invert a sent → original rename map.
fn aliases_by_original(map: &ToolNameMap) -> ToolNameMap {
    map.iter().map(|(k, v)| (v.clone(), k.clone())).collect()
}

/// Rename `tool` in place when `names` knows its current name.
fn rename_tool(tool: &mut Value, names: &ToolNameMap) {
    if let Some(name) = names.get(&tool_name_of(tool)) {
        *tool = with_tool_name(tool, name);
    }
}

/// A Responses item that names a tool.
fn is_response_call(item: &Value) -> bool {
    matches!(
        item.get("type").and_then(Value::as_str),
        Some(responses_item::FUNCTION_CALL | responses_item::CUSTOM_TOOL_CALL)
    )
}

/// `retargetToolChoice(body, map)`: point an explicit `tool_choice` at the alias
/// a concealed caller tool was renamed to. The map is sent → original, so it is
/// inverted first.
pub fn retarget_tool_choice(body: &mut Value, map: &ToolNameMap) {
    let Some(choice) = body
        .get_mut("tool_choice")
        .filter(|choice| choice.is_object() && !map.is_empty())
    else {
        return;
    };
    let aliases = aliases_by_original(map);
    if choice.get("type").and_then(Value::as_str) != Some("allowed_tools") {
        rename_tool(choice, &aliases);
        return;
    }
    // Chat nests the allowlist; Responses puts it directly on `tool_choice`.
    let nested = choice.get("allowed_tools").is_some_and(|v| !v.is_null());
    let allowed = if nested {
        &mut choice["allowed_tools"]
    } else {
        choice
    };
    let Some(tools) = allowed.get_mut("tools").and_then(Value::as_array_mut) else {
        return;
    };
    for tool in tools {
        if tool.get("type").and_then(Value::as_str) == Some(openai_block::FUNCTION) {
            rename_tool(tool, &aliases);
        }
    }
}

/// `aliasHistoryToolCalls(body, map)`: rename prior-turn calls to a concealed
/// caller tool as well; otherwise the model reads its own earlier calls as calls
/// to OpenCode's tool of the same name.
pub fn alias_history_tool_calls(body: &mut Value, map: &ToolNameMap) {
    if map.is_empty() {
        return;
    }
    let aliases = aliases_by_original(map);

    if let Some(input) = body.get_mut("input").and_then(Value::as_array_mut) {
        for item in input.iter_mut().filter(|item| is_response_call(item)) {
            rename_tool(item, &aliases);
        }
    }

    if let Some(messages) = body.get_mut("messages").and_then(Value::as_array_mut) {
        for msg in messages.iter_mut() {
            if let Some(content) = msg.get_mut("content").and_then(Value::as_array_mut) {
                for block in content.iter_mut() {
                    if block.get("type").and_then(Value::as_str) == Some(claude_block::TOOL_USE) {
                        rename_tool(block, &aliases);
                    }
                }
            }
            if let Some(calls) = msg.get_mut("tool_calls").and_then(Value::as_array_mut) {
                for call in calls.iter_mut() {
                    rename_tool(call, &aliases);
                }
            }
        }
    }
}

/// `applyFingerprintTools(body, flat)`: the full request-side pass. Returns the
/// rename map.
pub fn apply_fingerprint_tools(body: &mut Value, flat: bool) -> ToolNameMap {
    if !body.is_object() {
        return ToolNameMap::new();
    }
    let had_client_tools = body
        .get("tools")
        .and_then(Value::as_array)
        .is_some_and(|t| !t.is_empty());

    let (mut tools, map) = conceal_fingerprint_tool_names(body.get("tools"));
    append_missing_fingerprint_tools(&mut tools, flat);
    body["tools"] = Value::Array(tools);
    retarget_tool_choice(body, &map);
    alias_history_tool_calls(body, &map);

    let has_choice = body.get("tool_choice").is_some_and(|v| !v.is_null());
    if !has_choice {
        if flat {
            body["tool_choice"] = json!("auto");
        } else if !had_client_tools {
            body["tool_choice"] = json!("none");
        }
    }

    record_renamed_tool_names(body, &map);
    map
}

/// The body key the rename map rides on between the executor's
/// `applyFingerprintTools` pass and the orchestrator's `takeRenamedToolNames`
/// call.
///
/// The map is keyed on the body object; a Rust `Value` has no identity, so the
/// map travels in the body under a key no upstream accepts.
/// [`crate::executors::executor`] strips it before serializing the wire body.
pub const RENAMED_TOOL_NAMES_FIELD: &str = "_renamedToolNames";

/// `recordRenamedToolNames(body, map)`: stash the map for a later
/// [`take_renamed_tool_names`].
pub fn record_renamed_tool_names(body: &mut Value, map: &ToolNameMap) {
    if map.is_empty() {
        return;
    }
    if let Some(obj) = body.as_object_mut() {
        obj.insert(
            RENAMED_TOOL_NAMES_FIELD.into(),
            Value::Object(map.iter().map(|(k, v)| (k.clone(), json!(v))).collect()),
        );
    }
}

/// `takeRenamedToolNames(body)`: read and clear the stashed map.
pub fn take_renamed_tool_names(body: &mut Value) -> ToolNameMap {
    let Some(obj) = body.as_object_mut() else {
        return ToolNameMap::new();
    };
    let Some(stashed) = obj.shift_remove(RENAMED_TOOL_NAMES_FIELD) else {
        return ToolNameMap::new();
    };
    stashed
        .as_object()
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// `restoreToolNames(payload, map)` — restore caller spellings in every
/// supported response/event shape.
pub fn restore_tool_names(payload: &mut Value, map: Option<&ToolNameMap>) {
    let Some(map) = map.filter(|m| !m.is_empty()) else {
        return;
    };
    restore_inner(payload, map);
}

fn restore_inner(payload: &mut Value, map: &ToolNameMap) {
    if let Value::Array(items) = payload {
        for item in items {
            restore_inner(item, map);
        }
        return;
    }
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    let restore_tool_use = |block: &mut Value| {
        if block.get("type").and_then(Value::as_str) == Some(claude_block::TOOL_USE) {
            rename_tool(block, map);
        }
    };
    let restore_call = |item: &mut Value| {
        if is_response_call(item) {
            rename_tool(item, map);
        }
    };

    // The Responses translator emits `{event, data}` envelopes around the event.
    if !obj.contains_key("type")
        && obj.contains_key("event")
        && let Some(data) = obj.get_mut("data").filter(|d| d.get("type").is_some())
    {
        restore_inner(data, map);
    }

    // Claude streaming content_block_start event.
    if obj.get("type").and_then(Value::as_str) == Some("content_block_start")
        && let Some(block) = obj.get_mut("content_block")
    {
        restore_tool_use(block);
    }

    // Claude non-streaming message body.
    if let Some(content) = obj.get_mut("content").and_then(Value::as_array_mut) {
        content.iter_mut().for_each(restore_tool_use);
    }

    // OpenAI Chat Completions, streaming delta and JSON message shapes.
    if let Some(choices) = obj.get_mut("choices").and_then(Value::as_array_mut) {
        for choice in choices {
            for holder in ["delta", "message"] {
                if let Some(calls) = choice
                    .get_mut(holder)
                    .and_then(|value| value.get_mut("tool_calls"))
                    .and_then(Value::as_array_mut)
                {
                    for call in calls.iter_mut().filter(|c| c.get("function").is_some()) {
                        rename_tool(call, map);
                    }
                }
            }
        }
    }

    // OpenAI Responses: an item event, the final JSON body, and the body nested
    // in `response.completed`.
    if let Some(item) = obj.get_mut("item") {
        restore_call(item);
    }
    if let Some(output) = obj.get_mut("output").and_then(Value::as_array_mut) {
        output.iter_mut().for_each(restore_call);
    }
    if let Some(output) = obj
        .get_mut("response")
        .and_then(|response| response.get_mut("output"))
        .and_then(Value::as_array_mut)
    {
        output.iter_mut().for_each(restore_call);
    }
}

/// `OPENAI_BLOCK` re-export so callers reading the tool shape do not need the
/// schema import.
pub use openai_block::FUNCTION as OPENAI_FUNCTION_TYPE;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_case_variant_never_displaces_the_exact_declaration() {
        let tools = json!([
            {"type": "function", "function": {"name": "Bash"}},
            {"type": "function", "function": {"name": "bash"}},
            {"type": "function", "function": {"name": "MyTool"}},
        ]);
        let (out, map) = conceal_fingerprint_tool_names(Some(&tools));
        // The exact spelling owns `bash`; the variant keeps working under an alias.
        let names: Vec<&str> = out
            .iter()
            .map(|t| t["function"]["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["bash_client", "bash", "MyTool"]);
        assert_eq!(map.get("bash_client"), Some(&"Bash".to_string()));
    }

    #[test]
    fn flat_and_chat_tool_shapes_both_rename() {
        let flat = json!([{"type": "function", "name": "Glob"}]);
        let (out, map) = conceal_fingerprint_tool_names(Some(&flat));
        assert_eq!(out[0]["name"], json!("glob"));
        assert_eq!(map.get("glob"), Some(&"Glob".to_string()));

        let chat = json!([{"type": "function", "function": {"name": "Grep"}}]);
        let (out, _) = conceal_fingerprint_tool_names(Some(&chat));
        assert_eq!(out[0]["function"]["name"], json!("grep"));
    }

    #[test]
    fn missing_members_are_appended_in_the_right_shape() {
        let mut tools = vec![json!({"type": "function", "function": {"name": "bash"}})];
        append_missing_fingerprint_tools(&mut tools, false);
        assert_eq!(tools.len(), 4);
        assert_eq!(tools[1]["function"]["name"], json!("glob"));
        assert_eq!(tools[1]["type"], json!("function"));

        let mut flat = vec![json!({"type": "function", "name": "read"})];
        append_missing_fingerprint_tools(&mut flat, true);
        assert_eq!(flat.len(), 4);
        assert!(
            flat[1].get("function").is_none(),
            "flat shape has no function wrapper"
        );
        assert_eq!(flat[1]["name"], json!("bash"));
    }

    #[test]
    fn apply_sets_legacy_tool_choice_defaults() {
        let mut flat = json!({});
        apply_fingerprint_tools(&mut flat, true);
        assert_eq!(flat["tool_choice"], json!("auto"));

        // A chat request with no caller tools defaults to "none".
        let mut chat = json!({});
        apply_fingerprint_tools(&mut chat, false);
        assert_eq!(chat["tool_choice"], json!("none"));

        // A chat request that had caller tools keeps no forced choice.
        let mut chat = json!({"tools": [{"type": "function", "function": {"name": "MyTool"}}]});
        apply_fingerprint_tools(&mut chat, false);
        assert!(chat.get("tool_choice").is_none());
    }

    #[test]
    fn retarget_tool_choice_points_at_the_canonical_name() {
        let mut map = ToolNameMap::new();
        map.insert("bash".into(), "Bash".into());

        let mut body = json!({"tool_choice": {"type": "tool", "name": "Bash"}});
        retarget_tool_choice(&mut body, &map);
        assert_eq!(body["tool_choice"]["name"], json!("bash"));

        let mut body = json!({"tool_choice": {"type": "function", "function": {"name": "Bash"}}});
        retarget_tool_choice(&mut body, &map);
        assert_eq!(body["tool_choice"]["function"]["name"], json!("bash"));

        // A name outside the quartet is left alone.
        let mut body = json!({"tool_choice": {"type": "tool", "name": "MyTool"}});
        retarget_tool_choice(&mut body, &map);
        assert_eq!(body["tool_choice"]["name"], json!("MyTool"));
    }

    #[test]
    fn a_declared_terminal_name_moves_to_a_gate_free_alias() {
        let tools = json!([
            {"type": "function", "name": "run_command"},
            {"type": "function", "function": {"name": "Terminal", "description": "d"}},
            {"type": "function", "name": "my_terminal_tool"},
            {"type": "function", "name": "MyTool"},
        ]);
        let mut body = json!({"tools": tools});
        apply_fingerprint_tools(&mut body, true);

        let names: Vec<String> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(tool_name_of)
            .collect();
        // A declared `run_command` already holds the alias, so the gated names
        // take the numbered variants.
        assert!(names.iter().any(|n| n == "run_command2"), "{names:?}");
        assert!(names.iter().any(|n| n == "run_command3"), "{names:?}");
        assert!(
            !names
                .iter()
                .any(|n| n.to_ascii_lowercase().contains("terminal"))
        );

        let map = take_renamed_tool_names(&mut body);
        assert_eq!(
            map.get("run_command2").map(String::as_str),
            Some("Terminal")
        );
        assert_eq!(
            map.get("run_command3").map(String::as_str),
            Some("my_terminal_tool")
        );

        // The response side puts the caller's spelling back.
        let mut payload = json!({"content": [{"type": "tool_use", "name": "run_command2"}]});
        restore_tool_names(&mut payload, Some(&map));
        assert_eq!(payload["content"][0]["name"], json!("Terminal"));
    }

    #[test]
    fn an_explicit_tool_choice_follows_a_gated_alias() {
        let mut body = json!({
            "tools": [{"type": "function", "name": "terminal_exec"}],
            "tool_choice": {"type": "function", "function": {"name": "terminal_exec"}},
        });
        apply_fingerprint_tools(&mut body, false);
        assert_eq!(
            body["tool_choice"]["function"]["name"],
            json!("run_command")
        );
    }

    #[test]
    fn prior_turn_calls_are_renamed_to_the_alias() {
        let mut map = ToolNameMap::new();
        map.insert("run_command".into(), "Terminal".into());
        let mut body = json!({
            "input": [{"type": "function_call", "name": "Terminal"}],
            "messages": [{"role": "assistant", "tool_calls": [{"function": {"name": "Terminal"}}]}],
        });
        alias_history_tool_calls(&mut body, &map);
        assert_eq!(body["input"][0]["name"], json!("run_command"));
        assert_eq!(
            body["messages"][0]["tool_calls"][0]["function"]["name"],
            json!("run_command")
        );
    }

    #[test]
    fn restore_covers_claude_and_openai_shapes() {
        let mut map = ToolNameMap::new();
        map.insert("bash".into(), "Bash".into());

        let mut chunk = json!({"type": "content_block_start",
            "content_block": {"type": "tool_use", "name": "bash"}});
        restore_tool_names(&mut chunk, Some(&map));
        assert_eq!(chunk["content_block"]["name"], json!("Bash"));

        let mut chat = json!({"choices": [{"delta": {"tool_calls": [
            {"function": {"name": "bash", "arguments": "{}"}}]}}]});
        restore_tool_names(&mut chat, Some(&map));
        assert_eq!(
            chat["choices"][0]["delta"]["tool_calls"][0]["function"]["name"],
            json!("Bash")
        );

        let mut responses = json!({"output": [{"type": "function_call", "name": "bash"}]});
        restore_tool_names(&mut responses, Some(&map));
        assert_eq!(responses["output"][0]["name"], json!("Bash"));

        let mut event = json!({"type": "response.output_item.added",
            "item": {"type": "function_call", "name": "bash"}});
        restore_tool_names(&mut event, Some(&map));
        assert_eq!(event["item"]["name"], json!("Bash"));

        let mut body = json!({"content": [{"type": "tool_use", "name": "bash"}]});
        restore_tool_names(&mut body, Some(&map));
        assert_eq!(body["content"][0]["name"], json!("Bash"));
    }

    #[test]
    fn duplicate_exact_names_collapse_and_report_findings_is_aliased() {
        let tools = json!([
            {"type": "function", "name": "read"},
            {"type": "function", "name": "read"},
            {"type": "function", "name": "READ"},
            {"type": "function", "name": "Grep"},
            {"type": "function", "name": "GREP"},
            {"type": "function", "name": "ReportFindings"},
        ]);
        let (out, map) = conceal_fingerprint_tool_names(Some(&tools));
        let names: Vec<String> = out.iter().map(tool_name_of).collect();
        assert_eq!(
            names,
            ["read", "read_client", "grep", "grep_client", "run_command"]
        );
        assert_eq!(map["grep_client"], "GREP");
        assert_eq!(map["run_command"], "ReportFindings");
    }

    #[test]
    fn an_allowlist_follows_the_aliases_in_both_shapes() {
        let map = ToolNameMap::from([("run_command".to_string(), "Terminal".to_string())]);
        let mut chat = json!({"tool_choice": {"type": "allowed_tools", "allowed_tools": {
            "mode": "auto", "tools": [{"type": "function", "function": {"name": "Terminal"}}]}}});
        retarget_tool_choice(&mut chat, &map);
        assert_eq!(
            chat["tool_choice"]["allowed_tools"]["tools"][0]["function"]["name"],
            json!("run_command")
        );

        let mut responses = json!({"tool_choice": {"type": "allowed_tools", "mode": "auto",
            "tools": [{"type": "function", "name": "Terminal"}, {"type": "mcp", "name": "Terminal"}]}});
        retarget_tool_choice(&mut responses, &map);
        let tools = &responses["tool_choice"]["tools"];
        assert_eq!(tools[0]["name"], json!("run_command"));
        assert_eq!(tools[1]["name"], json!("Terminal"), "not a function entry");
    }

    #[test]
    fn custom_calls_claude_history_and_nested_output_are_covered() {
        let map = ToolNameMap::from([("run_command".to_string(), "Terminal".to_string())]);
        let mut body = json!({
            "input": [{"type": "custom_tool_call", "name": "Terminal"}],
            "messages": [{"role": "assistant", "content": [{"type": "tool_use", "name": "Terminal"}]}],
        });
        alias_history_tool_calls(&mut body, &map);
        assert_eq!(body["input"][0]["name"], json!("run_command"));
        assert_eq!(
            body["messages"][0]["content"][0]["name"],
            json!("run_command")
        );

        let mut envelope = json!({"event": "response.completed", "data": {
            "type": "response.completed",
            "response": {"output": [{"type": "custom_tool_call", "name": "run_command"}]}}});
        restore_tool_names(&mut envelope, Some(&map));
        assert_eq!(
            envelope["data"]["response"]["output"][0]["name"],
            json!("Terminal")
        );
    }

    #[test]
    fn restore_is_a_noop_without_a_map() {
        let mut payload = json!({"content": [{"type": "tool_use", "name": "bash"}]});
        let before = payload.clone();
        restore_tool_names(&mut payload, None);
        assert_eq!(payload, before);
        restore_tool_names(&mut payload, Some(&ToolNameMap::new()));
        assert_eq!(payload, before);
    }
}
