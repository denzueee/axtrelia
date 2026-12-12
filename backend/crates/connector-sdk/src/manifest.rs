//! The manifest every plugin ships, checked when it is loaded.

use std::collections::{BTreeMap, BTreeSet};

use jsonschema::Validator;
use jsonschema::error::ValidationErrorKind;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{ConfigError, FieldIssue};

/// How much of an unknown property's name an error repeats.
const MAX_ECHOED_NAME: usize = 64;

/// How property names that hold a secret end, ignoring case, `_`, `-` and a plural `s`. A
/// manifest may not declare one as plain configuration.
const SECRET_SUFFIXES: &[&str] = &[
    "password",
    "passwd",
    "passphrase",
    "secret",
    "secretkey",
    "accesskey",
    "privatekey",
    "apikey",
    "token",
    "credential",
    "authorization",
    "cookie",
];

/// The JSON Schema keywords settings may use. References, combinators and pattern properties
/// are left out, so every field of a connection's settings is declared where it can be checked
/// and rendered as a form.
const SETTING_KEYWORDS: &[&str] = &[
    "type",
    "title",
    "description",
    "default",
    "properties",
    "required",
    "additionalProperties",
    "items",
    "enum",
    "const",
    "format",
    "pattern",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "minItems",
    "maxItems",
    "uniqueItems",
    "minProperties",
    "maxProperties",
    "x-secret",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Category {
    Industrial,
    Web,
    Database,
    Messaging,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Read,
    Write,
    SubscribePoll,
    SubscribePush,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OperationKind {
    Read,
    Write,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub id: String,
    pub kind: OperationKind,
    pub input_schema: Value,
    pub output_schema: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Egress {
    /// Only addresses on the public internet.
    Public,
    /// Private ranges too, when the organization's policy agrees.
    PrivateAllowed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub egress: Egress,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Writes {
    None,
    /// The plugin has write operations; the host applies the write policy to them.
    Policy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Security {
    pub writes: Writes,
}

/// The manifest as written in `manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestSpec {
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub category: Category,
    pub protocol: String,
    pub runtime_compat: String,
    pub capabilities: Vec<Capability>,
    pub operations: Vec<Operation>,
    pub config_schema: Value,
    pub auth_schema: Value,
    #[serde(default)]
    pub ui_schema: Value,
    pub required_permissions: Vec<String>,
    pub network: Network,
    pub security: Security,
    #[serde(default)]
    pub docs_url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ManifestError {
    #[error("the manifest is not valid JSON of the expected shape: {0}")]
    Shape(String),
    #[error("the manifest is not valid: {0}")]
    Rule(String),
}

fn rule<T>(message: impl Into<String>) -> Result<T, ManifestError> {
    Err(ManifestError::Rule(message.into()))
}

/// A checked manifest with its schemas compiled.
#[derive(Debug)]
pub struct Manifest {
    spec: ManifestSpec,
    config: Validator,
    auth: Validator,
    operations: BTreeMap<String, (Validator, Validator)>,
}

impl Manifest {
    pub fn parse(json: &str) -> Result<Self, ManifestError> {
        let spec: ManifestSpec =
            serde_json::from_str(json).map_err(|e| ManifestError::Shape(e.to_string()))?;
        check_identity(&spec)?;
        check_operations(&spec)?;
        check_setting("config_schema", &spec.config_schema)?;
        check_setting("auth_schema", &spec.auth_schema)?;
        check_no_secrets(&spec.config_schema)?;
        check_auth_properties(&spec.auth_schema)?;
        check_ui_schema(&spec.ui_schema)?;
        check_field_order(&spec)?;
        check_show_when(&spec)?;
        let config = compile_closed_object("config_schema", &spec.config_schema)?;
        let auth = compile_closed_object("auth_schema", &spec.auth_schema)?;
        let mut operations = BTreeMap::new();
        for op in &spec.operations {
            let input = compile_closed_object("input_schema", &op.input_schema)?;
            let output = compile("output_schema", &op.output_schema)?;
            operations.insert(op.id.clone(), (input, output));
        }
        Ok(Self {
            spec,
            config,
            auth,
            operations,
        })
    }

    pub fn spec(&self) -> &ManifestSpec {
        &self.spec
    }

    pub fn id(&self) -> &str {
        &self.spec.id
    }

    pub fn operation(&self, id: &str) -> Option<&Operation> {
        self.spec.operations.iter().find(|op| op.id == id)
    }

    /// Checks settings against `config_schema` and `auth_schema`.
    pub fn validate_settings(&self, config: &Value, auth: &Value) -> Result<(), ConfigError> {
        let mut issues = issues("config", &self.config, config);
        issues.extend(self::issues("auth", &self.auth, auth));
        if issues.is_empty() {
            Ok(())
        } else {
            Err(ConfigError(issues))
        }
    }

    /// Whether an input matches the schema of an operation, for callers that store one.
    pub fn input_is_valid(&self, op: &str, input: &Value) -> bool {
        self.operations
            .get(op)
            .is_some_and(|(schema, _)| schema.is_valid(input))
    }

    pub(crate) fn output_is_valid(&self, op: &str, output: &Value) -> bool {
        self.operations
            .get(op)
            .is_some_and(|(_, schema)| schema.is_valid(output))
    }
}

/// Field and rule only: the validator's own messages quote the value, which may be a secret.
fn issues(prefix: &str, schema: &Validator, value: &Value) -> Vec<FieldIssue> {
    let mut found = Vec::new();
    for error in schema.iter_errors(value) {
        let parent = format!("{prefix}{}", error.instance_path());
        let issue = error.kind().keyword().to_string();
        // These two are reported on the object; a form needs the property.
        let names: Vec<String> = match error.kind() {
            ValidationErrorKind::Required { property } => {
                property.as_str().map(str::to_string).into_iter().collect()
            }
            ValidationErrorKind::AdditionalProperties { unexpected } => unexpected.clone(),
            _ => Vec::new(),
        };
        if names.is_empty() {
            found.push(FieldIssue {
                field: parent,
                issue,
            });
            continue;
        }
        for name in names {
            // A name the caller made up is echoed only in part.
            let name: String = name.chars().take(MAX_ECHOED_NAME).collect();
            found.push(FieldIssue {
                field: format!("{parent}/{name}"),
                issue: issue.clone(),
            });
        }
    }
    found
}

fn check_identity(spec: &ManifestSpec) -> Result<(), ManifestError> {
    if spec.manifest_version != 1 {
        return rule("manifest_version must be 1");
    }
    let id_ok = (2..=64).contains(&spec.id.len())
        && spec
            .id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !id_ok {
        return rule("id must be 2 to 64 lowercase letters, digits or hyphens");
    }
    let parts: Vec<&str> = spec.version.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.parse::<u32>().is_err()) {
        return rule("version must be major.minor.patch");
    }
    if spec.name.trim().is_empty() || spec.protocol.trim().is_empty() {
        return rule("name and protocol are required");
    }
    Ok(())
}

fn check_operations(spec: &ManifestSpec) -> Result<(), ManifestError> {
    if spec.operations.is_empty() {
        return rule("at least one operation is required");
    }
    let mut seen = BTreeSet::new();
    for op in &spec.operations {
        if !seen.insert(op.id.as_str()) {
            return rule(format!("operation {} is declared twice", op.id));
        }
    }
    let writes = spec
        .operations
        .iter()
        .any(|op| op.kind == OperationKind::Write);
    let declared = spec.capabilities.contains(&Capability::Write);
    if writes != declared || writes != (spec.security.writes == Writes::Policy) {
        return rule("write operations, the write capability and security.writes must agree");
    }
    Ok(())
}

fn compile(what: &str, schema: &Value) -> Result<Validator, ManifestError> {
    jsonschema::draft202012::new(schema)
        .map_err(|_| ManifestError::Rule(format!("{what} is not a usable JSON Schema")))
}

/// Settings and operation inputs must refuse fields they do not know, so a typo is an error
/// instead of a silently ignored setting.
fn compile_closed_object(what: &str, schema: &Value) -> Result<Validator, ManifestError> {
    let closed = schema.get("type") == Some(&Value::from("object"))
        && schema.get("additionalProperties") == Some(&Value::Bool(false));
    if !closed {
        return rule(format!(
            "{what} must be an object with additionalProperties false"
        ));
    }
    compile(what, schema)
}

/// Every node of a settings schema says what it accepts: a known keyword set, one type, and
/// for objects either no other properties or other properties of a declared shape.
fn check_setting(path: &str, schema: &Value) -> Result<(), ManifestError> {
    let Some(map) = schema.as_object() else {
        return rule(format!("{path} must be a schema object"));
    };
    if let Some(keyword) = map.keys().find(|k| !SETTING_KEYWORDS.contains(&k.as_str())) {
        return rule(format!(
            "{path} uses {keyword}, which settings do not allow"
        ));
    }
    match map.get("type").and_then(Value::as_str) {
        Some("string" | "integer" | "number" | "boolean") => Ok(()),
        Some("array") => match map.get("items") {
            Some(items) => check_setting(&format!("{path}/items"), items),
            None => rule(format!("{path} must declare items")),
        },
        Some("object") => {
            if let Some(properties) = map.get("properties").and_then(Value::as_object) {
                for (name, property) in properties {
                    check_setting(&format!("{path}/{name}"), property)?;
                }
            }
            match map.get("additionalProperties") {
                Some(Value::Bool(false)) => Ok(()),
                Some(other @ Value::Object(_)) => check_setting(&format!("{path}/*"), other),
                _ => rule(format!(
                    "{path} must set additionalProperties to false or a schema"
                )),
            }
        }
        _ => rule(format!("{path} must declare one type")),
    }
}

fn looks_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase().replace(['-', '_'], "");
    let name = name.strip_suffix('s').unwrap_or(&name);
    SECRET_SUFFIXES.iter().any(|s| name.ends_with(s))
}

/// Configuration is stored as it is sent, so no part of it may be a secret.
fn check_no_secrets(schema: &Value) -> Result<(), ManifestError> {
    match schema {
        Value::Object(map) => {
            if map.get("x-secret") == Some(&Value::Bool(true)) {
                return rule("config_schema must not hold secrets; declare them in auth_schema");
            }
            if let Some(Value::Object(properties)) = map.get("properties")
                && let Some(name) = properties.keys().find(|n| looks_secret(n))
            {
                return rule(format!(
                    "config property {name} looks like a secret; declare it in auth_schema"
                ));
            }
            map.values().try_for_each(check_no_secrets)
        }
        Value::Array(items) => items.iter().try_for_each(check_no_secrets),
        _ => Ok(()),
    }
}

/// A misspelled key would be ignored and the form drawn without its rules.
fn check_ui_schema(ui_schema: &Value) -> Result<(), ManifestError> {
    match ui_schema {
        Value::Null => Ok(()),
        Value::Object(map) if map.keys().all(|k| k == "order" || k == "show_when") => Ok(()),
        _ => rule("ui_schema must be an object with order and show_when only"),
    }
}

/// JSON objects have no order, so a form takes it from `ui_schema.order`: `config` and `auth`
/// for the settings, and `input` for the fields of an operation, as an object from operation id
/// to list. A list that is given must name every field of its schema once.
fn check_field_order(spec: &ManifestSpec) -> Result<(), ManifestError> {
    for (part, schema) in [("config", &spec.config_schema), ("auth", &spec.auth_schema)] {
        names_each_once(
            &spec.ui_schema["order"][part],
            schema,
            &format!("ui_schema.order.{part}"),
        )?;
    }
    let input = &spec.ui_schema["order"]["input"];
    if input.is_null() {
        return Ok(());
    }
    let Some(per_operation) = input.as_object() else {
        return rule("ui_schema.order.input must be an object of operation ids");
    };
    for (id, order) in per_operation {
        let Some(operation) = spec.operations.iter().find(|op| &op.id == id) else {
            return rule(format!(
                "ui_schema.order.input names an operation that is not declared: {id}"
            ));
        };
        names_each_once(
            order,
            &operation.input_schema,
            &format!("ui_schema.order.input.{id}"),
        )?;
    }
    Ok(())
}

fn names_each_once(order: &Value, schema: &Value, what: &str) -> Result<(), ManifestError> {
    if order.is_null() {
        return Ok(());
    }
    let listed: Option<Vec<&str>> = order
        .as_array()
        .and_then(|names| names.iter().map(Value::as_str).collect());
    let Some(mut listed) = listed else {
        return rule(format!("{what} must be a list of names"));
    };
    listed.sort_unstable();
    let mut declared: Vec<&str> = schema["properties"]
        .as_object()
        .map(|p| p.keys().map(String::as_str).collect())
        .unwrap_or_default();
    declared.sort_unstable();
    if listed != declared {
        return rule(format!("{what} must name every field of the schema once"));
    }
    Ok(())
}

/// `ui_schema.show_when` says which fields a form shows for a choice, for example a token only
/// for bearer authentication: `{ "auth/token": { "auth_type": ["bearer"] } }`. The choice is a
/// configuration field with an `enum` that is always shown, and a field that may be hidden
/// cannot be required.
fn check_show_when(spec: &ManifestSpec) -> Result<(), ManifestError> {
    let conditions = &spec.ui_schema["show_when"];
    if conditions.is_null() {
        return Ok(());
    }
    let Some(conditions) = conditions.as_object() else {
        return rule("ui_schema.show_when must be an object");
    };
    for (field, condition) in conditions {
        let what = format!("ui_schema.show_when {field}");
        let (schema, name) = match field.split_once('/') {
            Some(("config", name)) => (&spec.config_schema, name),
            Some(("auth", name)) => (&spec.auth_schema, name),
            _ => return rule(format!("{what} must start with config/ or auth/")),
        };
        if !schema["properties"][name].is_object() {
            return rule(format!("{what} names a field that is not declared"));
        }
        if schema["required"]
            .as_array()
            .is_some_and(|required| required.iter().any(|r| r == name))
        {
            return rule(format!("{what}: a required field cannot be hidden"));
        }
        let single = condition.as_object().filter(|c| c.len() == 1);
        let Some((choice, values)) = single.and_then(|c| c.iter().next()) else {
            return rule(format!("{what} must depend on exactly one field"));
        };
        let allowed = spec.config_schema["properties"][choice]["enum"].as_array();
        let Some(allowed) = allowed else {
            return rule(format!("{what} must depend on a config field with an enum"));
        };
        let settled = !spec.config_schema["properties"][choice]["default"].is_null()
            || spec.config_schema["required"]
                .as_array()
                .is_some_and(|required| required.iter().any(|r| r == choice));
        if !settled {
            return rule(format!(
                "{what}: {choice} must be required or have a default"
            ));
        }
        if conditions.contains_key(&format!("config/{choice}")) {
            return rule(format!(
                "{what} depends on a field that may itself be hidden"
            ));
        }
        let listed = values.as_array().filter(|v| !v.is_empty());
        if !listed.is_some_and(|listed| listed.iter().all(|v| allowed.contains(v))) {
            return rule(format!("{what} must list values of {choice}"));
        }
    }
    Ok(())
}

/// Credentials are flat strings, and the ones that are secrets say so.
fn check_auth_properties(schema: &Value) -> Result<(), ManifestError> {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return Ok(());
    };
    for (name, property) in properties {
        if property.get("type") != Some(&Value::from("string")) {
            return rule(format!("auth property {name} must be a string"));
        }
        if looks_secret(name) && property.get("x-secret") != Some(&Value::Bool(true)) {
            return rule(format!("auth property {name} must be marked x-secret"));
        }
    }
    Ok(())
}
