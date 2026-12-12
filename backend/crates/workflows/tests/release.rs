#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! Versions and deployments against a real PostgreSQL with the restricted application role.

use authz::EnvironmentKind;
use serde_json::json;
use shared_infra::db::{RlsContext, begin};
use shared_kernel::{EnvironmentId, OrganizationId, ProjectId, TenantContext, UserId, WorkflowId};
use tenancy::{hierarchy, organizations, users};
use test_support::TestDb;
use workflows::{
    Actor, Definition, DeploymentStatus, NewExecution, ReleaseError, ReleaseRefusal,
    WorkflowChange, WorkflowError, approve, create_version, create_workflow, list_deployments,
    list_versions, reject, request_deployment, rollback, start_execution, update_workflow,
};

struct Org {
    id: OrganizationId,
    ctx: RlsContext,
    user: UserId,
    project: ProjectId,
    staging: EnvironmentId,
    production: EnvironmentId,
}

impl Org {
    async fn new(db: &TestDb, subject: &str) -> Org {
        let mut tx = begin(&db.app, &RlsContext::subject(subject)).await.unwrap();
        let user = users::find_or_create(&mut tx, subject, None).await.unwrap();
        tx.commit().await.unwrap();
        let id = OrganizationId::new();
        let tenant = TenantContext::from_authenticated(id);
        let ctx = RlsContext::member(subject.to_string(), user.id.0, tenant);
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
        let production = hierarchy::create_environment(
            &mut tx,
            id,
            project,
            "production",
            EnvironmentKind::Production,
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
            production,
        }
    }

    fn actor(&self) -> Actor<'static> {
        Actor {
            user: Some(self.user),
            request_id: Some("req_test"),
        }
    }

    async fn colleague(&self, db: &TestDb, subject: &str) -> UserId {
        let mut tx = begin(&db.app, &RlsContext::subject(subject)).await.unwrap();
        let user = users::find_or_create(&mut tx, subject, None).await.unwrap();
        tx.commit().await.unwrap();
        user.id
    }
}

fn definition(text: &str) -> Definition {
    serde_json::from_value(json!({
        "start": "only",
        "nodes": { "only": { "type": "map", "output": { "text": text } } }
    }))
    .unwrap()
}

