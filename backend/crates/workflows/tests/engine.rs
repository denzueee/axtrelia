#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The engine and its storage against a real PostgreSQL with the restricted application role:
//! runs that finish, fail, retry, are delivered twice, and are killed half way.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use authz::EnvironmentKind;
use serde_json::{Value, json};
use shared_infra::db::{RlsContext, begin, begin_tenant};
use shared_kernel::{
    EnvironmentId, ExecutionId, OrganizationId, ProjectId, TenantContext, UserId, WorkflowId,
};
use tenancy::{hierarchy, organizations, users};
use test_support::TestDb;
use tokio::sync::Notify;
use workflows::{
    Actor, Definition, Engine, Io, Job, NewExecution, Policy, Runner, Status, StepError,
    WorkflowChange, WorkflowError, create_workflow, delete_workflow, get_execution, get_workflow,
    list_executions, list_steps, list_workflows, update_workflow,
};

struct Org {
    id: OrganizationId,
    tenant: TenantContext,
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
        tx.commit().await.unwrap();
        Org {
            id,
            tenant,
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

    async fn workflow(&self, db: &TestDb, name: &str, definition: &Definition) -> WorkflowId {
        let mut tx = begin(&db.app, &self.ctx).await.unwrap();
        let id = create_workflow(
            &mut tx,
            self.id,
            self.project,
            name,
            "",
            definition,
            self.actor(),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    }
}

/// read -> check (above the limit?) -> map -> send
fn definition() -> Definition {
    serde_json::from_value(json!({
        "start": "read",
        "nodes": {
            "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "check" },
            "check": {
                "type": "condition", "left": { "$ref": "/read/value" }, "op": "gt",
                "right": { "$ref": "/input/limit" }, "then": "map"
            },
            "map": {
                "type": "map",
                "output": { "temperature": { "$ref": "/read/value" }, "site": "North" },
                "next": "send"
            },
            "send": {
                "type": "call", "connection": "conn_1", "operation": "send",
                "input": { "path": "/tickets", "body": { "$ref": "/map" } }
            }
        }
    }))
    .unwrap()
}

/// What happened in the outside world, shared by every engine of a test.
#[derive(Default)]
struct World {
    reads: Mutex<Vec<String>>,
    /// Every delivery: its key and its attempt.
    calls: Mutex<Vec<(String, i32)>>,
    /// What the receiver did, one effect per key, however often it was told.
    effects: Mutex<BTreeSet<String>>,
    /// Tries of the call that fail with a retryable error.
    flaky: Mutex<u32>,
    /// A call that fails for good.
    refuse: Mutex<bool>,
    /// A call that never comes back, once, after saying it began.
    hang: Mutex<bool>,
    began: Notify,
    /// Lets a call that is hanging come back.
    release: Notify,
    reading: Mutex<f64>,
    huge: Mutex<bool>,
    /// Every message: channel, text and key.
    messages: Mutex<Vec<(String, String, String)>>,
    /// Reads that take this long, and how many were going on at once at the most.
    slow: Mutex<Duration>,
    reading_now: std::sync::atomic::AtomicUsize,
    most_at_once: std::sync::atomic::AtomicUsize,
}

#[derive(Clone)]
struct Fake(Arc<World>);

impl Runner for Fake {
    async fn run(&self, job: Job<'_>) -> Result<Value, StepError> {
        let world = &self.0;
        match job.io {
            Io::ReadPoint { .. } => {
                world.reads.lock().unwrap().push(job.node.to_string());
                let slow = *world.slow.lock().unwrap();
                if !slow.is_zero() {
                    use std::sync::atomic::Ordering::SeqCst;
                    let now = world.reading_now.fetch_add(1, SeqCst) + 1;
                    world.most_at_once.fetch_max(now, SeqCst);
                    tokio::time::sleep(slow).await;
                    world.reading_now.fetch_sub(1, SeqCst);
                }
                if *world.huge.lock().unwrap() {
                    return Ok(json!({ "value": "x".repeat(70_000) }));
                }
                Ok(json!({ "value": *world.reading.lock().unwrap(), "unit": "degC" }))
            }
            Io::Call { input, .. } => {
                world
                    .calls
                    .lock()
                    .unwrap()
                    .push((job.idempotency_key.to_string(), job.attempt));
                if std::mem::take(&mut *world.hang.lock().unwrap()) {
                    world.began.notify_one();
                    world.release.notified().await;
                }
                {
                    let mut flaky = world.flaky.lock().unwrap();
                    if *flaky > 0 {
                        *flaky -= 1;
                        return Err(StepError {
                            class: "network".into(),
                            message: "unreachable".into(),
                            retryable: true,
                        });
                    }
                }
                if *world.refuse.lock().unwrap() {
                    return Err(StepError {
                        class: "authentication".into(),
                        message: "refused".into(),
                        retryable: false,
                    });
                }
                world
                    .effects
                    .lock()
                    .unwrap()
                    .insert(job.idempotency_key.to_string());
                Ok(json!({ "ticket": 7, "echo": input["body"] }))
            }
            Io::Notify { channel, text } => {
                world.messages.lock().unwrap().push((
                    channel.to_string(),
                    text.to_string(),
                    job.idempotency_key.to_string(),
                ));
                Ok(json!({ "message_id": "m-1" }))
            }
        }
    }
}

fn policy() -> Policy {
    Policy {
        lease: Duration::from_secs(30),
        max_attempts: 3,
        backoff: Duration::ZERO,
    }
}

fn world(reading: f64) -> Arc<World> {
    let world = Arc::new(World::default());
    *world.reading.lock().unwrap() = reading;
    world
}

fn engine(db: &TestDb, world: &Arc<World>) -> Engine<Fake> {
    Engine::new(db.app.clone(), Fake(Arc::clone(world)), policy())
}

async fn start(
    db: &TestDb,
    engine: &Engine<Fake>,
    org: &Org,
    workflow: WorkflowId,
    key: Option<&str>,
) -> (ExecutionId, bool) {
    let input = json!({ "limit": 80 });
    let (execution, created) = engine
        .start(
            org.tenant,
            &NewExecution {
                environment: org.staging,
                workflow,
                input: &input,
                idempotency_key: key,
            },
            org.actor(),
        )
        .await
        .unwrap();
    let _ = db;
    (execution.id, created)
}

async fn steps(db: &TestDb, org: &Org, id: ExecutionId) -> BTreeMap<String, (Status, i32)> {
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    list_steps(&mut tx, org.id, id)
        .await
        .unwrap()
        .into_iter()
        .map(|s| (s.node_id, (s.status, s.attempt)))
        .collect()
}

async fn status(db: &TestDb, org: &Org, id: ExecutionId) -> Status {
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    get_execution(&mut tx, org.id, org.staging, id)
        .await
        .unwrap()
        .status
}

#[tokio::test]
async fn a_run_goes_through_every_node_and_keeps_what_each_did() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    let (id, created) = start(&db, &engine, &org, workflow, None).await;
    assert!(created);
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Succeeded)
    );

    assert_eq!(status(&db, &org, id).await, Status::Succeeded);
    let seen = steps(&db, &org, id).await;
    assert_eq!(seen.len(), 4);
    assert!(seen.values().all(|s| *s == (Status::Succeeded, 1)));

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let all = list_steps(&mut tx, org.id, id).await.unwrap();
    let order: Vec<_> = all.iter().map(|s| s.node_id.as_str()).collect();
    assert_eq!(order, ["read", "check", "map", "send"]);
    let by = |node: &str| all.iter().find(|s| s.node_id == node).unwrap();
    assert_eq!(by("check").output, Some(json!({ "result": true })));
    assert_eq!(
        by("check").input,
        Some(json!({ "left": 90.0, "op": "gt", "right": 80 }))
    );
    assert_eq!(
        by("map").output,
        Some(json!({ "temperature": 90.0, "site": "North" }))
    );
    assert_eq!(
        by("send").input,
        Some(json!({ "path": "/tickets", "body": { "temperature": 90.0, "site": "North" } }))
    );
    // One side effect, under a key made of the run and the node.
    let key = format!("{}:send", id.public());
    assert_eq!(*w.calls.lock().unwrap(), vec![(key.clone(), 1)]);
    assert_eq!(*w.effects.lock().unwrap(), BTreeSet::from([key]));
}

