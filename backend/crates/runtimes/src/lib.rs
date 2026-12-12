//! Edge runtimes as the control plane keeps them: created with a one-time token, enrolled with
//! a public key, given a signed bundle, and trusted to say what they read.
//!
//! Like the other persistence modules, every function takes a transaction that already carries
//! the tenant context. A runtime speaks for one environment and for nothing else.

use audit::{AuditEvent, Outcome};
use edge_protocol::{
    BatchResult, Bundle, BundleConnection, BundlePoint, BundleWorkflow, Reading, VerifyingKey,
    decode_verifying_key, encode_key, hash_secret,
};
use serde_json::{Value, json};
use shared_kernel::{EnvironmentId, OrganizationId, RuntimeId, UserId};
use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

/// How long an enrolment token can be used.
pub const TOKEN_LIFETIME: time::Duration = time::Duration::hours(24);

#[derive(Debug, thiserror::Error)]
pub enum RuntimeError {
    /// Missing, or hidden by row-level security.
    #[error("not found")]
    NotFound,
    #[error("the name is already used")]
    Conflict,
    /// The token is wrong, used, expired or the runtime was revoked. One answer for all of
    /// them, so a caller learns nothing about which.
    #[error("the enrolment was refused")]
    Refused,
    #[error("the public key is not valid")]
    BadKey,
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for RuntimeError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::NotFound;
        }
        let database = error.as_database_error();
        match database.and_then(|e| e.code()).as_deref() {
            Some("23505") => Self::Conflict,
            Some("23503") => Self::NotFound,
            _ => Self::Database(error),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Actor<'a> {
    pub user: Option<UserId>,
    pub request_id: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Pending,
    Active,
    Revoked,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Pending => "pending",
            Status::Active => "active",
            Status::Revoked => "revoked",
        }
    }

    fn parse(text: &str) -> Result<Status, RuntimeError> {
        match text {
            "pending" => Ok(Status::Pending),
            "active" => Ok(Status::Active),
            "revoked" => Ok(Status::Revoked),
            _ => Err(RuntimeError::Database(sqlx::Error::Decode(
                "unknown runtime status".into(),
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    pub id: RuntimeId,
    pub environment_id: EnvironmentId,
    pub name: String,
    pub poll_seconds: i32,
    pub status: Status,
    pub enrolled_at: Option<OffsetDateTime>,
    pub last_seen_at: Option<OffsetDateTime>,
    pub bundle_sequence: Option<i64>,
    pub buffered: i32,
    pub dropped: i32,
    pub created_at: OffsetDateTime,
}

macro_rules! runtime_columns {
    () => {
        "id, environment_id, name, poll_seconds, status, enrolled_at, last_seen_at,
         bundle_sequence, buffered, dropped, created_at"
    };
}

fn runtime_of(row: &PgRow) -> Result<Runtime, RuntimeError> {
    Ok(Runtime {
        id: RuntimeId(row.try_get("id")?),
        environment_id: EnvironmentId(row.try_get("environment_id")?),
        name: row.try_get("name")?,
        poll_seconds: row.try_get("poll_seconds")?,
        status: Status::parse(&row.try_get::<String, _>("status")?)?,
        enrolled_at: row.try_get("enrolled_at")?,
        last_seen_at: row.try_get("last_seen_at")?,
        bundle_sequence: row.try_get("bundle_sequence")?,
        buffered: row.try_get("buffered")?,
        dropped: row.try_get("dropped")?,
        created_at: row.try_get("created_at")?,
    })
}

async fn record(
    conn: &mut PgConnection,
    organization: OrganizationId,
    actor: Actor<'_>,
    action: &str,
    id: RuntimeId,
    detail: Value,
) -> Result<(), RuntimeError> {
    audit::record(
        conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: match actor.user {
                Some(_) => "user",
                None => "runtime",
            },
            actor_id: actor.user.map(|u| u.0).or(Some(id.0)),
            action,
            resource_type: Some("runtime"),
            resource_id: Some(id.0),
            outcome: Outcome::Allowed,
            request_id: actor.request_id,
            detail: Some(detail),
        },
    )
    .await?;
    Ok(())
}

/// A runtime to make. `secret` is the one-time secret of its token; only its hash is stored.
pub struct NewRuntime<'a> {
    pub id: RuntimeId,
    pub name: &'a str,
    pub poll_seconds: i32,
    pub secret: &'a str,
}

/// Makes a runtime that waits for its first enrolment.
pub async fn create(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    new: &NewRuntime<'_>,
    actor: Actor<'_>,
) -> Result<Runtime, RuntimeError> {
    let id = new.id;
    sqlx::query(
        "INSERT INTO runtimes
           (id, organization_id, environment_id, name, poll_seconds, status, enrolment_hash,
            enrolment_expires_at, created_by)
         VALUES ($1, $2, $3, $4, $5, 'pending', $6, $7, $8)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(environment.0)
    .bind(new.name)
    .bind(new.poll_seconds)
    .bind(hash_secret(new.secret))
    .bind(OffsetDateTime::now_utc() + TOKEN_LIFETIME)
    .bind(actor.user.map(|u| u.0))
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        "runtime.create",
        id,
        json!({ "environment_id": environment.public() }),
    )
    .await?;
    get(conn, organization, environment, id).await
}

pub async fn get(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: RuntimeId,
) -> Result<Runtime, RuntimeError> {
    let row = sqlx::query(concat!(
        "SELECT ",
        runtime_columns!(),
        " FROM runtimes WHERE organization_id = $1 AND environment_id = $2 AND id = $3"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    runtime_of(&row)
}

pub async fn list(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
) -> Result<Vec<Runtime>, RuntimeError> {
    sqlx::query(concat!(
        "SELECT ",
        runtime_columns!(),
        " FROM runtimes WHERE organization_id = $1 AND environment_id = $2
          ORDER BY created_at DESC, id DESC"
    ))
    .bind(organization.0)
    .bind(environment.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(runtime_of)
    .collect()
}

/// Takes a runtime out of service for good: its key no longer authenticates and its token no
/// longer enrols.
pub async fn revoke(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: RuntimeId,
    actor: Actor<'_>,
) -> Result<Runtime, RuntimeError> {
    let done = sqlx::query(
        "UPDATE runtimes SET status = 'revoked', enrolment_hash = NULL, enrolment_expires_at = NULL
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 AND status <> 'revoked'",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .execute(&mut *conn)
    .await?;
    if done.rows_affected() == 0 {
        // Either it does not exist, or it was revoked already; the first is a 404.
        get(conn, organization, environment, id).await?;
    } else {
        record(conn, organization, actor, "runtime.revoke", id, json!({})).await?;
    }
    get(conn, organization, environment, id).await
}

/// What enrolling gives back: where the runtime belongs.
#[derive(Debug, Clone, Copy)]
pub struct Enrolled {
    pub environment: EnvironmentId,
}

/// Enrols a waiting runtime with the secret of its token and the public half of its key. The
/// token works once: the hash is cleared, so a second try, a wrong secret, an expired token and
/// a revoked runtime all end the same way.
pub async fn enrol(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: RuntimeId,
    secret: &str,
    public_key: &[u8],
) -> Result<Enrolled, RuntimeError> {
    if public_key.len() != 32 {
        return Err(RuntimeError::BadKey);
    }
    // The key must be a point on the curve, not only 32 bytes.
    let encoded = encode_key(public_key);
    decode_verifying_key(&encoded).map_err(|_| RuntimeError::BadKey)?;
    let done = sqlx::query(
        "UPDATE runtimes
            SET status = 'active', public_key = $4, enrolled_at = now(), enrolment_hash = NULL,
                enrolment_expires_at = NULL
          WHERE organization_id = $1 AND id = $2 AND status = 'pending'
            AND enrolment_hash = $3 AND enrolment_expires_at > now()
        RETURNING environment_id",
    )
    .bind(organization.0)
    .bind(id.0)
    .bind(hash_secret(secret))
    .bind(public_key)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = done else {
        return Err(RuntimeError::Refused);
    };
    let environment = EnvironmentId(row.try_get("environment_id")?);
    record(
        conn,
        organization,
        Actor {
            user: None,
            request_id: None,
        },
        "runtime.enrol",
        id,
        json!({ "environment_id": environment.public() }),
    )
    .await?;
    Ok(Enrolled { environment })
}

/// The key a request must be signed with, for a runtime that is enrolled and not revoked.
pub async fn key_of(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: RuntimeId,
) -> Result<(EnvironmentId, VerifyingKey), RuntimeError> {
    let row = sqlx::query(
        "SELECT environment_id, public_key FROM runtimes
          WHERE organization_id = $1 AND id = $2 AND status = 'active'",
    )
    .bind(organization.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let bytes: Vec<u8> = row.try_get("public_key")?;
    let key = decode_verifying_key(&encode_key(&bytes)).map_err(|_| RuntimeError::BadKey)?;
    Ok((EnvironmentId(row.try_get("environment_id")?), key))
}

/// Notes that the runtime was heard from, and what it says about itself.
pub async fn heard(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: RuntimeId,
    status: Option<(Option<i64>, i32, i32)>,
) -> Result<(), RuntimeError> {
    match status {
        Some((sequence, buffered, dropped)) => {
            sqlx::query(
                "UPDATE runtimes SET last_seen_at = now(), bundle_sequence = $3, buffered = $4,
                        dropped = $5
                  WHERE organization_id = $1 AND id = $2",
            )
            .bind(organization.0)
            .bind(id.0)
            .bind(sequence)
            .bind(buffered.max(0))
            .bind(dropped.max(0))
            .execute(&mut *conn)
            .await?;
        }
        None => {
            sqlx::query(
                "UPDATE runtimes SET last_seen_at = now() WHERE organization_id = $1 AND id = $2",
            )
            .bind(organization.0)
            .bind(id.0)
            .execute(&mut *conn)
            .await?;
        }
    }
    Ok(())
}

/// The next sequence number of a bundle. It follows the clock in microseconds, and never goes
/// below what the runtime says it runs: a clock that was put back (a correction, a restore)
/// must not make every later bundle look old to it.
fn next_sequence(running: Option<i64>) -> i64 {
    let clock = (OffsetDateTime::now_utc().unix_timestamp_nanos() / 1_000) as i64;
    running.map_or(clock, |running| clock.max(running.saturating_add(1)))
}

/// What the runtime should run now: the workflow versions live in its environment, and the
/// connections and data points it polls. Credentials are not part of it.
pub async fn assemble_bundle(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: RuntimeId,
) -> Result<Bundle, RuntimeError> {
    let runtime = get(conn, organization, environment, id).await?;
    let workflows = sqlx::query(
        "SELECT w.name, v.number, v.definition
           FROM deployments d
           JOIN workflow_versions v ON v.organization_id = d.organization_id AND v.id = d.version_id
           JOIN workflows w ON w.organization_id = d.organization_id AND w.id = d.workflow_id
          WHERE d.organization_id = $1 AND d.environment_id = $2 AND d.status = 'active'
          ORDER BY w.name",
    )
    .bind(organization.0)
    .bind(environment.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|row| {
        Ok(BundleWorkflow {
            name: row.try_get("name")?,
            version: row.try_get("number")?,
            definition: row.try_get("definition")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let connections = sqlx::query(
        "SELECT c.name, c.connector_id, c.config, c.writes,
                EXISTS (SELECT 1 FROM connection_secrets s
                         WHERE s.organization_id = c.organization_id AND s.connection_id = c.id)
                  AS has_credentials
           FROM connections c
          WHERE c.organization_id = $1 AND c.environment_id = $2
          ORDER BY c.name",
    )
    .bind(organization.0)
    .bind(environment.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|row| {
        Ok(BundleConnection {
            name: row.try_get("name")?,
            connector_id: row.try_get("connector_id")?,
            config: row.try_get("config")?,
            writes: row.try_get("writes")?,
            has_credentials: row.try_get("has_credentials")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let data_points = sqlx::query(
        "SELECT p.name, a.name AS asset, c.name AS connection, p.operation, p.input, p.unit,
                p.value_path
           FROM data_points p
           JOIN assets a ON a.organization_id = p.organization_id AND a.id = p.asset_id
           JOIN connections c ON c.organization_id = p.organization_id AND c.id = p.connection_id
          WHERE p.organization_id = $1 AND p.environment_id = $2
          ORDER BY a.name, p.name",
    )
    .bind(organization.0)
    .bind(environment.0)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|row| {
        Ok(BundlePoint {
            name: row.try_get("name")?,
            asset: row.try_get("asset")?,
            connection: row.try_get("connection")?,
            operation: row.try_get("operation")?,
            input: row.try_get("input")?,
            unit: row.try_get("unit")?,
            value_path: row.try_get("value_path")?,
        })
    })
    .collect::<Result<Vec<_>, sqlx::Error>>()?;
    let now = OffsetDateTime::now_utc();
    Ok(Bundle {
        organization: organization.public(),
        environment: environment.public(),
        runtime: id.public(),
        sequence: next_sequence(runtime.bundle_sequence),
        issued_at: now.format(&Rfc3339).unwrap_or_default(),
        poll_seconds: runtime.poll_seconds as u32,
        workflows,
        connections,
        data_points,
    })
}

/// Stores a batch of readings. A reading that is already stored, under the same key, counts as
/// a duplicate and changes nothing, so a batch can be sent again after any failure.
pub async fn ingest(
    conn: &mut PgConnection,
    organization: OrganizationId,
    id: RuntimeId,
    readings: &[Reading],
) -> Result<BatchResult, RuntimeError> {
    let mut stored = 0u32;
    for reading in readings {
        let occurred = OffsetDateTime::parse(&reading.occurred_at, &Rfc3339)
            .map_err(|_| RuntimeError::Refused)?;
        let done = sqlx::query(
            "INSERT INTO runtime_readings
               (id, organization_id, runtime_id, data_point, key, occurred_at, value)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (organization_id, runtime_id, key) DO NOTHING",
        )
        .bind(Uuid::now_v7())
        .bind(organization.0)
        .bind(id.0)
        .bind(&reading.data_point)
        .bind(&reading.key)
        .bind(occurred)
        .bind(&reading.value)
        .execute(&mut *conn)
        .await?;
        stored += done.rows_affected() as u32;
    }
    Ok(BatchResult {
        stored,
        duplicates: readings.len() as u32 - stored,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stored {
    pub key: String,
    pub data_point: String,
    pub occurred_at: OffsetDateTime,
    pub received_at: OffsetDateTime,
    pub value: Value,
}

/// The latest readings of a runtime, newest first.
pub async fn readings(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: RuntimeId,
    limit: i64,
) -> Result<Vec<Stored>, RuntimeError> {
    // The runtime must be in this environment, or nothing is found.
    get(conn, organization, environment, id).await?;
    sqlx::query(
        "SELECT key, data_point, occurred_at, received_at, value FROM runtime_readings
          WHERE organization_id = $1 AND runtime_id = $2
          ORDER BY occurred_at DESC, id DESC LIMIT $3",
    )
    .bind(organization.0)
    .bind(id.0)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?
    .iter()
    .map(|row| {
        Ok(Stored {
            key: row.try_get("key")?,
            data_point: row.try_get("data_point")?,
            occurred_at: row.try_get("occurred_at")?,
            received_at: row.try_get("received_at")?,
            value: row.try_get("value")?,
        })
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::next_sequence;

    #[test]
    fn a_sequence_follows_the_clock_and_never_goes_below_what_runs() {
        let clock = next_sequence(None);
        assert!(clock > 1_700_000_000_000_000, "microseconds since 1970");
        assert!(next_sequence(Some(1)) >= clock);
        // A runtime that runs something from the future (the clock was put back since).
        let ahead = clock + 3_600_000_000;
        assert_eq!(next_sequence(Some(ahead)), ahead + 1);
        assert_eq!(next_sequence(Some(i64::MAX)), i64::MAX);
    }
}
