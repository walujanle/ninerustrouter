//! OpenRouter usage: credits, spend budget and free-model requests of a key.
//!
//! `/api/v1/key` describes the key; the account balance is a second endpoint
//! that only means something on a paid account.

use jiff::{ToSpan, ZonedDateTime, tz::TimeZone};
use serde_json::{Map, Value, json};

use super::{Send, bearer, fetch, parse_reset_time, to_finite_number};
use crate::executors::http::ProxyOptions;
use crate::executors::oauth::to_iso;
use crate::translator::concerns::primitives::js_truthy;

const API: &str = "https://openrouter.ai/api/v1";

/// Free-model requests reset at midnight UTC.
fn next_utc_midnight(now: &ZonedDateTime) -> Option<String> {
    let midnight = now
        .with_time_zone(TimeZone::UTC)
        .checked_add(1.day())
        .and_then(|day| day.start_of_day())
        .ok()?;
    Some(to_iso(midnight.timestamp().as_millisecond()))
}

pub(super) async fn get_openrouter_usage(
    api_key: Option<&str>,
    proxy_options: &ProxyOptions,
) -> Value {
    usage_from(API, api_key, proxy_options).await
}

async fn usage_from(api: &str, api_key: Option<&str>, proxy_options: &ProxyOptions) -> Value {
    let Some(api_key) = api_key.map(str::trim).filter(|k| !k.is_empty()) else {
        return json!({ "message": "OpenRouter API key not available. Add a key to view usage." });
    };
    let mut headers = bearer(api_key);
    headers.push(("Accept", "application/json".to_string()));

    let response = match fetch(&format!("{api}/key"), Send::Get, &headers, proxy_options).await {
        Ok(response) => response,
        Err(e) => {
            return json!({
                "plan": "OpenRouter",
                "message": format!("Unable to fetch OpenRouter usage right now. ({e})"),
                "quotas": {},
            });
        }
    };
    if response.status == 401 || response.status == 403 {
        return json!({ "plan": "OpenRouter", "message": "OpenRouter authentication failed. Check the API key." });
    }
    if !response.ok {
        let text: String = response.text().chars().take(120).collect();
        let detail = if text.is_empty() {
            text
        } else {
            format!(": {text}")
        };
        return json!({
            "plan": "OpenRouter",
            "message": format!("OpenRouter usage API error ({}){detail}", response.status),
        });
    }
    let Some(key) = response
        .json()
        .and_then(|mut body| body.get_mut("data").map(Value::take))
        .filter(js_truthy)
    else {
        return json!({ "message": "OpenRouter usage response was not JSON." });
    };

    // The balance is extra: without it the key's own counters still show.
    let credits = if key.get("is_free_tier").is_some_and(js_truthy) {
        None
    } else {
        fetch(
            &format!("{api}/credits"),
            Send::Get,
            &headers,
            proxy_options,
        )
        .await
        .ok()
        .filter(|response| response.ok)
        .and_then(|response| response.json())
    };
    json!({
        "plan": "OpenRouter",
        "quotas": quotas(&key, credits.as_ref(), &ZonedDateTime::now()),
    })
}

/// The first of `keys` that is present, as a number.
fn number(object: &Value, keys: &[&str]) -> f64 {
    let value = keys.iter().map(|k| &object[*k]).find(|v| !v.is_null());
    to_finite_number(value, 0.0)
}

