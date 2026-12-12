//! Members and their role bindings. The rules live in `tenancy::administration`; these
//! handlers translate requests and record refusals.

use std::collections::HashMap;

use authz::GrantScope;
use authz::permissions::ORGANIZATION_MANAGE;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{
    AppError, EnvironmentId, MembershipId, OrganizationId, ProjectId, RoleBindingId, UserId,
    WorkspaceId,
};
use sqlx::{Postgres, Transaction};
use tenancy::TenancyError;
use tenancy::administration::{self, Admin, Binding, Member};
use tenancy::memberships::{MembershipStatus, RoleBinding};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::access::{Tenant, audit_refusal};
use crate::caller::Caller;
use crate::error::{ApiError, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, invalid};

#[derive(Deserialize)]
pub struct NewMember {
    user_id: String,
}

#[derive(Deserialize)]
pub struct NewStatus {
    status: String,
}

#[derive(Deserialize)]
pub struct NewBinding {
    role: String,
    /// At most one of these. None of them means the whole organization.
    workspace_id: Option<String>,
    project_id: Option<String>,
    environment_id: Option<String>,
    expires_at: Option<String>,
}

fn scope_json(scope: GrantScope) -> (&'static str, String) {
    match scope {
        GrantScope::Organization(id) => ("organization", OrganizationId(id).public()),
        GrantScope::Workspace(id) => ("workspace", WorkspaceId(id).public()),
        GrantScope::Project(id) => ("project", ProjectId(id).public()),
        GrantScope::Environment(id) => ("environment", EnvironmentId(id).public()),
    }
}

fn binding_json(binding: &Binding) -> Value {
    let (scope_type, scope_id) = scope_json(binding.scope);
    json!({
        "id": binding.id.public(),
        "role": binding.role,
        "scope_type": scope_type,
        "scope_id": scope_id,
        "expires_at": binding.expires_at.and_then(|t| t.format(&Rfc3339).ok()),
    })
}

fn member_json(member: &Member) -> Value {
    json!({
        "id": member.id.public(),
        "user_id": member.user_id.public(),
        "display_name": member.display_name,
        "status": member.status.as_str(),
        "role_bindings": member.bindings.iter().map(binding_json).collect::<Vec<_>>(),
    })
}

fn path_id<T>(
    params: &HashMap<String, String>,
    name: &str,
    parse: impl Fn(&str) -> Option<T>,
) -> Result<T, ApiError> {
    Ok(params
        .get(name)
        .and_then(|v| parse(v))
        .ok_or(AppError::NotFound)?)
}

fn requested_scope(
    body: &NewBinding,
    organization: OrganizationId,
) -> Result<GrantScope, ApiError> {
    let named = [&body.workspace_id, &body.project_id, &body.environment_id];
    if named.iter().filter(|v| v.is_some()).count() > 1 {
        return Err(invalid(
            "scope",
            "name at most one of workspace, project or environment",
        ));
    }
    let bad = |field: &str| invalid(field, "not a valid id");
    Ok(if let Some(v) = &body.workspace_id {
        GrantScope::Workspace(
            WorkspaceId::from_public(v)
                .ok_or_else(|| bad("workspace_id"))?
                .0,
        )
    } else if let Some(v) = &body.project_id {
        GrantScope::Project(
            ProjectId::from_public(v)
                .ok_or_else(|| bad("project_id"))?
                .0,
        )
    } else if let Some(v) = &body.environment_id {
        GrantScope::Environment(
            EnvironmentId::from_public(v)
                .ok_or_else(|| bad("environment_id"))?
                .0,
        )
    } else {
        GrantScope::Organization(organization.0)
    })
}

