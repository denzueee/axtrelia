use std::time::Duration;

use shared_kernel::TenantContext;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres, Transaction, migrate::Migrator};

/// Migrations are applied by the `migrate` subcommand with an owner role, never on app start.
pub static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

pub async fn connect(database_url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(10)
        .acquire_timeout(Duration::from_secs(3))
        .connect(database_url)
        .await
}

pub async fn migrate(migration_database_url: &str) -> Result<(), sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(migration_database_url)
        .await?;
    MIGRATOR.run(&pool).await?;
    pool.close().await;
    Ok(())
}

/// Starts a transaction whose rows are limited to one organization by row-level security.
/// The setting is transaction-local, so it cannot leak to the next user of a pooled connection.
pub async fn begin_tenant(
    pool: &PgPool,
    ctx: &TenantContext,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT set_config('app.organization_id', $1, true)")
        .bind(ctx.organization_id().to_string())
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Refuses a database role that would bypass row-level security. Superusers and roles with
/// BYPASSRLS ignore every policy, so serving as one would silently disable tenant isolation.
pub async fn ensure_restricted_role(pool: &PgPool) -> Result<(), String> {
    let (superuser, bypass): (bool, bool) =
        sqlx::query_as("SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = current_user")
            .fetch_one(pool)
            .await
            .map_err(|e| format!("could not inspect the database role: {e}"))?;
    if superuser || bypass {
        return Err(
            "the application database role can bypass row-level security \
                    (superuser or BYPASSRLS); connect as a member of axtrelia_app"
                .to_string(),
        );
    }
    Ok(())
}
