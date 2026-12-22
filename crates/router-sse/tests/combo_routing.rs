//! Which provider a multimodal request reaches when combos nest.
//!
//! These run the real `handle_chat` against a local server, because the order is
//! decided by three layers together: the combo expansion, the deferred last
//! resorts and the account loop.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use router_db::Db;
use router_sse::handlers::chat::{ChatRequest, handle_chat};
use router_sse::handlers::chat_core::{ChatBody, ChatResult};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const PRIMARY: &str = "primary/gemini-4-hydrogen";
const SECOND: &str = "second/gemini-4-hydrogen";
const BACKUP: &str = "backup/gemini-4-hydrogen";
const TEXT: &str = "plain/deepseek-chat";
const OTHER: &str = "other/deepseek-chat";

/// Provider prefixes in the order they were called, with the body each got.
type Calls = Arc<Mutex<Vec<(String, Value)>>>;

/// Answers `/<prefix>/v1/chat/completions`. A prefix in `down` gets a 400, one
/// in `empty` a 200 with nothing in it.
async fn upstream(down: Vec<&'static str>, empty: Vec<&'static str>) -> (String, Calls) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let calls: Calls = Arc::default();
    let seen = Arc::clone(&calls);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut raw = Vec::new();
            let mut chunk = [0u8; 4096];
            let (head_end, length) = loop {
                let n = socket.read(&mut chunk).await.unwrap();
                raw.extend_from_slice(&chunk[..n]);
                if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
                    let length = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .map_or(0, |v| v.parse::<usize>().unwrap());
                    break (at + 4, length);
                }
            };
            while raw.len() < head_end + length {
                let n = socket.read(&mut chunk).await.unwrap();
                raw.extend_from_slice(&chunk[..n]);
            }
            let path = String::from_utf8_lossy(&raw[..head_end]).to_string();
            let prefix = path.split('/').nth(1).unwrap().to_string();
            let body = serde_json::from_slice(&raw[head_end..]).unwrap();
            let (status, reply) = if down.contains(&prefix.as_str()) {
                (
                    "400 Bad Request",
                    json!({"error": {"message": "unsupported"}}),
                )
            } else if empty.contains(&prefix.as_str()) {
                ("200 OK", json!({"choices": []}))
            } else {
                let message = json!({"role": "assistant", "content": prefix});
                let choice = json!({"index": 0, "message": message, "finish_reason": "stop"});
                let usage = json!({"prompt_tokens": 7, "completion_tokens": 3});
                (
                    "200 OK",
                    json!({"id": "c", "choices": [choice], "usage": usage}),
                )
            };
            seen.lock().unwrap().push((prefix, body));
            let reply = reply.to_string();
            let response = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (base, calls)
}

struct Setup {
    combos: Value,
    settings: Value,
    down: Vec<&'static str>,
    empty: Vec<&'static str>,
}

