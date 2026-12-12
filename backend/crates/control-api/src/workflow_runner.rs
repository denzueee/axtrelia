//! What the steps of a run do in the outside world: read a data point, call a connection.
//!
//! Things are found by name inside the environment of the run, so the same workflow works in
//! each environment of its project and never reaches another's connections.

use std::sync::Arc;

use audit::{AuditEvent, Outcome};
use connections::{Connection, Credential};
use connector_sdk::{Category, Connector, ConnectorError, OperationKind};
use notifications::{Attempt, Begun, Kind, Outcome as Delivered};

/// A test message goes out at most once in this many seconds per channel.
pub const TEST_EVERY: i32 = 10;
use secrets::Keyring;
use serde_json::{Value, json};
use shared_infra::db::begin_tenant;
use shared_kernel::{ConnectionId, EnvironmentId, ExecutionId, OrganizationId, TenantContext};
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

fn error_class(error: &ConnectorError) -> String {
    serde_json::to_value(error.class)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "internal".to_string())
}

fn failed(error: ConnectorError) -> StepError {
    let class = error_class(&error);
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

    /// A connection by id, with its credentials opened.
    async fn connection_by_id(
        &self,
        tenant: TenantContext,
        environment: EnvironmentId,
        id: ConnectionId,
    ) -> Result<(Connection, Vec<Credential>), StepError> {
        let keyring = self
            .keyring
            .as_deref()
            .ok_or_else(|| refuse("unavailable", "no key file is configured"))?;
        let mut tx = begin_tenant(&self.pool, &tenant).await.map_err(database)?;
        let resolved =
            connections::resolve(&mut tx, keyring, tenant.organization_id(), environment, id)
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
        self.record_call(
            &job,
            connection.id,
            operation,
            result.as_ref().err().map(error_class).as_deref(),
        )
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
        error: Option<&str>,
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
                    "error_class": error,
                })),
            },
        )
        .await;
        if recorded.is_err() || tx.commit().await.is_err() {
            tracing::warn!(execution = %job.execution.public(), node = job.node, "a call a run made could not be audited");
        }
    }
}

/// The channel a message goes through.
#[derive(Clone, Copy)]
pub enum Channel<'a> {
    /// By name, as a workflow says it.
    Named(&'a str),
    Id(ConnectionId),
}

/// One send of one message.
pub struct Message<'a> {
    pub organization: OrganizationId,
    pub environment: EnvironmentId,
    pub execution: Option<ExecutionId>,
    pub node: Option<&'a str>,
    pub kind: Kind,
    pub channel: Channel<'a>,
    pub text: &'a str,
    /// Stable across the attempts of this send.
    pub key: &'a str,
    pub attempt: i32,
}

pub struct Sent {
    pub connection: ConnectionId,
    pub message_id: String,
}

