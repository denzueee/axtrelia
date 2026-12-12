//! What a workflow is: nodes that read, decide, map and call, joined by `next` links.
//!
//! A definition is plain JSON so that it can be stored, copied into an execution and drawn by a
//! designer later. It is checked in full before it is stored: a workflow that cannot run is
//! refused when it is saved, not when it is needed.
//!
//! Values flow through a context: `/input` is what started the run and `/<node>` is the output
//! of a node that already ran. A template is any JSON; an object `{"$ref": "/node/pointer"}`
//! inside it is replaced by what it points at.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const MAX_NODES: usize = 50;
pub const MAX_BYTES: usize = 64 * 1024;
const MAX_DEPTH: usize = 8;
/// The name of what started the run, in the context.
pub const INPUT: &str = "input";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    pub start: String,
    pub nodes: BTreeMap<String, Node>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Eq,
    Ne,
    Gt,
    Gte,
    Lt,
    Lte,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    /// Reads a data point; the output is its reading as a canonical event. Things are named,
    /// not numbered, because the same workflow runs in every environment of the project and
    /// each environment has its own assets and connections.
    ReadPoint {
        asset: String,
        data_point: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// Goes to `then` or `else`; either may be absent, which ends the run there.
    Condition {
        left: Value,
        op: Op,
        right: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<String>,
        #[serde(default, rename = "else", skip_serializing_if = "Option::is_none")]
        otherwise: Option<String>,
    },
    /// Builds a new value from the context.
    Map {
        output: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// Calls an operation of a connection, by the connection's name. The engine adds the
    /// idempotency key.
    Call {
        connection: String,
        operation: String,
        input: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
}

/// One reason a definition is refused, with where in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// A JSON pointer into the definition, such as `/nodes/check/then`.
    pub at: String,
    pub issue: &'static str,
}

impl Node {
    /// Where the run goes after this node, given what it decided.
    pub fn targets(&self) -> Vec<&str> {
        match self {
            Node::ReadPoint { next, .. } | Node::Map { next, .. } | Node::Call { next, .. } => {
                next.iter().map(String::as_str).collect()
            }
            Node::Condition {
                then, otherwise, ..
            } => then
                .iter()
                .chain(otherwise.iter())
                .map(String::as_str)
                .collect(),
        }
    }

    /// The templates this node reads from the context.
    fn templates(&self) -> Vec<(&'static str, &Value)> {
        match self {
            Node::ReadPoint { .. } => vec![],
            Node::Condition { left, right, .. } => vec![("left", left), ("right", right)],
            Node::Map { output, .. } => vec![("output", output)],
            Node::Call { input, .. } => vec![("input", input)],
        }
    }
}

fn valid_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase())
        && id.len() <= 32
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

impl Definition {
    /// Every reason the definition cannot run. Empty means it can.
    pub fn problems(&self) -> Vec<Problem> {
        let found = RefCell::new(Vec::new());
        let add = |at: String, issue: &'static str| found.borrow_mut().push(Problem { at, issue });

        if self.nodes.is_empty() {
            add("/nodes".into(), "no_nodes");
            return found.into_inner();
        }
        if self.nodes.len() > MAX_NODES {
            add("/nodes".into(), "too_many_nodes");
            return found.into_inner();
        }
        if serde_json::to_vec(self).map_or(usize::MAX, |bytes| bytes.len()) > MAX_BYTES {
            add(String::new(), "too_large");
            return found.into_inner();
        }
        for id in self.nodes.keys() {
            if !valid_id(id) || id == INPUT {
                add(format!("/nodes/{id}"), "invalid_node_id");
            }
        }
        if !self.nodes.contains_key(&self.start) {
            add("/start".into(), "no_such_node");
        }
        for (id, node) in &self.nodes {
            let link = |field: &str, target: &Option<String>| {
                if target.as_ref().is_some_and(|t| !self.nodes.contains_key(t)) {
                    add(format!("/nodes/{id}/{field}"), "no_such_node");
                }
            };
            match node {
                Node::Condition {
                    then, otherwise, ..
                } => {
                    link("then", then);
                    link("else", otherwise);
                }
                Node::ReadPoint { next, .. } | Node::Map { next, .. } | Node::Call { next, .. } => {
                    link("next", next)
                }
            }
            if let Node::Call { input, .. } = node {
                match input.as_object() {
                    None => add(format!("/nodes/{id}/input"), "must_be_an_object"),
                    Some(map) if map.contains_key("idempotency_key") => {
                        add(
                            format!("/nodes/{id}/input"),
                            "idempotency_key_is_set_by_the_engine",
                        );
                    }
                    Some(_) => {}
                }
            }
        }
        if !found.borrow().is_empty() {
            return found.into_inner();
        }

        // Links are sound, so order and reach can be worked out.
        let reachable = self.reachable();
        for id in self.nodes.keys() {
            if !reachable.contains(id.as_str()) {
                add(format!("/nodes/{id}"), "not_reachable_from_start");
            }
        }
        let Some(before) = self.before() else {
            add("/nodes".into(), "has_a_cycle");
            return found.into_inner();
        };
        for (id, node) in &self.nodes {
            for (field, template) in node.templates() {
                let at = format!("/nodes/{id}/{field}");
                check_template(template, &at, 0, &mut |at, issue| add(at, issue));
                for pointer in references(template) {
                    let source = pointer.split('/').nth(1).unwrap_or_default();
                    let known = source == INPUT
                        || before
                            .get(id.as_str())
                            .is_some_and(|set| set.contains(source));
                    if !known {
                        add(at.clone(), "refers_to_a_node_that_has_not_run");
                    }
                }
            }
        }
        found.into_inner()
    }