async fn workflow(db: &TestDb, org: &Org, name: &str) -> WorkflowId {
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let id = workflows::create_workflow(
        &mut tx,
        org.id,
        org.project,
        name,
        "",
        &definition("one"),
        org.actor(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

/// Keeps the draft as a version, then changes the draft to say `next`.
async fn version(db: &TestDb, org: &Org, wf: WorkflowId, next: &str) -> i32 {
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let made = create_version(&mut tx, org.id, org.project, wf, "", org.actor())
        .await
        .unwrap();
    update_workflow(
        &mut tx,
        org.id,
        org.project,
        wf,
        WorkflowChange {
            name: None,
            description: None,
            definition: Some(&definition(next)),
        },
        org.actor(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    made.number
}

#[tokio::test]
async fn a_version_is_a_copy_that_later_edits_do_not_touch() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;

    assert_eq!(version(&db, &org, wf, "two").await, 1);
    assert_eq!(version(&db, &org, wf, "three").await, 2);

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let all = list_versions(&mut tx, org.id, org.project, wf)
        .await
        .unwrap();
    assert_eq!(all.iter().map(|v| v.number).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(all[1].definition, definition("one"));
    assert_eq!(all[0].definition, definition("two"));
    // Another project does not have the workflow.
    let elsewhere = list_versions(&mut tx, org.id, ProjectId::new(), wf).await;
    assert!(matches!(elsewhere, Err(WorkflowError::NotFound)));
}

#[tokio::test]
async fn outside_production_a_deployment_is_active_at_once_and_replaces_the_last() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "two").await;
    version(&db, &org, wf, "three").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();

    let first = request_deployment(&mut tx, org.id, org.staging, wf, 1, "", org.actor())
        .await
        .unwrap();
    let second = request_deployment(&mut tx, org.id, org.staging, wf, 2, "", org.actor())
        .await
        .unwrap();

    assert_eq!(first.status, DeploymentStatus::Active);
    assert_eq!(second.status, DeploymentStatus::Active);
    let all = list_deployments(&mut tx, org.id, org.staging, Some(wf), 10)
        .await
        .unwrap();
    let states: Vec<_> = all.iter().map(|d| (d.version, d.status)).collect();
    assert_eq!(
        states,
        [
            (2, DeploymentStatus::Active),
            (1, DeploymentStatus::Superseded)
        ]
    );
    // A version that does not exist, or one of another workflow, is not found.
    let missing = request_deployment(&mut tx, org.id, org.staging, wf, 9, "", org.actor()).await;
    assert!(matches!(
        missing,
        Err(ReleaseError::Workflow(WorkflowError::NotFound))
    ));
}

#[tokio::test]
async fn production_waits_for_a_second_person_who_is_not_the_requester() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "two").await;
    version(&db, &org, wf, "three").await;
    let bob = org.colleague(&db, "bob").await;
    let bob_acts = Actor {
        user: Some(bob),
        request_id: Some("req_bob"),
    };
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();

    let first = request_deployment(&mut tx, org.id, org.production, wf, 1, "", org.actor())
        .await
        .unwrap();
    assert_eq!(first.status, DeploymentStatus::PendingApproval);
    // Only one request waits at a time.
    let again = request_deployment(&mut tx, org.id, org.production, wf, 2, "", org.actor()).await;
    assert!(matches!(
        again,
        Err(ReleaseError::Refused(ReleaseRefusal::State(_)))
    ));

    // The requester cannot approve, and the refusal changes nothing.
    let own = approve(
        &mut tx,
        org.id,
        org.production,
        first.id,
        org.user,
        org.actor(),
    )
    .await;
    assert!(matches!(
        own,
        Err(ReleaseError::Refused(ReleaseRefusal::SelfApproval))
    ));
    let still = list_deployments(&mut tx, org.id, org.production, None, 10)
        .await
        .unwrap();
    assert_eq!(still[0].status, DeploymentStatus::PendingApproval);

    let approved = approve(&mut tx, org.id, org.production, first.id, bob, bob_acts)
        .await
        .unwrap();
    assert_eq!(approved.status, DeploymentStatus::Active);
    assert_eq!(approved.decided_by, Some(bob));
    // Approving twice is refused, not repeated.
    let twice = approve(&mut tx, org.id, org.production, first.id, bob, bob_acts).await;
    assert!(matches!(
        twice,
        Err(ReleaseError::Refused(ReleaseRefusal::State(_)))
    ));

    // The next one replaces it only once approved.
    let next = request_deployment(&mut tx, org.id, org.production, wf, 2, "", org.actor())
        .await
        .unwrap();
    let all = list_deployments(&mut tx, org.id, org.production, Some(wf), 10)
        .await
        .unwrap();
    assert!(
        all.iter()
            .any(|d| d.version == 1 && d.status == DeploymentStatus::Active)
    );
    approve(&mut tx, org.id, org.production, next.id, bob, bob_acts)
        .await
        .unwrap();
    let all = list_deployments(&mut tx, org.id, org.production, Some(wf), 10)
        .await
        .unwrap();
    let active: Vec<_> = all
        .iter()
        .filter(|d| d.status == DeploymentStatus::Active)
        .map(|d| d.version)
        .collect();
    assert_eq!(active, [2]);
}

#[tokio::test]
async fn a_refused_request_stays_in_the_history_and_cannot_be_approved_later() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "two").await;
    let bob = org.colleague(&db, "bob").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let asked = request_deployment(&mut tx, org.id, org.production, wf, 1, "", org.actor())
        .await
        .unwrap();

    let refused = reject(
        &mut tx,
        org.id,
        org.production,
        asked.id,
        bob,
        "not before the shutdown",
        org.actor(),
    )
    .await
    .unwrap();

    assert_eq!(refused.status, DeploymentStatus::Rejected);
    assert_eq!(refused.note, "not before the shutdown");
    let late = approve(&mut tx, org.id, org.production, asked.id, bob, org.actor()).await;
    assert!(matches!(
        late,
        Err(ReleaseError::Refused(ReleaseRefusal::State(_)))
    ));
    // A new request is possible now that none waits.
    request_deployment(&mut tx, org.id, org.production, wf, 1, "", org.actor())
        .await
        .unwrap();
}

#[tokio::test]
async fn a_rollback_puts_the_earlier_version_back_and_keeps_the_history() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "two").await;
    version(&db, &org, wf, "three").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let one = request_deployment(&mut tx, org.id, org.staging, wf, 1, "", org.actor())
        .await
        .unwrap();
    // Nothing came before the first.
    let nothing = rollback(&mut tx, org.id, org.staging, one.id, org.user, org.actor()).await;
    assert!(matches!(
        nothing,
        Err(ReleaseError::Refused(ReleaseRefusal::State(_)))
    ));
    let two = request_deployment(&mut tx, org.id, org.staging, wf, 2, "", org.actor())
        .await
        .unwrap();
    // Only the active one can be rolled back.
    let old = rollback(&mut tx, org.id, org.staging, one.id, org.user, org.actor()).await;
    assert!(matches!(
        old,
        Err(ReleaseError::Refused(ReleaseRefusal::State(_)))
    ));

    let back = rollback(&mut tx, org.id, org.staging, two.id, org.user, org.actor())
        .await
        .unwrap();

    assert_eq!((back.version, back.status), (1, DeploymentStatus::Active));
    assert_eq!(back.rollback_of, Some(two.id));
    let all = list_deployments(&mut tx, org.id, org.staging, Some(wf), 10)
        .await
        .unwrap();
    let states: Vec<_> = all.iter().map(|d| (d.version, d.status)).collect();
    assert_eq!(
        states,
        [
            (1, DeploymentStatus::Active),
            (2, DeploymentStatus::RolledBack),
            (1, DeploymentStatus::Superseded),
        ]
    );
}

