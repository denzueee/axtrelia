#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Edge runtimes through the API: the people who make and revoke them, and the signed calls a
//! runtime itself makes (enrol, bundle, readings, heartbeat).

mod common;

use common::{Api, Tenant, org_scope};
use edge_protocol::{
    Expect, SigningKey, VerifyingKey, encode_key, generate_key, sign_request, verify_bundle,
};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use time::OffsetDateTime;

struct Rig {
    api: Api,
    tenant: Tenant,
    environments: String,
    control: SigningKey,
}

impl Rig {
    async fn new() -> Rig {
        let control = generate_key().unwrap();
        let copy = SigningKey::from_bytes(&control.to_bytes());
        let api = Api::start_with(|state| {
            state
                .with_keyring(common::test_keyring())
                .with_signing_key(copy)
        })
        .await;
        let tenant = api.tenant("ada").await;
        for (subject, role) in [
            ("dev", "integration_developer"),
            ("vera", "viewer"),
            ("ops", "operator"),
        ] {
            api.member(
                "ada",
                &tenant,
                subject,
                Some((role, org_scope(&tenant), None)),
            )
            .await;
        }
        let environments = format!(
            "/organizations/{}/projects/{}/environments",
            tenant.org, tenant.project
        );
        Rig {
            api,
            tenant,
            environments,
            control,
        }
    }

    async fn environment(&self, kind: &str) -> String {
        let id = self
            .api
            .create(
                "ada",
                &self.environments,
                json!({ "name": kind, "kind": kind }),
            )
            .await;
        format!("{}/{id}", self.environments)
    }

    async fn runtime(&self, env: &str, name: &str) -> Device {
        let (status, made) = self
            .api
            .post("ada", &format!("{env}/runtimes"), json!({ "name": name }))
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        Device {
            base: self.api.base.trim_end_matches("/api/v1").to_string(),
            client: self.api.client.clone(),
            key: generate_key().unwrap(),
            org: self.tenant.org.clone(),
            id: made["data"]["id"].as_str().unwrap().to_string(),
            token: made["data"]["enrolment_token"]
                .as_str()
                .unwrap()
                .to_string(),
        }
    }

    fn control_public(&self) -> VerifyingKey {
        self.control.verifying_key()
    }
}

/// What a runtime is, from the outside: a key pair and the calls it signs.
struct Device {
    base: String,
    client: reqwest::Client,
    key: SigningKey,
    org: String,
    id: String,
    token: String,
}

impl Device {
    fn public(&self) -> String {
        encode_key(self.key.verifying_key().as_bytes())
    }

    async fn enrol_with(&self, token: &str, public: &str) -> (StatusCode, Value) {
        let response = self
            .client
            .post(format!("{}/runtime/v1/enrol", self.base))
            .json(&json!({ "token": token, "public_key": public }))
            .send()
            .await
            .unwrap();
        (
            response.status(),
            response.json().await.unwrap_or(Value::Null),
        )
    }

    async fn enrol(&self) -> (StatusCode, Value) {
        self.enrol_with(&self.token, &self.public()).await
    }

    /// A signed call; `sign_path` and `at` are what a forger would get wrong.
    #[allow(clippy::too_many_arguments)]
    async fn call_as(
        &self,
        method: Method,
        path: &str,
        body: &[u8],
        key: &SigningKey,
        who: (&str, &str),
        sign_path: &str,
        at: i64,
    ) -> (StatusCode, Value) {
        let header = sign_request(key, method.as_str(), sign_path, body, who.0, who.1, at);
        let response = self
            .client
            .request(method, format!("{}{path}", self.base))
            .header("authorization", header)
            .header("content-type", "application/json")
            .body(body.to_vec())
            .send()
            .await
            .unwrap();
        (
            response.status(),
            response.json().await.unwrap_or(Value::Null),
        )
    }

    async fn call(&self, method: Method, path: &str, body: &Value) -> (StatusCode, Value) {
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(body).unwrap()
        };
        self.call_as(
            method,
            path,
            &bytes,
            &self.key,
            (&self.org, &self.id),
            path,
            now(),
        )
        .await
    }
}

fn now() -> i64 {
    OffsetDateTime::now_utc().unix_timestamp()
}

fn reading(key: &str) -> Value {
    json!({ "key": key, "data_point": "Supply temperature",
            "occurred_at": "2026-12-13T10:00:00Z", "value": 24.5 })
}

