//! Each test runs the turns of one conversation: prepare a request, observe the
//! answer, then prepare the next request as a client that lost the reasoning
//! would send it.

use reqwest::header::{HeaderMap, HeaderValue};

use super::*;
use crate::utils::fingerprint::ToolNameMap;

const SIGNED: &str = "signed-by-the-provider";

struct Cache {
    store: Arc<ThinkingStore>,
    dir: std::path::PathBuf,
    db: router_db::Db,
}

impl Drop for Cache {
    fn drop(&mut self) {
        self.db.close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn cache(name: &str) -> Cache {
    let dir = std::env::temp_dir().join(format!("nrr-thinking-{name}-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("db")).unwrap();
    let db = router_db::Db::open(dir.join("db/data.sqlite"), 2).unwrap();
    db.with_conn(router_db::migrations::ensure_schema).unwrap();
    Cache {
        store: Arc::new(ThinkingStore::new(db.clone())),
        dir,
        db,
    }
}

#[derive(Clone, Copy)]
struct Caller {
    provider: &'static str,
    model: &'static str,
    connection: &'static str,
    session: Option<&'static str>,
    key: &'static str,
    source: &'static str,
    target: &'static str,
    account_changed: bool,
}

const CHAT: Caller = Caller {
    provider: "openrouter",
    model: "vendor/model",
    connection: "account-1",
    session: Some("conversation-1"),
    key: "client-key",
    source: formats::OPENAI,
    target: formats::OPENAI,
    account_changed: false,
};

impl Cache {
    fn scope(&self, caller: Caller, body: &Value) -> ReasoningScope {
        let headers = caller
            .session
            .map(|id| ("x-session-id".to_string(), id.to_string()))
            .into_iter()
            .collect();
        ReasoningScope::new(ScopeInput {
            store: Some(Arc::clone(&self.store)),
            provider: caller.provider,
            model: caller.model,
            connection_id: Some(caller.connection),
            credentials: &Credentials::default(),
            headers: &headers,
            body,
            api_key: Some(caller.key),
            source_format: caller.source,
            target_format: caller.target,
            account_changed: caller.account_changed,
        })
    }

    /// What the provider receives, and the scope to observe its answer with.
    fn send(&self, caller: Caller, mut body: Value) -> (Value, ReasoningScope) {
        let mut scope = self.scope(caller, &body);
        isolate_thinking_blocks(&mut body, &scope);
        match scope.policy.adapter.unwrap() {
            Adapter::Chat => chat::prepare(&mut body, &mut scope),
            Adapter::Claude => claude::prepare(&mut body, &mut scope),
            Adapter::Responses => responses::prepare(&mut body, &mut scope),
        }
        (body, scope)
    }
}

/// Pass an answer through capture, one small chunk at a time, and check that
/// the client reads exactly what the provider sent.
async fn answer(scope: &ReasoningScope, kind: &'static str, text: &str) {
    let chunks: Vec<_> = text
        .as_bytes()
        .chunks(7)
        .map(|c| Ok(bytes::Bytes::copy_from_slice(c)))
        .collect();
    let mut headers = HeaderMap::new();
    headers.insert(CONTENT_TYPE, HeaderValue::from_static(kind));
    let response = UpstreamResponse {
        status: 200,
        headers,
        body: UpstreamBody::Synthesized(Box::pin(futures::stream::iter(chunks))),
        url: String::new(),
        request_headers: HeaderMap::new(),
        renamed_tools: ToolNameMap::default(),
    };
    let response = match scope.policy.adapter.unwrap() {
        Adapter::Chat => chat::capture(response, scope),
        Adapter::Claude => claude::capture(response, scope),
        Adapter::Responses => responses::capture(response, scope),
    };
    assert_eq!(response.text().await.unwrap(), text);
}

fn sse(events: &[Value]) -> String {
    events.iter().map(|e| format!("data: {e}\n\n")).collect()
}

fn delta(delta: Value, finish: Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": delta, "finish_reason": finish }] })
}

fn call(id: &str, arguments: &str) -> Value {
    json!({ "id": id, "type": "function", "function": { "name": "read", "arguments": arguments } })
}

fn chat_history(arguments: &str) -> Value {
    json!({
        "tools": [{ "type": "function", "function": { "name": "read" } }],
        "messages": [
            { "role": "user", "content": "hi" },
            { "role": "assistant", "content": null, "tool_calls": [call("c1", arguments)] },
            { "role": "tool", "tool_call_id": "c1", "content": "data" },
        ],
    })
}

fn first_turn(mut history: Value) -> Value {
    history["messages"].as_array_mut().unwrap().truncate(1);
    history
}

async fn seed_chat(cache: &Cache, caller: Caller, reasoning: Value) {
    let (_, scope) = cache.send(caller, first_turn(chat_history("{}")));
    let events = [
        delta(reasoning, Value::Null),
        delta(
            json!({ "tool_calls": [{ "index": 0, "id": "c1", "function": { "name": "read", "arguments": "{\"a\"" } }] }),
            Value::Null,
        ),
        delta(
            json!({ "tool_calls": [{ "index": 0, "function": { "arguments": ":1}" } }] }),
            json!("tool_calls"),
        ),
    ];
    answer(
        &scope,
        "text/event-stream",
        &(sse(&events) + "data: [DONE]\n\n"),
    )
    .await;
}

#[test]
fn policies_come_from_the_registry() {
    let codex = replay_policy(Some("codex"), formats::OPENAI_RESPONSES, "gpt-5.6");
    assert!(codex.codex && codex.retry && codex.shared && codex.in_executor);
    assert!(replay_policy(Some("deepseek"), formats::CLAUDE, "deepseek-v4").text_only);
    assert!(replay_policy(Some("opencode-go"), formats::CLAUDE, "x/DeepSeek-v4").text_only);
    assert!(!replay_policy(Some("opencode-go"), formats::CLAUDE, "qwen4").text_only);
    assert!(!replay_policy(Some("opencode-go"), formats::OPENAI, "deepseek-v4").text_only);
    assert!(replay_policy(Some("openrouter"), formats::OPENAI, "m").preserve_details);
    let node = replay_policy(Some("openai-compatible-x"), formats::OPENAI, "m");
    assert_eq!(node.adapter, Some(Adapter::Chat));
    assert_eq!(replay_policy(None, "commandcode", "m").adapter, None);
}

#[tokio::test]
async fn chat_details_return_to_the_same_conversation_only() {
    let cache = cache("chat");
    let details = json!([{ "type": "reasoning.encrypted", "data": SIGNED, "index": 0 }]);
    seed_chat(&cache, CHAT, json!({ "reasoning_details": details })).await;

    // Argument spacing is the client's own business.
    let (sent, _) = cache.send(CHAT, chat_history("{ \"a\": 1 }"));
    assert_eq!(sent["messages"][1]["reasoning_details"], details);

    let nothing = |caller: Caller, body: Value| {
        let (sent, _) = cache.send(caller, body);
        assert!(!sent.to_string().contains(SIGNED), "{sent}");
    };
    let history = || chat_history("{\"a\":1}");
    nothing(CHAT, chat_history("{\"a\":2}"));
    let mut edited = history();
    edited["messages"][0]["content"] = json!("bye");
    nothing(CHAT, edited);
    let mut other_tools = history();
    other_tools["tools"] = json!([]);
    nothing(CHAT, other_tools);
    for caller in [
        Caller {
            session: Some("conversation-2"),
            ..CHAT
        },
        Caller {
            session: None,
            ..CHAT
        },
        Caller {
            key: "another-client",
            ..CHAT
        },
        Caller {
            connection: "account-2",
            ..CHAT
        },
        Caller {
            model: "vendor/other",
            ..CHAT
        },
        Caller {
            account_changed: true,
            ..CHAT
        },
    ] {
        nothing(caller, history());
    }
}

#[tokio::test]
async fn a_clients_own_details_stay_only_with_their_issuer() {
    let cache = cache("own-details");
    let details = json!([{ "type": "reasoning.encrypted", "data": SIGNED, "index": 0 }]);
    seed_chat(&cache, CHAT, json!({ "reasoning_details": details })).await;
    let mut body = chat_history("{\"a\":1}");
    body["messages"][1]["reasoning_details"] = details.clone();
    let (sent, _) = cache.send(CHAT, body.clone());
    assert_eq!(sent["messages"][1]["reasoning_details"], details);
    // Another account did not issue it.
    let other = Caller {
        connection: "account-2",
        ..CHAT
    };
    let (sent, _) = cache.send(other, body);
    assert!(sent["messages"][1]["reasoning_details"].is_null());
}

#[tokio::test]
async fn tool_call_signatures_and_ids_are_rebuilt() {
    let cache = cache("tool-signatures");
    let caller = Caller {
        provider: "openai-compatible-x",
        ..CHAT
    };
    let (_, scope) = cache.send(caller, first_turn(chat_history("{}")));
    let id = format!("c1__thought__{SIGNED}");
    let body = json!({ "choices": [{ "index": 0, "finish_reason": "tool_calls", "message": {
        "role": "assistant", "content": null, "tool_calls": [{
            "id": id, "type": "function",
            "function": { "name": "read", "arguments": "{\"a\":1}" },
            "extra_content": { "google": { "thought_signature": "google-signature" } },
        }],
    } }] });
    answer(&scope, "application/json", &body.to_string()).await;

    let (sent, _) = cache.send(caller, chat_history("{\"a\":1}"));
    let restored = &sent["messages"][1]["tool_calls"][0];
    assert_eq!(restored["id"], id);
    assert_eq!(
        restored["extra_content"]["google"]["thought_signature"],
        "google-signature"
    );
    assert_eq!(sent["messages"][2]["tool_call_id"], id);
}

#[tokio::test]
async fn deepseek_text_returns_on_any_account_while_tools_are_in_use() {
    let cache = cache("deepseek");
    let deepseek = Caller {
        provider: "deepseek",
        model: "deepseek-v4",
        ..CHAT
    };
    seed_chat(&cache, deepseek, json!({ "reasoning_content": "because" })).await;
    let other = Caller {
        connection: "account-2",
        account_changed: true,
        ..deepseek
    };
    let (sent, _) = cache.send(other, chat_history("{\"a\":1}"));
    assert_eq!(sent["messages"][1]["reasoning_content"], "because");

    let mut off = chat_history("{\"a\":1}");
    off["thinking"] = json!({ "type": "disabled" });
    let (sent, _) = cache.send(deepseek, off);
    assert!(sent["messages"][1]["reasoning_content"].is_null());
}

#[tokio::test]
async fn unfinished_or_broken_answers_are_not_stored() {
    let cache = cache("broken");
    let start = delta(
        json!({ "content": "x", "reasoning_signature": SIGNED }),
        Value::Null,
    );
    let stop = delta(json!({}), json!("stop"));
    let history = json!({ "messages": [
        { "role": "user", "content": "hi" }, { "role": "assistant", "content": "x" },
        { "role": "user", "content": "more" },
    ] });
    let restored = || {
        let (sent, _) = cache.send(CHAT, history.clone());
        sent["messages"][1]["reasoning_signature"] == SIGNED
    };
    for text in [
        sse(std::slice::from_ref(&start)),
        sse(&[start.clone(), delta(json!({}), json!("length"))]),
        sse(&[
            start.clone(),
            json!({ "error": { "message": "x" } }),
            stop.clone(),
        ]),
        sse(std::slice::from_ref(&start)) + "data: {broken\n\n" + &sse(std::slice::from_ref(&stop)),
    ] {
        let (_, scope) = cache.send(CHAT, first_turn(history.clone()));
        answer(&scope, "text/event-stream", &text).await;
        assert!(!restored(), "{text}");
    }
    let (_, scope) = cache.send(CHAT, first_turn(history.clone()));
    answer(&scope, "text/event-stream", &sse(&[start, stop])).await;
    assert!(restored());
}

const NODE: Caller = Caller {
    provider: "anthropic-compatible-x",
    model: "some-model",
    source: formats::CLAUDE,
    target: formats::CLAUDE,
    ..CHAT
};

fn claude_history() -> Value {
    json!({
        "thinking": { "type": "enabled" },
        "tools": [{ "name": "read" }],
        "messages": [
            { "role": "user", "content": "hi" },
            { "role": "assistant", "content": [
                { "type": "text", "text": "ok", "cache_control": { "type": "ephemeral" } },
                { "type": "tool_use", "id": "t1", "name": "read", "input": { "a": 1 } },
            ] },
            { "role": "user", "content": [{ "type": "tool_result", "tool_use_id": "t1", "content": "d" }] },
        ],
    })
}

fn claude_answer() -> String {
    let start = |index: usize, block: Value| json!({ "type": "content_block_start", "index": index, "content_block": block });
    let part = |index: usize, delta: Value| json!({ "type": "content_block_delta", "index": index, "delta": delta });
    sse(&[
        json!({ "type": "message_start", "message": {} }),
        start(
            0,
            json!({ "type": "thinking", "thinking": "", "signature": "" }),
        ),
        part(
            0,
            json!({ "type": "thinking_delta", "thinking": "because" }),
        ),
        part(0, json!({ "type": "signature_delta", "signature": SIGNED })),
        start(1, json!({ "type": "text", "text": "" })),
        part(1, json!({ "type": "text_delta", "text": "ok" })),
        start(2, json!({ "type": "redacted_thinking", "data": "hidden" })),
        start(
            3,
            json!({ "type": "tool_use", "id": "t1", "name": "read", "input": {} }),
        ),
        part(
            3,
            json!({ "type": "input_json_delta", "partial_json": "{\"a\":" }),
        ),
        part(
            3,
            json!({ "type": "input_json_delta", "partial_json": "1}" }),
        ),
        json!({ "type": "message_delta", "delta": { "stop_reason": "tool_use" } }),
        json!({ "type": "message_stop" }),
    ])
}

#[tokio::test]
async fn claude_blocks_return_to_their_positions() {
    let cache = cache("claude");
    let (_, scope) = cache.send(NODE, first_turn(claude_history()));
    answer(&scope, "text/event-stream", &claude_answer()).await;
    let (sent, _) = cache.send(NODE, claude_history());
    let content = &sent["messages"][1]["content"];
    assert_eq!(
        content[0],
        json!({ "type": "thinking", "thinking": "because", "signature": SIGNED })
    );
    assert_eq!(content[1]["type"], "text");
    assert_eq!(
        content[2],
        json!({ "type": "redacted_thinking", "data": "hidden" })
    );
    assert_eq!(content[3]["type"], "tool_use");

    let other = Caller {
        connection: "account-2",
        ..NODE
    };
    let (sent, _) = cache.send(other, claude_history());
    assert_eq!(sent["messages"], claude_history()["messages"]);
}

#[tokio::test]
async fn claude_blocks_from_another_provider_are_removed_whole() {
    let cache = cache("claude-foreign");
    let (_, scope) = cache.send(NODE, first_turn(claude_history()));
    answer(&scope, "text/event-stream", &claude_answer()).await;
    let mut body = claude_history();
    let content = body["messages"][1]["content"].as_array_mut().unwrap();
    content.insert(
        0,
        json!({ "type": "thinking", "thinking": "because", "signature": SIGNED }),
    );
    content.insert(1, json!({ "type": "thinking", "thinking": "unsigned" }));
    let other = Caller {
        provider: "anthropic-compatible-y",
        ..NODE
    };
    let (sent, _) = cache.send(other, body);
    assert_eq!(sent["messages"], claude_history()["messages"]);
}

/// A blob with the size and alphabet Codex uses.
fn codex_blob(fill: &str) -> String {
    // 73 bytes: the 57 fixed ones and one cipher block, unpadded.
    format!("gAAAA{}", fill.repeat(98 - 5))
}

const CODEX: Caller = Caller {
    provider: "codex",
    model: "gpt-5.6",
    source: formats::OPENAI_RESPONSES,
    target: formats::OPENAI_RESPONSES,
    ..CHAT
};

#[tokio::test]
async fn codex_keeps_only_reasoning_it_could_have_issued() {
    let cache = cache("codex-native");
    let own = codex_blob("a");
    let reasoning = |id: &str, value: &str, summary: Value| json!({ "type": "reasoning", "id": id, "encrypted_content": value, "summary": summary });
    let body = || {
        json!({ "input": [
            { "role": "user", "content": "hi" },
            reasoning("rs_1", &own, json!([])),
            reasoning("rs_2", "a-grok-blob", json!([])),
            reasoning("rs_3", "a-grok-blob", json!([{ "type": "summary_text", "text": "s" }])),
            reasoning("tco_4", &codex_blob("b"), json!([])),
            { "role": "assistant", "content": [{ "type": "output_text", "text": "ok" }], "signature": "x" },
        ] })
    };
    let (sent, scope) = cache.send(CODEX, body());
    assert_eq!(
        sent["input"],
        json!([
            { "role": "user", "content": "hi" },
            { "type": "reasoning", "encrypted_content": own, "summary": [] },
            { "type": "reasoning", "summary": [{ "type": "summary_text", "text": "s" }] },
            { "role": "assistant", "content": [{ "type": "output_text", "text": "ok" }] },
        ])
    );

    // One account refused it; the others still get it.
    responses::reject(&responses::sent_reasoning(&sent), &scope);
    let (sent, _) = cache.send(CODEX, body());
    assert!(!sent.to_string().contains(&own));
    let other = Caller {
        connection: "account-2",
        ..CODEX
    };
    assert!(cache.send(other, body()).0.to_string().contains(&own));
    let (sent, _) = {
        let scope = &mut cache.scope(other, &body()).without_history();
        let mut sent = body();
        responses::prepare(&mut sent, scope);
        (sent, ())
    };
    assert!(!sent.to_string().contains(&own));
}

#[tokio::test]
async fn a_translated_history_gets_its_reasoning_items_back() {
    let cache = cache("codex-translated");
    let caller = Caller {
        source: formats::OPENAI,
        ..CODEX
    };
    // The scope comes from the client's Chat body, the prepare step sees the
    // translated one.
    let send = |input: Value| {
        let mut scope = cache.scope(caller, &json!({ "messages": [] }));
        let mut body = json!({ "instructions": "be kind", "input": input });
        responses::prepare(&mut body, &mut scope);
        (body, scope)
    };
    let user = json!({ "role": "user", "content": [{ "type": "input_text", "text": "hi" }] });
    let call = |id: &str| json!({ "type": "function_call", "id": id, "call_id": "c1", "name": "read", "arguments": "{\"a\":1}" });
    let own = codex_blob("c");
    let (_, scope) = send(json!([user]));
    answer(
        &scope,
        "text/event-stream",
        &sse(&[
            json!({ "type": "response.output_item.done", "output_index": 0, "item":
                { "type": "reasoning", "id": "rs_1", "encrypted_content": own, "summary": [] } }),
            json!({ "type": "response.output_item.done", "output_index": 1, "item": call("fc_1") }),
            json!({ "type": "response.completed", "response": { "status": "completed", "output": [] } }),
        ]),
    )
    .await;

    let output = json!({ "type": "function_call_output", "call_id": "c1", "output": "d" });
    let bare = json!({ "type": "reasoning", "summary": [{ "type": "summary_text", "text": "s" }] });
    let (sent, _) = send(json!([user, bare, call("other"), output]));
    let restored = json!({ "type": "reasoning", "encrypted_content": own, "summary": [] });
    assert_eq!(
        sent["input"],
        json!([user, restored, call("other"), output])
    );
    // A call nobody answered is not a finished turn.
    let (sent, _) = send(json!([user, call("other")]));
    assert_eq!(sent["input"].as_array().unwrap().len(), 2);
}

#[test]
fn opaque_fields_leave_a_chat_message() {
    let mut message = json!({
        "role": "assistant", "content": "x", "signature": "s", "encrypted_content": "e",
        "reasoning": { "effort": "low", "signature": "s" },
        "reasoning_details": [{ "type": "reasoning.text", "text": "t", "signature": "s" }],
        "thinking_blocks": [],
        "tool_calls": [{ "id": "c1__thought__s", "function": { "name": "f", "thought_signature": "s" },
            "extra_content": { "google": { "thought_signature": "s" } } }],
    });
    clean_chat_message(&mut message);
    assert_eq!(
        message,
        json!({
            "role": "assistant", "content": "x", "reasoning": { "effort": "low" },
            "tool_calls": [{ "id": "c1", "function": { "name": "f" } }],
        })
    );
    // Unsigned details are ordinary text and stay.
    let plain = json!({ "role": "assistant", "reasoning_details": [{ "type": "reasoning.text", "text": "t" }] });
    let mut message = plain.clone();
    clean_chat_message(&mut message);
    assert_eq!(message, plain);
    for mut odd in [json!(null), json!("text"), json!([1])] {
        clean_chat_message(&mut odd);
    }
}
