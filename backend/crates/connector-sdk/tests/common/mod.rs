//! A stub connector: the smallest plugin that satisfies the contract, with switches that
//! break it in one way each.

// Each test binary uses its own part of the stub.
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use connector_sdk::testkit::Fixture;
use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Health, Manifest, OpCtx, Secrets,
    Session, async_trait,
};
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fault {
    #[default]
    None,
    Unhealthy,
    AcceptsAnything,
    EchoesSecret,
    WrongOutput,
    RunsUnknownOperations,
    HangsOnExecute,
    HangsOnClose,
    RefusesToConnect,
}

pub fn manifest_json() -> Value {
    json!({
        "manifest_version": 1,
        "id": "stub",
        "name": "Stub",
        "version": "0.1.0",
        "category": "web",
        "protocol": "stub",
        "runtime_compat": ">=0.1 <0.2",
        "capabilities": ["read", "write"],
        "operations": [
            {
                "id": "echo",
                "kind": "read",
                "input_schema": {
                    "type": "object",
                    "additionalProperties": false,
                    "required": ["text"],
                    "properties": { "text": { "type": "string" } }
                },
                "output_schema": {
                    "type": "object",
                    "required": ["text"],
                    "properties": { "text": { "type": "string" } }
                }
            },
            {
                "id": "set",
                "kind": "write",
                "input_schema": { "type": "object", "additionalProperties": false },
                "output_schema": { "type": "object" }
            }
        ],
        "config_schema": {
            "type": "object",
            "additionalProperties": false,
            "required": ["target"],
            "properties": { "target": { "type": "string", "minLength": 1 } }
        },
        "auth_schema": {
            "type": "object",
            "additionalProperties": false,
            "properties": { "token": { "type": "string", "x-secret": true } }
        },
        "required_permissions": ["connection.test"],
        "network": { "egress": "public" },
        "security": { "writes": "policy" }
    })
}

pub struct Stub {
    manifest: Manifest,
    fault: Fault,
    /// How many operations reached the adapter.
    pub calls: Arc<AtomicUsize>,
    /// How many sessions were closed.
    pub closed: Arc<AtomicUsize>,
    /// The egress the last session was given.
    pub egress: Arc<Mutex<Option<Egress>>>,
}

impl Stub {
    pub fn new(fault: Fault) -> Self {
        Self::with_manifest(fault, manifest_json())
    }

    pub fn with_manifest(fault: Fault, manifest: Value) -> Self {
        Self {
            manifest: Manifest::parse(&manifest.to_string()).unwrap(),
            fault,
            calls: Arc::default(),
            closed: Arc::default(),
            egress: Arc::default(),
        }
    }
}

pub fn fixture() -> Fixture {
    Fixture {
        config: json!({ "target": "here" }),
        secrets: Secrets::new().with("token", "s3cr3t-value"),
        egress: Egress::Public,
        operations: vec![("echo", json!({ "text": "hello" }))],
        writes: vec![("set", json!({}))],
    }
}

#[async_trait]
impl Connector for Stub {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn validate(
        &self,
        config: &Value,
        secrets: &Secrets,
    ) -> Result<(), connector_sdk::ConfigError> {
        if self.fault == Fault::AcceptsAnything {
            return Ok(());
        }
        self.manifest.validate_settings(config, &secrets.to_value())
    }

    async fn connect(
        &self,
        ctx: ConnectCtx,
        _config: Value,
    ) -> Result<Box<dyn Session>, ConnectorError> {
        if self.fault == Fault::RefusesToConnect {
            return Err(ConnectorError::new(
                ErrorClass::Authentication,
                "the target refused the credentials",
            ));
        }
        *self.egress.lock().unwrap() = Some(ctx.egress);
        Ok(Box::new(StubSession {
            fault: self.fault,
            token: ctx
                .secrets
                .get("token")
                .map(|s| s.expose().to_string())
                .unwrap_or_default(),
            calls: self.calls.clone(),
            closed: self.closed.clone(),
        }))
    }
}

struct StubSession {
    fault: Fault,
    token: String,
    calls: Arc<AtomicUsize>,
    closed: Arc<AtomicUsize>,
}

#[async_trait]
impl Session for StubSession {
    async fn close(&self) {
        if self.fault == Fault::HangsOnClose {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
        self.closed.fetch_add(1, Ordering::SeqCst);
    }

    async fn health(&self, _ctx: &OpCtx) -> Health {
        if self.fault == Fault::Unhealthy {
            return Health::Unhealthy(ConnectorError::new(ErrorClass::Network, "unreachable"));
        }
        Health::Healthy
    }

    async fn execute(&self, _ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if self.fault == Fault::HangsOnExecute {
            tokio::time::sleep(Duration::from_secs(3600)).await;
        }
        match (op, self.fault) {
            ("echo", Fault::EchoesSecret) => Ok(json!({ "text": self.token })),
            ("echo", Fault::WrongOutput) => Ok(json!({ "number": 1 })),
            ("echo" | "set", _) => Ok(json!({ "text": input["text"] })),
            (_, Fault::RunsUnknownOperations) => Ok(json!({})),
            _ => Err(ConnectorError::new(
                ErrorClass::UnsupportedOperation,
                "the connector has no such operation",
            )),
        }
    }
}
