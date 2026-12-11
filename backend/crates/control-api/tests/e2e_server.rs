#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! End-to-end: a real server on a real socket, a real database, a real HTTP client.

mod common;

use common::TestDb;
use control_api::{AppState, router};
use serde_json::Value;

async fn spawn(state: AppState) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
    format!("http://{addr}")
}

#[tokio::test]
async fn server_reports_live_and_ready_against_a_real_database() {
    let db = TestDb::start().await;
    let base = spawn(AppState {
        pool: db.app.clone(),
    })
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
    let base = spawn(AppState {
        pool: db.app.clone(),
    })
    .await;
    db.app.close().await;

    let ready = reqwest::get(format!("{base}/readyz")).await.unwrap();
    assert_eq!(ready.status(), 503);
    let body: Value = ready.json().await.unwrap();
    assert_eq!(body["error"]["code"], "SERVICE_UNAVAILABLE");

    let live = reqwest::get(format!("{base}/healthz")).await.unwrap();
    assert_eq!(live.status(), 200);
}
