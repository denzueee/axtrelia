//! Outbound network access for addresses that users configure: which IP addresses may be
//! reached, and an HTTP client that enforces it.

mod address;
mod http;

pub use address::{Guard, Reach};
pub use http::{Call, EgressError, GuardedClient, HeaderMap, Method, Reply};
