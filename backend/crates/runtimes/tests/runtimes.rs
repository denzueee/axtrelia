#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Runtimes against a real PostgreSQL: enrolment that works once, bundles built from what is
//! live, readings that can be sent twice, and tenants that cannot see each other's.

use authz::EnvironmentKind;
use edge_protocol::{Reading, VerifyingKey, generate_key};
use runtimes::{Actor, NewRuntime, RuntimeError, Status};
use serde_json::json;
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{EnvironmentId, OrganizationId, ProjectId, RuntimeId, TenantContext, UserId};
use tenancy::{hierarchy, organizations, users};
use test_support::TestDb;
use uuid::Uuid;

struct Org {
    id: OrganizationId,
    ctx: RlsContext,
    user: UserId,
    project: ProjectId,
    staging: EnvironmentId,
}

impl Org {
    async fn new(db: &TestDb, subject: &str) -> Org {
        let mut tx = begin(&db.app, &RlsContext::subject(subject)).await.unwrap();
        let user = users::find_or_create(&mut tx, subject, None).await.unwrap();
        tx.commit().await.unwrap();
        let id = OrganizationId::new();
        let ctx = RlsContext::member(
            subject.to_string(),
            user.id.0,
            TenantContext::from_authenticated(id),
        );
        let mut tx = begin(&db.app, &ctx).await.unwrap();
        organizations::create(&mut tx, id, user.id, subject, None)
            .await
            .unwrap();
        let actor = tenancy::Actor {
            user: user.id,
            request_id: None,
        };
        let workspace = hierarchy::create_workspace(&mut tx, id, "Plant", actor)
            .await
            .unwrap();
        let project = hierarchy::create_project(&mut tx, id, workspace, "Line 1", actor)
            .await
            .unwrap();
        let staging = hierarchy::create_environment(
            &mut tx,
            id,
            project,
            "staging",
            EnvironmentKind::Staging,
            actor,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        Org {
            id,
            ctx,
            user: user.id,
            project,
            staging,
        }
    }

    fn actor(&self) -> Actor<'static> {
        Actor {
            user: Some(self.user),
            request_id: Some("req_test"),
        }
    }
}

fn new<'a>(id: RuntimeId, name: &'a str, secret: &'a str) -> NewRuntime<'a> {
    NewRuntime {
        id,
        name,
        poll_seconds: 30,
        secret,
    }
}

