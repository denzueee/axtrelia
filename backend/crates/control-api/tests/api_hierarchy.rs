#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! End-to-end tests of the organization and hierarchy endpoints: a real server, a real
//! database with row-level security, real signed tokens. The negative cases are generated from
//! the endpoint declarations, so a new endpoint is covered without writing a test for it.
//! N-01, N-02 and N-06 refer to docs/04-tenancy-rbac.md.

mod common;

use common::{Api, Tenant, org_scope};
use control_api::access::{Access, Endpoint, Verb};
use control_api::{AppState, router, v1};
use http_body_util::BodyExt;
use reqwest::StatusCode;
use serde_json::{Value, json};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{OrganizationId, ProjectId, RoleBindingId, TenantContext, UserId, WorkspaceId};
use tenancy::Actor;
use tenancy::memberships::{self, MembershipStatus};
use test_support::idp::TestIdp;
use time::{Duration, OffsetDateTime};
use tower::ServiceExt;

fn endpoints() -> Vec<Endpoint> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody@127.0.0.1:1/none")
        .unwrap();
    v1::api(AppState::new(pool, TestIdp::new().authenticator()))
        .endpoints()
        .to_vec()
}

/// Real ids for the routes that name one thing.
struct Targets {
    member: String,
    binding: String,
    new_user: String,
    environment: String,
    connection: String,
    channel: String,
    asset: String,
    point: String,
    runtime: String,
    workflow: String,
    execution: String,
    /// Deployments in production, which the owner did not ask for and so may decide:
    /// the first is approved, the second refused, and the third (the one approved first) is
    /// rolled back. The endpoints are called in that order.
    production: String,
    approve: String,
    reject: String,
    rollback: String,
}

impl Targets {
    async fn prepare(api: &Api, owner: &Tenant) -> Targets {
        let member = api
            .member(
                "owner",
                owner,
                "target",
                Some(("viewer", org_scope(owner), None)),
            )
            .await;
        let binding: uuid::Uuid =
            sqlx::query_scalar("SELECT id FROM role_bindings WHERE membership_id = $1")
                .bind(member.0)
                .fetch_one(&api.db.admin)
                .await
                .unwrap();
        let environment = api
            .create(
                "owner",
                &format!(
                    "/organizations/{}/projects/{}/environments",
                    owner.org, owner.project
                ),
                json!({ "name": "Target", "kind": "staging" }),
            )
            .await;
        let connection = api
            .create(
                "owner",
                &format!(
                    "/organizations/{}/projects/{}/environments/{environment}/connections",
                    owner.org, owner.project
                ),
                json!({ "name": "Target", "connector_id": "rest", "config": unreachable() }),
            )
            .await;
        let channel = api
            .create(
                "owner",
                &format!(
                    "/organizations/{}/projects/{}/environments/{environment}/connections",
                    owner.org, owner.project
                ),
                json!({
                    "name": "Alerts", "connector_id": "discord", "config": {},
                    "credentials": { "webhook_url": "https://discord.com/api/webhooks/1234567890123456789/abcdefghijklmnopqrstuvwxyz" },
                }),
            )
            .await;
        let in_environment = format!(
            "/organizations/{}/projects/{}/environments/{environment}",
            owner.org, owner.project
        );
        let asset = api
            .create(
                "owner",
                &format!("{in_environment}/assets"),
                json!({ "name": "Target" }),
            )
            .await;
        let point = api
            .create(
                "owner",
                &format!("{in_environment}/data-points"),
                json!({
                    "name": "Target", "asset_id": asset, "connection_id": connection,
                    "operation": "get", "input": { "path": "/status" },
                }),
            )
            .await;
        let runtime = api
            .create(
                "owner",
                &format!("{in_environment}/runtimes"),
                json!({ "name": "Target" }),
            )
            .await;
        let workflow = api
            .create(
                "owner",
                &format!(
                    "/organizations/{}/projects/{}/workflows",
                    owner.org, owner.project
                ),
                json!({ "name": "Target", "definition": trivial() }),
            )
            .await;
        let (_, started) = api
            .post(
                "owner",
                &format!("{in_environment}/workflows/{workflow}/run"),
                json!({}),
            )
            .await;
        let execution = started["data"]["execution"]["id"]
            .as_str()
            .unwrap()
            .to_string();
        // Releases: three versions of the workflow and another of a second one, asked for in
        // production by an administrator, so that the owner may approve and refuse them.
        let project = format!("/organizations/{}/projects/{}", owner.org, owner.project);
        api.member(
            "owner",
            owner,
            "releaser",
            Some(("workspace_admin", org_scope(owner), None)),
        )
        .await;
        let production = api
            .create(
                "owner",
                &format!("{project}/environments"),
                json!({ "name": "Live", "kind": "production" }),
            )
            .await;
        let live = format!("{project}/environments/{production}/deployments");
        let other = api
            .create(
                "owner",
                &format!("{project}/workflows"),
                json!({ "name": "Other", "definition": trivial() }),
            )
            .await;
        for flow in [&workflow, &workflow, &workflow, &other] {
            let (status, _) = api
                .post(
                    "owner",
                    &format!("{project}/workflows/{flow}/versions"),
                    json!({}),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED);
        }
        let ask = async |flow: &str, version: u32| -> String {
            let (status, made) = api
                .post(
                    "releaser",
                    &live,
                    json!({ "workflow": flow, "version": version }),
                )
                .await;
            assert_eq!(status, StatusCode::ACCEPTED, "{made}");
            made["data"]["id"].as_str().unwrap().to_string()
        };
        for version in [1, 2] {
            let id = ask(&workflow, version).await;
            let (status, _) = api
                .post("owner", &format!("{live}/{id}/approve"), json!({}))
                .await;
            assert_eq!(status, StatusCode::OK);
        }
        let approve = ask(&workflow, 3).await;
        let reject = ask(&other, 1).await;
        Targets {
            production,
            rollback: approve.clone(),
            approve,
            reject,
            environment,
            connection,
            channel,
            asset,
            point,
            runtime,
            workflow,
            execution,
            member: member.public(),
            binding: RoleBindingId(binding).public(),
            new_user: api.user("newcomer").await.public(),
        }
    }

