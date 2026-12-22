//! The `apiKeys` table.

use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};

use crate::error::{DbError, DbResult};
use crate::identity::generate_api_key_with_machine;
use crate::json_col::is_falsy;
use crate::repos::key_limits::{self, KeyLimit};
use crate::time::now_iso;

/// `normalizeAllowList`: strings only, trimmed, empties dropped, de-duplicated
/// case-insensitively with the first spelling kept. Order is preserved.
pub fn normalize_allow_list(list: &[Value]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for item in list {
        let Some(raw) = item.as_str() else { continue };
        let entry = raw.trim();
        if entry.is_empty() {
            continue;
        }
        if !seen.insert(entry.to_lowercase()) {
            continue;
        }
        out.push(entry.to_string());
    }
    out
}

/// `keyAccessFromColumns`.
///
/// Fails **closed**: `restricted` has its own integer column, so a corrupt
/// allow blob can only shrink what a restricted key may call, never widen it.
pub fn access_from_columns(restricted: Option<i64>, allow: Option<&str>) -> Value {
    if restricted != Some(1) {
        return json!({ "restricted": false, "allow": [] });
    }
    let parsed: Vec<Value> = allow
        .filter(|s| !s.is_empty())
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    json!({
        "restricted": true,
        "allow": normalize_allow_list(&parsed),
    })
}

/// A column of a table that may predate it. A backup of an older database
/// reads through here before the additive sync has run.
fn column<T: rusqlite::types::FromSql>(
    row: &rusqlite::Row<'_>,
    name: &str,
) -> rusqlite::Result<Option<T>> {
    match row.get(name) {
        Err(rusqlite::Error::InvalidColumnName(_)) => Ok(None),
        other => other,
    }
}

/// What the request path needs to know about a presented key.
#[derive(Debug, Clone)]
pub struct KeyRecord {
    /// The display name, or the id when the key has none.
    pub label: String,
    /// The allow list of a restricted key; `None` when unrestricted.
    pub allow: Option<Vec<String>>,
    pub limit: Option<KeyLimit>,
    pub expires_at: Option<String>,
}

/// Map one `apiKeys` row to the dashboard shape. The JSON key order is part of
/// the frozen response shape.
pub fn row_to_key(row: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let is_active: Option<i64> = row.get("isActive")?;
    let allow: Option<String> = column(row, "accessAllow")?;
    let note: Option<String> = column(row, "note")?;
    let expires_at: Option<String> = column(row, "expiresAt")?;
    Ok(json!({
        "id": row.get::<_, String>("id")?,
        "key": row.get::<_, String>("key")?,
        "name": row.get::<_, Option<String>>("name")?,
        "note": note.filter(|s| !s.is_empty()),
        "machineId": row.get::<_, Option<String>>("machineId")?,
        "isActive": is_active == Some(1),
        "createdAt": row.get::<_, String>("createdAt")?,
        "access": access_from_columns(column(row, "accessRestricted")?, allow.as_deref()),
        "limit": row_limit(row)?.map(KeyLimit::to_json),
        "expiresAt": expires_at.filter(|s| !s.is_empty()),
    }))
}

fn row_limit(row: &rusqlite::Row<'_>) -> rusqlite::Result<Option<KeyLimit>> {
    let unit: Option<String> = column(row, "limitType")?;
    let reset: Option<String> = column(row, "limitReset")?;
    Ok(KeyLimit::from_columns(
        unit.as_deref(),
        column(row, "limitValue")?,
        reset.as_deref(),
    ))
}

/// The record behind a presented key, or `None` when the key is unknown.
pub fn get_key_record(conn: &Connection, key: &str) -> DbResult<Option<KeyRecord>> {
    let row = conn
        .query_row("SELECT * FROM apiKeys WHERE key = ?", [key], |row| {
            let id: String = row.get("id")?;
            let name: Option<String> = row.get("name")?;
            let allow: Option<String> = row.get("accessAllow")?;
            let access = access_from_columns(row.get("accessRestricted")?, allow.as_deref());
            Ok(KeyRecord {
                label: name.filter(|s| !s.is_empty()).unwrap_or(id),
                allow: (access["restricted"] == true)
                    .then(|| normalize_allow_list(access["allow"].as_array().map_or(&[], |a| a))),
                limit: row_limit(row)?,
                expires_at: row.get("expiresAt")?,
            })
        })
        .optional()?;
    Ok(row)
}

