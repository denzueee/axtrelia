use audit::{AuditEvent, Outcome};
use authz::GrantScope;
use shared_kernel::{OrganizationId, UserId};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::memberships::RoleBinding;
use crate::{Actor, TenancyError, memberships};

/// Creates an organization with its first member, who becomes the owner.
///
/// The organization id is chosen by the server before the call and the transaction must be
/// opened with that id as the tenant context (`RlsContext::member(subject, user, ctx)`): row-level
/// security then allows exactly this organization to be written. No membership is needed to
/// create an organization, because there is none yet.
pub async fn create(
    conn: &mut PgConnection,
    organization: OrganizationId,
    owner: UserId,
    name: &str,
    request_id: Option<&str>,
) -> Result<(), TenancyError> {
    sqlx::query("INSERT INTO organizations (id, account_id, name) VALUES ($1, $2, $3)")
        .bind(organization.0)
        .bind(Uuid::now_v7())
        .bind(name)
        .execute(&mut *conn)
        .await?;

    let actor = Actor {
        user: owner,
        request_id,
    };
    let membership = memberships::add(&mut *conn, organization, owner, actor).await?;
    memberships::bind_role(
        &mut *conn,
        organization,
        RoleBinding {
            membership,
            role_name: "organization_owner",
            scope: GrantScope::Organization(organization.0),
            expires_at: None,
        },
        actor,
    )
    .await?;

    audit::record(
        &mut *conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: "user",
            actor_id: Some(owner.0),
            action: "organization.create",
            resource_type: Some("organization"),
            resource_id: Some(organization.0),
            outcome: Outcome::Allowed,
            request_id,
            detail: None,
        },
    )
    .await?;
    Ok(())
}

pub async fn name(
    conn: &mut PgConnection,
    organization: OrganizationId,
) -> Result<String, TenancyError> {
    Ok(
        sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
            .bind(organization.0)
            .fetch_one(conn)
            .await?,
    )
}
