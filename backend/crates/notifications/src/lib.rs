//! The record of messages sent through notification channels.
//!
//! A channel is a connection of a messaging provider; this crate keeps what was sent through it
//! and how it went. Every function takes a transaction that already carries the tenant context.
//! One send has one key, so the attempts of a retry update one row, and a message that a crash
//! left `accepted` is found again by the same key.

use shared_kernel::{ConnectionId, DeliveryId, EnvironmentId, ExecutionId, OrganizationId};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;

#[derive(Debug, thiserror::Error)]
pub enum NotificationError {
    /// The environment, channel or run is not there, or is another organization's.
    #[error("not found")]
    NotFound,
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for NotificationError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::NotFound;
        }
        match error.as_database_error().and_then(|e| e.code()).as_deref() {
            Some("23503") => Self::NotFound,
            _ => Self::Database(error),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Workflow,
    Test,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Accepted,
    Sent,
    Failed,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Accepted => "accepted",
            State::Sent => "sent",
            State::Failed => "failed",
        }
    }

    fn parse(text: &str) -> State {
        match text {
            "sent" => State::Sent,
            "failed" => State::Failed,
            _ => State::Accepted,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub id: DeliveryId,
    pub environment_id: EnvironmentId,
    pub connection_id: ConnectionId,
    pub execution_id: Option<ExecutionId>,
    pub node_id: Option<String>,
    pub kind: Kind,
    pub text: String,
    pub state: State,
    pub attempt: i32,
    pub provider_message_id: Option<String>,
    pub error_class: Option<String>,
    pub error_message: Option<String>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

/// What is about to be sent.
pub struct Attempt<'a> {
    pub environment: EnvironmentId,
    pub connection: ConnectionId,
    pub execution: Option<ExecutionId>,
    pub node: Option<&'a str>,
    pub kind: Kind,
    pub text: &'a str,
    /// Stable across the attempts of this send.
    pub key: &'a str,
    pub attempt: i32,
}

/// How an attempt ended.
pub enum Outcome<'a> {
    Sent { message_id: &'a str },
    Failed { class: &'a str, message: &'a str },
}

macro_rules! columns {
    () => {
        "id, environment_id, connection_id, execution_id, node_id, kind, text, state, attempt,
         provider_message_id, error_class, error_message, created_at, updated_at"
    };
}

/// What to do after an attempt was recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Begun {
    /// Send it.
    Send,
    /// This send already went through. Sending again would post the message twice, since the
    /// providers cannot tell a repeat from a new message, so the answer of the first is kept.
    AlreadySent { message_id: String },
}

/// Records that an attempt starts. The first attempt adds the row; a later one, or the same one
/// after a crash, takes it back to `accepted`. A send that already went through is left as it
/// is and said so.
pub async fn begin(
    conn: &mut PgConnection,
    organization: OrganizationId,
    attempt: &Attempt<'_>,
) -> Result<Begun, NotificationError> {
    let started = sqlx::query(
        "INSERT INTO deliveries
           (id, organization_id, environment_id, connection_id, execution_id, node_id, kind,
            text, state, attempt, idempotency_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 'accepted', $9, $10)
         ON CONFLICT (organization_id, environment_id, idempotency_key) DO UPDATE SET
           state = 'accepted', attempt = EXCLUDED.attempt, error_class = NULL,
           error_message = NULL, updated_at = now()
           WHERE deliveries.state <> 'sent'
         RETURNING id",
    )
    .bind(DeliveryId::new().0)
    .bind(organization.0)
    .bind(attempt.environment.0)
    .bind(attempt.connection.0)
    .bind(attempt.execution.map(|e| e.0))
    .bind(attempt.node)
    .bind(match attempt.kind {
        Kind::Workflow => "workflow",
        Kind::Test => "test",
    })
    .bind(attempt.text)
    .bind(attempt.attempt)
    .bind(attempt.key)
    .fetch_optional(&mut *conn)
    .await?;
    if started.is_some() {
        return Ok(Begun::Send);
    }
    let sent = get_by_key(conn, organization, attempt.environment, attempt.key)
        .await?
        .and_then(|d| d.provider_message_id)
        .ok_or(NotificationError::NotFound)?;
    Ok(Begun::AlreadySent { message_id: sent })
}

/// Holds other transactions that test the same channel until this one ends, so that "no test in
/// the last few seconds" and the row of the next one are decided together.
pub async fn lock_tests(
    conn: &mut PgConnection,
    connection: ConnectionId,
) -> Result<(), NotificationError> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(connection.0.to_string())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Records how the attempt went.
pub async fn finish(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    key: &str,
    outcome: Outcome<'_>,
) -> Result<(), NotificationError> {
    let (state, message_id, class, message) = match outcome {
        Outcome::Sent { message_id } => ("sent", Some(message_id), None, None),
        Outcome::Failed { class, message } => ("failed", None, Some(class), Some(message)),
    };
    let changed = sqlx::query(
        "UPDATE deliveries SET state = $4, provider_message_id = $5, error_class = $6,
                error_message = $7, updated_at = now()
          WHERE organization_id = $1 AND environment_id = $2 AND idempotency_key = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(key)
    .bind(state)
    .bind(message_id)
    .bind(class)
    .bind(message)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(NotificationError::NotFound);
    }
    Ok(())
}

fn delivery_of(row: &sqlx::postgres::PgRow) -> Result<Delivery, sqlx::Error> {
    let kind: String = row.try_get("kind")?;
    let state: String = row.try_get("state")?;
    Ok(Delivery {
        id: DeliveryId(row.try_get("id")?),
        environment_id: EnvironmentId(row.try_get("environment_id")?),
        connection_id: ConnectionId(row.try_get("connection_id")?),
        execution_id: row
            .try_get::<Option<uuid::Uuid>, _>("execution_id")?
            .map(ExecutionId),
        node_id: row.try_get("node_id")?,
        kind: if kind == "test" {
            Kind::Test
        } else {
            Kind::Workflow
        },
        text: row.try_get("text")?,
        state: State::parse(&state),
        attempt: row.try_get("attempt")?,
        provider_message_id: row.try_get("provider_message_id")?,
        error_class: row.try_get("error_class")?,
        error_message: row.try_get("error_message")?,
        created_at: row.try_get("created_at")?,
        updated_at: row.try_get("updated_at")?,
    })
}

/// Newest first.
pub async fn list(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    limit: i64,
) -> Result<Vec<Delivery>, NotificationError> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM deliveries WHERE organization_id = $1 AND environment_id = $2
          ORDER BY created_at DESC, id DESC LIMIT $3"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows.iter().map(delivery_of).collect::<Result<_, _>>()?)
}

/// Whether a test message was sent through this channel in the last `seconds`.
pub async fn tested_within(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    connection: ConnectionId,
    seconds: i32,
) -> Result<bool, NotificationError> {
    let recent: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM deliveries
          WHERE organization_id = $1 AND environment_id = $2 AND connection_id = $3
            AND kind = 'test' AND created_at > now() - make_interval(secs => $4))",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(connection.0)
    .bind(f64::from(seconds))
    .fetch_one(&mut *conn)
    .await?;
    Ok(recent)
}

/// The send with this key, if there is one.
pub async fn get_by_key(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    key: &str,
) -> Result<Option<Delivery>, NotificationError> {
    let row = sqlx::query(concat!(
        "SELECT ",
        columns!(),
        " FROM deliveries
          WHERE organization_id = $1 AND environment_id = $2 AND idempotency_key = $3"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.as_ref().map(delivery_of).transpose()?)
}
