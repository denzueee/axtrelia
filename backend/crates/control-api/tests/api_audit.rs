#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Reading the audit trail: who may, paging that loses nothing, filters, and tenants that
//! cannot see each other's.

mod common;

use common::{Api, org_scope};
use control_api::access::Verb;
use reqwest::StatusCode;
use serde_json::{Value, json};

async fn rig() -> (Api, common::Tenant) {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    for (subject, role) in [
        ("audrey", "auditor"),
        ("vera", "viewer"),
        ("ops", "operator"),
    ] {
        api.member("ada", &t, subject, Some((role, org_scope(&t), None)))
            .await;
    }
    (api, t)
}

fn events(body: &Value) -> Vec<Value> {
    body["data"]["events"].as_array().unwrap().clone()
}

#[tokio::test]
async fn the_trail_lists_what_happened_newest_first_with_who_did_it() {
    let (api, t) = rig().await;
    let (status, body) = api
        .get("ada", &format!("/organizations/{}/audit-events", t.org))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let all = events(&body);
    assert!(all.len() >= 3, "{body}");
    let times: Vec<&str> = all.iter().map(|e| e["at"].as_str().unwrap()).collect();
    assert!(times.windows(2).all(|pair| pair[0] >= pair[1]), "{times:?}");
    let made = all
        .iter()
        .find(|e| e["action"] == "workspace.create")
        .unwrap_or_else(|| panic!("no workspace.create in {all:?}"));
    assert_eq!(made["actor_type"], "user");
    assert_eq!(made["actor_name"], "ada");
    assert!(made["actor_id"].as_str().unwrap().starts_with("usr_"));
    assert!(made["id"].as_str().unwrap().starts_with("aud_"));
    assert!(
        made["resource_id"].as_str().unwrap().starts_with("wsp_"),
        "{made}"
    );
    assert_eq!(made["outcome"], "allowed");
    assert!(made["request_id"].as_str().unwrap().starts_with("req_"));
    assert_eq!(body["data"]["next"], Value::Null);
}

#[tokio::test]
async fn paging_visits_every_entry_once() {
    let (api, t) = rig().await;
    let path = format!("/organizations/{}/audit-events", t.org);
    let (_, full) = api.get("ada", &format!("{path}?limit=200")).await;
    let all: Vec<String> = events(&full)
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    assert!(all.len() > 3);

    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..all.len() + 1 {
        let url = match &cursor {
            Some(before) => format!("{path}?limit=2&before={before}"),
            None => format!("{path}?limit=2"),
        };
        let (status, page) = api.get("ada", &url).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let got = events(&page);
        assert!(got.len() <= 2);
        seen.extend(got.iter().map(|e| e["id"].as_str().unwrap().to_string()));
        match page["data"]["next"].as_str() {
            Some(next) => cursor = Some(next.to_string()),
            None => break,
        }
    }
    assert_eq!(seen, all, "every entry once, in the same order");
}

#[tokio::test]
async fn the_trail_can_be_narrowed_by_action_and_outcome() {
    let (api, t) = rig().await;
    let path = format!("/organizations/{}/audit-events", t.org);
    let (_, workspaces) = api.get("ada", &format!("{path}?action=workspace.")).await;
    let found = events(&workspaces);
    assert!(!found.is_empty());
    assert!(
        found
            .iter()
            .all(|e| e["action"].as_str().unwrap().starts_with("workspace."))
    );
    // The filter is a prefix and not a pattern: a percent sign matches nothing special.
    let (_, wild) = api.get("ada", &format!("{path}?action=%25")).await;
    assert!(events(&wild).is_empty());

    // A refusal is in the trail, as denied, with who was refused.
    let project = format!("/organizations/{}/projects/{}", t.org, t.project);
    let (status, _) = api
        .post(
            "vera",
            &format!("{project}/environments"),
            json!({ "name": "x", "kind": "staging" }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, denied) = api.get("ada", &format!("{path}?outcome=denied")).await;
    let refused = events(&denied);
    assert!(!refused.is_empty(), "{denied}");
    assert!(refused.iter().all(|e| e["outcome"] == "denied"));
    assert_eq!(refused[0]["actor_name"], "vera");
    let (_, allowed) = api.get("ada", &format!("{path}?outcome=allowed")).await;
    assert!(events(&allowed).iter().all(|e| e["outcome"] == "allowed"));
}

#[tokio::test]
async fn bad_parameters_are_refused_and_the_limit_is_kept_in_bounds() {
    let (api, t) = rig().await;
    let path = format!("/organizations/{}/audit-events", t.org);
    for bad in [
        "outcome=maybe",
        "before=garbage",
        "before=aud_000000000000000000000000000000000",
        &format!("action={}", "a".repeat(101)),
    ] {
        let (status, body) = api.get("ada", &format!("{path}?{bad}")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad}: {body}");
    }
    let (_, one) = api.get("ada", &format!("{path}?limit=0")).await;
    assert_eq!(events(&one).len(), 1);
    let (_, negative) = api.get("ada", &format!("{path}?limit=-5")).await;
    assert_eq!(events(&negative).len(), 1);
    let (_, huge) = api.get("ada", &format!("{path}?limit=100000")).await;
    assert!(events(&huge).len() <= 200);
    // A cursor from nowhere is not an error: it is older than nothing.
    let (status, none) = api
        .get(
            "ada",
            &format!("{path}?before=aud_00000000000000000000000000000000"),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{none}");
}

#[tokio::test]
async fn only_those_who_review_may_read_it_and_only_their_own_organization() {
    let (api, t) = rig().await;
    let path = format!("/organizations/{}/audit-events", t.org);
    assert_eq!(api.get("audrey", &path).await.0, StatusCode::OK);
    for subject in ["vera", "ops"] {
        assert_eq!(
            api.get(subject, &path).await.0,
            StatusCode::FORBIDDEN,
            "{subject}"
        );
    }
    let (status, _) = api.send(Verb::Get, &path, None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let other = api.tenant("mallory").await;
    assert_eq!(api.get("mallory", &path).await.0, StatusCode::NOT_FOUND);
    let theirs = format!("/organizations/{}/audit-events", other.org);
    let (_, mine) = api.get("ada", &path).await;
    let (_, hers) = api.get("mallory", &theirs).await;
    let mine_ids: Vec<String> = events(&mine)
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect();
    for event in events(&hers) {
        assert!(!mine_ids.contains(&event["id"].as_str().unwrap().to_string()));
    }
    // Her cursor from another organization finds nothing of mine either.
    let cursor = events(&mine)[0]["id"].as_str().unwrap().to_string();
    let (_, crossed) = api
        .get("mallory", &format!("{theirs}?before={cursor}"))
        .await;
    assert!(
        events(&crossed)
            .iter()
            .all(|e| e["actor_name"] == "mallory")
    );
}
