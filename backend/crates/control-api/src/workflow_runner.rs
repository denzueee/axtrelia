//! What the steps of a run do in the outside world: read a data point, call a connection.
//!
//! Things are found by name inside the environment of the run, so the same workflow works in
//! each environment of its project and never reaches another's connections.

use std::sync::Arc;

use audit::{AuditEvent, Outcome};
use connections::{Connection, Credential};
use connector_sdk::{Connector, ConnectorError, OperationKind};
use secrets::Keyring;
use serde_json::{Value, json};
use shared_infra::db::begin_tenant;
use shared_kernel::{ConnectionId, EnvironmentId, OrganizationId, TenantContext};
use sqlx::PgPool;
use time::OffsetDateTime;
use workflows::event::{Event, Reading};
use workflows::{Io, Job, Runner, StepError};

use crate::runtime::{Operation, operate};

#[derive(Clone)]
pub struct ApiRunner {
    pub pool: PgPool,
    pub connectors: Arc<[Arc<dyn Connector>]>,
    pub keyring: Option<Arc<Keyring>>,
    pub private_egress: bool,
}

/// A step that will not succeed however often it is tried.
fn refuse(class: &str, message: impl Into<String>) -> StepError {
    StepError {
        class: class.to_string(),
        message: message.into(),
        retryable: false,
    }
}

fn database(_: impl std::fmt::Debug) -> StepError {
    StepError {
        class: "internal".to_string(),
        message: "the database did not answer".to_string(),
        retryable: true,
    }
}

/// What a failed look-up of a connection means for the step: a connection that is gone or a
/// credential that cannot be opened will not come right by trying again.
fn unresolved(error: connections::ConnectionError) -> StepError {
    match error {
        connections::ConnectionError::NotFound => {
            refuse("not_found", "the connection no longer exists")
        }
        connections::ConnectionError::Unreadable => {
            refuse("unavailable", "a stored credential cannot be opened")
        }
        other => database(other),
    }
}

fn failed(error: ConnectorError) -> StepError {
    let class = serde_json::to_value(error.class)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "internal".to_string());
    StepError {
        class,
        message: error.message.to_string(),
        retryable: error.retryable,
    }
}

impl ApiRunner {
    fn connector(&self, id: &str) -> Result<Arc<dyn Connector>, StepError> {
        self.connectors
            .iter()
            .find(|c| c.manifest().id() == id)
            .cloned()
            .ok_or_else(|| refuse("unsupported_operation", "the connector is not installed"))
    }

    /// The connection of this name in the environment, with its credentials opened.
    async fn connection(
        &self,
        tenant: TenantContext,
        environment: EnvironmentId,
        name: &str,
    ) -> Result<(Connection, Vec<Credential>), StepError> {
        let keyring = self
            .keyring
            .as_deref()
            .ok_or_else(|| refuse("unavailable", "no key file is configured"))?;
        let organization = tenant.organization_id();
        let mut tx = begin_tenant(&self.pool, &tenant).await.map_err(database)?;
        let all = connections::list(&mut tx, organization, environment)
            .await
            .map_err(database)?;
        let Some(found) = all.into_iter().find(|c| c.name == name) else {
            return Err(refuse(
                "not_found",
                format!("no connection named {name} in this environment"),
            ));
        };
        let resolved = connections::resolve(&mut tx, keyring, organization, environment, found.id)
            .await
            .map_err(unresolved)?;
        tx.commit().await.map_err(database)?;
        Ok(resolved)
    }

