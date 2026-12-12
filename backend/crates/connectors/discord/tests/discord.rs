#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The Discord provider against a stand-in for a channel webhook, through the host calls a
//! workflow uses.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, RawQuery, State};
use axum::http::{Method, StatusCode};
use axum::routing::any;
use axum::{Json, Router, response::IntoResponse};
use connector_discord::DiscordConnector;
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::testkit::{Fixture, check};
use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Health, OpCtx, Secrets, Session,
    WriteAccess,
};
use serde_json::{Value, json};
use shared_kernel::{OrganizationId, TenantContext};
use tokio::time::Instant;

const ID: &str = "1234567890123456789";
/// The token part of a webhook URL says what the stand-in does.
const GOOD: &str = "good_token_0123456789_abcdefghij";

type Log = Arc<Mutex<Vec<(String, String, Option<String>, Value)>>>;

async fn webhook(
    State(log): State<Log>,
    method: Method,
    Path((id, token)): Path<(String, String)>,
    RawQuery(query): RawQuery,
    body: Option<Json<Value>>,
) -> impl IntoResponse {
    let body = body.map_or(Value::Null, |Json(v)| v);
    log.lock()
        .unwrap()
        .push((method.to_string(), token.clone(), query, body.clone()));
    let status = match token.split('_').next().unwrap_or_default() {
        "good" => 200,
        "bad" => 400,
        "gone" => 404,
        "denied" => 403,
        "slow" => 429,
        "boom" => 502,
        "empty" => 204,
        _ => 401,
    };
    let answer = match (status, method.as_str()) {
        (200, "GET") => json!({ "id": id, "type": 1, "name": "alerts" }),
        (200, _) => json!({ "id": "998877665544332211", "content": body["content"] }),
        _ => json!({ "message": "Unknown Webhook", "code": 10015, "retry_after": 1.5 }),
    };
    (StatusCode::from_u16(status).unwrap(), Json(answer))
}

struct Stub {
    host: String,
    log: Log,
}

async fn stub() -> Stub {
    let log = Log::default();
    let app = Router::new()
        .route("/api/webhooks/{id}/{token}", any(webhook))
        .with_state(Arc::clone(&log));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { host, log }
}

fn connector(stub: &Stub) -> DiscordConnector {
    DiscordConnector::new()
        .unwrap()
        .at(&stub.host, [IpAddr::from([127, 0, 0, 1])])
}

fn url(token: &str) -> String {
    format!("https://discord.com/api/webhooks/{ID}/{token}")
}

fn tenant() -> TenantContext {
    TenantContext::from_authenticated(OrganizationId::new())
}

fn ctx(writes: WriteAccess) -> OpCtx {
    let mut ctx = OpCtx::new(tenant(), Instant::now() + Duration::from_secs(5));
    ctx.writes = writes;
    ctx
}

async fn open(stub: &Stub, token: &str, config: Value) -> Result<Box<dyn Session>, ConnectFailure> {
    let connect = ConnectCtx {
        tenant: tenant(),
        secrets: Secrets::new().with("webhook_url", url(token)),
        egress: Egress::Public,
    };
    host::connect(&connector(stub), &ctx(WriteAccess::Denied), connect, config).await
}

async fn send(stub: &Stub, token: &str, text: &str) -> Result<Value, ConnectorError> {
    let session = open(stub, token, json!({})).await.unwrap();
    host::execute(
        connector(stub).manifest(),
        session.as_ref(),
        &ctx(WriteAccess::Allowed),
        "send_message",
        json!({ "text": text, "idempotency_key": "exe_1:notify" }),
    )
    .await
}

fn bad(token: &str) -> String {
    format!("{token}_{}", "x".repeat(24))
}

