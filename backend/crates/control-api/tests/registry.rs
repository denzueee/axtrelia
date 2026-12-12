#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What must hold for every registered connector, without naming any of them.

use std::collections::BTreeSet;
use std::path::Path;

use authz::Permission;
use control_api::registry::connectors;

#[test]
fn ids_are_unique_and_required_permissions_exist() {
    let mut ids = BTreeSet::new();
    let registered = connectors().unwrap();
    assert!(!registered.is_empty());
    for connector in registered {
        let manifest = connector.manifest().spec();
        assert!(ids.insert(manifest.id.clone()), "{} twice", manifest.id);
        for name in &manifest.required_permissions {
            assert!(
                Permission::parse(name).is_some(),
                "{} asks for unknown permission {name}",
                manifest.id
            );
        }
    }
}

/// Each plugin proves itself against its own stand-in target, so the suite runs in its
/// crate. Here: no plugin is registered without doing that.
#[test]
fn every_registered_connector_runs_the_conformance_suite() {
    let plugins = Path::new(env!("CARGO_MANIFEST_DIR")).join("../connectors");
    for connector in connectors().unwrap() {
        let id = connector.manifest().id();
        let tests = plugins.join(id).join("tests");
        let runs_it = std::fs::read_dir(&tests)
            .unwrap_or_else(|_| panic!("{id} has no tests directory"))
            .filter_map(Result::ok)
            .filter_map(|file| std::fs::read_to_string(file.path()).ok())
            .any(|source| {
                // Commented-out code does not count, nor does a file that skips tests.
                let code: String = source
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"))
                    .collect::<Vec<_>>()
                    .join("\n");
                code.contains("connector_sdk::testkit::")
                    && code.contains("check(")
                    && !code.contains("#[ignore")
            });
        assert!(runs_it, "{id} does not run the conformance suite");
    }
}
