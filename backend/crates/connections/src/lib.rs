//! Configured connections and their encrypted credentials.
//!
//! Like the other persistence modules, every function takes a transaction that already carries
//! the tenant context. Settings are validated by the caller against the connector's manifest;
//! this module decides only what is stored and how.
//!
//! Credentials never travel with a connection that is read for display. [`resolve`] is the one
//! way to get them back, together with the settings they belong to.

use audit::{AuditEvent, Outcome};
use secrets::{Context, Keyring, Sealed};
use serde_json::{Value, json};
use shared_kernel::{ConnectionId, EnvironmentId, OrganizationId, UserId};
use sqlx::{PgConnection, Row};
use time::OffsetDateTime;
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum ConnectionError {
    /// Missing, or hidden by row-level security.
    #[error("not found")]
    NotFound,
    #[error("a connection with this name already exists in the environment")]
    Conflict,
    /// Data points still read through it.
    #[error("the connection is used by data points")]
    InUse,
    /// Settings changed and the stored credentials were not sent again.
    #[error("credentials must be entered again when settings change")]
    CredentialsRequired,
    #[error("a stored credential cannot be opened")]
    Unreadable,
    #[error("a credential cannot be encrypted")]
    Sealing,
    #[error("a credential is given twice")]
    DuplicateCredential,
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for ConnectionError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::NotFound;
        }
        let database = error.as_database_error();
        match database.and_then(|e| e.code()).as_deref() {
            Some("23505") => Self::Conflict,
            // The environment does not exist, or is another organization's.
            Some("23503")
                if database.and_then(|e| e.constraint())
                    == Some("connections_organization_id_environment_id_fkey") =>
            {
                Self::NotFound
            }
            // `data_points` holds the connection with ON DELETE RESTRICT.
            Some("23503")
                if database.and_then(|e| e.constraint()).is_some_and(|c| {
                    c.starts_with("data_points_") && c.ends_with("_connection_id_fkey")
                }) =>
            {
                Self::InUse
            }
            _ => Self::Database(error),
        }
    }
}

/// Who performs a change, for the audit trail.
#[derive(Debug, Clone, Copy)]
pub struct Actor<'a> {
    pub user: UserId,
    pub request_id: Option<&'a str>,
}

/// A credential as it arrives, to be encrypted.
pub struct Credential {
    pub name: String,
    pub value: Zeroizing<String>,
}

impl std::fmt::Debug for Credential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Credential({}: ***)", self.name)
    }
}

impl Credential {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: Zeroizing::new(value.into()),
        }
    }
}

/// What may be shown about a stored credential.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CredentialInfo {
    pub name: String,
    /// Higher each time it is set, also after it was removed in between.
    pub version: i32,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub id: ConnectionId,
    pub environment_id: EnvironmentId,
    pub connector_id: String,
    pub connector_version: String,
    pub name: String,
    pub config: Value,
    pub writes: bool,
    pub credentials: Vec<CredentialInfo>,
}

pub struct NewConnection<'a> {
    pub environment: EnvironmentId,
    pub connector_id: &'a str,
    pub connector_version: &'a str,
    pub name: &'a str,
    pub config: &'a Value,
    pub writes: bool,
    pub credentials: &'a [Credential],
}

/// `None` keeps what is stored.
#[derive(Debug, Default)]
pub struct Change<'a> {
    pub name: Option<&'a str>,
    pub config: Option<&'a Value>,
    pub writes: Option<bool>,
    /// The complete new set: a stored credential that is not in it is removed.
    pub credentials: Option<&'a [Credential]>,
    /// The connector version the new settings were checked against.
    pub connector_version: Option<&'a str>,
}

async fn record(
    conn: &mut PgConnection,
    organization: OrganizationId,
    actor: Actor<'_>,
    action: &str,
    id: ConnectionId,
    detail: Value,
) -> Result<(), ConnectionError> {
    audit::record(
        conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: "user",
            actor_id: Some(actor.user.0),
            action,
            resource_type: Some("connection"),
            resource_id: Some(id.0),
            outcome: Outcome::Allowed,
            request_id: actor.request_id,
            detail: Some(detail),
        },
    )
    .await?;
    Ok(())
}

fn names(credentials: &[Credential]) -> Vec<&str> {
    credentials.iter().map(|c| c.name.as_str()).collect()
}

fn no_name_twice(credentials: &[Credential]) -> Result<(), ConnectionError> {
    let mut seen = names(credentials);
    seen.sort_unstable();
    seen.dedup();
    if seen.len() == credentials.len() {
        Ok(())
    } else {
        Err(ConnectionError::DuplicateCredential)
    }
}