    fn fill(&self, path: &str, tenant: &Tenant) -> String {
        let filled = path
            .replace("{org}", &tenant.org)
            .replace("{ws}", &tenant.ws)
            .replace("{project}", &tenant.project)
            .replace(
                "{env}",
                if path.contains("{deployment}") {
                    &self.production
                } else {
                    &self.environment
                },
            )
            .replace(
                "{deployment}",
                if path.ends_with("/approve") {
                    &self.approve
                } else if path.ends_with("/reject") {
                    &self.reject
                } else {
                    &self.rollback
                },
            )
            .replace("{connection}", &self.connection)
            .replace("{asset}", &self.asset)
            .replace("{point}", &self.point)
            .replace("{runtime}", &self.runtime)
            .replace("{workflow}", &self.workflow)
            .replace("{execution}", &self.execution)
            .replace("{member}", &self.member)
            .replace("{binding}", &self.binding);
        assert!(
            !filled.contains('{'),
            "teach the test the placeholder in {path}"
        );
        filled
    }

    /// A body every current POST and PATCH endpoint accepts. Role bindings refuse unknown
    /// fields, so that route gets its own.
    fn body(&self, endpoint: &Endpoint) -> Option<Value> {
        match endpoint.verb {
            Verb::Get | Verb::Delete => None,
            Verb::Patch => Some(json!({ "writes": false })),
            Verb::Post if endpoint.path.ends_with("/role-bindings") => {
                Some(json!({ "role": "viewer", "scope_type": "organization" }))
            }
            Verb::Post => Some(json!({
                "name": "Generated",
                "kind": "staging",
                "user_id": self.new_user,
                "status": "active",
                "connector_id": "rest",
                "config": unreachable(),
                "asset_id": self.asset,
                "connection_id": self.connection,
                "channel": self.channel,
                "workflow": self.workflow,
                "version": 1,
                "operation": "get",
                "input": { "path": "/generated" },
                "definition": trivial(),
            })),
        }
    }
}

/// A workflow that needs nothing outside to finish.
fn trivial() -> Value {
    json!({ "start": "only", "nodes": { "only": { "type": "map", "output": { "ok": true } } } })
}

/// Settings that are valid and lead nowhere, so a generated connection test ends quickly.
fn unreachable() -> Value {
    json!({ "base_url": "https://nothing.invalid" })
}

