//! Managing members and their roles. The one rule that matters here: nobody can give, take
//! away or switch off access they do not hold themselves (see [`authz::may_grant`]), and
//! nobody can change their own.
//!
//! Every function runs on the organization's transaction, checks first and writes after, so a
//! refusal leaves nothing behind and the caller may still record it in the same transaction.

use audit::{AuditEvent, Outcome};
use authz::{Entitlement, GrantScope, ResourcePath, roles};
use shared_kernel::{
    EnvironmentId, MembershipId, OrganizationId, ProjectId, RoleBindingId, UserId, WorkspaceId,
};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::memberships::{self, MembershipStatus, RoleBinding};
use crate::{Actor, TenancyError, resources};

/// Who is acting, in which organization, and with what access.
#[derive(Debug, Clone, Copy)]
pub struct Admin<'a> {
    pub organization: OrganizationId,
    pub actor: Actor<'a>,
    pub entitlements: &'a [Entitlement],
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

async fn covers(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    role_name: &str,
    scope: GrantScope,
    expires_at: Option<OffsetDateTime>,
) -> Result<(), TenancyError> {
    let role = roles::find(role_name).ok_or(TenancyError::NotFound)?;
    let path = scope_path(conn, admin.organization, scope).await?;
    if authz::may_grant(
        admin.entitlements,
        &role,
        &path,
        expires_at,
        OffsetDateTime::now_utc(),
    ) {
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
    other_member(conn, admin, binding.membership).await?;
    covers(
        conn,
        admin,
        binding.role_name,
        binding.scope,
        binding.expires_at,
    )
    .await?;
    memberships::bind_role(conn, admin.organization, binding, admin.actor).await
}

/// Takes a role away from another member.
pub async fn revoke(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    membership: MembershipId,
    binding: RoleBindingId,
) -> Result<(), TenancyError> {
    other_member(conn, admin, membership).await?;
    let (_, found) = bindings(conn, admin.organization, Some(membership))
        .await?
        .into_iter()
        .find(|(_, b)| b.id == binding)
        .ok_or(TenancyError::NotFound)?;
    // A binding that has already ended gives nothing, so anyone allowed here may remove it.
    let ended = found
        .expires_at
        .is_some_and(|end| end <= OffsetDateTime::now_utc());
    if !ended {
        covers(conn, admin, &found.role, found.scope, found.expires_at).await?;
    }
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

/// Suspends or reactivates another member. The actor must hold everything that member holds,
/// so an admin cannot lock out an owner.
pub async fn set_status(
    conn: &mut PgConnection,
    admin: Admin<'_>,
    membership: MembershipId,
    status: MembershipStatus,
) -> Result<(), TenancyError> {
    other_member(conn, admin, membership).await?;
    let now = OffsetDateTime::now_utc();
    for (_, binding) in bindings(conn, admin.organization, Some(membership)).await? {
        if binding.expires_at.is_some_and(|end| end <= now) {
            continue;
        }
        covers(
            conn,
            admin,
            &binding.role,
            binding.scope,
            binding.expires_at,
        )
        .await?;
    }
    memberships::set_status(conn, admin.organization, membership, status, admin.actor).await
}
