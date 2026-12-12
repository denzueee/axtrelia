#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Versions of a workflow and what runs where: a deployment is immediate outside production,
//! waits for a second person in production, and can be rolled back.

mod common;

use std::time::Duration;

use common::{Api, org_scope};
use control_api::access::Verb;
use reqwest::StatusCode;
use serde_json::{Value, json};

fn says(text: &str) -> Value {
    json!({ "start": "only", "nodes": { "only": { "type": "map", "output": { "says": text } } } })
}

struct Rig {
    api: Api,
    project: String,
    staging: String,
    production: String,
    workflow: String,
}

impl Rig {
    async fn new() -> Rig {
        let api = Api::start_with(|state| {
            state
                .with_keyring(common::test_keyring())
                .with_workflow_policy(workflows::Policy {
                    lease: Duration::from_secs(30),
                    max_attempts: 2,
                    backoff: Duration::from_millis(10),
                })
        })
        .await;
        let t = api.tenant("ada").await;
        let project = format!("/organizations/{}/projects/{}", t.org, t.project);
        let mut made = Vec::new();
        for (name, kind) in [("staging", "staging"), ("live", "production")] {
            let id = api
                .create(
                    "ada",
                    &format!("{project}/environments"),
                    json!({ "name": name, "kind": kind }),
                )
                .await;
            made.push(format!("{project}/environments/{id}"));
        }
        let workflow = api
            .create(
                "ada",
                &format!("{project}/workflows"),
                json!({ "name": "alarm", "definition": says("one") }),
            )
            .await;
        api.member(
            "ada",
            &t,
            "wsadmin",
            Some(("workspace_admin", org_scope(&t), None)),
        )
        .await;
        api.member(
            "ada",
            &t,
            "dev",
            Some(("integration_developer", org_scope(&t), None)),
        )
        .await;
        api.member("ada", &t, "ops", Some(("operator", org_scope(&t), None)))
            .await;
        api.member("ada", &t, "vera", Some(("viewer", org_scope(&t), None)))
            .await;
        let production = made.pop().unwrap();
        let staging = made.pop().unwrap();
        Rig {
            api,
            project,
            staging,
            production,
            workflow,
        }
    }

