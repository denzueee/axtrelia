#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Connections through the API: what is stored, who sees it, and what a test reaches.
//! N-03 refers to docs/04-tenancy-rbac.md.

mod common;

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::{HeaderMap, StatusCode as StubStatus, Uri};
use axum::routing::any;
use common::{Api, Tenant, org_scope};
use control_api::access::Verb;
use reqwest::StatusCode;
use serde_json::{Value, json};

const TOKEN: &str = "tok-very-secret-123456";

/// A target that answers 200 on `/ok`, late on `/slow` and 401 elsewhere, and keeps the tokens it was sent.
struct Stub {
    base: String,
    authorization: Arc<Mutex<Vec<String>>>,
}

async fn stub() -> Stub {
    let authorization: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = authorization.clone();
    let app = Router::new().fallback(any(async move |uri: Uri, headers: HeaderMap| {
        if let Some(value) = headers.get("authorization") {
            seen.lock()
                .unwrap()
                .push(value.to_str().unwrap().to_string());
        }
        if uri.path().ends_with("/slow") {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        if uri.path().ends_with("/ok") {
            (StubStatus::OK, "{}")
        } else {
            (StubStatus::UNAUTHORIZED, "{}")
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub {
        base,
        authorization,
    }
}

async fn api() -> Api {
    Api::start_with(|state| {
        state
            .with_keyring(common::test_keyring())
            .with_private_egress(true)
    })
    .await
}

/// Creates an environment and returns the path of its connections.
async fn connections(api: &Api, t: &Tenant, name: &str, kind: &str) -> String {
    let environments = format!(
        "/organizations/{}/projects/{}/environments",
        t.org, t.project
    );
    let env = api
        .create("ada", &environments, json!({ "name": name, "kind": kind }))
        .await;
    format!("{environments}/{env}/connections")
}

fn bearer(name: &str, base: &str) -> Value {
    json!({
        "name": name,
        "connector_id": "rest",
        "config": { "base_url": base, "auth_type": "bearer", "health_path": "/ok" },
        "credentials": { "token": TOKEN },
    })
}

async fn patch(api: &Api, subject: &str, path: &str, body: Value) -> (StatusCode, Value) {
    api.send(Verb::Patch, path, Some(subject), Some(body)).await
}

async fn grant(api: &Api, t: &Tenant, subject: &str, role: &str) {
    api.member("ada", t, subject, Some((role, org_scope(t), None)))
        .await;
}

#[tokio::test]
async fn a_secret_is_stored_and_never_returned_or_recorded() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let stub = stub().await;

    let (status, created) = api.post("ada", &path, bearer("CRM", &stub.base)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let data = &created["data"];
    let id = data["id"].as_str().unwrap();
    assert!(id.starts_with("conn_"));
    assert_eq!(data["connector_id"], "rest");
    assert_eq!(data["writes"], false);
    assert_eq!(data["credentials"][0]["name"], "token");
    assert_eq!(data["credentials"][0]["version"], 1);
    assert!(data["credentials"][0]["updated_at"].is_string());

    let (_, one) = api.get("ada", &format!("{path}/{id}")).await;
    let (_, all) = api.get("ada", &path).await;
    assert_eq!(all["data"][0]["id"], id);
    for body in [&created, &one, &all] {
        assert!(!body.to_string().contains(TOKEN), "{body}");
    }
    let records: Vec<String> =
        sqlx::query_scalar("SELECT coalesce(detail::text, '') FROM audit_log")
            .fetch_all(&api.db.admin)
            .await
            .unwrap();
    assert!(records.iter().all(|r| !r.contains(TOKEN)));
}

#[tokio::test]
async fn n03_a_viewer_reads_a_connection_without_its_secret_fields() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let id = api
        .create("ada", &path, bearer("CRM", "https://crm.invalid"))
        .await;
    grant(&api, &t, "vera", "viewer").await;

    for path in [format!("{path}/{id}"), path.clone()] {
        let (status, body) = api.get("vera", &path).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let text = body.to_string();
        assert!(!text.contains("credentials"), "{text}");
        assert!(!text.contains(TOKEN), "{text}");
    }
}

#[tokio::test]
async fn storing_a_secret_needs_its_own_permission() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    // An organization admin manages connections but not secrets.
    grant(&api, &t, "adam", "organization_admin").await;

    let (status, _) = api
        .post("adam", &path, bearer("CRM", "https://crm.invalid"))
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let plain = json!({
        "name": "Open",
        "connector_id": "rest",
        "config": { "base_url": "https://open.invalid" },
    });
    let id = api.create("adam", &path, plain).await;
    let one = format!("{path}/{id}");
    let (status, _) = patch(&api, "adam", &one, json!({ "credentials": {} })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, body) = patch(&api, "adam", &one, json!({ "name": "Renamed" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let refused: Vec<(String, String)> = sqlx::query_as(
        "SELECT resource_type, detail->>'permission' FROM audit_log
          WHERE action = 'authorization.denied'",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    let expected = ("environment".to_string(), "secret.manage".to_string());
    assert_eq!(refused, [expected.clone(), expected]);
}

#[tokio::test]
async fn a_developer_changes_connections_outside_production_only() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let staging = connections(&api, &t, "test", "staging").await;
    let production = connections(&api, &t, "live", "production").await;
    let id = api
        .create("ada", &production, bearer("CRM", "https://crm.invalid"))
        .await;
    grant(&api, &t, "dev", "integration_developer").await;

    let body = bearer("Mine", "https://crm.invalid");
    let (status, response) = api.post("dev", &staging, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{response}");
    assert_eq!(
        api.post("dev", &production, body).await.0,
        StatusCode::FORBIDDEN
    );
    let one = format!("{production}/{id}");
    assert_eq!(api.get("dev", &one).await.0, StatusCode::OK);
    assert_eq!(
        patch(&api, "dev", &one, json!({ "name": "x" })).await.0,
        StatusCode::FORBIDDEN
    );
    for (verb, path) in [
        (Verb::Delete, one.clone()),
        (Verb::Post, format!("{one}/test")),
    ] {
        let (status, _) = api.send(verb, &path, Some("dev"), None).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
}

#[tokio::test]
async fn new_settings_need_the_credentials_again() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let id = api
        .create("ada", &path, bearer("CRM", "https://crm.invalid"))
        .await;
    let one = format!("{path}/{id}");
    let moved = json!({ "base_url": "https://elsewhere.invalid", "auth_type": "bearer" });

    // Otherwise the stored token could be sent to whatever address is put here.
    let (status, body) = patch(&api, "ada", &one, json!({ "config": moved })).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"]["details"][0]["field"], "credentials");
    let (_, unchanged) = api.get("ada", &one).await;
    assert_eq!(
        unchanged["data"]["config"]["base_url"],
        "https://crm.invalid"
    );

    let (status, body) = patch(
        &api,
        "ada",
        &one,
        json!({ "config": moved, "credentials": { "token": "tok-another-123456" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["config"], moved);
    assert_eq!(body["data"]["credentials"][0]["version"], 2);

    let (status, body) = patch(
        &api,
        "ada",
        &one,
        json!({ "name": "Renamed", "writes": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["name"], "Renamed");
    assert_eq!(body["data"]["writes"], true);
    assert_eq!(body["data"]["credentials"][0]["version"], 2);

    let (status, _) = api.send(Verb::Delete, &one, Some("ada"), None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(api.get("ada", &one).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn settings_are_checked_against_the_connector() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let id = api
        .create("ada", &path, bearer("CRM", "https://crm.invalid"))
        .await;

    let good = json!({ "base_url": "https://crm.invalid" });
    let cases = [
        (
            json!({ "name": "a", "connector_id": "fax", "config": good }),
            "connector_id",
        ),
        (
            json!({ "name": "a", "connector_id": "rest", "config": {} }),
            "config",
        ),
        (
            json!({ "name": "a", "connector_id": "rest", "config": {
                "base_url": "https://crm.invalid", "auth_type": "bearer" } }),
            "token",
        ),
        (
            json!({ "name": "a", "connector_id": "rest", "config": good,
                "credentials": { "password": "not-wanted-123" } }),
            "password",
        ),
        (
            json!({ "name": " ", "connector_id": "rest", "config": good }),
            "name",
        ),
    ];
    for (body, field) in cases {
        let (status, response) = api.post("ada", &path, body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {response}"
        );
        let named = response["error"]["details"].to_string();
        assert!(named.contains(field), "{body}: {response}");
    }
    let (status, _) = api
        .post("ada", &path, bearer("CRM", "https://crm.invalid"))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, response) = patch(
        &api,
        "ada",
        &format!("{path}/{id}"),
        json!({ "config": { "base_url": "ftp://crm.invalid" }, "credentials": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM connections")
        .fetch_one(&api.db.admin)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn a_connection_is_reached_only_through_its_own_environment() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let staging = connections(&api, &t, "test", "staging").await;
    let production = connections(&api, &t, "live", "production").await;
    let id = api
        .create("ada", &staging, bearer("CRM", "https://crm.invalid"))
        .await;

    let wrong = format!("{production}/{id}");
    assert_eq!(api.get("ada", &wrong).await.0, StatusCode::NOT_FOUND);
    for (verb, path) in [
        (Verb::Delete, wrong.clone()),
        (Verb::Post, format!("{wrong}/test")),
    ] {
        let (status, _) = api.send(verb, &path, Some("ada"), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
    }
    // An environment under a project it does not belong to.
    let other = api
        .create(
            "ada",
            &format!("/organizations/{}/workspaces/{}/projects", t.org, t.ws),
            json!({ "name": "Other" }),
        )
        .await;
    let crossed = staging.replace(&t.project, &other);
    assert_eq!(api.get("ada", &crossed).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_test_reaches_the_target_and_says_what_failed() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let stub = stub().await;
    let id = api.create("ada", &path, bearer("CRM", &stub.base)).await;

    let (status, body) = api
        .send(Verb::Post, &format!("{path}/{id}/test"), Some("ada"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["ok"], true, "{body}");
    assert_eq!(body["data"]["error_class"], Value::Null);
    assert_eq!(
        stub.authorization.lock().unwrap().as_slice(),
        [format!("Bearer {TOKEN}")]
    );

    // A draft never borrows the stored token.
    let draft = json!({
        "connector_id": "rest",
        "config": { "base_url": stub.base, "auth_type": "bearer" },
    });
    let test = format!("{path}/test");
    let (status, _) = api.post("ada", &test, draft).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);

    let draft = json!({
        "connector_id": "rest",
        "config": { "base_url": stub.base, "auth_type": "bearer", "health_path": "/private" },
        "credentials": { "token": "tok-typed-just-now" },
    });
    let (status, body) = api.post("ada", &test, draft).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["ok"], false);
    assert_eq!(body["data"]["error_class"], "authentication");
    assert_eq!(body["data"]["status"], 401);
    assert_eq!(body["data"]["retryable"], false);
    assert!(!body.to_string().contains("tok-typed-just-now"));

    let records: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT resource_type, outcome, detail::text FROM audit_log
          WHERE action = 'connection.test' ORDER BY at",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(records.len(), 2, "a refused draft reached nothing");
    assert_eq!(
        (records[0].0.as_str(), records[0].1.as_str()),
        ("connection", "allowed")
    );
    assert_eq!(
        (records[1].0.as_str(), records[1].1.as_str()),
        ("environment", "failed")
    );
    assert!(records[1].2.contains(&stub.base));
    assert!(records.iter().all(|r| !r.2.contains("tok-")));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM connections")
        .fetch_one(&api.db.admin)
        .await
        .unwrap();
    assert_eq!(count, 1, "a draft test stores nothing");
}

#[tokio::test]
async fn settings_the_database_cannot_hold_reach_nothing() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let stub = stub().await;

    // A URL parser drops a trailing NUL, so the request would go out and then not be recorded.
    let mut body = bearer("CRM", &format!("{}/\u{0}", stub.base));
    let (status, response) = api.post("ada", &format!("{path}/test"), body.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
    assert!(stub.authorization.lock().unwrap().is_empty());
    let (status, response) = api.post("ada", &path, body.clone()).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");

    // Anywhere in the settings, whatever the connector checks itself.
    body["config"] = json!({ "base_url": stub.base, "headers": { "X-\u{0}": "v" } });
    let (status, response) = api.post("ada", &format!("{path}/test"), body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
}

#[tokio::test]
async fn a_test_is_recorded_when_the_caller_hangs_up() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let stub = stub().await;
    let draft = json!({
        "connector_id": "rest",
        "config": { "base_url": stub.base, "auth_type": "bearer", "health_path": "/slow" },
        "credentials": { "token": TOKEN },
    });

    let gone = api
        .client
        .post(format!("{}{path}/test", api.base))
        .bearer_auth(api.idp.token("ada", "ada"))
        .json(&draft)
        .timeout(std::time::Duration::from_millis(500))
        .send()
        .await;
    assert!(gone.unwrap_err().is_timeout());
    assert_eq!(stub.authorization.lock().unwrap().len(), 1, "already sent");

    let mut recorded = 0_i64;
    for _ in 0..50 {
        recorded =
            sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action = 'connection.test'")
                .fetch_one(&api.db.admin)
                .await
                .unwrap();
        if recorded > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(recorded, 1);
}

#[tokio::test]
async fn without_private_egress_credentials_do_not_travel_in_clear_text() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let stub = stub().await;
    let id = api.create("ada", &path, bearer("CRM", &stub.base)).await;

    let (status, body) = api
        .send(Verb::Post, &format!("{path}/{id}/test"), Some("ada"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["error_class"], "tls", "{body}");
    assert!(stub.authorization.lock().unwrap().is_empty());
}

#[tokio::test]
async fn without_a_key_file_nothing_is_stored() {
    let api = Api::start_with(|state| state).await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let (status, body) = api
        .post("ada", &path, bearer("CRM", "https://crm.invalid"))
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(api.get("ada", &path).await.1["data"], json!([]));
}

#[tokio::test]
async fn a_modbus_device_is_connected_and_tested_through_the_api() {
    let api = api().await;
    let t = api.tenant("ada").await;
    let path = connections(&api, &t, "test", "staging").await;
    let sim = modbus_sim::Simulator::start(1).await.unwrap();
    let config = json!({ "host": "127.0.0.1", "port": sim.port(), "timeout_ms": 300 });
    let body = json!({ "name": "Chiller", "connector_id": "modbus-tcp", "config": config });

    // Settings that were not saved are tested first, then saved.
    let (status, result) = api.post("ada", &format!("{path}/test"), body.clone()).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["ok"], true, "{result}");
    let (status, created) = api.post("ada", &path, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["data"]["id"].as_str().unwrap();
    assert_eq!(created["data"]["writes"], false);

    // A silent device is a failed test, not a failed request.
    sim.fault(modbus_sim::Fault::Silent);
    let (status, result) = api
        .post("ada", &format!("{path}/{id}/test"), json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["data"]["ok"], false);
    assert_eq!(result["data"]["error_class"], "timeout");

    // The device is never written to, however the test went.
    assert!(sim.requests().iter().all(|seen| seen.function <= 4));

    // There is nothing to sign in to, so a credential is refused.
    let mut with_secret = body.clone();
    with_secret["credentials"] = json!({ "password": "not-used" });
    let (status, _) = api.post("ada", &path, with_secret).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    // An address that is never reachable is refused when the settings are saved.
    let mut metadata = body;
    metadata["config"]["host"] = json!("169.254.169.254");
    let (status, _) = api.post("ada", &path, metadata).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}
