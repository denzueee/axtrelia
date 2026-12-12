#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Notification channels through the API: a test message, the record of what was sent, and a
//! run that sends one. The providers talk to stand-ins for Discord and Telegram.

mod common;

use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, State};
use axum::http::StatusCode as Http;
use axum::routing::any;
use axum::{Json, Router};
use common::{Api, Tenant, org_scope};
use connector_discord::DiscordConnector;
use connector_telegram::TelegramConnector;
use modbus_sim::Simulator;
use reqwest::StatusCode;
use serde_json::{Value, json};

const BOT: &str = "123456789:AAH-test_token_value_0123456789abcdef";
const WEBHOOK_ID: &str = "1234567890123456789";

/// What the stand-ins received, and how they answer.
#[derive(Default)]
struct Chat {
    /// (service, channel, text)
    received: Mutex<Vec<(String, String, String)>>,
    /// Answers 429 this many more times for a chat or webhook named `busy`.
    busy: Mutex<u32>,
}

type Shared = Arc<Chat>;

async fn discord(
    State(chat): State<Shared>,
    Path((_id, token)): Path<(String, String)>,
    body: Option<Json<Value>>,
) -> (Http, Json<Value>) {
    let Some(Json(body)) = body else {
        // A read of the webhook, which is how a channel is checked.
        return (Http::OK, Json(json!({ "name": "alerts" })));
    };
    answer(
        &chat,
        "discord",
        &token,
        body["content"].as_str().unwrap_or_default(),
        "id",
    )
}

async fn telegram(
    State(chat): State<Shared>,
    Path((_bot, method)): Path<(String, String)>,
    Json(body): Json<Value>,
) -> (Http, Json<Value>) {
    if method == "getMe" {
        return (Http::OK, Json(json!({ "ok": true, "result": {} })));
    }
    let channel = body["chat_id"].as_str().unwrap_or_default().to_string();
    let (status, Json(answer)) = answer(
        &chat,
        "telegram",
        &channel,
        body["text"].as_str().unwrap_or_default(),
        "message_id",
    );
    let body = if status == Http::OK {
        json!({ "ok": true, "result": { "message_id": 41 } })
    } else {
        json!({ "ok": false, "error_code": status.as_u16(), "description": answer })
    };
    (status, Json(body))
}

fn answer(chat: &Chat, service: &str, channel: &str, text: &str, id: &str) -> (Http, Json<Value>) {
    let kind = channel.split('_').next().unwrap_or_default();
    if kind == "gone" {
        return (
            Http::NOT_FOUND,
            Json(json!({ "message": "Unknown Webhook" })),
        );
    }
    if kind == "busy" || channel == "-429" {
        let mut busy = chat.busy.lock().unwrap();
        if *busy > 0 {
            *busy -= 1;
            return (Http::TOO_MANY_REQUESTS, Json(json!({ "retry_after": 1 })));
        }
    }
    chat.received
        .lock()
        .unwrap()
        .push((service.into(), channel.into(), text.into()));
    (Http::OK, Json(json!({ id: "998877665544332211" })))
}

async fn stand_in() -> (String, Shared) {
    let chat = Shared::default();
    let app = Router::new()
        .route("/api/webhooks/{id}/{token}", any(discord))
        .route("/{bot}/{method}", any(telegram))
        .with_state(Arc::clone(&chat));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (host, chat)
}

