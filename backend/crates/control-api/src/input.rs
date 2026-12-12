//! Reading request bodies, with the standard error envelope on every failure.

use axum::Json;
use axum::extract::{FromRequest, Request};
use serde::de::DeserializeOwned;
use shared_kernel::{AppError, ErrorDetail};

use crate::error::ApiError;

/// A JSON body. Unknown fields are ignored: the tenant and every id come from the path and
/// the token, so an extra `organization_id` in a body changes nothing.
pub struct ApiJson<T>(pub T);

impl<S, T> FromRequest<S> for ApiJson<T>
where
    S: Send + Sync,
    T: DeserializeOwned,
{
    type Rejection = ApiError;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        match Json::<T>::from_request(request, state).await {
            Ok(Json(value)) => Ok(Self(value)),
            // The parser's own message can quote the input, so it is not passed on.
            Err(_) => Err(invalid(
                "body",
                "expected a JSON object with the required fields",
            )),
        }
    }
}

pub fn invalid(field: &str, issue: &str) -> ApiError {
    ApiError(AppError::Validation(vec![ErrorDetail {
        field: Some(field.to_string()),
        issue: issue.to_string(),
    }]))
}

/// A display name: trimmed, between 1 and `max` characters, without control characters.
pub fn clean_name(raw: &str, max: usize) -> Result<String, ApiError> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > max {
        return Err(invalid("name", &format!("must be 1 to {max} characters")));
    }
    if name.chars().any(char::is_control) {
        return Err(invalid("name", "must not contain control characters"));
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_and_bounded() {
        assert_eq!(clean_name("  Plant  ", 10).ok().as_deref(), Some("Plant"));
        assert!(clean_name("   ", 10).is_err());
        assert!(clean_name("a\nb", 10).is_err());
        assert!(clean_name(&"x".repeat(11), 10).is_err());
        // Length is counted in characters, not bytes.
        assert!(clean_name(&"é".repeat(10), 10).is_ok());
    }
}
