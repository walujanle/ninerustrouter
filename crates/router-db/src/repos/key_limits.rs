//! Per-key usage limits and expiry.
//!
//! A key may carry one limit (USD or tokens, per reset period) and an expiry
//! instant. Periods follow the server's local calendar, like the usage
//! dashboard's day keys; weeks start on Monday.

use jiff::{Span, Timestamp, tz::TimeZone};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::error::DbResult;
use crate::time::{parse_iso, to_iso};

/// Upper bounds catch typing mistakes, not real budgets.
const MAX_USD: f64 = 1_000_000.0;
const MAX_TOKENS: f64 = 1_000_000_000_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitUnit {
    Usd,
    Tokens,
}

impl LimitUnit {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "usd" => Some(Self::Usd),
            "tokens" => Some(Self::Tokens),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Usd => "usd",
            Self::Tokens => "tokens",
        }
    }

    /// `$3.20` or `1500 tokens`.
    pub fn format(self, amount: f64) -> String {
        match self {
            Self::Usd => format!("${amount:.2}"),
            Self::Tokens => format!("{amount:.0} tokens"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitReset {
    Never,
    Daily,
    Weekly,
    Monthly,
}

impl LimitReset {
    fn parse(text: &str) -> Option<Self> {
        match text {
            "never" => Some(Self::Never),
            "daily" => Some(Self::Daily),
            "weekly" => Some(Self::Weekly),
            "monthly" => Some(Self::Monthly),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
        }
    }

    /// `[start, end)` of the period containing `now`, or `None` when the limit
    /// never resets.
    pub fn period(self, now: Timestamp) -> Option<(Timestamp, Timestamp)> {
        let today = now.to_zoned_datetime(TimeZone::system()).date();
        let (first, length) = match self {
            Self::Never => return None,
            Self::Daily => (today, Span::new().days(1)),
            Self::Weekly => {
                let since_monday = i64::from(today.weekday().to_monday_zero_offset());
                (today - Span::new().days(since_monday), Span::new().days(7))
            }
            Self::Monthly => (today.first_of_month(), Span::new().months(1)),
        };
        // The first valid instant of the day: some zones skip midnight.
        let midnight = |date: jiff::civil::Date| {
            date.to_zoned_datetime(TimeZone::system())
                .and_then(|day| day.start_of_day())
                .map(|day| day.timestamp())
                .ok()
        };
        Some((midnight(first)?, midnight(first + length)?))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyLimit {
    pub unit: LimitUnit,
    pub value: f64,
    pub reset: LimitReset,
}

impl KeyLimit {
    /// Read the three columns. No type, or a value that is not positive, means
    /// no limit; an unknown reset counts as `never`, the strictest reading.
    pub fn from_columns(
        unit: Option<&str>,
        value: Option<f64>,
        reset: Option<&str>,
    ) -> Option<Self> {
        Some(Self {
            unit: LimitUnit::parse(unit?)?,
            value: value.filter(|v| *v > 0.0)?,
            reset: reset
                .and_then(LimitReset::parse)
                .unwrap_or(LimitReset::Never),
        })
    }

    /// Validate `{type, value, reset}` from a request or a backup.
    pub fn from_json(input: &Value) -> Result<Option<Self>, String> {
        if input.is_null() {
            return Ok(None);
        }
        let Some(obj) = input.as_object() else {
            return Err("limit must be an object or null".into());
        };
        let text = |key: &str| obj.get(key).and_then(Value::as_str).unwrap_or("");
        let unit =
            LimitUnit::parse(text("type")).ok_or("limit.type must be one of: usd, tokens")?;
        let reset = LimitReset::parse(text("reset"))
            .ok_or("limit.reset must be one of: never, daily, weekly, monthly")?;
        let max = match unit {
            LimitUnit::Usd => MAX_USD,
            LimitUnit::Tokens => MAX_TOKENS,
        };
        let value = obj
            .get("value")
            .and_then(Value::as_f64)
            .filter(|v| *v > 0.0 && *v <= max)
            .ok_or_else(|| format!("Limit must be greater than 0 and at most {max}"))?;
        if unit == LimitUnit::Tokens && value.fract() != 0.0 {
            return Err("Token limit must be a whole number".into());
        }
        Ok(Some(Self { unit, value, reset }))
    }

    pub fn to_json(self) -> Value {
        json!({
            "type": self.unit.as_str(),
            "value": number(self.value),
            "reset": self.reset.as_str(),
        })
    }
}

/// Validate `expiresAt`: null or an empty string clears it.
pub fn expiry_from_json(input: &Value) -> Result<Option<String>, String> {
    match input {
        Value::Null => Ok(None),
        Value::String(text) if text.is_empty() => Ok(None),
        Value::String(text) => parse_iso(text)
            .map(|at| Some(to_iso(at)))
            .ok_or_else(|| "expiresAt must be a valid date".into()),
        _ => Err("expiresAt must be a valid date".into()),
    }
}

pub fn is_expired(expires_at: Option<&str>, now: Timestamp) -> bool {
    expires_at.and_then(parse_iso).is_some_and(|at| at <= now)
}

/// What a key has spent in its current period, in the limit's unit.
pub fn period_usage(
    conn: &Connection,
    key: &str,
    limit: KeyLimit,
    now: Timestamp,
) -> DbResult<f64> {
    let sum = match limit.unit {
        LimitUnit::Usd => "SUM(cost)",
        LimitUnit::Tokens => "SUM(promptTokens + completionTokens)",
    };
    let since = limit
        .reset
        .period(now)
        .map_or_else(String::new, |(start, _)| to_iso(start));
    Ok(conn.query_row(
        &format!(
            "SELECT CAST(COALESCE({sum}, 0) AS REAL) FROM usageHistory WHERE apiKey = ? AND timestamp >= ?"
        ),
        [key, &since],
        |row| row.get(0),
    )?)
}

/// `limitStatus` for the dashboard, or null for a key with neither setting.
pub fn status_json(
    conn: &Connection,
    key: &str,
    limit: Option<KeyLimit>,
    expires_at: Option<&str>,
    now: Timestamp,
) -> DbResult<Value> {
    if limit.is_none() && expires_at.is_none() {
        return Ok(Value::Null);
    }
    let mut out = Map::new();
    out.insert("expired".into(), json!(is_expired(expires_at, now)));
    out.insert("expiresAt".into(), json!(expires_at));
    let Some(limit) = limit else {
        out.insert("limit".into(), Value::Null);
        return Ok(Value::Object(out));
    };
    let used = period_usage(conn, key, limit, now)?;
    out.insert("limit".into(), limit.to_json());
    out.insert("used".into(), number(used));
    out.insert("ratio".into(), number(used / limit.value));
    out.insert("blocked".into(), json!(used >= limit.value));
    out.insert(
        "resetsAt".into(),
        json!(limit.reset.period(now).map(|(_, end)| to_iso(end))),
    );
    Ok(Value::Object(out))
}

/// A whole number prints without a fraction, as `JSON.stringify` does.
fn number(value: f64) -> Value {
    if value.fract() == 0.0 && value.abs() < 9e15 {
        json!(value as i64)
    } else {
        json!(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> Timestamp {
        parse_iso(text).unwrap()
    }

    fn local(ts: Timestamp) -> jiff::civil::Date {
        ts.to_zoned_datetime(TimeZone::system()).date()
    }

    #[test]
    fn periods_cover_now_and_start_where_the_calendar_says() {
        let now = at("2026-12-23T12:00:00.000Z");
        for reset in [LimitReset::Daily, LimitReset::Weekly, LimitReset::Monthly] {
            let (start, end) = reset.period(now).unwrap();
            assert!(start <= now && now < end, "{reset:?}");
        }
        let (week, next) = LimitReset::Weekly.period(now).unwrap();
        assert_eq!(local(week).weekday().to_monday_zero_offset(), 0);
        assert_eq!(local(next).weekday().to_monday_zero_offset(), 0);
        let (month, next) = LimitReset::Monthly.period(now).unwrap();
        assert_eq!(local(month).to_string(), "2026-12-01");
        assert_eq!(local(next).to_string(), "2027-01-01");
        assert!(LimitReset::Never.period(now).is_none());
    }

    #[test]
    fn limits_are_validated_not_repaired() {
        let ok = KeyLimit::from_json(&json!({"type": "usd", "value": 5, "reset": "daily"}));
        assert_eq!(
            ok.unwrap().unwrap().to_json(),
            json!({"type": "usd", "value": 5, "reset": "daily"})
        );
        assert_eq!(KeyLimit::from_json(&Value::Null), Ok(None));
        for bad in [
            json!("5"),
            json!({"type": "eur", "value": 5, "reset": "daily"}),
            json!({"type": "usd", "value": 5, "reset": "hourly"}),
            json!({"type": "usd", "value": 0, "reset": "daily"}),
            json!({"type": "usd", "value": 1_000_001, "reset": "daily"}),
            json!({"type": "tokens", "value": 1.5, "reset": "daily"}),
        ] {
            assert!(KeyLimit::from_json(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn expiry_normalises_and_compares_as_an_instant() {
        assert_eq!(
            expiry_from_json(&json!("2026-01-01T00:00:00+08:00")),
            Ok(Some("2025-12-31T16:00:00.000Z".into()))
        );
        assert_eq!(expiry_from_json(&json!("")), Ok(None));
        assert!(expiry_from_json(&json!("soon")).is_err());
        assert!(expiry_from_json(&json!(5)).is_err());
        let now = at("2026-12-23T12:00:00.000Z");
        assert!(is_expired(Some("2026-12-23T12:00:00.000Z"), now));
        assert!(!is_expired(Some("2026-12-23T12:00:00.001Z"), now));
        assert!(!is_expired(None, now));
    }
}
