#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The connector against a stub CRM on loopback, through the same host calls a workflow uses.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::routing::any;
use connector_rest::RestConnector;
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::testkit::{Fixture, check};
use connector_sdk::{
    ConnectCtx, Connector, ConnectorError, Egress, ErrorClass, Health, OpCtx, Secrets, Session,
    WriteAccess,
};
use serde_json::{Value, json};
use shared_kernel::{OrganizationId, TenantContext};
use tokio::time::Instant;

#[derive(Debug, Clone)]
struct Seen {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: String,
}

type Log = Arc<Mutex<Vec<Seen>>>;

/// Answers with the status named by the path (`/status/503`), and echoes on `/echo`.
async fn handle(
    State(log): State<Log>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: String,
) -> (StatusCode, [(&'static str, &'static str); 1], String) {
    let headers: HashMap<String, String> = headers
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_str().unwrap_or_default().to_string()))
        .collect();
    log.lock().unwrap().push(Seen {
        method: method.to_string(),
        target: uri.to_string(),
        headers: headers.clone(),
        body: body.clone(),
    });
    let json_type = [("content-type", "application/json; charset=utf-8")];
    if let Some(code) = uri.path().strip_prefix("/api/status/") {
        let status = StatusCode::from_u16(code.parse().unwrap()).unwrap();
        return (status, json_type, "{}".into());
    }
    match uri.path() {
        "/api/echo" => (
            StatusCode::OK,
            json_type,
            json!({ "headers": headers, "query": query }).to_string(),
        ),
        "/api/text" => (
            StatusCode::OK,
            [("content-type", "text/plain")],
            "hi".into(),
        ),
        "/api/broken" => (StatusCode::OK, json_type, "{".into()),
        "/api/slow" => {
            tokio::time::sleep(Duration::from_secs(60)).await;
            (StatusCode::OK, json_type, "{}".into())
        }
        "/api/tickets" => (StatusCode::CREATED, json_type, r#"{"id":"T-1"}"#.into()),
        "/api" | "/api/" => (StatusCode::OK, json_type, "{}".into()),
        _ => (StatusCode::NOT_FOUND, json_type, "{}".into()),
    }
}

struct Stub {
    base: String,
    log: Log,
}

