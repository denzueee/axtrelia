#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Against a real PostgreSQL with the restricted application role.

use authz::EnvironmentKind;
use connections::{Actor as ConnectionActor, NewConnection};
use notifications::{
    Attempt, Begun, Kind, NotificationError, Outcome, State, begin as begin_send, finish, list,
    tested_within,
};
use secrets::Keyring;
use serde_json::json;
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{ConnectionId, EnvironmentId, OrganizationId, TenantContext, UserId};
use tenancy::{hierarchy, organizations, users};
use test_support::TestDb;

struct Org {
    ctx: RlsContext,
    id: OrganizationId,
    user: UserId,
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
            ctx,
            id,
            user: user.id,
            staging,
        }
    }

    async fn channel(&self, db: &TestDb, name: &str) -> ConnectionId {
        let ring = Keyring::parse(&Keyring::generate_line("test").unwrap()).unwrap();
        let mut tx = begin(&db.app, &self.ctx).await.unwrap();
        let id = connections::create(
            &mut tx,
            &ring,
            self.id,
            NewConnection {
                environment: self.staging,
                connector_id: "discord",
                connector_version: "0.1.0",
                name,
                config: &json!({}),
                writes: false,
                credentials: &[],
            },
            ConnectionActor {
                user: self.user,
                request_id: None,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }
}

fn attempt<'a>(org: &Org, channel: ConnectionId, key: &'a str, n: i32) -> Attempt<'a> {
    Attempt {
        environment: org.staging,
        connection: channel,
        execution: None,
        node: None,
        kind: Kind::Test,
        text: "hello",
        key,
        attempt: n,
    }
}

#[tokio::test]
async fn a_send_has_one_row_whose_state_follows_its_attempts() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let channel = org.channel(&db, "Ops").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();

    begin_send(&mut tx, org.id, &attempt(&org, channel, "k-1", 1))
        .await
        .unwrap();
    let one = list(&mut tx, org.id, org.staging, 10).await.unwrap();
    assert_eq!(
        (one.len(), one[0].state, one[0].attempt),
        (1, State::Accepted, 1)
    );

    finish(
        &mut tx,
        org.id,
        org.staging,
        "k-1",
        Outcome::Failed {
            class: "network",
            message: "unreachable",
        },
    )
    .await
    .unwrap();
    let failed = &list(&mut tx, org.id, org.staging, 10).await.unwrap()[0];
    assert_eq!(failed.state, State::Failed);
    assert_eq!(
        (
            failed.error_class.as_deref(),
            failed.error_message.as_deref()
        ),
        (Some("network"), Some("unreachable"))
    );

    // The retry takes the same row back to accepted, clearing the error.
    begin_send(&mut tx, org.id, &attempt(&org, channel, "k-1", 2))
        .await
        .unwrap();
    finish(
        &mut tx,
        org.id,
        org.staging,
        "k-1",
        Outcome::Sent { message_id: "m-9" },
    )
    .await
    .unwrap();
    let all = list(&mut tx, org.id, org.staging, 10).await.unwrap();
    assert_eq!(all.len(), 1, "one row for one send");
    let sent = &all[0];
    assert_eq!((sent.state, sent.attempt), (State::Sent, 2));
    assert_eq!(sent.provider_message_id.as_deref(), Some("m-9"));
    assert_eq!(
        (sent.error_class.as_deref(), sent.error_message.as_deref()),
        (None, None)
    );
    assert_eq!((sent.kind, sent.connection_id), (Kind::Test, channel));
}

#[tokio::test]
async fn the_newest_message_comes_first_and_the_limit_holds() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let channel = org.channel(&db, "Ops").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    for key in ["a", "b", "c"] {
        begin_send(&mut tx, org.id, &attempt(&org, channel, key, 1))
            .await
            .unwrap();
    }
    let top = list(&mut tx, org.id, org.staging, 2).await.unwrap();
    assert_eq!(top.len(), 2);
    assert!(top[0].created_at >= top[1].created_at);
}

