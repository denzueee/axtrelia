use std::time::Duration;

use shared_kernel::TenantContext;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres, Transaction, migrate::Migrator};
use uuid::Uuid;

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

/// What the database is told about the caller for the length of one transaction.
/// Every field is set by the server after verification, never copied from a request.
#[derive(Debug, Clone, Default)]
pub struct RlsContext {
    /// Verified OIDC subject.
    pub subject: Option<String>,
    /// User row resolved from the subject.
    pub user_id: Option<Uuid>,
    /// Organization the caller works in, after a membership in it was proven.
    pub organization: Option<TenantContext>,
}

impl RlsContext {
    pub fn subject(subject: impl Into<String>) -> Self {
        Self {
            subject: Some(subject.into()),
            ..Self::default()
        }
    }

    pub fn tenant(ctx: TenantContext) -> Self {
        Self {
            organization: Some(ctx),
            ..Self::default()
        }
    }

    pub fn member(user_id: Uuid, ctx: TenantContext) -> Self {
        Self {
            user_id: Some(user_id),
            organization: Some(ctx),
            ..Self::default()
        }
    }
}

/// Starts a transaction whose visible rows are limited by row-level security to what `ctx`
/// allows. The settings are transaction-local, so they cannot leak to the next user of a
/// pooled connection.
pub async fn begin(
    pool: &PgPool,
    ctx: &RlsContext,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    let mut tx = pool.begin().await?;
    let settings: [(&str, Option<String>); 3] = [
        ("app.subject", ctx.subject.clone()),
        ("app.user_id", ctx.user_id.map(|u| u.to_string())),
        (
            "app.organization_id",
            ctx.organization.map(|c| c.organization_id().to_string()),
        ),
    ];
    for (name, value) in settings {
        if let Some(value) = value {
            sqlx::query("SELECT set_config($1, $2, true)")
                .bind(name)
                .bind(value)
                .execute(&mut *tx)
                .await?;
        }
    }
    Ok(tx)
}

/// Shortcut for a transaction scoped to one organization only.
pub async fn begin_tenant(
    pool: &PgPool,
    ctx: &TenantContext,
) -> Result<Transaction<'static, Postgres>, sqlx::Error> {
    begin(pool, &RlsContext::tenant(*ctx)).await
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
