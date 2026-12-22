//! Whole-database export and import.
//!
//! The payload shape is a frontend contract: field order here is the order the
//! dashboard sees. Export spreads the `data` blob first and then overlays the
//! fixed columns, so a column always wins over a same-named key in the blob.
//!
//! [`export_db_scoped`] narrows a backup to named API-key providers. Import
//! only touches the sections a payload carries, so restoring a scoped file
//! adds those connections and leaves everything else in place.

use rusqlite::Connection;
use serde_json::{Map, Value, json};

use crate::error::{DbError, DbResult};
use crate::json_col::{parse_json, stringify_json, take_rest};
use crate::kv_store::SCOPE_PROVIDER_MODELS;
use crate::repos::settings;
use crate::time::now_iso;

/// JSON file shared by the dashboard download and the backup command.
pub fn export_backup_json(conn: &Connection) -> DbResult<String> {
    // Keep settings and all related rows in one read snapshot while the server
    // or another 9router process may still be writing.
    let tx = conn.unchecked_transaction()?;
    let payload = export_db(&tx)?;
    tx.commit()?;
    Ok(serde_json::to_string_pretty(&payload)?)
}

/// `exportDb()`.
pub fn export_db(conn: &Connection) -> DbResult<Value> {
    let mut out = Map::new();
    out.insert("settings".into(), settings::export_settings(conn)?);

    out.insert(
        "providerConnections".into(),
        export_connections(conn, None)?,
    );

    let mut node_list = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT * FROM providerNodes")?;
        let rows = stmt.query_map([], |r| {
            let data = parse_json(&r.get::<_, String>("data")?, json!({}));
            let mut map = match data {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            map.insert("id".into(), json!(r.get::<_, String>("id")?));
            map.insert("type".into(), opt(r.get::<_, Option<String>>("type")?));
            map.insert("name".into(), opt(r.get::<_, Option<String>>("name")?));
            map.insert("createdAt".into(), json!(r.get::<_, String>("createdAt")?));
            map.insert("updatedAt".into(), json!(r.get::<_, String>("updatedAt")?));
            Ok(Value::Object(map))
        })?;
        for row in rows {
            node_list.push(row?);
        }
    }
    out.insert("providerNodes".into(), Value::Array(node_list));

    let mut pools = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT * FROM proxyPools")?;
        let rows = stmt.query_map([], |r| {
            let data = parse_json(&r.get::<_, String>("data")?, json!({}));
            let mut map = match data {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            map.insert("id".into(), json!(r.get::<_, String>("id")?));
            map.insert("isActive".into(), json!(r.get::<_, i64>("isActive")? == 1));
            map.insert(
                "testStatus".into(),
                opt(r.get::<_, Option<String>>("testStatus")?),
            );
            map.insert("createdAt".into(), json!(r.get::<_, String>("createdAt")?));
            map.insert("updatedAt".into(), json!(r.get::<_, String>("updatedAt")?));
            Ok(Value::Object(map))
        })?;
        for row in rows {
            pools.push(row?);
        }
    }
    out.insert("proxyPools".into(), Value::Array(pools));

    let mut keys = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT * FROM apiKeys")?;
        let has_access = stmt.column_index("accessRestricted").is_ok();
        let rows = stmt.query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, String>("id")?,
                "key": r.get::<_, String>("key")?,
                "name": r.get::<_, Option<String>>("name")?,
                "machineId": r.get::<_, Option<String>>("machineId")?,
                "isActive": r.get::<_, i64>("isActive")? == 1,
                "createdAt": r.get::<_, String>("createdAt")?,
                // Per-key access control. Without these two an imported
                // restricted key silently becomes unrestricted.
                "access": if has_access {
                    crate::repos::api_keys::row_access(r)?
                } else {
                    crate::repos::api_keys::access_from_columns(None, None)
                },
            }))
        })?;
        for row in rows {
            keys.push(row?);
        }
    }
    out.insert("apiKeys".into(), Value::Array(keys));

    let mut combo_list = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT * FROM combos")?;
        let rows = stmt.query_map([], |r| {
            Ok(json!({
                "id": r.get::<_, String>("id")?,
                "name": r.get::<_, String>("name")?,
                "kind": r.get::<_, Option<String>>("kind")?,
                "models": parse_json(&r.get::<_, String>("models")?, json!([])),
                "createdAt": r.get::<_, String>("createdAt")?,
                "updatedAt": r.get::<_, String>("updatedAt")?,
            }))
        })?;
        for row in rows {
            combo_list.push(row?);
        }
    }
    out.insert("combos".into(), Value::Array(combo_list));

    out.insert("modelAliases".into(), kv_map(conn, "modelAliases")?);
    out.insert("customModels".into(), kv_values(conn, "customModels")?);
    out.insert("mitmAlias".into(), kv_map(conn, "mitmAlias")?);
    out.insert("pricing".into(), kv_map(conn, "pricing")?);

    Ok(Value::Object(out))
}

