#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A runtime against the real control plane, a real database and a simulated device: the whole
//! way from a token in a browser to a reading on a screen.

mod common;

use std::sync::Arc;

use common::{device, scratch};
use connector_sdk::Connector;
use control_api::{AppState, router};
use edge_protocol::generate_key;
use edge_runtime::store::Store;
use edge_runtime::{Edge, EdgeError, Settings, Sync, enrol, identity};
use reqwest::StatusCode;
use serde_json::{Value, json};
use test_support::TestDb;
use test_support::idp::TestIdp;

struct Control {
    _db: TestDb,
    idp: TestIdp,
    client: reqwest::Client,
    url: String,
    /// `/organizations/…/environments/…`
    env: String,
}

impl Control {
    async fn start() -> Control {
        let db = TestDb::start().await;
        let idp = TestIdp::new();
        let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
        let connectors: Vec<Arc<dyn Connector>> = vec![Arc::new(
            connector_modbus_tcp::ModbusTcpConnector::new()
                .unwrap()
                .allowing([loopback]),
        )];
        let keyring =
            secrets::Keyring::parse(&secrets::Keyring::generate_line("test").unwrap()).unwrap();
        let state = AppState::new(db.app.clone(), idp.authenticator())
            .with_connectors(connectors)
            .with_keyring(keyring)
            .with_private_egress(true)
            .with_signing_key(generate_key().unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
        let mut control = Control {
            _db: db,
            idp,
            client: reqwest::Client::new(),
            url: format!("http://{addr}"),
            env: String::new(),
        };
        let org = control
            .create("/organizations", json!({ "name": "Plant" }))
            .await;
        let ws = control
            .create(
                &format!("/organizations/{org}/workspaces"),
                json!({ "name": "Site" }),
            )
            .await;
        let project = control
            .create(
                &format!("/organizations/{org}/workspaces/{ws}/projects"),
                json!({ "name": "Cooling" }),
            )
            .await;
        let env = control
            .create(
                &format!("/organizations/{org}/projects/{project}/environments"),
                json!({ "name": "staging", "kind": "staging" }),
            )
            .await;
        control.env = format!("/organizations/{org}/projects/{project}/environments/{env}");
        control
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut request = self
            .client
            .request(method, format!("{}/api/v1{path}", self.url))
            .bearer_auth(self.idp.token("ada", "ada"));
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        (
            response.status(),
            response.json().await.unwrap_or(Value::Null),
        )
    }

    async fn create(&self, path: &str, body: Value) -> String {
        let (status, made) = self.call(reqwest::Method::POST, path, Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{path}: {made}");
        made["data"]["id"].as_str().unwrap().to_string()
    }

    async fn get(&self, path: &str) -> Value {
        let (status, body) = self.call(reqwest::Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{path}: {body}");
        body["data"].clone()
    }

    /// Registers the device as an asset with two data points.
    async fn device(&self, port: u16) {
        let connection = self
            .create(
                &format!("{}/connections", self.env),
                json!({ "name": "Chiller PLC", "connector_id": "modbus-tcp",
                        "config": { "host": "127.0.0.1", "port": port, "timeout_ms": 300 } }),
            )
            .await;
        let asset = self
            .create(
                &format!("{}/assets", self.env),
                json!({ "name": "Chiller 1" }),
            )
            .await;
        for (name, address, count, kind) in
            [("Supply temperature", 2, 2, "f32"), ("Starts", 4, 1, "u16")]
        {
            self.create(
                &format!("{}/data-points", self.env),
                json!({ "name": name, "asset_id": asset, "connection_id": connection,
                        "operation": "read_registers", "value_path": "/values/0",
                        "input": { "table": "holding", "address": address, "count": count, "data_type": kind } }),
            )
            .await;
        }
    }

    async fn runtime(&self, name: &str) -> (String, String) {
        let (status, made) = self
            .call(
                reqwest::Method::POST,
                &format!("{}/runtimes", self.env),
                Some(json!({ "name": name, "poll_seconds": 5 })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        (
            made["data"]["id"].as_str().unwrap().to_string(),
            made["data"]["enrolment_token"]
                .as_str()
                .unwrap()
                .to_string(),
        )
    }

    async fn readings(&self, runtime: &str) -> Vec<Value> {
        self.get(&format!(
            "{}/runtimes/{runtime}/readings?limit=200",
            self.env
        ))
        .await
        .as_array()
        .unwrap()
        .clone()
    }

    async fn status(&self, runtime: &str) -> Value {
        self.get(&format!("{}/runtimes", self.env))
            .await
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == runtime)
            .unwrap()
            .clone()
    }
}

fn connectors() -> Vec<Arc<dyn Connector>> {
    common::connectors()
}

async fn open(store: &Store, key: &edge_protocol::SigningKey, url: Option<&str>) -> Edge {
    Edge::open(
        store.clone(),
        edge_protocol::SigningKey::from_bytes(&key.to_bytes()),
        url,
        connectors(),
        Settings::default(),
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn from_a_token_in_the_browser_to_readings_on_the_screen() {
    let control = Control::start().await;
    let sim = device().await;
    control.device(sim.port()).await;
    let (runtime, token) = control.runtime("Boiler room").await;

    // On the device: the key is made there, then the token is traded.
    let dir = scratch("flow");
    let key = identity::load_or_create(&dir.join("identity.key")).unwrap();
    let store = Store::open(dir.join("edge.db").to_str().unwrap())
        .await
        .unwrap();
    let enrolment = enrol(&store, &key, &control.url, &token).await.unwrap();
    assert_eq!(enrolment.runtime, runtime);
    assert_eq!(control.status(&runtime).await["status"], "active");

    let edge = open(&store, &key, None).await;
    let tick = edge.tick().await.unwrap();
    assert!(matches!(tick.sync, Sync::Activated(_)), "{:?}", tick.sync);
    assert_eq!(tick.polled.read, 2, "{:?}", tick.polled);
    assert_eq!(tick.flushed.stored, 2);
    assert!(tick.heartbeat);

    let seen = control.readings(&runtime).await;
    assert_eq!(seen.len(), 2);
    let value =
        |point: &str| seen.iter().find(|r| r["data_point"] == point).unwrap()["value"].clone();
    assert_eq!(value("Chiller 1 / Supply temperature"), json!(24.5));
    assert_eq!(value("Chiller 1 / Starts"), json!(77.0));

    let status = control.status(&runtime).await;
    assert_eq!(status["buffered"], 0);
    assert!(status["bundle_sequence"].as_i64().unwrap() > 0);
    assert!(status["last_seen_at"].is_string());

    // Nothing changed in the configuration, so the next round keeps the same bundle.
    let again = edge.tick().await.unwrap();
    assert!(matches!(again.sync, Sync::Current(_)), "{:?}", again.sync);
    assert_eq!(control.readings(&runtime).await.len(), 4);

    // A new data point in the control plane reaches the runtime without touching it.
    let (status, _) = control
        .call(
            reqwest::Method::POST,
            &format!("{}/data-points", control.env),
            Some(json!({ "name": "Return temperature",
                         "asset_id": control.get(&format!("{}/assets", control.env)).await[0]["id"],
                         "connection_id": control.get(&format!("{}/connections", control.env)).await[0]["id"],
                         "operation": "read_registers", "value_path": "/values/0",
                         "input": { "table": "holding", "address": 2, "count": 2, "data_type": "f32" } })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let third = edge.tick().await.unwrap();
    assert!(matches!(third.sync, Sync::Activated(_)), "{:?}", third.sync);
    assert_eq!(third.polled.read, 3);

    // Restarted from what is on the disk, it is the same runtime.
    drop(edge);
    let reopened = open(&store, &key, None).await;
    assert_eq!(reopened.enrolment().runtime, runtime);
    assert!(matches!(
        reopened.tick().await.unwrap().sync,
        Sync::Current(_)
    ));
}

#[tokio::test]
async fn an_outage_costs_nothing_and_a_resend_stores_nothing_twice() {
    let control = Control::start().await;
    let sim = device().await;
    control.device(sim.port()).await;
    let (runtime, token) = control.runtime("Boiler room").await;
    let key = generate_key().unwrap();
    let store = Store::open(":memory:").await.unwrap();
    enrol(&store, &key, &control.url, &token).await.unwrap();

    let online = open(&store, &key, None).await;
    online.tick().await.unwrap();
    assert_eq!(control.readings(&runtime).await.len(), 2);

    // The same runtime, with nowhere to send to.
    let cut_off = open(&store, &key, Some("http://127.0.0.1:1")).await;
    for _ in 0..3 {
        let tick = cut_off.tick().await.unwrap();
        assert_eq!(tick.sync, Sync::Offline);
        assert!(tick.flushed.offline);
    }
    assert_eq!(store.buffered().await.unwrap(), 6);
    assert_eq!(control.readings(&runtime).await.len(), 2);

    // Connection back: everything arrives. Then the same readings are sent again, as would
    // happen when an answer was lost, and the control plane keeps one of each.
    let waiting = store.oldest(100).await.unwrap();
    let flushed = online.flush().await.unwrap();
    assert_eq!(flushed.stored, 6);
    assert_eq!(control.readings(&runtime).await.len(), 8);
    for reading in &waiting {
        store.push(reading, 100).await.unwrap();
    }
    let flushed = online.flush().await.unwrap();
    assert_eq!((flushed.stored, flushed.duplicates), (0, 6));
    assert_eq!(control.readings(&runtime).await.len(), 8);
    assert_eq!(store.buffered().await.unwrap(), 0);
}

#[tokio::test]
async fn a_revoked_runtime_is_no_longer_heard_and_keeps_what_it_has() {
    let control = Control::start().await;
    let sim = device().await;
    control.device(sim.port()).await;
    let (runtime, token) = control.runtime("Boiler room").await;
    let key = generate_key().unwrap();
    let store = Store::open(":memory:").await.unwrap();
    enrol(&store, &key, &control.url, &token).await.unwrap();
    let edge = open(&store, &key, None).await;
    edge.tick().await.unwrap();

    let (status, _) = control
        .call(
            reqwest::Method::POST,
            &format!("{}/runtimes/{runtime}/revoke", control.env),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let tick = edge.tick().await.unwrap();
    assert_eq!(tick.sync, Sync::Rejected);
    assert!(tick.flushed.rejected);
    assert!(!tick.heartbeat);
    assert_eq!(store.buffered().await.unwrap(), 2);
    assert_eq!(control.readings(&runtime).await.len(), 2);
}

#[tokio::test]
async fn a_token_is_good_once_and_only_for_the_right_runtime() {
    let control = Control::start().await;
    let (_, token) = control.runtime("Boiler room").await;
    let store = Store::open(":memory:").await.unwrap();
    let key = generate_key().unwrap();

    let mut wrong = token.clone();
    wrong.pop();
    wrong.push('x');
    let refused = enrol(&store, &key, &control.url, &wrong).await;
    assert!(matches!(
        refused,
        Err(EdgeError::Client(
            edge_runtime::client::ClientError::Rejected
        ))
    ));
    // Nothing was saved for a runtime that did not enrol.
    assert!(matches!(
        Edge::open(
            store.clone(),
            generate_key().unwrap(),
            None,
            connectors(),
            Settings::default()
        )
        .await,
        Err(EdgeError::NotEnrolled)
    ));

    enrol(&store, &key, &control.url, &token).await.unwrap();
    let other = Store::open(":memory:").await.unwrap();
    let again = enrol(&other, &generate_key().unwrap(), &control.url, &token).await;
    assert!(matches!(
        again,
        Err(EdgeError::Client(
            edge_runtime::client::ClientError::Rejected
        ))
    ));

    // And nobody is home at the address.
    let lost = enrol(&other, &key, "http://127.0.0.1:1", &token).await;
    assert!(matches!(
        lost,
        Err(EdgeError::Client(
            edge_runtime::client::ClientError::Unreachable
        ))
    ));
}
