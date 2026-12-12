//! The registry of what is monitored: assets and the data points read from them.
//!
//! Like the other persistence modules, every function takes a transaction that already carries
//! the tenant context. What a data point reads is checked by the caller against the manifest of
//! its connector; this module decides only what is stored and how, and that an asset and a
//! connection are looked up inside the environment of the request.

use audit::{AuditEvent, Outcome};
use serde_json::{Value, json};
use shared_kernel::{AssetId, ConnectionId, DataPointId, EnvironmentId, OrganizationId, UserId};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    /// Missing, or hidden by row-level security.
    #[error("not found")]
    NotFound,
    #[error("the name is already used")]
    Conflict,
    /// A data point names an asset or a connection that is not in this environment.
    #[error("no such {0}")]
    UnknownParent(&'static str),
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for DeviceError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::NotFound;
        }
        let database = error.as_database_error();
        let constraint = database.and_then(|e| e.constraint()).unwrap_or_default();
        match database.and_then(|e| e.code()).as_deref() {
            Some("23505") => Self::Conflict,
            // The environment does not exist, or is another organization's.
            Some("23503") if constraint == "assets_organization_id_environment_id_fkey" => {
                Self::NotFound
            }
            Some("23503") if constraint.ends_with("_asset_id_fkey") => Self::UnknownParent("asset"),
            Some("23503") if constraint.ends_with("_connection_id_fkey") => {
                Self::UnknownParent("connection")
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub id: AssetId,
    pub environment_id: EnvironmentId,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DataPoint {
    pub id: DataPointId,
    pub environment_id: EnvironmentId,
    pub asset_id: AssetId,
    pub connection_id: ConnectionId,
    pub name: String,
    pub unit: String,
    pub operation: String,
    pub input: Value,
    pub value_path: String,
}

pub struct NewDataPoint<'a> {
    pub environment: EnvironmentId,
    pub asset: AssetId,
    pub connection: ConnectionId,
    pub name: &'a str,
    pub unit: &'a str,
    pub operation: &'a str,
    pub input: &'a Value,
    pub value_path: &'a str,
}

/// `None` keeps what is stored. The operation and its input change together or not at all.
#[derive(Debug, Default)]
pub struct PointChange<'a> {
    pub name: Option<&'a str>,
    pub unit: Option<&'a str>,
    pub read: Option<(&'a str, &'a Value)>,
    pub value_path: Option<&'a str>,
}

async fn record(
    conn: &mut PgConnection,
    organization: OrganizationId,
    actor: Actor<'_>,
    action: &str,
    resource: &str,
    id: Uuid,
    detail: Value,
) -> Result<(), DeviceError> {
    audit::record(
        conn,
        &AuditEvent {
            organization_id: organization,
            actor_type: "user",
            actor_id: Some(actor.user.0),
            action,
            resource_type: Some(resource),
            resource_id: Some(id),
            outcome: Outcome::Allowed,
            request_id: actor.request_id,
            detail: Some(detail),
        },
    )
    .await?;
    Ok(())
}

// ---- assets ----

fn asset(environment: EnvironmentId, row: &sqlx::postgres::PgRow) -> Asset {
    Asset {
        id: AssetId(row.get("id")),
        environment_id: environment,
        name: row.get("name"),
        description: row.get("description"),
    }
}

