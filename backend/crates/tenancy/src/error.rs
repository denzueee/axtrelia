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
            // Foreign key to a row that does not exist (or is another organization's).
            Some("23503") => TenancyError::NotFound,
            // Row-level security policy or privilege violation.
            Some("42501") => TenancyError::Forbidden,
            _ => TenancyError::Database(error),
        }
    }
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
