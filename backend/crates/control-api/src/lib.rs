//! Control plane HTTP API. Handlers stay thin; domain logic lives in module crates.

pub mod config;
/// Re-exported so existing call sites keep working; new code may use `shared_infra::db` directly.
pub use shared_infra::db;
pub mod access;
pub mod caller;
pub mod error;
pub mod http;
pub mod input;
pub mod registry;
pub mod runtime;
pub mod runtime_api;
pub mod v1;
pub mod workflow_runner;

pub use http::{AppState, router};