async fn store(
    conn: &mut PgConnection,
    keyring: &Keyring,
    organization: OrganizationId,
    id: ConnectionId,
    credential: &Credential,
    version: i32,
) -> Result<(), ConnectionError> {
    let context = Context {
        organization: organization.0,
        owner: id.0,
        name: &credential.name,
        version,
    };
    let sealed = keyring
        .seal(credential.value.as_bytes(), context)
        .map_err(|_| ConnectionError::Sealing)?;
    sqlx::query(
        "INSERT INTO connection_secrets
           (organization_id, connection_id, name, version, ciphertext, wrapped_key, key_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         ON CONFLICT (connection_id, name) DO UPDATE SET
           version = EXCLUDED.version, ciphertext = EXCLUDED.ciphertext,
           wrapped_key = EXCLUDED.wrapped_key, key_id = EXCLUDED.key_id, updated_at = now()",
    )
    .bind(organization.0)
    .bind(id.0)
    .bind(&credential.name)
    .bind(version)
    .bind(&sealed.ciphertext)
    .bind(&sealed.wrapped_key)
    .bind(&sealed.key_id)
    .execute(conn)
    .await?;
    Ok(())
}

pub async fn create(
    conn: &mut PgConnection,
    keyring: &Keyring,
    organization: OrganizationId,
    new: NewConnection<'_>,
    actor: Actor<'_>,
) -> Result<ConnectionId, ConnectionError> {
    no_name_twice(new.credentials)?;
    let id = ConnectionId::new();
    sqlx::query(
        "INSERT INTO connections
           (id, organization_id, environment_id, connector_id, connector_version, name, config,
            writes, credentials_version)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, 1)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(new.environment.0)
    .bind(new.connector_id)
    .bind(new.connector_version)
    .bind(new.name)
    .bind(new.config)
    .bind(new.writes)
    .execute(&mut *conn)
    .await?;
    for credential in new.credentials {
        store(conn, keyring, organization, id, credential, 1).await?;
    }
    let detail = json!({
        "connector": new.connector_id,
        "writes": new.writes,
        "credentials": names(new.credentials),
    });
    record(conn, organization, actor, "connection.create", id, detail).await?;
    Ok(id)
}

async fn credential_info(
    conn: &mut PgConnection,
    organization: OrganizationId,
    ids: &[Uuid],
) -> Result<Vec<(Uuid, CredentialInfo)>, ConnectionError> {
    let rows: Vec<(Uuid, String, i32, OffsetDateTime)> = sqlx::query_as(
        "SELECT connection_id, name, version, updated_at FROM connection_secrets
          WHERE organization_id = $1 AND connection_id = ANY($2) ORDER BY name",
    )
    .bind(organization.0)
    .bind(ids)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, version, updated_at)| {
            (
                id,
                CredentialInfo {
                    name,
                    version,
                    updated_at,
                },
            )
        })
        .collect())
}

/// The connections of an environment, or the one named, always within it.
async fn select(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    only: Option<ConnectionId>,
) -> Result<Vec<Connection>, ConnectionError> {
    let rows = sqlx::query(
        "SELECT id, connector_id, connector_version, name, config, writes FROM connections
          WHERE organization_id = $1 AND environment_id = $2 AND ($3::uuid IS NULL OR id = $3)
          ORDER BY name, id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(only.map(|id| id.0))
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<Uuid> = rows.iter().map(|row| row.get("id")).collect();
    let credentials = credential_info(conn, organization, &ids).await?;
    Ok(rows
        .into_iter()
        .map(|row| {
            let id: Uuid = row.get("id");
            Connection {
                id: ConnectionId(id),
                environment_id: environment,
                connector_id: row.get("connector_id"),
                connector_version: row.get("connector_version"),
                name: row.get("name"),
                config: row.get("config"),
                writes: row.get("writes"),
                credentials: credentials
                    .iter()
                    .filter(|(owner, _)| *owner == id)
                    .map(|(_, info)| info.clone())
                    .collect(),
            }
        })
        .collect())
}

pub async fn list(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
) -> Result<Vec<Connection>, ConnectionError> {
    select(conn, organization, environment, None).await
}

/// One connection, only if it is in this environment. Access is granted per environment, so a
/// lookup by id alone would let an id from production be read through a staging path.
pub async fn get(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: ConnectionId,
) -> Result<Connection, ConnectionError> {
    select(conn, organization, environment, Some(id))
        .await?
        .pop()
        .ok_or(ConnectionError::NotFound)
}

/// Like [`get`], and the row stays locked until the transaction ends: what is checked against
/// the stored settings is still true when [`update`] writes.
pub async fn get_for_update(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: ConnectionId,
) -> Result<Connection, ConnectionError> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM connections
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    get(conn, organization, environment, id).await
}

