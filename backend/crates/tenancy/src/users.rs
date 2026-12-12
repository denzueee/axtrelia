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

/// Shown until a token carries a name.
const UNNAMED: &str = "Unnamed user";

/// Finds the user for a verified OIDC subject, creating it on first sight. The display name is
/// refreshed only when `display_name` is given and differs, so a token without a name never
/// erases a known one and an ordinary request writes nothing. Needs a transaction opened with
/// `RlsContext::subject(subject)`; the policy only lets a caller create or update the row of
/// its own subject.
pub async fn find_or_create(
    conn: &mut PgConnection,
    subject: &str,
    display_name: Option<&str>,
) -> Result<User, TenancyError> {
    let found: Option<(Uuid, String)> =
        sqlx::query_as("SELECT id, display_name FROM users WHERE subject = $1")
            .bind(subject)
            .fetch_optional(&mut *conn)
            .await?;
    let (id, display_name) = match found {
        Some((id, stored)) if display_name.is_none_or(|name| name == stored) => (id, stored),
        _ => {
            // The conflict branch covers a changed name and a concurrent first sign-in.
            sqlx::query_as(
                "INSERT INTO users (id, subject, display_name) VALUES ($1, $2, COALESCE($3, $4))
                 ON CONFLICT (subject)
                 DO UPDATE SET display_name = COALESCE($3, users.display_name)
                 RETURNING id, display_name",
            )
            .bind(UserId::new().0)
            .bind(subject)
            .bind(display_name)
            .bind(UNNAMED)
            .fetch_one(conn)
            .await?
        }
    };
    Ok(User {
        id: UserId(id),
        subject: subject.to_string(),
        display_name,
    })
}
