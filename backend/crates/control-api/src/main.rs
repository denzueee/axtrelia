use std::process::ExitCode;
use std::sync::Arc;

use control_api::config::{MigrateConfig, ServeConfig};
use control_api::{AppState, db, registry, router};

#[tokio::main]
async fn main() -> ExitCode {
    let command = std::env::args().nth(1);
    // Before logging is set up: logs go to standard output, which here is often appended to the
    // key file.
    if command.as_deref() == Some("keygen") {
        return keygen();
    }
    if command.as_deref() == Some("signing-key") {
        return signing_key();
    }
    tracing_subscriber::fmt().with_target(false).init();
    let result = match command.as_deref() {
        Some("migrate") => migrate().await,
        None | Some("serve") => serve().await,
        Some(other) => Err(format!(
            "unknown command `{other}`; use `serve`, `migrate`, `keygen <id>` or `signing-key`"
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

/// Prints one new line for the key file. Only the key goes to standard output.
fn keygen() -> ExitCode {
    let line = std::env::args()
        .nth(2)
        .ok_or_else(|| "usage: control-api keygen <id>, for example keygen 2026-12".to_string())
        .and_then(|id| secrets::Keyring::generate_line(&id).map_err(|e| e.to_string()));
    match line {
        Ok(line) => {
            println!("{}", line.as_str());
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// Prints a new key for signing bundles, as one line for the key file. Only the key goes to
/// standard output.
fn signing_key() -> ExitCode {
    match edge_protocol::generate_key() {
        Ok(key) => {
            println!("{}", edge_protocol::encode_key(&key.to_bytes()));
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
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
    let keys = zeroize::Zeroizing::new(
        std::fs::read_to_string(&cfg.secret_key_file)
            .map_err(|e| format!("SECRET_KEY_FILE could not be read: {}", e.kind()))?,
    );
    let keyring = secrets::Keyring::parse(&keys).map_err(|e| format!("SECRET_KEY_FILE: {e}"))?;
    let signing_key = match &cfg.signing_key_file {
        Some(path) => {
            let text = zeroize::Zeroizing::new(
                std::fs::read_to_string(path)
                    .map_err(|e| format!("SIGNING_KEY_FILE could not be read: {}", e.kind()))?,
            );
            Some(
                edge_protocol::decode_signing_key(&text)
                    .map_err(|e| format!("SIGNING_KEY_FILE: {e}"))?,
            )
        }
        None => {
            tracing::warn!("SIGNING_KEY_FILE is not set: edge runtimes cannot be given a bundle");
            None
        }
    };
    let connectors = registry::connectors_with(cfg.telegram_api_addr)
        .map_err(|e| format!("connector registry: {e}"))?;
    let listener = tokio::net::TcpListener::bind(cfg.bind_addr)
        .await
        .map_err(|e| format!("bind: {e}"))?;
    tracing::info!(addr = %cfg.bind_addr, "listening");
    let state = AppState::new(pool, Arc::new(authenticator))
        .with_connectors(connectors)
        .with_keyring(keyring)
        .with_private_egress(cfg.allow_private_egress);
    let state = match signing_key {
        Some(key) => state.with_signing_key(key),
        None => state,
    };
    // Runs that a restart or a crash cut off go on where they stopped.
    let _recovery = state.spawn_recovery(std::time::Duration::from_secs(15));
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
