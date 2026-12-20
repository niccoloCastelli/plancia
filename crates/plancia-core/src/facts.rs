//! What the side panel says about an object beyond its metadata: the
//! facts of its kind, in groups, worked out from the object alone.
//!
//! The kinds of the integrations have them ([`crate::flux`],
//! [`crate::certs`], [`crate::gateway`], [`crate::autoscale`]): when a
//! certificate expires, what an autoscaler measures, which listeners a
//! Gateway has. A fact may carry a level, and then shows as a status, or
//! name another object, and then leads to it.
//!
//! The helpers the four modules share are here too: conditions, texts
//! and times read from a dynamic object, tolerant of what a version of a
//! kind does not have.

use kube::api::DynamicObject;
use serde_json::Value;

use crate::discovery::ResourceKind;
use crate::object::{ObjKey, age, parse_time};
use crate::view::{CellValue, Level};

/// Another object a fact names. It may not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub group: String,
    pub kind: String,
    pub key: ObjKey,
}

impl Link {
    pub fn new(group: &str, kind: &str, namespace: Option<&str>, name: &str) -> Self {
        Self { group: group.to_string(), kind: kind.to_string(), key: ObjKey::new(namespace, name) }
    }
}

/// One thing the panel says: a label and a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub label: String,
    pub value: String,
    /// The value is a state: it shows as a status of this level.
    pub level: Option<Level>,
    /// The value names an object: pressing it opens that object.
    pub link: Option<Link>,
}

impl Fact {
    pub fn text(label: &str, value: impl Into<String>) -> Self {
        Self { label: label.to_string(), value: value.into(), level: None, link: None }
    }

    pub fn status(label: &str, level: Level, value: impl Into<String>) -> Self {
        Self { label: label.to_string(), value: value.into(), level: Some(level), link: None }
    }

    pub fn link(label: &str, link: Link) -> Self {
        Self { label: label.to_string(), value: link.key.name.clone(), level: None, link: Some(link) }
    }
}

/// Some facts under one heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub title: String,
    pub facts: Vec<Fact>,
}

/// Collects the facts of one group, leaving out what the object does not say.
#[derive(Debug)]
pub(crate) struct Facts {
    title: String,
    facts: Vec<Fact>,
}

impl Facts {
    pub fn new(title: impl Into<String>) -> Self {
        Self { title: title.into(), facts: Vec::new() }
    }

    /// A text, unless it is empty.
    pub fn text(&mut self, label: &str, value: impl Into<String>) -> &mut Self {
        let value = value.into();
        if !value.is_empty() {
            self.facts.push(Fact::text(label, value));
        }
        self
    }

    pub fn status(&mut self, label: &str, level: Level, value: impl Into<String>) -> &mut Self {
        self.facts.push(Fact::status(label, level, value));
        self
    }

    /// A status cell as a fact; other cells as text.
    pub fn cell(&mut self, label: &str, cell: CellValue) -> &mut Self {
        match cell {
            CellValue::Status { label: word, level } => self.status(label, level, word),
            other => self.text(label, other.text()),
        }
    }

    /// A link, unless the name is empty.
    pub fn link(&mut self, label: &str, link: Link) -> &mut Self {
        if !link.key.name.is_empty() {
            self.facts.push(Fact::link(label, link));
        }
        self
    }

    /// A link that shows as `value` in place of the name alone.
    pub fn link_as(&mut self, label: &str, value: impl Into<String>, link: Link) -> &mut Self {
        if !link.key.name.is_empty() {
            self.facts.push(Fact { value: value.into(), ..Fact::link(label, link) });
        }
        self
    }

    pub fn push(&mut self, fact: Fact) -> &mut Self {
        self.facts.push(fact);
        self
    }

    /// A moment, as its date and how far it is from `now`.
    pub fn time(&mut self, label: &str, at: Option<i64>, now: i64) -> &mut Self {
        if let Some(at) = at {
            self.facts.push(Fact::text(label, moment(at, now)));
        }
        self
    }

    /// The group, when it says anything.
    pub fn done(self, into: &mut Vec<Group>) {
        if !self.facts.is_empty() {
            into.push(Group { title: self.title, facts: self.facts });
        }
    }
}

/// The facts of `object` of `kind`, in the order a panel shows them.
/// Empty for a kind without any.
pub fn facts(kind: &ResourceKind, object: &DynamicObject, now: i64) -> Vec<Group> {
    let mut groups = Vec::new();
    crate::flux::facts(kind, object, now, &mut groups);
    crate::certs::facts(kind, object, now, &mut groups);
    crate::gateway::facts(kind, object, &mut groups);
    crate::autoscale::facts(kind, object, now, &mut groups);
    groups
}

/// A date with how far away it is: `2027-03-01 10:00 UTC, in 63d`.
pub fn moment(at: i64, now: i64) -> String {
    let date = k8s_openapi::jiff::Timestamp::from_second(at)
        .map(|stamp| stamp.strftime("%Y-%m-%d %H:%M UTC").to_string())
        .unwrap_or_default();
    format!("{date}, {}", distance(at, now))
}

/// How far a moment is from `now`: `in 63d`, `2h ago`.
pub fn distance(at: i64, now: i64) -> String {
    if at > now { format!("in {}", age(at - now)) } else { format!("{} ago", age(now - at)) }
}

pub(crate) fn text<'a>(object: &'a DynamicObject, pointer: &str) -> &'a str {
    object.data.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

pub(crate) fn number(object: &DynamicObject, pointer: &str) -> Option<i64> {
    object.data.pointer(pointer).and_then(Value::as_i64)
}

pub(crate) fn time(object: &DynamicObject, pointer: &str) -> Option<i64> {
    object.data.pointer(pointer).and_then(Value::as_str).and_then(parse_time)
}

