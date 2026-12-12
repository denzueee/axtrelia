use std::sync::Arc;
use std::time::Duration;

use auth::Authenticator;
use axum::Router;
use axum::extract::{Request, State};
use axum::http::{HeaderValue, header::HeaderName};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use connector_sdk::Connector;
use edge_protocol::SigningKey;
use secrets::Keyring;
use serde_json::json;
use shared_kernel::{AppError, prefixed_id};
use sqlx::PgPool;

use crate::error::{ApiError, REQUEST_ID, ok};
use crate::workflow_runner::ApiRunner;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub authenticator: Arc<dyn Authenticator>,
    /// What the catalogue offers; see [`crate::registry`].
    pub connectors: Arc<[Arc<dyn Connector>]>,
    /// Encrypts stored credentials. Without it, connections with credentials are unavailable.
    pub keyring: Option<Arc<Keyring>>,
    /// Signs the bundles sent to edge runtimes. Without it, runtimes can be made but cannot be
    /// given a bundle.
    pub signing_key: Option<Arc<SigningKey>>,
    /// Whether connectors that ask for it may reach private networks. The operator decides;
    /// there is no per-organization policy yet.
    pub private_egress: bool,
    /// Upper bound for the readiness probe, so it answers even when the database hangs.
    pub ready_timeout: Duration,
    /// Leases and retries of workflow runs.
    pub workflow_policy: workflows::Policy,
}

impl AppState {
    pub fn new(pool: PgPool, authenticator: Arc<dyn Authenticator>) -> Self {
        Self {
            pool,
            authenticator,
            connectors: Arc::new([]),
            keyring: None,
            signing_key: None,
            private_egress: false,
            ready_timeout: Duration::from_secs(2),
            workflow_policy: workflows::Policy::default(),
        }
    }

    /// The engine that starts and drives runs. It holds no state of its own, so one is made
    /// whenever it is needed.
    pub fn engine(&self) -> workflows::Engine<ApiRunner> {
        workflows::Engine::new(self.pool.clone(), self.runner(), self.workflow_policy)
    }

    /// What reaches devices, systems and channels for a run, and for a test message.
    pub fn runner(&self) -> ApiRunner {
        ApiRunner {
            pool: self.pool.clone(),
            connectors: Arc::clone(&self.connectors),
            keyring: self.keyring.clone(),
            private_egress: self.private_egress,
        }
    }

    /// Looks for runs whose worker stopped, now and then, for as long as the service lives.
    /// A run that was cut off by a restart goes on where it stopped.
    pub fn spawn_recovery(&self, every: Duration) -> tokio::task::JoinHandle<()> {
        let state = self.clone();
        tokio::spawn(async move {
            loop {
                match state.engine().recover(50).await {
                    Ok(found) => {
                        for (id, result) in found {
                            if let Err(error) = result {
                                tracing::warn!(execution = %id.public(), %error, "a run could not be resumed");
                            }
                        }
                    }
                    Err(error) => tracing::warn!(%error, "looking for unfinished runs failed"),
                }
                tokio::time::sleep(every).await;
            }
        })
    }

    pub fn with_connectors(mut self, connectors: Vec<Arc<dyn Connector>>) -> Self {
        self.connectors = connectors.into();
        self
    }

    pub fn with_keyring(mut self, keyring: Keyring) -> Self {
        self.keyring = Some(Arc::new(keyring));
        self
    }

    pub fn with_signing_key(mut self, key: SigningKey) -> Self {
        self.signing_key = Some(Arc::new(key));
        self
    }

    pub fn with_private_egress(mut self, allowed: bool) -> Self {
        self.private_egress = allowed;
        self
    }

    pub fn with_workflow_policy(mut self, policy: workflows::Policy) -> Self {
        self.workflow_policy = policy;
        self
    }

    pub fn with_ready_timeout(mut self, timeout: Duration) -> Self {
        self.ready_timeout = timeout;
        self
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/readyz", get(readyz))
        .nest("/api/v1", crate::v1::routes(state.clone()))
        .nest("/runtime/v1", crate::runtime_api::routes())
        .fallback(not_found)
        .layer(middleware::from_fn(request_id))
        .with_state(state)
}

static REQUEST_ID_HEADER: HeaderName = HeaderName::from_static("x-request-id");

/// A client-supplied id is kept only if it is short and plain, so it cannot inject log lines.
fn accept_client_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

async fn request_id(req: Request, next: Next) -> Response {
    let id = req
        .headers()
        .get(&REQUEST_ID_HEADER)
        .and_then(|v| v.to_str().ok())
        .filter(|v| accept_client_id(v))
        .map(str::to_owned)
        .unwrap_or_else(|| prefixed_id("req"));
    let mut response = REQUEST_ID.scope(id.clone(), next.run(req)).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        response
            .headers_mut()
            .insert(REQUEST_ID_HEADER.clone(), value);
    }
    response
}

/// Liveness: the process answers. Does not touch the database.
async fn healthz() -> impl IntoResponse {
    ok(json!({ "status": "ok" }))
}

/// Readiness: the database answers.
async fn readyz(State(state): State<AppState>) -> Result<impl IntoResponse, ApiError> {
    let probe = sqlx::query_scalar::<_, i32>("SELECT 1").fetch_one(&state.pool);
    tokio::time::timeout(state.ready_timeout, probe)
        .await
        .map_err(|_| ApiError(AppError::Unavailable("database probe timed out".into())))?
        .map_err(|e| ApiError(AppError::Unavailable(e.to_string())))?;
    Ok(ok(json!({ "status": "ready" })))
}

async fn not_found() -> impl IntoResponse {
    ApiError(AppError::NotFound)
}

#[cfg(test)]
mod tests {
    use super::accept_client_id;

    #[test]
    fn plain_client_ids_are_accepted() {
        assert!(accept_client_id("abc-123_DEF"));
    }

    #[test]
    fn unsafe_or_oversized_client_ids_are_rejected() {
        assert!(!accept_client_id(""));
        assert!(!accept_client_id("a b"));
        assert!(!accept_client_id("a\nb"));
        assert!(!accept_client_id(&"x".repeat(65)));
    }
}