#[tokio::test]
async fn every_declared_endpoint_enforces_its_declaration() {
    let api = Api::start().await;
    let owner = api.tenant("owner").await;
    // A member with no role binding at all, and a viewer of the whole organization.
    api.member("owner", &owner, "no-role", None).await;
    api.member(
        "owner",
        &owner,
        "viewer",
        Some(("viewer", org_scope(&owner), None)),
    )
    .await;
    api.tenant("stranger").await;
    let targets = Targets::prepare(&api, &owner).await;

    let endpoints = endpoints();
    let viewer = authz::roles::find("viewer").unwrap();
    assert!(endpoints.len() >= 50, "endpoint table is missing entries");
    for endpoint in &endpoints {
        let path = targets.fill(endpoint.path, &owner);
        let label = format!("{:?} {}", endpoint.verb, endpoint.path);
        let call = async |subject: Option<&str>| {
            api.send(endpoint.verb, &path, subject, targets.body(endpoint))
                .await
                .0
        };

        assert_eq!(call(None).await, StatusCode::UNAUTHORIZED, "{label}");
        if endpoint.access == Access::SignedIn {
            continue;
        }
        // Someone from another organization learns nothing about this one.
        assert_eq!(
            call(Some("stranger")).await,
            StatusCode::NOT_FOUND,
            "{label}"
        );
        // Below the organization, a node the member cannot see looks missing.
        let below = endpoint.path.contains("{ws}") || endpoint.path.contains("{project}");
        let unseen = if below {
            StatusCode::NOT_FOUND
        } else {
            StatusCode::FORBIDDEN
        };
        match endpoint.access {
            Access::Requires(permission) => {
                assert_eq!(call(Some("no-role")).await, unseen, "{label}");
                if viewer.holds(permission) {
                    assert_eq!(call(Some("viewer")).await, StatusCode::OK, "{label}");
                } else {
                    assert_eq!(call(Some("viewer")).await, StatusCode::FORBIDDEN, "{label}");
                }
            }
            Access::Member => {
                assert_eq!(call(Some("viewer")).await, StatusCode::OK, "{label}");
                // Membership without a grant shows nothing.
                assert_eq!(
                    call(Some("no-role")).await,
                    StatusCode::NOT_FOUND,
                    "{label}"
                );
            }
            Access::SignedIn => {}
        }
        let owner_status = call(Some("owner")).await;
        assert!(owner_status.is_success(), "{label}: {owner_status}");
    }
}

#[tokio::test]
async fn an_owner_builds_and_reads_the_hierarchy_and_each_step_is_audited() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let environments = format!(
        "/organizations/{}/projects/{}/environments",
        t.org, t.project
    );
    let env = api
        .create(
            "ada",
            &environments,
            json!({ "name": "prod", "kind": "production" }),
        )
        .await;
    assert!(env.starts_with("env_"));
    assert!(t.org.starts_with("org_") && t.ws.starts_with("wsp_") && t.project.starts_with("prj_"));

    let (_, org) = api.get("ada", &format!("/organizations/{}", t.org)).await;
    assert_eq!(org["data"]["name"], "ada");
    let (_, list) = api.get("ada", &environments).await;
    assert_eq!(list["data"][0]["id"], env);
    assert_eq!(list["data"][0]["kind"], "production");
    assert_eq!(list["data"][0]["project_id"], t.project);
    let (_, me) = api.get("ada", "/me").await;
    assert_eq!(me["data"]["memberships"][0]["organization_id"], t.org);

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE '%.create' ORDER BY action",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "environment.create",
            "organization.create",
            "project.create",
            "workspace.create"
        ]
    );
    let without_request: i64 =
        sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE request_id IS NULL")
            .fetch_one(&api.db.admin)
            .await
            .unwrap();
    assert_eq!(without_request, 0);
}