    /// Keeps the draft as a version, then changes the draft to say `next`.
    async fn version(&self, next: &str) -> i64 {
        let (status, made) = self
            .api
            .post(
                "ada",
                &format!("{}/workflows/{}/versions", self.project, self.workflow),
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let (status, _) = self
            .api
            .send(
                Verb::Patch,
                &format!("{}/workflows/{}", self.project, self.workflow),
                Some("ada"),
                Some(json!({ "definition": says(next) })),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        made["data"]["number"].as_i64().unwrap()
    }

    async fn deploy(&self, subject: &str, env: &str, version: i64) -> (StatusCode, Value) {
        self.api
            .post(
                subject,
                &format!("{env}/deployments"),
                json!({ "workflow": self.workflow, "version": version }),
            )
            .await
    }

    async fn decide(&self, subject: &str, env: &str, id: &str, what: &str) -> (StatusCode, Value) {
        self.api
            .post(
                subject,
                &format!("{env}/deployments/{id}/{what}"),
                json!({}),
            )
            .await
    }

    /// Starts a run and waits for it; returns the run with its steps.
    async fn run(&self, env: &str) -> (StatusCode, Value) {
        let (status, started) = self
            .api
            .post(
                "ada",
                &format!("{env}/workflows/{}/run", self.workflow),
                json!({}),
            )
            .await;
        if status != StatusCode::ACCEPTED {
            return (status, started);
        }
        let id = started["data"]["execution"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        for _ in 0..100 {
            let (_, body) = self.api.get("ada", &format!("{env}/executions/{id}")).await;
            if body["data"]["status"] != "running" {
                return (status, body["data"].clone());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("the run did not finish");
    }
}

fn said(run: &Value) -> &str {
    run["steps"][0]["output"]["says"].as_str().unwrap()
}

#[tokio::test]
async fn versions_are_kept_in_order_and_editing_the_draft_does_not_change_them() {
    let rig = Rig::new().await;
    assert_eq!(rig.version("two").await, 1);
    assert_eq!(rig.version("three").await, 2);

    let (_, list) = rig
        .api
        .get(
            "ada",
            &format!("{}/workflows/{}/versions", rig.project, rig.workflow),
        )
        .await;
    let numbers: Vec<i64> = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["number"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, [2, 1]);
    assert_eq!(
        list["data"][1]["definition"]["nodes"]["only"]["output"]["says"],
        "one"
    );
    assert_eq!(
        list["data"][0]["definition"]["nodes"]["only"]["output"]["says"],
        "two"
    );
    // A viewer reads them; only a designer makes one.
    let path = format!("{}/workflows/{}/versions", rig.project, rig.workflow);
    assert_eq!(rig.api.get("vera", &path).await.0, StatusCode::OK);
    assert_eq!(
        rig.api.post("vera", &path, json!({})).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        rig.api
            .post("dev", &path, json!({ "note": "x".repeat(201) }))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        rig.api
            .post("dev", &path, json!({ "note": "for the shutdown" }))
            .await
            .0,
        StatusCode::CREATED
    );
}

#[tokio::test]
async fn outside_production_a_deployment_takes_effect_and_runs_use_it() {
    let rig = Rig::new().await;
    rig.version("two").await;
    rig.version("three").await;

    // Before any deployment a test environment runs the draft, which now says "three".
    assert_eq!(said(&rig.run(&rig.staging).await.1), "three");

    let (status, made) = rig.deploy("dev", &rig.staging, 1).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    assert_eq!(made["data"]["status"], "active");
    let (_, run) = rig.run(&rig.staging).await;
    assert_eq!((said(&run), run["version"].as_i64()), ("one", Some(1)));

    let (_, second) = rig.deploy("dev", &rig.staging, 2).await;
    assert_eq!(second["data"]["status"], "active");
    assert_eq!(said(&rig.run(&rig.staging).await.1), "two");
    let (_, history) = rig
        .api
        .get("ada", &format!("{}/deployments", rig.staging))
        .await;
    let states: Vec<(i64, &str)> = history["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            (
                d["version"].as_i64().unwrap(),
                d["status"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(states, [(2, "active"), (1, "superseded")]);

    // Unknown versions, other workflows' ids and bad bodies are refused.
    assert_eq!(
        rig.deploy("dev", &rig.staging, 9).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        rig.deploy("dev", &rig.staging, 0).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, _) = rig
        .api
        .post(
            "dev",
            &format!("{}/deployments", rig.staging),
            json!({ "workflow": "wfl_nothing", "version": 1 }),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn production_runs_only_what_a_second_person_approved() {
    let rig = Rig::new().await;
    rig.version("two").await;

    // Nothing is deployed there, so nothing runs.
    let (status, refused) = rig.run(&rig.production).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");

    // A developer deploys outside production only (N-04); an operator cannot deploy at all.
    assert_eq!(
        rig.deploy("dev", &rig.production, 1).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        rig.deploy("ops", &rig.production, 1).await.0,
        StatusCode::FORBIDDEN
    );

    let (status, asked) = rig.deploy("wsadmin", &rig.production, 1).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{asked}");
    assert_eq!(asked["data"]["status"], "pending_approval");
    let id = asked["data"]["id"].as_str().unwrap().to_string();
    // Waiting is not deployed, and only one request waits at a time.
    assert_eq!(rig.run(&rig.production).await.0, StatusCode::CONFLICT);
    assert_eq!(
        rig.deploy("wsadmin", &rig.production, 1).await.0,
        StatusCode::CONFLICT
    );

    // The requester cannot approve (N-05); the attempt is kept in the audit log.
    let (status, own) = rig.decide("wsadmin", &rig.production, &id, "approve").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(own["error"]["code"], "SELF_APPROVAL_NOT_ALLOWED");
    // A developer cannot approve at all.
    assert_eq!(
        rig.decide("dev", &rig.production, &id, "approve").await.0,
        StatusCode::FORBIDDEN
    );
    let denied: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'deployment.approve' AND outcome = 'denied'",
    )
    .fetch_one(&rig.api.db.admin)
    .await
    .unwrap();
    assert_eq!(denied, 1);

    let (status, approved) = rig.decide("ada", &rig.production, &id, "approve").await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["data"]["status"], "active");
    assert_ne!(
        approved["data"]["decided_by"],
        approved["data"]["requested_by"]
    );
    let (_, run) = rig.run(&rig.production).await;
    assert_eq!((said(&run), run["version"].as_i64()), ("one", Some(1)));
    // Deciding twice changes nothing.
    assert_eq!(
        rig.decide("ada", &rig.production, &id, "approve").await.0,
        StatusCode::CONFLICT
    );

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE 'deployment.%' OR action = 'workflow.version'
          ORDER BY at, action",
    )
    .fetch_all(&rig.api.db.admin)
    .await
    .unwrap();
    assert!(actions.contains(&"workflow.version".to_string()));
    assert!(actions.contains(&"deployment.request".to_string()));
    assert!(actions.contains(&"deployment.approve".to_string()));

    // What is live and what waits is listed however much newer history there is.
    rig.version("three").await;
    let (_, again) = rig.deploy("wsadmin", &rig.production, 2).await;
    let again = again["data"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        rig.decide("ada", &rig.production, &again, "reject").await.0,
        StatusCode::OK
    );
    let (_, newest) = rig
        .api
        .get("ada", &format!("{}/deployments?limit=1", rig.production))
        .await;
    let seen: Vec<&str> = newest["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["status"].as_str().unwrap())
        .collect();
    assert_eq!(seen, ["rejected", "active"]);
}

#[tokio::test]
async fn two_changes_at_once_are_made_one_after_the_other() {
    let rig = Rig::new().await;
    for says in ["two", "three", "four"] {
        rig.version(says).await;
    }
    let (_, first) = rig.deploy("dev", &rig.staging, 1).await;
    assert_eq!(first["data"]["status"], "active");

    // Two deployments at the same moment: neither fails, and one is live at the end.
    let (a, b) = tokio::join!(
        rig.deploy("dev", &rig.staging, 2),
        rig.deploy("dev", &rig.staging, 3)
    );
    assert_eq!(
        (a.0, b.0),
        (StatusCode::CREATED, StatusCode::CREATED),
        "{a:?} {b:?}"
    );
    let (_, list) = rig
        .api
        .get("ada", &format!("{}/deployments", rig.staging))
        .await;
    let live = list["data"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["status"] == "active")
        .count();
    assert_eq!(live, 1);
}

#[tokio::test]
async fn a_refused_request_can_be_asked_again_and_a_rollback_goes_back_one_version() {
    let rig = Rig::new().await;
    rig.version("two").await;
    rig.version("three").await;

    let (_, first) = rig.deploy("wsadmin", &rig.production, 1).await;
    let id = first["data"]["id"].as_str().unwrap().to_string();
    let path = format!("{}/deployments/{id}/reject", rig.production);
    let (status, refused) = rig
        .api
        .post("ada", &path, json!({ "note": "not before the shutdown" }))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (
            refused["data"]["status"].as_str(),
            refused["data"]["note"].as_str()
        ),
        (Some("rejected"), Some("not before the shutdown"))
    );
    assert_eq!(
        rig.decide("ada", &rig.production, &id, "approve").await.0,
        StatusCode::CONFLICT
    );

    // Version 1, then 2, both approved.
    for version in [1, 2] {
        let (_, asked) = rig.deploy("wsadmin", &rig.production, version).await;
        let id = asked["data"]["id"].as_str().unwrap().to_string();
        assert_eq!(
            rig.decide("ada", &rig.production, &id, "approve").await.0,
            StatusCode::OK
        );
    }
    assert_eq!(said(&rig.run(&rig.production).await.1), "two");
    let (_, history) = rig
        .api
        .get("ada", &format!("{}/deployments?limit=1", rig.production))
        .await;
    let active = history["data"][0]["id"].as_str().unwrap().to_string();

    // Whoever may roll back, not only who may deploy: an operator can, a viewer cannot.
    assert_eq!(
        rig.decide("vera", &rig.production, &active, "rollback")
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (status, back) = rig
        .decide("ops", &rig.production, &active, "rollback")
        .await;
    assert_eq!(status, StatusCode::OK, "{back}");
    assert_eq!(
        (
            back["data"]["version"].as_i64(),
            back["data"]["status"].as_str()
        ),
        (Some(1), Some("active"))
    );
    assert_eq!(back["data"]["rollback_of"], active.as_str());
    assert_eq!(said(&rig.run(&rig.production).await.1), "one");
    // The one that was rolled back is history, and cannot be rolled back again.
    assert_eq!(
        rig.decide("ops", &rig.production, &active, "rollback")
            .await
            .0,
        StatusCode::CONFLICT
    );
    // Nothing is before version 1 any more.
    let new_active = back["data"]["id"].as_str().unwrap();
    assert_eq!(
        rig.decide("ops", &rig.production, new_active, "rollback")
            .await
            .0,
        StatusCode::CONFLICT
    );
}

#[tokio::test]
async fn another_organization_cannot_see_or_decide_anything_here() {
    let rig = Rig::new().await;
    rig.version("two").await;
    let (_, asked) = rig.deploy("wsadmin", &rig.production, 1).await;
    let id = asked["data"]["id"].as_str().unwrap().to_string();
    rig.api.tenant("eve").await;

    for path in [
        format!("{}/deployments", rig.production),
        format!("{}/workflows/{}/versions", rig.project, rig.workflow),
    ] {
        assert_eq!(
            rig.api.get("eve", &path).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    for what in ["approve", "reject", "rollback"] {
        assert_eq!(
            rig.decide("eve", &rig.production, &id, what).await.0,
            StatusCode::NOT_FOUND,
            "{what}"
        );
    }
    assert_eq!(
        rig.deploy("eve", &rig.production, 1).await.0,
        StatusCode::NOT_FOUND
    );
    // Nothing happened to it.
    let (_, list) = rig
        .api
        .get("ada", &format!("{}/deployments", rig.production))
        .await;
    assert_eq!(list["data"][0]["status"], "pending_approval");
}
