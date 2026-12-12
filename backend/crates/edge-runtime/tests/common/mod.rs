#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! A control plane that is only a stub: it serves the bundle it is given and keeps the readings
//! it is sent, and can be made to go down, lose its answers or refuse. The runtime's own
//! behaviour is what is under test, so the stub does not check signatures; the tests against the
//! real control plane do.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use axum::Router;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, body::Bytes};
use connector_sdk::Connector;
use edge_protocol::{
    Bundle, BundleConnection, BundlePoint, Reading, ReadingBatch, SignedBundle, SigningKey,
    encode_key, generate_key, sign_bundle,
};
use edge_runtime::store::Store;
use edge_runtime::{Edge, Enrolment, Settings};
use modbus_sim::Simulator;
use serde_json::{Value, json};
use shared_kernel::{EnvironmentId, OrganizationId, RuntimeId};

#[derive(Default)]
pub struct Control {
    pub bundle: Mutex<Option<SignedBundle>>,
    /// Every key the stub holds, in the order it first arrived.
    pub received: Mutex<Vec<Reading>>,
    pub sends: AtomicUsize,
    pub heartbeats: Mutex<Vec<Value>>,
    pub down: AtomicBool,
    pub refuse: AtomicBool,
    /// Answers a batch with 400, as it would for readings it cannot accept.
    pub invalid: AtomicBool,
    /// Keeps what it is sent, then answers with an error, as a lost answer would look.
    pub lose_answers: AtomicBool,
    /// Batches it takes before it goes down; `usize::MAX` for no limit.
    pub batches_left: Mutex<Option<usize>>,
}

pub struct Stub {
    pub url: String,
    pub state: Arc<Control>,
}

