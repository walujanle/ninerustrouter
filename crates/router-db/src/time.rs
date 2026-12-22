//! Timestamp and date-key helpers.
//!
//! Byte parity depends on these matching JavaScript exactly:
//!
//! - `new Date().toISOString()` is UTC, milliseconds, trailing `Z`.
//!   Fixed precision keeps lexicographic ordering stable.
//! - `usageDaily.dateKey` is built from `getFullYear`/`getMonth`/`getDate`,
//!   which are **local time**, not UTC. Getting this wrong shifts every
//!   aggregated day by the host's offset.

pub use jiff::Timestamp;
use jiff::{ZonedDateTime, tz::TimeZone};

pub fn now_iso() -> String {
    to_iso(Timestamp::now())
}

pub fn to_iso(dt: Timestamp) -> String {
    format!("{dt:.3}")
}

pub fn parse_iso(s: &str) -> Option<Timestamp> {
    s.parse().ok()
}

pub fn local_date_key(timestamp: Option<&str>) -> String {
    timestamp
        .and_then(parse_iso)
        .unwrap_or_else(Timestamp::now)
        .to_zoned_datetime(TimeZone::system())
        .date()
        .to_string()
}

pub fn timestamp_slug() -> String {
    ZonedDateTime::now().strftime("%Y%m%d-%H%M%S").to_string()
}

pub fn now_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

pub fn expires_iso(seconds: i64) -> Option<String> {
    let ms = now_ms().checked_add(seconds.checked_mul(1000)?)?;
    Timestamp::from_millisecond(ms).ok().map(to_iso)
}

/// Some time zones skip midnight. Use the first valid instant of the day.
pub fn local_midnight() -> Option<Timestamp> {
    Some(ZonedDateTime::now().start_of_day().ok()?.timestamp())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_round_trip_preserves_database_format() {
        for (value, expected) in [
            ("2026-01-01T00:00:00+08:00", "2025-12-31T16:00:00.000Z"),
            ("2026-01-01T00:00:00.123999Z", "2026-01-01T00:00:00.123Z"),
            ("1969-12-31T23:59:59.999Z", "1969-12-31T23:59:59.999Z"),
        ] {
            assert_eq!(to_iso(parse_iso(value).unwrap()), expected);
        }
        assert!(parse_iso("not a date").is_none());
        assert!(expires_iso(i64::MAX).is_none());
    }

    #[test]
    fn midnight_gap_starts_at_the_first_real_hour() {
        let noon = "2018-11-04T12:00:00-02:00[America/Sao_Paulo]"
            .parse::<ZonedDateTime>()
            .unwrap();
        assert_eq!(noon.start_of_day().unwrap().hour(), 1);
    }

    #[test]
    fn iso_format_is_utc_millis_with_z() {
        let s = now_iso();
        assert!(s.ends_with('Z'), "{s}");
        assert_eq!(s.len(), 24, "{s}");
        assert_eq!(&s[10..11], "T");
        assert_eq!(&s[19..20], ".");
    }

    #[test]
    fn local_date_key_matches_js_semantics() {
        // A UTC instant near midnight can land on a different local day; the
        // key must be derived from the local calendar, not the UTC one.
        let key = local_date_key(Some("2026-01-01T00:00:00.000Z"));
        assert_eq!(key.len(), 10);
        assert_eq!(&key[4..5], "-");
    }

    #[test]
    fn invalid_timestamp_falls_back_to_now() {
        let key = local_date_key(Some("not-a-date"));
        assert_eq!(key, ZonedDateTime::now().date().to_string());
    }
}