pub(crate) fn items<'a>(value: &'a Value, pointer: &str) -> impl Iterator<Item = &'a Value> {
    value.pointer(pointer).and_then(Value::as_array).into_iter().flatten()
}

/// The texts of a list of strings, joined: `a, b`.
pub(crate) fn joined(object: &DynamicObject, pointer: &str) -> String {
    items(&object.data, pointer).filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
}

/// The first line of a text: messages of controllers run long.
pub(crate) fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_string()
}

/// The condition `kind` among `conditions`.
pub(crate) fn condition_in<'a>(conditions: Option<&'a Value>, kind: &str) -> Option<&'a Value> {
    conditions.and_then(Value::as_array).into_iter().flatten().find(|c| c["type"] == kind)
}

/// The condition `kind` of an object's status.
pub(crate) fn condition<'a>(object: &'a DynamicObject, kind: &str) -> Option<&'a Value> {
    condition_in(object.data.pointer("/status/conditions"), kind)
}

/// Whether the condition `kind` is there and `True`.
pub(crate) fn holds(object: &DynamicObject, kind: &str) -> bool {
    condition(object, kind).is_some_and(|c| c["status"] == "True")
}

/// `True`, `False`, or nothing when the condition is not there.
pub(crate) fn state(condition: Option<&Value>) -> Option<&str> {
    condition.and_then(|c| c["status"].as_str())
}

pub(crate) fn reason(condition: Option<&Value>) -> &str {
    condition.and_then(|c| c["reason"].as_str()).unwrap_or_default()
}

pub(crate) fn message(condition: Option<&Value>) -> String {
    first_line(condition.and_then(|c| c["message"].as_str()).unwrap_or_default())
}

/// When a condition last changed, in Unix seconds.
pub(crate) fn since(condition: Option<&Value>) -> Option<i64> {
    condition.and_then(|c| c["lastTransitionTime"].as_str()).and_then(parse_time)
}

/// A condition as a fact: `True` reads as Yes with the level `good`,
/// `False` as its reason (or `Not <name>`) with the level `bad`, with
/// the controller's message after it. The label already names the
/// condition, so a condition that holds does not repeat it.
pub(crate) fn condition_fact(label: &str, found: Option<&Value>, good: Level, bad: Level) -> Option<Fact> {
    let said = message(found);
    let with = |word: &str| if said.is_empty() { word.to_string() } else { format!("{word}: {said}") };
    match state(found)? {
        "True" => Some(Fact::status(label, good, "Yes")),
        "False" => {
            let word = match reason(found) {
                "" => format!("Not {}", label.to_lowercase()),
                reason => reason.to_string(),
            };
            Some(Fact::status(label, bad, with(&word)))
        }
        _ => Some(Fact::status(label, Level::Unknown, with("Unknown"))),
    }
}

pub(crate) fn status(label: impl Into<String>, level: Level) -> CellValue {
    CellValue::Status { label: label.into(), level }
}

pub(crate) fn text_cell(text: impl Into<String>) -> CellValue {
    let text = text.into();
    if text.is_empty() { CellValue::Empty } else { CellValue::Text(text) }
}

#[cfg(test)]
pub(crate) mod tests {
    use serde_json::json;

    use super::*;

    pub(crate) fn object(value: Value) -> DynamicObject {
        serde_json::from_value(value).unwrap()
    }

    /// The facts of all groups as `label: value` lines, a status with its
    /// level and a link with its kind.
    pub(crate) fn said(groups: &[Group]) -> Vec<String> {
        groups
            .iter()
            .flat_map(|group| {
                std::iter::once(format!("# {}", group.title)).chain(group.facts.iter().map(|fact| {
                    match (&fact.level, &fact.link) {
                        (Some(level), _) => format!("{}: {} [{level:?}]", fact.label, fact.value),
                        (None, Some(link)) => format!("{}: {} -> {}/{}", fact.label, fact.value, link.kind, link.key),
                        (None, None) => format!("{}: {}", fact.label, fact.value),
                    }
                }))
            })
            .collect()
    }

    #[test]
    fn moments_say_how_far_they_are() {
        let now = parse_time("2026-12-20T10:00:00Z").unwrap();
        let later = parse_time("2027-02-21T10:00:00Z").unwrap();
        assert_eq!(distance(later, now), "in 63d");
        assert_eq!(distance(now - 7200, now), "120m ago");
        assert_eq!(moment(later, now), "2027-02-21 10:00 UTC, in 63d");
    }

    #[test]
    fn conditions_read_as_facts() {
        let it = object(json!({"metadata": {"name": "x"}, "status": {"conditions": [
            {"type": "Ready", "status": "True", "lastTransitionTime": "2026-12-01T00:00:00Z"},
            {"type": "Programmed", "status": "False", "reason": "AddressNotAssigned", "message": "no address\nmore"},
            {"type": "Odd", "status": "Unknown"},
        ]}}));
        assert!(holds(&it, "Ready") && !holds(&it, "Programmed") && !holds(&it, "Missing"));
        assert_eq!(since(condition(&it, "Ready")), parse_time("2026-12-01T00:00:00Z"));
        let fact = |kind| condition_fact(kind, condition(&it, kind), Level::Ok, Level::Error);
        assert_eq!(fact("Ready"), Some(Fact::status("Ready", Level::Ok, "Yes")));
        assert_eq!(
            fact("Programmed"),
            Some(Fact::status("Programmed", Level::Error, "AddressNotAssigned: no address"))
        );
        assert_eq!(fact("Odd"), Some(Fact::status("Odd", Level::Unknown, "Unknown")));
        assert_eq!(fact("Missing"), None);
    }
}
