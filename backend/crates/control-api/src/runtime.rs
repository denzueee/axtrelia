//! Doing what a data point or a workflow asks of a connection: open it, run one operation,
//! close it. Used by a reading on demand and by the steps of a run.

use std::sync::Arc;
use std::time::Duration;

use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, OpCtx, Secrets, WriteAccess,
};
use serde_json::Value;
use shared_kernel::{OrganizationId, TenantContext};

/// How long one operation may take, connecting included. Shorter than a run's lease.
pub const DEADLINE: Duration = Duration::from_secs(15);

pub struct Operation {
    pub connector: Arc<dyn Connector>,
    pub organization: OrganizationId,
    pub private_egress: bool,
    pub secrets: Secrets,
    pub config: Value,
    /// Whether the connection allows writes. Devices stay read-only whatever it says.
    pub writes: bool,
    pub name: String,
    pub input: Value,
}

/// Opens the connection, runs the operation and closes it again.
pub async fn operate(operation: Operation) -> Result<Value, ConnectorError> {
    let context = TenantContext::from_authenticated(operation.organization);
    let mut op = OpCtx::new(context, tokio::time::Instant::now() + DEADLINE);
    if operation.writes {
        op.writes = WriteAccess::Allowed;
    }
    let connect = ConnectCtx {
        tenant: context,
        secrets: operation.secrets,
        egress: if operation.private_egress {
            Egress::PrivateAllowed
        } else {
            Egress::Public
        },
    };
    let connector = operation.connector;
    let session = match host::connect(connector.as_ref(), &op, connect, operation.config).await {
        Ok(session) => session,
        Err(ConnectFailure::Config(_)) => {
            return Err(ConnectorError::new(
                ErrorClass::Schema,
                "the connection's settings are not valid any more",
            ));
        }
        Err(ConnectFailure::Connector(error)) => return Err(error),
    };
    let output = host::execute(
        connector.manifest(),
        session.as_ref(),
        &op,
        &operation.name,
        operation.input,
    )
    .await;
    // A target that does not take the goodbye does not change what was read or done.
    let _ = host::close(session.as_ref()).await;
    output
}
