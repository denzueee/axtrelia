//! Append-only audit trail. Callers pass the connection of the transaction that already has
//! the tenant context, so an audit row and the change it describes commit or fail together.

use shared_kernel::OrganizationId;
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    Denied,
    Failed,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Outcome::Allowed => "allowed",
            Outcome::Denied => "denied",
            Outcome::Failed => "failed",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AuditEvent<'a> {
    pub organization_id: OrganizationId,
    /// `user`, `service_account`, `system` or `runtime`.
    pub actor_type: &'a str,
    pub actor_id: Option<Uuid>,
    /// Dotted action name such as `organization.create` or `deployment.promote`.
    pub action: &'a str,
    pub resource_type: Option<&'a str>,
    pub resource_id: Option<Uuid>,
    pub outcome: Outcome,
    pub request_id: Option<&'a str>,
    /// Structured context. Never put secrets or message bodies here.
    pub detail: Option<serde_json::Value>,
}

pub async fn record(conn: &mut PgConnection, event: &AuditEvent<'_>) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO audit_log
           (id, organization_id, actor_type, actor_id, action, resource_type, resource_id, outcome, request_id, detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(event.organization_id.0)
    .bind(event.actor_type)
    .bind(event.actor_id)
    .bind(event.action)
    .bind(event.resource_type)
    .bind(event.resource_id)
    .bind(event.outcome.as_str())
    .bind(event.request_id)
    .bind(event.detail.as_ref())
    .execute(conn)
    .await?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outcomes_have_stable_database_names() {
        assert_eq!(Outcome::Allowed.as_str(), "allowed");
        assert_eq!(Outcome::Denied.as_str(), "denied");
        assert_eq!(Outcome::Failed.as_str(), "failed");
    }
}
