#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, dead_code)]
//! A real server, a real database with row-level security and real signed tokens, shared by the
//! API tests.

use std::sync::Arc;

use connector_rest::RestConnector;
use connector_sdk::Connector;
use control_api::access::Verb;
use control_api::{AppState, router};
use reqwest::StatusCode;
use secrets::Keyring;
use serde_json::{Value, json};
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{MembershipId, OrganizationId, TenantContext, UserId};
use tenancy::memberships::{self, RoleBinding};
use tenancy::{Actor, users};
use test_support::TestDb;
use test_support::idp::TestIdp;
use time::OffsetDateTime;

pub fn test_keyring() -> Keyring {
    Keyring::parse(&Keyring::generate_line("test").unwrap()).unwrap()
}

pub fn loopback_connectors() -> Vec<Arc<dyn Connector>> {
    let loopback: std::net::IpAddr = "127.0.0.1".parse().unwrap();
    vec![
        Arc::new(RestConnector::new().unwrap().allowing([loopback])),
        Arc::new(
            connector_modbus_tcp::ModbusTcpConnector::new()
                .unwrap()
                .allowing([loopback]),
        ),
        // The providers dial a port nobody listens on, so a message in a test never leaves.
        Arc::new(
            connector_telegram::TelegramConnector::new()
                .unwrap()
                .at("http://127.0.0.1:9", [loopback]),
        ),
        Arc::new(
            connector_discord::DiscordConnector::new()
                .unwrap()
                .at("http://127.0.0.1:9", [loopback]),
        ),
    ]
}

pub struct Api {
    pub db: TestDb,
    pub idp: TestIdp,
    pub base: String,
    pub client: reqwest::Client,
}

pub struct Tenant {
    pub org: String,
    pub ws: String,
    pub project: String,
}

impl Api {
    pub async fn start() -> Api {
        Api::start_with(|state| state.with_keyring(test_keyring())).await
    }

    /// A server with the REST connector, allowed to reach a stub on loopback.
    pub async fn start_with(configure: impl FnOnce(AppState) -> AppState) -> Api {
        let db = TestDb::start().await;
        let idp = TestIdp::new();
        let state = AppState::new(db.app.clone(), idp.authenticator())
            .with_connectors(loopback_connectors());
        let state = configure(state);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(state)).await.unwrap() });
        Api {
            db,
            idp,
            base: format!("http://{addr}/api/v1"),
            client: reqwest::Client::new(),
        }
    }

    pub async fn send(
        &self,
        verb: Verb,
        path: &str,
        subject: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let url = format!("{}{path}", self.base);
        let mut request = match verb {
            Verb::Get => self.client.get(url),
            Verb::Post => self.client.post(url),
            Verb::Patch => self.client.patch(url),
            Verb::Delete => self.client.delete(url),
        };
        if let Some(subject) = subject {
            request = request.bearer_auth(self.idp.token(subject, subject));
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status();
        (status, response.json().await.unwrap_or(Value::Null))
    }

    pub async fn get(&self, subject: &str, path: &str) -> (StatusCode, Value) {
        self.send(Verb::Get, path, Some(subject), None).await
    }

    pub async fn post(&self, subject: &str, path: &str, body: Value) -> (StatusCode, Value) {
        self.send(Verb::Post, path, Some(subject), Some(body)).await
    }

    /// Creates something and returns its id.
    pub async fn create(&self, subject: &str, path: &str, body: Value) -> String {
        let (status, body) = self.post(subject, path, body).await;
        assert_eq!(status, StatusCode::CREATED, "{path}: {body}");
        body["data"]["id"].as_str().unwrap().to_string()
    }

    /// An organization owned by `owner` with one workspace and one project.
    pub async fn tenant(&self, owner: &str) -> Tenant {
        let org = self
            .create(owner, "/organizations", json!({ "name": owner }))
            .await;
        let ws = self
            .create(
                owner,
                &format!("/organizations/{org}/workspaces"),
                json!({ "name": "Plant" }),
            )
            .await;
        let project = self
            .create(
                owner,
                &format!("/organizations/{org}/workspaces/{ws}/projects"),
                json!({ "name": "Cooling" }),
            )
            .await;
        Tenant { org, ws, project }
    }

    /// Adds `subject` to the organization with one role, through the persistence layer (there
    /// is no endpoint for members yet).
    pub async fn member(
        &self,
        owner: &str,
        tenant: &Tenant,
        subject: &str,
        grant: Option<(&str, authz::GrantScope, Option<OffsetDateTime>)>,
    ) -> MembershipId {
        let user = self.user(subject).await;
        let owner = self.user(owner).await;
        let org = OrganizationId::from_public(&tenant.org).unwrap();
        let ctx = RlsContext::member("test-seed", owner.0, TenantContext::from_authenticated(org));
        let mut tx = begin(&self.db.app, &ctx).await.unwrap();
        let actor = Actor {
            user: owner,
            request_id: None,
        };
        let membership = memberships::add(&mut tx, org, user, actor).await.unwrap();
        if let Some((role_name, scope, expires_at)) = grant {
            let binding = RoleBinding {
                membership,
                role_name,
                scope,
                expires_at,
            };
            memberships::bind_role(&mut tx, org, binding, actor)
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        membership
    }

    pub async fn user(&self, subject: &str) -> UserId {
        let mut tx = begin(&self.db.app, &RlsContext::subject(subject))
            .await
            .unwrap();
        let user = users::find_or_create(&mut tx, subject, Some(subject))
            .await
            .unwrap();
        tx.commit().await.unwrap();
        user.id
    }
}

pub fn org_scope(tenant: &Tenant) -> authz::GrantScope {
    authz::GrantScope::Organization(OrganizationId::from_public(&tenant.org).unwrap().0)
}
