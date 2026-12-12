//! `axtrelia-edge`: enrol once, then run.
//!
//!   axtrelia-edge enrol --control https://control.example --token axe1.…
//!
//! `--control` must be `https`, except for this machine; `--allow-http` is for a network you
//! trust all the way. The key of the control plane is pinned from its first answer.
//!
//!   axtrelia-edge run
//!   axtrelia-edge status
//!
//! State lives in `AXTRELIA_EDGE_DIR` (default: the current folder): `identity.key` is the
//! private key made on first use, `edge.db` the bundles and the buffer.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use connector_sdk::Connector;
use edge_runtime::store::Store;
use edge_runtime::{Edge, Settings, check_control_url, enrol, identity};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .cloned()
}

fn connectors() -> Result<Vec<Arc<dyn Connector>>, connector_sdk::ManifestError> {
    Ok(vec![
        Arc::new(connector_rest::RestConnector::new()?),
        Arc::new(connector_modbus_tcp::ModbusTcpConnector::new()?),
    ])
}

async fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = PathBuf::from(std::env::var("AXTRELIA_EDGE_DIR").unwrap_or_else(|_| ".".into()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot use {}: {e}", dir.display()))?;
    let key = identity::load_or_create(&dir.join("identity.key")).map_err(|e| e.to_string())?;
    let db = dir.join("edge.db");
    let store = Store::open(&db.to_string_lossy())
        .await
        .map_err(|e| e.to_string())?;
    match args.first().map(String::as_str) {
        Some("enrol") => {
            let control = flag(&args, "--control").ok_or("--control <url> is needed")?;
            let token = flag(&args, "--token").ok_or("--token <token> is needed")?;
            check_control_url(&control, args.iter().any(|a| a == "--allow-http"))
                .map_err(|e| e.to_string())?;
            let enrolment = enrol(&store, &key, &control, &token)
                .await
                .map_err(|e| e.to_string())?;
            println!(
                "enrolled as {} in environment {}",
                enrolment.runtime, enrolment.environment
            );
            Ok(())
        }
        Some("run") => {
            let control = flag(&args, "--control");
            let edge = Edge::open(
                store,
                key,
                control.as_deref(),
                connectors().map_err(|e| e.to_string())?,
                Settings::default(),
            )
            .await
            .map_err(|e| e.to_string())?;
            edge.run(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await;
            Ok(())
        }
        Some("status") => {
            let edge = Edge::open(store, key, None, Vec::new(), Settings::default())
                .await
                .map_err(|e| e.to_string())?;
            let store = edge.store();
            let sequence = store
                .active_bundle()
                .await
                .map_err(|e| e.to_string())?
                .map(|(s, _)| s.to_string());
            println!("runtime   {}", edge.enrolment().runtime);
            println!("control   {}", edge.enrolment().control_url);
            println!(
                "bundle    {}",
                sequence.unwrap_or_else(|| "none yet".into())
            );
            println!(
                "buffered  {}",
                store.buffered().await.map_err(|e| e.to_string())?
            );
            println!(
                "dropped   {}",
                store.dropped().await.map_err(|e| e.to_string())?
            );
            Ok(())
        }
        _ => {
            Err("usage: axtrelia-edge enrol --control <https url> --token <token> [--allow-http] | run | status".into())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    tracing_subscriber::fmt().with_target(false).init();
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