/// [`get_api_keys`] with each key's `limitStatus` for the current period.
pub fn get_api_keys_with_status(conn: &Connection) -> DbResult<Vec<Value>> {
    let now = jiff::Timestamp::now();
    let mut keys = get_api_keys(conn)?;
    for key in &mut keys {
        let status = key_limits::status_json(
            conn,
            key["key"].as_str().unwrap_or(""),
            KeyLimit::from_json(&key["limit"]).unwrap_or(None),
            key["expiresAt"].as_str(),
            now,
        )?;
        key["limitStatus"] = status;
    }
    Ok(keys)
}

/// All API keys, oldest first.
pub fn get_api_keys(conn: &Connection) -> DbResult<Vec<Value>> {
    let mut stmt = conn.prepare("SELECT * FROM apiKeys ORDER BY createdAt ASC")?;
    let rows = stmt
        .query_map([], row_to_key)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_api_key_by_id(conn: &Connection, id: &str) -> DbResult<Option<Value>> {
    conn.query_row("SELECT * FROM apiKeys WHERE id = ?", [id], row_to_key)
        .optional()
        .map_err(Into::into)
}

/// Create an API key for a machine id.
pub fn create_api_key(
    conn: &Connection,
    name: Option<&str>,
    machine_id: &str,
    limit: Option<KeyLimit>,
    expires_at: Option<&str>,
) -> DbResult<Value> {
    if machine_id.is_empty() {
        return Err(DbError::Invalid("machineId is required".into()));
    }
    let secret = crate::identity::api_key_secret();
    let key = json!({
        "id": uuid::Uuid::new_v4().to_string(),
        "key": generate_api_key_with_machine(&secret, machine_id),
        "name": name,
        "machineId": machine_id,
        "createdAt": now_iso(),
        "limit": limit.map(KeyLimit::to_json),
        "expiresAt": expires_at,
    });
    insert_api_key(conn, &key)?;
    get_api_key_by_id(conn, key["id"].as_str().unwrap_or(""))?
        .ok_or_else(|| DbError::Invalid("the new key could not be read back".into()))
}

/// Write one key in the dashboard shape. A missing setting takes its default:
/// active, unrestricted, no limit, no expiry.
pub fn insert_api_key(conn: &Connection, key: &Value) -> DbResult<()> {
    let text = |name: &str| key.get(name).and_then(Value::as_str);
    let created_at = text("createdAt").map_or_else(now_iso, str::to_string);
    let settings = SettingColumns::from_key(key);
    conn.execute(
        "INSERT INTO apiKeys(id, key, name, machineId, isActive, createdAt, accessRestricted, accessAllow, note, limitType, limitValue, limitReset, expiresAt) VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        rusqlite::params![
            text("id").unwrap_or(""),
            text("key").unwrap_or(""),
            text("name"),
            text("machineId"),
            i64::from(key.get("isActive") != Some(&Value::Bool(false))),
            created_at,
            settings.restricted,
            settings.allow,
            settings.note,
            settings.limit_type,
            settings.limit_value,
            settings.limit_reset,
            settings.expires_at,
        ],
    )?;
    Ok(())
}

/// The optional per-key settings, as their columns.
struct SettingColumns {
    restricted: i64,
    allow: String,
    note: Option<String>,
    limit_type: Option<&'static str>,
    limit_value: Option<f64>,
    limit_reset: Option<&'static str>,
    expires_at: Option<String>,
}

impl SettingColumns {
    fn from_key(key: &Value) -> Self {
        let text = |name: &str| {
            key.get(name)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        };
        let access = key.get("access").unwrap_or(&Value::Null);
        let allow = access.get("allow").and_then(Value::as_array);
        let limit = key
            .get("limit")
            .and_then(|limit| KeyLimit::from_json(limit).ok().flatten());
        Self {
            restricted: i64::from(access.get("restricted") == Some(&Value::Bool(true))),
            allow: json!(normalize_allow_list(allow.map_or(&[], |a| a))).to_string(),
            note: text("note"),
            limit_type: limit.map(|l| l.unit.as_str()),
            limit_value: limit.map(|l| l.value),
            limit_reset: limit.map(|l| l.reset.as_str()),
            expires_at: text("expiresAt"),
        }
    }
}