#[tokio::test]
async fn a_condition_that_is_not_met_ends_the_run_quietly() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(60.0);
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Succeeded)
    );

    assert_eq!(
        steps(&db, &org, id).await.keys().collect::<Vec<_>>(),
        ["check", "read"]
    );
    assert!(w.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_failure_that_may_pass_is_tried_again_with_the_same_key() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.flaky.lock().unwrap() = 2;
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Succeeded)
    );

    assert_eq!(steps(&db, &org, id).await["send"], (Status::Succeeded, 3));
    let calls = w.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 3);
    assert_eq!(calls.iter().map(|(_, a)| *a).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(
        calls.iter().map(|(k, _)| k).collect::<BTreeSet<_>>().len(),
        1
    );
    assert_eq!(w.effects.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_failure_that_will_not_pass_fails_the_run_and_stops_it() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.refuse.lock().unwrap() = true;
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Failed)
    );

    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let run = get_execution(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    let failure = run.failure.unwrap();
    assert_eq!(
        (failure.class.as_str(), failure.message.as_str()),
        ("authentication", "refused")
    );
    assert!(run.finished_at.is_some());
    assert_eq!(steps(&db, &org, id).await["send"], (Status::Failed, 1));
    assert_eq!(w.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_failure_that_keeps_coming_is_given_up_on() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.flaky.lock().unwrap() = 10;
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Failed)
    );

    assert_eq!(steps(&db, &org, id).await["send"], (Status::Failed, 3));
    assert_eq!(w.calls.lock().unwrap().len(), 3);
    assert!(w.effects.lock().unwrap().is_empty());
}

