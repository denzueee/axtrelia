#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The Telegram provider against a stand-in for the Bot API, through the host calls a workflow
//! uses.

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::post;
use axum::{Json, response::IntoResponse};
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::testkit::{Fixture, check};
use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Health, OpCtx, Secrets, Session,
    WriteAccess,
};
use connector_telegram::TelegramConnector;
use serde_json::{Value, json};
use shared_kernel::{OrganizationId, TenantContext};
use tokio::time::Instant;

const TOKEN: &str = "123456789:AAH-test_token_value_0123456789abcdef";

type Log = Arc<Mutex<Vec<(String, String, Value)>>>;

/// Answers by the chat it is asked to write to, like a Bot API with a few chats set up.
async fn bot(
    State(log): State<Log>,
    Path((token, method)): Path<(String, String)>,
    body: Option<Json<Value>>,
) -> impl IntoResponse {
    let body = body.map_or(Value::Null, |Json(v)| v);
    log.lock()
        .unwrap()
        .push((token.clone(), method.clone(), body.clone()));
    if token != format!("bot{TOKEN}") {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "ok": false, "error_code": 401, "description": "Unauthorized" })),
        );
    }
    if method == "getMe" {
        return (
            StatusCode::OK,
            Json(json!({ "ok": true, "result": { "id": 123456789, "is_bot": true } })),
        );
    }
    let chat = body["chat_id"].as_str().unwrap_or_default();
    let (status, answer) = match chat {
        "-100" => (
            200,
            json!({ "ok": true, "result": { "message_id": 77, "chat": { "id": -100 } } }),
        ),
        "-400" => (
            400,
            json!({ "ok": false, "error_code": 400, "description": "Bad Request: chat not found" }),
        ),
        "-403" => (
            403,
            json!({ "ok": false, "error_code": 403, "description": "Forbidden: bot was kicked" }),
        ),
        "-429" => (
            429,
            json!({ "ok": false, "error_code": 429, "description": "Too Many Requests: retry after 5",
                    "parameters": { "retry_after": 5 } }),
        ),
        "-500" => (
            500,
            json!({ "ok": false, "error_code": 500, "description": "boom" }),
        ),
        "-200" => (200, json!({ "ok": false })),
        "-777" => (200, json!("not an object")),
        _ => (404, json!({ "ok": false })),
    };
    (StatusCode::from_u16(status).unwrap(), Json(answer))
}

struct Stub {
    api: String,
    log: Log,
}

async fn stub() -> Stub {
    let log = Log::default();
    let app = Router::new()
        .route("/{token}/{method}", post(bot))
        .with_state(Arc::clone(&log));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { api, log }
}

fn connector(stub: &Stub) -> TelegramConnector {
    TelegramConnector::new()
        .unwrap()
        .at(&stub.api, [IpAddr::from([127, 0, 0, 1])])
}

fn tenant() -> TenantContext {
    TenantContext::from_authenticated(OrganizationId::new())
}

fn ctx(writes: WriteAccess) -> OpCtx {
    let mut ctx = OpCtx::new(tenant(), Instant::now() + Duration::from_secs(5));
    ctx.writes = writes;
    ctx
}

async fn open(stub: &Stub, chat: &str, token: &str) -> Result<Box<dyn Session>, ConnectFailure> {
    let connector = connector(stub);
    let connect = ConnectCtx {
        tenant: tenant(),
        secrets: Secrets::new().with("bot_token", token),
        egress: Egress::Public,
    };
    host::connect(
        &connector,
        &ctx(WriteAccess::Denied),
        connect,
        json!({ "chat_id": chat }),
    )
    .await
}

async fn send(stub: &Stub, chat: &str, text: &str) -> Result<Value, ConnectorError> {
    let connector = connector(stub);
    let session = open(stub, chat, TOKEN).await.unwrap();
    host::execute(
        connector.manifest(),
        session.as_ref(),
        &ctx(WriteAccess::Allowed),
        "send_message",
        json!({ "text": text, "idempotency_key": "exe_1:notify" }),
    )
    .await
}

#[tokio::test]
async fn passes_the_conformance_suite() {
    let stub = stub().await;
    let fixture = Fixture {
        config: json!({ "chat_id": "-100" }),
        secrets: Secrets::new().with("bot_token", TOKEN),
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
async fn sends_the_text_as_plain_text_to_the_chat_and_returns_the_message_id() {
    let stub = stub().await;
    let text = "Supply *24.5* <b>degC</b> [x](http://evil) _now_";

    let sent = send(&stub, "-100", text).await.unwrap();

    assert_eq!(sent, json!({ "message_id": 77 }));
    let log = stub.log.lock().unwrap().clone();
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].0, format!("bot{TOKEN}"));
    assert_eq!(log[0].1, "sendMessage");
    // No parse_mode: nothing in the text is read as markup.
    assert_eq!(
        log[0].2,
        json!({ "chat_id": "-100", "text": text, "disable_web_page_preview": true })
    );
}

