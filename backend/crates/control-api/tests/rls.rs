#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Integration tests against a real PostgreSQL: tenant isolation by row-level security.
//! Covers negative tests N-01 (by id), N-07 and N-09 from docs/04-tenancy-rbac.md.

mod common;

use common::TestDb;
use control_api::db::begin_tenant;
use shared_kernel::{OrganizationId, TenantContext};
use uuid::Uuid;

/// Tables that intentionally have no row-level security. Adding one needs a reason here.
const NON_TENANT_TABLES: &[&str] = &["_sqlx_migrations"];

fn ctx(id: OrganizationId) -> TenantContext {
    TenantContext::from_authenticated(id)
}

#[tokio::test]
async fn every_table_forces_row_level_security_and_has_a_policy() {
    let db = TestDb::start().await;
    let rows: Vec<(String, bool, bool, i64)> = sqlx::query_as(
        "SELECT c.relname::text, c.relrowsecurity, c.relforcerowsecurity,
                (SELECT count(*) FROM pg_policies p
                  WHERE p.schemaname = 'public' AND p.tablename = c.relname)
           FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r'",
    )
    .fetch_all(&db.admin)
    .await
    .unwrap();

    let tenant_tables: Vec<_> = rows
        .iter()
        .filter(|(name, ..)| !NON_TENANT_TABLES.contains(&name.as_str()))
        .collect();
    assert!(
        tenant_tables.len() >= 2,
        "lint found no tables, so it proves nothing"
    );
    for (name, enabled, forced, policies) in tenant_tables {
        assert!(*enabled, "{name}: row-level security is not enabled");
        assert!(*forced, "{name}: row-level security is not forced");
        assert!(*policies >= 1, "{name}: no policy defined");
    }
}

#[tokio::test]
async fn without_a_tenant_context_no_rows_are_visible() {
    let db = TestDb::start().await;
    let org = db.seed_org("Org A").await;
    let mut tx = begin_tenant(&db.app, &ctx(org)).await.unwrap();
    sqlx::query("INSERT INTO audit_log (id, organization_id, actor_type, action, outcome) VALUES ($1,$2,'user','test','ok')")
        .bind(Uuid::now_v7()).bind(org.0).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let orgs: i64 = sqlx::query_scalar("SELECT count(*) FROM organizations")
        .fetch_one(&db.app)
        .await
        .unwrap();
    let audit: i64 = sqlx::query_scalar("SELECT count(*) FROM audit_log")
        .fetch_one(&db.app)
        .await
        .unwrap();
    assert_eq!((orgs, audit), (0, 0));
}

#[tokio::test]
async fn a_tenant_sees_only_its_own_rows_and_not_by_id() {
    let db = TestDb::start().await;
    let a = db.seed_org("Org A").await;
    let b = db.seed_org("Org B").await;

    let mut tx = begin_tenant(&db.app, &ctx(a)).await.unwrap();
    let names: Vec<String> = sqlx::query_scalar("SELECT name FROM organizations")
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    assert_eq!(names, vec!["Org A".to_string()]);

    let other: Option<String> = sqlx::query_scalar("SELECT name FROM organizations WHERE id = $1")
        .bind(b.0)
        .fetch_optional(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        other, None,
        "org B must be invisible even when its id is known"
    );
}

#[tokio::test]
async fn writing_a_row_for_another_tenant_is_rejected() {
    let db = TestDb::start().await;
    let a = db.seed_org("Org A").await;
    let b = db.seed_org("Org B").await;

    let mut tx = begin_tenant(&db.app, &ctx(a)).await.unwrap();
    let result = sqlx::query("INSERT INTO audit_log (id, organization_id, actor_type, action, outcome) VALUES ($1,$2,'user','test','ok')")
        .bind(Uuid::now_v7()).bind(b.0).execute(&mut *tx).await;
    assert!(
        result.is_err(),
        "insert into another tenant must fail the policy check"
    );
}

#[tokio::test]
async fn an_update_cannot_move_a_row_to_another_tenant() {
    let db = TestDb::start().await;
    let a = db.seed_org("Org A").await;
    let b = db.seed_org("Org B").await;
    let mut tx = begin_tenant(&db.app, &ctx(a)).await.unwrap();
    let result = sqlx::query("UPDATE organizations SET id = $1 WHERE id = $2")
        .bind(b.0)
        .bind(a.0)
        .execute(&mut *tx)
        .await;
    assert!(result.is_err());
}

#[tokio::test]
async fn audit_log_is_append_only_for_the_application_role() {
    let db = TestDb::start().await;
    let org = db.seed_org("Org A").await;
    let mut tx = begin_tenant(&db.app, &ctx(org)).await.unwrap();
    sqlx::query("INSERT INTO audit_log (id, organization_id, actor_type, action, outcome) VALUES ($1,$2,'user','test','ok')")
        .bind(Uuid::now_v7()).bind(org.0).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin_tenant(&db.app, &ctx(org)).await.unwrap();
    assert!(
        sqlx::query("UPDATE audit_log SET outcome = 'tampered'")
            .execute(&mut *tx)
            .await
            .is_err()
    );
    let mut tx = begin_tenant(&db.app, &ctx(org)).await.unwrap();
    assert!(
        sqlx::query("DELETE FROM audit_log")
            .execute(&mut *tx)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn tenant_context_does_not_leak_to_the_next_user_of_a_pooled_connection() {
    let db = TestDb::start().await;
    let a = db.seed_org("Org A").await;
    // A single-connection pool guarantees the next query reuses the same connection.
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&db.app_url)
        .await
        .unwrap();

    let mut tx = begin_tenant(&pool, &ctx(a)).await.unwrap();
    let inside: i64 = sqlx::query_scalar("SELECT count(*) FROM organizations")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(inside, 1);
    tx.commit().await.unwrap();

    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM organizations")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(after, 0, "context must be transaction-local");
}

#[tokio::test]
async fn the_application_role_cannot_bypass_row_level_security() {
    let db = TestDb::start().await;
    let (is_super, bypass): (bool, bool) =
        sqlx::query_as("SELECT rolsuper, rolbypassrls FROM pg_roles WHERE rolname = 'app_user'")
            .fetch_one(&db.admin)
            .await
            .unwrap();
    assert!(!is_super && !bypass);
}

#[tokio::test]
async fn the_startup_check_accepts_the_app_role_and_rejects_an_owner() {
    let db = TestDb::start().await;
    assert!(
        control_api::db::ensure_restricted_role(&db.app)
            .await
            .is_ok()
    );
    let err = control_api::db::ensure_restricted_role(&db.admin)
        .await
        .unwrap_err();
    assert!(err.contains("bypass row-level security"));
    assert!(
        !err.contains("postgres://"),
        "the message must not leak connection details"
    );
}
