use authz::{Entitlement, GrantScope};
use shared_kernel::{OrganizationId, UserId};
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

use crate::TenancyError;

pub(crate) fn scope(scope_type: &str, id: Uuid) -> Option<GrantScope> {
    match scope_type {
        "organization" => Some(GrantScope::Organization(id)),
        "workspace" => Some(GrantScope::Workspace(id)),
        "project" => Some(GrantScope::Project(id)),
        "environment" => Some(GrantScope::Environment(id)),
        _ => None,
    }
}

/// Loads what a user may do in an organization: every role binding of an **active**
/// membership, expanded into entitlements. Bindings naming a role that no longer exists are
/// skipped, which can only reduce access. Expiry is not filtered here; `authz::decide`
/// enforces it against the clock the caller supplies.
pub async fn load(
    conn: &mut PgConnection,
    organization: OrganizationId,
    user: UserId,
) -> Result<Vec<Entitlement>, TenancyError> {
    let rows: Vec<(String, String, Uuid, Option<OffsetDateTime>)> = sqlx::query_as(
        "SELECT rb.role_name, rb.scope_type, rb.scope_id, rb.expires_at
           FROM role_bindings rb
           JOIN memberships m ON m.organization_id = rb.organization_id AND m.id = rb.membership_id
          WHERE m.user_id = $1 AND m.organization_id = $2 AND m.status = 'active'",
    )
    .bind(user.0)
    .bind(organization.0)
    .fetch_all(conn)
    .await?;

    let mut entitlements = Vec::new();
    for (role_name, scope_type, scope_id, expires_at) in rows {
        let (Some(role), Some(scope)) =
            (authz::roles::find(&role_name), scope(&scope_type, scope_id))
        else {
            continue;
        };
        entitlements.extend(role.expand(organization.0, scope, expires_at));
    }
    Ok(entitlements)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_scope_types_are_ignored() {
        assert!(scope("galaxy", Uuid::now_v7()).is_none());
        assert!(matches!(
            scope("project", Uuid::now_v7()),
            Some(GrantScope::Project(_))
        ));
    }
}
