//! The audit trail as the people who review it see it. Reading it is itself not audited: it
//! would add a row for every page.

use audit::{Entry, Filter, Outcome};
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{
    AppError, AssetId, AuditEventId, ConnectionId, DataPointId, DeploymentId, EnvironmentId,
    MembershipId, OrganizationId, ProjectId, RoleBindingId, RuntimeId, UserId, WorkflowId,
    WorkspaceId,
};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use crate::access::Tenant;
use crate::error::{ApiError, ok};
use crate::http::AppState;
use crate::input::invalid;

#[derive(Deserialize)]
pub struct Params {
    limit: Option<i64>,
    /// The `next` of the page before.
    before: Option<String>,
    /// Actions that start with this, such as `runtime.`.
    action: Option<String>,
    outcome: Option<String>,
}

const DEFAULT_LIMIT: i64 = 50;
const MAX_LIMIT: i64 = 200;

/// The id as the rest of the API shows it, by what it names. A kind this does not know stays
/// as it was stored, which is still unique.
fn public_id(kind: &str, id: Uuid) -> String {
    match kind {
        "user" => UserId(id).public(),
        "runtime" => RuntimeId(id).public(),
        "organization" => OrganizationId(id).public(),
        "membership" | "member" => MembershipId(id).public(),
        "workspace" => WorkspaceId(id).public(),
        "project" => ProjectId(id).public(),
        "environment" => EnvironmentId(id).public(),
        "role_binding" => RoleBindingId(id).public(),
        "connection" => ConnectionId(id).public(),
        "asset" => AssetId(id).public(),
        "data_point" => DataPointId(id).public(),
        "workflow" => WorkflowId(id).public(),
        "deployment" => DeploymentId(id).public(),
        _ => id.to_string(),
    }
}

fn entry_json(entry: &Entry) -> Result<Value, ApiError> {
    // A time from the database always formats; if one does not, that is a bug to see.
    let at = entry
        .at
        .format(&Rfc3339)
        .map_err(|error| ApiError(AppError::Internal(Box::new(error))))?;
    Ok(json!({
        "id": AuditEventId(entry.id).public(),
        "at": at,
        "actor_type": entry.actor_type,
        "actor_id": entry.actor_id.map(|id| public_id(&entry.actor_type, id)),
        "actor_name": entry.actor_name,
        "action": entry.action,
        "resource_type": entry.resource_type,
        "resource_id": entry.resource_id.map(|id| {
            public_id(entry.resource_type.as_deref().unwrap_or_default(), id)
        }),
        "outcome": entry.outcome,
        "request_id": entry.request_id,
        "detail": entry.detail,
    }))
}

/// A page of the trail, newest first. `next` is the cursor of the following page, or null on
/// the last one.
pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
    Query(params): Query<Params>,
) -> Result<impl IntoResponse, ApiError> {
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let before = params
        .before
        .as_deref()
        .map(|text| {
            AuditEventId::from_public(text).ok_or_else(|| invalid("before", "not_a_valid_cursor"))
        })
        .transpose()?;
    let outcome = params
        .outcome
        .as_deref()
        .map(|text| {
            Outcome::parse(text)
                .ok_or_else(|| invalid("outcome", "expected allowed, denied or failed"))
        })
        .transpose()?;
    let action = params.action.as_deref().filter(|a| !a.is_empty());
    if action.is_some_and(|a| a.len() > 100) {
        return Err(invalid("action", "at_most_100_characters"));
    }
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let entries = audit::list(
        &mut tx,
        &Filter {
            before: before.map(|id| id.0),
            action_prefix: action,
            outcome,
        },
        // One more than the page, to know whether there is another.
        limit + 1,
    )
    .await
    .map_err(crate::error::database_error)?;
    let more = i64::try_from(entries.len()).unwrap_or(i64::MAX) > limit;
    let page: Vec<&Entry> = entries
        .iter()
        .take(usize::try_from(limit).unwrap_or(0))
        .collect();
    let next = if more {
        page.last().map(|e| AuditEventId(e.id).public())
    } else {
        None
    };
    Ok(ok(json!({
        "events": page.iter().map(|e| entry_json(e)).collect::<Result<Vec<_>, _>>()?,
        "next": next,
    })))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::public_id;
    use uuid::Uuid;

    #[test]
    fn ids_are_shown_as_the_rest_of_the_api_shows_them() {
        let id = Uuid::now_v7();
        assert!(public_id("runtime", id).starts_with("rtm_"));
        assert!(public_id("user", id).starts_with("usr_"));
        assert!(public_id("data_point", id).starts_with("dpt_"));
        assert!(public_id("role_binding", id).starts_with("rb_"));
        // A kind it does not know, or none, keeps the id as stored.
        assert_eq!(public_id("", id), id.to_string());
        assert_eq!(public_id("system", id), id.to_string());
    }
}
