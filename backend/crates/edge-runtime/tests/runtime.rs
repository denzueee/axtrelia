#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A runtime against a stub control plane: bundles it takes and refuses, readings it keeps
//! through an outage and sends without doubling, and what it says when it cannot do something.

mod common;

use std::sync::atomic::Ordering;

use common::{Stub, World, counter, device, plc, temperature};
use edge_protocol::generate_key;
use edge_runtime::store::Store;
use edge_runtime::{EdgeError, Refusal, Settings, Sync};
use modbus_sim::Fault;
use serde_json::json;

async fn rig() -> (Stub, World, Store, modbus_sim::Simulator) {
    let stub = Stub::start().await;
    let world = World::new();
    let store = Store::open(":memory:").await.unwrap();
    world.enrolled(&store, &stub.url).await;
    (stub, world, store, device().await)
}

#[tokio::test]
async fn a_runtime_that_has_not_enrolled_does_not_start() {
    let store = Store::open(":memory:").await.unwrap();
    let world = World::new();
    let opened = edge_runtime::Edge::open(
        store,
        edge_protocol::SigningKey::from_bytes(&world.device.to_bytes()),
        None,
        common::connectors(),
        Settings::default(),
    )
    .await;
    assert!(matches!(opened, Err(EdgeError::NotEnrolled)));
}

#[tokio::test]
async fn a_signed_bundle_is_run_and_its_points_are_read_and_sent() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(
        100,
        vec![plc("PLC", &sim)],
        vec![temperature("PLC"), counter("PLC")],
    )));
    let edge = world.edge(&store, None, Settings::default()).await;

    let tick = edge.tick().await.unwrap();
    assert_eq!(tick.sync, Sync::Activated(100));
    assert_eq!(tick.polled.read, 2);
    assert!(tick.polled.problems.is_empty(), "{:?}", tick.polled);
    assert_eq!(tick.flushed.stored, 2);
    assert!(tick.heartbeat);
    assert_eq!(stub.values(), vec![json!(24.5), json!(77.0)]);
    assert_eq!(store.buffered().await.unwrap(), 0);

    let beat = stub.state.heartbeats.lock().unwrap()[0].clone();
    assert_eq!(beat["bundle_sequence"], 100);
    assert_eq!(beat["buffered"], 0);

    // The device was only ever asked to read.
    assert!(sim.requests().iter().all(|seen| seen.function == 3));
    // One connection, opened once, for both points.
    assert_eq!(sim.connections(), 1);
}

#[tokio::test]
async fn a_bundle_that_only_has_a_new_number_changes_nothing() {
    let (stub, world, store, sim) = rig().await;
    let same = |n| world.bundle(n, vec![plc("PLC", &sim)], vec![temperature("PLC")]);
    stub.serve(world.sign(&same(100)));
    let edge = world.edge(&store, None, Settings::default()).await;
    assert_eq!(edge.sync_bundle().await.unwrap(), Sync::Activated(100));

    stub.serve(world.sign(&same(101)));
    assert_eq!(edge.sync_bundle().await.unwrap(), Sync::Current(100));
    assert!(store.previous_bundle().await.unwrap().is_none());

    // A change that matters is taken, and the one before it kept.
    let mut changed = same(102);
    changed.poll_seconds = 60;
    stub.serve(world.sign(&changed));
    assert_eq!(edge.sync_bundle().await.unwrap(), Sync::Activated(102));
    assert_eq!(store.previous_bundle().await.unwrap().unwrap().0, 100);
    assert_eq!(edge.interval().await.as_secs(), 60);
}