#[tokio::test]
async fn passes_the_conformance_suite() {
    let stub = stub().await;
    let fixture = Fixture {
        config: json!({}),
        secrets: Secrets::new().with("webhook_url", url(GOOD)),
        egress: Egress::Public,
        operations: vec![],
        writes: vec![(
            "send_message",
            json!({ "text": "hello", "idempotency_key": "k-1" }),
        )],
    };
    assert_eq!(check(&connector(&stub), &fixture).await, Ok(()));
}

#[tokio::test]
async fn posts_the_text_to_the_channel_without_pinging_anyone() {
    let stub = stub().await;
    let text = "@everyone <@&123456789012345678> Supply 24.5 degC";

    let sent = send(&stub, GOOD, text).await.unwrap();

    assert_eq!(sent, json!({ "message_id": "998877665544332211" }));
    let log = stub.log.lock().unwrap().clone();
    assert_eq!(log.len(), 1);
    assert_eq!((log[0].0.as_str(), log[0].1.as_str()), ("POST", GOOD));
    assert_eq!(log[0].2.as_deref(), Some("wait=true"));
    // Nothing may be pinged, whatever the text says.
    assert_eq!(
        log[0].3,
        json!({ "content": text, "allowed_mentions": { "parse": [] } })
    );
}

#[tokio::test]
async fn the_name_shown_is_sent_when_one_is_set() {
    let stub = stub().await;
    let session = open(&stub, GOOD, json!({ "username": "Plant alerts" }))
        .await
        .unwrap();
    host::execute(
        connector(&stub).manifest(),
        session.as_ref(),
        &ctx(WriteAccess::Allowed),
        "send_message",
        json!({ "text": "hi" }),
    )
    .await
    .unwrap();
    assert_eq!(stub.log.lock().unwrap()[0].3["username"], "Plant alerts");
}

#[tokio::test]
async fn each_refusal_is_told_apart_and_only_the_temporary_ones_are_retried() {
    let stub = stub().await;
    for (token, class, retryable, status) in [
        ("bad", ErrorClass::Protocol, false, 400),
        ("gone", ErrorClass::Authentication, false, 404),
        ("denied", ErrorClass::Authorization, false, 403),
        ("slow", ErrorClass::RateLimited, true, 429),
        ("boom", ErrorClass::Protocol, true, 502),
        ("nope", ErrorClass::Authentication, false, 401),
        ("empty", ErrorClass::Protocol, false, 204),
    ] {
        let error = send(&stub, &bad(token), "hi").await.unwrap_err();
        assert_eq!(
            (error.class, error.retryable, error.status),
            (class, retryable, Some(status)),
            "{token}: {error}"
        );
    }
}

#[tokio::test]
async fn nothing_discord_says_or_the_webhook_appears_in_an_error() {
    let stub = stub().await;
    for token in ["bad", "gone", "denied", "slow", "boom"] {
        let secret = bad(token);
        let error = send(&stub, &secret, "hi").await.unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(&secret) && !shown.contains(ID), "{shown}");
        assert!(
            !shown.contains("Unknown Webhook") && !shown.contains("1.5"),
            "{shown}"
        );
    }
}

#[tokio::test]
async fn the_webhook_is_checked_by_reading_it_and_nothing_is_posted() {
    let stub = stub().await;
    let session = open(&stub, GOOD, json!({})).await.unwrap();
    assert_eq!(
        host::health(session.as_ref(), &ctx(WriteAccess::Denied)).await,
        Health::Healthy
    );
    let log = stub.log.lock().unwrap().clone();
    assert_eq!(
        log.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(),
        ["GET"]
    );

    let session = open(&stub, &bad("gone"), json!({})).await.unwrap();
    let Health::Unhealthy(error) = host::health(session.as_ref(), &ctx(WriteAccess::Denied)).await
    else {
        panic!("a deleted webhook is healthy");
    };
    assert_eq!(error.class, ErrorClass::Authentication);
}

