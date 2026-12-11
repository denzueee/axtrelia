//! Tenancy persistence: users, memberships, organizations, the resource hierarchy and the
//! entitlements that feed authorization decisions.
//!
//! Every function takes the connection of a transaction that already carries the right
//! row-level-security context (see `shared_infra::db::begin`). Nothing here trusts a caller
//! supplied organization: rows outside the context are invisible to the database.

pub mod entitlements;
pub mod error;
pub mod hierarchy;
pub mod memberships;
pub mod organizations;
pub mod resources;
pub mod users;

pub use error::TenancyError;