#[tokio::test]
async fn n01_another_organizations_resources_are_not_found_by_id() {
    let api = Api::start().await;
    let a = api.tenant("ada").await;
    let b = api.tenant("bob").await;

    for path in [
        // Bob's ids under Ada's organization, and Ada asking for Bob's organization.
        format!("/organizations/{}/workspaces/{}/projects", a.org, b.ws),
        format!(
            "/organizations/{}/projects/{}/environments",
            a.org, b.project
        ),
        format!("/organizations/{}", b.org),
        format!("/organizations/{}/workspaces/{}/projects", b.org, b.ws),
    ] {
        let (status, body) = api.get("ada", &path).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {body}");
        assert_eq!(body["error"]["code"], "NOT_FOUND");
    }
    let (status, _) = api
        .post(
            "ada",
            &format!("/organizations/{}/workspaces/{}/projects", a.org, b.ws),
            json!({ "name": "Stolen" }),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn n02_an_organization_id_in_the_body_is_ignored() {
    let api = Api::start().await;
    let a = api.tenant("ada").await;
    let b = api.tenant("bob").await;
    api.create(
        "ada",
        &format!("/organizations/{}/workspaces", a.org),
        json!({ "name": "Second", "organization_id": b.org }),
    )
    .await;
    let (_, mine) = api
        .get("ada", &format!("/organizations/{}/workspaces", a.org))
        .await;
    let (_, theirs) = api
        .get("bob", &format!("/organizations/{}/workspaces", b.org))
        .await;
    assert_eq!(mine["data"].as_array().unwrap().len(), 2);
    assert_eq!(theirs["data"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn n06_an_expired_grant_gives_nothing_and_the_refusal_is_audited() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let past = OffsetDateTime::now_utc() - Duration::hours(1);
    api.member(
        "ada",
        &t,
        "erin",
        Some(("organization_admin", org_scope(&t), Some(past))),
    )
    .await;

    let workspaces = format!("/organizations/{}/workspaces", t.org);
    let (status, body) = api.post("erin", &workspaces, json!({ "name": "X" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(api.get("erin", &workspaces).await.0, StatusCode::NOT_FOUND);
    let organization = format!("/organizations/{}", t.org);
    assert_eq!(
        api.get("erin", &organization).await.0,
        StatusCode::NOT_FOUND
    );

    let denials: Vec<(String, Value)> = sqlx::query_as(
        "SELECT outcome, detail FROM audit_log
          WHERE action = 'authorization.denied' AND detail->>'permission' = 'workspace.create'",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(denials.len(), 1);
    assert_eq!(denials[0].0, "denied");
    assert_eq!(denials[0].1["permission"], "workspace.create");
    assert_eq!(denials[0].1["reason"], "Expired");
}

#[tokio::test]
async fn a_project_grant_shows_only_that_project_and_its_workspace() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let projects = format!("/organizations/{}/workspaces/{}/projects", t.org, t.ws);
    let hidden = api
        .create("ada", &projects, json!({ "name": "Secret" }))
        .await;
    api.create(
        "ada",
        &format!("/organizations/{}/workspaces", t.org),
        json!({ "name": "Elsewhere" }),
    )
    .await;
    let scope = authz::GrantScope::Project(ProjectId::from_public(&t.project).unwrap().0);
    api.member(
        "ada",
        &t,
        "dave",
        Some(("integration_developer", scope, None)),
    )
    .await;

    let (_, workspaces) = api
        .get("dave", &format!("/organizations/{}/workspaces", t.org))
        .await;
    assert_eq!(workspaces["data"].as_array().unwrap().len(), 1);
    assert_eq!(workspaces["data"][0]["id"], t.ws);
    let (_, list) = api.get("dave", &projects).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    assert_eq!(list["data"][0]["id"], t.project);

    let environments =
        |project: &str| format!("/organizations/{}/projects/{project}/environments", t.org);
    assert_eq!(
        api.get("dave", &environments(&t.project)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        api.get("dave", &environments(&hidden)).await.0,
        StatusCode::NOT_FOUND
    );
    // A project grant gives no right to create workspaces or projects.
    let (status, _) = api.post("dave", &projects, json!({ "name": "Mine" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // A refused write on a hidden project looks exactly like one on a project that does not
    // exist, and the attempt is recorded with its target.
    let unknown = ProjectId::new().public();
    for project in [&hidden, &unknown] {
        let (status, _) = api
            .post(
                "dave",
                &environments(project),
                json!({ "name": "x", "kind": "staging" }),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let targets: Vec<uuid::Uuid> = sqlx::query_scalar(
        "SELECT resource_id FROM audit_log
          WHERE action = 'authorization.denied' AND resource_type = 'project'",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    let hidden_id = ProjectId::from_public(&hidden).unwrap().0;
    assert_eq!(
        targets,
        [hidden_id, hidden_id],
        "the read and the write on the hidden project"
    );
}

#[tokio::test]
async fn a_workspace_id_that_is_not_the_projects_workspace_is_rejected() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let other = WorkspaceId::new().public();
    let (status, _) = api
        .get(
            "ada",
            &format!("/organizations/{}/workspaces/{other}/projects", t.org),
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_suspended_member_loses_all_access() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let membership = api
        .member("ada", &t, "sam", Some(("viewer", org_scope(&t), None)))
        .await;
    let path = format!("/organizations/{}", t.org);
    assert_eq!(api.get("sam", &path).await.0, StatusCode::OK);

    let owner = api.user("ada").await;
    let org = OrganizationId::from_public(&t.org).unwrap();
    let ctx = RlsContext::member("test-seed", owner.0, TenantContext::from_authenticated(org));
    let mut tx = begin(&api.db.app, &ctx).await.unwrap();
    let actor = Actor {
        user: owner,
        request_id: None,
    };
    memberships::set_status(&mut tx, org, membership, MembershipStatus::Suspended, actor)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(api.get("sam", &path).await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn bad_input_gets_a_clear_error_and_changes_nothing() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let workspaces = format!("/organizations/{}/workspaces", t.org);

    for body in [
        json!({ "name": "  " }),
        json!({ "name": "x".repeat(201) }),
        json!({}),
        json!([]),
    ] {
        let (status, response) = api.post("ada", &workspaces, body.clone()).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(response["error"]["code"], "VALIDATION_FAILED");
    }
    let (status, response) = api
        .post("ada", &workspaces, json!({ "name": "Plant" }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{response}");

    let environments = format!(
        "/organizations/{}/projects/{}/environments",
        t.org, t.project
    );
    let (status, response) = api
        .post("ada", &environments, json!({ "name": "qa", "kind": "qa" }))
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response["error"]["details"][0]["field"], "kind");

    // Ids of the wrong shape or type are simply not found.
    for path in [
        "/organizations/not-an-id".to_string(),
        format!("/organizations/{}", t.ws),
        format!("/organizations/{}/workspaces/{}/projects", t.org, t.project),
    ] {
        assert_eq!(
            api.get("ada", &path).await.0,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM workspaces")
        .fetch_one(&api.db.admin)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[tokio::test]
async fn unreadable_requests_get_the_standard_error_envelope() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let url = format!("{}/organizations/{}/workspaces", api.base, t.org);
    let token = api.idp.token("ada", "ada");
    for (content_type, body, expected, code) in [
        (
            "text/plain",
            r#"{"name":"x"}"#,
            415,
            "UNSUPPORTED_MEDIA_TYPE",
        ),
        ("application/json", "{", 422, "VALIDATION_FAILED"),
        ("application/json", r#"["Plant"]"#, 422, "VALIDATION_FAILED"),
    ] {
        let response = api
            .client
            .post(&url)
            .bearer_auth(&token)
            .header("content-type", content_type)
            .body(body)
            .send()
            .await
            .unwrap();
        assert_eq!(response.status().as_u16(), expected, "{body}");
        let error: Value = response.json().await.unwrap();
        assert_eq!(error["error"]["code"], code);
    }

    // Percent-encoded bytes that are not UTF-8.
    let (status, body) = api.get("ada", "/organizations/%FF").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body["error"]["code"], "NOT_FOUND");

    // Sent in process: over a socket the server closes before the client finishes sending.
    let app = router(AppState::new(api.db.app.clone(), api.idp.authenticator()));
    let request = axum::http::Request::post(format!("/api/v1/organizations/{}/workspaces", t.org))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(axum::body::Body::from("x".repeat(3 * 1024 * 1024)))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    assert_eq!(response.status().as_u16(), 413);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let error: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(error["error"]["code"], "PAYLOAD_TOO_LARGE");
}

/// Returns the membership id of a user added through the API.
async fn add_member(api: &Api, owner: &str, t: &Tenant, subject: &str) -> String {
    let user = api.user(subject).await.public();
    api.create(
        owner,
        &format!("/organizations/{}/members", t.org),
        json!({ "user_id": user }),
    )
    .await
}

fn bindings_path(t: &Tenant, member: &str) -> String {
    format!("/organizations/{}/members/{member}/role-bindings", t.org)
}

async fn membership_of(api: &Api, t: &Tenant, display_name: &str) -> Value {
    let (status, body) = api
        .get("ada", &format!("/organizations/{}/members", t.org))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["display_name"] == display_name)
        .unwrap()
        .clone()
}

#[tokio::test]
async fn an_owner_adds_a_member_grants_a_role_and_takes_it_back() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let bob = add_member(&api, "ada", &t, "bob").await;
    let organization = format!("/organizations/{}", t.org);
    // Added, but holding nothing yet.
    assert_eq!(api.get("bob", &organization).await.0, StatusCode::NOT_FOUND);

    let expires = OffsetDateTime::now_utc() + Duration::days(1);
    let expires = expires
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let (status, granted) = api
        .post(
            "ada",
            &bindings_path(&t, &bob),
            json!({
                "role": "viewer",
                "scope_type": "project",
                "scope_id": t.project,
                "expires_at": expires,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{granted}");
    assert_eq!(granted["data"]["scope_type"], "project");
    assert_eq!(granted["data"]["scope_id"], t.project);
    assert_eq!(api.get("bob", &organization).await.0, StatusCode::OK);

    let listed = membership_of(&api, &t, "bob").await;
    assert_eq!(listed["id"], bob);
    assert_eq!(listed["status"], "active");
    assert_eq!(listed["role_bindings"][0]["id"], granted["data"]["id"]);

    let binding = granted["data"]["id"].as_str().unwrap();
    let (status, body) = api
        .send(
            Verb::Delete,
            &format!("{}/{binding}", bindings_path(&t, &bob)),
            Some("ada"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(api.get("bob", &organization).await.0, StatusCode::NOT_FOUND);

    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action IN ('role.bind', 'role.unbind')
          AND detail->>'role' = 'viewer' ORDER BY action",
    )
    .fetch_all(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(actions, ["role.bind", "role.unbind"]);
}

#[tokio::test]
async fn an_admin_cannot_make_remove_or_suspend_an_owner() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let admin = add_member(&api, "ada", &t, "adam").await;
    api.create(
        "ada",
        &bindings_path(&t, &admin),
        json!({ "role": "organization_admin", "scope_type": "organization" }),
    )
    .await;
    let carol = add_member(&api, "adam", &t, "carol").await;
    // Within its own access the admin may act.
    api.create(
        "adam",
        &bindings_path(&t, &carol),
        json!({ "role": "viewer", "scope_type": "organization" }),
    )
    .await;

    let owner = membership_of(&api, &t, "ada").await;
    let owner_id = owner["id"].as_str().unwrap();
    let owner_binding = owner["role_bindings"][0]["id"].as_str().unwrap();
    let status_path = format!("/organizations/{}/members/{owner_id}/status", t.org);

    for (verb, path, body) in [
        // Making an owner.
        (
            Verb::Post,
            bindings_path(&t, &carol),
            Some(json!({ "role": "organization_owner", "scope_type": "organization" })),
        ),
        // Removing the owner's role, or locking the owner out.
        (
            Verb::Delete,
            format!("{}/{owner_binding}", bindings_path(&t, owner_id)),
            None,
        ),
        (
            Verb::Post,
            status_path,
            Some(json!({ "status": "suspended" })),
        ),
    ] {
        let (status, response) = api.send(verb, &path, Some("adam"), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}: {response}");
    }

    assert_eq!(membership_of(&api, &t, "ada").await, owner);
    let refused: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log
          WHERE action = 'authorization.denied' AND detail->>'reason' = 'BeyondOwnAccess'",
    )
    .fetch_one(&api.db.admin)
    .await
    .unwrap();
    assert_eq!(refused, 3);
}

#[tokio::test]
async fn nobody_changes_their_own_access() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let me = membership_of(&api, &t, "ada").await;
    let id = me["id"].as_str().unwrap();
    let binding = me["role_bindings"][0]["id"].as_str().unwrap();
    for (verb, path, body) in [
        (
            Verb::Post,
            bindings_path(&t, id),
            Some(json!({ "role": "viewer", "scope_type": "organization" })),
        ),
        (
            Verb::Delete,
            format!("{}/{binding}", bindings_path(&t, id)),
            None,
        ),
        (
            Verb::Post,
            format!("/organizations/{}/members/{id}/status", t.org),
            Some(json!({ "status": "suspended" })),
        ),
    ] {
        let (status, _) = api.send(verb, &path, Some("ada"), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    assert_eq!(membership_of(&api, &t, "ada").await, me);
}

#[tokio::test]
async fn member_requests_cannot_reach_into_another_organization() {
    let api = Api::start().await;
    let a = api.tenant("ada").await;
    let b = api.tenant("bob").await;
    let carol = add_member(&api, "ada", &a, "carol").await;
    let theirs = add_member(&api, "bob", &b, "dan").await;

    // Another organization's member under my path, and another organization's scope.
    for (path, body) in [
        (
            bindings_path(&a, &theirs),
            json!({ "role": "viewer", "scope_type": "organization" }),
        ),
        (
            format!("/organizations/{}/members/{theirs}/status", a.org),
            json!({ "status": "suspended" }),
        ),
        (
            bindings_path(&a, &carol),
            json!({ "role": "viewer", "scope_type": "workspace", "scope_id": b.ws }),
        ),
        (
            bindings_path(&a, &carol),
            json!({ "role": "viewer", "scope_type": "project", "scope_id": b.project }),
        ),
    ] {
        let (status, response) = api.post("ada", &path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {response}");
    }
}

#[tokio::test]
async fn member_input_is_checked() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let members = format!("/organizations/{}/members", t.org);
    let bob = add_member(&api, "ada", &t, "bob").await;
    let bob_user = api.user("bob").await.public();

    let (status, _) = api
        .post("ada", &members, json!({ "user_id": bob_user }))
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let unknown = UserId::new().public();
    let (status, _) = api
        .post("ada", &members, json!({ "user_id": unknown }))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for (path, body) in [
        (members.clone(), json!({ "user_id": "someone" })),
        (
            bindings_path(&t, &bob),
            json!({ "role": "root", "scope_type": "organization" }),
        ),
        // No scope: it must never default to the whole organization.
        (bindings_path(&t, &bob), json!({ "role": "viewer" })),
        // A misspelled field must not be ignored.
        (
            bindings_path(&t, &bob),
            json!({ "role": "viewer", "scope_type": "organization", "projectId": t.project }),
        ),
        (
            bindings_path(&t, &bob),
            json!({ "role": "viewer", "scope_type": "project" }),
        ),
        (
            bindings_path(&t, &bob),
            json!({ "role": "viewer", "scope_type": "project", "scope_id": t.ws }),
        ),
        (
            bindings_path(&t, &bob),
            json!({ "role": "viewer", "scope_type": "galaxy" }),
        ),
        // In range as written, out of range in UTC.
        (
            bindings_path(&t, &bob),
            json!({
                "role": "viewer",
                "scope_type": "organization",
                "expires_at": "9999-12-31T23:00:00-05:00",
            }),
        ),
        (
            bindings_path(&t, &bob),
            json!({ "role": "viewer", "scope_type": "organization", "expires_at": "2001-01-01T00:00:00Z" }),
        ),
        (
            bindings_path(&t, &bob),
            json!({ "role": "viewer", "scope_type": "organization", "expires_at": "tomorrow" }),
        ),
        (
            format!("{members}/{bob}/status"),
            json!({ "status": "deleted" }),
        ),
    ] {
        let (status, response) = api.post("ada", &path, body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{body}: {response}"
        );
    }
}

#[tokio::test]
async fn an_admin_can_offboard_a_developer_but_not_a_security_administrator() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let admin = add_member(&api, "ada", &t, "adam").await;
    let developer = add_member(&api, "ada", &t, "dev").await;
    let security = add_member(&api, "ada", &t, "sec").await;
    for (member, role) in [
        (&admin, "organization_admin"),
        (&developer, "integration_developer"),
        (&security, "security_administrator"),
    ] {
        api.create(
            "ada",
            &bindings_path(&t, member),
            json!({ "role": role, "scope_type": "organization" }),
        )
        .await;
    }
    let suspend = json!({ "status": "suspended" });
    let status = |member: &str| format!("/organizations/{}/members/{member}/status", t.org);
    let (code, body) = api.post("adam", &status(&developer), suspend.clone()).await;
    assert_eq!(code, StatusCode::OK, "{body}");
    let (code, _) = api.post("adam", &status(&security), suspend).await;
    assert_eq!(code, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_granted_expiry_is_answered_in_utc_exactly_as_stored() {
    let api = Api::start().await;
    let t = api.tenant("ada").await;
    let bob = add_member(&api, "ada", &t, "bob").await;
    let (status, granted) = api
        .post(
            "ada",
            &bindings_path(&t, &bob),
            json!({
                "role": "viewer",
                "scope_type": "organization",
                "expires_at": "2099-01-01T07:00:00.123456789+07:00",
            }),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{granted}");
    assert_eq!(granted["data"]["expires_at"], "2099-01-01T00:00:00.123456Z");
    let listed = membership_of(&api, &t, "bob").await;
    assert_eq!(
        listed["role_bindings"][0]["expires_at"],
        granted["data"]["expires_at"]
    );
}
