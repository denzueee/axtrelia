//! Outbound network access for addresses that users configure: which IP addresses may be
//! reached, an HTTP client that enforces it, and a TCP dialler for other protocols.

mod address;
mod http;
mod tcp;

pub use address::{Guard, Reach};
pub use http::{Call, EgressError, GuardedClient, HeaderMap, Method, Reply};
pub use tcp::connect_tcp;
