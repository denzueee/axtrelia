//! The conformance suite. Every registered connector must pass it against a stand-in for its
//! target, so CI needs no real device or service.

use std::time::Duration;

use serde_json::{Value, json};
use shared_kernel::{OrganizationId, TenantContext};
use tokio::time::Instant;

use crate::connector::{ConnectCtx, Connector, Health, OpCtx, Secrets, WriteAccess};
use crate::error::ErrorClass;
use crate::host;
use crate::manifest::{Category, Egress, OperationKind};

/// Settings that work against the plugin's stand-in target.
#[derive(Debug, Clone)]
pub struct Fixture {
    pub config: Value,
    pub secrets: Secrets,
    pub egress: Egress,
    /// An input that succeeds, for every read operation of the manifest.
    pub operations: Vec<(&'static str, Value)>,
    /// The same for every write operation of a connector that is not for devices. These run on
    /// a connection opened for writes, against the stand-in.
    pub writes: Vec<(&'static str, Value)>,
}

const PATIENCE: Duration = Duration::from_secs(5);

/// Runs every check and reports all failures together.
pub async fn check(connector: &dyn Connector, fixture: &Fixture) -> Result<(), Vec<String>> {
    let mut failures = Vec::new();
    let manifest = connector.manifest();
    let tenant = TenantContext::from_authenticated(OrganizationId::new());
    let ctx = || OpCtx::new(tenant, Instant::now() + PATIENCE);

    let industrial = manifest.spec().category == Category::Industrial;
    for op in &manifest.spec().operations {
        let exercised = |list: &[(&'static str, Value)]| list.iter().any(|(id, _)| *id == op.id);
        let missing = match op.kind {
            OperationKind::Read => !exercised(&fixture.operations),
            // Writes to devices are refused by the host, so there is nothing to exercise.
            OperationKind::Write => !industrial && !exercised(&fixture.writes),
        };
        if missing {
            failures.push(format!("the fixture does not exercise {}", op.id));
        }
    }

    if let Err(error) = connector.validate(&fixture.config, &fixture.secrets) {
        failures.push(format!("the fixture settings are refused: {:?}", error.0));
    }
    let mut unknown_field = fixture.config.clone();
    if let Some(object) = unknown_field.as_object_mut() {
        object.insert("x_unknown".into(), json!(true));
    }
    let unknown_secret = fixture.secrets.clone().with("x_unknown", "x");
    for (what, config, secrets) in [
        ("an unknown setting", &unknown_field, &fixture.secrets),
        (
            "settings that are not an object",
            &json!([]),
            &fixture.secrets,
        ),
        ("an unknown credential", &fixture.config, &unknown_secret),
    ] {
        if connector.validate(config, secrets).is_ok() {
            failures.push(format!("{what} is accepted"));
        }
    }

    let connect = ConnectCtx {
        tenant,
        secrets: fixture.secrets.clone(),
        egress: fixture.egress,
    };
    let session = match host::connect(connector, &ctx(), connect, fixture.config.clone()).await {
        Ok(session) => session,
        Err(error) => {
            failures.push(format!("connect failed: {error}"));
            return Err(failures);
        }
    };

    if let Health::Unhealthy(error) = host::health(session.as_ref(), &ctx()).await {
        failures.push(format!("health reports {error}"));
    }

    let mut writing = ctx();
    writing.writes = WriteAccess::Allowed;
    let calls = fixture
        .operations
        .iter()
        .map(|(op, input)| (op, input, ctx()))
        .chain(
            fixture
                .writes
                .iter()
                .map(|(op, input)| (op, input, writing.clone())),
        );
    for (op, input, ctx) in calls {
        match host::execute(manifest, session.as_ref(), &ctx, op, input.clone()).await {
            Ok(output) => {
                for (name, secret) in fixture.secrets.iter() {
                    if is_marked_secret(connector, name) && repeats(&output, secret.expose()) {
                        failures.push(format!("{op} returns the secret {name}"));
                    }
                }
            }
            Err(error) => failures.push(format!("{op} failed: {error}")),
        }
    }

    // Asked of the adapter itself: the host would refuse these before the adapter saw them.
    let probe = ctx();
    let unknown = session.execute(&probe, "x_no_such_operation", json!({}));
    match tokio::time::timeout(PATIENCE, unknown).await {
        Ok(Err(error)) if error.class == ErrorClass::UnsupportedOperation => {}
        other => failures.push(format!(
            "an unknown operation must be UnsupportedOperation, got {other:?}"
        )),
    }

    if host::close(session.as_ref()).await.is_err() {
        failures.push("close did not finish in time".into());
    }

    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures)
    }
}

/// Looks in the strings themselves: in serialised JSON a quote or a newline is escaped.
fn repeats(value: &Value, secret: &str) -> bool {
    if secret.is_empty() {
        return false;
    }
    match value {
        Value::String(text) => text.contains(secret),
        Value::Array(items) => items.iter().any(|item| repeats(item, secret)),
        Value::Object(map) => map
            .iter()
            .any(|(key, item)| key.contains(secret) || repeats(item, secret)),
        _ => false,
    }
}

fn is_marked_secret(connector: &dyn Connector, name: &str) -> bool {
    connector.manifest().spec().auth_schema["properties"][name]["x-secret"] == json!(true)
}
