//! Versions of a workflow, and which of them runs in which environment.
//!
//! A version is kept from the draft. Putting one to work outside production is immediate; in
//! production another person approves it first. A rollback puts the earlier version back.

use std::collections::HashMap;

use authz::permissions::DEPLOYMENT_PROMOTE;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AppError, DeploymentId, ProjectId, WorkflowId};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use workflows::{Actor, Deployment, DeploymentStatus, ReleaseError, ReleaseRefusal, Version};

use super::connections::environment;
use crate::access::Tenant;
use crate::caller::Caller;
use crate::error::{ApiError, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, invalid};

const MAX_NOTE: usize = 200;

#[derive(Deserialize, Default)]
pub struct VersionBody {
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
pub struct RequestBody {
    workflow: String,
    version: i32,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize, Default)]
pub struct DecisionBody {
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
pub struct Filter {
    workflow: Option<String>,
    limit: Option<i64>,
}

fn stamp(at: OffsetDateTime) -> Option<String> {
    at.format(&Rfc3339).ok()
}

fn version_json(v: &Version) -> Value {
    json!({
        "id": v.id.public(),
        "workflow_id": v.workflow_id.public(),
        "number": v.number,
        "definition": v.definition,
        "note": v.note,
        "created_by": v.created_by.map(|u| u.public()),
        "created_at": stamp(v.created_at),
    })
}

fn deployment_json(d: &Deployment) -> Value {
    json!({
        "id": d.id.public(),
        "environment_id": d.environment_id.public(),
        "workflow_id": d.workflow_id.public(),
        "version": d.version,
        "status": d.status.as_str(),
        "requested_by": d.requested_by.map(|u| u.public()),
        "decided_by": d.decided_by.map(|u| u.public()),
        "note": d.note,
        "rollback_of": d.rollback_of.map(|r| r.public()),
        "requested_at": stamp(d.requested_at),
        "decided_at": d.decided_at.and_then(stamp),
    })
}

fn note(value: Option<&str>) -> Result<String, ApiError> {
    let text = value.unwrap_or_default().trim();
    if text.chars().count() > MAX_NOTE {
        return Err(invalid("note", "too_long"));
    }
    if text.chars().any(char::is_control) {
        return Err(invalid("note", "has_control_characters"));
    }
    Ok(text.to_string())
}

fn project(tenant: &Tenant) -> Result<ProjectId, ApiError> {
    Ok(tenant
        .resource
        .project
        .map(ProjectId)
        .ok_or(AppError::NotFound)?)
}

fn param<T>(
    params: &HashMap<String, String>,
    name: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<T, ApiError> {
    Ok(params
        .get(name)
        .and_then(|v| parse(v))
        .ok_or(AppError::NotFound)?)
}

impl From<ReleaseError> for ApiError {
    fn from(error: ReleaseError) -> Self {
        match error {
            ReleaseError::Workflow(e) => e.into(),
            ReleaseError::Refused(ReleaseRefusal::SelfApproval) => Self(AppError::SelfApproval),
            ReleaseError::Refused(ReleaseRefusal::State(text)) => {
                Self(AppError::Conflict(text.to_string()))
            }
        }
    }
}

pub async fn versions(
    State(state): State<AppState>,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let workflow = param(&params, "workflow", WorkflowId::from_public)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = workflows::list_versions(&mut tx, tenant.organization, project, workflow).await?;
    Ok(ok(all.iter().map(version_json).collect::<Vec<_>>()))
}

/// Keeps the draft as it is now as the next version.
pub async fn create_version(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<VersionBody>,
) -> Result<impl IntoResponse, ApiError> {
    let project = project(&tenant)?;
    let workflow = param(&params, "workflow", WorkflowId::from_public)?;
    let note = note(body.note.as_deref())?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let made = workflows::create_version(
        &mut tx,
        tenant.organization,
        project,
        workflow,
        &note,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ok(version_json(&made))))
}

pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
    Query(filter): Query<Filter>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let workflow = filter
        .workflow
        .as_deref()
        .map(|w| WorkflowId::from_public(w).ok_or_else(|| invalid("workflow", "not_a_workflow_id")))
        .transpose()?;
    let limit = filter.limit.unwrap_or(50).clamp(1, 200);
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all =
        workflows::list_deployments(&mut tx, tenant.organization, environment, workflow, limit)
            .await?;
    Ok(ok(all.iter().map(deployment_json).collect::<Vec<_>>()))
}

