//! Fold a Responses-API SSE stream back into one `response` object.
//!
//! Used when the client asked for JSON but the provider forced streaming (Codex
//! does). Only four event types carry state: `response.created` seeds the id and
//! creation time, `response.output_item.done` accumulates output items by
//! `output_index`, `response.completed`/`response.done` closes the stream and
//! carries usage, and `response.failed` marks it failed.
//!
//! The output array is dense: every index from 0 to the highest seen is filled,
//! and a gap becomes an empty assistant message.

use std::collections::BTreeMap;
use std::io;

use futures::StreamExt;
use serde::Deserialize;
use serde_json::{Map, Value, json, value::RawValue};

use crate::executors::executor::ByteStream;
use crate::utils::sse::MAX_SSE_RECORD_BYTES;
use crate::utils::stream_helpers::random_base36;

// The dense array fills gaps. Bound the expansion before storing any index.
const MAX_OUTPUT_ITEMS: i64 = 4096;

/// `EMPTY_RESPONSE`.
fn empty_usage() -> Value {
    json!({"input_tokens": 0, "output_tokens": 0, "total_tokens": 0})
}

struct State {
    response_id: String,
    created: i64,
    status: &'static str,
    usage: Value,
    items: BTreeMap<i64, Value>,
    terminal_output: Vec<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Event<'a> {
    #[serde(borrow)]
    response: Option<&'a RawValue>,
    output_index: Value,
    item: Value,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Response<'a> {
    id: Value,
    created_at: Value,
    usage: Value,
    #[serde(borrow)]
    output: Option<&'a RawValue>,
}

/// `processSSEMessage(msg, state)`.
fn process_message(msg: &str, state: &mut State) -> io::Result<()> {
    if msg.trim().is_empty() {
        return Ok(());
    }

    // `/^event:\s*(.+)$/m` and `/^data:\s*(.+)$/m`: the first line of each kind.
    let mut event_type: Option<&str> = None;
    let mut data_str: Option<&str> = None;
    for line in msg.lines() {
        if event_type.is_none()
            && let Some(rest) = line.strip_prefix("event:")
        {
            event_type = Some(rest.trim());
        }
        if data_str.is_none()
            && let Some(rest) = line.strip_prefix("data:")
        {
            data_str = Some(rest.trim());
        }
    }
    let (Some(event_type), Some(data_str)) = (event_type, data_str) else {
        return Ok(());
    };
    if !matches!(
        event_type,
        "response.created"
            | "response.output_item.done"
            | "response.completed"
            | "response.done"
            | "response.failed"
            | "response.incomplete"
    ) || data_str == "[DONE]"
    {
        return Ok(());
    }
    let Ok(event) = serde_json::from_str::<Event<'_>>(data_str) else {
        return Ok(());
    };

    match event_type {
        "response.created" => {
            if let Some(response) = event
                .response
                .and_then(|r| serde_json::from_str::<Response<'_>>(r.get()).ok())
            {
                if let Value::String(id) = response.id {
                    state.response_id = id;
                }
                state.created = response.created_at.as_i64().unwrap_or(state.created);
            }
        }
        "response.output_item.done" => {
            let index = if event.output_index.is_null() {
                0
            } else {
                event
                    .output_index
                    .as_i64()
                    .filter(|i| (0..MAX_OUTPUT_ITEMS).contains(i))
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "invalid Responses output index")
                    })?
            };
            state.items.insert(index, event.item);
        }
        "response.completed" | "response.done" | "response.incomplete" => {
            state.status = if event_type == "response.incomplete" {
                "incomplete"
            } else {
                "completed"
            };
            if let Some(response) = event
                .response
                .and_then(|r| serde_json::from_str::<Response<'_>>(r.get()).ok())
            {
                if state.response_id.is_empty()
                    && let Value::String(id) = response.id
                {
                    state.response_id = id;
                }
                state.created = response.created_at.as_i64().unwrap_or(state.created);
                if let Value::Object(mut usage) = response.usage {
                    for key in ["input_tokens", "output_tokens", "total_tokens"] {
                        if usage.get(key).and_then(Value::as_i64).is_none() {
                            usage.insert(key.into(), json!(0));
                        }
                    }
                    state.usage = Value::Object(usage);
                }
                if state.items.is_empty()
                    && let Some(output) = response
                        .output
                        .and_then(|r| serde_json::from_str(r.get()).ok())
                {
                    state.terminal_output = output;
                }
            }
        }
        "response.failed" => {
            state.status = "failed";
        }
        _ => {}
    }
    Ok(())
}

