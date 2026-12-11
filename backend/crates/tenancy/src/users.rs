use shared_kernel::UserId;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::TenancyError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct User {
    pub id: UserId,
    pub subject: String,
    pub display_name: String,
}

/// Finds the user for a verified OIDC subject, creating it on first sight and refreshing the
/// display name. Needs a transaction opened with `RlsContext::subject(subject)`; the policy
/// only lets a caller create or update the row of its own subject.
pub async fn find_or_create(
    conn: &mut PgConnection,
    subject: &str,
    display_name: &str,
) -> Result<User, TenancyError> {
    let (id, subject, display_name): (Uuid, String, String) = sqlx::query_as(
        "INSERT INTO users (id, subject, display_name) VALUES ($1, $2, $3)
         ON CONFLICT (subject) DO UPDATE SET display_name = EXCLUDED.display_name
         RETURNING id, subject, display_name",
    )
    .bind(UserId::new().0)
    .bind(subject)
    .bind(display_name)
    .fetch_one(conn)
    .await?;
    Ok(User {
        id: UserId(id),
        subject,
        display_name,
    })
}