impl Setup {
    fn new(combos: Value) -> Self {
        Self {
            combos,
            settings: json!({}),
            down: vec![],
            empty: vec![],
        }
    }
    fn down(mut self, prefixes: &[&'static str]) -> Self {
        self.down = prefixes.to_vec();
        self
    }
    fn empty(mut self, prefixes: &[&'static str]) -> Self {
        self.empty = prefixes.to_vec();
        self
    }
    fn fusion(mut self, names: &[&str]) -> Self {
        let strategies: serde_json::Map<String, Value> = names
            .iter()
            .map(|n| (n.to_string(), json!({"fallbackStrategy": "fusion"})))
            .collect();
        self.settings["comboStrategies"] = Value::Object(strategies);
        self
    }

    async fn start(self) -> Server {
        let (base, calls) = upstream(self.down, self.empty).await;
        let db = Db::open(":memory:", 1).unwrap();
        db.with_conn(router_db::migrations::ensure_schema).unwrap();
        let mut settings = json!({"requireApiKey": false,
            "capacityAdapter": {"audioInput": {"enabled": true, "models": [BACKUP]}}});
        for (key, value) in self.settings.as_object().unwrap() {
            settings[key] = value.clone();
        }
        db.write(|tx| router_db::repos::settings::update_settings(tx, settings.clone()))
            .unwrap();
        for prefix in ["primary", "second", "backup", "plain", "other"] {
            let id = format!("openai-compatible-chat-{prefix}");
            let base = format!("{base}/{prefix}/v1");
            let node = json!({"id": id, "type": "openai-compatible", "name": prefix,
                              "prefix": prefix, "apiType": "chat", "baseUrl": base});
            let connection = json!({"provider": id, "authType": "apikey", "name": prefix,
                "apiKey": "k", "isActive": true,
                "providerSpecificData": {"prefix": prefix, "apiType": "chat", "baseUrl": base}});
            db.write(|tx| {
                router_db::repos::nodes::create_provider_node(tx, &node)?;
                router_db::repos::connections::create_provider_connection(tx, &connection)
            })
            .unwrap();
        }
        for (name, models) in self.combos.as_object().unwrap() {
            let combo = json!({"name": name, "models": models});
            db.write(|tx| router_db::repos::combos::create_combo(tx, &combo))
                .unwrap();
        }
        Server { db, calls }
    }

    async fn send(self, content: Value) -> (ChatResult, Vec<String>, Calls) {
        let server = self.start().await;
        let result = server.send(content).await;
        let seen = server.seen();
        (result, seen, server.calls)
    }
}

struct Server {
    db: Db,
    calls: Calls,
}

impl Server {
    async fn send(&self, content: Value) -> ChatResult {
        handle_chat(
            &self.db,
            ChatRequest {
                body: json!({"model": "main", "stream": false,
                             "messages": [{"role": "user", "content": content}]}),
                headers: &HashMap::new(),
                endpoint: Some("/v1/chat/completions"),
                api_key: None,
                allowed_models: None,
            },
        )
        .await
    }
    fn seen(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        calls.iter().map(|(prefix, _)| prefix.clone()).collect()
    }
}

fn audio() -> Value {
    json!([{"type": "input_audio", "input_audio": {"data": "AA==", "format": "wav"}}])
}

fn answered_by(result: &ChatResult) -> String {
    let ChatBody::Json(text) = &result.body else {
        panic!("expected JSON, got {:?}", result.body)
    };
    let body: Value = serde_json::from_str(text).unwrap();
    body["choices"][0]["message"]["content"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[tokio::test]
async fn a_capable_nested_combo_beats_a_direct_sibling_and_the_adapter() {
    let combos = json!({"main": ["outer", BACKUP], "outer": ["pool"], "pool": [PRIMARY]});
    let (result, seen, _) = Setup::new(combos).send(audio()).await;
    assert_eq!(answered_by(&result), "primary");
    assert_eq!(seen, ["primary"]);
}

#[tokio::test]
async fn a_whole_reply_is_recorded_once() {
    let server = Setup::new(json!({"main": [TEXT]})).start().await;
    server.send(json!("hi")).await;
    let rows: Vec<(i64, i64)> = server
        .db
        .with_conn(|conn| {
            let mut stmt =
                conn.prepare("SELECT promptTokens, completionTokens FROM usageHistory")?;
            let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .unwrap();
    assert_eq!(rows, [(7, 3)]);
}

#[tokio::test]
async fn nested_round_robin_still_rotates_for_media() {
    let mut setup = Setup::new(json!({"main": ["rr", BACKUP], "rr": [PRIMARY, SECOND]}));
    setup.settings = json!({"comboStrategies": {"rr": {"fallbackStrategy": "round-robin"}}});
    let server = setup.start().await;
    server.send(audio()).await;
    server.send(audio()).await;
    assert_eq!(server.seen(), ["primary", "second"]);
}

#[tokio::test]
async fn a_capable_sibling_goes_before_a_nested_text_only_member() {
    let combos = json!({"main": ["pool", BACKUP], "pool": [PRIMARY, TEXT]});
    let (result, seen, calls) = Setup::new(combos).down(&["primary"]).send(audio()).await;
    assert_eq!(answered_by(&result), "backup");
    assert_eq!(seen, ["primary", "backup"]);
    assert_eq!(
        calls.lock().unwrap()[1].1["messages"][0]["content"],
        audio()
    );
}

#[tokio::test]
async fn an_empty_nested_answer_moves_on_to_the_sibling() {
    let combos = json!({"main": ["pool", BACKUP], "pool": [PRIMARY, TEXT]});
    let (result, seen, _) = Setup::new(combos).empty(&["primary"]).send(audio()).await;
    assert_eq!(answered_by(&result), "backup");
    assert_eq!(seen, ["primary", "backup"]);
}

#[tokio::test]
async fn the_nested_last_resort_still_runs_when_nothing_else_answers() {
    let combos = json!({"main": ["pool", BACKUP], "pool": [PRIMARY, TEXT]});
    let setup = Setup::new(combos).down(&["primary", "backup"]);
    let (result, seen, _) = setup.send(audio()).await;
    assert_eq!(answered_by(&result), "plain");
    assert_eq!(seen, ["primary", "backup", "plain"]);
}

#[tokio::test]
async fn the_deepest_last_resort_runs_first() {
    let combos = json!({"main": ["outer", BACKUP], "outer": ["pool", OTHER],
                        "pool": [PRIMARY, TEXT]});
    let setup = Setup::new(combos).down(&["primary", "backup", "plain"]);
    let (result, seen, _) = setup.send(audio()).await;
    assert_eq!(answered_by(&result), "other");
    assert_eq!(seen, ["primary", "backup", "plain", "other"]);
}

#[tokio::test]
async fn a_text_only_fusion_member_waits_for_the_capable_sibling() {
    let combos = json!({"main": ["pool", BACKUP], "pool": [PRIMARY, TEXT]});
    let setup = Setup::new(combos.clone())
        .fusion(&["pool"])
        .down(&["primary"]);
    let (result, seen, _) = setup.send(audio()).await;
    assert_eq!(answered_by(&result), "backup");
    assert_eq!(seen, ["primary", "backup"]);

    let setup = Setup::new(combos)
        .fusion(&["pool"])
        .down(&["primary", "backup"]);
    let (result, seen, _) = setup.send(audio()).await;
    assert_eq!(answered_by(&result), "plain");
    assert_eq!(seen, ["primary", "backup", "plain"]);
}

#[tokio::test]
async fn a_fusion_child_defers_its_last_resort_once() {
    let combos = json!({"main": ["outer", BACKUP], "outer": ["pool"],
                        "pool": ["inner", SECOND], "inner": [PRIMARY, TEXT]});
    let setup = Setup::new(combos)
        .fusion(&["pool"])
        .down(&["primary", "second", "backup"]);
    let (result, mut seen, _) = setup.send(audio()).await;
    seen[..2].sort();
    assert_eq!(answered_by(&result), "plain");
    assert_eq!(seen, ["primary", "second", "backup", "plain"]);
}

#[tokio::test]
async fn nested_fusion_panels_keep_both_levels_of_last_resorts() {
    let combos = json!({"main": ["outer", BACKUP], "outer": ["pool"],
                        "pool": ["inner", OTHER], "inner": [PRIMARY, TEXT]});
    let setup = Setup::new(combos)
        .fusion(&["outer", "pool"])
        .down(&["primary", "backup", "plain"]);
    let (result, seen, _) = setup.send(audio()).await;
    assert_eq!(answered_by(&result), "other");
    assert_eq!(seen, ["primary", "backup", "plain", "other"]);
}

#[tokio::test]
async fn a_back_edge_is_skipped_without_losing_the_other_member() {
    let combos = json!({"main": ["pool", BACKUP], "pool": ["main", PRIMARY]});
    let (result, seen, _) = Setup::new(combos).send(audio()).await;
    assert_eq!(answered_by(&result), "primary");
    assert_eq!(seen, ["primary"]);
}

#[tokio::test]
async fn the_adapter_steps_in_only_when_no_leaf_fits() {
    let combos = json!({"main": ["pool"], "pool": [TEXT]});
    let (result, seen, _) = Setup::new(combos.clone()).send(audio()).await;
    assert_eq!(answered_by(&result), "backup");
    assert_eq!(seen, ["backup"]);

    let (_, seen, _) = Setup::new(combos).send(json!("hello")).await;
    assert_eq!(seen, ["plain"], "text routing is untouched");
}
