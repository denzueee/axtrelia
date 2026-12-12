#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The first vertical slice, whole: a Modbus device is read, a threshold is crossed, a business
//! system is told, and a chat is told. Every step goes through the API, and another tenant sees
//! none of it.

mod common;

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::Path;
use axum::http::{HeaderMap, Method, StatusCode as Stub};
use axum::routing::any;
use axum::{Json, Router};
use common::{Api, Tenant};
use connector_telegram::TelegramConnector;
use modbus_sim::Simulator;
use reqwest::StatusCode;
use serde_json::{Value, json};

const BOT: &str = "123456789:AAH-test_token_value_0123456789abcdef";

type Log = Arc<Mutex<Vec<(String, String, Option<String>)>>>;

/// A business system and a Telegram, on one stand-in. Each request is kept as
/// (where it went, what it carried, the idempotency key).
async fn stand_in() -> (String, Log) {
    let log = Log::default();
    let crm = Arc::clone(&log);
    let chat = Arc::clone(&log);
    let app = Router::new()
        .route(
            "/crm/tickets",
            any(move |_: Method, headers: HeaderMap, body: Bytes| {
                let crm = Arc::clone(&crm);
                async move {
                    crm.lock().unwrap().push((
                        "crm".into(),
                        String::from_utf8_lossy(&body).into_owned(),
                        headers
                            .get("idempotency-key")
                            .map(|v| v.to_str().unwrap().to_string()),
                    ));
                    (Stub::CREATED, r#"{"ticket":4711}"#)
                }
            }),
        )
        .route(
            "/{bot}/{method}",
            any(
                move |Path((_, method)): Path<(String, String)>, Json(body): Json<Value>| {
                    let chat = Arc::clone(&chat);
                    async move {
                        if method == "sendMessage" {
                            chat.lock().unwrap().push((
                                "telegram".into(),
                                body["text"].as_str().unwrap_or_default().into(),
                                None,
                            ));
                        }
                        Json(json!({ "ok": true, "result": { "message_id": 7 } }))
                    }
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (host, log)
}

async fn api(host: &str) -> Api {
    let host = host.to_string();
    Api::start_with(move |state| {
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let mut connectors = common::loopback_connectors();
        connectors.retain(|c| c.manifest().id() != "telegram");
        connectors.push(Arc::new(
            TelegramConnector::new().unwrap().at(&host, [loopback]),
        ));
        state
            .with_connectors(connectors)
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

async fn environment(api: &Api, t: &Tenant, subject: &str) -> String {
    let id = api
        .create(
            subject,
            &format!(
                "/organizations/{}/projects/{}/environments",
                t.org, t.project
            ),
            json!({ "name": "Staging", "kind": "staging" }),
        )
        .await;
    format!(
        "/organizations/{}/projects/{}/environments/{id}",
        t.org, t.project
    )
}

async fn finished(api: &Api, subject: &str, env: &str, execution: &str) -> Value {
    for _ in 0..200 {
        let (_, body) = api
            .get(subject, &format!("{env}/executions/{execution}"))
            .await;
        if body["data"]["status"] != "running" {
            return body["data"].clone();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("the run did not finish");
}

#[tokio::test]
async fn a_reading_over_the_limit_tells_the_business_system_and_the_chat_and_nobody_else_sees_it() {
    let (host, log) = stand_in().await;
    let api = api(&host).await;
    let ada = api.tenant("ada").await;
    let bob = api.tenant("bob").await;
    let env = environment(&api, &ada, "ada").await;
    let project = format!("/organizations/{}/projects/{}", ada.org, ada.project);

    // The device holds 24.5 (a 32-bit float, big endian, in registers 2 and 3).
    let sim = Simulator::start(1).await.unwrap();
    sim.set_holding(0, &[0, 0, 0x41c4, 0x0000]);
    let plc = api
        .create(
            "ada",
            &format!("{env}/connections"),
            json!({ "name": "PLC", "connector_id": "modbus-tcp",
                    "config": { "host": "127.0.0.1", "port": sim.port(), "timeout_ms": 500 } }),
        )
        .await;
    api.create(
        "ada",
        &format!("{env}/connections"),
        json!({ "name": "Service desk", "connector_id": "rest", "writes": true,
                "config": { "base_url": format!("{host}/crm"), "auth_type": "none" } }),
    )
    .await;
    api.create(
        "ada",
        &format!("{env}/connections"),
        json!({ "name": "Ops chat", "connector_id": "telegram", "config": { "chat_id": "-100" },
                "credentials": { "bot_token": BOT } }),
    )
    .await;
    let asset = api
        .create(
            "ada",
            &format!("{env}/assets"),
            json!({ "name": "Chiller 1" }),
        )
        .await;
    api.create(
        "ada",
        &format!("{env}/data-points"),
        json!({ "name": "Supply", "unit": "degC", "asset_id": asset, "connection_id": plc,
                "operation": "read_registers",
                "input": { "table": "holding", "address": 2, "count": 2, "data_type": "f32" },
                "value_path": "/values/0" }),
    )
    .await;
    let workflow = api
        .create(
            "ada",
            &format!("{project}/workflows"),
            json!({ "name": "Too warm", "definition": { "start": "read", "nodes": {
                "read": { "type": "read_point", "asset": "Chiller 1", "data_point": "Supply", "next": "check" },
                "check": { "type": "condition", "left": { "$ref": "/read/value" }, "op": "gt",
                           "right": { "$ref": "/input/limit" }, "then": "ticket" },
                "ticket": { "type": "call", "connection": "Service desk", "operation": "send",
                            "input": { "method": "POST", "path": "/tickets",
                                       "body": { "temperature": { "$ref": "/read/value" } } },
                            "next": "tell" },
                "tell": { "type": "notify", "channel": "Ops chat",
                          "text": "Chiller 1 is at {{/read/value}} {{/read/unit}}, above {{/input/limit}}. A ticket was opened." }
            } } }),
        )
        .await;
    let start = |limit: u32| {
        let (api, env, workflow) = (&api, env.clone(), workflow.clone());
        async move {
            let (status, body) = api
                .post(
                    "ada",
                    &format!("{env}/workflows/{workflow}/run"),
                    json!({ "input": { "limit": limit } }),
                )
                .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{body}");
            body["data"]["execution"]["id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };

    // Under the limit: the run ends at the check and nothing is sent anywhere.
    let calm = start(30).await;
    assert_eq!(
        finished(&api, "ada", &env, &calm).await["status"],
        "succeeded"
    );
    assert!(log.lock().unwrap().is_empty());

    // Over it: the business system and the chat are both told, once, in that order.
    let hot = start(20).await;
    let run = finished(&api, "ada", &env, &hot).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    let nodes: Vec<&str> = run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["node"].as_str().unwrap())
        .collect();
    assert_eq!(nodes, ["read", "check", "ticket", "tell"]);
    let sent = log.lock().unwrap().clone();
    assert_eq!(sent.len(), 2, "{sent:?}");
    assert_eq!(sent[0].0, "crm");
    assert_eq!(
        serde_json::from_str::<Value>(&sent[0].1).unwrap(),
        json!({ "temperature": 24.5 })
    );
    assert_eq!(sent[0].2.as_deref(), Some(format!("{hot}:ticket").as_str()));
    assert_eq!(
        (sent[1].0.as_str(), sent[1].1.as_str()),
        (
            "telegram",
            "Chiller 1 is at 24.5 degC, above 20. A ticket was opened."
        )
    );

    // What happened is on record: the message names the run, and the calls are audited.
    let (_, deliveries) = api.get("ada", &format!("{env}/deliveries")).await;
    let deliveries = deliveries["data"].as_array().unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0]["execution_id"], hot.as_str());
    assert_eq!(deliveries[0]["state"], "sent");
    let calls: Vec<String> = sqlx::query_scalar(
        "SELECT detail->>'operation' FROM audit_log
          WHERE action = 'connection.call' AND detail->>'execution_id' = $1
          ORDER BY detail->>'node' DESC",
    )
    .bind(&hot)
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(calls, ["send", "send_message"]);

    // Another organization sees none of it, by id or by list, and its own list stays empty.
    let theirs = environment(&api, &bob, "bob").await;
    for path in [
        format!("{env}/executions/{hot}"),
        format!("{env}/executions"),
        format!("{env}/deliveries"),
    ] {
        assert_eq!(
            api.get("bob", &path).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    let (_, none) = api.get("bob", &format!("{theirs}/executions")).await;
    assert_eq!(none["data"], json!([]));
    let (_, none) = api.get("bob", &format!("{theirs}/deliveries")).await;
    assert_eq!(none["data"], json!([]));
    let (status, _) = api
        .post(
            "bob",
            &format!("{theirs}/workflows/{workflow}/run"),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}