#[tokio::test]
async fn a_bundle_that_does_not_check_out_is_refused_and_the_old_one_keeps_running() {
    let (stub, world, store, sim) = rig().await;
    let good = world.bundle(100, vec![plc("PLC", &sim)], vec![temperature("PLC")]);
    stub.serve(world.sign(&good));
    let edge = world.edge(&store, None, Settings::default()).await;
    assert_eq!(edge.sync_bundle().await.unwrap(), Sync::Activated(100));

    let stranger = generate_key().unwrap();
    let mut next = good.clone();
    next.sequence = 200;
    next.poll_seconds = 99;

    let mut tampered = world.sign(&next);
    tampered.payload = tampered.payload.replace("99", "1");
    let mut other_runtime = next.clone();
    other_runtime.runtime = shared_kernel::RuntimeId::new().public();
    let mut other_organization = next.clone();
    other_organization.organization = shared_kernel::OrganizationId::new().public();
    let mut stale = next.clone();
    stale.sequence = 50;
    let mut dangling = next.clone();
    dangling.data_points = vec![temperature("A connection that is not there")];

    let cases = [
        (
            "signed by someone else",
            edge_protocol::sign_bundle(&next, &stranger).unwrap(),
            Refusal::BadSignature,
        ),
        ("changed after signing", tampered, Refusal::BadSignature),
        (
            "for another runtime",
            world.sign(&other_runtime),
            Refusal::WrongTarget,
        ),
        (
            "for another organization",
            world.sign(&other_organization),
            Refusal::WrongTarget,
        ),
        (
            "older than the one that runs",
            world.sign(&stale),
            Refusal::Stale,
        ),
        (
            "pointing at nothing",
            world.sign(&dangling),
            Refusal::Inconsistent(
                "data point Supply temperature names a connection the bundle lacks".into(),
            ),
        ),
    ];
    for (what, bundle, refusal) in cases {
        stub.serve(bundle);
        assert_eq!(
            edge.sync_bundle().await.unwrap(),
            Sync::Refused(refusal),
            "{what}"
        );
        assert_eq!(
            store.active_bundle().await.unwrap().unwrap().0,
            100,
            "{what}"
        );
    }
    // And it carries on with what it has.
    assert_eq!(edge.poll().await.unwrap().read, 1);
}

#[tokio::test]
async fn a_bundle_changed_on_the_disk_is_not_run() {
    let dir = common::scratch("tamper");
    let path = dir.join("edge.db");
    let url = path.to_str().unwrap();
    let (stub, world, _, sim) = rig().await;
    let store = Store::open(url).await.unwrap();
    world.enrolled(&store, &stub.url).await;
    stub.serve(world.sign(&world.bundle(100, vec![plc("PLC", &sim)], vec![temperature("PLC")])));
    let edge = world.edge(&store, None, Settings::default()).await;
    edge.sync_bundle().await.unwrap();
    assert_eq!(edge.poll().await.unwrap().read, 1);

    // Someone edits the database: the poll interval, say, or which device to ask.
    let direct = sqlx::SqlitePool::connect(&format!("sqlite://{}", url.replace('\\', "/")))
        .await
        .unwrap();
    sqlx::query("UPDATE bundles SET payload = replace(payload, 'Chiller 1', 'Chiller 2')")
        .execute(&direct)
        .await
        .unwrap();
    assert_eq!(edge.poll().await.unwrap().read, 0);
}

#[tokio::test]
async fn readings_wait_out_an_outage_and_arrive_once_and_in_order() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(100, vec![plc("PLC", &sim)], vec![temperature("PLC")])));
    let edge = world.edge(&store, None, Settings::default()).await;
    edge.tick().await.unwrap();
    assert_eq!(stub.keys().len(), 1);

    stub.down(true);
    for n in 0..3u16 {
        sim.set_holding(0, &[0, 0, 0x41c4 + n, 0x0000, 77]);
        let tick = edge.tick().await.unwrap();
        assert_eq!(tick.sync, Sync::Offline);
        assert_eq!(tick.polled.read, 1, "still reading while cut off");
        assert!(tick.flushed.offline);
        assert!(!tick.heartbeat);
    }
    assert_eq!(store.buffered().await.unwrap(), 3);
    assert_eq!(stub.keys().len(), 1);

    stub.down(false);
    let tick = edge.tick().await.unwrap();
    // The one taken just now comes with the three that waited.
    assert_eq!(tick.flushed.stored, 4);
    assert_eq!(tick.flushed.duplicates, 0);
    assert_eq!(store.buffered().await.unwrap(), 0);
    let keys = stub.keys();
    assert_eq!(keys.len(), 5);
    let mut sorted = keys.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), 5, "no key twice");
    let beat = stub
        .state
        .heartbeats
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(beat["buffered"], 0);
    assert_eq!(beat["dropped"], 0);
}

#[tokio::test]
async fn a_send_that_stops_half_way_carries_on_from_there() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(
        100,
        vec![plc("PLC", &sim)],
        vec![temperature("PLC"), counter("PLC")],
    )));
    let settings = Settings {
        batch: 2,
        ..Settings::default()
    };
    let edge = world.edge(&store, None, settings).await;
    edge.sync_bundle().await.unwrap();
    for _ in 0..3 {
        edge.poll().await.unwrap();
    }
    assert_eq!(store.buffered().await.unwrap(), 6);

    // The control plane takes one batch of two, then goes away.
    *stub.state.batches_left.lock().unwrap() = Some(1);
    let flushed = edge.flush().await.unwrap();
    assert_eq!(flushed.stored, 2);
    assert!(flushed.offline);
    assert_eq!(store.buffered().await.unwrap(), 4);

    *stub.state.batches_left.lock().unwrap() = None;
    let flushed = edge.flush().await.unwrap();
    assert_eq!(flushed.stored, 4);
    assert_eq!(flushed.duplicates, 0);
    assert_eq!(stub.keys().len(), 6);
}

