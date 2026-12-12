#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! The suite must pass a correct plugin and catch each way of being wrong.

mod common;

use common::{Fault, Stub, fixture};
use connector_sdk::Secrets;
use connector_sdk::testkit::check;

#[tokio::test]
async fn a_correct_plugin_passes() {
    assert_eq!(check(&Stub::new(Fault::None), &fixture()).await, Ok(()));
}

#[tokio::test(start_paused = true)]
async fn each_fault_is_reported() {
    for (fault, expected) in [
        (Fault::Unhealthy, "health reports"),
        (Fault::AcceptsAnything, "an unknown setting is accepted"),
        (Fault::EchoesSecret, "echo returns the secret token"),
        (Fault::WrongOutput, "unexpected shape"),
        (Fault::RunsUnknownOperations, "must be UnsupportedOperation"),
        (Fault::HangsOnExecute, "did not answer in time"),
        (Fault::HangsOnClose, "close did not finish"),
        (Fault::RefusesToConnect, "connect failed"),
    ] {
        let fixture = fixture();
        let stub = Stub::new(fault);
        // The hanging session also hangs on the unknown operation, which the suite asks the
        // adapter directly, so give the whole run a bound.
        let run = tokio::time::timeout(std::time::Duration::from_secs(60), check(&stub, &fixture));
        let failures = run
            .await
            .unwrap_or_else(|_| panic!("{fault:?} hung the suite"))
            .unwrap_err();
        assert!(
            failures.iter().any(|f| f.contains(expected)),
            "{fault:?}: {failures:?}"
        );
    }
}

#[tokio::test]
async fn a_read_operation_without_a_fixture_is_reported() {
    let mut fixture = fixture();
    fixture.operations.clear();
    let failures = check(&Stub::new(Fault::None), &fixture).await.unwrap_err();
    assert_eq!(failures, ["the fixture does not exercise echo"]);
}

#[tokio::test]
async fn a_write_operation_without_a_fixture_is_reported() {
    let mut fixture = fixture();
    fixture.writes.clear();
    let failures = check(&Stub::new(Fault::None), &fixture).await.unwrap_err();
    assert_eq!(failures, ["the fixture does not exercise set"]);
}

#[tokio::test]
async fn a_leaked_secret_is_found_even_when_json_would_escape_it() {
    let mut fixture = fixture();
    fixture.secrets = Secrets::new().with("token", "-----BEGIN KEY-----\nabc\"def\\\n");
    let failures = check(&Stub::new(Fault::EchoesSecret), &fixture)
        .await
        .unwrap_err();
    assert_eq!(failures, ["echo returns the secret token"]);
}
