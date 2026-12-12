//! The contract between AXTRELIA and a connector (`docs/05-plugin-contracts.md`).
//!
//! A connector is one crate that ships a `manifest.json`, implements [`Connector`] and
//! [`Session`], and passes [`testkit::check`]. Hosts never call a session directly: they go
//! through [`host`], which refuses writes, checks schemas and enforces the deadline.

mod connector;
mod error;
pub mod host;
mod manifest;
pub mod testkit;

pub use async_trait::async_trait;
pub use connector::{ConnectCtx, Connector, Health, OpCtx, Secret, Secrets, Session, WriteAccess};
pub use error::{ConfigError, ConnectorError, ErrorClass, FieldIssue};
pub use manifest::{
    Capability, Category, Egress, Manifest, ManifestError, ManifestSpec, Network, Operation,
    OperationKind, Security, Writes,
};
pub use tokio_util::sync::CancellationToken;
