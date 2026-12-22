//! `keys/*`: the API-key CRUD routes.
//!
//! The machine id always comes from the server, never the request body — a
//! client-supplied id would mint keys bound to another machine.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use router_db::repos::key_limits::{KeyLimit, expiry_from_json};
use serde_json::{Value, json};

use crate::error::{ApiError, JsonBody};
use crate::state::AppState;

const KEY_ACCESS_MAX_ENTRIES: usize = 200;
const KEY_ACCESS_MAX_ENTRY_LENGTH: usize = 256;
const NAME_MAX_LENGTH: usize = 100;
const NOTE_MAX_LENGTH: usize = 500;

/// A trimmed name within bounds. Rejected rather than truncated.
fn validate_name(input: &Value) -> Result<String, String> {
    let name = input.as_str().map(str::trim).unwrap_or("");
    if name.is_empty() {
        return Err("Name is required".into());
    }
    if name.chars().count() > NAME_MAX_LENGTH {
        return Err(format!(
            "Name must be {NAME_MAX_LENGTH} characters or fewer"
        ));
    }
    Ok(name.to_string())
}

/// A trimmed note, or null when it is empty.
fn validate_note(input: &Value) -> Result<Value, String> {
    let note = match input {
        Value::Null => "",
        Value::String(note) => note.trim(),
        _ => return Err("Note must be a string".into()),
    };
    if note.chars().count() > NOTE_MAX_LENGTH {
        return Err(format!(
            "Note must be {NOTE_MAX_LENGTH} characters or fewer"
        ));
    }
    Ok(json!((!note.is_empty()).then_some(note)))
}

/// The validated changes of a `PUT` body; only present fields are returned.
fn validate_update(payload: &Value) -> Result<Value, String> {
    let mut update = serde_json::Map::new();
    if let Some(is_active) = payload.get("isActive") {
        update.insert("isActive".into(), is_active.clone());
    }
    if let Some(name) = payload.get("name") {
        update.insert("name".into(), json!(validate_name(name)?));
    }
    if let Some(note) = payload.get("note") {
        update.insert("note".into(), validate_note(note)?);
    }
    if let Some(access) = payload.get("access") {
        update.insert("access".into(), validate_key_access_input(access)?);
    }
    if let Some(limit) = payload.get("limit") {
        let limit = KeyLimit::from_json(limit)?;
        update.insert("limit".into(), json!(limit.map(KeyLimit::to_json)));
    }
    if let Some(expires_at) = payload.get("expiresAt") {
        let expires_at = expiry_from_json(expires_at)?;
        update.insert("expiresAt".into(), json!(expires_at));
    }
    Ok(Value::Object(update))
}

/// `validateKeyAccessInput`: reject rather than repair. A truncated allow list
/// would look accepted while silently granting less than the operator declared.
fn validate_key_access_input(input: &Value) -> Result<Value, String> {
    let Some(obj) = input.as_object() else {
        return Err("access must be an object { restricted, allow }".into());
    };
    let extra: Vec<&str> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| *k != "restricted" && *k != "allow")
        .collect();
    if !extra.is_empty() {
        return Err(format!("access: unexpected field(s) {}", extra.join(", ")));
    }
    let Some(restricted) = obj.get("restricted").and_then(Value::as_bool) else {
        return Err("access.restricted must be a boolean".into());
    };
    let allow = match obj.get("allow") {
        None => Vec::new(),
        Some(Value::Array(list)) => {
            if list.iter().any(|e| !e.is_string()) {
                return Err("access.allow must be an array of strings".into());
            }
            list.clone()
        }
        Some(_) => return Err("access.allow must be an array of strings".into()),
    };
    if allow.len() > KEY_ACCESS_MAX_ENTRIES {
        return Err(format!(
            "access.allow has more than {KEY_ACCESS_MAX_ENTRIES} entries"
        ));
    }
    if allow.iter().any(|e| {
        e.as_str()
            .is_some_and(|s| s.trim().chars().count() > KEY_ACCESS_MAX_ENTRY_LENGTH)
    }) {
        return Err(format!(
            "access.allow entries must be at most {KEY_ACCESS_MAX_ENTRY_LENGTH} characters"
        ));
    }
    let normalized = router_db::repos::api_keys::normalize_allow_list(&allow);
    Ok(json!({ "restricted": restricted, "allow": normalized }))
}

