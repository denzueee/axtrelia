//! The traits an adapter implements.

use std::collections::BTreeMap;
use std::fmt;

use async_trait::async_trait;
use serde_json::{Map, Value};
use shared_kernel::TenantContext;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use crate::error::{ConfigError, ConnectorError};
use crate::manifest::{Egress, Manifest};

/// A credential value. It never prints and is never serialised.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl Secret {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// The credentials of one connection, resolved by the host just before use.
#[derive(Debug, Clone, Default)]
pub struct Secrets(BTreeMap<String, Secret>);

impl Secrets {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.0.insert(name.into(), Secret::new(value));
        self
    }

    pub fn get(&self, name: &str) -> Option<&Secret> {
        self.0.get(name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Secret)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    /// The object `auth_schema` describes.
    pub fn to_value(&self) -> Value {
        Value::Object(
            self.iter()
                .map(|(k, v)| (k.to_string(), Value::from(v.expose())))
                .collect::<Map<_, _>>(),
        )
    }
}

/// What a connector gets to open a session.
#[derive(Debug, Clone)]
pub struct ConnectCtx {
    pub tenant: TenantContext,
    pub secrets: Secrets,
    /// Where this connection may reach, already reduced by the organization's policy.
    pub egress: Egress,
}

/// Whether the connection was explicitly opened for changes to the system it talks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WriteAccess {
    #[default]
    Denied,
    /// The connection's policy allows it. Devices stay read-only even then.
    Allowed,
}

/// What every call carries.
#[derive(Debug, Clone)]
pub struct OpCtx {
    pub tenant: TenantContext,
    pub cancel: CancellationToken,
    pub deadline: Instant,
    pub writes: WriteAccess,
}

impl OpCtx {
    pub fn new(tenant: TenantContext, deadline: Instant) -> Self {
        Self {
            tenant,
            cancel: CancellationToken::new(),
            deadline,
            writes: WriteAccess::Denied,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Healthy,
    Unhealthy(ConnectorError),
}

#[async_trait]
pub trait Connector: Send + Sync {
    fn manifest(&self) -> &Manifest;

    /// The schema check, which an adapter extends with rules a schema cannot express.
    fn validate(&self, config: &Value, secrets: &Secrets) -> Result<(), ConfigError> {
        self.manifest()
            .validate_settings(config, &secrets.to_value())
    }

    /// Opens a session. `config` has passed [`Connector::validate`].
    async fn connect(
        &self,
        ctx: ConnectCtx,
        config: Value,
    ) -> Result<Box<dyn Session>, ConnectorError>;
}

#[async_trait]
pub trait Session: Send + Sync {
    async fn health(&self, ctx: &OpCtx) -> Health;

    /// Runs one operation of the manifest. An unknown one is `UnsupportedOperation`.
    async fn execute(&self, ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError>;

    async fn close(&self) {}
}
