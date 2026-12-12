//! The registry of what is monitored: assets, the data points read from them, and reading one
//! now. What a data point reads is checked against the manifest of its connection's connector.

use std::collections::HashMap;
use std::time::Instant as StdInstant;

use audit::{AuditEvent, Outcome};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::{ConnectCtx, Egress, OpCtx, OperationKind};
use devices::{Actor, Asset, DataPoint, NewDataPoint, PointChange};
use serde::Deserialize;
use serde_json::{Value, json};
use shared_infra::db::begin;
use shared_kernel::{AppError, AssetId, ConnectionId, DataPointId, TenantContext};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use super::connections::{TEST_DEADLINE, connector, environment, holds_nul, keyring, to_secrets};
use crate::access::Tenant;
use crate::caller::Caller;
use crate::error::{ApiError, REQUEST_ID, current_request_id, ok};
use crate::http::AppState;
use crate::input::{ApiJson, clean_name, invalid};

/// Larger readings are summarised: a screen needs the value, not a megabyte of output.
const MAX_OUTPUT: usize = 64 * 1024;

#[derive(Deserialize)]
pub struct NewAsset {
    name: String,
    description: Option<String>,
}

/// An absent field keeps what is stored.
#[derive(Deserialize)]
pub struct AssetChange {
    name: Option<String>,
    description: Option<String>,
}

#[derive(Deserialize)]
pub struct NewPoint {
    asset_id: String,
    connection_id: String,
    name: String,
    unit: Option<String>,
    operation: String,
    input: Value,
    value_path: Option<String>,
}

/// The operation and its input change together; the connection and asset do not change.
#[derive(Deserialize)]
pub struct PointUpdate {
    name: Option<String>,
    unit: Option<String>,
    operation: Option<String>,
    input: Option<Value>,
    value_path: Option<String>,
}

fn asset_id(params: &HashMap<String, String>) -> Result<AssetId, ApiError> {
    Ok(params
        .get("asset")
        .and_then(|v| AssetId::from_public(v))
        .ok_or(AppError::NotFound)?)
}

fn point_id(params: &HashMap<String, String>) -> Result<DataPointId, ApiError> {
    Ok(params
        .get("point")
        .and_then(|v| DataPointId::from_public(v))
        .ok_or(AppError::NotFound)?)
}

fn text(value: Option<&str>, field: &str, max: usize) -> Result<Option<String>, ApiError> {
    clean(value, field, max, false)
}

/// Text that may run over several lines, such as a description.
fn lines(value: Option<&str>, field: &str, max: usize) -> Result<Option<String>, ApiError> {
    clean(value, field, max, true)
}

fn clean(
    value: Option<&str>,
    field: &str,
    max: usize,
    multiline: bool,
) -> Result<Option<String>, ApiError> {
    let Some(value) = value else { return Ok(None) };
    let value = value.trim();
    if value.chars().count() > max {
        return Err(invalid(field, "too_long"));
    }
    let allowed = |c: char| multiline && matches!(c, '\n' | '\r' | '\t');
    if value.chars().any(|c| c.is_control() && !allowed(c)) {
        return Err(invalid(field, "has_control_characters"));
    }
    Ok(Some(value.to_string()))
}

/// A JSON pointer into a reading, or nothing for the whole reading.
fn value_path(value: Option<&str>) -> Result<Option<String>, ApiError> {
    let path = text(value, "value_path", 200)?;
    if path
        .as_deref()
        .is_some_and(|p| !p.is_empty() && !p.starts_with('/'))
    {
        return Err(invalid("value_path", "must_be_a_json_pointer"));
    }
    Ok(path)
}

fn asset_json(asset: &Asset) -> Value {
    json!({
        "id": asset.id.public(),
        "environment_id": asset.environment_id.public(),
        "name": asset.name,
        "description": asset.description,
    })
}

fn point_json(point: &DataPoint) -> Value {
    json!({
        "id": point.id.public(),
        "environment_id": point.environment_id.public(),
        "asset_id": point.asset_id.public(),
        "connection_id": point.connection_id.public(),
        "name": point.name,
        "unit": point.unit,
        "operation": point.operation,
        "input": point.input,
        "value_path": point.value_path,
    })
}

