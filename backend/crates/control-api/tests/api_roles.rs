#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The list of default roles that a person choosing one reads.

mod common;

use common::{Api, org_scope};
use reqwest::StatusCode;
use serde_json::Value;

fn held(role: &Value, permission: &str) -> Option<bool> {
    role["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["permission"] == permission)
        .map(|p| p["restricted"].as_bool().unwrap())
}

#[tokio::test]
async fn the_roles_say_what_each_holds_and_where_it_is_held_only_outside_production() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    api.member("ada", &t, "vera", Some(("viewer", org_scope(&t), None)))
        .await;
    let path = format!("/organizations/{}/roles", t.org);

    let (status, body) = api.get("ada", &path).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let roles = body["data"].as_array().unwrap();
    let names: Vec<&str> = roles.iter().map(|r| r["name"].as_str().unwrap()).collect();
    for expected in [
        "organization_owner",
        "organization_admin",
        "workspace_admin",
        "project_admin",
        "integration_developer",
        "operator",
    ] {
        assert!(names.contains(&expected), "{names:?}");
    }
    let find = |name: &str| roles.iter().find(|r| r["name"] == name).unwrap();
    assert_eq!(held(find("organization_owner"), "audit.view"), Some(false));
    assert_eq!(
        held(find("organization_owner"), "runtime.manage"),
        Some(false)
    );
    // A developer manages runtimes only where nothing is live.
    assert_eq!(
        held(find("integration_developer"), "runtime.manage"),
        Some(true)
    );
    assert_eq!(held(find("operator"), "runtime.manage"), None);
    assert_eq!(held(find("operator"), "runtime.view"), Some(false));

    // Choosing a role is for those who hand them out.
    assert_eq!(api.get("vera", &path).await.0, StatusCode::FORBIDDEN);
    let other = api.tenant("mallory").await;
    assert_eq!(
        api.get("mallory", &format!("/organizations/{}/roles", t.org))
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        api.get("mallory", &format!("/organizations/{}/roles", other.org))
            .await
            .0,
        StatusCode::OK
    );
}