/// Fold the stream into one JSON object.
///
/// Only the unfinished event and the assembled output survive between chunks.
pub async fn convert_responses_stream_to_json(mut stream: ByteStream) -> io::Result<Value> {
    let mut state = State {
        response_id: String::new(),
        created: router_db::time::now_ms() / 1000,
        status: "in_progress",
        usage: empty_usage(),
        items: BTreeMap::new(),
        terminal_output: Vec::new(),
    };

    let mut bytes = Vec::new();
    while let Some(chunk) = tokio::time::timeout(
        crate::runtime_config::RESPONSES_JSON_IDLE_TIMEOUT,
        stream.next(),
    )
    .await
    .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "upstream Responses stream stalled"))?
    {
        let chunk = chunk?;
        // A separator that straddles two chunks can begin up to three bytes
        // before the new one.
        let scan_from = bytes.len().saturating_sub(3);
        bytes.extend_from_slice(&chunk);
        let mut consumed = 0;
        let mut scan = scan_from;
        while scan < bytes.len() {
            let rest = &bytes[scan..];
            let separator_len = if rest.starts_with(b"\n\n") {
                2
            } else if rest.starts_with(b"\r\n\r\n") {
                4
            } else {
                scan += 1;
                continue;
            };
            process_event(&bytes[consumed..scan], &mut state)?;
            consumed = scan + separator_len;
            scan = consumed;
        }
        bytes.drain(..consumed);
        // A split CRLF separator may account for the final three bytes.
        if bytes.len() > MAX_SSE_RECORD_BYTES + 3 {
            return Err(oversized_event());
        }
    }
    process_event(&bytes, &mut state)?;

    let mut output = std::mem::take(&mut state.terminal_output);
    let max_index = state.items.keys().next_back().copied().unwrap_or(-1);
    if max_index >= 0 {
        output.clear();
    }
    for i in 0..=max_index {
        output.push(
            state
                .items
                .remove(&i)
                .unwrap_or_else(|| json!({"type": "message", "content": [], "role": "assistant"})),
        );
    }

    let id = if state.response_id.is_empty() {
        format!("resp_{}_{}", router_db::time::now_ms(), random_base36(6))
    } else {
        state.response_id
    };
    let status = state.status;

    let mut result = Map::new();
    result.insert("id".into(), json!(id));
    result.insert("object".into(), json!("response"));
    result.insert("created_at".into(), json!(state.created));
    result.insert("status".into(), json!(status));
    result.insert("output".into(), Value::Array(output));
    result.insert("usage".into(), state.usage);
    Ok(Value::Object(result))
}

fn process_event(bytes: &[u8], state: &mut State) -> io::Result<()> {
    if bytes.len() > MAX_SSE_RECORD_BYTES {
        return Err(oversized_event());
    }
    process_message(&String::from_utf8_lossy(bytes), state)
}

fn oversized_event() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "upstream Responses event exceeds 16 MiB",
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use bytes::Bytes;

    fn sse(body: &str) -> ByteStream {
        Box::pin(futures::stream::iter(vec![Ok(Bytes::from(
            body.to_string(),
        ))]))
    }

    #[tokio::test]
    async fn folds_events_into_a_dense_response_object() {
        let body = concat!(
            "event: response.created\n",
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\",\"created_at\":42}}\n\n",
            "event: response.output_item.done\n",
            "data: {\"output_index\":1,\"item\":{\"type\":\"message\",\"content\":[]}}\n\n",
            "event: response.completed\n",
            "data: {\"response\":{\"usage\":{\"input_tokens\":7,\"output_tokens\":3,\"total_tokens\":10}}}\n\n",
            "data: [DONE]\n\n",
        );
        let out = convert_responses_stream_to_json(sse(body)).await.unwrap();
        assert_eq!(out["id"], json!("resp_1"));
        assert_eq!(out["created_at"], json!(42));
        assert_eq!(out["status"], json!("completed"));
        assert_eq!(out["usage"]["input_tokens"], json!(7));
        let output = out["output"].as_array().unwrap();
        assert_eq!(output.len(), 2, "index 0 is a synthesized empty message");
        assert_eq!(output[0]["role"], json!("assistant"));
        assert_eq!(output[1]["type"], json!("message"));
    }

    #[tokio::test]
    async fn a_failed_stream_reports_failed() {
        let body = "event: response.failed\ndata: {\"type\":\"response.failed\"}\n\n";
        let out = convert_responses_stream_to_json(sse(body)).await.unwrap();
        assert_eq!(out["status"], json!("failed"));
        assert_eq!(out["output"].as_array().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn split_crlf_events_keep_terminal_output_and_cache_usage() {
        let payload = concat!(
            "event: response.output_text.delta\r\ndata: {\"delta\":\"ignored\"}\r\n\r\n",
            "event: response.completed\r\ndata: ",
            r#"{"response":{"id":"r","output":[{"type":"message","content":[{"type":"output_text","text":"héllo"}]}],"usage":{"input_tokens":1800,"output_tokens":20,"total_tokens":1820,"input_tokens_details":{"cached_tokens":1500}}}}"#,
            "\r\n\r\n"
        );
        let chunks = payload
            .bytes()
            .map(|byte| Ok(Bytes::copy_from_slice(&[byte])));
        let out = convert_responses_stream_to_json(Box::pin(futures::stream::iter(chunks)))
            .await
            .unwrap();
        assert_eq!(out["id"], "r");
        assert_eq!(out["usage"]["input_tokens"], 1800);
        assert_eq!(out["usage"]["input_tokens_details"]["cached_tokens"], 1500);
        assert_eq!(out["output"][0]["content"][0]["text"], "héllo");
    }

    #[tokio::test]
    async fn an_out_of_range_index_cannot_expand_the_response() {
        let body =
            "event: response.output_item.done\ndata: {\"output_index\":4096,\"item\":{}}\n\n";
        let error = convert_responses_stream_to_json(sse(body))
            .await
            .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