/// `exportDb()` narrowed to the named API-key providers.
///
/// Only `providerConnections` survives, and only rows whose `authType` is
/// `apikey` — an OAuth row has no key to back up, and a free/long-lived
/// credential is not a key either. The other sections are dropped so an import
/// of this file cannot touch them.
pub fn export_db_scoped(conn: &Connection, providers: &[&str]) -> DbResult<Value> {
    if providers.is_empty() || providers.iter().any(|p| p.trim().is_empty()) {
        return Err(DbError::Invalid("Select at least one provider".into()));
    }
    let mut out = Map::new();
    out.insert(
        "scope".into(),
        json!({"kind":"apikey-connections","providers":providers}),
    );
    out.insert(
        "providerConnections".into(),
        export_connections(conn, Some(providers))?,
    );
    Ok(Value::Object(out))
}

// Filter in SQLite so a one-provider export never loads unrelated credentials.
fn export_connections(conn: &Connection, providers: Option<&[&str]>) -> DbResult<Value> {
    let mut stmt = conn.prepare(if providers.is_some() {
        "SELECT * FROM providerConnections WHERE authType='apikey' AND provider IN (SELECT value FROM json_each(?))"
    } else {
        "SELECT * FROM providerConnections"
    })?;
    let filter = providers.map(serde_json::to_string).transpose()?;
    let rows = stmt.query_map(rusqlite::params_from_iter(filter), |r| {
        let data = parse_json(&r.get::<_, String>("data")?, json!({}));
        let mut map = match data {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        map.insert("id".into(), json!(r.get::<_, String>("id")?));
        map.insert("provider".into(), json!(r.get::<_, String>("provider")?));
        map.insert("authType".into(), json!(r.get::<_, String>("authType")?));
        map.insert("name".into(), opt(r.get::<_, Option<String>>("name")?));
        map.insert("email".into(), opt(r.get::<_, Option<String>>("email")?));
        map.insert("priority".into(), opt(r.get::<_, Option<i64>>("priority")?));
        map.insert("isActive".into(), json!(r.get::<_, i64>("isActive")? == 1));
        map.insert("createdAt".into(), json!(r.get::<_, String>("createdAt")?));
        map.insert("updatedAt".into(), json!(r.get::<_, String>("updatedAt")?));
        Ok(Value::Object(map))
    })?;
    Ok(Value::Array(rows.collect::<rusqlite::Result<_>>()?))
}

/// Validate section shapes before replacing any rows. An explicitly empty
/// array is meaningful, but a misspelled or malformed scope must never widen.
fn validate_backup(payload: &Map<String, Value>) -> DbResult<()> {
    let mut sections = 0;
    for key in ["settings", "modelAliases", "mitmAlias", "pricing"] {
        if let Some(value) = payload.get(key) {
            sections += 1;
            if !value.is_object() {
                return Err(DbError::Invalid(format!("Expected an object for {key}")));
            }
        }
    }
    for key in [
        "providerConnections",
        "providerNodes",
        "proxyPools",
        "apiKeys",
        "combos",
        "customModels",
    ] {
        let Some(value) = payload.get(key) else {
            continue;
        };
        sections += 1;
        let Some(rows) = value.as_array() else {
            return Err(DbError::Invalid(format!("Expected an array for {key}")));
        };
        let fields: &[&str] = match key {
            "providerConnections" => &["id", "provider"],
            "apiKeys" => &["id", "key"],
            "combos" => &["id", "name"],
            "customModels" => &["id", "providerAlias"],
            _ => &["id"],
        };
        for row in rows {
            for field in fields {
                // Older builds allowed blank identifiers for custom models.
                if row
                    .get(*field)
                    .and_then(Value::as_str)
                    .is_none_or(|s| key != "customModels" && s.trim().is_empty())
                {
                    return Err(DbError::Invalid(format!("Missing {field} in {key}")));
                }
            }
            if key == "apiKeys"
                && let Some(access) = row.get("access")
                && (!access["restricted"].is_boolean() || !access["allow"].is_array())
            {
                return Err(DbError::Invalid("Invalid API key access settings".into()));
            }
        }
    }
    if sections == 0 {
        return Err(DbError::Invalid(
            "No configuration sections in backup".into(),
        ));
    }
    let Some(scope) = payload.get("scope") else {
        if payload.contains_key("providerConnections") && sections == 1 && payload.len() != 1 {
            return Err(DbError::Invalid(
                "Unrecognized provider backup metadata".into(),
            ));
        }
        return Ok(());
    };
    let invalid = || DbError::Invalid("Invalid provider backup scope".into());
    let providers = scope
        .get("providers")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    let rows = payload
        .get("providerConnections")
        .and_then(Value::as_array)
        .ok_or_else(invalid)?;
    if scope.get("kind").and_then(Value::as_str) != Some("apikey-connections")
        || payload.len() != 2
        || providers.is_empty()
        || providers
            .iter()
            .any(|p| p.as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err(invalid());
    }
    let names: std::collections::HashSet<_> = providers.iter().filter_map(Value::as_str).collect();
    if rows.iter().any(|r| {
        r["authType"] != "apikey" || !names.contains(r["provider"].as_str().unwrap_or_default())
    }) {
        return Err(invalid());
    }
    Ok(())
}

fn opt<T: Into<Value>>(v: Option<T>) -> Value {
    v.map_or(Value::Null, Into::into)
}

fn kv_map(conn: &Connection, scope: &str) -> DbResult<Value> {
    let mut out = Map::new();
    for (k, v) in crate::kv_store::get_all(conn, scope)? {
        out.insert(k, parse_json(&v, Value::Null));
    }
    Ok(Value::Object(out))
}

fn kv_values(conn: &Connection, scope: &str) -> DbResult<Value> {
    Ok(Value::Array(
        crate::kv_store::get_all(conn, scope)?
            .into_iter()
            .map(|(_, v)| parse_json(&v, Value::Null))
            .collect(),
    ))
}

/// `importDb(payload)`.
///
/// Wipes every table the payload names and re-inserts it. A section it does not
/// name is left alone, so a scoped file restores additively; a full backup names
/// every section, so a full restore is unchanged. The whole thing runs in one
/// transaction, so a malformed payload leaves the database untouched. Must run
/// inside a transaction.
pub fn import_db(conn: &Connection, payload: &Value) -> DbResult<Value> {
    restore_config(conn, payload)?;
    export_db(conn)
}

/// Restore in the caller's write transaction without rebuilding a full export.
pub fn restore_config(conn: &Connection, payload: &Value) -> DbResult<()> {
    let payload = payload
        .as_object()
        .ok_or_else(|| DbError::Invalid("Invalid database payload".into()))?;
    validate_backup(payload)?;
    for table in [
        "settings",
        "providerNodes",
        "proxyPools",
        "apiKeys",
        "combos",
    ] {
        if payload.contains_key(table) {
            conn.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if let Some(scope) = payload.get("scope") {
        conn.execute("DELETE FROM providerConnections WHERE authType='apikey' AND provider IN (SELECT value FROM json_each(?))",[scope["providers"].to_string()])?;
        // A saved model list describes the accounts it was fetched with.
        conn.execute(
            "DELETE FROM kv WHERE scope = ? AND key IN (SELECT value FROM json_each(?))",
            [SCOPE_PROVIDER_MODELS, &scope["providers"].to_string()],
        )?;
    } else if payload.contains_key("providerConnections") {
        conn.execute("DELETE FROM providerConnections", [])?;
        conn.execute("DELETE FROM kv WHERE scope = ?", [SCOPE_PROVIDER_MODELS])?;
    }
    for scope in ["modelAliases", "customModels", "mitmAlias", "pricing"] {
        if payload.contains_key(scope) {
            conn.execute("DELETE FROM kv WHERE scope = ?", [scope])?;
        }
    }

    if let Some(s) = payload.get("settings") {
        conn.execute(
            "INSERT INTO settings(id, data) VALUES(1, ?) ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            [stringify_json(s)],
        )?;
    }

    if let Some(Value::Array(items)) = payload.get("providerConnections") {
        for c in items {
            let rest = take_rest(
                c,
                &[
                    "id",
                    "provider",
                    "authType",
                    "name",
                    "email",
                    "priority",
                    "isActive",
                    "createdAt",
                    "updatedAt",
                ],
            );
            conn.execute(
                "INSERT INTO providerConnections(id, provider, authType, name, email, priority, isActive, data, createdAt, updatedAt) VALUES(?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    str_field(c, "id"),
                    str_field(c, "provider"),
                    str_field_or(c, "authType", "oauth"),
                    opt_str(c, "name"),
                    opt_str(c, "email"),
                    // `priority || null` — 0 is falsy, so it stores NULL.
                    c.get("priority")
                        .and_then(Value::as_i64)
                        .filter(|n| *n != 0),
                    // `isActive === false ? 0 : 1` — only literal false deactivates.
                    i64::from(c.get("isActive") != Some(&Value::Bool(false))),
                    stringify_json(&rest),
                    str_field_or(c, "createdAt", &now_iso()),
                    str_field_or(c, "updatedAt", &now_iso()),
                ],
            )?;
        }
    }

    if let Some(Value::Array(items)) = payload.get("providerNodes") {
        for n in items {
            let rest = take_rest(n, &["id", "type", "name", "createdAt", "updatedAt"]);
            conn.execute(
                "INSERT INTO providerNodes(id, type, name, data, createdAt, updatedAt) VALUES(?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    str_field(n, "id"),
                    opt_str(n, "type"),
                    opt_str(n, "name"),
                    stringify_json(&rest),
                    str_field_or(n, "createdAt", &now_iso()),
                    str_field_or(n, "updatedAt", &now_iso()),
                ],
            )?;
        }
    }

    if let Some(Value::Array(items)) = payload.get("proxyPools") {
        for p in items {
            let rest = take_rest(
                p,
                &["id", "isActive", "testStatus", "createdAt", "updatedAt"],
            );
            conn.execute(
                "INSERT INTO proxyPools(id, isActive, testStatus, data, createdAt, updatedAt) VALUES(?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    str_field(p, "id"),
                    i64::from(p.get("isActive") != Some(&Value::Bool(false))),
                    str_field_or(p, "testStatus", "unknown"),
                    stringify_json(&rest),
                    str_field_or(p, "createdAt", &now_iso()),
                    str_field_or(p, "updatedAt", &now_iso()),
                ],
            )?;
        }
    }

    if let Some(Value::Array(items)) = payload.get("apiKeys") {
        for k in items {
            let access = k.get("access").cloned().unwrap_or(Value::Null);
            let restricted = access.get("restricted") == Some(&Value::Bool(true));
            let allow = access
                .get("allow")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let allow_json = Value::Array(
                crate::repos::api_keys::normalize_allow_list(&allow)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            )
            .to_string();
            conn.execute(
                "INSERT INTO apiKeys(id, key, name, machineId, isActive, createdAt, accessRestricted, accessAllow) VALUES(?, ?, ?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    str_field(k, "id"),
                    str_field(k, "key"),
                    opt_str(k, "name"),
                    opt_str(k, "machineId"),
                    i64::from(k.get("isActive") != Some(&Value::Bool(false))),
                    str_field_or(k, "createdAt", &now_iso()),
                    i64::from(restricted),
                    allow_json,
                ],
            )?;
        }
    }

    if let Some(Value::Array(items)) = payload.get("combos") {
        for c in items {
            conn.execute(
                "INSERT INTO combos(id, name, kind, models, createdAt, updatedAt) VALUES(?, ?, ?, ?, ?, ?)",
                rusqlite::params![
                    str_field(c, "id"),
                    str_field(c, "name"),
                    truthy_str_or_null(c, "kind"),
                    // `stringifyJson(c.models || [])` — any falsy value becomes `[]`.
                    stringify_json(&falsy_to_array(c.get("models"))),
                    str_field_or(c, "createdAt", &now_iso()),
                    str_field_or(c, "updatedAt", &now_iso()),
                ],
            )?;
        }
    }

    if let Some(Value::Object(aliases)) = payload.get("modelAliases") {
        for (alias, model) in aliases {
            conn.execute(
                "INSERT INTO kv(scope, key, value) VALUES('modelAliases', ?, ?)",
                rusqlite::params![alias, stringify_json(model)],
            )?;
        }
    }

    if let Some(Value::Array(models)) = payload.get("customModels") {
        for m in models {
            let key = crate::repos::aliases::custom_key(
                m["providerAlias"].as_str().unwrap_or_default(),
                m["id"].as_str().unwrap_or_default(),
                m["type"].as_str().unwrap_or("llm"),
            );
            conn.execute(
                "INSERT INTO kv(scope, key, value) VALUES('customModels', ?, ?)",
                rusqlite::params![key, stringify_json(m)],
            )?;
        }
    }

    if let Some(Value::Object(mappings)) = payload.get("mitmAlias") {
        for (tool, v) in mappings {
            conn.execute(
                "INSERT INTO kv(scope, key, value) VALUES('mitmAlias', ?, ?)",
                rusqlite::params![
                    tool,
                    stringify_json(&json!(v.as_object().cloned().unwrap_or_default()))
                ],
            )?;
        }
    }

    if let Some(Value::Object(providers)) = payload.get("pricing") {
        for (provider, models) in providers {
            conn.execute(
                "INSERT INTO kv(scope, key, value) VALUES('pricing', ?, ?)",
                rusqlite::params![
                    provider,
                    stringify_json(&json!(models.as_object().cloned().unwrap_or_default()))
                ],
            )?;
        }
    }

    Ok(())
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_string)
}