async fn make(db: &TestDb, org: &Org, name: &str, secret: &str) -> RuntimeId {
    let id = RuntimeId(Uuid::now_v7());
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    runtimes::create(
        &mut tx,
        org.id,
        org.staging,
        &new(id, name, secret),
        org.actor(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

fn public_key() -> Vec<u8> {
    generate_key().unwrap().verifying_key().as_bytes().to_vec()
}

async fn enrol(
    db: &TestDb,
    org: &Org,
    id: RuntimeId,
    secret: &str,
    key: &[u8],
) -> Result<runtimes::Enrolled, RuntimeError> {
    let mut tx = begin(
        &db.app,
        &RlsContext::tenant(TenantContext::from_authenticated(org.id)),
    )
    .await
    .unwrap();
    let result = runtimes::enrol(&mut tx, org.id, id, secret, key).await;
    tx.commit().await.unwrap();
    result
}

#[tokio::test]
async fn a_runtime_waits_for_its_token_which_works_once() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = make(&db, &org, "Site A", "s3cret").await;

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let made = runtimes::get(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert_eq!((made.status, made.enrolled_at), (Status::Pending, None));
    // A runtime that has not enrolled has no key, so nothing it sends can be trusted yet.
    assert!(matches!(
        runtimes::key_of(&mut tx, org.id, id).await,
        Err(RuntimeError::NotFound)
    ));
    tx.commit().await.unwrap();

    let key = public_key();
    assert!(matches!(
        enrol(&db, &org, id, "wrong", &key).await,
        Err(RuntimeError::Refused)
    ));
    let enrolled = enrol(&db, &org, id, "s3cret", &key).await.unwrap();
    assert_eq!(enrolled.environment, org.staging);
    // The second try, even with the right secret, ends the same way as a wrong one.
    assert!(matches!(
        enrol(&db, &org, id, "s3cret", &public_key()).await,
        Err(RuntimeError::Refused)
    ));

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let now = runtimes::get(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert_eq!(now.status, Status::Active);
    assert!(now.enrolled_at.is_some());
    let (environment, stored) = runtimes::key_of(&mut tx, org.id, id).await.unwrap();
    assert_eq!(
        (environment, stored.as_bytes().to_vec()),
        (org.staging, key)
    );
    // The hash of the secret is gone, so there is nothing left to guess against.
    let left: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT enrolment_hash FROM runtimes WHERE id = $1")
            .bind(id.0)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(left, None);
}

#[tokio::test]
async fn an_expired_token_a_revoked_runtime_and_a_bad_key_do_not_enrol() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;

    let late = make(&db, &org, "Late", "s1").await;
    sqlx::query(
        "UPDATE runtimes SET enrolment_expires_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(late.0)
    .execute(&db.admin)
    .await
    .unwrap();
    assert!(matches!(
        enrol(&db, &org, late, "s1", &public_key()).await,
        Err(RuntimeError::Refused)
    ));

    let gone = make(&db, &org, "Gone", "s2").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let revoked = runtimes::revoke(&mut tx, org.id, org.staging, gone, org.actor())
        .await
        .unwrap();
    assert_eq!(revoked.status, Status::Revoked);
    tx.commit().await.unwrap();
    assert!(matches!(
        enrol(&db, &org, gone, "s2", &public_key()).await,
        Err(RuntimeError::Refused)
    ));

    let odd = make(&db, &org, "Odd", "s3").await;
    // A point that is not on the curve, and the identity, which has small order.
    let off_curve = (2u8..)
        .map(|first| {
            let mut bytes = [0u8; 32];
            bytes[0] = first;
            bytes
        })
        .find(|bytes| VerifyingKey::from_bytes(bytes).is_err())
        .unwrap();
    let mut identity = [0u8; 32];
    identity[0] = 1;
    for key in [vec![1u8; 31], vec![], off_curve.to_vec(), identity.to_vec()] {
        let result = enrol(&db, &org, odd, "s3", &key).await;
        assert!(
            matches!(result, Err(RuntimeError::BadKey)),
            "{} bytes: {result:?}",
            key.len()
        );
    }
    // The failed tries left the runtime waiting, and the right key still enrols.
    enrol(&db, &org, odd, "s3", &public_key()).await.unwrap();
}

#[tokio::test]
async fn a_revoked_runtime_no_longer_has_a_key_and_revoking_twice_is_harmless() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = make(&db, &org, "Site A", "s").await;
    enrol(&db, &org, id, "s", &public_key()).await.unwrap();

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    runtimes::revoke(&mut tx, org.id, org.staging, id, org.actor())
        .await
        .unwrap();
    runtimes::revoke(&mut tx, org.id, org.staging, id, org.actor())
        .await
        .unwrap();
    assert!(matches!(
        runtimes::key_of(&mut tx, org.id, id).await,
        Err(RuntimeError::NotFound)
    ));
    let missing = runtimes::revoke(
        &mut tx,
        org.id,
        org.staging,
        RuntimeId(Uuid::now_v7()),
        org.actor(),
    )
    .await;
    assert!(matches!(missing, Err(RuntimeError::NotFound)));
    let audited: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE resource_id = $1 AND action = 'runtime.revoke'",
    )
    .bind(id.0)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    // Only the revocation that changed something is on record.
    assert_eq!(audited, 1);
}

#[tokio::test]
async fn names_are_unique_per_environment() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    make(&db, &org, "Site A", "s").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let again = runtimes::create(
        &mut tx,
        org.id,
        org.staging,
        &new(RuntimeId(Uuid::now_v7()), "Site A", "t"),
        org.actor(),
    )
    .await;
    assert!(matches!(again, Err(RuntimeError::Conflict)));
}

#[tokio::test]
async fn a_bundle_holds_what_is_live_and_never_a_credential() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = make(&db, &org, "Site A", "s").await;

    // A workflow with two versions, the first deployed; a connection with and one without a
    // credential; a data point on each.
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let wf = workflows::create_workflow(
        &mut tx,
        org.id,
        org.project,
        "alarm",
        "",
        &serde_json::from_value(json!({
            "start": "only",
            "nodes": { "only": { "type": "map", "output": { "text": "one" } } }
        }))
        .unwrap(),
        workflows::Actor {
            user: Some(org.user),
            request_id: None,
        },
    )
    .await
    .unwrap();
    let workflows_actor = workflows::Actor {
        user: Some(org.user),
        request_id: None,
    };
    workflows::create_version(&mut tx, org.id, org.project, wf, "", workflows_actor)
        .await
        .unwrap();
    workflows::request_deployment(&mut tx, org.id, org.staging, wf, 1, "", workflows_actor)
        .await
        .unwrap();
    // A second workflow that was never deployed must not travel.
    workflows::create_workflow(
        &mut tx,
        org.id,
        org.project,
        "draft only",
        "",
        &serde_json::from_value(json!({
            "start": "only",
            "nodes": { "only": { "type": "map", "output": {} } }
        }))
        .unwrap(),
        workflows_actor,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    let desk = Uuid::now_v7();
    let plc = Uuid::now_v7();
    let asset = Uuid::now_v7();
    for (connection, name, connector, config) in [
        (
            desk,
            "Service desk",
            "rest",
            json!({ "base_url": "https://desk.example.com" }),
        ),
        (
            plc,
            "Chiller PLC",
            "modbus_tcp",
            json!({ "host": "10.0.0.5", "port": 502 }),
        ),
    ] {
        sqlx::query(
            "INSERT INTO connections (id, organization_id, environment_id, connector_id,
                                      connector_version, name, config)
             VALUES ($1, $2, $3, $4, '0.1.0', $5, $6)",
        )
        .bind(connection)
        .bind(org.id.0)
        .bind(org.staging.0)
        .bind(connector)
        .bind(name)
        .bind(config)
        .execute(&db.admin)
        .await
        .unwrap();
    }
    sqlx::query(
        "INSERT INTO connection_secrets (organization_id, connection_id, name, version, ciphertext,
                                         wrapped_key, key_id)
         VALUES ($1, $2, 'token', 1, '\\x00', '\\x00', 'k1')",
    )
    .bind(org.id.0)
    .bind(desk)
    .execute(&db.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO assets (id, organization_id, environment_id, name) VALUES ($1, $2, $3, 'Chiller 1')",
    )
    .bind(asset)
    .bind(org.id.0)
    .bind(org.staging.0)
    .execute(&db.admin)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO data_points (id, organization_id, environment_id, asset_id, connection_id, name,
                                  unit, operation, input, value_path)
         VALUES ($1, $2, $3, $4, $5, 'Outlet', 'degC', 'read_registers', $6, '/values/0')",
    )
    .bind(Uuid::now_v7())
    .bind(org.id.0)
    .bind(org.staging.0)
    .bind(asset)
    .bind(plc)
    .bind(json!({ "table": "holding", "address": 2, "count": 2 }))
    .execute(&db.admin)
    .await
    .unwrap();

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let first = runtimes::assemble_bundle(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert_eq!(first.runtime, id.public());
    assert_eq!(first.environment, org.staging.public());
    assert_eq!(first.poll_seconds, 30);
    assert_eq!(
        first
            .workflows
            .iter()
            .map(|w| (w.name.as_str(), w.version))
            .collect::<Vec<_>>(),
        [("alarm", 1)]
    );
    assert_eq!(
        first
            .connections
            .iter()
            .map(|c| (c.name.as_str(), c.has_credentials))
            .collect::<Vec<_>>(),
        [("Chiller PLC", false), ("Service desk", true)]
    );
    assert_eq!(first.data_points.len(), 1);
    assert_eq!(first.data_points[0].connection, "Chiller PLC");
    assert_eq!(first.data_points[0].asset, "Chiller 1");
    // Nothing secret is in what travels.
    let text = serde_json::to_string(&first).unwrap();
    assert!(!text.contains("ciphertext") && !text.contains("wrapped"));

    // Every bundle is newer than the one before.
    let second = runtimes::assemble_bundle(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert!(second.sequence > first.sequence);
}

fn reading(key: &str, value: i64) -> Reading {
    Reading {
        key: key.into(),
        data_point: "Chiller 1 / Outlet".into(),
        occurred_at: "2026-12-13T10:00:00Z".into(),
        value: json!(value),
    }
}

#[tokio::test]
async fn readings_sent_twice_are_stored_once() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = make(&db, &org, "Site A", "s").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();

    let batch = [reading("a", 1), reading("b", 2)];
    let first = runtimes::ingest(&mut tx, org.id, id, &batch).await.unwrap();
    assert_eq!((first.stored, first.duplicates), (2, 0));
    // The same batch again, then a batch that overlaps it.
    let again = runtimes::ingest(&mut tx, org.id, id, &batch).await.unwrap();
    assert_eq!((again.stored, again.duplicates), (0, 2));
    let overlap = runtimes::ingest(&mut tx, org.id, id, &[reading("b", 2), reading("c", 3)])
        .await
        .unwrap();
    assert_eq!((overlap.stored, overlap.duplicates), (1, 1));

    let kept = runtimes::readings(&mut tx, org.id, org.staging, id, 10)
        .await
        .unwrap();
    assert_eq!(kept.len(), 3);
    // A duplicate does not overwrite: the first value under a key stays.
    let changed = runtimes::ingest(&mut tx, org.id, id, &[reading("a", 99)])
        .await
        .unwrap();
    assert_eq!(changed.duplicates, 1);
    let a = runtimes::readings(&mut tx, org.id, org.staging, id, 10)
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.key == "a")
        .unwrap();
    assert_eq!(a.value, json!(1));
}

