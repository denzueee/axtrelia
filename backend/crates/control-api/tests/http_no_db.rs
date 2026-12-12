#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! HTTP-level tests that need no database: the pool connects lazily and is never used.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use control_api::{AppState, router};
use http_body_util::BodyExt;
use serde_json::Value;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

/// Accepts nothing: these tests only exercise paths that are refused before the database.
struct RefuseAll;

impl auth::Authenticator for RefuseAll {
    fn verify(&self, _token: &str) -> Result<auth::Identity, auth::AuthError> {
        Err(auth::AuthError::Invalid)
    }
}

fn state(pool: sqlx::PgPool) -> AppState {
    AppState::new(pool, Arc::new(RefuseAll))
}

fn app() -> axum::Router {
    let pool = PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    router(state(pool))
}

async fn call(req: Request<Body>) -> (StatusCode, axum::http::HeaderMap, Value) {
    let res = app().oneshot(req).await.unwrap();
    let (parts, body) = res.into_parts();
    let bytes = body.collect().await.unwrap().to_bytes();
    (
        parts.status,
        parts.headers,
        serde_json::from_slice(&bytes).unwrap(),
    )
}

fn get(path: &str) -> Request<Body> {
    Request::builder().uri(path).body(Body::empty()).unwrap()
}

#[tokio::test]
async fn healthz_returns_the_success_envelope_with_a_request_id() {
    let (status, headers, body) = call(get("/healthz")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"]["status"], "ok");
    let id = body["meta"]["request_id"].as_str().unwrap();
    assert!(id.starts_with("req_"));
    assert_eq!(headers["x-request-id"], id);
}

#[tokio::test]
async fn unknown_routes_return_the_error_envelope() {
    let (status, _, body) = call(get("/nope")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "NOT_FOUND");
    assert!(
        body["error"]["request_id"]
            .as_str()
            .unwrap()
            .starts_with("req_")
    );
}

#[tokio::test]
async fn a_plain_client_request_id_is_kept() {
    let req = Request::builder()
        .uri("/healthz")
        .header("x-request-id", "client-123")
        .body(Body::empty())
        .unwrap();
    let (_, headers, body) = call(req).await;
    assert_eq!(headers["x-request-id"], "client-123");
    assert_eq!(body["meta"]["request_id"], "client-123");
}

#[tokio::test]
async fn an_unsafe_client_request_id_is_replaced() {
    let req = Request::builder()
        .uri("/healthz")
        .header("x-request-id", "bad id with spaces")
        .body(Body::empty())
        .unwrap();
    let (_, headers, _) = call(req).await;
    assert!(
        headers["x-request-id"]
            .to_str()
            .unwrap()
            .starts_with("req_")
    );
}

#[tokio::test]
async fn readiness_fails_closed_when_the_database_is_unreachable() {
    let (status, _, body) = call(get("/readyz")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "SERVICE_UNAVAILABLE");
    let text = body.to_string();
    assert!(
        !text.contains("127.0.0.1"),
        "connection details must not leak: {text}"
    );
}

#[tokio::test]
async fn readiness_answers_within_its_timeout_when_the_database_hangs() {
    // A server that accepts connections and never speaks: the probe would wait forever.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    let pool = PgPoolOptions::new()
        .acquire_timeout(std::time::Duration::from_secs(30))
        .connect_lazy(&format!("postgres://u@{addr}/db"))
        .unwrap();
    let state = state(pool).with_ready_timeout(std::time::Duration::from_millis(300));

    let started = std::time::Instant::now();
    let res = router(state).oneshot(get("/readyz")).await.unwrap();
    assert_eq!(res.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[tokio::test]
async fn protected_routes_refuse_requests_without_valid_credentials() {
    let header_cases: [Option<&str>; 5] = [
        None,
        Some("Basic dXNlcjpwYXNz"),
        Some("Bearer"),
        Some("Bearer not-a-jwt"),
        Some("Bearer a.b.c"),
    ];
    for header in header_cases {
        let mut builder = Request::builder().uri("/api/v1/me");
        if let Some(value) = header {
            builder = builder.header("authorization", value);
        }
        let res = app()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED, "header {header:?}");
        assert_eq!(res.headers()["www-authenticate"], "Bearer");
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["error"]["code"], "UNAUTHENTICATED");
        assert!(body["error"]["request_id"].as_str().is_some());
    }
}

#[tokio::test]
async fn a_non_ascii_authorization_header_is_refused_not_crashed_on() {
    let req = Request::builder()
        .uri("/api/v1/me")
        .header(
            "authorization",
            axum::http::HeaderValue::from_bytes(b"Bearer \xff\xfe").unwrap(),
        )
        .body(Body::empty())
        .unwrap();
    let res = app().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