#[tokio::test]
async fn an_answer_that_is_lost_means_a_second_send_that_stores_nothing_twice() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(
        100,
        vec![plc("PLC", &sim)],
        vec![temperature("PLC"), counter("PLC")],
    )));
    let edge = world.edge(&store, None, Settings::default()).await;
    edge.sync_bundle().await.unwrap();
    edge.poll().await.unwrap();

    // The control plane stores the batch, but the answer never arrives.
    stub.state.lose_answers.store(true, Ordering::SeqCst);
    let flushed = edge.flush().await.unwrap();
    assert!(flushed.offline);
    assert_eq!(stub.keys().len(), 2);
    assert_eq!(
        store.buffered().await.unwrap(),
        2,
        "not let go without an answer"
    );

    stub.state.lose_answers.store(false, Ordering::SeqCst);
    let flushed = edge.flush().await.unwrap();
    assert_eq!(flushed.stored, 0);
    assert_eq!(flushed.duplicates, 2);
    assert_eq!(store.buffered().await.unwrap(), 0);
    assert_eq!(stub.keys().len(), 2);
}

#[tokio::test]
async fn a_full_buffer_keeps_the_newest_and_says_what_it_let_go() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(
        100,
        vec![plc("PLC", &sim)],
        vec![temperature("PLC"), counter("PLC")],
    )));
    let settings = Settings {
        buffer_cap: 3,
        ..Settings::default()
    };
    let edge = world.edge(&store, None, settings).await;
    edge.sync_bundle().await.unwrap();
    stub.down(true);

    let mut dropped = 0;
    for _ in 0..3 {
        dropped += edge.poll().await.unwrap().dropped;
    }
    assert_eq!(dropped, 3);
    assert_eq!(store.buffered().await.unwrap(), 3);
    assert_eq!(store.dropped().await.unwrap(), 3);

    stub.down(false);
    assert_eq!(edge.flush().await.unwrap().stored, 3);
    assert!(edge.heartbeat().await.unwrap());
    // What the screen is told: nothing buffered now, three lost for good.
    let beat = stub
        .state
        .heartbeats
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(beat["dropped"], 3);
    assert_eq!(beat["buffered"], 0);
}

#[tokio::test]
async fn what_cannot_be_read_is_said_and_the_rest_carries_on() {
    let (stub, world, store, sim) = rig().await;
    let silent = common::device().await;
    silent.fault(Fault::Silent);

    let mut credentialed = plc("Needs a password", &sim);
    credentialed.has_credentials = true;
    let mut unknown = plc("Unknown kind", &sim);
    unknown.connector_id = "opc-ua".into();
    let mut off_path = temperature("PLC");
    off_path.name = "Off the map".into();
    off_path.value_path = "/nothing/here".into();
    let mut bad_operation = counter("PLC");
    bad_operation.name = "Bad operation".into();
    bad_operation.operation = "reboot".into();
    let mut quiet = temperature("Quiet");
    quiet.name = "Quiet one".into();
    let mut locked = temperature("Needs a password");
    locked.name = "Locked".into();
    let mut stranger = temperature("Unknown kind");
    stranger.name = "Stranger".into();

    stub.serve(world.sign(&world.bundle(
        100,
        vec![
            plc("PLC", &sim),
            plc("Quiet", &silent),
            credentialed,
            unknown,
        ],
        vec![
            temperature("PLC"),
            off_path,
            bad_operation,
            quiet,
            locked,
            stranger,
        ],
    )));
    let edge = world.edge(&store, None, Settings::default()).await;
    let tick = edge.tick().await.unwrap();

    assert_eq!(tick.polled.read, 1, "{:?}", tick.polled);
    assert_eq!(stub.values(), vec![json!(24.5)]);
    let said = |point: &str| -> String {
        tick.polled
            .problems
            .iter()
            .find(|p| p.data_point == point)
            .unwrap_or_else(|| panic!("no problem for {point}: {:?}", tick.polled.problems))
            .reason
            .clone()
    };
    assert!(said("Locked").contains("credentials"));
    assert!(said("Stranger").contains("no such connector"));
    assert!(said("Off the map").contains("value path"));
    assert!(!said("Bad operation").is_empty());
    assert!(!said("Quiet one").is_empty());
    assert_eq!(tick.polled.problems.len(), 5);
}