#[tokio::test]
async fn what_cannot_be_resolved_or_compared_fails_the_run_with_a_reason() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    let engine = engine(&db, &w);

    let missing: Definition = serde_json::from_value(json!({
        "start": "map",
        "nodes": { "map": { "type": "map", "output": { "x": { "$ref": "/input/nothing" } } } }
    }))
    .unwrap();
    let text: Definition = serde_json::from_value(json!({
        "start": "check",
        "nodes": { "check": {
            "type": "condition", "left": { "$ref": "/input/name" }, "op": "gt", "right": 1
        } }
    }))
    .unwrap();
    for (name, def, class) in [
        ("missing", missing, "unresolved_reference"),
        ("text", text, "not_comparable"),
    ] {
        let workflow = org.workflow(&db, name, &def).await;
        let input = json!({ "name": "pump" });
        let (run, _) = engine
            .start(
                org.tenant,
                &NewExecution {
                    environment: org.staging,
                    workflow,
                    input: &input,
                    idempotency_key: None,
                },
                org.actor(),
            )
            .await
            .unwrap();
        assert_eq!(
            engine.run(org.tenant, run.id).await.unwrap(),
            Some(Status::Failed)
        );
        let mut tx = begin(&db.app, &org.ctx).await.unwrap();
        let run = get_execution(&mut tx, org.id, org.staging, run.id)
            .await
            .unwrap();
        assert_eq!(run.failure.unwrap().class, class);
        // The node that could not start is on the run, failed, so it can be seen which one.
        let seen = steps(&db, &org, run.id).await;
        assert_eq!(seen.len(), 1, "{name}: {seen:?}");
        assert_eq!(seen.values().next(), Some(&(Status::Failed, 1)), "{name}");
    }
}

#[tokio::test]
async fn a_step_that_failed_for_good_is_not_done_again_after_a_crash() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.refuse.lock().unwrap() = true;
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;
    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Failed)
    );
    assert_eq!(w.calls.lock().unwrap().len(), 1);

    // The worker died after writing the failed step and before finishing the run.
    sqlx::query(
        "UPDATE executions SET status = 'running', finished_at = NULL, error_class = NULL,
                error_message = NULL, claimed_by = NULL, lease_until = now() - interval '1 second'",
    )
    .execute(&db.admin)
    .await
    .unwrap();
    let recovered = engine.recover(10).await.unwrap();

    assert_eq!(recovered.len(), 1);
    assert_eq!(*recovered[0].1.as_ref().unwrap(), Some(Status::Failed));
    assert_eq!(
        w.calls.lock().unwrap().len(),
        1,
        "the refused call was not sent again"
    );
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    let run = get_execution(&mut tx, org.id, org.staging, id)
        .await
        .unwrap();
    assert_eq!(run.failure.unwrap().class, "authentication");
}