pub async fn update(
    conn: &mut PgConnection,
    keyring: &Keyring,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: ConnectionId,
    change: Change<'_>,
    actor: Actor<'_>,
) -> Result<(), ConnectionError> {
    if let Some(credentials) = change.credentials {
        no_name_twice(credentials)?;
    }
    // Locked, so a concurrent change cannot slip new settings under old credentials.
    let (stored, last_version): (Value, i32) = sqlx::query_as(
        "SELECT config, credentials_version FROM connections
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 FOR UPDATE",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let existing = credential_info(conn, organization, &[id.0]).await?;

    // Otherwise someone who may edit settings, but not read credentials, could point the
    // stored ones at a server of their own.
    let moved = change.config.is_some_and(|config| *config != stored);
    if moved && change.credentials.is_none() && !existing.is_empty() {
        return Err(ConnectionError::CredentialsRequired);
    }

    let version = last_version + i32::from(change.credentials.is_some());
    sqlx::query(
        "UPDATE connections SET
           name = COALESCE($4, name), config = COALESCE($5, config),
           writes = COALESCE($6, writes), credentials_version = $7,
           connector_version = COALESCE($8, connector_version), updated_at = now()
         WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .bind(change.name)
    .bind(change.config)
    .bind(change.writes)
    .bind(version)
    .bind(change.connector_version)
    .execute(&mut *conn)
    .await?;

    if let Some(credentials) = change.credentials {
        sqlx::query(
            "DELETE FROM connection_secrets
              WHERE organization_id = $1 AND connection_id = $2 AND NOT (name = ANY($3))",
        )
        .bind(organization.0)
        .bind(id.0)
        .bind(names(credentials))
        .execute(&mut *conn)
        .await?;
        for credential in credentials {
            store(conn, keyring, organization, id, credential, version).await?;
        }
    }

    let detail = json!({
        "name_changed": change.name.is_some(),
        "settings_changed": moved,
        "writes": change.writes,
        "credentials": change.credentials.map(names),
    });
    record(conn, organization, actor, "connection.update", id, detail).await
}

pub async fn delete(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: ConnectionId,
    actor: Actor<'_>,
) -> Result<(), ConnectionError> {
    let connector: String = sqlx::query_scalar(
        "DELETE FROM connections
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3
          RETURNING connector_id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let detail = json!({ "connector": connector });
    record(conn, organization, actor, "connection.delete", id, detail).await
}

/// Name, version, encrypted value, wrapped data key and master key id.
type SealedRow = (String, i32, Vec<u8>, Vec<u8>, String);

/// A connection with its decrypted credentials, for the code that is about to use them.
/// Nothing that answers a request may return the credentials.
///
/// The connection stays locked against changes until the transaction ends, and settings and
/// credentials are read under that lock: a concurrent update cannot pair the settings of one
/// version with the credentials of another, which could send them to the wrong server.
pub async fn resolve(
    conn: &mut PgConnection,
    keyring: &Keyring,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: ConnectionId,
) -> Result<(Connection, Vec<Credential>), ConnectionError> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT id FROM connections
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 FOR SHARE",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let connection = get(conn, organization, environment, id).await?;
    let rows: Vec<SealedRow> = sqlx::query_as(
        "SELECT name, version, ciphertext, wrapped_key, key_id FROM connection_secrets
          WHERE organization_id = $1 AND connection_id = $2 ORDER BY name",
    )
    .bind(organization.0)
    .bind(id.0)
    .fetch_all(conn)
    .await?;
    let credentials = rows
        .into_iter()
        .map(|(name, version, ciphertext, wrapped_key, key_id)| {
            let sealed = Sealed {
                key_id,
                wrapped_key,
                ciphertext,
            };
            let context = Context {
                organization: organization.0,
                owner: id.0,
                name: &name,
                version,
            };
            let opened = keyring
                .open(&sealed, context)
                .map_err(|_| ConnectionError::Unreadable)?;
            let value = std::str::from_utf8(&opened).map_err(|_| ConnectionError::Unreadable)?;
            Ok(Credential::new(name.clone(), value))
        })
        .collect::<Result<_, ConnectionError>>()?;
    Ok((connection, credentials))
}
