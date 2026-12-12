//! The audit trail as the people who review it see it. Reading it is itself not audited: it
//! would add a row for every page.

use audit::{Entry, Filter, Outcome};
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AuditEventId, UserId};
use time::format_description::well_known::Rfc3339;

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

fn entry_json(entry: &Entry) -> Value {
    json!({
        "id": AuditEventId(entry.id).public(),
        "at": entry.at.format(&Rfc3339).ok(),
        "actor_type": entry.actor_type,
        "actor_id": entry.actor_id.map(|id| if entry.actor_type == "user" {
            UserId(id).public()
        } else {
            id.to_string()
        }),
        "actor_name": entry.actor_name,
        "action": entry.action,
        "resource_type": entry.resource_type,
        "resource_id": entry.resource_id.map(|id| id.to_string()),
        "outcome": entry.outcome,
        "request_id": entry.request_id,
        "detail": entry.detail,
    })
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
        "events": page.iter().map(|e| entry_json(e)).collect::<Vec<_>>(),
        "next": next,
    })))
}
