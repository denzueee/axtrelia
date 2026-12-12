#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! End-to-end: a real server on a real socket, a real database, a real HTTP client.

use control_api::{AppState, router};
use serde_json::Value;
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{OrganizationId, TenantContext};
use tenancy::{organizations, users};
use test_support::TestDb;
use test_support::idp::TestIdp;

async fn spawn(state: AppState) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn server_reports_live_and_ready_against_a_real_database() {
    let db = TestDb::start().await;
    let base = spawn(AppState::new(
        db.app.clone(),
        TestIdp::new().authenticator(),
    ))
    .await;

    let live: Value = reqwest::get(format!("{base}/healthz"))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(live["data"]["status"], "ok");

    let res = reqwest::get(format!("{base}/readyz")).await.unwrap();
    assert_eq!(res.status(), 200);
    let ready: Value = res.json().await.unwrap();
    assert_eq!(ready["data"]["status"], "ready");
}

#[tokio::test]
async fn readiness_turns_unavailable_when_the_database_goes_away_and_liveness_stays_up() {
    let db = TestDb::start().await;
    let base = spawn(AppState::new(
        db.app.clone(),
        TestIdp::new().authenticator(),
    ))
    .await;
    db.app.close().await;

    let ready = reqwest::get(format!("{base}/readyz")).await.unwrap();
    assert_eq!(ready.status(), 503);
    let body: Value = ready.json().await.unwrap();
    assert_eq!(body["error"]["code"], "SERVICE_UNAVAILABLE");

    let live = reqwest::get(format!("{base}/healthz")).await.unwrap();
    assert_eq!(live.status(), 200);
}

fn get_me(client: &reqwest::Client, base: &str, token: Option<&str>) -> reqwest::RequestBuilder {
    let request = client.get(format!("{base}/api/v1/me"));
    match token {
        Some(t) => request.bearer_auth(t),
        None => request,
    }
}

#[tokio::test]
async fn me_creates_the_user_on_first_sight_and_reuses_it_afterwards() {
    let db = TestDb::start().await;
    let idp = TestIdp::new();
    let base = spawn(AppState::new(db.app.clone(), idp.authenticator())).await;
    let client = reqwest::Client::new();
    let token = idp.token("sub-ada", "Ada Lovelace");

    let first: Value = get_me(&client, &base, Some(&token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first["data"]["user"]["display_name"], "Ada Lovelace");
    assert_eq!(first["data"]["memberships"], serde_json::json!([]));

    let second: Value = get_me(&client, &base, Some(&token))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(first["data"]["user"]["id"], second["data"]["user"]["id"]);
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&db.admin)
        .await
        .unwrap();
    assert_eq!(users, 1);
}

#[tokio::test]
async fn me_lists_only_the_callers_own_memberships() {
    let db = TestDb::start().await;
    let idp = TestIdp::new();
    let base = spawn(AppState::new(db.app.clone(), idp.authenticator())).await;
    let client = reqwest::Client::new();

    // Two people each create an organization through the persistence layer.
    let mut ids = Vec::new();
    for subject in ["sub-ada", "sub-bob"] {
        let mut tx = begin(&db.app, &RlsContext::subject(subject)).await.unwrap();
        let user = users::find_or_create(&mut tx, subject, Some(subject))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let org = OrganizationId::new();
        let ctx = RlsContext::member(subject, user.id.0, TenantContext::from_authenticated(org));
        let mut tx = begin(&db.app, &ctx).await.unwrap();
        organizations::create(&mut tx, org, user.id, subject, None)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        ids.push((subject, org));
    }

    let body: Value = get_me(&client, &base, Some(&idp.token("sub-ada", "Ada")))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let list = body["data"]["memberships"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["organization_id"], ids[0].1.public());
    assert_eq!(list[0]["status"], "active");
    let text = body.to_string();
    assert!(
        !text.contains(&ids[1].1.public()),
        "another organization leaked"
    );
}

#[tokio::test]
async fn me_refuses_missing_expired_and_foreign_tokens() {
    let db = TestDb::start().await;
    let idp = TestIdp::new();
    let base = spawn(AppState::new(db.app.clone(), idp.authenticator())).await;
    let client = reqwest::Client::new();

    let expired = idp.token_with(serde_json::json!({
        "sub": "s", "iss": test_support::idp::ISSUER, "aud": test_support::idp::AUDIENCE,
        "exp": jsonwebtoken::get_current_timestamp() - 3600,
    }));
    let foreign = TestIdp::new().token("sub-ada", "Ada");
    let wrong_audience = idp.token_with(serde_json::json!({
        "sub": "s", "iss": test_support::idp::ISSUER, "aud": "someone-else",
        "exp": jsonwebtoken::get_current_timestamp() + 300,
    }));
    for token in [
        None,
        Some(expired.as_str()),
        Some(foreign.as_str()),
        Some(wrong_audience.as_str()),
    ] {
        let res = get_me(&client, &base, token).send().await.unwrap();
        assert_eq!(res.status(), 401);
    }
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&db.admin)
        .await
        .unwrap();
    assert_eq!(users, 0, "a refused token must not create a user");
}

#[tokio::test]
async fn a_member_reads_the_connector_catalogue() {
    let db = TestDb::start().await;
    let idp = TestIdp::new();
    let state = AppState::new(db.app.clone(), idp.authenticator())
        .with_connectors(control_api::registry::connectors().unwrap());
    let base = spawn(state).await;
    let client = reqwest::Client::new();
    let token = idp.token("sub-ada", "Ada Lovelace");

    let org: Value = client
        .post(format!("{base}/api/v1/organizations"))
        .bearer_auth(&token)
        .json(&serde_json::json!({ "name": "Plant" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let url = format!(
        "{base}/api/v1/organizations/{}/connectors",
        org["data"]["id"].as_str().unwrap()
    );
    let catalogue: Value = client
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let rest = catalogue["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connector| connector["id"] == "rest")
        .expect("the REST connector is listed");
    assert_eq!(rest["operations"][0]["id"], "get");
    // Enough to draw the form, with the secret fields marked.
    assert_eq!(rest["config_schema"]["required"][0], "base_url");
    assert_eq!(rest["auth_schema"]["properties"]["token"]["x-secret"], true);
    assert_eq!(rest["ui_schema"]["order"]["config"][0], "base_url");
}

#[test]
fn keygen_prints_a_line_the_server_can_load() {
    let run = |args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_control-api"))
            .args(args)
            .output()
            .unwrap()
    };
    let made = run(&["keygen", "2026-12"]);
    assert!(made.status.success());
    let line = String::from_utf8(made.stdout).unwrap();
    let keyring = secrets::Keyring::parse(&line).unwrap();
    assert_eq!(keyring.current_key_id(), "2026-12");

    for args in [&["keygen"][..], &["keygen", "has space"]] {
        let refused = run(args);
        assert!(!refused.status.success(), "{args:?}");
        assert!(refused.stdout.is_empty(), "{args:?}");
    }
}
