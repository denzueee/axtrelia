//! Version 1 of the public API.

use axum::Router;
use axum::extract::State;
use axum::middleware::from_fn_with_state;
use axum::response::IntoResponse;
use axum::routing::get;
use serde_json::json;
use shared_infra::db::{RlsContext, begin};
use tenancy::memberships::{self, MembershipStatus};

use crate::caller::{Caller, require_caller};
use crate::error::{ApiError, ok};
use crate::http::AppState;

/// Every route here requires a valid token: the layer is applied to the router, not left to
/// each handler. `route_layer` keeps unknown paths a plain 404.
pub fn routes(state: AppState) -> Router<AppState> {
    Router::new()
        .route("/me", get(me))
        .route_layer(from_fn_with_state(state, require_caller))
}

/// The caller and the organizations it belongs to. This is how a client learns which
/// organization ids it may work in; it needs no organization context itself.
async fn me(State(state): State<AppState>, caller: Caller) -> Result<impl IntoResponse, ApiError> {
    let user = caller.user;
    let ctx = RlsContext::identity(user.subject.clone(), user.id.0);
    let mut tx = begin(&state.pool, &ctx).await?;
    let list = memberships::for_user(&mut tx, user.id).await?;
    let memberships: Vec<_> = list
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id.0,
                "organization_id": m.organization_id.0,
                "status": match m.status {
                    MembershipStatus::Active => "active",
                    MembershipStatus::Suspended => "suspended",
                },
            })
        })
        .collect();
    Ok(ok(json!({
        "user": { "id": user.id.0, "display_name": user.display_name },
        "memberships": memberships,
    })))
}
