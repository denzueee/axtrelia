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
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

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

/// The scope has the same shape as in the list response and must always be named: a typo or a
/// missing field must never widen a grant, so unknown fields are refused too.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewBinding {
    role: String,
    /// `organization`, `workspace`, `project` or `environment`.
    scope_type: String,
    /// Required for every type but `organization`.
    scope_id: Option<String>,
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
    let id = body.scope_id.as_deref();
    let bad_id = || invalid("scope_id", "not a valid id for this scope_type");
    Ok(match body.scope_type.as_str() {
        "organization" => {
            if id.is_some_and(|v| v != organization.public()) {
                return Err(bad_id());
            }
            GrantScope::Organization(organization.0)
        }
        "workspace" => {
            GrantScope::Workspace(id.and_then(WorkspaceId::from_public).ok_or_else(bad_id)?.0)
        }
        "project" => GrantScope::Project(id.and_then(ProjectId::from_public).ok_or_else(bad_id)?.0),
        "environment" => GrantScope::Environment(
            id.and_then(EnvironmentId::from_public)
                .ok_or_else(bad_id)?
                .0,
        ),
        _ => {
            return Err(invalid(
                "scope_type",
                "expected organization, workspace, project or environment",
            ));
        }
    })
}

/// A future time, returned in UTC with the precision the database keeps, so what is answered
/// is exactly what is stored.
fn requested_expiry(value: Option<&str>) -> Result<Option<OffsetDateTime>, ApiError> {
    let Some(value) = value else { return Ok(None) };
    let bad = || invalid("expires_at", "expected an RFC 3339 time");
    let parsed = OffsetDateTime::parse(value, &Rfc3339).map_err(|_| bad())?;
    // Near year 9999 an offset can push the UTC time out of range; converting would panic.
    let utc = parsed.checked_to_offset(UtcOffset::UTC).ok_or_else(bad)?;
    let utc = utc
        .replace_nanosecond(utc.nanosecond() / 1_000 * 1_000)
        .map_err(|_| bad())?;
    if utc <= OffsetDateTime::now_utc() {
        return Err(invalid("expires_at", "must be in the future"));
    }
    Ok(Some(utc))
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
    }
}

/// The default roles and what each holds, so a person choosing one sees what it gives. A
/// permission with `restricted: true` is held outside production only.
pub async fn roles() -> impl IntoResponse {
    ok(authz::roles::default_roles()
        .iter()
        .map(|role| {
            json!({
                "name": role.name,
                "permissions": role.permissions.iter().map(|(permission, restriction)| json!({
                    "permission": permission.as_str(),
                    "restricted": restriction.is_some(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>())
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
