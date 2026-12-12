#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Assets and data points through the API, and reading one against a simulated device.

mod common;

use common::{Api, Tenant, org_scope};
use control_api::access::Verb;
use modbus_sim::{Fault, Simulator};
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn api() -> Api {
    Api::start_with(|state| {
        state
            .with_keyring(common::test_keyring())
            .with_private_egress(true)
    })
    .await
}

struct Env {
    path: String,
}

impl Env {
    async fn new(api: &Api, t: &Tenant, kind: &str) -> Env {
        let environments = format!(
            "/organizations/{}/projects/{}/environments",
            t.org, t.project
        );
        let id = api
            .create("ada", &environments, json!({ "name": kind, "kind": kind }))
            .await;
        Env {
            path: format!("{environments}/{id}"),
        }
    }

    fn assets(&self) -> String {
        format!("{}/assets", self.path)
    }

    fn points(&self) -> String {
        format!("{}/data-points", self.path)
    }

    async fn connection(&self, api: &Api, sim: &Simulator, name: &str) -> String {
        let body = json!({
            "name": name, "connector_id": "modbus-tcp",
            "config": { "host": "127.0.0.1", "port": sim.port(), "timeout_ms": 300 },
        });
        api.create("ada", &format!("{}/connections", self.path), body)
            .await
    }
}

fn supply(asset: &str, connection: &str) -> Value {
    json!({
        "name": "Supply temperature", "unit": "degC", "asset_id": asset,
        "connection_id": connection, "operation": "read_registers",
        "input": { "table": "holding", "address": 2, "count": 2, "data_type": "f32" },
        "value_path": "/values/0",
    })
}

async fn device() -> Simulator {
    let sim = Simulator::start(1).await.unwrap();
    // 24.5 as a 32-bit float, then a 16-bit counter.
    sim.set_holding(0, &[0, 0, 0x41c4, 0x0000, 77]);
    sim
}

