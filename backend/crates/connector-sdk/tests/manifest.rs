#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! A manifest that breaks a rule is refused when it is loaded.

mod common;

use connector_sdk::{Manifest, ManifestError};
use serde_json::{Value, json};

fn parse(change: impl FnOnce(&mut Value)) -> Result<Manifest, ManifestError> {
    let mut manifest = common::manifest_json();
    change(&mut manifest);
    Manifest::parse(&manifest.to_string())
}

fn refused(change: impl FnOnce(&mut Value)) -> String {
    parse(change).unwrap_err().to_string()
}

#[test]
fn the_stub_manifest_is_accepted() {
    let manifest = parse(|_| {}).unwrap();
    assert_eq!(manifest.id(), "stub");
    assert!(manifest.operation("echo").is_some());
    assert!(manifest.operation("nope").is_none());
}

#[test]
fn identity_and_shape_are_checked() {
    refused(|m| m["manifest_version"] = json!(2));
    refused(|m| m["id"] = json!("Stub Connector"));
    refused(|m| m["version"] = json!("1.0"));
    refused(|m| m["name"] = json!("  "));
    refused(|m| m["surprise"] = json!(true));
    refused(|m| m["operations"] = json!([]));
    refused(|m| {
        let first = m["operations"][0].clone();
        m["operations"].as_array_mut().unwrap().push(first);
    });
}

#[test]
fn write_declarations_must_agree() {
    refused(|m| m["capabilities"] = json!(["read"]));
    refused(|m| m["security"]["writes"] = json!("none"));
    refused(|m| m["operations"][1]["kind"] = json!("read"));
}

#[test]
fn settings_schemas_must_refuse_unknown_fields() {
    for pointer in [
        "/config_schema",
        "/auth_schema",
        "/operations/0/input_schema",
    ] {
        let message = refused(|m| {
            m.pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove("additionalProperties");
        });
        assert!(message.contains("additionalProperties"), "{message}");
    }
}

#[test]
fn secrets_cannot_be_declared_as_configuration() {
    refused(|m| m["config_schema"]["properties"]["api_key"] = json!({ "type": "string" }));
    refused(|m| {
        m["config_schema"]["properties"]["target"] = json!({ "type": "string", "x-secret": true })
    });
    refused(|m| {
        m["config_schema"]["properties"]["proxy"] = json!({
            "type": "object",
            "properties": { "Proxy-Password": { "type": "string" } }
        });
    });
    // A name that only mentions a token is configuration.
    parse(|m| m["config_schema"]["properties"]["token_url"] = json!({ "type": "string" })).unwrap();
}

#[test]
fn credentials_are_strings_and_secret_ones_are_marked() {
    refused(|m| m["auth_schema"]["properties"]["token"] = json!({ "type": "string" }));
    refused(|m| m["auth_schema"]["properties"]["user"] = json!({ "type": "integer" }));
}

#[test]
fn a_schema_cannot_pull_in_files_or_urls() {
    for reference in ["https://example.com/schema.json", "file:///etc/passwd"] {
        refused(|m| m["config_schema"]["properties"]["target"] = json!({ "$ref": reference }));
    }
}

#[test]
fn a_refused_setting_names_the_field_and_not_the_value() {
    let manifest = parse(|_| {}).unwrap();
    let error = manifest
        .validate_settings(
            &json!({ "target": "here" }),
            &json!({ "token": ["hunter2"] }),
        )
        .unwrap_err();
    let shown = format!("{error:?}");
    assert!(shown.contains("auth/token"), "{shown}");
    assert!(!shown.contains("hunter2"), "{shown}");
}
