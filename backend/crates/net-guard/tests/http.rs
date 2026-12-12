#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The client against a real server on loopback, which a strict guard must not reach.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use axum::Router;
use axum::http::{HeaderMap as Headers, StatusCode};
use axum::routing::{any, get};
use net_guard::{EgressError, Guard, GuardedClient, Method, Reach};

struct Server {
    port: u16,
    hits: Arc<AtomicUsize>,
}

async fn serve() -> Server {
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    let app = Router::new()
        .route(
            "/echo",
            any(|headers: Headers, body: String| async move {
                let all = |name: &str| {
                    headers
                        .get_all(name)
                        .iter()
                        .filter_map(|v| v.to_str().ok())
                        .collect::<Vec<_>>()
                        .join(",")
                };
                format!("{}|{}|{body}", all("authorization"), all("content-type"))
            }),
        )
        .route(
            "/redirect",
            get(|| async { (StatusCode::FOUND, [("location", "/echo")]) }),
        )
        .route("/big", get(|| async { "x".repeat(10_000) }))
        .layer(axum::middleware::from_fn(
            move |request, next: axum::middleware::Next| {
                counted.fetch_add(1, Ordering::SeqCst);
                next.run(request)
            },
        ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Server { port, hits }
}

fn client(guard: Guard) -> GuardedClient {
    GuardedClient::new(guard, Duration::from_secs(5)).unwrap()
}

fn loopback_open() -> GuardedClient {
    let loopback: IpAddr = "127.0.0.1".parse().unwrap();
    client(Guard::new(Reach::Public).allowing([loopback]))
}

async fn get_status(client: &GuardedClient, url: &str) -> Result<u16, EgressError> {
    Ok(client.request(Method::GET, url)?.send(1024).await?.status)
}

#[tokio::test]
async fn loopback_is_unreachable_by_literal_name_or_disguise() {
    let server = serve().await;
    let port = server.port;
    for reach in [Reach::Public, Reach::Private] {
        let client = client(Guard::new(reach));
        for host in [
            "127.0.0.1",
            "localhost",
            // The same address written as one number, in hexadecimal and as IPv6.
            "2130706433",
            "0x7f.1",
            "[::ffff:127.0.0.1]",
            "[::1]",
        ] {
            let url = format!("http://{host}:{port}/echo");
            assert_eq!(
                get_status(&client, &url).await,
                Err(EgressError::Blocked),
                "{url}"
            );
        }
    }
    assert_eq!(server.hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_opened_address_is_reachable_and_carries_headers_and_body() {
    let server = serve().await;
    let client = loopback_open();
    for host in ["127.0.0.1", "localhost"] {
        let reply = client
            .request(Method::POST, &format!("http://{host}:{}/echo", server.port))
            .unwrap()
            .bearer("t0ken")
            .json(&serde_json::json!({ "a": 1 }))
            .send(1024)
            .await
            .unwrap();
        assert_eq!(reply.status, 200);
        assert_eq!(reply.body, br#"Bearer t0ken|application/json|{"a":1}"#);
    }
}

#[tokio::test]
async fn a_chosen_content_type_is_sent_once() {
    let server = serve().await;
    let url = format!("http://127.0.0.1:{}/echo", server.port);
    let reply = loopback_open()
        .request(Method::POST, &url)
        .unwrap()
        .json(&serde_json::json!(1))
        .header("Content-Type", "application/vnd.api+json")
        .send(1024)
        .await
        .unwrap();
    assert_eq!(reply.body, b"|application/vnd.api+json|1");
}

#[test]
fn a_call_prints_neither_its_address_nor_its_headers() {
    let call = loopback_open()
        .request(Method::GET, "http://127.0.0.1:9/?key=s3cret")
        .unwrap()
        .header("x-api-key", "s3cret");
    assert_eq!(format!("{call:?}"), "Call { .. }");
}

#[tokio::test]
async fn redirects_are_returned_and_not_followed() {
    let server = serve().await;
    let url = format!("http://127.0.0.1:{}/redirect", server.port);
    assert_eq!(get_status(&loopback_open(), &url).await, Ok(302));
    assert_eq!(server.hits.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_oversized_answer_is_refused() {
    let server = serve().await;
    let url = format!("http://127.0.0.1:{}/big", server.port);
    assert_eq!(
        get_status(&loopback_open(), &url).await,
        Err(EgressError::TooLarge)
    );
}

#[tokio::test]
async fn failures_are_told_apart() {
    let server = serve().await;
    let client = loopback_open();
    // TLS spoken to a plain server.
    let url = format!("https://127.0.0.1:{}/echo", server.port);
    assert_eq!(get_status(&client, &url).await, Err(EgressError::Tls));
    // `.invalid` never resolves.
    assert_eq!(
        get_status(&client, "http://nothing.invalid/").await,
        Err(EgressError::Dns)
    );
    // A port with nothing behind it.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let closed = listener.local_addr().unwrap().port();
    drop(listener);
    assert_eq!(
        get_status(&client, &format!("http://127.0.0.1:{closed}/")).await,
        Err(EgressError::Network)
    );
}

#[tokio::test]
async fn unusable_urls_and_headers_are_refused() {
    let client = loopback_open();
    for url in [
        "ftp://example.com/",
        "file:///etc/passwd",
        "not a url",
        "http://user:password@example.com/",
        "http://user@example.com/",
    ] {
        assert_eq!(
            client.check_url(url).unwrap_err(),
            EgressError::BadUrl,
            "{url}"
        );
    }
    let result = client
        .request(Method::GET, "http://127.0.0.1:9/")
        .unwrap()
        .header("x-bad", "line\r\nbreak")
        .send(10)
        .await;
    assert_eq!(result.unwrap_err(), EgressError::BadRequest);
}
