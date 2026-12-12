//! What a host does around every adapter call, so adapters cannot forget it.
//!
//! Writes are decided here. Writes to devices are always refused: they stay disabled until
//! policy, permission and approval exist. Other writes need a connection opened for them.

use std::future::Future;
use std::time::Duration;

use serde_json::Value;
use tokio::time::Instant;

use crate::connector::{ConnectCtx, Connector, Health, OpCtx, Session, WriteAccess};
use crate::error::{ConfigError, ConnectorError, ErrorClass};
use crate::manifest::{Category, Egress, Manifest, OperationKind};

/// How long a session gets to close.
const CLOSE_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConnectFailure {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Connector(#[from] ConnectorError),
}

async fn within<T>(ctx: &OpCtx, work: impl Future<Output = T>) -> Result<T, ConnectorError> {
    if ctx.cancel.is_cancelled() {
        return Err(cancelled());
    }
    // `timeout_at` polls the work once before it looks at the clock.
    if Instant::now() >= ctx.deadline {
        return Err(expired());
    }
    tokio::select! {
        biased;
        () = ctx.cancel.cancelled() => Err(cancelled()),
        result = tokio::time::timeout_at(ctx.deadline, work) => result.map_err(|_| expired()),
    }
}

fn expired() -> ConnectorError {
    ConnectorError::new(ErrorClass::Timeout, "the target did not answer in time")
}

fn cancelled() -> ConnectorError {
    ConnectorError::new(ErrorClass::Timeout, "the call was cancelled").retryable(false)
}

/// Validates the settings, then opens a session before the deadline. A connector whose
/// manifest asks for public egress only never gets more, whatever the caller passes.
pub async fn connect(
    connector: &dyn Connector,
    op: &OpCtx,
    mut ctx: ConnectCtx,
    config: Value,
) -> Result<Box<dyn Session>, ConnectFailure> {
    if connector.manifest().spec().network.egress == Egress::Public {
        ctx.egress = Egress::Public;
    }
    connector.validate(&config, &ctx.secrets)?;
    Ok(within(op, connector.connect(ctx, config)).await??)
}

pub async fn health(session: &dyn Session, ctx: &OpCtx) -> Health {
    match within(ctx, session.health(ctx)).await {
        Ok(health) => health,
        Err(error) => Health::Unhealthy(error),
    }
}

/// Runs an operation: declared in the manifest, allowed by the write rules, input and output
/// matching their schemas, finished before the deadline.
pub async fn execute(
    manifest: &Manifest,
    session: &dyn Session,
    ctx: &OpCtx,
    op: &str,
    input: Value,
) -> Result<Value, ConnectorError> {
    let Some(operation) = manifest.operation(op) else {
        return Err(ConnectorError::new(
            ErrorClass::UnsupportedOperation,
            "the connector has no such operation",
        ));
    };
    if operation.kind == OperationKind::Write {
        if manifest.spec().category == Category::Industrial {
            return Err(ConnectorError::new(
                ErrorClass::Authorization,
                "writes to devices are disabled",
            ));
        }
        if ctx.writes != WriteAccess::Allowed {
            return Err(ConnectorError::new(
                ErrorClass::Authorization,
                "the connection does not allow writes",
            ));
        }
    }
    if !manifest.input_is_valid(op, &input) {
        return Err(ConnectorError::new(
            ErrorClass::Schema,
            "the input does not match the operation",
        ));
    }
    // A write that is cut off may still have happened, so repeating it is only safe when the
    // target can recognise it. A call that never started is safe either way.
    let repeatable = operation.kind == OperationKind::Read
        || input.get("idempotency_key").is_some_and(Value::is_string)
        || ctx.cancel.is_cancelled()
        || Instant::now() >= ctx.deadline;
    let output = within(ctx, session.execute(ctx, op, input))
        .await
        .map_err(|cut| {
            let retryable = cut.retryable && repeatable;
            cut.retryable(retryable)
        })??;
    if !manifest.output_is_valid(op, &output) {
        return Err(ConnectorError::new(
            ErrorClass::Schema,
            "the connector returned an unexpected shape",
        ));
    }
    Ok(output)
}

/// Releases the session. It takes no `OpCtx` on purpose: a session must be closed also after
/// its call was cancelled or ran out of time.
pub async fn close(session: &dyn Session) -> Result<(), ConnectorError> {
    tokio::time::timeout(CLOSE_GRACE, session.close())
        .await
        .map_err(|_| ConnectorError::new(ErrorClass::Timeout, "the session did not close"))
}
