use audit::{AuditEvent, Outcome};
use authz::GrantScope;
use shared_kernel::{MembershipId, OrganizationId, RoleBindingId, UserId};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{Actor, TenancyError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipStatus {
    Active,
    Suspended,
}

impl MembershipStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            MembershipStatus::Active => "active",
            MembershipStatus::Suspended => "suspended",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "active" => Some(Self::Active),
            "suspended" => Some(Self::Suspended),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Membership {
    pub id: MembershipId,
    pub organization_id: OrganizationId,
    pub status: MembershipStatus,
}

/// Memberships of one user across all organizations. Needs a transaction with `user_id` set;
/// this is how a caller proves it may work in an organization before a tenant context exists.
pub async fn for_user(
    conn: &mut PgConnection,
    user: UserId,
) -> Result<Vec<Membership>, TenancyError> {
    let rows: Vec<(Uuid, Uuid, String)> = sqlx::query_as(
        "SELECT id, organization_id, status FROM memberships WHERE user_id = $1 ORDER BY created_at",
    )
    .bind(user.0)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, org, status)| {
            Some(Membership {
                id: MembershipId(id),
                organization_id: OrganizationId(org),
                status: MembershipStatus::parse(&status)?,
            })
        })
        .collect())
}

async fn audit_change(
    conn: &mut PgConnection,
    organization: OrganizationId,
    actor: Actor<'_>,
    action: &str,
    resource_type: &str,
    resource_id: Uuid,
    detail: serde_json::Value,
) -> Result<(), TenancyError> {
    audit::record(
        conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: "user",
            actor_id: Some(actor.user.0),
            action,
            resource_type: Some(resource_type),
            resource_id: Some(resource_id),
            outcome: Outcome::Allowed,
            request_id: actor.request_id,
            detail: Some(detail),
        },
    )
    .await?;
    Ok(())
}

/// Adds a user to the organization of the current tenant context.
pub async fn add(
    conn: &mut PgConnection,
    organization: OrganizationId,
    user: UserId,
    actor: Actor<'_>,
) -> Result<MembershipId, TenancyError> {
    let id = MembershipId::new();
    sqlx::query("INSERT INTO memberships (id, organization_id, user_id) VALUES ($1, $2, $3)")
        .bind(id.0)
        .bind(organization.0)
        .bind(user.0)
        .execute(&mut *conn)
        .await?;
    audit_change(
        conn,
        organization,
        actor,
        "membership.add",
        "membership",
        id.0,
        serde_json::json!({ "user_id": user.0 }),
    )
    .await?;
    Ok(id)
}

/// Suspends or reactivates a member. A caller can never change its own membership: the
/// database policy hides the row from the update, so the result is `NotFound`.
pub async fn set_status(
    conn: &mut PgConnection,
    organization: OrganizationId,
    membership: MembershipId,
    status: MembershipStatus,
    actor: Actor<'_>,
) -> Result<(), TenancyError> {
    let result =
        sqlx::query("UPDATE memberships SET status = $1 WHERE id = $2 AND organization_id = $3")
            .bind(status.as_str())
            .bind(membership.0)
            .bind(organization.0)
            .execute(&mut *conn)
            .await?;
    if result.rows_affected() == 0 {
        return Err(TenancyError::NotFound);
    }
    audit_change(
        conn,
        organization,
        actor,
        "membership.status",
        "membership",
        membership.0,
        serde_json::json!({ "status": status.as_str() }),
    )
    .await
}

fn scope_parts(scope: GrantScope) -> (&'static str, Uuid) {
    match scope {
        GrantScope::Organization(id) => ("organization", id),
        GrantScope::Workspace(id) => ("workspace", id),
        GrantScope::Project(id) => ("project", id),
        GrantScope::Environment(id) => ("environment", id),
    }
}

/// The scope must be the organization itself or a resource inside it.
async fn scope_exists(
    conn: &mut PgConnection,
    organization: OrganizationId,
    scope: GrantScope,
) -> Result<bool, TenancyError> {
    let query = match scope {
        GrantScope::Organization(id) => return Ok(id == organization.0),
        GrantScope::Workspace(_) => {
            "SELECT EXISTS (SELECT 1 FROM workspaces WHERE id = $1 AND organization_id = $2)"
        }
        GrantScope::Project(_) => {
            "SELECT EXISTS (SELECT 1 FROM projects WHERE id = $1 AND organization_id = $2)"
        }
        GrantScope::Environment(_) => {
            "SELECT EXISTS (SELECT 1 FROM environments WHERE id = $1 AND organization_id = $2)"
        }
    };
    let (_, scope_id) = scope_parts(scope);
    Ok(sqlx::query_scalar(query)
        .bind(scope_id)
        .bind(organization.0)
        .fetch_one(conn)
        .await?)
}

/// What to bind: a default role to a membership at one scope.
#[derive(Debug, Clone, Copy)]
pub struct RoleBinding<'a> {
    pub membership: MembershipId,
    pub role_name: &'a str,
    pub scope: GrantScope,
    pub expires_at: Option<OffsetDateTime>,
}

/// Binds a default role. The role must exist and the scope must be inside the organization.
pub async fn bind_role(
    conn: &mut PgConnection,
    organization: OrganizationId,
    binding: RoleBinding<'_>,
    actor: Actor<'_>,
) -> Result<RoleBindingId, TenancyError> {
    if authz::roles::find(binding.role_name).is_none()
        || !scope_exists(&mut *conn, organization, binding.scope).await?
    {
        return Err(TenancyError::NotFound);
    }
    let (scope_type, scope_id) = scope_parts(binding.scope);
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO role_bindings
           (id, organization_id, membership_id, role_name, scope_type, scope_id, expires_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(organization.0)
    .bind(binding.membership.0)
    .bind(binding.role_name)
    .bind(scope_type)
    .bind(scope_id)
    .bind(binding.expires_at)
    .bind(actor.user.0)
    .execute(&mut *conn)
    .await?;
    audit_change(
        conn,
        organization,
        actor,
        "role.bind",
        "role_binding",
        id,
        serde_json::json!({
            "membership_id": binding.membership.0,
            "role": binding.role_name,
            "scope_type": scope_type,
            "scope_id": scope_id,
        }),
    )
    .await?;
    Ok(RoleBindingId(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips_and_rejects_unknown_values() {
        for s in [MembershipStatus::Active, MembershipStatus::Suspended] {
            assert_eq!(MembershipStatus::parse(s.as_str()), Some(s));
        }
        assert_eq!(MembershipStatus::parse("deleted"), None);
    }

    #[test]
    fn scope_parts_name_the_level_and_carry_the_id() {
        let id = Uuid::now_v7();
        assert_eq!(scope_parts(GrantScope::Project(id)), ("project", id));
        assert_eq!(scope_parts(GrantScope::Organization(id)).0, "organization");
    }
}
