#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use secrets::{Context, CryptoError, KeyError, Keyring, Sealed};
use uuid::Uuid;

fn ring(ids: &[&str]) -> (Keyring, Vec<String>) {
    let lines: Vec<String> = ids
        .iter()
        .map(|id| Keyring::generate_line(id).unwrap().to_string())
        .collect();
    (Keyring::parse(&lines.join("\n")).unwrap(), lines)
}

fn context() -> Context<'static> {
    Context {
        organization: Uuid::from_u128(1),
        owner: Uuid::from_u128(2),
        name: "token",
        version: 1,
    }
}

#[test]
fn a_sealed_value_opens_where_it_was_stored() {
    let (ring, _) = ring(&["k1"]);
    let sealed = ring.seal(b"s3cr3t-value", context()).unwrap();
    assert_eq!(sealed.key_id, "k1");
    assert_eq!(
        ring.open(&sealed, context()).unwrap().as_slice(),
        b"s3cr3t-value"
    );
    // Nothing stored contains the value, and the same value never looks the same twice.
    let stored = [sealed.wrapped_key.clone(), sealed.ciphertext.clone()].concat();
    assert!(!stored.windows(6).any(|w| w == b"s3cr3t"));
    assert_ne!(sealed, ring.seal(b"s3cr3t-value", context()).unwrap());
}

#[test]
fn a_row_moved_elsewhere_does_not_open() {
    let (ring, _) = ring(&["k1"]);
    let sealed = ring.seal(b"value", context()).unwrap();
    for moved in [
        Context {
            organization: Uuid::from_u128(9),
            ..context()
        },
        Context {
            owner: Uuid::from_u128(9),
            ..context()
        },
        Context {
            name: "password",
            ..context()
        },
        Context {
            version: 2,
            ..context()
        },
    ] {
        assert_eq!(ring.open(&sealed, moved).unwrap_err(), CryptoError::Open);
    }
}

#[test]
fn a_changed_value_does_not_open() {
    let (ring, _) = ring(&["k1"]);
    let sealed = ring.seal(b"value", context()).unwrap();
    let mut tampered = sealed.clone();
    *tampered.ciphertext.last_mut().unwrap() ^= 1;
    let mut wrong_key = sealed.clone();
    *wrong_key.wrapped_key.last_mut().unwrap() ^= 1;
    let truncated = Sealed {
        ciphertext: vec![0; 10],
        ..sealed
    };
    for broken in [tampered, wrong_key, truncated] {
        assert_eq!(
            ring.open(&broken, context()).unwrap_err(),
            CryptoError::Open
        );
    }
}

#[test]
fn old_keys_still_open_after_a_new_one_is_put_first() {
    let (old, lines) = ring(&["2026-01"]);
    let sealed = old.seal(b"value", context()).unwrap();

    let new_line = Keyring::generate_line("2026-12").unwrap();
    let rotated = Keyring::parse(&format!("# current\n{}\n\n{}\n", *new_line, lines[0])).unwrap();
    assert_eq!(rotated.current_key_id(), "2026-12");
    assert_eq!(
        rotated.open(&sealed, context()).unwrap().as_slice(),
        b"value"
    );
    assert_eq!(rotated.seal(b"value", context()).unwrap().key_id, "2026-12");

    // Without the old key the value stays closed.
    let replaced = Keyring::parse(&new_line).unwrap();
    assert_eq!(
        replaced.open(&sealed, context()).unwrap_err(),
        CryptoError::Open
    );
}

#[test]
fn a_bad_key_file_is_refused_without_quoting_it() {
    let (_, lines) = ring(&["k1"]);
    for (text, expected) in [
        ("", KeyError::Empty),
        ("# only a comment\n", KeyError::Empty),
        ("no-colon", KeyError::Malformed(1)),
        ("k1:not base64!", KeyError::Malformed(1)),
        ("k1:c2hvcnQ=", KeyError::Malformed(1)),
    ] {
        let error = Keyring::parse(text).unwrap_err();
        assert_eq!(error, expected, "{text}");
        assert!(!error.to_string().contains("base64!"));
    }
    let twice = format!("{0}\n{0}", lines[0]);
    assert_eq!(Keyring::parse(&twice).unwrap_err(), KeyError::Duplicate);
}

#[test]
fn the_keyring_does_not_print_its_keys() {
    let (ring, lines) = ring(&["k1"]);
    let encoded = lines[0].split_once(':').unwrap().1;
    let shown = format!("{ring:?}");
    assert!(!shown.contains(encoded), "{shown}");
    assert_eq!(shown, r#"Keyring { current: "k1", keys: 1 }"#);
}

#[test]
fn key_ids_follow_one_rule_for_writing_and_reading() {
    let (_, lines) = ring(&["k1"]);
    let encoded = lines[0].split_once(':').unwrap().1;
    for id in ["", "bad id", "a:b", "#2027", "k.1", &"k".repeat(65)] {
        assert_eq!(
            Keyring::generate_line(id).unwrap_err(),
            KeyError::BadId,
            "{id}"
        );
    }
    // The same ids with a good key, so only the id can be the reason.
    for id in ["", "bad id", "k.1", &"k".repeat(65)] {
        let line = format!("{id}:{encoded}");
        assert_eq!(
            Keyring::parse(&line).unwrap_err(),
            KeyError::Malformed(1),
            "{id}"
        );
    }
}

#[test]
fn a_file_with_a_byte_order_mark_is_read() {
    let (_, lines) = ring(&["k1"]);
    for text in [
        format!("\u{feff}{}", lines[0]),
        format!("\u{feff}# comment\n{}", lines[0]),
    ] {
        assert_eq!(Keyring::parse(&text).unwrap().current_key_id(), "k1");
    }
}
