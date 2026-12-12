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
        // Output schemas are free JSON Schema, so here the validator itself has to refuse.
        let message =
            refused(|m| m["operations"][0]["output_schema"] = json!({ "$ref": reference }));
        assert!(message.contains("not a usable"), "{message}");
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

#[test]
fn every_part_of_a_settings_schema_is_declared() {
    let nested =
        |property: Value| move |m: &mut Value| m["config_schema"]["properties"]["proxy"] = property;
    // Open nested object, untyped node, untyped array, map without a value shape.
    refused(nested(
        json!({ "type": "object", "properties": { "host": { "type": "string" } } }),
    ));
    refused(nested(json!({})));
    refused(nested(json!({ "type": "array" })));
    refused(nested(
        json!({ "type": "object", "additionalProperties": true }),
    ));
    refused(nested(json!({
        "type": "array",
        "items": { "type": "object", "properties": {} }
    })));
    for keyword in [
        "$ref",
        "allOf",
        "anyOf",
        "oneOf",
        "patternProperties",
        "$defs",
    ] {
        refused(nested(json!({ "type": "string", keyword: {} })));
    }
    refused(|m| m["auth_schema"]["patternProperties"] = json!({ "token$": { "type": "integer" } }));
    // A map of declared shape is fine.
    parse(nested(json!({
        "type": "object",
        "additionalProperties": { "type": "string" }
    })))
    .unwrap();
}

#[test]
fn secret_names_are_recognised_however_they_are_written() {
    for name in [
        "privateKey",
        "secret_access_key",
        "SecretKey",
        "passphrase",
        "tokens",
        "Api-Keys",
        "authorization",
        "session_cookie",
    ] {
        refused(|m| m["config_schema"]["properties"][name] = json!({ "type": "string" }));
    }
    parse(|m| m["config_schema"]["properties"]["address"] = json!({ "type": "string" })).unwrap();
}

#[test]
fn a_missing_or_unknown_setting_is_named() {
    let manifest = parse(|_| {}).unwrap();
    let error = manifest
        .validate_settings(&json!({ "surprise": 1 }), &json!({}))
        .unwrap_err();
    let fields: Vec<&str> = error.0.iter().map(|i| i.field.as_str()).collect();
    assert!(fields.contains(&"config/target"), "{fields:?}");
    assert!(fields.contains(&"config/surprise"), "{fields:?}");

    let mut made_up = serde_json::Map::new();
    made_up.insert("x".repeat(500), json!(1));
    made_up.insert("target".into(), json!("here"));
    let error = manifest
        .validate_settings(&made_up.into(), &json!({}))
        .unwrap_err();
    assert!(error.0[0].field.len() < 100);
}

#[test]
fn a_field_order_names_every_field_once() {
    parse(|m| m["ui_schema"] = json!({ "order": { "config": ["target"], "auth": ["token"] } }))
        .unwrap();
    for order in [
        json!([]),
        json!(["target", "target"]),
        json!(["other"]),
        json!([1]),
        json!("target"),
    ] {
        refused(|m| m["ui_schema"] = json!({ "order": { "config": order } }));
    }
}

#[test]
fn an_operation_input_order_names_every_field_once() {
    parse(|m| m["ui_schema"] = json!({ "order": { "input": { "echo": ["text"] } } })).unwrap();
    for input in [
        json!({ "echo": [] }),
        json!({ "echo": ["text", "text"] }),
        json!({ "echo": ["other"] }),
        json!({ "echo": "text" }),
        json!({ "missing": ["text"] }),
        json!(["text"]),
    ] {
        refused(|m| m["ui_schema"] = json!({ "order": { "input": input } }));
    }
}

#[test]
fn a_shown_when_rule_points_from_a_declared_field_to_a_choice() {
    fn with(rules: Value) -> impl FnOnce(&mut Value) {
        move |m| {
            let properties = &mut m["config_schema"]["properties"];
            properties["mode"] =
                json!({ "type": "string", "enum": ["plain", "signed"], "default": "plain" });
            properties["note"] = json!({ "type": "string" });
            m["ui_schema"] = json!({ "show_when": rules });
        }
    }
    parse(with(json!({
        "auth/token": { "mode": ["signed"] },
        "config/note": { "mode": ["plain", "signed"] }
    })))
    .unwrap();
    for rules in [
        json!([]),
        json!({ "token": { "mode": ["signed"] } }),
        json!({ "auth/other": { "mode": ["signed"] } }),
        json!({ "config/target": { "mode": ["signed"] } }),
        json!({ "auth/token": {} }),
        json!({ "auth/token": { "mode": ["signed"], "note": ["x"] } }),
        json!({ "auth/token": { "note": ["x"] } }),
        json!({ "auth/token": { "mode": [] } }),
        json!({ "auth/token": { "mode": "signed" } }),
        json!({ "auth/token": { "mode": ["sealed"] } }),
        json!({ "config/mode": { "mode": ["signed"] }, "auth/token": { "mode": ["signed"] } }),
    ] {
        refused(with(rules));
    }
    // A choice that may be left unset gives the form nothing to decide with.
    refused(|m| {
        with(json!({ "auth/token": { "mode": ["signed"] } }))(m);
        m["config_schema"]["properties"]["mode"] =
            json!({ "type": "string", "enum": ["plain", "signed"] });
    });
}

#[test]
fn a_ui_schema_has_no_unknown_keys() {
    parse(|m| m["ui_schema"] = json!({})).unwrap();
    for ui_schema in [json!([]), json!("order"), json!({ "showWhen": {} })] {
        refused(|m| m["ui_schema"] = ui_schema);
    }
}
