//! Edge runtimes as the people who run them see them: made, listed, revoked, and what they read.
//! What a runtime itself calls is in [`crate::runtime_api`].

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use edge_protocol::{EnrolmentToken, random_secret};
use runtimes::{Actor, NewRuntime, Runtime};
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AppError, RuntimeId};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

use super::connections::environment;
use crate::access::Tenant;
use crate::caller::Caller;
use crate::error::{ApiError, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, clean_name, invalid};

#[derive(Deserialize)]
pub struct NewBody {
    name: String,
    #[serde(default)]
    poll_seconds: Option<i32>,
}

#[derive(Deserialize)]
pub struct Limit {
    #[serde(default)]
    limit: Option<i64>,
}

fn stamp(at: OffsetDateTime) -> Option<String> {
    at.format(&Rfc3339).ok()
}

fn runtime_json(r: &Runtime) -> Value {
    json!({
        "id": r.id.public(),
        "environment_id": r.environment_id.public(),
        "name": r.name,
        "poll_seconds": r.poll_seconds,
        "status": r.status.as_str(),
        "enrolled_at": r.enrolled_at.and_then(stamp),
        "last_seen_at": r.last_seen_at.and_then(stamp),
        "bundle_sequence": r.bundle_sequence,
        "buffered": r.buffered,
        "dropped": r.dropped,
        "created_at": stamp(r.created_at),
    })
}

fn runtime_id(params: &HashMap<String, String>) -> Result<RuntimeId, ApiError> {
    Ok(params
        .get("runtime")
        .and_then(|v| shared_kernel::RuntimeId::from_public(v))
        .ok_or(AppError::NotFound)?)
}

pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = runtimes::list(&mut tx, tenant.organization, environment).await?;
    Ok(ok(all.iter().map(runtime_json).collect::<Vec<_>>()))
}

/// Makes a runtime and answers with its enrolment token, which is shown this once: only its
/// hash is kept.
pub async fn create(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewBody>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let name = clean_name(&body.name, 60)?;
    let poll_seconds = body.poll_seconds.unwrap_or(30);
    if !(5..=3600).contains(&poll_seconds) {
        return Err(invalid("poll_seconds", "must_be_5_to_3600"));
    }
    let secret = random_secret().map_err(|e| AppError::Internal(Box::new(e)))?;
    let id = RuntimeId(Uuid::now_v7());
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let made = runtimes::create(
        &mut tx,
        tenant.organization,
        environment,
        &NewRuntime {
            id,
            name: &name,
            poll_seconds,
            secret: &secret,
        },
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    let token = EnrolmentToken {
        organization: tenant.organization.public(),
        runtime: id.public(),
        secret,
    };
    let mut data = runtime_json(&made);
    data["enrolment_token"] = json!(token.render());
    data["enrolment_valid_hours"] = json!(runtimes::TOKEN_LIFETIME.whole_hours());
    Ok((StatusCode::CREATED, ok(data)))
}

pub async fn revoke(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let id = runtime_id(&params)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let revoked = runtimes::revoke(
        &mut tx,
        tenant.organization,
        environment,
        id,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(ok(runtime_json(&revoked)))
}

/// What a runtime read, newest first.
pub async fn readings(
    State(state): State<AppState>,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    Query(limit): Query<Limit>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let id = runtime_id(&params)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let found = runtimes::readings(
        &mut tx,
        tenant.organization,
        environment,
        id,
        limit.limit.unwrap_or(50).clamp(1, 200),
    )
    .await?;
    Ok(ok(found
        .iter()
        .map(|r| {
            json!({
                "key": r.key,
                "data_point": r.data_point,
                "occurred_at": stamp(r.occurred_at),
                "received_at": stamp(r.received_at),
                "value": r.value,
            })
        })
        .collect::<Vec<_>>()))
}