#[tokio::test]
async fn a_message_is_filled_in_from_the_run_and_sent_once_with_a_stable_key() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(24.5);
    let engine = engine(&db, &w);
    let workflow = org
        .workflow(
            &db,
            "tell",
            &serde_json::from_value(json!({
                "start": "read",
                "nodes": {
                    "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "tell" },
                    "tell": {
                        "type": "notify", "channel": "Ops",
                        "text": "Supply {{/read/value}} {{ /read/unit }} (limit {{/input/limit}}, {{/read/nothing}})"
                    }
                }
            }))
            .unwrap(),
        )
        .await;
    let (id, _) = start(&db, &engine, &org, workflow, None).await;

    // The path that does not exist fails the run, naming the node, before anything is sent.
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Failed)
    );
    assert!(w.messages.lock().unwrap().is_empty());
    assert_eq!(steps(&db, &org, id).await["tell"], (Status::Failed, 1));

    let ok = org
        .workflow(
            &db,
            "tell-ok",
            &serde_json::from_value(json!({
                "start": "read",
                "nodes": {
                    "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "tell" },
                    "tell": {
                        "type": "notify", "channel": "Ops",
                        "text": "Supply {{/read/value}} {{ /read/unit }} (limit {{/input/limit}})"
                    }
                }
            }))
            .unwrap(),
        )
        .await;
    let (id, _) = start(&db, &engine, &org, ok, None).await;
    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Succeeded)
    );

    let key = format!("{}:tell", id.public());
    assert_eq!(
        *w.messages.lock().unwrap(),
        [(
            "Ops".to_string(),
            "Supply 24.5 degC (limit 80)".to_string(),
            key
        )]
    );
}

#[tokio::test]
async fn a_message_too_long_once_filled_in_fails_the_step_and_sends_nothing() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(24.5);
    let engine = engine(&db, &w);
    // The template is short enough; the whole reading repeated in it is not.
    let text = "{{/read/event}} ".repeat(100);
    let workflow = org
        .workflow(
            &db,
            "tell-long",
            &serde_json::from_value(json!({
                "start": "read",
                "nodes": {
                    "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "tell" },
                    "tell": { "type": "notify", "channel": "Ops", "text": text }
                }
            }))
            .unwrap(),
        )
        .await;
    let (id, _) = start(&db, &engine, &org, workflow, None).await;

    assert_eq!(
        engine.run(org.tenant, id).await.unwrap(),
        Some(Status::Failed)
    );

    assert!(w.messages.lock().unwrap().is_empty());
    assert_eq!(steps(&db, &org, id).await["tell"], (Status::Failed, 1));
}

#[tokio::test]
async fn abandoned_runs_are_picked_up_together_not_one_after_the_other() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(24.5);
    *w.slow.lock().unwrap() = Duration::from_millis(300);
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;
    let mut started = Vec::new();
    for _ in 0..5 {
        started.push(start(&db, &engine, &org, workflow, None).await.0);
    }

    // None of them has an owner: each was started and never run.
    let recovered = engine.recover(10).await.unwrap();

    assert_eq!(recovered.len(), 5);
    for (id, result) in &recovered {
        assert!(started.contains(id));
        assert_eq!(*result.as_ref().unwrap(), Some(Status::Succeeded));
    }
    let most = w.most_at_once.load(std::sync::atomic::Ordering::SeqCst);
    assert!((2..=8).contains(&most), "{most} reads at the same time");
}

#[tokio::test]
async fn an_output_too_large_to_keep_fails_the_step() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.huge.lock().unwrap() = true;
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    engine.run(org.tenant, id).await.unwrap();

    assert_eq!(status(&db, &org, id).await, Status::Failed);
    assert_eq!(steps(&db, &org, id).await["read"], (Status::Failed, 1));
}

