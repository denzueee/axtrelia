//! Managing members and their roles. The one rule that matters here: nobody can give access
//! they do not hold ([`authz::may_grant`]) or take away access that governs more than they do
//! ([`authz::may_remove`]), and nobody can change their own.
//!
//! Every function runs on the organization's transaction, checks first and writes after, so a
//! refusal leaves nothing behind and the caller may still record it in the same transaction.

use audit::{AuditEvent, Outcome};
use authz::permissions::ORGANIZATION_MANAGE;
use authz::{Entitlement, GrantScope, ResourcePath, roles};
use shared_kernel::{
    EnvironmentId, MembershipId, OrganizationId, ProjectId, RoleBindingId, UserId, WorkspaceId,
};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::memberships::{self, MembershipStatus, RoleBinding};
use crate::{Actor, TenancyError, entitlements, resources};

/// Who is acting, and in which organization. Their access is read inside the change, not
/// taken from the request.
#[derive(Debug, Clone, Copy)]
pub struct Admin<'a> {
    pub organization: OrganizationId,
    pub actor: Actor<'a>,
}

/// Makes changes to one organization's access happen one at a time, then reads what the actor
/// holds *now*. Without this, two owners suspending each other at the same moment would both
/// pass their checks and leave the organization without an owner. The lock is released when
/// the transaction ends.
async fn lock_and_load(
    conn: &mut PgConnection,
    admin: Admin<'_>,
) -> Result<Vec<Entitlement>, TenancyError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("access:{}", admin.organization.0))
        .execute(&mut *conn)
        .await?;
    let held = entitlements::load(conn, admin.organization, admin.actor.user).await?;
    let request = authz::Request {
        permission: ORGANIZATION_MANAGE,
        resource: &resources::organization(admin.organization),
        now: OffsetDateTime::now_utc(),
        approved: false,
    };
    if authz::decide(&held, &request).is_allowed() {
        Ok(held)
    } else {
        Err(TenancyError::Forbidden)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub id: RoleBindingId,
    pub role: String,
    pub scope: GrantScope,
    pub expires_at: Option<OffsetDateTime>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub id: MembershipId,
    pub user_id: UserId,
    pub display_name: String,
    pub status: MembershipStatus,
    pub bindings: Vec<Binding>,
}

type BindingRow = (Uuid, Uuid, String, String, Uuid, Option<OffsetDateTime>);

fn binding_from(row: BindingRow) -> Option<(Uuid, Binding)> {
    let (id, membership, role, scope_type, scope_id, expires_at) = row;
    let scope = crate::entitlements::scope(&scope_type, scope_id)?;
    Some((
        membership,
        Binding {
            id: RoleBindingId(id),
            role,
            scope,
            expires_at,
        },
    ))
}

async fn bindings(
    conn: &mut PgConnection,
    organization: OrganizationId,
    membership: Option<MembershipId>,
) -> Result<Vec<(Uuid, Binding)>, TenancyError> {
    let rows: Vec<BindingRow> = sqlx::query_as(
        "SELECT id, membership_id, role_name, scope_type, scope_id, expires_at
           FROM role_bindings
          WHERE organization_id = $1 AND ($2::uuid IS NULL OR membership_id = $2)
          ORDER BY created_at, id",
    )
    .bind(organization.0)
    .bind(membership.map(|m| m.0))
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().filter_map(binding_from).collect())
}

/// Every member of the organization with its role bindings.
pub async fn members(
    conn: &mut PgConnection,
    organization: OrganizationId,
) -> Result<Vec<Member>, TenancyError> {
    let rows: Vec<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "SELECT m.id, m.user_id, u.display_name, m.status
           FROM memberships m JOIN users u ON u.id = m.user_id
          WHERE m.organization_id = $1
          ORDER BY u.display_name, m.id",
    )
    .bind(organization.0)
    .fetch_all(&mut *conn)
    .await?;
    let all = bindings(conn, organization, None).await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, user, display_name, status)| {
            Some(Member {
                id: MembershipId(id),
                user_id: UserId(user),
                display_name,
                status: MembershipStatus::parse(&status)?,
                bindings: all
                    .iter()
                    .filter(|(membership, _)| *membership == id)
                    .map(|(_, binding)| binding.clone())
                    .collect(),
            })
        })
        .collect())
}

/// Adds an existing user. The new member has no access until a role is granted.
pub async fn add_member(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    user: UserId,
) -> Result<MembershipId, TenancyError> {
    lock_and_load(conn, admin).await?;
    memberships::add(conn, admin.organization, user, admin.actor).await
}

