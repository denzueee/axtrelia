//! The authenticated caller of a request, resolved before any handler runs.

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use shared_infra::db::{RlsContext, begin};
use shared_kernel::AppError;
use tenancy::users::{self, User};

use crate::error::ApiError;
use crate::http::AppState;

/// A verified token plus the user row it maps to (created on first sight).
///
/// Handlers that take this argument cannot run without a valid token, so an endpoint that
/// forgets to check authentication does not compile into the protected set.
#[derive(Debug, Clone)]
pub struct Caller {
    pub user: User,
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .map(|v| v.to_str().map_err(|_| AppError::Unauthenticated))
            .transpose()?;
        let token = auth::bearer_token(header).map_err(|_| AppError::Unauthenticated)?;
        let identity = state
            .authenticator
            .verify(token)
            .map_err(|_| AppError::Unauthenticated)?;

        let mut tx = begin(&state.pool, &RlsContext::subject(identity.subject.clone())).await?;
        let user =
            users::find_or_create(&mut tx, &identity.subject, &identity.display_name).await?;
        tx.commit().await?;
        Ok(Caller { user })
    }
}