fn answer(state: &Control) -> Option<Response> {
    if state.refuse.load(Ordering::SeqCst) {
        return Some(StatusCode::UNAUTHORIZED.into_response());
    }
    if state.down.load(Ordering::SeqCst) {
        return Some(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    None
}

async fn bundle(State(state): State<Arc<Control>>) -> Response {
    if let Some(refused) = answer(&state) {
        return refused;
    }
    match state.bundle.lock().unwrap().clone() {
        Some(bundle) => Json(json!({ "data": bundle })).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn readings(State(state): State<Arc<Control>>, body: Bytes) -> Response {
    if let Some(refused) = answer(&state) {
        return refused;
    }
    if state.invalid.load(Ordering::SeqCst) {
        return StatusCode::BAD_REQUEST.into_response();
    }
    {
        let mut left = state.batches_left.lock().unwrap();
        if let Some(n) = left.as_mut() {
            if *n == 0 {
                return StatusCode::SERVICE_UNAVAILABLE.into_response();
            }
            *n -= 1;
        }
    }
    let batch: ReadingBatch = serde_json::from_slice(&body).unwrap();
    state.sends.fetch_add(1, Ordering::SeqCst);
    let mut held = state.received.lock().unwrap();
    let known: BTreeSet<String> = held.iter().map(|r| r.key.clone()).collect();
    let (mut stored, mut duplicates) = (0, 0);
    for reading in batch.readings {
        if known.contains(&reading.key) {
            duplicates += 1;
        } else {
            held.push(reading);
            stored += 1;
        }
    }
    drop(held);
    if state.lose_answers.load(Ordering::SeqCst) {
        return StatusCode::BAD_GATEWAY.into_response();
    }
    Json(json!({ "data": { "stored": stored, "duplicates": duplicates } })).into_response()
}

async fn heartbeat(State(state): State<Arc<Control>>, body: Bytes) -> Response {
    if let Some(refused) = answer(&state) {
        return refused;
    }
    state
        .heartbeats
        .lock()
        .unwrap()
        .push(serde_json::from_slice(&body).unwrap());
    Json(json!({ "data": {} })).into_response()
}

impl Stub {
    pub async fn start() -> Stub {
        let state = Arc::new(Control::default());
        let app = Router::new()
            .route("/runtime/v1/bundle", get(bundle))
            .route("/runtime/v1/readings", post(readings))
            .route("/runtime/v1/heartbeat", post(heartbeat))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Stub { url, state }
    }

    pub fn serve(&self, bundle: SignedBundle) {
        *self.state.bundle.lock().unwrap() = Some(bundle);
    }

    pub fn down(&self, down: bool) {
        self.state.down.store(down, Ordering::SeqCst);
    }

    pub fn keys(&self) -> Vec<String> {
        self.state
            .received
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.key.clone())
            .collect()
    }

    pub fn values(&self) -> Vec<Value> {
        self.state
            .received
            .lock()
            .unwrap()
            .iter()
            .map(|r| r.value.clone())
            .collect()
    }
}

/// Who the runtime and the control plane are, for a test.
pub struct World {
    pub control: SigningKey,
    pub device: SigningKey,
    pub organization: String,
    pub environment: String,
    pub runtime: String,
}

impl World {
    pub fn new() -> World {
        World {
            control: generate_key().unwrap(),
            device: generate_key().unwrap(),
            organization: OrganizationId::new().public(),
            environment: EnvironmentId::new().public(),
            runtime: RuntimeId::new().public(),
        }
    }

    pub fn bundle(
        &self,
        sequence: i64,
        connections: Vec<BundleConnection>,
        points: Vec<BundlePoint>,
    ) -> Bundle {
        Bundle {
            organization: self.organization.clone(),
            environment: self.environment.clone(),
            runtime: self.runtime.clone(),
            sequence,
            issued_at: "2026-12-13T10:00:00Z".into(),
            poll_seconds: 5,
            workflows: Vec::new(),
            connections,
            data_points: points,
        }
    }

    pub fn sign(&self, bundle: &Bundle) -> SignedBundle {
        sign_bundle(bundle, &self.control).unwrap()
    }

    /// A store that has enrolled, as if the token had been traded.
    pub async fn enrolled(&self, store: &Store, control_url: &str) {
        let enrolment = Enrolment {
            control_url: control_url.to_string(),
            organization: self.organization.clone(),
            environment: self.environment.clone(),
            runtime: self.runtime.clone(),
            control_key: encode_key(self.control.verifying_key().as_bytes()),
        };
        store
            .set("enrolment", &serde_json::to_string(&enrolment).unwrap())
            .await
            .unwrap();
    }

    pub async fn edge(&self, store: &Store, url: Option<&str>, settings: Settings) -> Edge {
        Edge::open(
            store.clone(),
            SigningKey::from_bytes(&self.device.to_bytes()),
            url,
            connectors(),
            settings,
        )
        .await
        .unwrap()
    }
}

pub fn connectors() -> Vec<Arc<dyn Connector>> {
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    vec![
        Arc::new(
            connector_modbus_tcp::ModbusTcpConnector::new()
                .unwrap()
                .allowing([loopback]),
        ),
        Arc::new(connector_rest::RestConnector::new().unwrap()),
    ]
}

/// A device with a temperature (24.5 as a float at 2) and a counter (77 at 4).
pub async fn device() -> Simulator {
    let sim = Simulator::start(1).await.unwrap();
    sim.set_holding(0, &[0, 0, 0x41c4, 0x0000, 77]);
    sim
}

pub fn plc(name: &str, sim: &Simulator) -> BundleConnection {
    BundleConnection {
        name: name.into(),
        connector_id: "modbus-tcp".into(),
        config: json!({ "host": "127.0.0.1", "port": sim.port(), "timeout_ms": 300 }),
        writes: false,
        has_credentials: false,
    }
}

pub fn temperature(connection: &str) -> BundlePoint {
    BundlePoint {
        name: "Supply temperature".into(),
        asset: "Chiller 1".into(),
        connection: connection.into(),
        operation: "read_registers".into(),
        input: json!({ "table": "holding", "address": 2, "count": 2, "data_type": "f32" }),
        unit: "degC".into(),
        value_path: "/values/0".into(),
    }
}

pub fn counter(connection: &str) -> BundlePoint {
    BundlePoint {
        name: "Starts".into(),
        asset: "Chiller 1".into(),
        connection: connection.into(),
        operation: "read_registers".into(),
        input: json!({ "table": "holding", "address": 4, "count": 1, "data_type": "u16" }),
        unit: String::new(),
        value_path: "/values/0".into(),
    }
}

pub fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "axtrelia-edge-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}
