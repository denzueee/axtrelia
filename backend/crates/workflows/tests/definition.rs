#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
//! What a definition may be, and what a template and a condition come to. No database.

use serde_json::{Map, Value, json};
use workflows::Definition;
use workflows::definition::{Op, resolve};
use workflows::eval::compare;
use workflows::event::{Event, Quality, Reading};

fn definition(value: Value) -> Definition {
    serde_json::from_value(value).unwrap()
}

fn issues(value: Value) -> Vec<(String, &'static str)> {
    definition(value)
        .problems()
        .into_iter()
        .map(|p| (p.at, p.issue))
        .collect()
}

/// read -> check -> (then) map -> send
fn good() -> Value {
    json!({
        "start": "read",
        "nodes": {
            "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "check" },
            "check": {
                "type": "condition",
                "left": { "$ref": "/read/decoded/value" }, "op": "gt", "right": 80,
                "then": "map"
            },
            "map": {
                "type": "map",
                "output": { "temperature": { "$ref": "/read/decoded/value" }, "site": "North" },
                "next": "send"
            },
            "send": {
                "type": "call", "connection": "conn_1", "operation": "send",
                "input": { "path": "/tickets", "body": { "$ref": "/map" } }
            }
        }
    })
}

#[test]
fn a_sound_definition_has_no_problems() {
    assert_eq!(issues(good()), vec![]);
}

#[test]
fn unknown_fields_and_types_are_refused_when_reading_it() {
    let mut bad = good();
    bad["nodes"]["read"]["surprise"] = json!(1);
    assert!(serde_json::from_value::<Definition>(bad).is_err());
    let mut bad = good();
    bad["nodes"]["read"]["type"] = json!("write_point");
    assert!(serde_json::from_value::<Definition>(bad).is_err());
}

#[test]
fn links_must_lead_somewhere() {
    let mut bad = good();
    bad["start"] = json!("nope");
    bad["nodes"]["check"]["then"] = json!("gone");
    let found = issues(bad);
    assert!(found.contains(&("/start".into(), "no_such_node")));
    assert!(found.contains(&("/nodes/check/then".into(), "no_such_node")));
}

#[test]
fn a_cycle_is_refused() {
    let mut bad = good();
    bad["nodes"]["send"]["next"] = json!("read");
    assert_eq!(issues(bad), vec![("/nodes".into(), "has_a_cycle")]);
    let mut own = good();
    own["nodes"]["map"]["next"] = json!("map");
    // Looping on itself also cuts `send` off.
    assert!(issues(own).contains(&("/nodes".into(), "has_a_cycle")));
}

#[test]
fn a_node_nothing_leads_to_is_refused() {
    let mut bad = good();
    bad["nodes"]["lost"] = json!({ "type": "map", "output": {} });
    assert_eq!(
        issues(bad),
        vec![("/nodes/lost".into(), "not_reachable_from_start")]
    );
}

#[test]
fn a_reference_must_name_something_that_ran_on_every_path() {
    // `send` sits on both branches of the condition below, so it may rely on `read` and `check`
    // but not on `left`, which only one branch runs.
    let both = json!({
        "start": "read",
        "nodes": {
            "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "check" },
            "check": {
                "type": "condition", "left": { "$ref": "/read/decoded/value" }, "op": "gt",
                "right": 1, "then": "left", "else": "right"
            },
            "left": { "type": "map", "output": {}, "next": "join" },
            "right": { "type": "map", "output": {}, "next": "join" },
            "join": { "type": "map", "output": { "a": { "$ref": "/read" }, "b": { "$ref": "/check" } } }
        }
    });
    assert_eq!(issues(both.clone()), vec![]);
    let mut bad = both;
    bad["nodes"]["join"]["output"] = json!({ "a": { "$ref": "/left/x" } });
    assert_eq!(
        issues(bad),
        vec![(
            "/nodes/join/output".into(),
            "refers_to_a_node_that_has_not_run"
        )]
    );
}

#[test]
fn a_node_cannot_refer_to_itself_or_to_what_comes_after() {
    let mut bad = good();
    bad["nodes"]["map"]["output"] = json!({ "x": { "$ref": "/send/ticket" } });
    assert_eq!(
        issues(bad),
        vec![(
            "/nodes/map/output".into(),
            "refers_to_a_node_that_has_not_run"
        )]
    );
}

#[test]
fn input_is_always_there() {
    let mut ok = good();
    ok["nodes"]["map"]["output"] = json!({ "limit": { "$ref": "/input/limit" } });
    assert_eq!(issues(ok), vec![]);
}

