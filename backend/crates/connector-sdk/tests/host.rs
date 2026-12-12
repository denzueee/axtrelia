#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What the host guarantees whatever the adapter does.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Fault, Stub, fixture};
use connector_sdk::host::{self, ConnectFailure};
use connector_sdk::{
    ConnectCtx, Connector, Egress, ErrorClass, Health, OpCtx, Session, WriteAccess,
};
use serde_json::{Value, json};
use shared_kernel::{OrganizationId, TenantContext};
use tokio::time::Instant;

fn op_ctx() -> OpCtx {
    OpCtx::new(
        TenantContext::from_authenticated(OrganizationId::new()),
        Instant::now() + Duration::from_secs(5),
    )
}

async fn open(stub: &Stub, config: Value) -> Result<Box<dyn Session>, ConnectFailure> {
    let fixture = fixture();
    let ctx = op_ctx();
    let connect = ConnectCtx {
        tenant: ctx.tenant,
        secrets: fixture.secrets,
        egress: fixture.egress,
    };
    host::connect(stub, &ctx, connect, config).await
}

async fn run(stub: &Stub, ctx: &OpCtx, op: &str, input: Value) -> Result<Value, ErrorClass> {
    let session = open(stub, fixture().config).await.unwrap();
    host::execute(stub.manifest(), session.as_ref(), ctx, op, input)
        .await
        .map_err(|e| e.class)
}

#[tokio::test]
async fn invalid_settings_never_reach_the_adapter() {
    let Err(ConnectFailure::Config(error)) =
        open(&Stub::new(Fault::RefusesToConnect), json!({ "target": 5 })).await
    else {
        panic!("expected a settings error");
    };
    assert_eq!(error.0[0].field, "config/target");
    assert_eq!(error.0[0].issue, "type");
}

#[tokio::test]
async fn writes_and_unknown_operations_are_refused_before_the_adapter() {
    let stub = Stub::new(Fault::None);
    assert_eq!(
        run(&stub, &op_ctx(), "set", json!({})).await,
        Err(ErrorClass::Authorization)
    );
    assert_eq!(
        run(&stub, &op_ctx(), "drop", json!({})).await,
        Err(ErrorClass::UnsupportedOperation)
    );
    assert_eq!(
        run(&stub, &op_ctx(), "echo", json!({ "text": 1 })).await,
        Err(ErrorClass::Schema)
    );
    assert_eq!(stub.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_hanging_adapter_is_cut_off_at_the_deadline() {
    let stub = Stub::new(Fault::HangsOnExecute);
    let started = Instant::now();
    assert_eq!(
        run(&stub, &op_ctx(), "echo", json!({ "text": "x" })).await,
        Err(ErrorClass::Timeout)
    );
    assert_eq!(started.elapsed(), Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn cancellation_ends_a_running_call() {
    let stub = Stub::new(Fault::HangsOnExecute);
    let ctx = op_ctx();
    let cancel = ctx.cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(1)).await;
        cancel.cancel();
    });
    let session = open(&stub, fixture().config).await.unwrap();
    let error = host::execute(
        stub.manifest(),
        session.as_ref(),
        &ctx,
        "echo",
        json!({ "text": "x" }),
    )
    .await
    .unwrap_err();
    assert_eq!((error.class, error.retryable), (ErrorClass::Timeout, false));

    // A context that is already cancelled does not start the call.
    let calls = stub.calls.load(Ordering::SeqCst);
    let again = host::execute(
        stub.manifest(),
        session.as_ref(),
        &ctx,
        "echo",
        json!({ "text": "x" }),
    )
    .await;
    assert!(again.is_err());
    assert!(matches!(
        host::health(session.as_ref(), &ctx).await,
        Health::Unhealthy(_)
    ));
    assert_eq!(stub.calls.load(Ordering::SeqCst), calls);
}

#[tokio::test]
async fn secrets_never_print() {
    let secrets = fixture().secrets;
    let shown = format!("{secrets:?}");
    assert!(shown.contains("***"), "{shown}");
    assert!(!shown.contains("s3cr3t"), "{shown}");
}

#[tokio::test(start_paused = true)]
async fn an_expired_call_never_reaches_the_adapter() {
    let stub = Stub::new(Fault::None);
    let session = open(&stub, fixture().config).await.unwrap();
    let ctx = op_ctx();
    tokio::time::advance(Duration::from_secs(6)).await;
    let error = host::execute(
        stub.manifest(),
        session.as_ref(),
        &ctx,
        "echo",
        json!({ "text": "x" }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.class, ErrorClass::Timeout);
    assert_eq!(stub.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_session_is_closed_even_after_its_call_was_cancelled() {
    let stub = Stub::new(Fault::None);
    let session = open(&stub, fixture().config).await.unwrap();
    let ctx = op_ctx();
    ctx.cancel.cancel();
    host::close(session.as_ref()).await.unwrap();
    assert_eq!(stub.closed.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_public_only_connector_never_gets_private_egress() {
    let stub = Stub::new(Fault::None);
    let ctx = op_ctx();
    let connect = ConnectCtx {
        tenant: ctx.tenant,
        secrets: fixture().secrets,
        egress: Egress::PrivateAllowed,
    };
    host::connect(&stub, &ctx, connect, fixture().config)
        .await
        .unwrap();
    assert_eq!(*stub.egress.lock().unwrap(), Some(Egress::Public));
}

#[tokio::test]
async fn a_write_needs_a_connection_opened_for_it() {
    let stub = Stub::new(Fault::None);
    let mut ctx = op_ctx();
    ctx.writes = WriteAccess::Allowed;
    assert!(run(&stub, &ctx, "set", json!({})).await.is_ok());
    assert_eq!(stub.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_device_is_never_written_to() {
    let mut manifest = common::manifest_json();
    manifest["category"] = json!("industrial");
    let stub = Stub::with_manifest(Fault::None, manifest);
    let mut ctx = op_ctx();
    ctx.writes = WriteAccess::Allowed;
    assert_eq!(
        run(&stub, &ctx, "set", json!({})).await,
        Err(ErrorClass::Authorization)
    );
    assert_eq!(stub.calls.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn a_write_that_is_cut_off_is_not_marked_retryable() {
    let stub = Stub::new(Fault::HangsOnExecute);
    let session = open(&stub, fixture().config).await.unwrap();
    let mut ctx = op_ctx();
    ctx.writes = WriteAccess::Allowed;
    let write = host::execute(stub.manifest(), session.as_ref(), &ctx, "set", json!({}))
        .await
        .unwrap_err();
    assert_eq!((write.class, write.retryable), (ErrorClass::Timeout, false));

    // The deadline has passed now: nothing is sent, so trying again is safe.
    let late = host::execute(stub.manifest(), session.as_ref(), &ctx, "set", json!({}))
        .await
        .unwrap_err();
    assert!(late.retryable);
}
