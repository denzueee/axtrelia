//! The authenticated caller of a request, resolved before any handler runs.

use axum::extract::{FromRequestParts, Request, State};
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::Response;
use shared_infra::db::{RlsContext, begin};
use shared_kernel::AppError;
use tenancy::users::{self, User};

use crate::error::ApiError;
use crate::http::AppState;

/// A verified token plus the user row it maps to (created on first sight).
///
/// [`require_caller`] resolves it for every route of the protected router, so a handler is
/// authenticated whether or not it asks for the caller. Taking this as an argument only reads
/// that result, and refuses the request if the layer is missing.
#[derive(Debug, Clone)]
pub struct Caller {
    pub user: User,
}

/// Route layer that lets a request through only with a valid bearer token.
pub async fn require_caller(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let caller = authenticate(&state, request.headers()).await?;
    request.extensions_mut().insert(caller);
    Ok(next.run(request).await)
}

async fn authenticate(state: &AppState, headers: &HeaderMap) -> Result<Caller, ApiError> {
    let header = headers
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
        users::find_or_create(&mut tx, &identity.subject, identity.display_name.as_deref()).await?;
    tx.commit().await?;
    Ok(Caller { user })
}

impl<S: Send + Sync> FromRequestParts<S> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<Caller>()
            .cloned()
            .ok_or_else(|| ApiError(AppError::Unauthenticated))
    }
}