async fn stub() -> Stub {
    let log: Log = Arc::default();
    let app = Router::new().fallback(any(handle)).with_state(log.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/api", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Stub { base, log }
}

fn loopback() -> IpAddr {
    "127.0.0.1".parse().unwrap()
}

fn connector() -> RestConnector {
    RestConnector::new().unwrap().allowing([loopback()])
}

fn op_ctx() -> OpCtx {
    OpCtx::new(
        TenantContext::from_authenticated(OrganizationId::new()),
        Instant::now() + Duration::from_secs(5),
    )
}

async fn open(
    connector: &RestConnector,
    config: Value,
    secrets: Secrets,
    egress: Egress,
) -> Result<Box<dyn Session>, ConnectFailure> {
    let ctx = op_ctx();
    let connect = ConnectCtx {
        tenant: ctx.tenant,
        secrets,
        egress,
    };
    host::connect(connector, &ctx, connect, config).await
}

/// Opens with no credentials and runs one operation.
async fn run(stub: &Stub, ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ConnectorError> {
    let connector = connector();
    let session = open(
        &connector,
        json!({ "base_url": stub.base }),
        Secrets::new(),
        Egress::Public,
    )
    .await
    .unwrap();
    host::execute(connector.manifest(), session.as_ref(), ctx, op, input).await
}

fn writing() -> OpCtx {
    let mut ctx = op_ctx();
    ctx.writes = WriteAccess::Allowed;
    ctx
}

#[tokio::test]
async fn passes_the_conformance_suite() {
    let stub = stub().await;
    let fixture = Fixture {
        config: json!({ "base_url": stub.base, "auth_type": "bearer" }),
        secrets: Secrets::new().with("token", "tok-123456"),
        egress: Egress::PrivateAllowed,
        operations: vec![("get", json!({ "path": "/echo" }))],
        writes: vec![(
            "send",
            json!({ "method": "POST", "path": "/tickets", "body": { "a": 1 },
                    "idempotency_key": "conformance-1" }),
        )],
    };
    assert_eq!(check(&connector(), &fixture).await, Ok(()));
}

#[tokio::test]
async fn each_authentication_reaches_the_server_and_is_blanked_from_the_answer() {
    let stub = stub().await;
    let cases = [
        (
            json!({ "auth_type": "bearer" }),
            Secrets::new().with("token", "tok-123456"),
            "authorization",
            "Bearer tok-123456",
            "Bearer ***",
        ),
        (
            json!({ "auth_type": "basic" }),
            Secrets::new()
                .with("username", "ada")
                .with("password", "pw-123456"),
            "authorization",
            "Basic YWRhOnB3LTEyMzQ1Ng==",
            "Basic ***",
        ),
        (
            json!({ "auth_type": "api_key", "api_key_header": "X-Api-Key" }),
            Secrets::new().with("api_key", "key-123456"),
            "x-api-key",
            "key-123456",
            "***",
        ),
    ];
    for (mut config, secrets, header, sent, shown) in cases {
        config["base_url"] = json!(stub.base);
        config["headers"] = json!({ "X-Site": "jakarta" });
        let connector = connector();
        let session = open(&connector, config, secrets, Egress::PrivateAllowed)
            .await
            .unwrap();
        let output = host::execute(
            connector.manifest(),
            session.as_ref(),
            &op_ctx(),
            "get",
            json!({ "path": "/echo", "query": { "q": "a b&c" } }),
        )
        .await
        .unwrap();
        let seen = stub.log.lock().unwrap().last().unwrap().clone();
        assert_eq!(seen.headers[header], sent);
        assert_eq!(seen.headers["x-site"], "jakarta");
        assert_eq!(output["body"]["headers"][header], shown);
        assert_eq!(output["body"]["query"]["q"], "a b&c");
    }
}

#[tokio::test]
async fn sending_needs_a_connection_opened_for_writes() {
    let stub = stub().await;
    let input =
        json!({ "method": "POST", "path": "/tickets", "body": { "title": "High temperature" } });
    let denied = run(&stub, &op_ctx(), "send", input.clone())
        .await
        .unwrap_err();
    assert_eq!(denied.class, ErrorClass::Authorization);
    assert!(stub.log.lock().unwrap().is_empty());

    let created = run(&stub, &writing(), "send", input).await.unwrap();
    assert_eq!(created, json!({ "status": 201, "body": { "id": "T-1" } }));
    let seen = stub.log.lock().unwrap()[0].clone();
    assert_eq!(seen.method, "POST");
    assert_eq!(seen.headers["content-type"], "application/json");
    assert_eq!(seen.body, r#"{"title":"High temperature"}"#);
}

#[tokio::test]
async fn statuses_map_to_the_taxonomy() {
    let stub = stub().await;
    for (status, class, retryable) in [
        (302, ErrorClass::Protocol, false),
        (400, ErrorClass::Protocol, false),
        (401, ErrorClass::Authentication, false),
        (403, ErrorClass::Authorization, false),
        (429, ErrorClass::RateLimited, true),
        (500, ErrorClass::Protocol, true),
        (504, ErrorClass::Timeout, true),
    ] {
        let error = run(
            &stub,
            &op_ctx(),
            "get",
            json!({ "path": format!("/status/{status}") }),
        )
        .await
        .unwrap_err();
        assert_eq!(
            (error.class, error.retryable, error.status),
            (class, retryable, Some(status))
        );
    }
}

#[tokio::test]
async fn a_post_is_only_retryable_with_an_idempotency_key() {
    let stub = stub().await;
    let send = |method: &str, key: Option<&str>| {
        let mut input = json!({ "method": method, "path": "/status/503" });
        if let Some(key) = key {
            input["idempotency_key"] = json!(key);
        }
        input
    };
    for (input, retryable) in [
        (send("POST", None), false),
        (send("PATCH", None), false),
        (send("PUT", None), true),
        (send("POST", Some("evt-1")), true),
    ] {
        let error = run(&stub, &writing(), "send", input).await.unwrap_err();
        assert_eq!(error.retryable, retryable);
    }
    let seen = stub.log.lock().unwrap().last().unwrap().clone();
    assert_eq!(seen.headers["idempotency-key"], "evt-1");
}

#[tokio::test]
async fn answers_are_read_as_json_or_text() {
    let stub = stub().await;
    let text = run(&stub, &op_ctx(), "get", json!({ "path": "/text" }))
        .await
        .unwrap();
    assert_eq!(text["body"], "hi");
    let broken = run(&stub, &op_ctx(), "get", json!({ "path": "/broken" }))
        .await
        .unwrap_err();
    assert_eq!(broken.class, ErrorClass::Protocol);
}

#[tokio::test]
async fn a_path_cannot_leave_the_base_url() {
    let stub = stub().await;
    for path in [
        "/../admin",
        "/%2e%2e/admin",
        "/a/../../admin",
        "/x?y=1",
        "/x#y",
        "/..\\admin",
        "/..%2Fadmin",
        "/..%5cadmin",
        "/..;/admin",
        "/%2E%2E%3b/admin",
        "/a/./b",
        // The URL parser drops tabs, newlines and trailing spaces, which would rebuild the
        // forms above after they were checked.
        "/x/..%2\tfadmin",
        "/.\t.;/admin",
        "/x/..%2\nfadmin",
        "/x/..; ",
        "/x/\u{0}y",
    ] {
        let error = run(&stub, &op_ctx(), "get", json!({ "path": path }))
            .await
            .unwrap_err();
        assert_eq!(error.class, ErrorClass::Schema, "{path}");
    }
    assert!(stub.log.lock().unwrap().is_empty());
    // Something that looks like another host stays a path on this one.
    let _ = run(
        &stub,
        &op_ctx(),
        "get",
        json!({ "path": "//evil.example/x" }),
    )
    .await;
    assert_eq!(stub.log.lock().unwrap()[0].target, "/api//evil.example/x");
}

#[tokio::test]
async fn a_slow_server_is_cut_off() {
    let stub = stub().await;
    let mut ctx = op_ctx();
    ctx.deadline = Instant::now() + Duration::from_millis(200);
    let error = run(&stub, &ctx, "get", json!({ "path": "/slow" }))
        .await
        .unwrap_err();
    assert_eq!(error.class, ErrorClass::Timeout);
}

#[tokio::test]
async fn health_follows_the_configured_path() {
    let stub = stub().await;
    for (path, healthy) in [("/", true), ("/missing", false)] {
        let connector = connector();
        let session = open(
            &connector,
            json!({ "base_url": stub.base, "health_path": path }),
            Secrets::new(),
            Egress::Public,
        )
        .await
        .unwrap();
        let health = host::health(session.as_ref(), &op_ctx()).await;
        assert_eq!(health == Health::Healthy, healthy, "{path}");
    }
}

#[tokio::test]
async fn an_address_that_is_not_opened_is_never_dialled() {
    let stub = stub().await;
    // No exception: loopback is refused when the settings are checked.
    let strict = RestConnector::new().unwrap();
    for base in [stub.base.as_str(), "http://169.254.169.254/latest"] {
        let Err(ConnectFailure::Config(error)) = open(
            &strict,
            json!({ "base_url": base }),
            Secrets::new(),
            Egress::PrivateAllowed,
        )
        .await
        else {
            panic!("{base} was accepted");
        };
        assert_eq!(error.0[0].issue, "address_not_allowed");
    }
    // A name passes the settings and is refused where it is dialled.
    let port_and_path = stub.base.rsplit_once(':').unwrap().1;
    let session = open(
        &strict,
        json!({ "base_url": format!("http://localhost:{port_and_path}") }),
        Secrets::new(),
        Egress::Public,
    )
    .await
    .unwrap();
    let Health::Unhealthy(error) = host::health(session.as_ref(), &op_ctx()).await else {
        panic!("loopback was reached");
    };
    assert_eq!(error.message, "the address is not allowed");
    assert!(stub.log.lock().unwrap().is_empty());
}

#[tokio::test]
async fn credentials_are_not_sent_in_clear_text_to_a_public_address() {
    let result = open(
        &connector(),
        json!({ "base_url": "http://crm.example.com", "auth_type": "bearer" }),
        Secrets::new().with("token", "tok-123456"),
        Egress::Public,
    )
    .await;
    let Err(ConnectFailure::Connector(error)) = result else {
        panic!("expected a refusal");
    };
    assert_eq!(error.class, ErrorClass::Tls);

    // Private egress does not make a public address private.
    let result = open(
        &connector(),
        json!({ "base_url": "http://93.184.216.34", "auth_type": "bearer" }),
        Secrets::new().with("token", "tok-123456"),
        Egress::PrivateAllowed,
    )
    .await;
    let Err(ConnectFailure::Connector(error)) = result else {
        panic!("expected a refusal");
    };
    assert_eq!(error.class, ErrorClass::Tls);
}

#[tokio::test]
async fn a_chosen_accept_header_replaces_the_default() {
    let stub = stub().await;
    let connector = connector();
    let session = open(
        &connector,
        json!({ "base_url": stub.base, "headers": { "Accept": "text/plain" } }),
        Secrets::new(),
        Egress::Public,
    )
    .await
    .unwrap();
    host::health(session.as_ref(), &op_ctx()).await;
    assert_eq!(stub.log.lock().unwrap()[0].headers["accept"], "text/plain");
}

#[test]
fn settings_rules_beyond_the_schema() {
    let connector = connector();
    let refused = |config: Value, secrets: Secrets| -> Vec<String> {
        connector
            .validate(&config, &secrets)
            .unwrap_err()
            .0
            .into_iter()
            .map(|i| format!("{}:{}", i.field, i.issue))
            .collect()
    };
    let base = "https://crm.example.com/api";
    let token = Secrets::new().with("token", "tok-123456");

    for url in [
        "ftp://crm.example.com",
        "https://user:pw@crm.example.com",
        "https://crm.example.com/?a=1",
        // Opening an address does not switch the other rules off.
        "http://127.0.0.1/api?x=1",
        "http://user:pw@127.0.0.1/",
        // The URL parser would drop these and dial something else than what is stored.
        "https://crm.example.com/\u{0}",
        "https://crm.exa\nmple.com",
        "https://crm.example.com ",
    ] {
        let found = refused(json!({ "base_url": url }), Secrets::new());
        assert!(found[0].starts_with("config/base_url:"), "{url}: {found:?}");
    }
    assert_eq!(
        refused(
            json!({ "base_url": base, "auth_type": "bearer" }),
            Secrets::new()
        ),
        ["auth/token:required"]
    );
    assert_eq!(
        refused(json!({ "base_url": base }), token.clone()),
        ["auth/token:not_used_by_this_authentication"]
    );
    assert_eq!(
        refused(
            json!({ "base_url": base, "auth_type": "bearer" }),
            Secrets::new().with("token", "a\r\nb")
        ),
        ["auth/token:not_allowed_in_a_header"]
    );
    assert_eq!(
        refused(
            json!({ "base_url": base, "auth_type": "api_key" }),
            Secrets::new().with("api_key", "key-123456")
        ),
        ["config/api_key_header:required"]
    );
    for (header, issue) in [
        ("Authorization", "not_allowed"),
        ("Host", "not_allowed"),
        ("bad header", "not_allowed"),
        ("X-Api-Key", "looks_like_a_credential"),
        ("X-Auth", "looks_like_a_credential"),
    ] {
        let found = refused(
            json!({ "base_url": base, "headers": { header: "v" } }),
            Secrets::new(),
        );
        assert_eq!(found, [format!("config/headers/{header}:{issue}")]);
    }
    for path in ["/status?probe=1", "/../x"] {
        assert_eq!(
            refused(
                json!({ "base_url": base, "health_path": path }),
                Secrets::new()
            ),
            ["config/health_path:not_allowed"]
        );
    }
    assert_eq!(
        refused(
            json!({ "base_url": base, "auth_type": "basic" }),
            Secrets::new()
                .with("username", "a:b")
                .with("password", "line\nbreak")
        ),
        [
            "auth/username:must_not_contain_a_colon",
            "auth/password:has_control_characters"
        ]
    );
    connector
        .validate(
            &json!({ "base_url": base, "auth_type": "basic" }),
            &Secrets::new()
                .with("username", "ada")
                .with("password", "p\u{e4}ssword1"),
        )
        .unwrap();
    connector
        .validate(&json!({ "base_url": base, "auth_type": "bearer" }), &token)
        .unwrap();
}

/// A form built from the manifest shows fields by `ui_schema.show_when`. What it shows must be
/// what the connector accepts, or a filled form is refused or a needed field is missing.
#[test]
fn the_form_rules_of_the_manifest_match_the_validation() {
    let connector = connector();
    let spec = connector.manifest().spec();
    let show_when = &spec.ui_schema["show_when"];
    let choices = &spec.config_schema["properties"]["auth_type"]["enum"];
    let credentials = spec.auth_schema["properties"].as_object().unwrap();
    for choice in choices.as_array().unwrap() {
        let shown = |field: &str| {
            let condition = &show_when[field]["auth_type"];
            condition.is_null() || condition.as_array().unwrap().contains(choice)
        };
        let mut config = json!({ "base_url": "https://api.example.com", "auth_type": choice });
        if shown("config/api_key_header") {
            config["api_key_header"] = json!("X-Api-Key");
        }
        let fill = |names: &[&String]| {
            names
                .iter()
                .fold(Secrets::new(), |all, name| all.with(name.as_str(), "value"))
        };
        let visible: Vec<&String> = credentials
            .keys()
            .filter(|name| shown(&format!("auth/{name}")))
            .collect();
        connector
            .validate(&config, &fill(&visible))
            .unwrap_or_else(|e| panic!("{choice}: the shown fields are refused: {e:?}"));
        for hidden in credentials.keys().filter(|name| !visible.contains(name)) {
            let mut extra = visible.clone();
            extra.push(hidden);
            assert!(
                connector.validate(&config, &fill(&extra)).is_err(),
                "{choice}: {hidden} is hidden but accepted"
            );
        }
        for needed in &visible {
            let fewer: Vec<&String> = visible.iter().copied().filter(|n| n != needed).collect();
            assert!(
                connector.validate(&config, &fill(&fewer)).is_err(),
                "{choice}: {needed} is shown but not needed"
            );
        }
    }
}