/// `GET /api/keys`.
pub async fn list(State(state): State<AppState>) -> Response {
    match state
        .read(router_db::repos::api_keys::get_api_keys_with_status)
        .await
    {
        Ok(keys) => Json(json!({ "keys": keys })).into_response(),
        Err(_) => ApiError::internal("Failed to fetch keys").into_response(),
    }
}

/// `POST /api/keys`.
pub async fn create(State(state): State<AppState>, JsonBody(payload): JsonBody) -> Response {
    let settings = validate_name(&payload["name"]).and_then(|name| {
        let limit = KeyLimit::from_json(&payload["limit"])?;
        let expires_at = expiry_from_json(&payload["expiresAt"])?;
        Ok((name, validate_note(&payload["note"])?, limit, expires_at))
    });
    let (name, note, limit, expires_at) = match settings {
        Ok(settings) => settings,
        Err(message) => return ApiError::bad_request(message).into_response(),
    };
    let Ok(machine_id) = router_db::identity::consistent_machine_id(&state.paths, None) else {
        return ApiError::internal("Failed to create key").into_response();
    };

    match state
        .write(move |tx| {
            let key = router_db::repos::api_keys::create_api_key(
                tx,
                Some(&name),
                &machine_id,
                limit,
                expires_at.as_deref(),
            )?;
            if !note.is_null() {
                let id = key["id"].as_str().unwrap_or("");
                router_db::repos::api_keys::update_api_key(tx, id, &json!({ "note": note }))?;
            }
            Ok(key)
        })
        .await
    {
        Ok(key) => (
            StatusCode::CREATED,
            Json(json!({
                "key": key.get("key").cloned().unwrap_or(Value::Null),
                "name": key.get("name").cloned().unwrap_or(Value::Null),
                "id": key.get("id").cloned().unwrap_or(Value::Null),
                "machineId": key.get("machineId").cloned().unwrap_or(Value::Null),
            })),
        )
            .into_response(),
        Err(_) => ApiError::internal("Failed to create key").into_response(),
    }
}

/// `GET /api/keys/{id}`.
pub async fn get(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state
        .read(move |conn| router_db::repos::api_keys::get_api_key_by_id(conn, &id))
        .await
    {
        Ok(Some(key)) => Json(json!({ "key": key })).into_response(),
        Ok(None) => ApiError::not_found("Key not found").into_response(),
        Err(_) => ApiError::internal("Failed to fetch key").into_response(),
    }
}

/// `PUT /api/keys/{id}`.
pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    JsonBody(payload): JsonBody,
) -> Response {
    let update = match validate_update(&payload) {
        Ok(update) => update,
        Err(message) => return ApiError::bad_request(message).into_response(),
    };
    match state
        .write(move |tx| router_db::repos::api_keys::update_api_key(tx, &id, &update))
        .await
    {
        Ok(Some(key)) => Json(json!({ "key": key })).into_response(),
        Ok(None) => ApiError::not_found("Key not found").into_response(),
        Err(_) => ApiError::internal("Failed to update key").into_response(),
    }
}

/// `DELETE /api/keys/{id}`.
pub async fn delete(State(state): State<AppState>, Path(id): Path<String>) -> Response {
    match state
        .write(move |tx| router_db::repos::api_keys::delete_api_key(tx, &id))
        .await
    {
        Ok(true) => Json(json!({ "message": "Key deleted successfully" })).into_response(),
        Ok(false) => ApiError::not_found("Key not found").into_response(),
        Err(_) => ApiError::internal("Failed to delete key").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_is_validated_field_by_field() {
        assert_eq!(
            validate_update(&json!({"name": " ci ", "note": "  ", "limit": null})),
            Ok(json!({"name": "ci", "note": null, "limit": null}))
        );
        for bad in [
            json!({"name": " "}),
            json!({"name": "x".repeat(101)}),
            json!({"note": 5}),
            json!({"note": "x".repeat(501)}),
            json!({"limit": {"type": "usd"}}),
            json!({"expiresAt": "soon"}),
            json!({"access": {"restricted": "yes"}}),
        ] {
            assert!(validate_update(&bad).is_err(), "{bad}");
        }
    }
}