#[tokio::test]
async fn the_same_delivery_twice_is_one_run_and_one_side_effect() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    let engine = Arc::new(engine(&db, &w));
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    // Both deliveries arrive at once, and both go on to run what they started.
    let deliver = |engine: Arc<Engine<Fake>>, tenant: TenantContext, environment, actor| async move {
        let input = json!({ "limit": 80 });
        let (execution, created) = engine
            .start(
                tenant,
                &NewExecution {
                    environment,
                    workflow,
                    input: &input,
                    idempotency_key: Some("evt-77"),
                },
                actor,
            )
            .await
            .unwrap();
        let ran = engine.run(tenant, execution.id).await.unwrap();
        (execution.id, created, ran)
    };
    let (a, b) = tokio::join!(
        deliver(Arc::clone(&engine), org.tenant, org.staging, org.actor()),
        deliver(Arc::clone(&engine), org.tenant, org.staging, org.actor()),
    );

    assert_eq!(a.0, b.0, "one run");
    assert_eq!([a.1, b.1].iter().filter(|c| **c).count(), 1, "created once");
    assert_eq!(w.calls.lock().unwrap().len(), 1, "told the receiver once");
    assert_eq!(w.effects.lock().unwrap().len(), 1);
    assert_eq!(status(&db, &org, a.0).await, Status::Succeeded);

    // A third, later delivery finds the finished run and does nothing.
    let (id, created) = start(&db, &engine, &org, workflow, Some("evt-77")).await;
    assert_eq!((id, created), (a.0, false));
    assert_eq!(engine.run(org.tenant, id).await.unwrap(), None);
    assert_eq!(w.calls.lock().unwrap().len(), 1);

    // Another key is another run.
    let (other, created) = start(&db, &engine, &org, workflow, Some("evt-78")).await;
    assert!(created && other != id);
}

#[tokio::test]
async fn a_run_is_held_by_one_worker_at_a_time() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    let engine = Arc::new(engine(&db, &w));
    let workflow = org.workflow(&db, "alarm", &definition()).await;
    let (id, _) = start(&db, &engine, &org, workflow, None).await;

    let (a, b) = tokio::join!(engine.run(org.tenant, id), engine.run(org.tenant, id));

    let mut ran: Vec<_> = [a.unwrap(), b.unwrap()].into_iter().collect();
    ran.sort_by_key(|r| r.is_none());
    assert_eq!(ran, [Some(Status::Succeeded), None]);
    assert_eq!(w.calls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn a_run_killed_in_the_middle_continues_where_it_stopped() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.hang.lock().unwrap() = true;
    let workflow = org.workflow(&db, "alarm", &definition()).await;

    // The first worker gets as far as telling the receiver, then dies.
    let first = Arc::new(engine(&db, &w));
    let (id, _) = start(&db, &first, &org, workflow, None).await;
    let task = tokio::spawn({
        let first = Arc::clone(&first);
        let tenant = org.tenant;
        async move { first.run(tenant, id).await }
    });
    w.began.notified().await;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());

    // What the database shows: the run is still running, the call is in flight, and the
    // steps before it are done.
    assert_eq!(status(&db, &org, id).await, Status::Running);
    let seen = steps(&db, &org, id).await;
    assert_eq!(seen["send"], (Status::Running, 1));
    assert_eq!(seen["map"], (Status::Succeeded, 1));

    // While its lease holds, nobody takes the run over.
    let second = engine(&db, &w);
    assert!(second.recover(10).await.unwrap().is_empty());

    // The lease runs out; another worker, which knows nothing of the first, finishes the run.
    sqlx::query("UPDATE executions SET lease_until = now() - interval '1 second'")
        .execute(&db.admin)
        .await
        .unwrap();
    let recovered = second.recover(10).await.unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].0, id);
    assert_eq!(*recovered[0].1.as_ref().unwrap(), Some(Status::Succeeded));

    assert_eq!(status(&db, &org, id).await, Status::Succeeded);
    assert_eq!(steps(&db, &org, id).await["send"], (Status::Succeeded, 2));
    // Nothing that had succeeded ran again.
    assert_eq!(*w.reads.lock().unwrap(), ["read"]);
    // The interrupted call was repeated under the same key, and the receiver made it once.
    let key = format!("{}:send", id.public());
    assert_eq!(
        *w.calls.lock().unwrap(),
        vec![(key.clone(), 1), (key.clone(), 2)]
    );
    assert_eq!(*w.effects.lock().unwrap(), BTreeSet::from([key]));
    assert!(second.recover(10).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_worker_that_lost_its_run_cannot_write_to_it() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    *w.hang.lock().unwrap() = true;
    let workflow = org.workflow(&db, "alarm", &definition()).await;
    let slow = Arc::new(engine(&db, &w));
    let (id, _) = start(&db, &slow, &org, workflow, None).await;
    let task = tokio::spawn({
        let slow = Arc::clone(&slow);
        let tenant = org.tenant;
        async move { slow.run(tenant, id).await }
    });
    w.began.notified().await;

    // Its lease is judged expired and another worker finishes the run while the first is
    // still alive, only slow.
    sqlx::query("UPDATE executions SET lease_until = now() - interval '1 second'")
        .execute(&db.admin)
        .await
        .unwrap();
    let fast = engine(&db, &w);
    assert_eq!(
        fast.run(org.tenant, id).await.unwrap(),
        Some(Status::Succeeded)
    );

    // Now the slow worker's call returns. Its next write finds the run is not its own, and it
    // stops without touching what the other worker wrote.
    w.release.notify_one();
    assert_eq!(task.await.unwrap().unwrap(), None);
    assert_eq!(status(&db, &org, id).await, Status::Succeeded);
    assert_eq!(steps(&db, &org, id).await["send"], (Status::Succeeded, 2));
    assert_eq!(w.calls.lock().unwrap().len(), 2);
    assert_eq!(
        w.effects.lock().unwrap().len(),
        1,
        "one effect under one key"
    );
}

