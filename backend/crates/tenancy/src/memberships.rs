use authz::GrantScope;
use shared_kernel::{MembershipId, OrganizationId, UserId};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::TenancyError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MembershipStatus {
    Active,
    Suspended,
}

impl MembershipStatus {
    fn as_str(self) -> &'static str {
        match self {
            MembershipStatus::Active => "active",
            MembershipStatus::Suspended => "suspended",
        }
    }

    fn parse(value: &str) -> Option<Self> {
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

/// Adds a user to the organization of the current tenant context.
pub async fn add(
    conn: &mut PgConnection,
    organization: OrganizationId,
    user: UserId,
) -> Result<MembershipId, TenancyError> {
    let id = MembershipId::new();
    sqlx::query("INSERT INTO memberships (id, organization_id, user_id) VALUES ($1, $2, $3)")
        .bind(id.0)
        .bind(organization.0)
        .bind(user.0)
        .execute(conn)
        .await?;
    Ok(id)
}

pub async fn set_status(
    conn: &mut PgConnection,
    organization: OrganizationId,
    membership: MembershipId,
    status: MembershipStatus,
) -> Result<(), TenancyError> {
    let result =
        sqlx::query("UPDATE memberships SET status = $1 WHERE id = $2 AND organization_id = $3")
            .bind(status.as_str())
            .bind(membership.0)
            .bind(organization.0)
            .execute(conn)
            .await?;
    if result.rows_affected() == 0 {
        return Err(TenancyError::NotFound);
    }
    Ok(())
}

fn scope_parts(scope: GrantScope) -> (&'static str, Uuid) {
    match scope {
        GrantScope::Organization(id) => ("organization", id),
        GrantScope::Workspace(id) => ("workspace", id),
        GrantScope::Project(id) => ("project", id),
        GrantScope::Environment(id) => ("environment", id),
    }
}

/// Binds a default role to a membership at one scope.
pub async fn bind_role(
    conn: &mut PgConnection,
    organization: OrganizationId,
    membership: MembershipId,
    role_name: &str,
    scope: GrantScope,
    expires_at: Option<OffsetDateTime>,
    created_by: Option<UserId>,
) -> Result<(), TenancyError> {
    if authz::roles::find(role_name).is_none() {
        return Err(TenancyError::NotFound);
    }
    let (scope_type, scope_id) = scope_parts(scope);
    sqlx::query(
        "INSERT INTO role_bindings
           (id, organization_id, membership_id, role_name, scope_type, scope_id, expires_at, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(Uuid::now_v7())
    .bind(organization.0)
    .bind(membership.0)
    .bind(role_name)
    .bind(scope_type)
    .bind(scope_id)
    .bind(expires_at)
    .bind(created_by.map(|u| u.0))
    .execute(conn)
    .await?;
    Ok(())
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