#[tokio::test]
async fn a_control_plane_that_refuses_the_runtime_is_heard_and_nothing_is_lost() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(100, vec![plc("PLC", &sim)], vec![temperature("PLC")])));
    let edge = world.edge(&store, None, Settings::default()).await;
    edge.tick().await.unwrap();

    stub.state.refuse.store(true, Ordering::SeqCst);
    let tick = edge.tick().await.unwrap();
    assert_eq!(tick.sync, Sync::Rejected);
    assert!(tick.flushed.rejected);
    assert!(!tick.flushed.offline, "refused is not the same as cut off");
    assert_eq!(store.buffered().await.unwrap(), 1);
    // It keeps reading what it was told to: a revoked runtime is a person's call to look into.
    assert_eq!(tick.polled.read, 1);
}

#[tokio::test]
async fn a_runtime_looks_for_the_control_plane_where_it_is_told_now() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(100, vec![plc("PLC", &sim)], vec![temperature("PLC")])));
    // The address saved at enrolment is a dead one; the override is the live one.
    world.enrolled(&store, "http://127.0.0.1:1").await;
    let edge = world
        .edge(&store, Some(&stub.url), Settings::default())
        .await;
    assert_eq!(edge.tick().await.unwrap().sync, Sync::Activated(100));
    let dead = world.edge(&store, None, Settings::default()).await;
    assert_eq!(dead.sync_bundle().await.unwrap(), Sync::Offline);
}

#[tokio::test]
async fn readings_of_points_with_the_same_name_on_two_assets_stay_apart() {
    let (stub, world, store, sim) = rig().await;
    let mut other = temperature("PLC");
    other.asset = "Chiller 2".into();
    stub.serve(world.sign(&world.bundle(
        100,
        vec![plc("PLC", &sim)],
        vec![temperature("PLC"), other],
    )));
    let edge = world.edge(&store, None, Settings::default()).await;
    let tick = edge.tick().await.unwrap();

    assert_eq!(tick.polled.read, 2, "{:?}", tick.polled);
    assert_eq!(tick.flushed.stored, 2, "none lost to a clash of keys");
    let mut named: Vec<String> = stub
        .state
        .received
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.data_point.clone())
        .collect();
    named.sort();
    assert_eq!(
        named,
        [
            "Chiller 1 / Supply temperature",
            "Chiller 2 / Supply temperature"
        ]
    );
}

#[tokio::test]
async fn a_batch_the_control_plane_calls_invalid_is_let_go_and_counted_not_retried_for_ever() {
    let (stub, world, store, sim) = rig().await;
    stub.serve(world.sign(&world.bundle(100, vec![plc("PLC", &sim)], vec![temperature("PLC")])));
    let edge = world.edge(&store, None, Settings::default()).await;

    stub.state.invalid.store(true, Ordering::SeqCst);
    let tick = edge.tick().await.unwrap();
    assert_eq!(tick.flushed.discarded, 1);
    assert!(!tick.flushed.offline && !tick.flushed.rejected);
    assert_eq!(store.buffered().await.unwrap(), 0);
    assert_eq!(store.dropped().await.unwrap(), 1, "said, not just gone");

    // What is read after it gets through.
    stub.state.invalid.store(false, Ordering::SeqCst);
    let tick = edge.tick().await.unwrap();
    assert_eq!(tick.flushed.stored, 1);
    assert_eq!(stub.keys().len(), 1);
}

#[test]
fn the_control_plane_must_be_reached_over_https_unless_it_is_this_machine() {
    use edge_runtime::check_control_url as check;
    for fine in [
        "https://control.example",
        "HTTPS://control.example/",
        "http://127.0.0.1:20080",
        "http://localhost:20080/x",
        "http://[::1]:20080",
    ] {
        assert!(check(fine, false).is_ok(), "{fine}");
    }
    for bad in [
        "http://control.example",
        "http://127.0.0.1.example.com",
        "http://localhost@evil.example",
        "ftp://control.example",
        "control.example",
    ] {
        assert!(
            matches!(check(bad, false), Err(EdgeError::InsecureControl)),
            "{bad}"
        );
    }
    assert!(check("http://control.example", true).is_ok());
}
