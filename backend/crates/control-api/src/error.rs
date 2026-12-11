use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;
use shared_kernel::AppError;

tokio::task_local! {
    /// Id of the request being handled; set by the request-id middleware.
    pub static REQUEST_ID: String;
}

pub fn current_request_id() -> String {
    REQUEST_ID.try_with(Clone::clone).unwrap_or_default()
}

/// Wraps [`AppError`] so handlers can return it and get the standard error envelope.
#[derive(Debug)]
pub struct ApiError(pub AppError);

impl From<AppError> for ApiError {
    fn from(e: AppError) -> Self {
        Self(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let err = self.0;
        let request_id = current_request_id();
        match &err {
            AppError::Internal(cause) => {
                tracing::error!(request_id = %request_id, error = %cause, "internal error");
            }
            AppError::Unavailable(cause) => {
                tracing::warn!(request_id = %request_id, error = %cause, "service unavailable");
            }
            _ => {}
        }
        let status =
            StatusCode::from_u16(err.status()).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        let body = json!({
            "error": {
                "code": err.code(),
                "message": err.public_message(),
                "details": err.details(),
                "request_id": request_id,
            }
        });
        (status, Json(body)).into_response()
    }
}

/// Success envelope: `{ "data": ..., "meta": { "request_id": ... } }`.
pub fn ok<T: serde::Serialize>(data: T) -> Json<serde_json::Value> {
    Json(json!({ "data": data, "meta": { "request_id": current_request_id() } }))
}
