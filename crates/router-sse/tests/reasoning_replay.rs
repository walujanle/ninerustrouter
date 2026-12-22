//! Reasoning replay through the real pipeline and the real Codex executor,
//! against a local server.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use router_db::Db;
use router_db::repos::thinking::ThinkingStore;
use router_sse::credentials::Credentials;
use router_sse::executors::codex::CodexExecutor;
use router_sse::executors::executor::{ExecuteRequest, Executor};
use router_sse::executors::http::ProxyOptions;
use router_sse::handlers::chat::{ChatRequest, handle_chat};
use router_sse::handlers::chat_core::{ChatBody, ChatResult};
use router_sse::services::thinking_replay::{ReasoningScope, ScopeInput};
use router_sse::translator::formats;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Answers each request with the next `(status, content type, body)` and keeps
/// the request bodies.
async fn upstream(
    replies: Vec<(&'static str, &'static str, String)>,
) -> (String, Arc<Mutex<Vec<Value>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let seen: Arc<Mutex<Vec<Value>>> = Arc::default();
    let bodies = Arc::clone(&seen);
    tokio::spawn(async move {
        for (status, kind, reply) in replies {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
                let n = socket.read(&mut chunk).await.unwrap();
                raw.extend_from_slice(&chunk[..n]);
                let end = raw.windows(4).position(|w| w == b"\r\n\r\n");
                let body = end.map(|at| serde_json::from_slice::<Value>(&raw[at + 4..]));
                if let Some(Ok(body)) = body {
                    break body;
                }
            };
            bodies.lock().unwrap().push(body);
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (base, seen)
}

/// A data directory with an empty database, removed when the test ends.
struct Data {
    dir: std::path::PathBuf,
    db: Db,
}

impl Data {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("nrr-replay-{name}-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("db")).unwrap();
        let db = Db::open(dir.join("db/data.sqlite"), 2).unwrap();
        db.with_conn(router_db::migrations::ensure_schema).unwrap();
        Self { dir, db }
    }
}

impl Drop for Data {
    fn drop(&mut self) {
        self.db.close();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn read_all(result: ChatResult) -> String {
    use futures::StreamExt;
    match result.body {
        ChatBody::Json(text) => text,
        ChatBody::Bytes(bytes) => String::from_utf8(bytes).unwrap(),
        ChatBody::Stream(mut stream) => {
            let mut out = Vec::new();
            while let Some(chunk) = stream.next().await {
                out.extend_from_slice(&chunk.unwrap());
            }
            String::from_utf8(out).unwrap()
        }
    }
}

#[tokio::test]
async fn a_client_that_drops_signatures_still_continues_its_conversation() {
    let first = [
        json!({"choices": [{"index": 0, "delta": {"reasoning_signature": "sig-1"}}]}),
        json!({"choices": [{"index": 0, "delta": {"content": "hello"}, "finish_reason": "stop"}]}),
    ]
    .map(|event| format!("data: {event}\n\n"))
    .concat()
        + "data: [DONE]\n\n";
    let plain =
        json!({"choices": [{"index": 0, "message": {"role": "assistant", "content": "ok"}, "finish_reason": "stop"}]})
            .to_string();
    let (base, seen) = upstream(vec![
        ("200 OK", "text/event-stream", first),
        ("200 OK", "application/json", plain.clone()),
        ("200 OK", "application/json", plain),
    ])
    .await;

    let data = Data::new("chat");
    let id = "openai-compatible-chat-node";
    let node = json!({"id": id, "type": "openai-compatible", "name": "node", "prefix": "node",
                      "apiType": "chat", "baseUrl": base});
    let connection = json!({"provider": id, "authType": "apikey", "name": "node", "apiKey": "k",
        "isActive": true,
        "providerSpecificData": {"prefix": "node", "apiType": "chat", "baseUrl": base}});
    data.db
        .write(|tx| {
            router_db::repos::settings::update_settings(tx, json!({"requireApiKey": false}))?;
            router_db::repos::nodes::create_provider_node(tx, &node)?;
            router_db::repos::connections::create_provider_connection(tx, &connection)
        })
        .unwrap();

    let send = async |session: &str, stream: bool, messages: Value| {
        let headers = HashMap::from([("x-session-id".to_string(), session.to_string())]);
        let request = ChatRequest {
            body: json!({"model": "node/some-model", "stream": stream, "messages": messages}),
            headers: &headers,
            endpoint: Some("/v1/chat/completions"),
            api_key: None,
            allowed_models: None,
        };
        read_all(handle_chat(&data.db, request).await).await
    };
    let start = json!({"role": "user", "content": "hi"});
    let text = send("one", true, json!([start])).await;
    assert!(text.contains("hello"), "{text}");
    let next = json!([start, {"role": "assistant", "content": "hello"}, {"role": "user", "content": "more"}]);
    send("one", false, next.clone()).await;
    send("two", false, next).await;

    let seen = seen.lock().unwrap();
    assert_eq!(seen[1]["messages"][1]["reasoning_signature"], "sig-1");
    assert!(seen[2]["messages"][1]["reasoning_signature"].is_null());
}

#[tokio::test]
async fn codex_retries_once_without_reasoning_it_refuses() {
    let refusal =
        json!({"error": {"message": "The encrypted content gAAA could not be verified."}});
    let in_stream =
        json!({"type": "error", "error": {"code": "invalid_encrypted_content", "message": "x"}});
    let done =
        json!({"type": "response.completed", "response": {"status": "completed", "output": []}});
    let sse = |event: &Value| format!("data: {event}\n\n");
    let (base, seen) = upstream(vec![
        ("400 Bad Request", "application/json", refusal.to_string()),
        ("200 OK", "text/event-stream", sse(&done)),
        ("200 OK", "text/event-stream", sse(&done)),
        ("200 OK", "text/event-stream", sse(&in_stream)),
        ("200 OK", "text/event-stream", sse(&in_stream)),
    ])
    .await;

    let data = Data::new("codex");
    let store = Arc::new(ThinkingStore::new(data.db.clone()));
    let credentials = Credentials {
        access_token: Some("token".into()),
        runtime_transport: serde_json::from_value(json!({"baseUrl": base})).unwrap(),
        ..Default::default()
    };
    let headers = HashMap::from([("x-session-id".to_string(), "one".to_string())]);
    let send = async |fill: &str| {
        let blob = format!("gAAAA{}", fill.repeat(93));
        let body = json!({"model": "gpt-5.6", "input": [
            {"role": "user", "content": [{"type": "input_text", "text": "hi"}]},
            {"type": "reasoning", "encrypted_content": blob, "summary": []},
            {"role": "assistant", "content": [{"type": "output_text", "text": "ok"}]},
            {"role": "user", "content": [{"type": "input_text", "text": "more"}]},
        ]});
        let scope = ReasoningScope::new(ScopeInput {
            store: Some(Arc::clone(&store)),
            provider: "codex",
            model: "gpt-5.6",
            connection_id: Some("account-1"),
            credentials: &credentials,
            headers: &headers,
            body: &body,
            api_key: None,
            source_format: formats::OPENAI_RESPONSES,
            target_format: formats::OPENAI_RESPONSES,
            account_changed: false,
        });
        let mut request =
            ExecuteRequest::new("gpt-5.6", body, true, &credentials, ProxyOptions::default());
        request.reasoning = Some(&scope);
        let response = CodexExecutor::new().execute(request).await.unwrap();
        (response.status, response.text().await.unwrap())
    };
    let carried = |index: usize| seen.lock().unwrap()[index].to_string().contains("gAAAA");

    assert_eq!(send("a").await.0, 200);
    assert!(carried(0) && !carried(1));
    // The refusal is remembered, so the next turn does not repeat it.
    assert_eq!(send("a").await.0, 200);
    assert!(!carried(2));
    // A refusal inside a 200 stream is handled too, and only once.
    let (status, text) = send("b").await;
    assert!(carried(3) && !carried(4));
    assert_eq!(status, 400);
    assert!(text.contains("invalid_encrypted_content"), "{text}");
    assert_eq!(seen.lock().unwrap().len(), 5);
}