pub async fn list_assets(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = devices::list_assets(&mut tx, tenant.organization, environment).await?;
    Ok(ok(all.iter().map(asset_json).collect::<Vec<_>>()))
}

pub async fn create_asset(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewAsset>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let name = clean_name(&body.name, 100)?;
    let description = lines(body.description.as_deref(), "description", 500)?.unwrap_or_default();
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let id = devices::create_asset(
        &mut tx,
        tenant.organization,
        environment,
        &name,
        &description,
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    let asset = devices::get_asset(&mut tx, tenant.organization, environment, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ok(asset_json(&asset))))
}

pub async fn update_asset(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<AssetChange>,
) -> Result<impl IntoResponse, ApiError> {
    let id = asset_id(&params)?;
    let environment = environment(&tenant)?;
    let name = body
        .name
        .as_deref()
        .map(|n| clean_name(n, 100))
        .transpose()?;
    let description = lines(body.description.as_deref(), "description", 500)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    devices::update_asset(
        &mut tx,
        tenant.organization,
        environment,
        id,
        name.as_deref(),
        description.as_deref(),
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    let asset = devices::get_asset(&mut tx, tenant.organization, environment, id).await?;
    tx.commit().await?;
    Ok(ok(asset_json(&asset)))
}

pub async fn delete_asset(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let id = asset_id(&params)?;
    let environment = environment(&tenant)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    devices::delete_asset(
        &mut tx,
        tenant.organization,
        environment,
        id,
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_points(
    State(state): State<AppState>,
    tenant: Tenant,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let all = devices::list_points(&mut tx, tenant.organization, environment, None).await?;
    Ok(ok(all.iter().map(point_json).collect::<Vec<_>>()))
}

/// The operation must be a read operation of the connector, and the input must fit its schema.
fn check_read(
    state: &AppState,
    connector_id: &str,
    operation: &str,
    input: &Value,
) -> Result<(), ApiError> {
    if holds_nul(input) {
        return Err(invalid("input", "must_not_contain_nul"));
    }
    let connector = connector(state, connector_id)?;
    let manifest = connector.manifest();
    let Some(found) = manifest.operation(operation) else {
        return Err(invalid("operation", "no_such_operation"));
    };
    if found.kind != OperationKind::Read {
        return Err(invalid("operation", "must_be_a_read_operation"));
    }
    if !manifest.input_is_valid(operation, input) {
        return Err(invalid("input", "does_not_match_the_operation"));
    }
    Ok(())
}

pub async fn create_point(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    ApiJson(body): ApiJson<NewPoint>,
) -> Result<impl IntoResponse, ApiError> {
    let environment = environment(&tenant)?;
    let name = clean_name(&body.name, 100)?;
    let unit = text(body.unit.as_deref(), "unit", 20)?.unwrap_or_default();
    let path = value_path(body.value_path.as_deref())?.unwrap_or_default();
    let asset = AssetId::from_public(&body.asset_id)
        .ok_or_else(|| invalid("asset_id", "no_such_thing_in_this_environment"))?;
    let connection = ConnectionId::from_public(&body.connection_id)
        .ok_or_else(|| invalid("connection_id", "no_such_thing_in_this_environment"))?;

    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    // The connection is looked up in this environment, which is also where its connector is
    // found: the read is checked against what that connector offers.
    let found = connections::get(&mut tx, tenant.organization, environment, connection)
        .await
        .map_err(|error| match error {
            connections::ConnectionError::NotFound => {
                invalid("connection_id", "no_such_thing_in_this_environment")
            }
            other => other.into(),
        })?;
    check_read(&state, &found.connector_id, &body.operation, &body.input)?;
    let id = devices::create_point(
        &mut tx,
        tenant.organization,
        NewDataPoint {
            environment,
            asset,
            connection,
            name: &name,
            unit: &unit,
            operation: &body.operation,
            input: &body.input,
            value_path: &path,
        },
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    let point = devices::get_point(&mut tx, tenant.organization, environment, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, ok(point_json(&point))))
}

pub async fn update_point(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
    ApiJson(body): ApiJson<PointUpdate>,
) -> Result<impl IntoResponse, ApiError> {
    let id = point_id(&params)?;
    let environment = environment(&tenant)?;
    let name = body
        .name
        .as_deref()
        .map(|n| clean_name(n, 100))
        .transpose()?;
    let unit = text(body.unit.as_deref(), "unit", 20)?;
    let path = value_path(body.value_path.as_deref())?;
    if body.operation.is_some() != body.input.is_some() {
        return Err(invalid("input", "operation_and_input_change_together"));
    }

    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let current = devices::get_point(&mut tx, tenant.organization, environment, id).await?;
    if let (Some(operation), Some(input)) = (&body.operation, &body.input) {
        let connection = connections::get(
            &mut tx,
            tenant.organization,
            environment,
            current.connection_id,
        )
        .await?;
        check_read(&state, &connection.connector_id, operation, input)?;
    }
    let read = match (&body.operation, &body.input) {
        (Some(operation), Some(input)) => Some((operation.as_str(), input)),
        _ => None,
    };
    // A path chosen for the old operation's output may point at nothing in the new one.
    let path = path.or_else(|| read.map(|_| String::new()));
    devices::update_point(
        &mut tx,
        tenant.organization,
        environment,
        id,
        PointChange {
            name: name.as_deref(),
            unit: unit.as_deref(),
            read,
            value_path: path.as_deref(),
        },
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    let point = devices::get_point(&mut tx, tenant.organization, environment, id).await?;
    tx.commit().await?;
    Ok(ok(point_json(&point)))
}

pub async fn delete_point(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let id = point_id(&params)?;
    let environment = environment(&tenant)?;
    let request_id = current_request_id();
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    devices::delete_point(
        &mut tx,
        tenant.organization,
        environment,
        id,
        Actor {
            user: caller.user.id,
            request_id: Some(&request_id),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Reads a data point now, through its connection. Nothing is written to the device and nothing
/// is stored: a reading that fails is a successful request that says what failed.
pub async fn read_point(
    State(state): State<AppState>,
    caller: Caller,
    tenant: Tenant,
    Path(params): Path<HashMap<String, String>>,
) -> Result<impl IntoResponse, ApiError> {
    let id = point_id(&params)?;
    let environment = environment(&tenant)?;
    let keyring = keyring(&state)?;
    // The point, its connection's settings and credentials are read together; the lock is
    // released before the network call, which works on that consistent copy.
    let mut tx = begin(&state.pool, &tenant.rls).await?;
    let point = devices::get_point(&mut tx, tenant.organization, environment, id).await?;
    let (connection, credentials) = connections::resolve(
        &mut tx,
        keyring,
        tenant.organization,
        environment,
        point.connection_id,
    )
    .await?;
    tx.commit().await?;
    let connector = connector(&state, &connection.connector_id)?;
    let secrets = to_secrets(
        credentials
            .iter()
            .map(|c| (c.name.as_str(), c.value.as_str())),
    );

    // Done in a task of its own: a caller that hangs up drops the handler, and by then the
    // device may have been reached.
    let user = caller.user.id.0;
    let task = async move {
        let started = StdInstant::now();
        let context = TenantContext::from_authenticated(tenant.organization);
        let op = OpCtx::new(context, tokio::time::Instant::now() + TEST_DEADLINE);
        let connect = ConnectCtx {
            tenant: context,
            secrets,
            egress: if state.private_egress {
                Egress::PrivateAllowed
            } else {
                Egress::Public
            },
        };
        let result = match host::connect(connector.as_ref(), &op, connect, connection.config).await
        {
            Err(ConnectFailure::Config(_)) => Err(connector_sdk::ConnectorError::new(
                connector_sdk::ErrorClass::Schema,
                "the connection's settings are not valid any more",
            )),
            Err(ConnectFailure::Connector(error)) => Err(error),
            Ok(session) => {
                let output = host::execute(
                    connector.manifest(),
                    session.as_ref(),
                    &op,
                    &point.operation,
                    point.input.clone(),
                )
                .await;
                // A device that does not take the goodbye does not change the reading.
                let _ = host::close(session.as_ref()).await;
                output
            }
        };
        let outcome = if result.is_ok() {
            Outcome::Allowed
        } else {
            Outcome::Failed
        };
        let class = result.as_ref().err().map(|e| e.class);
        let request_id = current_request_id();
        let mut tx = begin(&state.pool, &tenant.rls).await?;
        audit::record(
            &mut tx,
            &AuditEvent {
                organization_id: tenant.organization,
                actor_type: "user",
                actor_id: Some(user),
                action: "data_point.read",
                resource_type: Some("data_point"),
                resource_id: Some(id.0),
                outcome,
                request_id: Some(&request_id),
                detail: Some(json!({ "error_class": class })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok::<_, ApiError>(reading_json(&point, &result, started))
    };
    let body = tokio::spawn(REQUEST_ID.scope(current_request_id(), task))
        .await
        .map_err(|e| ApiError(AppError::Internal(Box::new(e))))??;
    Ok(ok(body))
}

fn reading_json(
    point: &DataPoint,
    result: &Result<Value, connector_sdk::ConnectorError>,
    started: StdInstant,
) -> Value {
    let latency = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let read_at = OffsetDateTime::now_utc().format(&Rfc3339).ok();
    match result {
        Ok(output) => {
            let value = if point.value_path.is_empty() {
                Some(output)
            } else {
                output.pointer(&point.value_path)
            };
            // The cap holds for the value too: with an empty path it is the whole output.
            let small = output.to_string().len() <= MAX_OUTPUT;
            let value_too_big = value.is_some_and(|v| v.to_string().len() > MAX_OUTPUT);
            let value = value.filter(|_| !value_too_big);
            json!({
                "ok": true,
                "value": value,
                "output": small.then_some(output),
                "output_omitted": !small || value_too_big,
                "latency_ms": latency,
                "read_at": read_at,
            })
        }
        Err(error) => json!({
            "ok": false,
            "error_class": error.class,
            "message": error.message,
            "retryable": error.retryable,
            "status": error.status,
            "latency_ms": latency,
            "read_at": read_at,
        }),
    }
}

#[cfg(test)]
mod tests {
    use shared_kernel::EnvironmentId;

    use super::*;

    fn point(path: &str) -> DataPoint {
        DataPoint {
            id: DataPointId::new(),
            environment_id: EnvironmentId::new(),
            asset_id: AssetId::new(),
            connection_id: ConnectionId::new(),
            name: "p".into(),
            unit: String::new(),
            operation: "get".into(),
            input: json!({}),
            value_path: path.into(),
        }
    }

    fn reading(path: &str, output: Value) -> Value {
        reading_json(&point(path), &Ok(output), StdInstant::now())
    }

    #[test]
    fn a_small_reading_is_sent_whole() {
        let body = reading("/values/0", json!({ "values": [24.5] }));
        assert_eq!(body["value"], 24.5);
        assert_eq!(body["output"], json!({ "values": [24.5] }));
        assert_eq!(body["output_omitted"], false);
    }

    #[test]
    fn a_large_output_is_not_sent_even_as_the_value() {
        let big = "x".repeat(MAX_OUTPUT + 1);
        let body = reading("", json!({ "text": big }));
        assert_eq!(body["value"], Value::Null);
        assert_eq!(body["output"], Value::Null);
        assert_eq!(body["output_omitted"], true);
    }

    #[test]
    fn a_small_value_is_kept_when_only_the_output_is_large() {
        let big = "x".repeat(MAX_OUTPUT + 1);
        let body = reading("/n", json!({ "n": 7, "text": big }));
        assert_eq!(body["value"], 7);
        assert_eq!(body["output"], Value::Null);
        assert_eq!(body["output_omitted"], true);
    }

    #[test]
    fn a_path_that_finds_nothing_is_no_value_and_not_an_omission() {
        let body = reading("/missing", json!({ "n": 1 }));
        assert_eq!(body["value"], Value::Null);
        assert_eq!(body["output_omitted"], false);
    }
}
