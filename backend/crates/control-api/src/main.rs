use std::process::ExitCode;

use control_api::config::{MigrateConfig, ServeConfig};
use control_api::{AppState, db, router};

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt().with_target(false).init();
    let command = std::env::args().nth(1);
    let result = match command.as_deref() {
        Some("migrate") => migrate().await,
        None | Some("serve") => serve().await,
        Some(other) => Err(format!(
            "unknown command `{other}`; use `serve` or `migrate`"
        )),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            tracing::error!("{message}");
            ExitCode::FAILURE
        }
    }
}

async fn migrate() -> Result<(), String> {
    let cfg = MigrateConfig::from_env().map_err(|p| p.join("; "))?;
    db::migrate(&cfg.migration_database_url)
        .await
        .map_err(|e| format!("migration failed: {e}"))?;
    tracing::info!("migrations applied");
    Ok(())
}

async fn serve() -> Result<(), String> {
    let cfg = ServeConfig::from_env().map_err(|p| p.join("; "))?;
    let pool = db::connect(&cfg.database_url)
        .await
        .map_err(|e| format!("database: {e}"))?;
    let listener = tokio::net::TcpListener::bind(cfg.bind_addr)
        .await
        .map_err(|e| format!("bind: {e}"))?;
    tracing::info!(addr = %cfg.bind_addr, "listening");
    axum::serve(listener, router(AppState { pool }))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|e| format!("server: {e}"))
}