fn quotas(key: &Value, credits: Option<&Value>, now: &ZonedDateTime) -> Map<String, Value> {
    let mut quotas = Map::new();
    if let Some(credits) = credits {
        let balance = Some(&credits["data"])
            .filter(|data| js_truthy(data))
            .unwrap_or(credits);
        if balance.is_object() {
            quotas.insert(
                "credits".into(),
                json!({
                    "name": "Credits",
                    "unit": "USD",
                    "used": number(balance, &["total_usage", "used", "spent", "usage"]),
                    "total": number(balance, &["total_credits", "balance", "credit_balance", "limit"]),
                    "resetAt": null,
                }),
            );
        }
    }
    let budget = &key["effective_budget"];
    if budget.is_object() && !key["is_free_tier"].as_bool().unwrap_or(false) {
        quotas.insert(
            "budget".into(),
            json!({
                "name": "Budget",
                "unit": "USD",
                "used": number(budget, &["spend_usd"]),
                "total": number(budget, &["limit_usd"]),
                "resetAt": parse_reset_time(budget.get("resets_at")),
            }),
        );
    }
    let free = &key["free_model_daily_requests"];
    if free.is_object() {
        quotas.insert(
            "free_requests".into(),
            json!({
                "name": "Free requests",
                "unit": "requests",
                "used": number(free, &["used"]),
                "total": number(free, &["limit"]),
                "resetAt": next_utc_midnight(now),
            }),
        );
    }
    quotas
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Answers `/key` and `/credits`; returns the base URL.
    async fn server(key: (u16, &str), credits: (u16, &str)) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let [key, credits] = [key, credits].map(|(status, body)| (status, body.to_string()));
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut buffer = [0u8; 2048];
                let n = socket.read(&mut buffer).await.unwrap();
                let request = String::from_utf8_lossy(&buffer[..n]).to_lowercase();
                assert!(request.contains("authorization: bearer sk-or"));
                let (status, body) = if request.starts_with("get /credits") {
                    &credits
                } else {
                    &key
                };
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        base
    }

    async fn usage(key: (u16, &str), credits: (u16, &str)) -> Value {
        let base = server(key, credits).await;
        usage_from(&base, Some(" sk-or "), &ProxyOptions::default()).await
    }

    #[tokio::test]
    async fn a_paid_key_shows_credits_budget_and_free_requests() {
        let key = r#"{"data": {"is_free_tier": false,
            "effective_budget": {"spend_usd": 2.5, "limit_usd": 10, "resets_at": "2026-12-23T00:00:00Z"},
            "free_model_daily_requests": {"used": 7, "limit": 1000}}}"#;
        let credits = r#"{"data": {"total_credits": 25, "total_usage": 4.25}}"#;
        let out = usage((200, key), (200, credits)).await;
        let quotas = &out["quotas"];
        assert_eq!(
            quotas["credits"],
            json!({"name": "Credits", "unit": "USD", "used": 4.25, "total": 25.0, "resetAt": null})
        );
        assert_eq!(quotas["budget"]["used"], json!(2.5));
        assert_eq!(quotas["budget"]["total"], json!(10.0));
        assert_eq!(quotas["budget"]["resetAt"], "2026-12-23T00:00:00.000Z");
        assert_eq!(quotas["free_requests"]["total"], json!(1000.0));
    }

    #[tokio::test]
    async fn a_free_key_shows_only_its_request_counter() {
        let key = r#"{"data": {"is_free_tier": true, "effective_budget": {"limit_usd": 1},
            "free_model_daily_requests": {"used": 3, "limit": 50}}}"#;
        let out = usage((200, key), (200, r#"{"data": {"total_credits": 9}}"#)).await;
        let names: Vec<_> = out["quotas"].as_object().unwrap().keys().collect();
        assert_eq!(names, ["free_requests"]);
    }

    #[tokio::test]
    async fn a_failed_balance_lookup_keeps_the_rest() {
        let key = r#"{"data": {"free_model_daily_requests": {"used": 0, "limit": 50}}}"#;
        let out = usage((200, key), (500, "")).await;
        assert!(out["quotas"]["credits"].is_null());
        assert_eq!(out["quotas"]["free_requests"]["used"], json!(0.0));
    }

    #[tokio::test]
    async fn failures_are_messages() {
        let message = |out: Value| out["message"].as_str().unwrap().to_string();
        let none = get_openrouter_usage(Some("  "), &ProxyOptions::default()).await;
        assert!(message(none).contains("not available"));
        assert!(message(usage((401, ""), (200, "")).await).contains("authentication failed"));
        assert_eq!(
            message(usage((503, "busy"), (200, "")).await),
            "OpenRouter usage API error (503): busy"
        );
        assert!(message(usage((200, "<html>"), (200, "")).await).contains("not JSON"));
    }

    #[test]
    fn free_requests_reset_at_utc_midnight() {
        let now: ZonedDateTime = "2026-12-31T23:30:00-05:00[America/New_York]"
            .parse()
            .unwrap();
        assert_eq!(
            next_utc_midnight(&now).as_deref(),
            Some("2027-01-02T00:00:00.000Z")
        );
    }
}