#[test]
fn a_reference_has_one_key_and_a_pointer() {
    for wrong in [
        json!({ "$ref": "no-slash" }),
        json!({ "$ref": "/" }),
        json!({ "$ref": 3 }),
        json!({ "$ref": "/read", "also": 1 }),
    ] {
        let mut bad = good();
        bad["nodes"]["map"]["output"] = json!({ "x": wrong });
        let found = issues(bad);
        assert!(
            found.iter().any(|(_, issue)| *issue == "not_a_reference"),
            "{found:?}"
        );
    }
}

#[test]
fn a_call_sets_no_idempotency_key_of_its_own() {
    let mut bad = good();
    bad["nodes"]["send"]["input"]["idempotency_key"] = json!("mine");
    assert_eq!(
        issues(bad),
        vec![(
            "/nodes/send/input".into(),
            "idempotency_key_is_set_by_the_engine"
        )]
    );
    let mut bad = good();
    bad["nodes"]["send"]["input"] = json!([1]);
    assert_eq!(
        issues(bad),
        vec![("/nodes/send/input".into(), "must_be_an_object")]
    );
}

#[test]
fn node_ids_are_plain_and_input_is_taken() {
    let mut bad = good();
    bad["nodes"]["Bad Id"] = json!({ "type": "map", "output": {} });
    bad["nodes"]["input"] = json!({ "type": "map", "output": {} });
    let found = issues(bad);
    assert!(found.contains(&("/nodes/Bad Id".into(), "invalid_node_id")));
    assert!(found.contains(&("/nodes/input".into(), "invalid_node_id")));
}

#[test]
fn size_is_bounded() {
    let mut nodes = Map::new();
    for i in 0..51 {
        nodes.insert(format!("n{i}"), json!({ "type": "map", "output": {} }));
    }
    assert_eq!(
        issues(json!({ "start": "n0", "nodes": nodes })),
        vec![("/nodes".into(), "too_many_nodes")]
    );
    let mut big = good();
    big["nodes"]["map"]["output"] = json!({ "text": "x".repeat(70_000) });
    assert_eq!(issues(big), vec![(String::new(), "too_large")]);
    assert_eq!(
        issues(json!({ "start": "a", "nodes": {} })),
        vec![("/nodes".into(), "no_nodes")]
    );
}

#[test]
fn a_template_is_too_deep_past_eight_levels() {
    let mut deep = json!(1);
    for _ in 0..10 {
        deep = json!({ "k": deep });
    }
    let mut bad = good();
    bad["nodes"]["map"]["output"] = deep;
    assert!(issues(bad).iter().any(|(_, issue)| *issue == "too_deep"));
}