/// The membership must exist here and must not be the actor's own.
async fn other_member(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    membership: MembershipId,
) -> Result<(), TenancyError> {
    let user: Uuid = sqlx::query_scalar(
        "SELECT user_id FROM memberships WHERE id = $1 AND organization_id = $2",
    )
    .bind(membership.0)
    .bind(admin.organization.0)
    .fetch_one(conn)
    .await?;
    if user == admin.actor.user.0 {
        return Err(TenancyError::Forbidden);
    }
    Ok(())
}

async fn scope_path(
    conn: &mut PgConnection,
    organization: OrganizationId,
    scope: GrantScope,
) -> Result<ResourcePath, TenancyError> {
    match scope {
        GrantScope::Organization(id) if id == organization.0 => {
            Ok(resources::organization(organization))
        }
        GrantScope::Organization(_) => Err(TenancyError::NotFound),
        GrantScope::Workspace(id) => {
            resources::workspace(conn, organization, WorkspaceId(id)).await
        }
        GrantScope::Project(id) => resources::project(conn, organization, ProjectId(id)).await,
        GrantScope::Environment(id) => {
            resources::environment(conn, organization, EnvironmentId(id)).await
        }
    }
}

/// Refuses unless the actor may take this binding away. A binding that has ended, names a
/// role that no longer exists or points at a removed resource grants nothing, so it never
/// stands in the way.
async fn may_take_away(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    held: &[Entitlement],
    binding: &Binding,
) -> Result<(), TenancyError> {
    let now = OffsetDateTime::now_utc();
    if binding.expires_at.is_some_and(|end| end <= now) {
        return Ok(());
    }
    let Some(role) = roles::find(&binding.role) else {
        return Ok(());
    };
    let path = match scope_path(conn, admin.organization, binding.scope).await {
        Ok(path) => path,
        Err(TenancyError::NotFound) => return Ok(()),
        Err(other) => return Err(other),
    };
    if authz::may_remove(held, &role, &path, binding.expires_at, now) {
        Ok(())
    } else {
        Err(TenancyError::Forbidden)
    }
}

/// Grants a role to another member.
pub async fn grant(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    binding: RoleBinding<'_>,
) -> Result<RoleBindingId, TenancyError> {
    let held = lock_and_load(conn, admin).await?;
    other_member(conn, admin, binding.membership).await?;
    let role = roles::find(binding.role_name).ok_or(TenancyError::NotFound)?;
    let path = scope_path(conn, admin.organization, binding.scope).await?;
    let now = OffsetDateTime::now_utc();
    if !authz::may_grant(&held, &role, &path, binding.expires_at, now) {
        return Err(TenancyError::Forbidden);
    }
    memberships::bind_role(conn, admin.organization, binding, admin.actor).await
}

/// Takes a role away from another member.
pub async fn revoke(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    membership: MembershipId,
    binding: RoleBindingId,
) -> Result<(), TenancyError> {
    let held = lock_and_load(conn, admin).await?;
    other_member(conn, admin, membership).await?;
    let (_, found) = bindings(conn, admin.organization, Some(membership))
        .await?
        .into_iter()
        .find(|(_, b)| b.id == binding)
        .ok_or(TenancyError::NotFound)?;
    may_take_away(conn, admin, &held, &found).await?;
    sqlx::query("DELETE FROM role_bindings WHERE id = $1 AND organization_id = $2")
        .bind(binding.0)
        .bind(admin.organization.0)
        .execute(&mut *conn)
        .await?;
    audit::record(
        conn,
        &AuditEvent {
            organization_id: admin.organization,
            actor_type: "user",
            actor_id: Some(admin.actor.user.0),
            action: "role.unbind",
            resource_type: Some("role_binding"),
            resource_id: Some(binding.0),
            outcome: Outcome::Allowed,
            request_id: admin.actor.request_id,
            detail: Some(serde_json::json!({
                "membership_id": membership.0,
                "role": found.role,
            })),
        },
    )
    .await?;
    Ok(())
}

/// Suspends or reactivates another member. The actor must be allowed to take away everything
/// that member holds, so an admin cannot lock out an owner.
pub async fn set_status(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    membership: MembershipId,
    status: MembershipStatus,
) -> Result<(), TenancyError> {
    let held = lock_and_load(conn, admin).await?;
    other_member(conn, admin, membership).await?;
    for (_, binding) in bindings(conn, admin.organization, Some(membership)).await? {
        may_take_away(conn, admin, &held, &binding).await?;
    }
    memberships::set_status(conn, admin.organization, membership, status, admin.actor).await
}
