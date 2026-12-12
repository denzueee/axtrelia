use std::process::ExitCode;
use std::sync::Arc;

use control_api::config::{MigrateConfig, ServeConfig};
use control_api::{AppState, db, registry, router};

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
    db::ensure_restricted_role(&pool).await?;
    let jwks = std::fs::read_to_string(&cfg.auth_jwks_file)
        .map_err(|e| format!("AUTH_JWKS_FILE could not be read: {}", e.kind()))?;
    let authenticator =
        auth::JwtAuthenticator::from_jwks(&cfg.auth_issuer, &cfg.auth_audience, &jwks)
            .map_err(|e| format!("AUTH_JWKS_FILE: {e}"))?;
    tracing::info!(
        keys = authenticator.key_count(),
        "token verification keys loaded"
    );
    let connectors = registry::connectors().map_err(|e| format!("connector registry: {e}"))?;
    let listener = tokio::net::TcpListener::bind(cfg.bind_addr)
        .await
        .map_err(|e| format!("bind: {e}"))?;
    tracing::info!(addr = %cfg.bind_addr, "listening");
    let state = AppState::new(pool, Arc::new(authenticator)).with_connectors(connectors);
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| format!("server: {e}"))
}

/// Resolves on Ctrl-C or, on Unix, on SIGTERM (what containers and orchestrators send).
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