/// Merge a patch into an API key. Must run inside a transaction.
pub fn update_api_key(conn: &Connection, id: &str, data: &Value) -> DbResult<Option<Value>> {
    let Some(mut merged) = get_api_key_by_id(conn, id)? else {
        return Ok(None);
    };
    if let (Some(merged), Some(patch)) = (merged.as_object_mut(), data.as_object()) {
        merged.extend(patch.clone());
    }

    // JavaScript truthiness, not `as_bool`: a string or number keeps the key on.
    let is_active = merged.get("isActive").is_none_or(|v| !is_falsy(v));
    let settings = SettingColumns::from_key(&merged);
    conn.execute(
        "UPDATE apiKeys SET key = ?, name = ?, machineId = ?, isActive = ?, accessRestricted = ?, accessAllow = ?, note = ?, limitType = ?, limitValue = ?, limitReset = ?, expiresAt = ? WHERE id = ?",
        rusqlite::params![
            merged["key"].as_str(),
            merged["name"].as_str(),
            merged["machineId"].as_str(),
            i64::from(is_active),
            settings.restricted,
            settings.allow,
            settings.note,
            settings.limit_type,
            settings.limit_value,
            settings.limit_reset,
            settings.expires_at,
            id,
        ],
    )?;
    get_api_key_by_id(conn, id)
}

/// Delete an API key; returns whether a row was removed.
pub fn delete_api_key(conn: &Connection, id: &str) -> DbResult<bool> {
    let changed = conn.execute("DELETE FROM apiKeys WHERE id = ?", [id])?;
    Ok(changed > 0)
}

