//! Saved provider model lists, one `kv` row per provider.
//!
//! The row is `{provider, models, syncedAt, routable?, metadata?}` under the
//! `providerModels` scope, the layout 9router writes, so either install can read
//! the other's lists. It describes what one account can reach. Changing that
//! account, or removing the provider's last one, therefore drops the row.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use serde_json::Value;

use crate::error::DbResult;
use crate::json_col::{parse_json, stringify_json};
use crate::kv_store::{self, SCOPE_PROVIDER_MODELS};
use crate::repos::connections::get_provider_connection_by_id;

/// A provider with an active connection, and when its saved list was fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatalogProvider {
    pub provider: String,
    pub synced_at: Option<i64>,
}

/// The saved lists of the named providers. A row that is malformed, empty or
/// filed under another provider's key is skipped, never repaired.
pub fn read_provider_catalogs(
    conn: &Connection,
    providers: &HashSet<String>,
) -> DbResult<HashMap<String, Value>> {
    let mut catalogs = HashMap::new();
    for provider in providers {
        let Some(raw) = kv_store::get(conn, SCOPE_PROVIDER_MODELS, provider)? else {
            continue;
        };
        let entry = parse_json(&raw, Value::Null);
        let has_models = entry["models"].as_array().is_some_and(|m| !m.is_empty());
        if entry["provider"].as_str() == Some(provider) && has_models {
            catalogs.insert(provider.clone(), entry);
        }
    }
    Ok(catalogs)
}

