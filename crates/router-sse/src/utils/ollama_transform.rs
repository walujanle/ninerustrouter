//! OpenAI chat output in Ollama's wire format, for `POST /v1/api/chat`.
//!
//! A stream becomes NDJSON: one line per text delta, one line with the complete
//! tool calls, then exactly one `done` line. A non-streaming completion becomes
//! a single object. The decode is incremental, so a multi-byte character split
//! across a chunk boundary survives.

use std::collections::BTreeMap;

use bytes::Bytes;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::executors::executor::ByteStream;
use crate::translator::concerns::primitives::js_truthy;

/// The fragments of one streamed tool call.
#[derive(Debug, Default)]
struct PendingToolCall {
    name: String,
    arguments: String,
}

fn message_line(model: &str, content: &Value, tool_calls: Option<Vec<Value>>, done: bool) -> Value {
    let mut message = json!({ "role": "assistant", "content": content });
    if let Some(calls) = tool_calls.filter(|calls| !calls.is_empty()) {
        message["tool_calls"] = Value::Array(calls);
    }
    json!({ "model": model, "message": message, "done": done })
}

/// Ollama sends arguments as an object, OpenAI as a JSON string.
fn tool_call(name: &str, arguments: &str) -> Value {
    let arguments = serde_json::from_str(arguments).unwrap_or_else(|_| json!({}));
    json!({ "function": { "name": name, "arguments": arguments } })
}

/// A non-streaming completion as one Ollama object.
pub fn completion_to_ollama(completion: &Value, model: &str) -> Value {
    let message = &completion["choices"][0]["message"];
    let calls = message["tool_calls"].as_array().map(|calls| {
        calls
            .iter()
            .map(|call| {
                let part = |key: &str| call["function"][key].as_str().unwrap_or("");
                tool_call(part("name"), part("arguments"))
            })
            .collect()
    });
    let content = json!(message["content"].as_str().unwrap_or(""));
    message_line(model, &content, calls, true)
}

/// Fold one `data:` payload in and return its text delta, if any.
fn text_delta(data: &str, pending: &mut BTreeMap<u64, PendingToolCall>) -> Option<Value> {
    let parsed: Value = serde_json::from_str(data).ok()?;
    let delta = &parsed["choices"][0]["delta"];
    for call in delta["tool_calls"].as_array().into_iter().flatten() {
        let entry = pending
            .entry(call["index"].as_u64().unwrap_or(0))
            .or_default();
        let part = |key: &str| call["function"][key].as_str().unwrap_or("");
        entry.name.push_str(part("name"));
        entry.arguments.push_str(part("arguments"));
    }
    Some(delta["content"].clone()).filter(js_truthy)
}