#[tokio::test]
async fn another_organization_cannot_see_or_run_a_run() {
    let db = TestDb::start().await;
    let a = Org::new(&db, "ada").await;
    let b = Org::new(&db, "bob").await;
    let w = world(90.0);
    let engine = engine(&db, &w);
    let workflow = a.workflow(&db, "alarm", &definition()).await;
    let (id, _) = start(&db, &engine, &a, workflow, None).await;

    assert_eq!(engine.run(b.tenant, id).await.unwrap(), None);
    let mut tx = begin(&db.app, &b.ctx).await.unwrap();
    assert!(matches!(
        get_execution(&mut tx, b.id, a.staging, id).await,
        Err(WorkflowError::NotFound)
    ));
    assert!(
        list_executions(&mut tx, b.id, b.staging, None, 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(list_steps(&mut tx, b.id, id).await.unwrap().is_empty());
    drop(tx);

    // Nor can B start a run of A's workflow, in its own environment or in A's.
    for environment in [b.staging, a.staging] {
        let input = json!({});
        let started = engine
            .start(
                b.tenant,
                &NewExecution {
                    environment,
                    workflow,
                    input: &input,
                    idempotency_key: None,
                },
                b.actor(),
            )
            .await;
        assert!(
            matches!(started, Err(WorkflowError::NotFound)),
            "{started:?}"
        );
    }
    assert!(w.calls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_dispatcher_can_read_runs_and_nothing_else() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;
    let (id, _) = start(&db, &engine, &org, workflow, None).await;
    engine.run(org.tenant, id).await.unwrap();

    let count = |table: &'static str| {
        let pool = db.app.clone();
        async move {
            let mut tx = begin(&pool, &RlsContext::dispatcher()).await.unwrap();
            // The names are the literals just above.
            sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
                "SELECT count(*) FROM {table}"
            )))
            .fetch_one(&mut *tx)
            .await
            .unwrap()
        }
    };
    assert_eq!(count("executions").await, 1);
    for table in [
        "workflows",
        "execution_steps",
        "assets",
        "audit_log",
        "organizations",
    ] {
        assert_eq!(count(table).await, 0, "{table}");
    }

    // It cannot change a run, or make one.
    let mut tx = begin(&db.app, &RlsContext::dispatcher()).await.unwrap();
    let changed = sqlx::query("UPDATE executions SET status = 'failed'")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(changed.rows_affected(), 0);
    let deleted = sqlx::query("DELETE FROM executions")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(deleted.rows_affected(), 0);
    drop(tx);
    let mut tx = begin(&db.app, &RlsContext::dispatcher()).await.unwrap();
    let made = sqlx::query(
        "INSERT INTO executions (id, organization_id, environment_id, workflow_id, definition, status)
         SELECT gen_random_uuid(), organization_id, environment_id, workflow_id, definition, 'running'
           FROM executions",
    )
    .execute(&mut *tx)
    .await;
    assert!(made.is_err());
    assert_eq!(status(&db, &org, id).await, Status::Succeeded);
}