impl ApiRunner {
    /// Sends a message through a channel: a connection of a messaging provider. The delivery is
    /// recorded as accepted before the provider is asked, and as sent or failed after.
    pub async fn send_message(
        &self,
        m: Message<'_>,
    ) -> Result<Sent, (Option<ConnectionId>, StepError)> {
        let tenant = TenantContext::from_authenticated(m.organization);
        let (connection, credentials) = match m.channel {
            Channel::Named(name) => self.connection(tenant, m.environment, name).await,
            Channel::Id(id) => self.connection_by_id(tenant, m.environment, id).await,
        }
        .map_err(|e| (None, e))?;
        let id = connection.id;
        let fail = |e: StepError| (Some(id), e);
        let connector = self.connector(&connection.connector_id).map_err(fail)?;
        if connector.manifest().spec().category != Category::Messaging {
            return Err(fail(refuse(
                "not_a_channel",
                format!("{} is not a notification channel", connection.name),
            )));
        }

        let organization = m.organization;
        let mut tx = begin_tenant(&self.pool, &tenant)
            .await
            .map_err(|e| fail(database(e)))?;
        if m.kind == Kind::Test {
            // The check and the row of this test are decided together, or two tests that arrive
            // at once would both pass the check.
            notifications::lock_tests(&mut tx, id)
                .await
                .map_err(|e| fail(database(e)))?;
            let recent =
                notifications::tested_within(&mut tx, organization, m.environment, id, TEST_EVERY)
                    .await
                    .map_err(|e| fail(database(e)))?;
            if recent {
                return Err(fail(refuse(
                    "too_soon",
                    "this channel was tried a moment ago",
                )));
            }
        }
        let begun = notifications::begin(
            &mut tx,
            organization,
            &Attempt {
                environment: m.environment,
                connection: id,
                execution: m.execution,
                node: m.node,
                kind: m.kind,
                text: m.text,
                key: m.key,
                attempt: m.attempt,
            },
        )
        .await
        .map_err(|e| fail(database(e)))?;
        tx.commit().await.map_err(|e| fail(database(e)))?;
        if let Begun::AlreadySent { message_id } = begun {
            // A step that is run again after the message went out, such as after a crash
            // before the engine noted it, must not post the message a second time.
            return Ok(Sent {
                connection: id,
                message_id,
            });
        }

        let result = operate(Operation {
            connector,
            organization,
            private_egress: self.private_egress,
            secrets: crate::v1::connections::to_secrets(
                credentials
                    .iter()
                    .map(|c| (c.name.as_str(), c.value.as_str())),
            ),
            config: connection.config.clone(),
            // Sending is what a channel is for: it needs no separate permission to write.
            writes: true,
            name: "send_message".to_string(),
            input: json!({ "text": m.text, "idempotency_key": m.key }),
        })
        .await;

        let message_id = result.as_ref().ok().and_then(|o| match &o["message_id"] {
            // Discord names a message with text, Telegram with a number.
            Value::String(id) => Some(id.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        });
        let recorded = async {
            let mut tx = begin_tenant(&self.pool, &tenant).await?;
            let outcome = match (&result, &message_id) {
                (Ok(_), Some(message_id)) => Delivered::Sent { message_id },
                (Ok(_), None) => Delivered::Failed {
                    class: "protocol",
                    message: "the provider did not name the message",
                },
                (Err(e), _) => Delivered::Failed {
                    class: &error_class(e),
                    message: e.message,
                },
            };
            notifications::finish(&mut tx, organization, m.environment, m.key, outcome).await?;
            tx.commit().await?;
            Ok::<(), Box<dyn std::error::Error + Send + Sync>>(())
        };
        if recorded.await.is_err() {
            tracing::warn!(
                key = m.key,
                "the outcome of a message could not be recorded"
            );
        }
        match (result, message_id) {
            (Ok(_), Some(message_id)) => Ok(Sent {
                connection: id,
                message_id,
            }),
            (Ok(_), None) => Err(fail(refuse(
                "protocol",
                "the provider did not name the message",
            ))),
            (Err(error), _) => Err(fail(failed(error))),
        }
    }

    async fn notify(&self, job: Job<'_>, channel: &str, text: &str) -> Result<Value, StepError> {
        let sent = self
            .send_message(Message {
                organization: job.organization,
                environment: job.environment,
                execution: Some(job.execution),
                node: Some(job.node),
                kind: Kind::Workflow,
                channel: Channel::Named(channel),
                text,
                key: job.idempotency_key,
                attempt: job.attempt,
            })
            .await;
        match sent {
            Ok(sent) => {
                self.record_call(&job, sent.connection, "send_message", None)
                    .await;
                Ok(json!({ "message_id": sent.message_id, "channel": channel }))
            }
            Err((connection, error)) => {
                if let Some(connection) = connection {
                    self.record_call(&job, connection, "send_message", Some(&error.class))
                        .await;
                }
                Err(error)
            }
        }
    }
}

impl Runner for ApiRunner {
    async fn run(&self, job: Job<'_>) -> Result<Value, StepError> {
        match job.io {
            Io::Notify { channel, text } => self.notify(job, channel, text).await,
            Io::ReadPoint { asset, data_point } => self.read(job, asset, data_point).await,
            Io::Call {
                connection,
                operation,
                input,
            } => self.call(job, connection, operation, input).await,
        }
    }
}
