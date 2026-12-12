//! Append-only audit trail. Callers pass the connection of the transaction that already has
//! the tenant context, so an audit row and the change it describes commit or fail together.

use shared_kernel::OrganizationId;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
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

/// One row of the trail as a person reads it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub id: Uuid,
    pub at: OffsetDateTime,
    pub actor_type: String,
    pub actor_id: Option<Uuid>,
    /// The name of the user, when the actor is one the caller may see.
    pub actor_name: Option<String>,
    pub action: String,
    pub resource_type: Option<String>,
    pub resource_id: Option<Uuid>,
    pub outcome: String,
    pub request_id: Option<String>,
    pub detail: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Filter<'a> {
    /// Only entries older than this one (its id, from a previous page).
    pub before: Option<Uuid>,
    /// Only actions that start with this, such as `runtime.`.
    pub action_prefix: Option<&'a str>,
    pub outcome: Option<Outcome>,
}

/// The trail of the organization in the transaction's context, newest first. Ordering is by
/// time then id, which is what a `before` cursor continues from, so no entry is skipped or
/// repeated when several share a moment.
pub async fn list(
    conn: &mut PgConnection,
    filter: &Filter<'_>,
    limit: i64,
) -> Result<Vec<Entry>, sqlx::Error> {
    sqlx::query(
        "SELECT a.id, a.at, a.actor_type, a.actor_id, u.display_name AS actor_name, a.action,
                a.resource_type, a.resource_id, a.outcome, a.request_id, a.detail
           FROM audit_log a
           LEFT JOIN users u ON a.actor_type = 'user' AND u.id = a.actor_id
          WHERE ($1::uuid IS NULL OR (a.at, a.id) < (SELECT at, id FROM audit_log WHERE id = $1))
            AND ($2::text IS NULL OR starts_with(a.action, $2))
            AND ($3::text IS NULL OR a.outcome = $3)
          ORDER BY a.at DESC, a.id DESC
          LIMIT $4",
    )
    .bind(filter.before)
    .bind(filter.action_prefix)
    .bind(filter.outcome.map(Outcome::as_str))
    .bind(limit)
    .fetch_all(conn)
    .await?
    .iter()
    .map(|row| {
        Ok(Entry {
            id: row.try_get("id")?,
            at: row.try_get("at")?,
            actor_type: row.try_get("actor_type")?,
            actor_id: row.try_get("actor_id")?,
            actor_name: row.try_get("actor_name")?,
            action: row.try_get("action")?,
            resource_type: row.try_get("resource_type")?,
            resource_id: row.try_get("resource_id")?,
            outcome: row.try_get("outcome")?,
            request_id: row.try_get("request_id")?,
            detail: row.try_get("detail")?,
        })
    })
    .collect()
}

impl Outcome {
    pub fn parse(text: &str) -> Option<Outcome> {
        match text {
            "allowed" => Some(Outcome::Allowed),
            "denied" => Some(Outcome::Denied),
            "failed" => Some(Outcome::Failed),
            _ => None,
        }
    }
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

    #[test]
    fn outcomes_are_read_back_from_their_names() {
        for outcome in [Outcome::Allowed, Outcome::Denied, Outcome::Failed] {
            assert_eq!(Outcome::parse(outcome.as_str()), Some(outcome));
        }
        assert_eq!(Outcome::parse("Allowed"), None);
        assert_eq!(Outcome::parse(""), None);
    }
}
