//! Workflows and their runs.
//!
//! A workflow is a [`Definition`] stored per project. A run is an execution in one environment,
//! driven by the [`Engine`] one node at a time with every step written to the database before
//! the next begins, so a run that is interrupted continues where it stopped. Delivery of a side
//! effect is at least once; the idempotency key of each step is stable across attempts so the
//! receiver can make it once.

/// Column lists, as literals: the query checker refuses SQL built at run time.
macro_rules! execution_columns {
    () => {
        "id, environment_id, workflow_id, status, input, idempotency_key,
         error_class, error_message, started_at, finished_at, version_number"
    };
}
macro_rules! step_columns {
    () => {
        "node_id, status, attempt, input, output, error_class, error_message, started_at,
         finished_at"
    };
}

pub mod definition;
pub mod engine;
pub mod eval;
pub mod event;
mod release;
mod store;

pub use definition::{Definition, Node, Problem};
pub use engine::{Engine, Io, Job, Policy, Runner, StepError};
pub use release::*;
pub use store::*;

#[derive(Debug, thiserror::Error)]
pub enum WorkflowError {
    /// Missing, or hidden by row-level security.
    #[error("not found")]
    NotFound,
    #[error("the name is already used")]
    Conflict,
    /// The definition cannot run.
    #[error("the definition is not valid")]
    Invalid(Vec<Problem>),
    /// A run in production needs a deployed version, and this workflow has none there.
    #[error("the workflow is not deployed to this environment")]
    NotDeployed,
    /// Another worker holds the run now; this one must stop.
    #[error("the run is held by another worker")]
    LostLease,
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for WorkflowError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::NotFound;
        }
        let database = error.as_database_error();
        match database.and_then(|e| e.code()).as_deref() {
            Some("23505") => Self::Conflict,
            // The project, environment or workflow is not there, or is another organization's.
            Some("23503") => Self::NotFound,
            _ => Self::Database(error),
        }
    }
}
