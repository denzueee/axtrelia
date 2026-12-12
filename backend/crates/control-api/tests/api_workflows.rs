#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Workflows and their runs through the API: a run reads a simulated device, decides, and calls
//! a stand-in for a business system, with every step recorded.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode as StubStatus};
use axum::routing::any;
use common::{Api, Tenant, org_scope};
use control_api::access::Verb;
use modbus_sim::Simulator;
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn api() -> Api {
    Api::start_with(|state| {
        state
            .with_keyring(common::test_keyring())
            .with_private_egress(true)
            .with_workflow_policy(workflows::Policy {
                lease: Duration::from_secs(30),
                max_attempts: 3,
                backoff: Duration::from_millis(10),
            })
    })
    .await
}

/// One request the business system received.
#[derive(Debug, Clone)]
struct Received {
    method: String,
    path: String,
    idempotency_key: Option<String>,
    body: Value,
}

struct Crm {
    base: String,
    received: Arc<Mutex<Vec<Received>>>,
}

async fn crm() -> Crm {
    let received = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&received);
    let app = Router::new().fallback(any(
        move |method: Method, uri: axum::http::Uri, headers: HeaderMap, body: Bytes| {
            let seen = Arc::clone(&seen);
            async move {
                seen.lock().unwrap().push(Received {
                    method: method.to_string(),
                    path: uri.path().to_string(),
                    idempotency_key: headers
                        .get("idempotency-key")
                        .map(|v| v.to_str().unwrap().to_string()),
                    body: serde_json::from_slice(&body).unwrap_or(Value::Null),
                });
                (StubStatus::CREATED, r#"{"ticket":4711}"#)
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Crm { base, received }
}

struct Env {
    path: String,
    project: String,
}

impl Env {
    async fn new(api: &Api, t: &Tenant, kind: &str) -> Env {
        Env::new_for(api, t, "ada", kind).await
    }

    async fn new_for(api: &Api, t: &Tenant, subject: &str, kind: &str) -> Env {
        let environments = format!(
            "/organizations/{}/projects/{}/environments",
            t.org, t.project
        );
        let id = api
            .create(
                subject,
                &environments,
                json!({ "name": kind, "kind": kind }),
            )
            .await;
        Env {
            path: format!("{environments}/{id}"),
            project: format!("/organizations/{}/projects/{}", t.org, t.project),
        }
    }

    fn workflows(&self) -> String {
        format!("{}/workflows", self.project)
    }

    /// Puts the workflow's draft live here the way production requires: kept as a version,
    /// asked for by one person and approved by another.
    async fn deploy(&self, api: &Api, t: &Tenant, workflow: &str) {
        let (status, version) = api
            .post(
                "ada",
                &format!("{}/workflows/{workflow}/versions", self.project),
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{version}");
        api.member(
            "ada",
            t,
            "releaser",
            Some(("workspace_admin", org_scope(t), None)),
        )
        .await;
        let (status, asked) = api
            .post(
                "releaser",
                &format!("{}/deployments", self.path),
                json!({ "workflow": workflow, "version": version["data"]["number"] }),
            )
            .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{asked}");
        let id = asked["data"]["id"].as_str().unwrap();
        let (status, done) = api
            .post(
                "ada",
                &format!("{}/deployments/{id}/approve", self.path),
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{done}");
    }

    async fn run(&self, api: &Api, workflow: &str, body: Value) -> (StatusCode, Value) {
        api.post(
            "ada",
            &format!("{}/workflows/{workflow}/run", self.path),
            body,
        )
        .await
    }

    /// Waits until the run is no longer running, and returns it with its steps.
    async fn finished(&self, api: &Api, execution: &str) -> Value {
        for _ in 0..200 {
            let (_, body) = api
                .get("ada", &format!("{}/executions/{execution}", self.path))
                .await;
            if body["data"]["status"] != "running" {
                return body["data"].clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the run did not finish");
    }
}

/// read the temperature, above the limit? map it, tell the CRM.
fn alarm() -> Value {
    json!({
        "start": "read",
        "nodes": {
            "read": { "type": "read_point", "asset": "Chiller 1", "data_point": "Supply", "next": "check" },
            "check": {
                "type": "condition", "left": { "$ref": "/read/value" }, "op": "gt",
                "right": { "$ref": "/input/limit" }, "then": "map"
            },
            "map": {
                "type": "map",
                "output": { "temperature": { "$ref": "/read/value" }, "unit": { "$ref": "/read/unit" } },
                "next": "send"
            },
            "send": {
                "type": "call", "connection": "CRM", "operation": "send",
                "input": { "method": "POST", "path": "/tickets", "body": { "$ref": "/map" } }
            }
        }
    })
}

/// A device holding 24.5, a data point for it, and a CRM connection; returns the stand-ins.
async fn site(api: &Api, env: &Env, crm: &Crm, crm_writes: bool) -> Simulator {
    let sim = Simulator::start(1).await.unwrap();
    sim.set_holding(0, &[0, 0, 0x41c4, 0x0000]);
    let plc = api
        .create(
            "ada",
            &format!("{}/connections", env.path),
            json!({
                "name": "PLC", "connector_id": "modbus-tcp",
                "config": { "host": "127.0.0.1", "port": sim.port(), "timeout_ms": 500 },
            }),
        )
        .await;
    api.create(
        "ada",
        &format!("{}/connections", env.path),
        json!({
            "name": "CRM", "connector_id": "rest", "writes": crm_writes,
            "config": { "base_url": crm.base },
        }),
    )
    .await;
    let asset = api
        .create(
            "ada",
            &format!("{}/assets", env.path),
            json!({ "name": "Chiller 1" }),
        )
        .await;
    api.create(
        "ada",
        &format!("{}/data-points", env.path),
        json!({
            "name": "Supply", "unit": "degC", "asset_id": asset, "connection_id": plc,
            "operation": "read_registers",
            "input": { "table": "holding", "address": 2, "count": 2, "data_type": "f32" },
            "value_path": "/values/0",
        }),
    )
    .await;
    sim
}

#[tokio::test]
async fn a_workflow_is_saved_only_if_it_can_run() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;

    let id = api
        .create(
            "ada",
            &env.workflows(),
            json!({ "name": "alarm", "description": "Too hot", "definition": alarm() }),
        )
        .await;
    assert!(id.starts_with("wfl_"));
    let (status, body) = api.get("ada", &format!("{}/{id}", env.workflows())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["definition"], alarm());
    assert_eq!(body["data"]["project_id"], t.project);
    assert_eq!(
        api.get("ada", &env.workflows()).await.1["data"][0]["id"],
        id
    );

    // A name is used once.
    let (status, _) = api
        .post(
            "ada",
            &env.workflows(),
            json!({ "name": "alarm", "definition": alarm() }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Every reason a definition cannot run comes back, each against its place in it.
    let mut broken = alarm();
    broken["nodes"]["send"]["next"] = json!("read");
    broken["nodes"]["map"]["output"] = json!({ "x": { "$ref": "/send/status" } });
    broken["nodes"]["check"]["then"] = json!("nowhere");
    let (status, body) = api
        .post(
            "ada",
            &env.workflows(),
            json!({ "name": "broken", "definition": broken }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let details = body["error"]["details"].as_array().unwrap();
    assert!(
        details.iter().any(|d| {
            d["field"] == "definition/nodes/check/then" && d["issue"] == "no_such_node"
        }),
        "{body}"
    );

    // What is not a definition at all is refused too, and nothing is stored.
    let (status, body) = api
        .post(
            "ada",
            &env.workflows(),
            json!({ "name": "odd", "definition": { "start": "a", "nodes": { "a": { "type": "write_point" } } } }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["details"][0]["field"], "definition");
    assert_eq!(
        api.get("ada", &env.workflows()).await.1["data"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // A change keeps what it does not name, and a bad definition changes nothing.
    let one = format!("{}/{id}", env.workflows());
    let (status, body) = api
        .send(
            Verb::Patch,
            &one,
            Some("ada"),
            Some(json!({ "description": "Hot" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["description"], "Hot");
    assert_eq!(body["data"]["name"], "alarm");
    let (status, _) = api
        .send(
            Verb::Patch,
            &one,
            Some("ada"),
            Some(json!({ "definition": broken_start() })),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(api.get("ada", &one).await.1["data"]["definition"], alarm());

    let (status, _) = api.send(Verb::Delete, &one, Some("ada"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(api.get("ada", &one).await.0, StatusCode::NOT_FOUND);
}

fn broken_start() -> Value {
    json!({ "start": "nowhere", "nodes": { "a": { "type": "map", "output": {} } } })
}

#[tokio::test]
async fn a_run_reads_the_device_decides_and_tells_the_business_system_once() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let crm = crm().await;
    let _sim = site(&api, &env, &crm, true).await;
    let workflow = api
        .create(
            "ada",
            &env.workflows(),
            json!({ "name": "alarm", "definition": alarm() }),
        )
        .await;

    let (status, started) = env
        .run(
            &api,
            &workflow,
            json!({ "input": { "limit": 20 }, "idempotency_key": "alarm-1" }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    assert_eq!(started["data"]["created"], true);
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(id.starts_with("exe_"));

    let run = env.finished(&api, &id).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    assert_eq!(run["error"], Value::Null);
    let steps = run["steps"].as_array().unwrap();
    assert_eq!(
        steps
            .iter()
            .map(|s| s["node"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["read", "check", "map", "send"]
    );
    assert!(
        steps
            .iter()
            .all(|s| s["status"] == "succeeded" && s["attempt"] == 1)
    );
    // The reading is a canonical event, and what a node decided is on record.
    let read = &steps[0]["output"];
    assert_eq!(read["value"], 24.5);
    assert_eq!(read["event"]["schema"], "axtrelia.telemetry/1");
    assert_eq!(
        read["event"]["decoded"],
        json!({ "value": 24.5, "unit": "degC", "quality": "good" })
    );
    assert_eq!(read["event"]["native"]["protocol"], "modbus-tcp");
    assert_eq!(steps[1]["output"], json!({ "result": true }));
    assert_eq!(
        steps[2]["output"],
        json!({ "temperature": 24.5, "unit": "degC" })
    );
    assert_eq!(steps[3]["output"]["status"], 201);

    // The business system heard it once, with the key that makes it once.
    let received = crm.received.lock().unwrap().clone();
    assert_eq!(received.len(), 1, "{received:?}");
    assert_eq!(received[0].method, "POST");
    assert_eq!(received[0].path, "/tickets");
    assert_eq!(
        received[0].body,
        json!({ "temperature": 24.5, "unit": "degC" })
    );
    assert_eq!(
        received[0].idempotency_key.as_deref(),
        Some(format!("{id}:send").as_str())
    );

    // The same delivery again is the same run and tells nobody anything.
    let (status, again) = env
        .run(
            &api,
            &workflow,
            json!({ "input": { "limit": 20 }, "idempotency_key": "alarm-1" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["data"]["created"], false);
    assert_eq!(again["data"]["execution"]["id"], id.as_str());
    assert_eq!(crm.received.lock().unwrap().len(), 1);

    // The list shows the run, and the audit trail what was done and by whom.
    let (_, list) = api.get("ada", &format!("{}/executions", env.path)).await;
    assert_eq!(list["data"][0]["id"], id.as_str());
    assert_eq!(list["data"][0]["status"], "succeeded");
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log
          WHERE action LIKE 'execution.%' OR action = 'connection.call' ORDER BY at, id",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(
        actions,
        ["execution.start", "connection.call", "execution.succeed"]
    );
}

#[tokio::test]
async fn a_condition_that_is_not_met_stops_the_run_without_calling_anyone() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let crm = crm().await;
    let _sim = site(&api, &env, &crm, true).await;
    let workflow = api
        .create(
            "ada",
            &env.workflows(),
            json!({ "name": "alarm", "definition": alarm() }),
        )
        .await;

    let (_, started) = env
        .run(&api, &workflow, json!({ "input": { "limit": 90 } }))
        .await;
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = env.finished(&api, &id).await;

    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["steps"].as_array().unwrap().len(), 2);
    assert!(crm.received.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_run_that_cannot_do_what_it_is_asked_fails_and_says_why() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let crm = crm().await;
    // The CRM connection does not allow writes.
    let _sim = site(&api, &env, &crm, false).await;
    let workflow = api
        .create(
            "ada",
            &env.workflows(),
            json!({ "name": "alarm", "definition": alarm() }),
        )
        .await;

    let (_, started) = env
        .run(&api, &workflow, json!({ "input": { "limit": 20 } }))
        .await;
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = env.finished(&api, &id).await;

    assert_eq!(run["status"], "failed");
    assert_eq!(run["error"]["class"], "authorization");
    assert_eq!(
        run["error"]["message"],
        "the connection does not allow writes"
    );
    let send = run["steps"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(
        (send["node"].as_str(), send["status"].as_str()),
        (Some("send"), Some("failed"))
    );
    assert_eq!(send["attempt"], 1, "a refusal is not tried again");
    assert!(crm.received.lock().unwrap().is_empty());

    // Something that is not there in this environment fails the run too, by name.
    let other = Env::new(&api, &t, "development").await;
    let (_, started) = other
        .run(&api, &workflow, json!({ "input": { "limit": 20 } }))
        .await;
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = other.finished(&api, &id).await;
    assert_eq!(run["status"], "failed");
    assert_eq!(run["error"]["class"], "not_found");
    assert_eq!(
        run["error"]["message"],
        "no asset named Chiller 1 in this environment"
    );
}

#[tokio::test]
async fn a_run_that_a_restart_cut_off_is_taken_up_again() {
    let api = Api::start_with(|state| {
        let state = state
            .with_keyring(common::test_keyring())
            .with_private_egress(true);
        let _recovery = state.spawn_recovery(Duration::from_millis(200));
        state
    })
    .await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let workflow = api
        .create(
            "ada",
            &env.workflows(),
            json!({ "name": "trivial", "definition": { "start": "only", "nodes": {
                "only": { "type": "map", "output": { "ok": true } } } } }),
        )
        .await;
    // A run whose worker died before it did anything: running, lease long gone.
    let id = shared_kernel::ExecutionId::new();
    sqlx::query(
        "INSERT INTO executions (id, organization_id, environment_id, workflow_id, definition,
                                 status, lease_until)
         SELECT $1, w.organization_id, e.id, w.id, w.definition, 'running', now() - interval '1 minute'
           FROM workflows w, environments e WHERE w.id = $2 AND e.id = $3",
    )
    .bind(id.0)
    .bind(shared_kernel::WorkflowId::from_public(&workflow).unwrap().0)
    .bind(shared_kernel::EnvironmentId::from_public(env.path.rsplit('/').next().unwrap()).unwrap().0)
    .execute(&api.db.admin)
    .await
    .unwrap();

    let run = env.finished(&api, &id.public()).await;
    assert_eq!(run["status"], "succeeded");
    assert_eq!(run["steps"][0]["output"], json!({ "ok": true }));
}

#[tokio::test]
async fn who_may_see_and_run_what() {
    let api = api().await;
    let a = api.tenant("ada").await;
    let b = api.tenant("bob").await;
    let staging = Env::new(&api, &a, "staging").await;
    let production = Env::new(&api, &a, "production").await;
    let workflow = api
        .create(
            "ada",
            &staging.workflows(),
            json!({ "name": "trivial", "definition": broken_ok() }),
        )
        .await;
    let (_, started) = staging.run(&api, &workflow, json!({})).await;
    let run = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    staging.finished(&api, &run).await;

    // Bob, with Ada's exact paths.
    for (verb, path, body) in [
        (Verb::Get, staging.workflows(), None),
        (
            Verb::Get,
            format!("{}/{workflow}", staging.workflows()),
            None,
        ),
        (Verb::Get, format!("{}/executions", staging.path), None),
        (
            Verb::Get,
            format!("{}/executions/{run}", staging.path),
            None,
        ),
        (
            Verb::Post,
            staging.workflows(),
            Some(json!({ "name": "x", "definition": broken_ok() })),
        ),
        (
            Verb::Post,
            format!("{}/workflows/{workflow}/run", staging.path),
            Some(json!({})),
        ),
        (
            Verb::Delete,
            format!("{}/{workflow}", staging.workflows()),
            None,
        ),
    ] {
        let (status, _) = api.send(verb, &path, Some("bob"), body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{verb:?} {path}");
    }
    // Bob's own environment, with Ada's workflow and run.
    let own = Env::new_for(&api, &b, "bob", "staging").await;
    let (status, _) = api
        .post(
            "bob",
            &format!("{}/workflows/{workflow}/run", own.path),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = api
        .get("bob", &format!("{}/executions/{run}", own.path))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A viewer reads workflows and runs, and starts or changes nothing.
    api.member("ada", &a, "vera", Some(("viewer", org_scope(&a), None)))
        .await;
    assert_eq!(
        api.get("vera", &staging.workflows()).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api.get("vera", &format!("{}/executions/{run}", staging.path))
            .await
            .0,
        StatusCode::OK
    );
    for (verb, path, body) in [
        (
            Verb::Post,
            format!("{}/workflows/{workflow}/run", staging.path),
            json!({}),
        ),
        (
            Verb::Post,
            staging.workflows(),
            json!({ "name": "x", "definition": broken_ok() }),
        ),
        (
            Verb::Patch,
            format!("{}/{workflow}", staging.workflows()),
            json!({ "name": "x" }),
        ),
        (
            Verb::Delete,
            format!("{}/{workflow}", staging.workflows()),
            json!({}),
        ),
    ] {
        let (status, _) = api.send(verb, &path, Some("vera"), Some(body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{verb:?} {path}");
    }

    production.deploy(&api, &a, &workflow).await;

    // An integration developer designs and runs, but not in production.
    api.member(
        "ada",
        &a,
        "dev",
        Some(("integration_developer", org_scope(&a), None)),
    )
    .await;
    let (status, _) = api
        .post(
            "dev",
            &format!("{}/workflows/{workflow}/run", staging.path),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, _) = api
        .post(
            "dev",
            &format!("{}/workflows/{workflow}/run", production.path),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // An operator runs in production but does not design.
    api.member("ada", &a, "olga", Some(("operator", org_scope(&a), None)))
        .await;
    let (status, _) = api
        .post(
            "olga",
            &format!("{}/workflows/{workflow}/run", production.path),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, _) = api
        .post(
            "olga",
            &staging.workflows(),
            json!({ "name": "y", "definition": broken_ok() }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // What starts a run is checked.
    for body in [
        json!({ "input": [1] }),
        json!({ "input": { "big": "x".repeat(20_000) } }),
        json!({ "idempotency_key": "" }),
        json!({ "idempotency_key": "a\nb" }),
    ] {
        let (status, _) = staging.run(&api, &workflow, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
}

#[tokio::test]
async fn a_delivery_key_belongs_to_one_environment() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let staging = Env::new(&api, &t, "staging").await;
    let production = Env::new(&api, &t, "production").await;
    let workflow = api
        .create(
            "ada",
            &staging.workflows(),
            json!({ "name": "trivial", "definition": broken_ok() }),
        )
        .await;
    production.deploy(&api, &t, &workflow).await;
    let body = json!({ "idempotency_key": "evt-1" });

    let (first, a) = staging.run(&api, &workflow, body.clone()).await;
    let (second, b) = production.run(&api, &workflow, body.clone()).await;
    assert_eq!(
        (first, second),
        (StatusCode::ACCEPTED, StatusCode::ACCEPTED)
    );
    assert_ne!(a["data"]["execution"]["id"], b["data"]["execution"]["id"]);
    assert_eq!(
        b["data"]["execution"]["environment_id"],
        production.path.rsplit('/').next().unwrap()
    );
    let id = b["data"]["execution"]["id"].as_str().unwrap();
    assert_eq!(production.finished(&api, id).await["status"], "succeeded");

    // The same key in the same environment is still the same run.
    let (status, again) = production.run(&api, &workflow, body).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        again["data"]["execution"]["id"],
        b["data"]["execution"]["id"]
    );
}

fn broken_ok() -> Value {
    json!({ "start": "only", "nodes": { "only": { "type": "map", "output": { "ok": true } } } })
}