#[tokio::test]
async fn a_run_keeps_the_definition_it_started_with() {
    let db = TestDb::start().await;
    let org = Org::new(&db, "ada").await;
    let w = world(90.0);
    let engine = engine(&db, &w);
    let workflow = org.workflow(&db, "alarm", &definition()).await;
    let (id, _) = start(&db, &engine, &org, workflow, None).await;

    let other: Definition = serde_json::from_value(json!({
        "start": "only", "nodes": { "only": { "type": "map", "output": { "changed": true } } }
    }))
    .unwrap();
    let mut tx = begin(&db.app, &org.ctx).await.unwrap();
    update_workflow(
        &mut tx,
        org.id,
        org.project,
        workflow,
        WorkflowChange {
            definition: Some(&other),
            ..WorkflowChange::default()
        },
        org.actor(),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    engine.run(org.tenant, id).await.unwrap();

    assert_eq!(
        steps(&db, &org, id).await.keys().collect::<Vec<_>>(),
        ["check", "map", "read", "send"]
    );
}

#[tokio::test]
async fn workflows_are_stored_checked_and_kept_apart() {
    let db = TestDb::start().await;
    let a = Org::new(&db, "ada").await;
    let b = Org::new(&db, "bob").await;
    let id = a.workflow(&db, "alarm", &definition()).await;

    // What cannot run is not stored.
    let mut broken = definition();
    broken.start = "nowhere".into();
    let mut tx = begin(&db.app, &a.ctx).await.unwrap();
    let refused = create_workflow(&mut tx, a.id, a.project, "broken", "", &broken, a.actor()).await;
    assert!(
        matches!(&refused, Err(WorkflowError::Invalid(p)) if p[0].at == "/start"),
        "{refused:?}"
    );
    drop(tx);

    // Names are unique in a project.
    let mut tx = begin(&db.app, &a.ctx).await.unwrap();
    let again = create_workflow(
        &mut tx,
        a.id,
        a.project,
        "alarm",
        "",
        &definition(),
        a.actor(),
    )
    .await;
    assert!(matches!(again, Err(WorkflowError::Conflict)));
    drop(tx);

    // Read back, changed in part, and listed.
    let mut tx = begin(&db.app, &a.ctx).await.unwrap();
    assert_eq!(
        get_workflow(&mut tx, a.id, a.project, id)
            .await
            .unwrap()
            .definition,
        definition()
    );
    update_workflow(
        &mut tx,
        a.id,
        a.project,
        id,
        WorkflowChange {
            description: Some("Too hot"),
            ..WorkflowChange::default()
        },
        a.actor(),
    )
    .await
    .unwrap();
    let all = list_workflows(&mut tx, a.id, a.project).await.unwrap();
    assert_eq!(
        (all.len(), all[0].name.as_str(), all[0].description.as_str()),
        (1, "alarm", "Too hot")
    );
    let bad = update_workflow(
        &mut tx,
        a.id,
        a.project,
        id,
        WorkflowChange {
            definition: Some(&broken),
            ..WorkflowChange::default()
        },
        a.actor(),
    )
    .await;
    assert!(matches!(bad, Err(WorkflowError::Invalid(_))));
    tx.commit().await.unwrap_or(());

    // Another organization finds nothing, and changes nothing.
    let mut tx = begin(&db.app, &b.ctx).await.unwrap();
    assert!(matches!(
        get_workflow(&mut tx, b.id, a.project, id).await,
        Err(WorkflowError::NotFound)
    ));
    assert!(matches!(
        delete_workflow(&mut tx, b.id, a.project, id, b.actor()).await,
        Err(WorkflowError::NotFound)
    ));
    assert!(
        list_workflows(&mut tx, b.id, b.project)
            .await
            .unwrap()
            .is_empty()
    );
    let into_a = create_workflow(&mut tx, b.id, a.project, "x", "", &definition(), b.actor()).await;
    assert!(matches!(into_a, Err(WorkflowError::NotFound)), "{into_a:?}");
    drop(tx);

    // Removing a workflow removes its runs; every change was audited.
    let w = world(90.0);
    let engine = engine(&db, &w);
    let (run, _) = start(&db, &engine, &a, id, None).await;
    let mut tx = begin_tenant(&db.app, &a.tenant).await.unwrap();
    delete_workflow(&mut tx, a.id, a.project, id, a.actor())
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut tx = begin(&db.app, &a.ctx).await.unwrap();
    assert!(matches!(
        get_execution(&mut tx, a.id, a.staging, run).await,
        Err(WorkflowError::NotFound)
    ));
    drop(tx);
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE organization_id = $1 AND (action LIKE 'workflow.%' OR action LIKE 'execution.%')
          ORDER BY at, id",
    )
    .bind(a.id.0)
    .fetch_all(&db.admin)
    .await
    .unwrap();
    assert_eq!(
        actions,
        [
            "workflow.create",
            "workflow.update",
            "execution.start",
            "workflow.delete"
        ]
    );
}
