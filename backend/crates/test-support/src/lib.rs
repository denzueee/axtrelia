#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Test support: starts real dependencies in Docker. [`TestDb`] is a PostgreSQL with the
//! migrations applied by an owner role; it hands back a pool for the restricted application
//! role, so row-level security is really tested. [`keycloak`] is a real identity provider.

pub mod idp;
pub mod keycloak;

use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use testcontainers::core::IntoContainerPort;
use testcontainers::runners::AsyncRunner;
use testcontainers::{ContainerAsync, ImageExt};
use testcontainers_modules::postgres::Postgres;

pub struct TestDb {
    _container: ContainerAsync<Postgres>,
    pub admin: PgPool,
    pub app: PgPool,
    pub app_url: String,
}

impl TestDb {
    pub async fn start() -> TestDb {
        let container = Postgres::default()
            .with_tag("17-alpine")
            .start()
            .await
            .expect("start postgres container (is Docker running?)");
        let host = container.get_host().await.expect("host");
        let port = container
            .get_host_port_ipv4(5432.tcp())
            .await
            .expect("port");
        let admin_url = format!("postgres://postgres:postgres@{host}:{port}/postgres");

        shared_infra::db::migrate(&admin_url)
            .await
            .expect("migrate");

        let admin = PgPoolOptions::new()
            .max_connections(2)
            .connect(&admin_url)
            .await
            .expect("admin");
        sqlx::query("CREATE ROLE app_user LOGIN PASSWORD 'app_pw' IN ROLE axtrelia_app")
            .execute(&admin)
            .await
            .expect("create app login role");

        let app_url = format!("postgres://app_user:app_pw@{host}:{port}/postgres");
        let app = PgPoolOptions::new()
            .max_connections(4)
            .connect(&app_url)
            .await
            .expect("app");
        TestDb {
            _container: container,
            admin,
            app,
            app_url,
        }
    }

    /// Inserts an organization as the owner role, which bypasses row-level security.
    pub async fn seed_org(&self, name: &str) -> shared_kernel::OrganizationId {
        let id = shared_kernel::OrganizationId::new();
        sqlx::query("INSERT INTO organizations (id, account_id, name) VALUES ($1, $2, $3)")
            .bind(id.0)
            .bind(uuid::Uuid::now_v7())
            .bind(name)
            .execute(&self.admin)
            .await
            .expect("seed org");
        id
    }
}