/// Every provider with an active connection. The timestamp is read in SQL so the
/// minute scan never parses a whole model list.
pub fn list_catalog_providers(conn: &Connection) -> DbResult<Vec<CatalogProvider>> {
    let mut stmt = conn.prepare(
        "SELECT DISTINCT c.provider,
                CASE WHEN json_valid(kv.value) THEN json_extract(kv.value, '$.syncedAt') END
         FROM providerConnections c
         LEFT JOIN kv ON kv.scope = ? AND kv.key = c.provider
         WHERE c.isActive = 1",
    )?;
    let rows = stmt.query_map([SCOPE_PROVIDER_MODELS], |row| {
        let synced_at = match row.get_ref(1)? {
            rusqlite::types::ValueRef::Integer(ms) => Some(ms),
            _ => None,
        };
        Ok(CatalogProvider {
            provider: row.get(0)?,
            synced_at,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Save a list fetched with `connection`. Returns `false` without writing when
/// that connection was paused, removed or repointed while the fetch ran. Must
/// run inside a transaction.
pub fn save_provider_catalog(
    conn: &Connection,
    connection: &Value,
    catalog: &Value,
) -> DbResult<bool> {
    let id = connection["id"].as_str().unwrap_or_default();
    let Some(current) = get_provider_connection_by_id(conn, id)? else {
        return Ok(false);
    };
    if current["isActive"] != true || source_changed(connection, &current) {
        return Ok(false);
    }
    let provider = connection["provider"].as_str().unwrap_or_default();
    kv_store::set(
        conn,
        SCOPE_PROVIDER_MODELS,
        provider,
        &stringify_json(catalog),
    )?;
    Ok(true)
}

/// Whether two versions of a connection can see different models. A refreshed
/// OAuth token is still the same account; a pasted access token is not.
pub(crate) fn source_changed(before: &Value, after: &Value) -> bool {
    let differs = |key: &str| {
        let present = |v: &Value| v.get(key).filter(|v| !v.is_null()).cloned();
        present(before) != present(after)
    };
    let specific_differs = |key: &str| {
        let present = |v: &Value| {
            v.get("providerSpecificData")
                .and_then(|data| data.get(key))
                .filter(|v| !v.is_null())
                .cloned()
        };
        present(before) != present(after)
    };
    ["provider", "apiKey", "email", "authType", "projectId"]
        .into_iter()
        .any(differs)
        || (before["authType"] == "access_token" && differs("accessToken"))
        || ["baseUrl", "region", "chatgptAccountId", "projectId"]
            .into_iter()
            .any(specific_differs)
}

/// Drop the provider's saved list unless another of its connections remains.
pub(crate) fn clear_unused_catalog(
    conn: &Connection,
    provider: &str,
    exclude_id: &str,
) -> DbResult<()> {
    conn.execute(
        "DELETE FROM kv WHERE scope = ? AND key = ? AND NOT EXISTS
           (SELECT 1 FROM providerConnections WHERE provider = ? AND id != ?)",
        [SCOPE_PROVIDER_MODELS, provider, provider, exclude_id],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repos::connections::{
        create_provider_connection, delete_provider_connection,
        delete_provider_connections_by_provider, update_provider_connection,
    };
    use serde_json::json;

    fn db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::migrations::ensure_schema(&conn).unwrap();
        conn
    }

    fn account(conn: &Connection, name: &str) -> Value {
        let data = json!({
            "provider": "deepseek", "authType": "apikey", "name": name, "apiKey": "k",
        });
        create_provider_connection(conn, &data).unwrap()
    }

    fn catalog() -> Value {
        json!({ "provider": "deepseek", "models": [{ "id": "a", "name": "A" }], "syncedAt": 5 })
    }

    fn saved(conn: &Connection) -> bool {
        let wanted = HashSet::from(["deepseek".to_string()]);
        !read_provider_catalogs(conn, &wanted).unwrap().is_empty()
    }

    #[test]
    fn a_saved_list_round_trips_and_reports_its_age() {
        let conn = db();
        let connection = account(&conn, "one");
        assert_eq!(
            list_catalog_providers(&conn).unwrap()[0].synced_at,
            None,
            "nothing saved yet"
        );
        assert!(save_provider_catalog(&conn, &connection, &catalog()).unwrap());
        let wanted = HashSet::from(["deepseek".to_string(), "mistral".to_string()]);
        let read = read_provider_catalogs(&conn, &wanted).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read["deepseek"], catalog());
        assert_eq!(
            list_catalog_providers(&conn).unwrap(),
            [CatalogProvider {
                provider: "deepseek".into(),
                synced_at: Some(5),
            }]
        );
    }

    #[test]
    fn malformed_rows_are_skipped_and_left_in_place() {
        let conn = db();
        account(&conn, "one");
        for raw in [
            "not json",
            r#"{"provider":"mistral","models":[{"id":"a"}]}"#,
            r#"{"provider":"deepseek","models":[]}"#,
        ] {
            kv_store::set(&conn, SCOPE_PROVIDER_MODELS, "deepseek", raw).unwrap();
            assert!(!saved(&conn), "{raw}");
            assert_eq!(list_catalog_providers(&conn).unwrap()[0].synced_at, None);
            let kept = kv_store::get(&conn, SCOPE_PROVIDER_MODELS, "deepseek").unwrap();
            assert_eq!(kept.as_deref(), Some(raw));
        }
    }

    #[test]
    fn a_list_from_a_changed_connection_is_not_saved() {
        let conn = db();
        let before = account(&conn, "one");
        let id = before["id"].as_str().unwrap();
        update_provider_connection(&conn, id, &json!({ "apiKey": "other" })).unwrap();
        assert!(!save_provider_catalog(&conn, &before, &catalog()).unwrap());

        let current = get_provider_connection_by_id(&conn, id).unwrap().unwrap();
        update_provider_connection(&conn, id, &json!({ "isActive": false })).unwrap();
        assert!(!save_provider_catalog(&conn, &current, &catalog()).unwrap());

        delete_provider_connection(&conn, id).unwrap();
        assert!(!save_provider_catalog(&conn, &current, &catalog()).unwrap());
        assert!(!saved(&conn));
    }

    #[test]
    fn only_a_new_identity_counts_as_a_new_source() {
        let oauth = json!({ "provider": "codex", "authType": "oauth", "accessToken": "a" });
        let mut refreshed = oauth.clone();
        refreshed["accessToken"] = json!("b");
        refreshed["email"] = Value::Null;
        assert!(!source_changed(&oauth, &refreshed));

        let mut pasted = oauth.clone();
        pasted["authType"] = json!("access_token");
        let mut replaced = pasted.clone();
        replaced["accessToken"] = json!("b");
        assert!(source_changed(&pasted, &replaced));

        let mut workspace = oauth.clone();
        workspace["providerSpecificData"] = json!({ "chatgptAccountId": "ws" });
        assert!(source_changed(&oauth, &workspace));
    }

    #[test]
    fn the_list_goes_with_its_last_account() {
        let conn = db();
        let first = account(&conn, "one");
        let second = account(&conn, "two");
        let id = |c: &Value| c["id"].as_str().unwrap().to_string();
        assert!(save_provider_catalog(&conn, &first, &catalog()).unwrap());

        // Another account still backs it.
        update_provider_connection(&conn, &id(&first), &json!({ "apiKey": "x" })).unwrap();
        delete_provider_connection(&conn, &id(&first)).unwrap();
        assert!(saved(&conn));

        // A rename is not a new source; a new key is.
        update_provider_connection(&conn, &id(&second), &json!({ "name": "renamed" })).unwrap();
        assert!(saved(&conn));
        update_provider_connection(&conn, &id(&second), &json!({ "apiKey": "x" })).unwrap();
        assert!(!saved(&conn));

        let current = get_provider_connection_by_id(&conn, &id(&second))
            .unwrap()
            .unwrap();
        assert!(save_provider_catalog(&conn, &current, &catalog()).unwrap());
        delete_provider_connections_by_provider(&conn, "deepseek").unwrap();
        assert!(!saved(&conn));
    }
}
