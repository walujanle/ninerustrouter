//! OpenAI Responses API helpers.
//!
//! `convertResponsesApiFormat` is the one entry point: it flattens the
//! Responses shape (`input[]` + `instructions`) into chat-completions
//! `messages[]`, grouping assistant `tool_calls` and deferring their
//! `function_call_output` results until the assistant turn is flushed.
//!
//! Two details are easy to get wrong. An empty `input[]` gets a placeholder
//! user message rather than an empty `messages[]`, because every upstream
//! rejects the latter. And `{ role, content: undefined }` is not `{ role,
//! content: null }` in JS — `JSON.stringify` drops the key — so a message with
//! no content must omit `content` entirely, not write `null`.

use serde_json::{Value, json};

use crate::translator::concerns::primitives::js_string;
use crate::translator::schema::{responses_item, role};

/// `normalizeResponsesInput(input)`: a string becomes one user message, an
/// empty array becomes a placeholder user message, `None` for anything else.
pub fn normalize_responses_input(input: Option<&Value>) -> Option<Vec<Value>> {
    match input {
        Some(Value::String(s)) => {
            let text = if s.trim().is_empty() {
                "..."
            } else {
                s.as_str()
            };
            Some(vec![json!({
                "type": responses_item::MESSAGE,
                "role": role::USER,
                "content": [{"type": responses_item::INPUT_TEXT, "text": text}],
            })])
        }
        Some(Value::Array(items)) => {
            if items.is_empty() {
                // An empty `input[]` would produce `messages: []`, which all
                // providers reject.
                Some(vec![json!({
                    "type": responses_item::MESSAGE,
                    "role": role::USER,
                    "content": [{"type": responses_item::INPUT_TEXT, "text": "..."}],
                })])
            } else {
                Some(items.clone())
            }
        }
        _ => None,
    }
}

/// Strict Responses upstreams reject overlong call ids with
/// `InputValidationError`.
pub const MAX_RESPONSES_CALL_ID_LEN: usize = 64;

/// `clampResponsesCallId(id)`. A per-process sequence keeps same-millisecond
/// fallback ids unique so `function_call` ↔ `function_call_output` correlation
/// never collides; `now_ms` is passed in so this stays testable without a clock.
pub fn clamp_responses_call_id(id: Option<&Value>, now_ms: i64, seq: u64) -> String {
    match id.and_then(Value::as_str) {
        Some(s) if !s.is_empty() => {
            let mut end = s.len().min(MAX_RESPONSES_CALL_ID_LEN);
            while !s.is_char_boundary(end) {
                end -= 1;
            }
            s[..end].to_string()
        }
        _ => format!("call_{now_ms}_{seq}"),
    }
}

/// `coerceResponsesArguments(value)`: objects stringify once, valid JSON
/// strings pass through, anything else falls back to `"{}"` instead of
/// double-encoding.
pub fn coerce_responses_arguments(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return "{}".to_string();
    };
    match value {
        Value::Null => "{}".to_string(),
        Value::String(s) => {
            if s.is_empty() {
                "{}".to_string()
            } else if serde_json::from_str::<Value>(s).is_ok() {
                s.clone()
            } else {
                "{}".to_string()
            }
        }
        other => serde_json::to_string(other).unwrap_or_else(|_| "{}".to_string()),
    }
}

/// `coerceResponsesOutput(value)`: `function_call_output.output` must be a
/// string, never null or an object.
pub fn coerce_responses_output(value: Option<&Value>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Array(items) => items
            .iter()
            .map(|c| {
                c.get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| serde_json::to_string(c).ok())
                    .unwrap_or_else(|| js_string(c))
            })
            .collect(),
        other => serde_json::to_string(other).unwrap_or_else(|_| js_string(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_normalization_covers_string_empty_and_invalid() {
        assert!(normalize_responses_input(None).is_none());
        assert!(normalize_responses_input(Some(&json!(42))).is_none());

        let from_string = normalize_responses_input(Some(&json!("hi"))).unwrap();
        assert_eq!(from_string[0]["content"][0]["text"], json!("hi"));

        let blank = normalize_responses_input(Some(&json!("   "))).unwrap();
        assert_eq!(blank[0]["content"][0]["text"], json!("..."));

        let empty = normalize_responses_input(Some(&json!([]))).unwrap();
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0]["content"][0]["text"], json!("..."));
    }

    #[test]
    fn call_ids_clamp_and_fall_back_to_a_sequence() {
        assert_eq!(
            clamp_responses_call_id(Some(&json!("call_abc")), 1, 1),
            "call_abc"
        );
        let long = "x".repeat(80);
        assert_eq!(
            clamp_responses_call_id(Some(&json!(long)), 1, 1).len(),
            MAX_RESPONSES_CALL_ID_LEN
        );
        let prefix = "x".repeat(MAX_RESPONSES_CALL_ID_LEN - 1);
        let multibyte = format!("{prefix}é");
        assert_eq!(
            clamp_responses_call_id(Some(&json!(multibyte)), 1, 1),
            prefix
        );
        // Missing, empty and non-string all take the fallback.
        assert_eq!(clamp_responses_call_id(None, 7, 3), "call_7_3");
        assert_eq!(clamp_responses_call_id(Some(&json!("")), 7, 4), "call_7_4");
        assert_eq!(clamp_responses_call_id(Some(&json!(9)), 7, 5), "call_7_5");
    }

    #[test]
    fn arguments_coercion_never_double_encodes() {
        assert_eq!(coerce_responses_arguments(None), "{}");
        assert_eq!(coerce_responses_arguments(Some(&json!(null))), "{}");
        assert_eq!(coerce_responses_arguments(Some(&json!(""))), "{}");
        // A valid JSON string passes through untouched.
        assert_eq!(
            coerce_responses_arguments(Some(&json!(r#"{"a":1}"#))),
            r#"{"a":1}"#
        );
        // An object stringifies once.
        assert_eq!(
            coerce_responses_arguments(Some(&json!({"a": 1}))),
            r#"{"a":1}"#
        );
        // A fragment falls back rather than double-encoding.
        assert_eq!(coerce_responses_arguments(Some(&json!("{\"a\":"))), "{}");
    }

    #[test]
    fn output_coercion_flattens_arrays_of_text_parts() {
        assert_eq!(coerce_responses_output(Some(&json!("plain"))), "plain");
        assert_eq!(coerce_responses_output(Some(&json!(null))), "");
        assert_eq!(coerce_responses_output(None), "");
        assert_eq!(
            coerce_responses_output(Some(&json!([{"text": "a"}, {"text": "b"}]))),
            "ab"
        );
        assert_eq!(
            coerce_responses_output(Some(&json!({"a": 1}))),
            r#"{"a":1}"#
        );
    }
}