/// A key is valid when it exists, is active and has not expired.
pub fn validate_api_key(conn: &Connection, key: &str) -> DbResult<bool> {
    let row: Option<(Option<i64>, Option<String>)> = conn
        .query_row(
            "SELECT isActive, expiresAt FROM apiKeys WHERE key = ?",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    Ok(row.is_some_and(|(active, expires_at)| {
        active == Some(1) && !key_limits::is_expired(expires_at.as_deref(), jiff::Timestamp::now())
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(&crate::schema::create_table_sql("apiKeys").unwrap())
            .unwrap();
        conn
    }

    #[test]
    fn a_key_has_the_dashboard_shape() {
        let conn = db();
        let k = create_api_key(&conn, Some("laptop"), "machine1", None, None).unwrap();
        let keys: Vec<&String> = k.as_object().unwrap().keys().collect();
        assert_eq!(
            keys,
            vec![
                "id",
                "key",
                "name",
                "note",
                "machineId",
                "isActive",
                "createdAt",
                "access",
                "limit",
                "expiresAt"
            ]
        );
        assert_eq!(k["access"], json!({"restricted": false, "allow": []}));
        assert_eq!(k["isActive"], json!(true));
        assert!(k["key"].as_str().unwrap().starts_with("sk-machine1-"));
    }

    #[test]
    fn create_requires_a_machine_id() {
        let conn = db();
        assert!(create_api_key(&conn, Some("n"), "", None, None).is_err());
    }

    #[test]
    fn validate_checks_active() {
        let conn = db();
        let k = create_api_key(&conn, Some("n"), "m", None, None).unwrap();
        let key = k["key"].as_str().unwrap().to_string();
        assert!(validate_api_key(&conn, &key).unwrap());

        update_api_key(
            &conn,
            k["id"].as_str().unwrap(),
            &json!({ "isActive": false }),
        )
        .unwrap();
        assert!(!validate_api_key(&conn, &key).unwrap());
        assert!(!validate_api_key(&conn, "sk-nope").unwrap());
    }

    #[test]
    fn list_is_oldest_first() {
        let conn = db();
        create_api_key(&conn, Some("first"), "m", None, None).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        create_api_key(&conn, Some("second"), "m", None, None).unwrap();
        let list = get_api_keys(&conn).unwrap();
        assert_eq!(list[0]["name"], json!("first"));
        assert_eq!(list[1]["name"], json!("second"));
    }

    #[test]
    fn delete_reports_whether_a_row_went() {
        let conn = db();
        let k = create_api_key(&conn, Some("n"), "m", None, None).unwrap();
        assert!(delete_api_key(&conn, k["id"].as_str().unwrap()).unwrap());
        assert!(!delete_api_key(&conn, k["id"].as_str().unwrap()).unwrap());
    }

    #[test]
    fn access_round_trips_and_fails_closed() {
        let conn = db();
        let k = create_api_key(&conn, Some("n"), "m", None, None).unwrap();
        let id = k["id"].as_str().unwrap();
        let key = k["key"].as_str().unwrap();

        let updated = update_api_key(
            &conn,
            id,
            &json!({"access": {"restricted": true, "allow": ["cx/gpt-5", "Main", "cx/gpt-5"]}}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            updated["access"],
            json!({"restricted": true, "allow": ["cx/gpt-5", "Main"]})
        );

        let allow = get_key_record(&conn, key).unwrap().unwrap().allow.unwrap();
        assert_eq!(allow, ["cx/gpt-5", "Main"]);

        // A corrupt allow blob yields zero entries, never unrestricted.
        conn.execute(
            "UPDATE apiKeys SET accessAllow = 'not json' WHERE id = ?",
            [id],
        )
        .unwrap();
        let record = get_key_record(&conn, key).unwrap().unwrap();
        assert_eq!(record.allow, Some(Vec::new()));

        // An unknown key has no record at all.
        assert!(get_key_record(&conn, "sk-nope").unwrap().is_none());
    }

    #[test]
    fn a_patch_without_access_keeps_the_stored_one() {
        let conn = db();
        let k = create_api_key(&conn, Some("n"), "m", None, None).unwrap();
        let id = k["id"].as_str().unwrap();
        update_api_key(
            &conn,
            id,
            &json!({"access": {"restricted": true, "allow": ["Main"]}}),
        )
        .unwrap();
        let updated = update_api_key(&conn, id, &json!({"isActive": false}))
            .unwrap()
            .unwrap();
        assert_eq!(updated["access"]["restricted"], json!(true));
        assert_eq!(updated["access"]["allow"], json!(["Main"]));
    }

    #[test]
    fn note_limit_and_expiry_round_trip_and_clear() {
        let conn = db();
        let k = create_api_key(&conn, Some("n"), "m", None, None).unwrap();
        let id = k["id"].as_str().unwrap();
        let limit = json!({"type": "tokens", "value": 1000, "reset": "weekly"});
        let updated = update_api_key(
            &conn,
            id,
            &json!({"note": "ci", "limit": limit, "expiresAt": "2020-01-01T00:00:00.000Z"}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(updated["note"], json!("ci"));
        assert_eq!(updated["limit"], limit);
        assert!(!validate_api_key(&conn, k["key"].as_str().unwrap()).unwrap());

        let cleared = update_api_key(
            &conn,
            id,
            &json!({"note": null, "limit": null, "expiresAt": null}),
        )
        .unwrap()
        .unwrap();
        assert_eq!(cleared, k);
        assert!(validate_api_key(&conn, k["key"].as_str().unwrap()).unwrap());
    }

    #[test]
    fn limit_status_counts_only_this_key_and_period() {
        let conn = db();
        conn.execute_batch(&crate::schema::create_table_sql("usageHistory").unwrap())
            .unwrap();
        let limit =
            KeyLimit::from_json(&json!({"type": "usd", "value": 2, "reset": "daily"})).unwrap();
        let k = create_api_key(&conn, Some("n"), "m", limit, None).unwrap();
        let key = k["key"].as_str().unwrap();
        for (owner, at, cost) in [
            (key, now_iso(), 1.5),
            (key, "2020-01-01T00:00:00.000Z".to_string(), 50.0),
            ("sk-other", now_iso(), 50.0),
        ] {
            conn.execute(
                "INSERT INTO usageHistory(timestamp, apiKey, cost) VALUES(?, ?, ?)",
                rusqlite::params![at, owner, cost],
            )
            .unwrap();
        }
        let status = get_api_keys_with_status(&conn).unwrap()[0]["limitStatus"].clone();
        assert_eq!(status["used"], json!(1.5));
        assert_eq!(status["ratio"], json!(0.75));
        assert_eq!(status["blocked"], json!(false));
        assert!(status["resetsAt"].is_string());
    }

    #[test]
    fn update_missing_row_returns_none() {
        let conn = db();
        assert!(update_api_key(&conn, "nope", &json!({})).unwrap().is_none());
    }
}
