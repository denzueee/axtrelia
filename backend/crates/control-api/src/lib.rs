//! Control plane HTTP API. Handlers stay thin; domain logic lives in module crates.

pub mod config;
pub mod db;
pub mod error;
pub mod http;

pub use http::{AppState, router};
