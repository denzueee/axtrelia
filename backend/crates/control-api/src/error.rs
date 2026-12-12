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
        let mut response = (status, Json(body)).into_response();
        if status == StatusCode::UNAUTHORIZED {
            response.headers_mut().insert(
                axum::http::header::WWW_AUTHENTICATE,
                axum::http::HeaderValue::from_static("Bearer"),
            );
        }
        response
    }
}

impl From<tenancy::TenancyError> for ApiError {
    fn from(error: tenancy::TenancyError) -> Self {
        use tenancy::TenancyError;
        Self(match error {
            TenancyError::NotFound => AppError::NotFound,
            TenancyError::Conflict => AppError::Conflict("it already exists".into()),
            TenancyError::Forbidden => AppError::PermissionDenied,
            TenancyError::Database(e) => database_error(e),
        })
    }
}

impl From<connections::ConnectionError> for ApiError {
    fn from(error: connections::ConnectionError) -> Self {
        use connections::ConnectionError;
        let invalid = |field: &str, issue: &str| {
            AppError::Validation(vec![shared_kernel::ErrorDetail {
                field: Some(field.to_string()),
                issue: issue.to_string(),
            }])
        };
        Self(match error {
            ConnectionError::NotFound => AppError::NotFound,
            ConnectionError::Conflict => AppError::Conflict("it already exists".into()),
            ConnectionError::InUse => {
                AppError::Conflict("data points still read through it".into())
            }
            ConnectionError::CredentialsRequired => {
                invalid("credentials", "required_when_settings_change")
            }
            ConnectionError::DuplicateCredential => invalid("credentials", "given_twice"),
            fault @ (ConnectionError::Unreadable | ConnectionError::Sealing) => {
                AppError::Internal(Box::new(fault))
            }
            ConnectionError::Database(e) => database_error(e),
        })
    }
}

impl From<runtimes::RuntimeError> for ApiError {
    fn from(error: runtimes::RuntimeError) -> Self {
        use runtimes::RuntimeError;
        Self(match error {
            RuntimeError::NotFound => AppError::NotFound,
            RuntimeError::Conflict => AppError::Conflict("the name is already used".into()),
            // One answer for a wrong, used or expired token and for a revoked runtime.
            RuntimeError::Refused => AppError::PermissionDenied,
            RuntimeError::BadKey => AppError::Validation(vec![shared_kernel::ErrorDetail {
                field: Some("public_key".into()),
                issue: "not_a_valid_key".into(),
            }]),
            RuntimeError::Database(e) => database_error(e),
        })
    }
}

impl From<devices::DeviceError> for ApiError {
    fn from(error: devices::DeviceError) -> Self {
        use devices::DeviceError;
        Self(match error {
            DeviceError::NotFound => AppError::NotFound,
            DeviceError::Conflict => AppError::Conflict("the name is already used".into()),
            DeviceError::UnknownParent(which) => {
                AppError::Validation(vec![shared_kernel::ErrorDetail {
                    field: Some(format!("{which}_id")),
                    issue: "no_such_thing_in_this_environment".to_string(),
                }])
            }
            DeviceError::Database(e) => database_error(e),
        })
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(error: sqlx::Error) -> Self {
        Self(database_error(error))
    }
}

/// A database that cannot be reached is a retryable 503, matching `/readyz`. Anything else is
/// a fault in the service.
pub(crate) fn database_error(error: sqlx::Error) -> AppError {
    let unreachable = match &error {
        sqlx::Error::Io(_)
        | sqlx::Error::Tls(_)
        | sqlx::Error::PoolTimedOut
        | sqlx::Error::PoolClosed
        | sqlx::Error::WorkerCrashed => true,
        // SQLSTATE class 08 is a connection failure, 57P an operator shutdown or restart.
        sqlx::Error::Database(e) => e
            .code()
            .is_some_and(|c| c.starts_with("08") || c.starts_with("57P")),
        _ => false,
    };
    if unreachable {
        AppError::Unavailable(error.to_string())
    } else {
        AppError::Internal(Box::new(error))
    }
}

/// Success envelope: `{ "data": ..., "meta": { "request_id": ... } }`.
pub fn ok<T: serde::Serialize>(data: T) -> Json<serde_json::Value> {
    Json(json!({ "data": data, "meta": { "request_id": current_request_id() } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unreachable_database_is_retryable_and_other_faults_are_not() {
        assert_eq!(database_error(sqlx::Error::PoolTimedOut).status(), 503);
        assert_eq!(database_error(sqlx::Error::PoolClosed).status(), 503);
        assert_eq!(database_error(sqlx::Error::RowNotFound).status(), 500);
    }
}