pub async fn create_asset(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    name: &str,
    description: &str,
    actor: Actor<'_>,
) -> Result<AssetId, DeviceError> {
    let id = AssetId::new();
    sqlx::query(
        "INSERT INTO assets (id, organization_id, environment_id, name, description)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(environment.0)
    .bind(name)
    .bind(description)
    .execute(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        "asset.create",
        "asset",
        id.0,
        json!({ "name": name }),
    )
    .await?;
    Ok(id)
}

pub async fn list_assets(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
) -> Result<Vec<Asset>, DeviceError> {
    let rows = sqlx::query(
        "SELECT id, name, description FROM assets
          WHERE organization_id = $1 AND environment_id = $2 ORDER BY name, id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(|row| asset(environment, row)).collect())
}

/// One asset, only if it is in this environment: access is granted per environment, so a lookup
/// by id alone would let an id from production be read through a staging path.
pub async fn get_asset(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: AssetId,
) -> Result<Asset, DeviceError> {
    let row = sqlx::query(
        "SELECT id, name, description FROM assets
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(conn)
    .await?;
    Ok(asset(environment, &row))
}

pub async fn update_asset(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: AssetId,
    name: Option<&str>,
    description: Option<&str>,
    actor: Actor<'_>,
) -> Result<(), DeviceError> {
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE assets SET name = COALESCE($4, name), description = COALESCE($5, description),
                updated_at = now()
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 RETURNING id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .bind(name)
    .bind(description)
    .fetch_one(&mut *conn)
    .await?;
    let detail = json!({ "name": name, "description_changed": description.is_some() });
    record(
        conn,
        organization,
        actor,
        "asset.update",
        "asset",
        id.0,
        detail,
    )
    .await
}

/// Removes the asset and its data points.
pub async fn delete_asset(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: AssetId,
    actor: Actor<'_>,
) -> Result<(), DeviceError> {
    let points: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM data_points
          WHERE organization_id = $1 AND environment_id = $2 AND asset_id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    sqlx::query_scalar::<_, Uuid>(
        "DELETE FROM assets WHERE organization_id = $1 AND environment_id = $2 AND id = $3
         RETURNING id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    let detail = json!({ "data_points_removed": points });
    record(
        conn,
        organization,
        actor,
        "asset.delete",
        "asset",
        id.0,
        detail,
    )
    .await
}

// ---- data points ----

fn point(environment: EnvironmentId, row: &sqlx::postgres::PgRow) -> DataPoint {
    DataPoint {
        id: DataPointId(row.get("id")),
        environment_id: environment,
        asset_id: AssetId(row.get("asset_id")),
        connection_id: ConnectionId(row.get("connection_id")),
        name: row.get("name"),
        unit: row.get("unit"),
        operation: row.get("operation"),
        input: row.get("input"),
        value_path: row.get("value_path"),
    }
}

pub async fn create_point(
    conn: &mut PgConnection,
    organization: OrganizationId,
    new: NewDataPoint<'_>,
    actor: Actor<'_>,
) -> Result<DataPointId, DeviceError> {
    let id = DataPointId::new();
    sqlx::query(
        "INSERT INTO data_points
           (id, organization_id, environment_id, asset_id, connection_id, name, unit, operation,
            input, value_path)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id.0)
    .bind(organization.0)
    .bind(new.environment.0)
    .bind(new.asset.0)
    .bind(new.connection.0)
    .bind(new.name)
    .bind(new.unit)
    .bind(new.operation)
    .bind(new.input)
    .bind(new.value_path)
    .execute(&mut *conn)
    .await?;
    let detail = json!({
        "name": new.name,
        "asset": new.asset.public(),
        "connection": new.connection.public(),
        "operation": new.operation,
    });
    record(
        conn,
        organization,
        actor,
        "data_point.create",
        "data_point",
        id.0,
        detail,
    )
    .await?;
    Ok(id)
}

/// The data points of an environment, or of one asset in it.
pub async fn list_points(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    asset: Option<AssetId>,
) -> Result<Vec<DataPoint>, DeviceError> {
    let rows = sqlx::query(
        "SELECT id, asset_id, connection_id, name, unit, operation, input, value_path
           FROM data_points
          WHERE organization_id = $1 AND environment_id = $2
            AND ($3::uuid IS NULL OR asset_id = $3)
          ORDER BY name, id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(asset.map(|a| a.0))
    .fetch_all(conn)
    .await?;
    Ok(rows.iter().map(|row| point(environment, row)).collect())
}

pub async fn get_point(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DataPointId,
) -> Result<DataPoint, DeviceError> {
    let row = sqlx::query(
        "SELECT id, asset_id, connection_id, name, unit, operation, input, value_path
           FROM data_points
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(conn)
    .await?;
    Ok(point(environment, &row))
}

pub async fn update_point(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DataPointId,
    change: PointChange<'_>,
    actor: Actor<'_>,
) -> Result<(), DeviceError> {
    let (operation, input) = match change.read {
        Some((operation, input)) => (Some(operation), Some(input)),
        None => (None, None),
    };
    sqlx::query_scalar::<_, Uuid>(
        "UPDATE data_points SET
                name = COALESCE($4, name), unit = COALESCE($5, unit),
                operation = COALESCE($6, operation), input = COALESCE($7, input),
                value_path = COALESCE($8, value_path), updated_at = now()
          WHERE organization_id = $1 AND environment_id = $2 AND id = $3 RETURNING id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .bind(change.name)
    .bind(change.unit)
    .bind(operation)
    .bind(input)
    .bind(change.value_path)
    .fetch_one(&mut *conn)
    .await?;
    let detail = json!({
        "name": change.name,
        "unit": change.unit,
        "operation": operation,
        "read_changed": change.read.is_some(),
        "value_path": change.value_path,
    });
    record(
        conn,
        organization,
        actor,
        "data_point.update",
        "data_point",
        id.0,
        detail,
    )
    .await
}

pub async fn delete_point(
    conn: &mut PgConnection,
    organization: OrganizationId,
    environment: EnvironmentId,
    id: DataPointId,
    actor: Actor<'_>,
) -> Result<(), DeviceError> {
    sqlx::query_scalar::<_, Uuid>(
        "DELETE FROM data_points WHERE organization_id = $1 AND environment_id = $2 AND id = $3
         RETURNING id",
    )
    .bind(organization.0)
    .bind(environment.0)
    .bind(id.0)
    .fetch_one(&mut *conn)
    .await?;
    record(
        conn,
        organization,
        actor,
        "data_point.delete",
        "data_point",
        id.0,
        json!({}),
    )
    .await
}

/// How many data points read through a connection, for refusing its removal.
pub async fn points_using(
    conn: &mut PgConnection,
    organization: OrganizationId,
    connection: ConnectionId,
) -> Result<i64, DeviceError> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM data_points WHERE organization_id = $1 AND connection_id = $2",
    )
    .bind(organization.0)
    .bind(connection.0)
    .fetch_one(conn)
    .await?)
}