/// Asks to put a version to work here. `201` with the deployment when it took effect, `202`
/// when it waits for an approver.
pub async fn request(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<RequestBody>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let workflow = WorkflowId::from_public(&body.workflow)
        .ok_or_else(|| invalid("workflow", "not_a_workflow_id"))?;
    if body.version < 1 {
        return Err(invalid("version", "must_be_a_version_number"));
    }
    let note = note(body.note.as_deref())?;
    // Production asks for the permission to promote besides the one to deploy.
    if matches!(
        tenant.resource.environment,
        Some((_, authz::EnvironmentKind::Production))
    ) && !tenant.allows(DEPLOYMENT_PROMOTE).is_allowed()
    {
        return Err(AppError::PermissionDenied.into());
    }
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let made = workflows::request_deployment(
        &mut tx,
        tenant.organization,
        environment,
        workflow,
        body.version,
        &note,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    let status = if made.status == DeploymentStatus::PendingApproval {
        StatusCode::ACCEPTED
    } else {
        StatusCode::CREATED
    };
    Ok((status, ok(deployment_json(&made))))
}

pub async fn approve(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let id = param(&params, "deployment", DeploymentId::from_public)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let decided = workflows::approve(
        &mut tx,
        tenant.organization,
        environment,
        id,
        caller.user.id,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await;
    let decided = match decided {
        Ok(decided) => decided,
        Err(ReleaseError::Refused(ReleaseRefusal::SelfApproval)) => {
            // Approving your own request is an attempt worth keeping, apart from the
            // transaction that is dropped.
            drop(tx);
            denied(&state, &tenant, &caller, id, &request_id).await;
            return Err(AppError::SelfApproval.into());
        }
        Err(error) => return Err(error.into()),
    };
    tx.commit().await?;
    Ok(ok(deployment_json(&decided)))
}

pub async fn reject(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<DecisionBody>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let id = param(&params, "deployment", DeploymentId::from_public)?;
    let note = note(body.note.as_deref())?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let decided = workflows::reject(
        &mut tx,
        tenant.organization,
        environment,
        id,
        caller.user.id,
        &note,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(ok(deployment_json(&decided)))
}

pub async fn rollback(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let id = param(&params, "deployment", DeploymentId::from_public)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let restored = workflows::rollback(
        &mut tx,
        tenant.organization,
        environment,
        id,
        caller.user.id,
        Actor {
            user: Some(caller.user.id),
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(ok(deployment_json(&restored)))
}

/// Records that someone tried to approve a deployment they asked for. A failure to record it
/// is logged: the refusal stands either way.
async fn denied(
    state: &AppState,
    tenant: &Tenant,
    caller: &Caller,
    deployment: DeploymentId,
    request_id: &str,
) {
    let recorded = async {
        let mut tx = begin(&state.pool, &tenant.rls).await?;
        audit::record(
            &mut tx,
            &audit::AuditEvent {
                organization_id: tenant.organization,
                actor_type: "user",
                actor_id: Some(caller.user.id.0),
                action: "deployment.approve",
                resource_type: Some("deployment"),
                resource_id: Some(deployment.0),
                outcome: audit::Outcome::Denied,
                request_id: Some(request_id),
                detail: Some(json!({ "reason": "self_approval" })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
    };
    if recorded.await.is_err() {
        tracing::warn!("a refused self approval could not be recorded");
    }
}