fn context(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

#[test]
fn references_are_filled_in_anywhere_in_a_template() {
    let ctx = context(json!({ "read": { "v": [10, 20], "n": null }, "input": { "k": "x" } }));
    let template = json!({
        "a": { "$ref": "/read/v/1" },
        "b": [{ "$ref": "/input/k" }, 3, "text"],
        "c": { "$ref": "/read/n" },
        "d": { "$ref": "/input" }
    });
    assert_eq!(
        resolve(&template, &ctx).unwrap(),
        json!({ "a": 20, "b": ["x", 3, "text"], "c": null, "d": { "k": "x" } })
    );
}

#[test]
fn a_reference_to_nothing_says_which() {
    let ctx = context(json!({ "read": {} }));
    for pointer in ["/read/missing", "/other", "/read/v/0"] {
        let error = resolve(&json!({ "x": { "$ref": pointer } }), &ctx).unwrap_err();
        assert_eq!(error.0, pointer);
    }
}

#[test]
fn numbers_are_put_in_order_and_other_things_are_not() {
    assert_eq!(compare(&json!(90.5), Op::Gt, &json!(80)), Ok(true));
    assert_eq!(compare(&json!(80), Op::Gte, &json!(80.0)), Ok(true));
    assert_eq!(compare(&json!(80), Op::Lt, &json!(80)), Ok(false));
    assert_eq!(compare(&json!(1), Op::Lte, &json!(2)), Ok(true));
    assert_eq!(compare(&json!(1), Op::Eq, &json!(1.0)), Ok(true));
    assert_eq!(compare(&json!("a"), Op::Eq, &json!("a")), Ok(true));
    assert_eq!(compare(&json!("a"), Op::Ne, &json!("b")), Ok(true));
    assert_eq!(compare(&json!(null), Op::Eq, &json!(null)), Ok(true));
    assert!(compare(&json!("10"), Op::Gt, &json!(2)).is_err());
    assert!(compare(&json!(null), Op::Lt, &json!(2)).is_err());
    assert!(compare(&json!([1]), Op::Gte, &json!([1])).is_err());
}

#[test]
fn a_reading_becomes_a_canonical_event() {
    use shared_kernel::{AssetId, ConnectionId, DataPointId, OrganizationId};
    let org = OrganizationId::new();
    let (connection, asset, point) = (ConnectionId::new(), AssetId::new(), DataPointId::new());
    let reading = |value: Value| Reading {
        organization: org,
        connection,
        asset,
        data_point: point,
        value,
        unit: "degC",
        native: json!({ "protocol": "modbus-tcp", "address": 100 }),
        occurred_at: time::OffsetDateTime::UNIX_EPOCH,
        idempotency_key: "exe_1:read",
    };

    let event = Event::telemetry(reading(json!(24.5)));
    assert_eq!(event.schema, "axtrelia.telemetry/1");
    assert!(event.id.starts_with("evt_"));
    assert_eq!(event.organization_id, org.public());
    assert_eq!(event.source.data_point_id, point.public());
    assert_eq!(event.occurred_at, "1970-01-01T00:00:00Z");
    assert_eq!(event.decoded.quality, Quality::Good);
    let value = event.to_value();
    assert_eq!(value["decoded"]["value"], 24.5);
    assert_eq!(value["decoded"]["quality"], "good");
    assert_eq!(value["idempotency_key"], "exe_1:read");

    let none = Event::telemetry(reading(Value::Null));
    assert_eq!(none.decoded.quality, Quality::Bad);
    assert_ne!(event.id, none.id);
}

fn notifying(text: &str) -> Value {
    json!({
        "start": "read",
        "nodes": {
            "read": { "type": "read_point", "asset": "Chiller", "data_point": "Supply", "next": "tell" },
            "tell": { "type": "notify", "channel": "Ops", "text": text }
        }
    })
}

#[test]
fn a_message_may_use_the_input_and_what_ran_before_it() {
    assert!(issues(notifying("Supply {{/read/value}} {{ /input/site }} ok")).is_empty());
    assert!(issues(notifying("no values at all")).is_empty());
}

#[test]
fn a_message_that_cannot_be_filled_in_is_refused_where_it_is_written() {
    for text in [
        "{{/read/value",
        "{{ }}",
        "{{value}}",
        "{{/}}",
        "}} stray",
        "{{/a/{{/b}}}}",
        "",
    ] {
        assert_eq!(
            issues(notifying(text)),
            [(
                "/nodes/tell/text".to_string(),
                if text.is_empty() {
                    "must_be_1_to_2000_characters"
                } else {
                    "bad_text_template"
                }
            )],
            "{text:?}"
        );
    }
    assert_eq!(
        issues(notifying(&"a".repeat(2001))),
        [(
            "/nodes/tell/text".to_string(),
            "must_be_1_to_2000_characters"
        )]
    );
    assert_eq!(
        issues(notifying("{{/later/value}}")),
        [(
            "/nodes/tell/text".to_string(),
            "refers_to_a_node_that_has_not_run"
        )]
    );
}

#[test]
fn a_message_needs_a_channel() {
    let mut d = notifying("hi");
    d["nodes"]["tell"]["channel"] = json!("  ");
    assert_eq!(
        issues(d),
        [("/nodes/tell/channel".to_string(), "must_name_a_channel")]
    );
}

#[test]
fn a_text_is_filled_in_with_values_as_they_read() {
    use workflows::definition::{render, text_parts};
    let mut context = Map::new();
    context.insert(
        "input".into(),
        json!({ "site": "North", "n": 3, "on": true, "none": null, "list": [1, "a"] }),
    );
    assert_eq!(
        render(
            "{{/input/site}}: {{/input/n}} {{/input/on}} {{/input/none}} {{/input/list}}",
            &context
        )
        .unwrap(),
        "North: 3 true — [1,\"a\"]"
    );
    // A value that looks like a template is not filled in again.
    context.insert("input".into(), json!({ "x": "{{/input/x}}" }));
    assert_eq!(render("{{/input/x}}", &context).unwrap(), "{{/input/x}}");
    assert!(render("{{/input/missing}}", &context).is_err());
    assert_eq!(text_parts("a{{/b}}c").unwrap().len(), 3);
}