#[tokio::test]
async fn a_data_point_is_registered_and_read_from_the_device() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let sim = device().await;
    let connection = env.connection(&api, &sim, "Chiller PLC").await;

    let asset = api
        .create(
            "ada",
            &env.assets(),
            json!({ "name": "Chiller 1", "description": "Roof, north" }),
        )
        .await;
    assert!(asset.starts_with("ast_"));
    let (status, created) = api
        .post("ada", &env.points(), supply(&asset, &connection))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let point = created["data"]["id"].as_str().unwrap().to_string();
    assert!(point.starts_with("dpt_"));
    assert_eq!(created["data"]["asset_id"], asset);

    let (_, assets) = api.get("ada", &env.assets()).await;
    assert_eq!(assets["data"][0]["name"], "Chiller 1");
    assert_eq!(assets["data"][0]["description"], "Roof, north");
    // A description may run over several lines; a name may not.
    let (status, body) = api
        .post(
            "ada",
            &env.assets(),
            json!({ "name": "Chiller 2", "description": "Roof\nnorth side" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["data"]["description"], "Roof\nnorth side");
    let (_, points) = api.get("ada", &env.points()).await;
    assert_eq!(points["data"][0]["unit"], "degC");

    let (status, reading) = api
        .post("ada", &format!("{}/{point}/read", env.points()), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{reading}");
    let data = &reading["data"];
    assert_eq!(data["ok"], true, "{reading}");
    assert_eq!(data["value"], 24.5);
    assert_eq!(data["output"]["raw"], json!([0x41c4, 0]));
    assert!(data["read_at"].is_string());

    // The device saw one read and nothing else.
    let functions: Vec<u8> = sim.requests().iter().map(|seen| seen.function).collect();
    assert!(
        !functions.is_empty() && functions.iter().all(|f| *f == 3),
        "{functions:?}"
    );

    // A silent device is a reading that failed, not a failed request.
    sim.fault(Fault::Silent);
    let (status, reading) = api
        .post("ada", &format!("{}/{point}/read", env.points()), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{reading}");
    assert_eq!(reading["data"]["ok"], false);
    assert_eq!(reading["data"]["error_class"], "timeout");

    let reads: Vec<(String, String)> = sqlx::query_as(
        "SELECT outcome, coalesce(detail->>'error_class', '') FROM audit_log
          WHERE action = 'data_point.read' ORDER BY at",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(
        reads,
        [
            ("allowed".to_string(), String::new()),
            ("failed".to_string(), "timeout".to_string())
        ]
    );
}

#[tokio::test]
async fn what_a_data_point_reads_is_checked_against_its_connector() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let sim = device().await;
    let connection = env.connection(&api, &sim, "PLC").await;
    let asset = api
        .create("ada", &env.assets(), json!({ "name": "A" }))
        .await;

    let bad = |change: fn(&mut Value)| {
        let mut body = supply(&asset, &connection);
        change(&mut body);
        body
    };
    let cases: [(&str, Value); 8] = [
        (
            "no such operation",
            bad(|b| b["operation"] = json!("write_register")),
        ),
        (
            "a write operation of another connector",
            bad(|b| b["operation"] = json!("send")),
        ),
        (
            "an input of another shape",
            bad(|b| b["input"] = json!({ "path": "/x" })),
        ),
        (
            "a count the protocol forbids",
            bad(|b| b["input"]["count"] = json!(500)),
        ),
        (
            "an unknown field in the input",
            bad(|b| b["input"]["value"] = json!(1)),
        ),
        (
            "a value path that is no pointer",
            bad(|b| b["value_path"] = json!("values/0")),
        ),
        ("a name that is empty", bad(|b| b["name"] = json!("  "))),
        (
            "a unit that is too long",
            bad(|b| b["unit"] = json!("x".repeat(21))),
        ),
    ];
    for (what, body) in cases {
        let (status, answer) = api.post("ada", &env.points(), body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{what}: {answer}");
    }
    // An id that is not one, and one that names nothing.
    let nowhere = "conn_00000000000000000000000000000000";
    for body in [
        json!({ "asset_id": "nope" }),
        json!({ "connection_id": "nope" }),
        json!({ "connection_id": nowhere }),
        json!({ "asset_id": "ast_00000000000000000000000000000000" }),
    ] {
        let mut full = supply(&asset, &connection);
        for (key, value) in body.as_object().unwrap() {
            full[key] = value.clone();
        }
        let (status, answer) = api.post("ada", &env.points(), full).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    }
    assert_eq!(api.get("ada", &env.points()).await.1["data"], json!([]));
}

#[tokio::test]
async fn a_data_point_is_changed_and_removed_and_its_connection_is_held() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "staging").await;
    let sim = device().await;
    let connection = env.connection(&api, &sim, "PLC").await;
    let asset = api
        .create("ada", &env.assets(), json!({ "name": "A" }))
        .await;
    let point = api
        .create("ada", &env.points(), supply(&asset, &connection))
        .await;
    let one = format!("{}/{point}", env.points());

    // Only what is sent changes, and the read changes as a whole.
    let patch = |body: Value| api.send(Verb::Patch, &one, Some("ada"), Some(body));
    let (status, body) = patch(json!({ "name": "Return", "unit": "bar" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["name"], "Return");
    assert_eq!(body["data"]["input"]["address"], 2);
    let (status, _) = patch(json!({ "operation": "read_registers" })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let input = json!({ "table": "holding", "address": 4, "count": 1, "data_type": "u16" });
    let (status, body) = patch(json!({
        "operation": "read_registers", "input": input, "value_path": "/values/0",
    }))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, reading) = api.post("ada", &format!("{one}/read"), json!({})).await;
    assert_eq!(reading["data"]["value"], 77.0);
    // A new read without a path forgets the old one, which described another output.
    let (status, body) = patch(json!({ "operation": "read_registers", "input": input })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["value_path"], "");
    let (status, body) = patch(json!({
        "operation": "read_registers", "input": input, "value_path": "/values/0",
    }))
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, _) = patch(json!({
        "operation": "read_registers", "input": { "table": "holding", "address": 0, "count": 999 },
    }))
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    // Names are unique on an asset.
    let (status, _) = api
        .post("ada", &env.points(), supply(&asset, &connection))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = api
        .post("ada", &env.points(), supply(&asset, &connection))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // The connection cannot be removed while a point reads through it.
    let connection_path = format!("{}/connections/{connection}", env.path);
    let (status, body) = api
        .send(Verb::Delete, &connection_path, Some("ada"), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    // Removing the asset removes its points, and then the connection can go.
    let (status, _) = api
        .send(
            Verb::Delete,
            &format!("{}/{asset}", env.assets()),
            Some("ada"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(api.get("ada", &env.points()).await.1["data"], json!([]));
    let (status, _) = api
        .send(Verb::Delete, &connection_path, Some("ada"), None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn staging_and_production_do_not_reach_each_other() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let staging = Env::new(&api, &t, "staging").await;
    let production = Env::new(&api, &t, "production").await;
    let sim = device().await;
    let staging_plc = staging.connection(&api, &sim, "PLC").await;
    let production_plc = production.connection(&api, &sim, "PLC").await;
    let asset = api
        .create("ada", &staging.assets(), json!({ "name": "A" }))
        .await;
    let point = api
        .create("ada", &staging.points(), supply(&asset, &staging_plc))
        .await;

    // A production connection cannot feed a staging asset.
    let (status, _) = api
        .post("ada", &staging.points(), supply(&asset, &production_plc))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // And a staging point is not there through production's path, for any verb.
    let through = format!("{}/{point}", production.points());
    assert_eq!(
        api.send(
            Verb::Patch,
            &through,
            Some("ada"),
            Some(json!({ "name": "x" }))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.post("ada", &format!("{through}/read"), json!({}))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.send(Verb::Delete, &through, Some("ada"), None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.send(
            Verb::Delete,
            &format!("{}/{asset}", production.assets()),
            Some("ada"),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.get("ada", &production.points()).await.1["data"],
        json!([])
    );
    assert_eq!(
        api.get("ada", &production.assets()).await.1["data"],
        json!([])
    );
}

#[tokio::test]
async fn another_organization_finds_nothing_and_a_viewer_cannot_change_anything() {
    let api = api().await;
    let a = api.tenant("ada").await;
    let b = api.tenant("bob").await;
    let env = Env::new(&api, &a, "staging").await;
    let sim = device().await;
    let connection = env.connection(&api, &sim, "PLC").await;
    let asset = api
        .create("ada", &env.assets(), json!({ "name": "A" }))
        .await;
    let point = api
        .create("ada", &env.points(), supply(&asset, &connection))
        .await;

    // Bob, with Ada's exact paths.
    for (verb, path, body) in [
        (Verb::Get, env.assets(), None),
        (Verb::Get, env.points(), None),
        (Verb::Post, env.assets(), Some(json!({ "name": "x" }))),
        (
            Verb::Post,
            format!("{}/{point}/read", env.points()),
            Some(json!({})),
        ),
        (Verb::Delete, format!("{}/{asset}", env.assets()), None),
    ] {
        let (status, _) = api.send(verb, &path, Some("bob"), body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{verb:?} {path}");
    }
    // Bob's own environment, with Ada's ids.
    let own = Env::new_for(&api, &b, "bob", "staging").await;
    let (status, _) = api
        .post("bob", &format!("{}/{point}/read", own.points()), json!({}))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A viewer of the organization reads the registry but changes nothing and reads no device.
    api.member("ada", &a, "vera", Some(("viewer", org_scope(&a), None)))
        .await;
    assert_eq!(api.get("vera", &env.assets()).await.0, StatusCode::OK);
    assert_eq!(api.get("vera", &env.points()).await.0, StatusCode::OK);
    let (status, _) = api
        .send(
            Verb::Post,
            &env.assets(),
            Some("vera"),
            Some(json!({ "name": "x" })),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = api
        .send(
            Verb::Delete,
            &format!("{}/{asset}", env.assets()),
            Some("vera"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(sim.requests().is_empty());
}

impl Env {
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
        }
    }
}