#[tokio::test]
async fn only_a_discord_webhook_address_is_accepted() {
    let stub = stub().await;
    let connector = connector(&stub);
    let token = "abcdefghijklmnopqrstuvwxyz_-0123";
    for ok in [
        format!("https://discord.com/api/webhooks/{ID}/{token}"),
        format!("https://discordapp.com/api/webhooks/{ID}/{token}"),
        format!("https://canary.discord.com/api/v10/webhooks/{ID}/{token}"),
    ] {
        let secrets = Secrets::new().with("webhook_url", ok.clone());
        assert!(connector.validate(&json!({}), &secrets).is_ok(), "{ok}");
    }
    for refused in [
        String::new(),
        format!("http://discord.com/api/webhooks/{ID}/{token}"),
        format!("https://discord.com.evil.example/api/webhooks/{ID}/{token}"),
        format!("https://evil.example/https://discord.com/api/webhooks/{ID}/{token}"),
        format!("https://user@discord.com/api/webhooks/{ID}/{token}"),
        format!("https://discord.com:8443/api/webhooks/{ID}/{token}"),
        format!("https://discord.com/api/webhooks/{ID}/{token}?x=1"),
        format!("https://discord.com/api/webhooks/{ID}/{token}/github"),
        "https://127.0.0.1/api/webhooks/1234567890123456789/abcdefghijklmnopqrstuvwxyz".into(),
        format!("https://discord.com/api/webhooks/abc/{token}"),
        format!("https://discord.com/api/webhooks/{ID}/short"),
    ] {
        let secrets = Secrets::new().with("webhook_url", refused.clone());
        assert!(
            connector.validate(&json!({}), &secrets).is_err(),
            "{refused}"
        );
    }
    assert!(connector.validate(&json!({}), &Secrets::new()).is_err());
    assert!(
        connector
            .validate(
                &json!({ "username": "x".repeat(81) }),
                &Secrets::new().with("webhook_url", url(GOOD))
            )
            .is_err()
    );
    assert!(stub.log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_message_must_have_text_within_discords_limit() {
    let stub = stub().await;
    assert!(send(&stub, GOOD, &"a".repeat(2000)).await.is_ok());
    assert!(send(&stub, GOOD, &"é".repeat(2000)).await.is_ok());
    for text in [String::new(), "a".repeat(2001)] {
        let error = send(&stub, GOOD, &text).await.unwrap_err();
        assert_eq!(error.class, ErrorClass::Schema);
    }
    assert_eq!(stub.log.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_connection_that_may_not_write_cannot_send() {
    let stub = stub().await;
    let session = open(&stub, GOOD, json!({})).await.unwrap();
    let error = host::execute(
        connector(&stub).manifest(),
        session.as_ref(),
        &ctx(WriteAccess::Denied),
        "send_message",
        json!({ "text": "hi" }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.class, ErrorClass::Authorization);
    assert!(stub.log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_unreachable_discord_is_temporary_and_a_private_address_is_refused() {
    let gone = Stub {
        host: "http://127.0.0.1:9".into(),
        log: Log::default(),
    };
    let error = send(&gone, GOOD, "hi").await.unwrap_err();
    assert_eq!((error.class, error.retryable), (ErrorClass::Network, true));

    // The same stub, when the operator did not open loopback.
    let stub = stub().await;
    let closed = DiscordConnector::new().unwrap().at(&stub.host, []);
    let session = host::connect(
        &closed,
        &ctx(WriteAccess::Denied),
        ConnectCtx {
            tenant: tenant(),
            secrets: Secrets::new().with("webhook_url", url(GOOD)),
            egress: Egress::Public,
        },
        json!({}),
    )
    .await
    .unwrap();
    let error = host::execute(
        closed.manifest(),
        session.as_ref(),
        &ctx(WriteAccess::Allowed),
        "send_message",
        json!({ "text": "hi" }),
    )
    .await
    .unwrap_err();
    assert_eq!((error.class, error.retryable), (ErrorClass::Network, false));
    assert!(stub.log.lock().unwrap().is_empty());
}