/// `v[key] || default` — an absent **or empty** string falls back. The
/// reference binds `x || "default"`, where `""` is falsy, so a plain
/// `unwrap_or` would keep an empty string the reference replaces.
fn str_field_or(v: &Value, key: &str, default: &str) -> String {
    str_field(v, key)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// `v[key] || null` — a falsy value (`null`, `false`, `0`, `""`) becomes SQL
/// NULL; any other value is kept as its JSON text.
fn truthy_str_or_null(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(value) if !crate::json_col::is_falsy(value) => match value {
            Value::String(s) => Some(s.clone()),
            other => Some(other.to_string()),
        },
        _ => None,
    }
}

fn opt_str(v: &Value, key: &str) -> Option<String> {
    match v.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// `c.models || []` — a missing, `null`, `false`, `0` or `""` value becomes an
/// empty array; a truthy value is kept as-is.
fn falsy_to_array(v: Option<&Value>) -> Value {
    match v {
        Some(v) if !crate::json_col::is_falsy(v) => v.clone(),
        _ => json!([]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kv_store;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        for t in crate::schema::TABLES {
            conn.execute_batch(&t.create_sql()).unwrap();
        }
        conn
    }

    #[test]
    fn round_trips_every_section() {
        let conn = db();
        let payload = json!({
            "settings": { "cloudEnabled": true },
            "providerConnections": [{
                "id": "c1", "provider": "openai", "authType": "oauth",
                "name": "Acct", "email": "a@b.c", "priority": 3, "isActive": true,
                "createdAt": "2026-01-01T00:00:00.000Z",
                "updatedAt": "2026-01-02T00:00:00.000Z",
                "accessToken": "tok"
            }],
            "providerNodes": [{ "id": "n1", "type": "openai-compatible", "name": "Node",
                "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z",
                "baseUrl": "http://x" }],
            "proxyPools": [{ "id": "p1", "isActive": true, "testStatus": "active",
                "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z",
                "proxyUrl": "http://y" }],
            "apiKeys": [{ "id": "k1", "key": "sk-x", "name": "Key", "machineId": "m",
                "isActive": true, "createdAt": "2026-01-01T00:00:00.000Z",
                "access": { "restricted": true, "allow": ["Main", "cx/gpt-5.6-terra"] } }],
            "combos": [{ "id": "cb1", "name": "Combo", "kind": null, "models": ["a"],
                "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z" }],
            "modelAliases": { "fast": "gpt-4o-mini" },
            "customModels": [{ "providerAlias": "oc", "id": "m1", "type": "llm", "name": "M" }],
            "mitmAlias": {},
            "pricing": { "openai": { "gpt-4o": { "input": 1 } } },
        });

        let exported = import_db(&conn, &payload).unwrap();
        assert_eq!(exported["settings"]["cloudEnabled"], json!(true));
        assert_eq!(
            exported["providerConnections"][0]["accessToken"],
            json!("tok")
        );
        assert_eq!(exported["providerConnections"][0]["isActive"], json!(true));
        assert_eq!(exported["providerNodes"][0]["baseUrl"], json!("http://x"));
        assert_eq!(exported["proxyPools"][0]["proxyUrl"], json!("http://y"));
        assert_eq!(exported["apiKeys"][0]["key"], json!("sk-x"));
        // A restricted key must survive the round trip; dropping `access` here
        // would silently widen it to unrestricted.
        assert_eq!(
            exported["apiKeys"][0]["access"],
            json!({ "restricted": true, "allow": ["Main", "cx/gpt-5.6-terra"] })
        );
        assert_eq!(exported["combos"][0]["models"], json!(["a"]));
        assert_eq!(exported["modelAliases"]["fast"], json!("gpt-4o-mini"));
        assert_eq!(exported["customModels"][0]["name"], json!("M"));
        assert_eq!(exported["pricing"]["openai"]["gpt-4o"]["input"], json!(1));
    }

    #[test]
    fn import_replaces_previous_rows() {
        let conn = db();
        import_db(
            &conn,
            &json!({ "apiKeys": [{ "id": "k1", "key": "sk-1" }] }),
        )
        .unwrap();
        let out = import_db(
            &conn,
            &json!({ "apiKeys": [{ "id": "k2", "key": "sk-2" }] }),
        )
        .unwrap();
        assert_eq!(out["apiKeys"].as_array().unwrap().len(), 1);
        assert_eq!(out["apiKeys"][0]["id"], json!("k2"));
    }

    #[test]
    fn is_active_only_trips_on_literal_false() {
        let conn = db();
        let out = import_db(
            &conn,
            &json!({ "providerConnections": [
                { "id": "a", "provider": "p", "isActive": false },
                { "id": "b", "provider": "p", "isActive": 0 },
                { "id": "c", "provider": "p" }
            ]}),
        )
        .unwrap();
        let by_id = |id: &str| {
            out["providerConnections"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == json!(id))
                .unwrap()
                .clone()
        };
        assert_eq!(by_id("a")["isActive"], json!(false));
        assert_eq!(
            by_id("b")["isActive"],
            json!(true),
            "0 is not literal false"
        );
        assert_eq!(by_id("c")["isActive"], json!(true));
    }

    #[test]
    fn import_coerces_falsy_combo_models_to_an_empty_array() {
        let conn = db();
        let out = import_db(
            &conn,
            &json!({ "combos": [
                { "id": "c0", "name": "n0", "models": 0 },
                { "id": "c1", "name": "n1", "models": "" },
                { "id": "c2", "name": "n2", "models": null },
                { "id": "c3", "name": "n3" },
                { "id": "c4", "name": "n4", "models": ["a", "b"] }
            ]}),
        )
        .unwrap();
        let models = |id: &str| {
            out["combos"]
                .as_array()
                .unwrap()
                .iter()
                .find(|c| c["id"] == json!(id))
                .unwrap()["models"]
                .clone()
        };
        for id in ["c0", "c1", "c2", "c3"] {
            assert_eq!(models(id), json!([]), "{id} should coerce to []");
        }
        assert_eq!(models("c4"), json!(["a", "b"]));
    }

    #[test]
    fn non_object_payload_is_rejected() {
        let conn = db();
        assert!(import_db(&conn, &json!([])).is_err());
        assert!(import_db(&conn, &json!("nope")).is_err());
    }

    #[test]
    fn a_scoped_export_keeps_only_the_named_api_key_rows() {
        let conn = db();
        import_db(
            &conn,
            &json!({
                "providerConnections": [
                    {"id": "a", "provider": "deepseek", "authType": "apikey", "apiKey": "sk-a"},
                    {"id": "b", "provider": "mistral", "authType": "apikey", "apiKey": "sk-b"},
                    {"id": "c", "provider": "codex", "authType": "oauth", "accessToken": "tok"},
                ],
            }),
        )
        .unwrap();

        let out = export_db_scoped(&conn, &["deepseek", "codex"]).unwrap();
        let rows = out["providerConnections"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "only the named apikey row survives");
        assert_eq!(rows[0]["id"], json!("a"));
        // A scoped file carries no other section, so importing one cannot wipe
        // the tables it never mentioned.
        assert!(out.get("settings").is_none());
        assert!(out.get("apiKeys").is_none());
        assert!(out.get("combos").is_none());
        assert_eq!(out["scope"]["kind"], json!("apikey-connections"));
    }

    #[test]
    fn importing_a_scoped_file_leaves_unmentioned_tables_alone() {
        let conn = db();
        import_db(
            &conn,
            &json!({
                "settings": {"cloudEnabled": true},
                "providerConnections": [
                    {"id": "keep", "provider": "mistral", "authType": "apikey", "apiKey": "sk-m"},
                ],
                "apiKeys": [{"id": "k1", "key": "sk-9router-x"}],
            }),
        )
        .unwrap();

        // A scoped file names only its own connection.
        let scoped = export_db_scoped(&conn, &["deepseek"]).unwrap();
        let mut scoped = scoped;
        scoped["providerConnections"] = json!([
            {"id": "new", "provider": "deepseek", "authType": "apikey", "apiKey": "sk-d"},
        ]);
        import_db(&conn, &scoped).unwrap();

        let full = export_db(&conn).unwrap();
        let mut ids: Vec<&str> = full["providerConnections"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|r| r["id"].as_str())
            .collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            vec!["keep", "new"],
            "the scoped restore replaces only its own providers"
        );
        assert_eq!(
            full["apiKeys"][0]["key"],
            json!("sk-9router-x"),
            "untouched"
        );
        assert_eq!(full["settings"]["cloudEnabled"], json!(true), "untouched");
    }

    #[test]
    fn a_restore_drops_the_model_lists_of_the_accounts_it_replaces() {
        let conn = db();
        let saved = |conn: &Connection| {
            ["deepseek", "mistral"].map(|provider| {
                kv_store::get(conn, SCOPE_PROVIDER_MODELS, provider)
                    .unwrap()
                    .is_some()
            })
        };
        for provider in ["deepseek", "mistral"] {
            kv_store::set(&conn, SCOPE_PROVIDER_MODELS, provider, "{}").unwrap();
        }
        import_db(&conn, &json!({ "combos": [] })).unwrap();
        assert_eq!(saved(&conn), [true, true]);
        let mut scoped = export_db_scoped(&conn, &["deepseek"]).unwrap();
        scoped["providerConnections"] = json!([
            {"id": "new", "provider": "deepseek", "authType": "apikey", "apiKey": "sk-d"},
        ]);
        import_db(&conn, &scoped).unwrap();
        assert_eq!(saved(&conn), [false, true]);
        import_db(&conn, &json!({ "providerConnections": [] })).unwrap();
        assert_eq!(saved(&conn), [false, false]);
    }

    #[test]
    fn backup_json_exports_keys_from_before_access_controls() {
        let conn = db();
        import_db(
            &conn,
            &json!({"apiKeys": [{"id": "legacy", "key": "sk-9router-legacy"}]}),
        )
        .unwrap();
        conn.execute_batch(
            "ALTER TABLE apiKeys DROP COLUMN accessRestricted;
             ALTER TABLE apiKeys DROP COLUMN accessAllow;",
        )
        .unwrap();

        let payload: Value = serde_json::from_str(&export_backup_json(&conn).unwrap()).unwrap();
        assert_eq!(payload["apiKeys"][0]["id"], json!("legacy"));
        assert_eq!(
            payload["apiKeys"][0]["access"],
            json!({"restricted": false, "allow": []})
        );
    }

    #[test]
    fn export_defaults_missing_sections() {
        let conn = db();
        let out = export_db(&conn).unwrap();
        assert_eq!(out["modelAliases"], json!({}));
        assert_eq!(out["customModels"], json!([]));
        assert_eq!(out["mitmAlias"], json!({}));
        assert_eq!(out["pricing"], json!({}));
        assert_eq!(out["providerConnections"], json!([]));
    }
    #[test]
    fn invalid_sections_or_scope_cannot_erase_existing_data() {
        let mut conn = db();
        let before=import_db(&conn,&json!({"providerConnections":[{"id":"keep","provider":"p","authType":"oauth"},{"id":"key","provider":"p","authType":"apikey"}]})).unwrap();
        let scope = json!({"kind":"apikey-connections","providers":["p"]});
        for payload in [
            json!({}),
            json!({"providerConnections":null}),
            json!({"apiKeys":[{"id":"x","key":"key","access":{"restricted":"yes"}}]}),
            json!({"Scope":scope,"providerConnections":[]}),
            json!({"apiKeys":[{"id":"a","key":"same"},{"id":"b","key":"same"}]}),
            json!({"combos":[{"id":"a","name":"same"},{"id":"b","name":"same"}]}),
            json!({"customModels":[{"id":"m","providerAlias":"p"},{"id":"m","providerAlias":"p"}]}),
            json!({"providerConnections":[{}]}),
            json!({"scope":{"kind":"apikey-connections","providers":[]},"providerConnections":[]}),
            json!({"scope":scope,"providerConnections":[],"settings":{}}),
            json!({"scope":scope,"providerConnections":[{"id":"q","provider":"q","authType":"apikey"}]}),
            json!({"scope":scope,"providerConnections":[{"id":"keep","provider":"p","authType":"apikey"}]}),
        ] {
            let tx = conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
                .unwrap();
            assert!(restore_config(&tx, &payload).is_err(), "{payload}");
            tx.rollback().unwrap();
            assert_eq!(export_db(&conn).unwrap(), before);
        }
        assert!(export_db_scoped(&conn, &[]).is_err());
    }
    #[test]
    fn legacy_custom_model_ids_round_trip() {
        let conn = db();
        let models = json!([{"id":"","providerAlias":"legacy","type":"llm"}]);
        let out = import_db(&conn, &json!({"customModels":models})).unwrap();
        assert_eq!(out["customModels"], models);
    }
}