#[tokio::test]
async fn each_refusal_is_told_apart_and_only_the_temporary_ones_are_retried() {
    let stub = stub().await;
    for (chat, class, retryable, status) in [
        ("-400", ErrorClass::Protocol, false, 400),
        ("-403", ErrorClass::Authorization, false, 403),
        ("-429", ErrorClass::RateLimited, true, 429),
        ("-500", ErrorClass::Protocol, true, 500),
        ("-1", ErrorClass::Authentication, false, 404),
        ("-200", ErrorClass::Protocol, false, 200),
    ] {
        let error = send(&stub, chat, "hi").await.unwrap_err();
        assert_eq!(
            (error.class, error.retryable, error.status),
            (class, retryable, Some(status)),
            "{chat}: {error}"
        );
    }
    // An answer that is not even an object is not taken for success.
    assert!(send(&stub, "-777", "hi").await.is_err());
}

#[tokio::test]
async fn nothing_telegram_says_or_the_token_appears_in_an_error() {
    let stub = stub().await;
    for chat in ["-400", "-403", "-429", "-500"] {
        let error = send(&stub, chat, "hi").await.unwrap_err();
        let shown = format!("{error} {error:?}");
        assert!(
            !shown.contains(TOKEN) && !shown.contains("AAH-test"),
            "{shown}"
        );
        for said in ["chat not found", "kicked", "retry after", "boom"] {
            assert!(!shown.contains(said), "{shown}");
        }
    }
    let wrong = "123456789:ZZZ-wrong_token_value_0123456789abcdef";
    let session = open(&stub, "-100", wrong).await.unwrap();
    let health = host::health(session.as_ref(), &ctx(WriteAccess::Denied)).await;
    let Health::Unhealthy(error) = health else {
        panic!("a wrong token is healthy");
    };
    assert_eq!(error.class, ErrorClass::Authentication);
    assert!(!format!("{error:?}").contains("ZZZ-wrong"));
}

#[tokio::test]
async fn the_token_is_checked_with_getme_and_nothing_is_sent_to_the_chat() {
    let stub = stub().await;
    let session = open(&stub, "-100", TOKEN).await.unwrap();

    let health = host::health(session.as_ref(), &ctx(WriteAccess::Denied)).await;

    assert_eq!(health, Health::Healthy);
    let log = stub.log.lock().unwrap().clone();
    assert_eq!(
        log.iter().map(|l| l.1.as_str()).collect::<Vec<_>>(),
        ["getMe"]
    );
}

#[tokio::test]
async fn settings_that_cannot_work_are_refused_before_anything_is_sent() {
    let stub = stub().await;
    let connector = connector(&stub);
    let good = Secrets::new().with("bot_token", TOKEN);
    for chat in [
        "",
        "abc",
        "@x",
        "-",
        "1 2",
        "https://t.me/x",
        &"9".repeat(40),
    ] {
        assert!(
            connector
                .validate(&json!({ "chat_id": chat }), &good)
                .is_err(),
            "{chat}"
        );
    }
    for chat in ["-1001234567890", "42", "@my_channel"] {
        assert!(
            connector
                .validate(&json!({ "chat_id": chat }), &good)
                .is_ok(),
            "{chat}"
        );
    }
    for token in [
        "",
        "nocolon",
        "12:short",
        "abc:AAH-test_token_value_0123456789abcdef",
    ] {
        let secrets = Secrets::new().with("bot_token", token);
        assert!(
            connector
                .validate(&json!({ "chat_id": "-100" }), &secrets)
                .is_err(),
            "{token}"
        );
    }
    // No token at all.
    assert!(
        connector
            .validate(&json!({ "chat_id": "-100" }), &Secrets::new())
            .is_err()
    );
    // Nothing was sent while checking.
    assert!(stub.log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_message_must_have_text_within_telegrams_limit() {
    let stub = stub().await;
    assert!(send(&stub, "-100", &"a".repeat(4096)).await.is_ok());
    for text in [String::new(), "a".repeat(4097)] {
        let error = send(&stub, "-100", &text).await.unwrap_err();
        assert_eq!(error.class, ErrorClass::Schema);
    }
    // The limit counts characters, not bytes.
    assert!(send(&stub, "-100", &"é".repeat(4096)).await.is_ok());
    assert_eq!(stub.log.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_connection_that_may_not_write_cannot_send() {
    let stub = stub().await;
    let connector = connector(&stub);
    let session = open(&stub, "-100", TOKEN).await.unwrap();

    let error = host::execute(
        connector.manifest(),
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
async fn a_telegram_that_cannot_be_reached_is_a_temporary_network_failure() {
    // Nothing listens here.
    let gone = Stub {
        api: "http://127.0.0.1:9".into(),
        log: Log::default(),
    };
    let error = send(&gone, "-100", "hi").await.unwrap_err();
    assert_eq!((error.class, error.retryable), (ErrorClass::Network, true));
}

#[tokio::test]
async fn an_address_that_is_not_public_is_refused_unless_the_operator_opened_it() {
    let stub = stub().await;
    // The same stub, but the connector was not told it may dial loopback.
    let connector = TelegramConnector::new().unwrap().at(&stub.api, []);
    let session = host::connect(
        &connector,
        &ctx(WriteAccess::Denied),
        ConnectCtx {
            tenant: tenant(),
            secrets: Secrets::new().with("bot_token", TOKEN),
            egress: Egress::Public,
        },
        json!({ "chat_id": "-100" }),
    )
    .await
    .unwrap();
    let error = host::execute(
        connector.manifest(),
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
