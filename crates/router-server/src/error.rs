//! The JSON error shape every dashboard route returns.
//!
//! Most routes answer with `{ error: <message> }` at a status code, plus a
//! handful of hand-written `{ error, retryAfter, resetHint }` bodies. The
//! frontend reads `.error` as a string, so the field name and the string-ness
//! are the contract.

use axum::Json;
use axum::extract::{FromRequest, Request};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

/// An error that becomes `{"error": "..."}` with a status code.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: StatusCode,
    pub message: String,
    /// Extra top-level fields, e.g. `retryAfter` on a lockout.
    ///
    /// Boxed so `ApiError` stays small enough that a `Result<T, ApiError>` does
    /// not trip `clippy::result_large_err` on every route that returns one.
    pub extra: Option<Box<Value>>,
}

impl ApiError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            extra: None,
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }

    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }

    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }

    pub fn with_extra(mut self, extra: Value) -> Self {
        self.extra = Some(Box::new(extra));
        self
    }
}

impl From<router_db::DbError> for ApiError {
    fn from(e: router_db::DbError) -> Self {
        // The `DbError` Display carries absolute filesystem paths (the `Io`
        // variant) and SQLite internals. Those go to the log, not the client:
        // the response is a plain 500 so a local path never reaches a caller
        // that may be remote.
        tracing::error!(target: "router_server::error", "database error: {e}");
        Self::internal("Internal server error")
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut body = serde_json::Map::new();
        body.insert("error".into(), json!(self.message));
        if let Some(Value::Object(extra)) = self.extra.map(|boxed| *boxed) {
            for (k, v) in extra {
                body.insert(k, v);
            }
        }
        (self.status, Json(Value::Object(body))).into_response()
    }
}

/// A JSON request body that fails as an [`ApiError`]: 413 when it is over the
/// size limit, 400 for anything else the client got wrong.
pub struct JsonBody(pub Value);

impl<S: Send + Sync> FromRequest<S> for JsonBody {
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, ApiError> {
        match Json::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                Err(ApiError::new(error.status(), "Request body is too large"))
            }
            Err(_) => Err(ApiError::bad_request("Invalid JSON body")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    async fn body_json(response: Response) -> Value {
        let bytes = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn error_body_is_an_object_with_a_string_error() {
        let response = ApiError::unauthorized("Unauthorized").into_response();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        let body = body_json(response).await;
        assert_eq!(body, json!({ "error": "Unauthorized" }));
    }

    #[tokio::test]
    async fn extras_follow_the_error() {
        let response = ApiError::forbidden("locked")
            .with_extra(json!({ "retryAfter": 30, "resetHint": "hint" }))
            .into_response();
        let body = body_json(response).await;
        assert_eq!(body["error"], json!("locked"));
        assert_eq!(body["retryAfter"], json!(30));
        assert_eq!(body["resetHint"], json!("hint"));
        // `error` first, then the extras, matching the literal the route writes.
        let keys: Vec<&String> = body.as_object().unwrap().keys().collect();
        assert_eq!(keys, vec!["error", "retryAfter", "resetHint"]);
    }
}
