//! Recording one request's usage and cost.

use router_db::rusqlite::Connection;
use router_db::{Db, DbResult};
use serde_json::Value;

use crate::catalog::{Pricing, calculate_cost_from_tokens, get_pricing_for_model};

/// Write a `usageHistory` row, priced with the user's own rates when set.
///
/// Returns whether a new row landed; a duplicate only fills a missing endpoint.
/// Blocking: call it from the blocking pool or a synchronous callback.
pub fn record_usage(db: &Db, row: &Value) -> DbResult<bool> {
    let inserted = db.write(|tx| {
        // `Db::write` retries, so each attempt starts from a fresh row.
        let mut row = row.clone();
        let cost = |provider: Option<&str>, model: Option<&str>, tokens: &Value| {
            price(tx, provider, model.unwrap_or(""))
                .map_or(0.0, |rates| calculate_cost_from_tokens(tokens, &rates))
        };
        router_db::repos::usage::save_request_usage(tx, &mut row, &cost)
    })?;
    // Subscribers refresh only when something new was recorded.
    if inserted {
        crate::services::stats_emitter::emit_update();
    }
    Ok(inserted)
}

/// The rates for a model: the user's override over the catalog price.
fn price(conn: &Connection, provider: Option<&str>, model: &str) -> Option<Pricing> {
    let listed = get_pricing_for_model(provider, model);
    let custom = provider.and_then(|provider| {
        router_db::repos::pricing::get_user_price(conn, provider, model).unwrap_or_else(|error| {
            tracing::warn!(%error, "custom price read failed; using the catalog price");
            None
        })
    });
    match custom {
        Some(custom) => Some(apply_override(listed, &custom)),
        None => listed.cloned(),
    }
}

/// An override may name only some rates. The rest keep the catalog value, and
/// the long-context tier goes, since the user set one flat price.
fn apply_override(listed: Option<&Pricing>, custom: &Value) -> Pricing {
    let rate = |key: &str| custom.get(key).and_then(Value::as_f64);
    Pricing {
        input: rate("input").or(listed.map(|p| p.input)).unwrap_or(0.0),
        output: rate("output").or(listed.map(|p| p.output)).unwrap_or(0.0),
        cached: rate("cached").or(listed.and_then(|p| p.cached)),
        reasoning: rate("reasoning").or(listed.and_then(|p| p.reasoning)),
        cache_creation: rate("cache_creation").or(listed.and_then(|p| p.cache_creation)),
        long_context: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_custom_price_decides_the_recorded_cost() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path().join("data.sqlite"), 1).unwrap();
        db.with_conn(router_db::migrations::ensure_schema).unwrap();
        let row = |at: &str| {
            json!({
                "timestamp": at, "provider": "openai", "model": "gpt-4o",
                "tokens": { "prompt_tokens": 1_000_000, "completion_tokens": 1_000_000 },
            })
        };
        let cost = |at: &str| -> f64 {
            db.with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT cost FROM usageHistory WHERE timestamp = ?",
                    [at],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
        };
        let listed = get_pricing_for_model(Some("openai"), "gpt-4o").unwrap();

        let before = "2026-01-01T00:00:00.000Z";
        assert!(record_usage(&db, &row(before)).unwrap());
        assert_eq!(cost(before), listed.input + listed.output);

        db.write(|tx| {
            let custom = json!({"openai": {"gpt-4o": {"input": 100}}});
            router_db::repos::pricing::update_pricing(tx, &custom)
        })
        .unwrap();
        let after = "2026-01-02T00:00:00.000Z";
        assert!(record_usage(&db, &row(after)).unwrap());
        assert_eq!(cost(after), 100.0 + listed.output);
    }
}