#[tokio::test]
async fn a_reading_with_a_bad_time_is_refused_and_stores_nothing_of_its_batch_before_it_fails() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = make(&db, &org, "Site A", "s").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let mut bad = reading("b", 2);
    bad.occurred_at = "yesterday".into();
    let result = runtimes::ingest(&mut tx, org.id, id, &[reading("a", 1), bad]).await;
    assert!(matches!(result, Err(RuntimeError::Refused)));
    // The caller rolls the transaction back, as the API does; nothing is kept.
    drop(tx);
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let kept = runtimes::readings(&mut tx, org.id, org.staging, id, 10)
        .await
        .unwrap();
    assert!(kept.is_empty());
}

#[tokio::test]
async fn another_organization_sees_enrols_and_feeds_nothing() {
    let db = TestDb::start().await;
    let a = Org::new(&db, "ada").await;
    let b = Org::new(&db, "bob").await;
    let id = make(&db, &a, "Site A", "s3cret").await;

    // Bob cannot enrol Ada's runtime, even with the right secret and its id.
    let result = enrol(&db, &b, id, "s3cret", &public_key()).await;
    assert!(matches!(result, Err(RuntimeError::Refused)));

    let mut tx = begin(&db.app, &b.ctx).await.unwrap();
    assert!(
        runtimes::list(&mut tx, b.id, b.staging)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(matches!(
        runtimes::get(&mut tx, b.id, b.staging, id).await,
        Err(RuntimeError::NotFound)
    ));
    assert!(matches!(
        runtimes::revoke(&mut tx, b.id, b.staging, id, b.actor()).await,
        Err(RuntimeError::NotFound)
    ));
    assert!(matches!(
        runtimes::ingest(&mut tx, b.id, id, &[reading("x", 1)]).await,
        Err(RuntimeError::NotFound)
    ));
    drop(tx);
    // Ada's runtime is untouched and still waiting for its own enrolment.
    enrol(&db, &a, id, "s3cret", &public_key()).await.unwrap();
}

#[tokio::test]
async fn what_a_runtime_says_about_itself_is_kept_for_the_screen() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let id = make(&db, &org, "Site A", "s").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    runtimes::heard(&mut tx, org.id, id, None).await.unwrap();
    let seen = runtimes::get(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert!(seen.last_seen_at.is_some());
    assert_eq!(seen.bundle_sequence, None);

    runtimes::heard(&mut tx, org.id, id, Some((Some(42), 7, -3)))
        .await
        .unwrap();
    let seen = runtimes::get(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert_eq!(
        (seen.bundle_sequence, seen.buffered, seen.dropped),
        (Some(42), 7, 0)
    );
}