#[tokio::test]
async fn a_run_uses_the_deployed_version_and_production_runs_nothing_else() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "draft").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let input = json!({});
    let new = |environment| NewExecution {
        environment,
        workflow: wf,
        input: &input,
        idempotency_key: None,
    };

    // Not deployed: a test environment runs the draft, production refuses.
    let (draft, _) = start_execution(&mut tx, org.id, &new(org.staging), org.actor())
        .await
        .unwrap();
    assert_eq!(draft.version, None);
    let refused = start_execution(&mut tx, org.id, &new(org.production), org.actor()).await;
    assert!(matches!(refused, Err(WorkflowError::NotDeployed)));

    // Deployed: the run is of that version, whatever the draft says now.
    request_deployment(&mut tx, org.id, org.staging, wf, 1, "", org.actor())
        .await
        .unwrap();
    let (kept, _) = start_execution(&mut tx, org.id, &new(org.staging), org.actor())
        .await
        .unwrap();
    assert_eq!(kept.version, Some(1));
    let stored: serde_json::Value = sqlx_definition(&mut tx, kept.id).await;
    assert_eq!(stored["nodes"]["only"]["output"]["text"], "one");
}

#[tokio::test]
async fn a_repeated_start_is_the_same_run_even_when_nothing_is_live_any_more() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "draft").await;
    let bob = org.colleague(&db, "bob").await;
    let bob_acts = Actor {
        user: Some(bob),
        request_id: Some("req_bob"),
    };
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let asked = request_deployment(&mut tx, org.id, org.production, wf, 1, "", org.actor())
        .await
        .unwrap();
    approve(&mut tx, org.id, org.production, asked.id, bob, bob_acts)
        .await
        .unwrap();
    let input = json!({});
    let new = |key| NewExecution {
        environment: org.production,
        workflow: wf,
        input: &input,
        idempotency_key: key,
    };
    let (first, created) = start_execution(&mut tx, org.id, &new(Some("evt-1")), org.actor())
        .await
        .unwrap();
    assert!(created);

    // Whatever happens to the deployment, the retry of that delivery is that run, while a new
    // delivery is refused.
    sqlx::query("UPDATE deployments SET status = 'superseded' WHERE id = $1")
        .bind(asked.id.0)
        .execute(&mut *tx)
        .await
        .unwrap();
    let (again, created) = start_execution(&mut tx, org.id, &new(Some("evt-1")), org.actor())
        .await
        .unwrap();
    assert_eq!((again.id, created), (first.id, false));
    let other = start_execution(&mut tx, org.id, &new(Some("evt-2")), org.actor()).await;
    assert!(matches!(other, Err(WorkflowError::NotDeployed)));
}

async fn sqlx_definition(
    tx: &mut sqlx::PgConnection,
    id: shared_kernel::ExecutionId,
) -> serde_json::Value {
    sqlx::query_scalar("SELECT definition FROM executions WHERE id = $1")
        .bind(id.0)
        .fetch_one(tx)
        .await
        .unwrap()
}

#[tokio::test]
async fn another_organization_sees_and_decides_nothing() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let other = Org::new(&db, "eve").await;
    let wf = workflow(&db, &org, "alarm").await;
    version(&db, &org, wf, "two").await;
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let asked = request_deployment(&mut tx, org.id, org.production, wf, 1, "", org.actor())
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let mut tx = begin(&db.app, &other.ctx).await.unwrap();
    assert!(
        list_deployments(&mut tx, org.id, org.production, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    let stolen = approve(
        &mut tx,
        org.id,
        org.production,
        asked.id,
        other.user,
        other.actor(),
    )
    .await;
    assert!(matches!(
        stolen,
        Err(ReleaseError::Workflow(WorkflowError::NotFound))
    ));
    let mine = request_deployment(
        &mut tx,
        other.id,
        other.production,
        wf,
        1,
        "",
        other.actor(),
    )
    .await;
    assert!(matches!(
        mine,
        Err(ReleaseError::Workflow(WorkflowError::NotFound))
    ));
    let _ = create_workflow;
}
