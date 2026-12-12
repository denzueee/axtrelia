#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What a runtime keeps on disk: bundles, the buffer and its limits, and the key.

use edge_protocol::{Reading, SignedBundle};
use edge_runtime::identity::{self, IdentityError};
use edge_runtime::store::Store;
use serde_json::json;

fn reading(n: u32) -> Reading {
    Reading {
        key: format!("p:{n}"),
        data_point: "p".into(),
        occurred_at: "2026-12-13T10:00:00Z".into(),
        value: json!(n),
    }
}

fn bundle(tag: &str) -> SignedBundle {
    SignedBundle {
        payload: format!("payload {tag}"),
        signature: format!("signature {tag}"),
        key_id: "key".into(),
    }
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "axtrelia-edge-{name}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[tokio::test]
async fn the_newest_bundle_runs_and_one_is_kept_behind_it() {
    let store = Store::open(":memory:").await.unwrap();
    assert!(store.active_bundle().await.unwrap().is_none());
    store.activate(&bundle("one"), 1).await.unwrap();
    assert_eq!(store.active_bundle().await.unwrap().unwrap().0, 1);
    assert!(store.previous_bundle().await.unwrap().is_none());

    store.activate(&bundle("two"), 2).await.unwrap();
    store.activate(&bundle("three"), 3).await.unwrap();
    let (active, running) = store.active_bundle().await.unwrap().unwrap();
    let (previous, kept) = store.previous_bundle().await.unwrap().unwrap();
    assert_eq!((active, previous), (3, 2));
    assert_eq!(running.payload, "payload three");
    assert_eq!(kept.payload, "payload two");
}

#[tokio::test]
async fn the_buffer_hands_back_the_oldest_first_and_forgets_what_was_taken() {
    let store = Store::open(":memory:").await.unwrap();
    for n in 0..5 {
        store.push(&reading(n), 100).await.unwrap();
    }
    assert_eq!(store.buffered().await.unwrap(), 5);
    let first = store.oldest(2).await.unwrap();
    assert_eq!(
        first.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        ["p:0", "p:1"]
    );
    assert_eq!(first[0].value, json!(0));
    store
        .remove(&first.iter().map(|r| r.key.clone()).collect::<Vec<_>>())
        .await
        .unwrap();
    assert_eq!(store.oldest(10).await.unwrap().len(), 3);
    assert_eq!(store.oldest(1).await.unwrap()[0].key, "p:2");
}

#[tokio::test]
async fn a_full_buffer_lets_go_of_the_oldest_and_counts_them() {
    let store = Store::open(":memory:").await.unwrap();
    let mut dropped = 0;
    for n in 0..10 {
        dropped += store.push(&reading(n), 4).await.unwrap();
    }
    assert_eq!(dropped, 6);
    assert_eq!(store.buffered().await.unwrap(), 4);
    assert_eq!(store.dropped().await.unwrap(), 6);
    let kept = store.oldest(10).await.unwrap();
    assert_eq!(
        kept.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
        ["p:6", "p:7", "p:8", "p:9"]
    );
}

#[tokio::test]
async fn a_reading_with_the_same_key_is_kept_once() {
    let store = Store::open(":memory:").await.unwrap();
    store.push(&reading(1), 10).await.unwrap();
    store.push(&reading(1), 10).await.unwrap();
    assert_eq!(store.buffered().await.unwrap(), 1);
    assert_eq!(store.dropped().await.unwrap(), 0);
}

#[tokio::test]
async fn what_is_buffered_survives_a_restart() {
    let dir = scratch("restart");
    let path = dir.join("edge.db");
    let path = path.to_str().unwrap();
    {
        let store = Store::open(path).await.unwrap();
        store.push(&reading(1), 10).await.unwrap();
        store.activate(&bundle("one"), 7).await.unwrap();
        store.set("note", "kept").await.unwrap();
    }
    let store = Store::open(path).await.unwrap();
    assert_eq!(store.buffered().await.unwrap(), 1);
    assert_eq!(store.active_bundle().await.unwrap().unwrap().0, 7);
    assert_eq!(store.get("note").await.unwrap().as_deref(), Some("kept"));
    assert_eq!(store.get("missing").await.unwrap(), None);
}

#[test]
fn the_key_is_made_once_and_read_back() {
    let dir = scratch("key");
    let path = dir.join("identity.key");
    let made = identity::load_or_create(&path).unwrap();
    let again = identity::load_or_create(&path).unwrap();
    assert_eq!(made.to_bytes(), again.to_bytes());
    assert!(path.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "only the owner may read the key");
    }
}

#[test]
fn a_file_that_is_not_a_key_is_not_replaced() {
    let dir = scratch("garbage");
    let path = dir.join("identity.key");
    std::fs::write(&path, "this is not a key").unwrap();
    assert!(matches!(
        identity::load_or_create(&path),
        Err(IdentityError::Unreadable)
    ));
    // A broken key file is a thing for a person to look at, not something to overwrite.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "this is not a key");
}