/// An OpenAI SSE stream as Ollama NDJSON.
pub fn transform_to_ollama(input: ByteStream, model: &str) -> ByteStream {
    let model = model.to_string();
    Box::pin(async_stream::stream! {
        let mut input = input;
        // Bytes after the last newline. A newline never falls inside a
        // multi-byte character, so whole lines always decode cleanly.
        let mut buffer: Vec<u8> = Vec::new();
        let mut pending: BTreeMap<u64, PendingToolCall> = BTreeMap::new();

        'read: while let Some(chunk) = input.next().await {
            let Ok(bytes) = chunk else { continue };
            buffer.extend_from_slice(&bytes);
            let Some(end) = buffer.iter().rposition(|b| *b == b'\n') else {
                continue;
            };
            let lines: Vec<u8> = buffer.drain(..=end).collect();
            for line in String::from_utf8_lossy(&lines).lines() {
                let Some(data) = line.strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data == "[DONE]" {
                    break 'read;
                }
                if let Some(text) = text_delta(data, &mut pending) {
                    let line = message_line(&model, &text, None, false);
                    yield Ok(Bytes::from(format!("{line}\n")));
                }
            }
        }

        let empty = json!("");
        if !pending.is_empty() {
            let calls = pending
                .values()
                .map(|call| tool_call(&call.name, &call.arguments))
                .collect();
            let line = message_line(&model, &empty, Some(calls), false);
            yield Ok(Bytes::from(format!("{line}\n")));
        }
        let line = message_line(&model, &empty, None, true);
        yield Ok(Bytes::from(format!("{line}\n")));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sse(value: Value) -> String {
        format!("data: {value}\n\n")
    }

    /// Feed raw byte chunks (not `&str` — a test needs to split a character
    /// across the boundary) and collect the whole NDJSON output.
    fn run_bytes(chunks: Vec<Vec<u8>>, model: &str) -> String {
        let input: ByteStream = Box::pin(futures::stream::iter(
            chunks
                .into_iter()
                .map(|c| Ok(Bytes::from(c)))
                .collect::<Vec<_>>(),
        ));
        let mut stream = transform_to_ollama(input, model);
        let mut out = Vec::new();
        futures::executor::block_on(async {
            while let Some(Ok(bytes)) = stream.next().await {
                out.extend_from_slice(&bytes);
            }
        });
        String::from_utf8(out).unwrap()
    }

    fn run(chunks: &[&str], model: &str) -> String {
        run_bytes(
            chunks.iter().map(|c| c.as_bytes().to_vec()).collect(),
            model,
        )
    }

    #[test]
    fn content_becomes_ndjson_then_a_done_line() {
        let first = sse(json!({"choices":[{"delta":{"role":"assistant","content":"Hi"}}]}));
        let second = sse(json!({"choices":[{"delta":{},"finish_reason":"stop"}]}));
        let out = run(&[&first, &second], "llama3.2");
        let lines: Vec<Value> = out
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            lines[0],
            json!({"model":"llama3.2","message":{"role":"assistant","content":"Hi"},"done":false})
        );
        assert_eq!(
            lines[1],
            json!({"model":"llama3.2","message":{"role":"assistant","content":""},"done":true})
        );
        assert_eq!(lines.len(), 2, "{out}");
    }

    #[test]
    fn done_sentinel_ends_the_reply_with_one_done_line() {
        let chunk = format!(
            "data: [DONE]\n{}",
            sse(json!({"choices":[{"delta":{"content":"ignored"}}]}))
        );
        let out = run(&[&chunk], "m");
        assert_eq!(out.lines().count(), 1, "{out}");
        assert!(out.contains("\"done\":true"));
        assert!(!out.contains("ignored"));
    }

    #[test]
    fn a_completion_becomes_one_object() {
        let completion = json!({"choices":[{"message":{"content":null,"tool_calls":[
            {"function":{"name":"now","arguments":"{\"tz\":\"UTC\"}"}}
        ]}}]});
        assert_eq!(
            completion_to_ollama(&completion, "m"),
            json!({"model":"m","message":{"role":"assistant","content":"","tool_calls":[
                {"function":{"name":"now","arguments":{"tz":"UTC"}}}
            ]},"done":true})
        );
        let text = completion_to_ollama(&json!({"choices":[{"message":{"content":"Hi"}}]}), "m");
        assert_eq!(text["message"], json!({"role":"assistant","content":"Hi"}));
    }

    #[test]
    fn tool_calls_accumulate_across_chunks_and_flush_once() {
        let first = sse(json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"function":{"name":"get_","arguments":"{\"a\":"}}
        ]}}]}));
        let second = sse(json!({"choices":[{"delta":{"tool_calls":[
            {"index":0,"function":{"name":"weather","arguments":"1}"}}
        ]},"finish_reason":"tool_calls"}]}));
        let out = run(&[&first, &second], "m");
        // The done line is last.
        let flushed: Value = serde_json::from_str(out.lines().rev().nth(1).unwrap()).unwrap();
        assert_eq!(
            flushed,
            json!({
                "model":"m",
                "message":{"role":"assistant","content":"","tool_calls":[
                    {"function":{"name":"get_weather","arguments":{"a":1}}}
                ]},
                "done":false,
            })
        );
    }

    #[test]
    fn a_split_character_survives_a_chunk_boundary() {
        // `é` is the two bytes `c3 a9`; split the frame between them.
        let chunk1 = b"data: {\"choices\":[{\"delta\":{\"content\":\"h\xc3".to_vec();
        let chunk2 = b"\xa9llo\"}}]}\n".to_vec();
        let out = run_bytes(vec![chunk1, chunk2], "m");
        assert!(out.contains("héllo"), "{out}");
    }
}