#[tokio::test]
async fn a_runtime_is_made_with_a_token_that_is_shown_once() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let (status, made) = rig
        .api
        .post(
            "ada",
            &format!("{env}/runtimes"),
            json!({ "name": "Boiler room", "poll_seconds": 10 }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let data = &made["data"];
    assert!(data["id"].as_str().unwrap().starts_with("rtm_"));
    assert!(
        data["enrolment_token"]
            .as_str()
            .unwrap()
            .starts_with("axe1.")
    );
    assert_eq!(data["status"], "pending");
    assert_eq!(data["poll_seconds"], 10);

    let (_, listed) = rig.api.get("ada", &format!("{env}/runtimes")).await;
    assert_eq!(listed["data"].as_array().unwrap().len(), 1);
    assert_eq!(listed["data"][0]["name"], "Boiler room");
    // The token is not kept, so it cannot be shown again.
    assert!(listed["data"][0].get("enrolment_token").is_none());
    assert!(!listed.to_string().contains("axe1."));

    // Names are unique in an environment; the poll interval has bounds.
    let (status, _) = rig
        .api
        .post(
            "ada",
            &format!("{env}/runtimes"),
            json!({ "name": "Boiler room" }),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    for bad in [4, 3601, 0, -1] {
        let (status, body) = rig
            .api
            .post(
                "ada",
                &format!("{env}/runtimes"),
                json!({ "name": "x", "poll_seconds": bad }),
            )
            .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }
    let (status, _) = rig
        .api
        .post("ada", &format!("{env}/runtimes"), json!({ "name": "  " }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn who_may_make_a_runtime_follows_the_environment() {
    let rig = Rig::new().await;
    let staging = rig.environment("staging").await;
    let production = rig.environment("production").await;

    // A developer manages runtimes where nothing is live, and only looks in production.
    let (status, _) = rig
        .api
        .post(
            "dev",
            &format!("{staging}/runtimes"),
            json!({ "name": "a" }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, _) = rig
        .api
        .post(
            "dev",
            &format!("{production}/runtimes"),
            json!({ "name": "a" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        rig.api
            .get("dev", &format!("{production}/runtimes"))
            .await
            .0,
        StatusCode::OK
    );

    // Operators and viewers look; they do not make.
    for subject in ["ops", "vera"] {
        assert_eq!(
            rig.api.get(subject, &format!("{staging}/runtimes")).await.0,
            StatusCode::OK
        );
        let (status, _) = rig
            .api
            .post(
                subject,
                &format!("{staging}/runtimes"),
                json!({ "name": "b" }),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{subject}");
    }
    let device = rig.runtime(&staging, "to revoke").await;
    let revoke = format!("{staging}/runtimes/{}/revoke", device.id);
    assert_eq!(
        rig.api.post("vera", &revoke, json!({})).await.0,
        StatusCode::FORBIDDEN
    );

    // Somebody from another organization finds nothing.
    let other = rig.api.tenant("mallory").await;
    let path = format!(
        "/organizations/{}/projects/{}/environments/{}/runtimes",
        other.org,
        other.project,
        staging.rsplit('/').next().unwrap()
    );
    assert_eq!(rig.api.get("mallory", &path).await.0, StatusCode::NOT_FOUND);
    let theirs = format!(
        "/organizations/{}/projects/{}/environments/{}/runtimes",
        rig.tenant.org,
        rig.tenant.project,
        staging.rsplit('/').next().unwrap()
    );
    assert!(matches!(
        rig.api.get("mallory", &theirs).await.0,
        StatusCode::NOT_FOUND | StatusCode::FORBIDDEN
    ));
}

#[tokio::test]
async fn a_token_enrols_a_runtime_once() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;

    let (status, answer) = device.enrol().await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["data"]["runtime"], device.id);
    assert_eq!(answer["data"]["organization"], rig.tenant.org);
    assert_eq!(
        answer["data"]["signing_key"],
        encode_key(rig.control_public().as_bytes())
    );

    // The same token, again, from the same runtime or from another key: refused.
    assert_eq!(device.enrol().await.0, StatusCode::FORBIDDEN);
    let thief = generate_key().unwrap();
    assert_eq!(
        device
            .enrol_with(&device.token, &encode_key(thief.verifying_key().as_bytes()))
            .await
            .0,
        StatusCode::FORBIDDEN
    );

    let (_, listed) = rig.api.get("ada", &format!("{env}/runtimes")).await;
    assert_eq!(listed["data"][0]["status"], "active");
    assert!(listed["data"][0]["enrolled_at"].is_string());
}

#[tokio::test]
async fn a_token_that_is_wrong_enrols_nothing() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;
    let public = device.public();

    let mut wrong = device.token.clone();
    wrong.pop();
    wrong.push('x');
    for token in [
        wrong.as_str(),
        "axe1.org_x.rtm_y.z",
        "garbage",
        "",
        "axe1...",
    ] {
        let (status, _) = device.enrol_with(token, &public).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{token}");
    }
    // A key that is not a key is the caller's mistake, said so.
    let (status, body) = device.enrol_with(&device.token, "AAAA").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    // None of that used the token up.
    assert_eq!(device.enrol().await.0, StatusCode::OK);
}

#[tokio::test]
async fn enrolment_needs_a_signing_key_on_the_control_plane() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let env = format!(
        "/organizations/{}/projects/{}/environments",
        t.org, t.project
    );
    let id = api
        .create("ada", &env, json!({ "name": "staging", "kind": "staging" }))
        .await;
    let (_, made) = api
        .post(
            "ada",
            &format!("{env}/{id}/runtimes"),
            json!({ "name": "gate" }),
        )
        .await;
    let key = generate_key().unwrap();
    let response = api
        .client
        .post(format!(
            "{}/runtime/v1/enrol",
            api.base.trim_end_matches("/api/v1")
        ))
        .json(&json!({
            "token": made["data"]["enrolment_token"],
            "public_key": encode_key(key.verifying_key().as_bytes()),
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_runtime_gets_a_bundle_it_can_check() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;
    device.enrol().await;

    let (status, answer) = device
        .call(Method::GET, "/runtime/v1/bundle", &Value::Null)
        .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let signed: edge_protocol::SignedBundle =
        serde_json::from_value(answer["data"].clone()).unwrap();
    let environment = env.rsplit('/').next().unwrap();
    let bundle = verify_bundle(
        &signed,
        &rig.control_public(),
        &Expect {
            organization: &rig.tenant.org,
            environment,
            runtime: &device.id,
            running: None,
        },
    )
    .unwrap();
    assert_eq!(bundle.runtime, device.id);
    assert!(bundle.sequence > 0);

    // A bundle made for another runtime does not verify as this one's.
    let other = rig.runtime(&env, "other").await;
    assert!(
        verify_bundle(
            &signed,
            &rig.control_public(),
            &Expect {
                organization: &rig.tenant.org,
                environment,
                runtime: &other.id,
                running: None,
            },
        )
        .is_err()
    );

    // Asking for it is how the control plane learns the runtime is alive.
    let (_, listed) = rig.api.get("ada", &format!("{env}/runtimes")).await;
    let seen = listed["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == device.id)
        .unwrap();
    assert!(seen["last_seen_at"].is_string());
}

#[tokio::test]
async fn a_call_that_is_not_properly_signed_is_refused_the_same_way() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;
    let stranger = rig.runtime(&env, "stranger").await;
    device.enrol().await;
    stranger.enrol().await;
    let path = "/runtime/v1/bundle";
    let me = (device.org.as_str(), device.id.as_str());

    let mut answers = Vec::new();
    // No header at all.
    let bare = device
        .client
        .get(format!("{}{path}", device.base))
        .send()
        .await
        .unwrap();
    answers.push((bare.status(), bare.text().await.unwrap()));
    // A signature made over another path.
    answers.push(
        device
            .call_as(
                Method::GET,
                path,
                b"",
                &device.key,
                me,
                "/runtime/v1/readings",
                now(),
            )
            .await
            .into_text(),
    );
    // Too old, and too far ahead.
    for skew in [-3600, 3600] {
        answers.push(
            device
                .call_as(Method::GET, path, b"", &device.key, me, path, now() + skew)
                .await
                .into_text(),
        );
    }
    // Signed with a key that is not this runtime's.
    let forged = generate_key().unwrap();
    answers.push(
        device
            .call_as(Method::GET, path, b"", &forged, me, path, now())
            .await
            .into_text(),
    );
    // Another runtime's key, under this runtime's name.
    answers.push(
        device
            .call_as(Method::GET, path, b"", &stranger.key, me, path, now())
            .await
            .into_text(),
    );
    // This runtime's key, claiming to be in another organization.
    answers.push(
        device
            .call_as(
                Method::GET,
                path,
                b"",
                &device.key,
                ("org_00000000000000000000000000", &device.id),
                path,
                now(),
            )
            .await
            .into_text(),
    );
    for (status, body) in &answers {
        assert_eq!(*status, StatusCode::UNAUTHORIZED, "{body}");
    }
    // Nothing tells a caller which of these it got wrong: the error is the same each time.
    let errors: Vec<Value> = answers
        .iter()
        .map(|(_, body)| {
            let error = &serde_json::from_str::<Value>(body).unwrap()["error"];
            json!([error["code"], error["message"]])
        })
        .collect();
    assert_eq!(errors[0][0], "UNAUTHENTICATED");
    assert!(
        errors.windows(2).all(|pair| pair[0] == pair[1]),
        "{errors:?}"
    );

    // A body changed after signing.
    let signed_body = serde_json::to_vec(&json!({ "readings": [reading("a")] })).unwrap();
    let sent_body = serde_json::to_vec(&json!({ "readings": [reading("b")] })).unwrap();
    let header = sign_request(
        &device.key,
        "POST",
        "/runtime/v1/readings",
        &signed_body,
        me.0,
        me.1,
        now(),
    );
    let response = device
        .client
        .post(format!("{}/runtime/v1/readings", device.base))
        .header("authorization", header)
        .header("content-type", "application/json")
        .body(sent_body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // And the real thing still works.
    assert_eq!(
        device.call(Method::GET, path, &Value::Null).await.0,
        StatusCode::OK
    );
}

trait IntoText {
    fn into_text(self) -> (StatusCode, String);
}

impl IntoText for (StatusCode, Value) {
    fn into_text(self) -> (StatusCode, String) {
        (self.0, self.1.to_string())
    }
}

#[tokio::test]
async fn a_runtime_that_was_never_enrolled_or_was_revoked_is_not_heard() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;
    // The runtime exists, but has no key yet.
    assert_eq!(
        device
            .call(Method::GET, "/runtime/v1/bundle", &Value::Null)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    device.enrol().await;
    assert_eq!(
        device
            .call(Method::GET, "/runtime/v1/bundle", &Value::Null)
            .await
            .0,
        StatusCode::OK
    );
    let (status, revoked) = rig
        .api
        .post(
            "ada",
            &format!("{env}/runtimes/{}/revoke", device.id),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["data"]["status"], "revoked");
    for (method, path, body) in [
        (Method::GET, "/runtime/v1/bundle", Value::Null),
        (
            Method::POST,
            "/runtime/v1/readings",
            json!({ "readings": [reading("k")] }),
        ),
        (
            Method::POST,
            "/runtime/v1/heartbeat",
            json!({ "bundle_sequence": 1, "buffered": 0, "dropped": 0 }),
        ),
    ] {
        assert_eq!(
            device.call(method, path, &body).await.0,
            StatusCode::UNAUTHORIZED,
            "{path}"
        );
    }
    // A revoked runtime cannot enrol again with an old token either.
    assert_eq!(device.enrol().await.0, StatusCode::FORBIDDEN);
    // Revoking twice is not an error that matters, and an unknown runtime is not found.
    let (status, _) = rig
        .api
        .post(
            "ada",
            &format!("{env}/runtimes/rtm_00000000000000000000000000/revoke"),
            json!({}),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn readings_sent_twice_are_stored_once() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;
    device.enrol().await;
    let path = "/runtime/v1/readings";

    let batch = json!({ "readings": [reading("a"), reading("b")] });
    let (status, first) = device.call(Method::POST, path, &batch).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["data"], json!({ "stored": 2, "duplicates": 0 }));
    // The answer was lost, so the runtime sends it again, with one more.
    let again = json!({ "readings": [reading("a"), reading("b"), reading("c")] });
    let (_, second) = device.call(Method::POST, path, &again).await;
    assert_eq!(second["data"], json!({ "stored": 1, "duplicates": 2 }));

    let (_, seen) = rig
        .api
        .get(
            "vera",
            &format!("{env}/runtimes/{}/readings?limit=10", device.id),
        )
        .await;
    assert_eq!(seen["data"].as_array().unwrap().len(), 3, "{seen}");
    assert_eq!(seen["data"][0]["data_point"], "Supply temperature");
    assert_eq!(seen["data"][0]["value"], 24.5);

    // Limits: nothing, too many, a key that is empty, a time that is not a time.
    let many: Vec<Value> = (0..501).map(|i| reading(&format!("k{i}"))).collect();
    for bad in [
        json!({ "readings": [] }),
        json!({ "readings": many }),
        json!({ "readings": [reading("")] }),
        json!({ "readings": [{ "key": "t", "data_point": "p", "occurred_at": "yesterday", "value": 1 }] }),
        json!({ "nope": 1 }),
    ] {
        let (status, body) = device.call(Method::POST, path, &bad).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    }
    let full: Vec<Value> = (0..500).map(|i| reading(&format!("full{i}"))).collect();
    let (status, body) = device
        .call(Method::POST, path, &json!({ "readings": full }))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["data"]["stored"], 500);
}

#[tokio::test]
async fn a_heartbeat_tells_the_screen_what_the_runtime_holds() {
    let rig = Rig::new().await;
    let env = rig.environment("staging").await;
    let device = rig.runtime(&env, "gate").await;
    device.enrol().await;
    let (status, body) = device
        .call(
            Method::POST,
            "/runtime/v1/heartbeat",
            &json!({ "bundle_sequence": 42, "buffered": 7, "dropped": 3 }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, listed) = rig.api.get("ada", &format!("{env}/runtimes")).await;
    let seen = &listed["data"][0];
    assert_eq!(seen["bundle_sequence"], 42);
    assert_eq!(seen["buffered"], 7);
    assert_eq!(seen["dropped"], 3);
    assert!(seen["last_seen_at"].is_string());
}