fn requested_expiry(value: Option<&str>) -> Result<Option<OffsetDateTime>, ApiError> {
    let Some(value) = value else { return Ok(None) };
    let expires_at = OffsetDateTime::parse(value, &Rfc3339)
        .map_err(|_| invalid("expires_at", "expected an RFC 3339 time"))?;
    if expires_at <= OffsetDateTime::now_utc() {
        return Err(invalid("expires_at", "must be in the future"));
    }
    Ok(Some(expires_at))
}

/// Commits a successful change. A refusal by the access rules wrote nothing, so it is recorded
/// in the same transaction and answered with 403.
async fn finish<T>(
    mut tx: Transaction<'_, Postgres>,
    tenant: &Tenant,
    caller: &Caller,
    result: Result<T, TenancyError>,
) -> Result<T, ApiError> {
    match result {
        Ok(value) => {
            tx.commit().await?;
            Ok(value)
        }
        Err(TenancyError::Forbidden) => {
            audit_refusal(
                &mut tx,
                tenant,
                caller.user.id.0,
                ORGANIZATION_MANAGE,
                "BeyondOwnAccess",
            )
            .await?;
            tx.commit().await?;
            Err(AppError::PermissionDenied.into())
        }
        Err(other) => Err(other.into()),
    }
}

fn admin<'a>(tenant: &'a Tenant, caller: &Caller, request_id: &'a str) -> Admin<'a> {
    Admin {
        organization: tenant.organization,
        actor: super::actor(caller, request_id),
        entitlements: tenant.entitlements(),
    }
}

pub async fn list(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let members = administration::members(&mut tx, tenant.organization).await?;
    Ok(ok(members.iter().map(member_json).collect::<Vec<_>>()))
}

pub async fn add(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewMember>,
) -> Result<impl IntoResponse, ApiError> {
    let user =
        UserId::from_public(&body.user_id).ok_or_else(|| invalid("user_id", "not a valid id"))?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let result =
        administration::add_member(&mut tx, admin(&tenant, &caller, &request_id), user).await;
    let id = finish(tx, &tenant, &caller, result).await?;
    Ok((
        StatusCode::CREATED,
        ok(json!({ "id": id.public(), "user_id": user.public() })),
    ))
}

pub async fn set_status(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<NewStatus>,
) -> Result<impl IntoResponse, ApiError> {
    let member = path_id(&params, "member", MembershipId::from_public)?;
    let status = MembershipStatus::parse(&body.status)
        .ok_or_else(|| invalid("status", "expected active or suspended"))?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let result = administration::set_status(
        &mut tx,
        admin(&tenant, &caller, &request_id),
        member,
        status,
    )
    .await;
    finish(tx, &tenant, &caller, result).await?;
    Ok(ok(
        json!({ "id": member.public(), "status": status.as_str() }),
    ))
}

pub async fn grant(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<NewBinding>,
) -> Result<impl IntoResponse, ApiError> {
    let membership = path_id(&params, "member", MembershipId::from_public)?;
    if authz::roles::find(&body.role).is_none() {
        return Err(invalid("role", "unknown role"));
    }
    let scope = requested_scope(&body, tenant.organization)?;
    let expires_at = requested_expiry(body.expires_at.as_deref())?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let result = administration::grant(
        &mut tx,
        admin(&tenant, &caller, &request_id),
        RoleBinding {
            membership,
            role_name: &body.role,
            scope,
            expires_at,
        },
    )
    .await;
    let id = finish(tx, &tenant, &caller, result).await?;
    let binding = Binding {
        id,
        role: body.role,
        scope,
        expires_at,
    };
    Ok((StatusCode::CREATED, ok(binding_json(&binding))))
}

pub async fn revoke(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let member = path_id(&params, "member", MembershipId::from_public)?;
    let binding = path_id(&params, "binding", RoleBindingId::from_public)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let result = administration::revoke(
        &mut tx,
        admin(&tenant, &caller, &request_id),
        member,
        binding,
    )
    .await;
    finish(tx, &tenant, &caller, result).await?;
    Ok(ok(json!({ "id": binding.public() })))
}
