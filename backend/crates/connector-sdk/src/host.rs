//! What a host does around every adapter call, so adapters cannot forget it.
//!
//! Writes are refused here: they stay disabled until policy, permission and approval exist.

use std::future::Future;

use serde_json::Value;

use crate::connector::{ConnectCtx, Connector, Health, OpCtx, Session};
use crate::error::{ConfigError, ConnectorError, ErrorClass};
use crate::manifest::{Manifest, OperationKind};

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
    tokio::select! {
        biased;
        () = ctx.cancel.cancelled() => Err(cancelled()),
        result = tokio::time::timeout_at(ctx.deadline, work) => result.map_err(|_| {
            ConnectorError::new(ErrorClass::Timeout, "the target did not answer in time")
        }),
    }
}

fn cancelled() -> ConnectorError {
    ConnectorError::new(ErrorClass::Timeout, "the call was cancelled").retryable(false)
}

/// Validates the settings, then opens a session before the deadline.
pub async fn connect(
    connector: &dyn Connector,
    op: &OpCtx,
    ctx: ConnectCtx,
    config: Value,
) -> Result<Box<dyn Session>, ConnectFailure> {
    connector.validate(&config, &ctx.secrets)?;
    Ok(within(op, connector.connect(ctx, config)).await??)
}

pub async fn health(session: &dyn Session, ctx: &OpCtx) -> Health {
    match within(ctx, session.health(ctx)).await {
        Ok(health) => health,
        Err(error) => Health::Unhealthy(error),
    }
}

/// Runs a read operation: declared in the manifest, input and output matching their schemas,
/// finished before the deadline.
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
        return Err(ConnectorError::new(
            ErrorClass::Authorization,
            "writes are disabled",
        ));
    }
    if !manifest.input_is_valid(op, &input) {
        return Err(ConnectorError::new(
            ErrorClass::Schema,
            "the input does not match the operation",
        ));
    }
    let output = within(ctx, session.execute(ctx, op, input)).await??;
    if !manifest.output_is_valid(op, &output) {
        return Err(ConnectorError::new(
            ErrorClass::Schema,
            "the connector returned an unexpected shape",
        ));
    }
    Ok(output)
}

/// Releases the session, giving up at the deadline.
pub async fn close(session: &dyn Session, ctx: &OpCtx) -> Result<(), ConnectorError> {
    within(ctx, session.close()).await
}