    fn reachable(&self) -> BTreeSet<&str> {
        let mut seen = BTreeSet::new();
        let mut open = vec![self.start.as_str()];
        while let Some(id) = open.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(node) = self.nodes.get(id) {
                open.extend(node.targets());
            }
        }
        seen
    }

    /// For each node reachable from the start, the nodes that run before it on every path to
    /// it: only those can be relied on in the context. `None` when the links form a cycle.
    fn before(&self) -> Option<BTreeMap<&str, BTreeSet<&str>>> {
        // Reverse post-order of a depth-first walk from the start is a topological order.
        let mut post = Vec::new();
        let mut open: BTreeSet<&str> = BTreeSet::new();
        let mut done: BTreeSet<&str> = BTreeSet::new();
        let mut stack = vec![(self.start.as_str(), false)];
        while let Some((id, leaving)) = stack.pop() {
            if leaving {
                open.remove(id);
                done.insert(id);
                post.push(id);
                continue;
            }
            if done.contains(id) {
                continue;
            }
            open.insert(id);
            stack.push((id, true));
            for target in self.nodes.get(id)?.targets() {
                if open.contains(target) {
                    return None;
                }
                if !done.contains(target) {
                    stack.push((target, false));
                }
            }
        }
        let mut before: BTreeMap<&str, Option<BTreeSet<&str>>> = BTreeMap::new();
        before.insert(self.start.as_str(), Some(BTreeSet::new()));
        for id in post.iter().rev() {
            let mine = before.get(id).cloned().flatten().unwrap_or_default();
            let mut through = mine;
            through.insert(id);
            for target in self.nodes.get(*id)?.targets() {
                let entry = before.entry(target).or_insert(None);
                *entry = Some(match entry.take() {
                    None => through.clone(),
                    Some(known) => known.intersection(&through).copied().collect(),
                });
            }
        }
        Some(
            before
                .into_iter()
                .map(|(id, set)| (id, set.unwrap_or_default()))
                .collect(),
        )
    }
}

/// A reference is an object with exactly `$ref`, whose value is a pointer into the context.
fn as_reference(value: &Value) -> Option<&Value> {
    value.as_object().and_then(|map| map.get("$ref"))
}

fn check_template(
    value: &Value,
    at: &str,
    depth: usize,
    add: &mut impl FnMut(String, &'static str),
) {
    if depth > MAX_DEPTH {
        add(at.to_string(), "too_deep");
        return;
    }
    if let Some(pointer) = as_reference(value) {
        let well_formed = value.as_object().is_some_and(|m| m.len() == 1)
            && pointer
                .as_str()
                .is_some_and(|p| p.starts_with('/') && p.len() > 1);
        if !well_formed {
            add(at.to_string(), "not_a_reference");
        }
        return;
    }
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                check_template(inner, &format!("{at}/{key}"), depth + 1, add);
            }
        }
        Value::Array(items) => {
            for (index, inner) in items.iter().enumerate() {
                check_template(inner, &format!("{at}/{index}"), depth + 1, add);
            }
        }
        _ => {}
    }
}

/// Every pointer a template refers to.
fn references(value: &Value) -> Vec<&str> {
    if let Some(pointer) = as_reference(value) {
        return pointer.as_str().into_iter().collect();
    }
    match value {
        Value::Object(map) => map.values().flat_map(references).collect(),
        Value::Array(items) => items.iter().flat_map(references).collect(),
        _ => vec![],
    }
}

/// A reference that points at nothing in the context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved(pub String);

/// Fills in the references of a template from the context.
pub fn resolve(template: &Value, context: &Map<String, Value>) -> Result<Value, Unresolved> {
    if let Some(Value::String(pointer)) = as_reference(template) {
        let (head, rest) = pointer[1..].split_once('/').unwrap_or((&pointer[1..], ""));
        let found = context.get(head).and_then(|root| {
            if rest.is_empty() {
                Some(root)
            } else {
                root.pointer(&format!("/{rest}"))
            }
        });
        return found.cloned().ok_or_else(|| Unresolved(pointer.clone()));
    }
    match template {
        Value::Object(map) => map
            .iter()
            .map(|(key, inner)| Ok((key.clone(), resolve(inner, context)?)))
            .collect::<Result<Map<_, _>, _>>()
            .map(Value::Object),
        Value::Array(items) => items
            .iter()
            .map(|inner| resolve(inner, context))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        other => Ok(other.clone()),
    }
}