async fn api(host: &str) -> Api {
    let host = host.to_string();
    Api::start_with(move |state| {
        let loopback: IpAddr = "127.0.0.1".parse().unwrap();
        let mut connectors = common::loopback_connectors();
        connectors.retain(|c| !["discord", "telegram"].contains(&c.manifest().id()));
        connectors.push(Arc::new(
            DiscordConnector::new().unwrap().at(&host, [loopback]),
        ));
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

struct Env {
    path: String,
    project: String,
}

impl Env {
    async fn new(api: &Api, t: &Tenant, subject: &str, kind: &str) -> Env {
        let project = format!("/organizations/{}/projects/{}", t.org, t.project);
        let id = api
            .create(
                subject,
                &format!("{project}/environments"),
                json!({ "name": kind, "kind": kind }),
            )
            .await;
        Env {
            path: format!("{project}/environments/{id}"),
            project,
        }
    }

    async fn discord(&self, api: &Api, name: &str, token: &str) -> String {
        api.create(
            "ada",
            &format!("{}/connections", self.path),
            json!({
                "name": name, "connector_id": "discord", "config": {},
                "credentials": { "webhook_url": format!("https://discord.com/api/webhooks/{WEBHOOK_ID}/{token}") },
            }),
        )
        .await
    }

    async fn telegram(&self, api: &Api, name: &str, chat: &str) -> String {
        api.create(
            "ada",
            &format!("{}/connections", self.path),
            json!({
                "name": name, "connector_id": "telegram", "config": { "chat_id": chat },
                "credentials": { "bot_token": BOT },
            }),
        )
        .await
    }

    async fn test(
        &self,
        api: &Api,
        subject: &str,
        channel: &str,
        text: Option<&str>,
    ) -> (StatusCode, Value) {
        let mut body = json!({ "channel": channel });
        if let Some(text) = text {
            body["text"] = json!(text);
        }
        api.post(subject, &format!("{}/notifications/test", self.path), body)
            .await
    }

    async fn deliveries(&self, api: &Api) -> Vec<Value> {
        api.get("ada", &format!("{}/deliveries", self.path)).await.1["data"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn finished(&self, api: &Api, execution: &str) -> Value {
        for _ in 0..200 {
            let (_, body) = api
                .get("ada", &format!("{}/executions/{execution}", self.path))
                .await;
            if body["data"]["status"] != "running" {
                return body["data"].clone();
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the run did not finish");
    }
}

const TOKEN: &str = "abcdefghijklmnopqrstuvwxyz";

#[tokio::test]
async fn a_test_message_reaches_the_channel_and_is_recorded_without_the_secret() {
    let (host, chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    let channel = env.discord(&api, "Alerts", TOKEN).await;

    let (status, body) = env
        .test(&api, "ada", &channel, Some("Hello <@&1> @everyone"))
        .await;

    assert_eq!(status, StatusCode::OK, "{body}");
    let delivery = &body["data"];
    assert_eq!(delivery["state"], "sent");
    assert_eq!(
        (delivery["kind"].as_str(), delivery["attempt"].as_i64()),
        (Some("test"), Some(1))
    );
    assert_eq!(delivery["message_id"], "998877665544332211");
    assert_eq!(delivery["connection_id"], channel.as_str());
    assert_eq!(delivery["text"], "Hello <@&1> @everyone");
    assert!(delivery["id"].as_str().unwrap().starts_with("dlv_"));
    assert_eq!(
        *chat.received.lock().unwrap(),
        [(
            "discord".to_string(),
            TOKEN.to_string(),
            "Hello <@&1> @everyone".to_string()
        )]
    );

    // It is on the list, and the webhook address is nowhere in what the API says.
    let listed = env.deliveries(&api).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["id"], delivery["id"]);
    let everything = format!(
        "{body} {listed:?} {}",
        api.get("ada", &format!("{}/connections", env.path)).await.1
    );
    assert!(
        !everything.contains(TOKEN) && !everything.contains(WEBHOOK_ID),
        "{everything}"
    );

    // The test is audited with who did it.
    let audited: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_log WHERE action = 'notification.test'")
            .fetch_all(&api.db.admin)
            .await
            .unwrap();
    assert_eq!(audited, ["notification.test"]);
}

#[tokio::test]
async fn a_channel_needs_no_permission_to_write_and_a_second_test_has_to_wait() {
    let (host, _chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    let channel = env.telegram(&api, "Ops", "-100").await;

    // The connection was made without writes, and sending is what a channel is for.
    let (_, one) = api.get("ada", &format!("{}/connections", env.path)).await;
    assert_eq!(one["data"][0]["writes"], false);
    let (status, first) = env.test(&api, "ada", &channel, None).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"]["state"], "sent", "{first}");
    assert!(
        first["data"]["text"]
            .as_str()
            .unwrap()
            .starts_with("Test message from AXTRELIA")
    );

    let (status, again) = env.test(&api, "ada", &channel, None).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{again}");
    assert_eq!(again["error"]["code"], "RATE_LIMITED");
    // Another channel is not held back by it.
    let other = env.telegram(&api, "Other", "-101").await;
    assert_eq!(env.test(&api, "ada", &other, None).await.0, StatusCode::OK);
    assert_eq!(env.deliveries(&api).await.len(), 2);
}

#[tokio::test]
async fn tests_that_arrive_together_send_one_message() {
    let (host, chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    let channel = env.telegram(&api, "Ops", "-100").await;

    let (a, b, c) = tokio::join!(
        env.test(&api, "ada", &channel, None),
        env.test(&api, "ada", &channel, None),
        env.test(&api, "ada", &channel, None),
    );

    let mut statuses = [a.0, b.0, c.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [
            StatusCode::OK,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::TOO_MANY_REQUESTS
        ]
    );
    assert_eq!(chat.received.lock().unwrap().len(), 1);
    assert_eq!(env.deliveries(&api).await.len(), 1);
}

#[tokio::test]
async fn a_provider_that_refuses_is_an_answer_with_the_reason() {
    let (host, chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    let channel = env
        .discord(&api, "Old", "gone_aaaaaaaaaaaaaaaaaaaaaaaa")
        .await;

    let (status, body) = env.test(&api, "ada", &channel, None).await;

    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["state"], "failed");
    assert_eq!(body["data"]["error"]["class"], "authentication");
    assert_eq!(
        body["data"]["error"]["message"],
        "Discord does not accept this webhook"
    );
    assert!(chat.received.lock().unwrap().is_empty());
    assert_eq!(env.deliveries(&api).await[0]["state"], "failed");
}

#[tokio::test]
async fn only_a_channel_in_this_environment_can_be_tried() {
    let (host, _chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let b = api.tenant("bob").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    let other_env = Env::new(&api, &t, "ada", "development").await;
    let channel = env.telegram(&api, "Ops", "-100").await;
    let rest = api
        .create(
            "ada",
            &format!("{}/connections", env.path),
            json!({ "name": "Desk", "connector_id": "rest", "config": { "base_url": "https://desk.example.com" } }),
        )
        .await;

    // Not a channel at all.
    let (status, body) = env.test(&api, "ada", &rest, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body["error"]["details"][0]["issue"],
        "not_a_notification_channel"
    );
    // Malformed, unknown, another environment's, another organization's.
    assert_eq!(
        env.test(&api, "ada", "nope", None).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        env.test(&api, "ada", "conn_00000000000000000000000000000000", None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other_env.test(&api, "ada", &channel, None).await.0,
        StatusCode::NOT_FOUND
    );
    let bobs = Env::new(&api, &b, "bob", "staging").await;
    assert_eq!(
        bobs.test(&api, "bob", &channel, None).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.get("bob", &format!("{}/deliveries", env.path)).await.0,
        StatusCode::NOT_FOUND
    );
    // The text is checked.
    for text in ["", "   ", &"a".repeat(501)] {
        let (status, _) = env.test(&api, "ada", &channel, Some(text)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{text:?}");
    }
    assert!(env.deliveries(&api).await.is_empty());
}

#[tokio::test]
async fn who_may_read_the_record_and_who_may_try_a_channel() {
    let (host, _chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let staging = Env::new(&api, &t, "ada", "staging").await;
    let production = Env::new(&api, &t, "ada", "production").await;
    let channel = staging.telegram(&api, "Ops", "-100").await;
    let prod_channel = production.telegram(&api, "Ops", "-100").await;
    api.member("ada", &t, "vera", Some(("viewer", org_scope(&t), None)))
        .await;
    api.member(
        "ada",
        &t,
        "dev",
        Some(("integration_developer", org_scope(&t), None)),
    )
    .await;

    assert_eq!(
        api.get("vera", &format!("{}/deliveries", staging.path))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        staging.test(&api, "vera", &channel, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        staging.test(&api, "dev", &channel, None).await.0,
        StatusCode::OK
    );
    // A developer tries channels in staging, not in production.
    assert_eq!(
        production.test(&api, "dev", &prod_channel, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        production.test(&api, "ada", &prod_channel, None).await.0,
        StatusCode::OK
    );
}

/// A device at 24.5, a data point, and a workflow that tells a channel when it is too warm.
async fn alarm(api: &Api, env: &Env, channel: &str) -> (Simulator, String) {
    let sim = Simulator::start(1).await.unwrap();
    sim.set_holding(0, &[0, 0, 0x41c4, 0x0000]);
    let plc = api
        .create(
            "ada",
            &format!("{}/connections", env.path),
            json!({
                "name": "PLC", "connector_id": "modbus-tcp",
                "config": { "host": "127.0.0.1", "port": sim.port(), "timeout_ms": 500 },
            }),
        )
        .await;
    let asset = api
        .create(
            "ada",
            &format!("{}/assets", env.path),
            json!({ "name": "Chiller 1" }),
        )
        .await;
    api.create(
        "ada",
        &format!("{}/data-points", env.path),
        json!({
            "name": "Supply", "unit": "degC", "asset_id": asset, "connection_id": plc,
            "operation": "read_registers",
            "input": { "table": "holding", "address": 2, "count": 2, "data_type": "f32" },
            "value_path": "/values/0",
        }),
    )
    .await;
    let workflow = api
        .create(
            "ada",
            &format!("{}/workflows", env.project),
            json!({ "name": "alarm", "definition": {
                "start": "read",
                "nodes": {
                    "read": { "type": "read_point", "asset": "Chiller 1", "data_point": "Supply", "next": "check" },
                    "check": { "type": "condition", "left": { "$ref": "/read/value" }, "op": "gt",
                               "right": { "$ref": "/input/limit" }, "then": "tell" },
                    "tell": { "type": "notify", "channel": channel,
                              "text": "Supply {{/read/value}} {{/read/unit}} is above {{/input/limit}} *now* @everyone" }
                }
            } }),
        )
        .await;
    (sim, workflow)
}

#[tokio::test]
async fn a_run_tells_a_channel_and_the_delivery_names_the_run() {
    let (host, chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    env.telegram(&api, "Ops", "-100").await;
    let (_sim, workflow) = alarm(&api, &env, "Ops").await;

    let (status, started) = api
        .post(
            "ada",
            &format!("{}/workflows/{workflow}/run", env.path),
            json!({ "input": { "limit": 20 } }),
        )
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{started}");
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = env.finished(&api, &id).await;

    assert_eq!(run["status"], "succeeded", "{run}");
    let tell = run["steps"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(tell["node"], "tell");
    assert_eq!(
        tell["output"],
        json!({ "message_id": "41", "channel": "Ops" })
    );
    let text = "Supply 24.5 degC is above 20 *now* @everyone";
    assert_eq!(
        *chat.received.lock().unwrap(),
        [("telegram".to_string(), "-100".to_string(), text.to_string())]
    );

    let listed = env.deliveries(&api).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["kind"], "workflow");
    assert_eq!(listed[0]["execution_id"], id.as_str());
    assert_eq!(
        (listed[0]["node"].as_str(), listed[0]["state"].as_str()),
        (Some("tell"), Some("sent"))
    );
    assert_eq!(listed[0]["text"], text);

    // The call is audited like any call a run makes, with the operation and the node.
    let detail: Value = sqlx::query_scalar(
        "SELECT detail FROM audit_log WHERE action = 'connection.call' AND outcome = 'allowed'",
    )
    .fetch_one(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(detail["operation"], "send_message");
    assert_eq!(detail["node"], "tell");
    assert_eq!(detail["execution_id"], id.as_str());
}

#[tokio::test]
async fn a_message_that_is_asked_to_slow_down_is_sent_again_under_the_same_key() {
    let (host, chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    env.telegram(&api, "Ops", "-429").await;
    let (_sim, workflow) = alarm(&api, &env, "Ops").await;

    // Told to wait once: the second try goes through, and there is still one delivery.
    *chat.busy.lock().unwrap() = 1;
    let (_, started) = api
        .post(
            "ada",
            &format!("{}/workflows/{workflow}/run", env.path),
            json!({ "input": { "limit": 20 } }),
        )
        .await;
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(env.finished(&api, &id).await["status"], "succeeded");
    let listed = env.deliveries(&api).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0]["state"].as_str(), listed[0]["attempt"].as_i64()),
        (Some("sent"), Some(2))
    );
    assert_eq!(chat.received.lock().unwrap().len(), 1);

    // Told to wait every time: the run fails after its attempts, and says so.
    *chat.busy.lock().unwrap() = 100;
    let (_, started) = api
        .post(
            "ada",
            &format!("{}/workflows/{workflow}/run", env.path),
            json!({ "input": { "limit": 20 } }),
        )
        .await;
    let id = started["data"]["execution"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = env.finished(&api, &id).await;
    assert_eq!(run["status"], "failed");
    assert_eq!(run["error"]["class"], "rate_limited");
    let listed = env.deliveries(&api).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(
        (
            listed[0]["state"].as_str(),
            listed[0]["attempt"].as_i64(),
            listed[0]["error"]["class"].as_str()
        ),
        (Some("failed"), Some(3), Some("rate_limited"))
    );
    assert_eq!(
        chat.received.lock().unwrap().len(),
        1,
        "nothing more was posted"
    );
}

#[tokio::test]
async fn a_node_that_names_something_that_is_not_a_channel_fails_the_run_and_sends_nothing() {
    let (host, chat) = stand_in().await;
    let api = api(&host).await;
    let t = api.tenant("ada").await;
    let env = Env::new(&api, &t, "ada", "staging").await;
    api.create(
        "ada",
        &format!("{}/connections", env.path),
        json!({ "name": "Desk", "connector_id": "rest", "config": { "base_url": "https://desk.example.com" } }),
    )
    .await;
    let (_sim, workflow) = alarm(&api, &env, "Desk").await;

    for (name, class) in [("Desk", "not_a_channel"), ("Missing", "not_found")] {
        let other = api
            .post(
                "ada",
                &format!("{}/workflows", env.project),
                json!({ "name": format!("to-{name}"), "definition": { "start": "t", "nodes": {
                    "t": { "type": "notify", "channel": name, "text": "hi" } } } }),
            )
            .await;
        let id = other.1["data"]["id"].as_str().unwrap().to_string();
        let (_, started) = api
            .post(
                "ada",
                &format!("{}/workflows/{id}/run", env.path),
                json!({}),
            )
            .await;
        let run = env
            .finished(&api, started["data"]["execution"]["id"].as_str().unwrap())
            .await;
        assert_eq!(run["status"], "failed", "{name}");
        assert_eq!(run["error"]["class"], class, "{name}");
    }
    let _ = workflow;
    assert!(chat.received.lock().unwrap().is_empty());
    assert!(env.deliveries(&api).await.is_empty());
}