#[tokio::test]
async fn another_organization_sees_nothing_and_cannot_change_a_send() {
    let db = TestDb::start().await;
    let a = Org::new(&db, "ada").await;
    let b = Org::new(&db, "bob").await;
    let channel = a.channel(&db, "Ops").await;
    let mut tx = begin(&db.app, &a.ctx).await.unwrap();
    begin_send(&mut tx, a.id, &attempt(&a, channel, "k-1", 1))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(&db.app, &b.ctx).await.unwrap();
    assert!(list(&mut tx, a.id, a.staging, 10).await.unwrap().is_empty());
    assert!(list(&mut tx, b.id, a.staging, 10).await.unwrap().is_empty());
    let result = finish(
        &mut tx,
        a.id,
        a.staging,
        "k-1",
        Outcome::Sent { message_id: "x" },
    )
    .await;
    assert!(
        matches!(result, Err(NotificationError::NotFound)),
        "{result:?}"
    );
    drop(tx);

    // Writing into another organization's channel is refused by the database.
    let mut tx = begin(&db.app, &b.ctx).await.unwrap();
    let into_a = begin_send(&mut tx, b.id, &attempt(&b, channel, "k-2", 1)).await;
    assert!(
        matches!(into_a, Err(NotificationError::NotFound)),
        "{into_a:?}"
    );
}

#[tokio::test]
async fn removing_a_channel_removes_what_was_sent_through_it() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let kept = org.channel(&db, "Kept").await;
    let gone = org.channel(&db, "Gone").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    begin_send(&mut tx, org.id, &attempt(&org, kept, "k-1", 1))
        .await
        .unwrap();
    begin_send(&mut tx, org.id, &attempt(&org, gone, "k-2", 1))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    sqlx::query("DELETE FROM connections WHERE id = $1")
        .bind(gone.0)
        .execute(&db.admin)
        .await
        .unwrap();

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let left = list(&mut tx, org.id, org.staging, 10).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].connection_id, kept);
}

#[tokio::test]
async fn a_test_message_is_recent_only_for_its_own_channel() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let one = org.channel(&db, "One").await;
    let two = org.channel(&db, "Two").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    assert!(
        !tested_within(&mut tx, org.id, org.staging, one, 30)
            .await
            .unwrap()
    );
    begin_send(&mut tx, org.id, &attempt(&org, one, "t-1", 1))
        .await
        .unwrap();
    assert!(
        tested_within(&mut tx, org.id, org.staging, one, 30)
            .await
            .unwrap()
    );
    assert!(
        !tested_within(&mut tx, org.id, org.staging, two, 30)
            .await
            .unwrap()
    );

    // A message a run sent is not a test.
    let mut sent = attempt(&org, two, "w-1", 1);
    sent.kind = Kind::Workflow;
    begin_send(&mut tx, org.id, &sent).await.unwrap();
    assert!(
        !tested_within(&mut tx, org.id, org.staging, two, 30)
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn a_send_that_went_through_is_not_sent_again() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let channel = org.channel(&db, "Ops").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();

    let first = begin_send(&mut tx, org.id, &attempt(&org, channel, "k-1", 1))
        .await
        .unwrap();
    assert_eq!(first, Begun::Send);
    finish(
        &mut tx,
        org.id,
        org.staging,
        "k-1",
        Outcome::Sent { message_id: "m-1" },
    )
    .await
    .unwrap();

    // The step runs again, as after a crash before the engine noted it.
    let again = begin_send(&mut tx, org.id, &attempt(&org, channel, "k-1", 2))
        .await
        .unwrap();

    assert_eq!(
        again,
        Begun::AlreadySent {
            message_id: "m-1".into()
        }
    );
    let all = list(&mut tx, org.id, org.staging, 10).await.unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].state, all[0].attempt), (State::Sent, 1));
    assert_eq!(all[0].provider_message_id.as_deref(), Some("m-1"));
}