    async fn read(&self, job: Job<'_>, asset: &str, name: &str) -> Result<Value, StepError> {
        let tenant = TenantContext::from_authenticated(job.organization);
        let mut tx = begin_tenant(&self.pool, &tenant).await.map_err(database)?;
        let assets = devices::list_assets(&mut tx, job.organization, job.environment)
            .await
            .map_err(database)?;
        let Some(found) = assets.into_iter().find(|a| a.name == asset) else {
            return Err(refuse(
                "not_found",
                format!("no asset named {asset} in this environment"),
            ));
        };
        let points =
            devices::list_points(&mut tx, job.organization, job.environment, Some(found.id))
                .await
                .map_err(database)?;
        let Some(point) = points.into_iter().find(|p| p.name == name) else {
            return Err(refuse(
                "not_found",
                format!("no data point named {name} on {asset}"),
            ));
        };
        tx.commit().await.map_err(database)?;

        let (connection, credentials) = {
            // The connection a data point reads through is found by id: its name is not part
            // of the workflow.
            let keyring = self
                .keyring
                .as_deref()
                .ok_or_else(|| refuse("unavailable", "no key file is configured"))?;
            let mut tx = begin_tenant(&self.pool, &tenant).await.map_err(database)?;
            let resolved = connections::resolve(
                &mut tx,
                keyring,
                job.organization,
                job.environment,
                point.connection_id,
            )
            .await
            .map_err(unresolved)?;
            tx.commit().await.map_err(database)?;
            resolved
        };
        let connector = self.connector(&connection.connector_id)?;
        let output = operate(Operation {
            connector,
            organization: job.organization,
            private_egress: self.private_egress,
            secrets: crate::v1::connections::to_secrets(
                credentials
                    .iter()
                    .map(|c| (c.name.as_str(), c.value.as_str())),
            ),
            config: connection.config.clone(),
            writes: false,
            name: point.operation.clone(),
            input: point.input.clone(),
        })
        .await
        .map_err(failed)?;

        let value = if point.value_path.is_empty() {
            Some(&output)
        } else {
            output.pointer(&point.value_path)
        }
        .cloned()
        .unwrap_or(Value::Null);
        let event = Event::telemetry(Reading {
            organization: job.organization,
            connection: connection.id,
            asset: found.id,
            data_point: point.id,
            value: value.clone(),
            unit: &point.unit,
            native: json!({
                "protocol": connection.connector_id,
                "operation": point.operation,
                "input": point.input,
            }),
            occurred_at: OffsetDateTime::now_utc(),
            idempotency_key: job.idempotency_key,
        });
        Ok(json!({ "value": value, "unit": point.unit, "event": event.to_value() }))
    }

    async fn call(
        &self,
        job: Job<'_>,
        name: &str,
        operation: &str,
        input: &Value,
    ) -> Result<Value, StepError> {
        let tenant = TenantContext::from_authenticated(job.organization);
        let (connection, credentials) = self.connection(tenant, job.environment, name).await?;
        let connector = self.connector(&connection.connector_id)?;
        let Some(declared) = connector.manifest().operation(operation) else {
            return Err(refuse(
                "unsupported_operation",
                format!("{name} has no operation {operation}"),
            ));
        };
        let mut input = input.clone();
        // The key lets the target recognise a call that is made again after a crash or retry.
        let takes_key = declared
            .input_schema
            .pointer("/properties/idempotency_key")
            .is_some();
        if declared.kind == OperationKind::Write
            && takes_key
            && let Some(map) = input.as_object_mut()
        {
            map.insert("idempotency_key".into(), json!(job.idempotency_key));
        }
        let result = operate(Operation {
            connector,
            organization: job.organization,
            private_egress: self.private_egress,
            secrets: crate::v1::connections::to_secrets(
                credentials
                    .iter()
                    .map(|c| (c.name.as_str(), c.value.as_str())),
            ),
            config: connection.config.clone(),
            writes: connection.writes,
            name: operation.to_string(),
            input,
        })
        .await;
        self.record_call(&job, connection.id, operation, result.as_ref().err())
            .await;
        result.map_err(failed)
    }

    /// Every call a run makes is audited, whether it worked or not. A failure to record it
    /// does not undo the call, which has been made.
    async fn record_call(
        &self,
        job: &Job<'_>,
        connection: ConnectionId,
        operation: &str,
        error: Option<&ConnectorError>,
    ) {
        let tenant = TenantContext::from_authenticated(job.organization);
        let Ok(mut tx) = begin_tenant(&self.pool, &tenant).await else {
            tracing::warn!(execution = %job.execution.public(), node = job.node, "a call a run made could not be audited");
            return;
        };
        let recorded = audit::record(
            &mut tx,
            &AuditEvent {
                organization_id: OrganizationId(job.organization.0),
                actor_type: "system",
                actor_id: None,
                action: "connection.call",
                resource_type: Some("connection"),
                resource_id: Some(connection.0),
                outcome: if error.is_some() {
                    Outcome::Failed
                } else {
                    Outcome::Allowed
                },
                request_id: None,
                detail: Some(json!({
                    "execution_id": job.execution.public(),
                    "node": job.node,
                    "operation": operation,
                    "attempt": job.attempt,
                    "error_class": error.map(|e| e.class),
                })),
            },
        )
        .await;
        if recorded.is_err() || tx.commit().await.is_err() {
            tracing::warn!(execution = %job.execution.public(), node = job.node, "a call a run made could not be audited");
        }
    }
}

impl Runner for ApiRunner {
    async fn run(&self, job: Job<'_>) -> Result<Value, StepError> {
        match job.io {
            Io::ReadPoint { asset, data_point } => self.read(job, asset, data_point).await,
            Io::Call {
                connection,
                operation,
                input,
            } => self.call(job, connection, operation, input).await,
        }
    }
}
