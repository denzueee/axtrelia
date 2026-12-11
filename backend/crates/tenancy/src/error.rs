use sqlx::error::DatabaseError;

#[derive(Debug, thiserror::Error)]
pub enum TenancyError {
    /// Missing, or hidden by row-level security. The two are deliberately indistinguishable.
    #[error("not found")]
    NotFound,
    #[error("a record with this name already exists")]
    Conflict,
    /// The database refused a write the caller was not entitled to make.
    #[error("operation not permitted")]
    Forbidden,
    #[error("database error")]
    Database(#[source] sqlx::Error),
}

impl From<sqlx::Error> for TenancyError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return TenancyError::NotFound;
        }
        let code = error
            .as_database_error()
            .and_then(|e: &dyn DatabaseError| e.code().map(|c| c.to_string()));
        match code.as_deref() {
            Some("23505") => TenancyError::Conflict,
            // A reference to a row that does not exist, or that belongs to another
            // organization. Only the known reference constraints are translated; anything
            // else is an unexpected database error.
            Some("23503") if is_reference_error(&error) => TenancyError::NotFound,
            // Row-level security policy or privilege violation.
            Some("42501") => TenancyError::Forbidden,
            _ => TenancyError::Database(error),
        }
    }
}

const REFERENCE_CONSTRAINTS: [&str; 4] = [
    "projects_organization_id_workspace_id_fkey",
    "environments_organization_id_project_id_fkey",
    "role_bindings_organization_id_membership_id_fkey",
    "memberships_user_id_fkey",
];

fn is_reference_error(error: &sqlx::Error) -> bool {
    error
        .as_database_error()
        .and_then(|e| e.constraint())
        .is_some_and(|name| REFERENCE_CONSTRAINTS.contains(&name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_not_found_maps_to_not_found() {
        assert!(matches!(
            TenancyError::from(sqlx::Error::RowNotFound),
            TenancyError::NotFound
        ));
    }

    #[test]
    fn other_errors_are_wrapped_without_exposing_details_in_display() {
        let err = TenancyError::from(sqlx::Error::PoolTimedOut);
        assert_eq!(err.to_string(), "database error");
    }
}
