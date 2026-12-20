//! The Gateway API: GatewayClasses, Gateways with their listeners, the
//! routes attached to them and ReferenceGrants, read from their custom
//! resources (`gateway.networking.k8s.io`, any served version).
//!
//! A GatewayClass opens into its Gateways, a Gateway into its listeners
//! (parts of it, not objects: [`crate::relation::Part`]), a listener into
//! the routes attached to it, in whatever namespace they live, and a
//! route into the Services it sends to.

use kube::api::DynamicObject;
use serde_json::Value;

use crate::discovery::ResourceKind;
use crate::facts::{
    self, Facts, Group, Link, condition, condition_fact, condition_in, items, joined, reason, state, text, text_cell,
};
use crate::relation::{Part, Reach, Relation, Via, name, namespaced_name};
use crate::view::{CellValue, ColumnDef, Level, Size};

pub const GROUP: &str = "gateway.networking.k8s.io";

/// The kinds of route.
pub const ROUTES: [&str; 5] = ["HTTPRoute", "GRPCRoute", "TCPRoute", "TLSRoute", "UDPRoute"];

fn is_route(kind: &ResourceKind) -> bool {
    kind.group == GROUP && ROUTES.contains(&kind.kind.as_str())
}

/// Whether a parent reference of a route is to a Gateway: that is what
/// it is unless it says otherwise.
fn refers_to_gateway(parent: &Value) -> bool {
    parent["kind"].as_str().is_none_or(|kind| kind == "Gateway")
        && parent["group"].as_str().is_none_or(|group| group == GROUP)
}

/// The namespace a reference of `object` points into: the one it names,
/// or the object's own.
fn namespace_of<'a>(object: &'a DynamicObject, reference: &'a Value) -> &'a str {
    reference["namespace"]
        .as_str()
        .filter(|ns| !ns.is_empty())
        .or(object.metadata.namespace.as_deref())
        .unwrap_or_default()
}

/// The Gateways a route asks to be attached to, as `namespace/name`.
fn route_gateways(route: &DynamicObject) -> Vec<String> {
    let mut found: Vec<String> = items(&route.data, "/spec/parentRefs")
        .filter(|parent| refers_to_gateway(parent))
        .filter_map(|parent| Some(format!("{}/{}", namespace_of(route, parent), parent["name"].as_str()?)))
        .collect();
    found.sort();
    found.dedup();
    found
}

fn gateway_class(gateway: &DynamicObject) -> Vec<String> {
    crate::relation::text(gateway, "/spec/gatewayClassName")
}

/// The children objects of a GatewayClass or a Gateway have. What a
/// route leads to is with the other backends, in the relation table.
pub(crate) fn relations(kind: &ResourceKind) -> Option<Vec<Relation>> {
    let attached = |route| {
        Relation::new(GROUP, route, Via::Keys { parent: namespaced_name, child: route_gateways })
            .meta()
            .reaching(Reach::All)
    };
    match (kind.group.as_str(), kind.kind.as_str()) {
        (GROUP, "GatewayClass") => {
            Some(vec![Relation::new(GROUP, "Gateway", Via::Keys { parent: name, child: gateway_class }).meta()])
        }
        (GROUP, "Gateway") => Some(ROUTES.into_iter().map(attached).collect()),
        _ => None,
    }
}

/// Whether `route` attaches to the listener `listener` of `gateway`: a
/// parent reference names the Gateway and either no listener (it then
/// asks for all of them) or this one, by name or by port.
pub fn attaches(route: &DynamicObject, gateway: &DynamicObject, listener: &str) -> bool {
    let (Some(gateway_name), Some(gateway_namespace)) = (&gateway.metadata.name, &gateway.metadata.namespace) else {
        return false;
    };
    let port = items(&gateway.data, "/spec/listeners").find(|l| l["name"] == listener).and_then(|l| l["port"].as_i64());
    items(&route.data, "/spec/parentRefs").any(|parent| {
        refers_to_gateway(parent)
            && parent["name"].as_str() == Some(gateway_name.as_str())
            && namespace_of(route, parent) == gateway_namespace
            && parent["sectionName"].as_str().is_none_or(|section| section == listener)
            && parent["port"].as_i64().is_none_or(|wanted| Some(wanted) == port)
    })
}

/// The first of `conditions` that says something is wrong, and failing
/// that the best that can be said.
fn standing(conditions: Option<&Value>) -> (Level, String) {
    let found = |kind| condition_in(conditions, kind);
    let word = |found: Option<&Value>, otherwise: &str| match reason(found) {
        "" => otherwise.to_string(),
        reason => reason.to_string(),
    };
    if state(found("Accepted")) == Some("False") {
        return (Level::Error, word(found("Accepted"), "Not accepted"));
    }
    if state(found("Conflicted")) == Some("True") {
        return (Level::Error, word(found("Conflicted"), "Conflicted"));
    }
    if state(found("ResolvedRefs")) == Some("False") {
        return (Level::Error, word(found("ResolvedRefs"), "Unresolved references"));
    }
    match state(found("Programmed")) {
        Some("True") => (Level::Ok, "Programmed".to_string()),
        Some("False") => match reason(found("Programmed")) {
            waiting @ ("Pending" | "AddressNotAssigned") => (Level::Progress, waiting.to_string()),
            other => (Level::Warning, if other.is_empty() { "Not programmed" } else { other }.to_string()),
        },
        Some(_) => (Level::Progress, "Pending".to_string()),
        // Before v1 a Gateway said Ready where it now says Programmed.
        None if state(found("Ready")) == Some("True") => (Level::Ok, "Ready".to_string()),
        None if state(found("Accepted")) == Some("True") => (Level::Ok, "Accepted".to_string()),
        None => (Level::Progress, "Pending".to_string()),
    }
}

fn gateway_status(gateway: &DynamicObject) -> CellValue {
    let (level, word) = standing(gateway.data.pointer("/status/conditions"));
    facts::status(word, level)
}

fn class_status(class: &DynamicObject) -> CellValue {
    let accepted = condition(class, "Accepted");
    match state(accepted) {
        Some("True") => facts::status("Accepted", Level::Ok),
        Some("False") => {
            facts::status(if reason(accepted).is_empty() { "Not accepted" } else { reason(accepted) }, Level::Error)
        }
        _ => facts::status("Pending", Level::Progress),
    }
}

/// How a route stands with the Gateways it asked for: accepted by all of
/// them with its backends found, or the first thing that is wrong.
pub fn route_status(route: &DynamicObject) -> CellValue {
    let parents: Vec<&Value> = items(&route.data, "/status/parents").collect();
    if parents.is_empty() {
        return match items(&route.data, "/spec/parentRefs").next() {
            Some(_) => facts::status("Not attached", Level::Warning),
            None => facts::status("No parent", Level::Inactive),
        };
    }
    for kind in ["Accepted", "ResolvedRefs"] {
        let failed = parents
            .iter()
            .map(|parent| condition_in(parent.get("conditions"), kind))
            .find(|found| state(*found) == Some("False"));
        if let Some(failed) = failed {
            let otherwise = if kind == "Accepted" { "Not accepted" } else { "Unresolved references" };
            return facts::status(if reason(failed).is_empty() { otherwise } else { reason(failed) }, Level::Error);
        }
    }
    let accepted =
        parents.iter().all(|parent| state(condition_in(parent.get("conditions"), "Accepted")) == Some("True"));
    if accepted { facts::status("Accepted", Level::Ok) } else { facts::status("Pending", Level::Progress) }
}

/// The listeners of a Gateway, as the parts of it a tree shows.
pub fn listeners(gateway: &DynamicObject) -> Vec<Part> {
    items(&gateway.data, "/spec/listeners")
        .filter_map(|listener| {
            let name = listener["name"].as_str()?;
            let said = items(&gateway.data, "/status/listeners").find(|status| status["name"] == name);
            let mut cells = vec![("Name", CellValue::Text(format!("{name} \u{b7} {}", port_of(listener))))];
            if let Some(hostname) = listener["hostname"].as_str().filter(|h| !h.is_empty()) {
                cells.push(("Hostnames", CellValue::Text(hostname.to_string())));
            }
            if let Some(routes) = said.and_then(|said| said["attachedRoutes"].as_i64()) {
                cells.push(("Routes", CellValue::Number(routes)));
            }
            let status = match said {
                Some(said) => standing(said.get("conditions")),
                None => (Level::Progress, "Pending".to_string()),
            };
            Some(Part { name: name.to_string(), word: "Listener", cells, status: Some(status) })
        })
        .collect()
}

/// The protocol and port of a listener: `HTTPS 443`.
fn port_of(listener: &Value) -> String {
    let port = listener["port"].as_i64().map(|port| port.to_string()).unwrap_or_default();
    [listener["protocol"].as_str().unwrap_or_default(), port.as_str()].join(" ").trim().to_string()
}

fn addresses(gateway: &DynamicObject) -> String {
    let said = |pointer| -> Vec<&str> { items(&gateway.data, pointer).filter_map(|a| a["value"].as_str()).collect() };
    match said("/status/addresses") {
        assigned if assigned.is_empty() => said("/spec/addresses").join(", "),
        assigned => assigned.join(", "),
    }
}

fn hostnames(gateway: &DynamicObject) -> String {
    let mut found: Vec<&str> = items(&gateway.data, "/spec/listeners").filter_map(|l| l["hostname"].as_str()).collect();
    found.dedup();
    found.join(", ")
}

/// A parent reference in words: `web` or `web/https`.
fn parent_name(parent: &Value) -> String {
    let name = parent["name"].as_str().unwrap_or_default();
    match parent["sectionName"].as_str().filter(|section| !section.is_empty()) {
        Some(section) => format!("{name}/{section}"),
        None => name.to_string(),
    }
}

/// The columns of a Gateway API kind, between its name and its age.
pub(crate) fn columns(kind: &ResourceKind) -> Option<Vec<ColumnDef>> {
    use Size::*;
    if kind.group != GROUP {
        return None;
    }
    let (field, computed) = (ColumnDef::field, ColumnDef::computed);
    Some(match kind.kind.as_str() {
        "GatewayClass" => {
            vec![field("Controller", Large, &["spec", "controllerName"]), computed("Status", Medium, class_status)]
        }
        "Gateway" => vec![
            field("Class", Medium, &["spec", "gatewayClassName"]),
            computed("Addresses", Medium, |o| text_cell(addresses(o))),
            computed("Hostnames", Large, |o| text_cell(hostnames(o))),
            computed("Routes", Small, |o| {
                let attached = items(&o.data, "/status/listeners").filter_map(|l| l["attachedRoutes"].as_i64());
                match items(&o.data, "/status/listeners").next() {
                    Some(_) => CellValue::Number(attached.sum()),
                    None => CellValue::Empty,
                }
            })
            .numeric(),
            computed("Status", Medium, gateway_status),
        ],
        _ if is_route(kind) => vec![
            computed("Hostnames", Large, |o| text_cell(joined(o, "/spec/hostnames"))),
            computed("Parents", Medium, |o| {
                text_cell(items(&o.data, "/spec/parentRefs").map(parent_name).collect::<Vec<_>>().join(", "))
            }),
            computed("Status", Medium, route_status),
        ],
        "ReferenceGrant" => vec![
            computed("From", Large, |o| {
                let from = items(&o.data, "/spec/from").map(|from| {
                    format!(
                        "{} in {}",
                        from["kind"].as_str().unwrap_or_default(),
                        from["namespace"].as_str().unwrap_or_default()
                    )
                });
                text_cell(from.collect::<Vec<_>>().join(", "))
            }),
            computed("To", Large, |o| {
                let to =
                    items(&o.data, "/spec/to").map(|to| match to["name"].as_str().filter(|name| !name.is_empty()) {
                        Some(name) => format!("{}/{name}", to["kind"].as_str().unwrap_or_default()),
                        None => to["kind"].as_str().unwrap_or_default().to_string(),
                    });
                text_cell(to.collect::<Vec<_>>().join(", "))
            }),
        ],
        _ => return None,
    })
}

/// The conditions a Gateway, a listener or a route's parent reports, as
/// facts: the ones that are there, a conflict only when there is one.
fn condition_facts(facts: &mut Facts, conditions: Option<&Value>) {
    for kind in ["Accepted", "Programmed", "ResolvedRefs"] {
        if let Some(fact) = condition_fact(kind, condition_in(conditions, kind), Level::Ok, Level::Error) {
            facts.push(fact);
        }
    }
    if state(condition_in(conditions, "Conflicted")) == Some("True") {
        facts.status("Conflicted", Level::Error, facts::message(condition_in(conditions, "Conflicted")));
    }
}

/// What the side panel says about a Gateway API object.
pub(crate) fn facts(kind: &ResourceKind, object: &DynamicObject, into: &mut Vec<Group>) {
    if kind.group != GROUP {
        return;
    }
    let namespace = object.metadata.namespace.as_deref();
    match kind.kind.as_str() {
        "GatewayClass" => {
            let mut facts = Facts::new("Gateway class");
            facts.cell("State", class_status(object));
            facts.text("Controller", text(object, "/spec/controllerName"));
            facts.text("Description", text(object, "/spec/description"));
            let parameters = [text(object, "/spec/parametersRef/kind"), text(object, "/spec/parametersRef/name")];
            facts.text("Parameters", parameters.join("/").trim_matches('/'));
            facts.done(into);
        }
        "Gateway" => {
            let mut facts = Facts::new("Gateway");
            facts.cell("State", gateway_status(object));
            facts.link("Class", Link::new(GROUP, "GatewayClass", None, text(object, "/spec/gatewayClassName")));
            facts.text("Addresses", addresses(object));
            condition_facts(&mut facts, object.data.pointer("/status/conditions"));
            facts.done(into);
            for listener in items(&object.data, "/spec/listeners") {
                let name = listener["name"].as_str().unwrap_or_default();
                let said = items(&object.data, "/status/listeners").find(|status| status["name"] == name);
                let mut facts = Facts::new(format!("Listener {name}"));
                facts.text("Protocol", port_of(listener));
                facts.text("Hostname", listener["hostname"].as_str().unwrap_or_default());
                facts.text(
                    "Routes from",
                    match listener.pointer("/allowedRoutes/namespaces/from").and_then(Value::as_str) {
                        Some("All") => "All namespaces",
                        Some("Selector") => "Selected namespaces",
                        Some("Same") | None => "The Gateway's namespace",
                        Some(other) => other,
                    },
                );
                let attached = said.and_then(|said| said["attachedRoutes"].as_i64());
                facts.text("Attached routes", attached.map(|count| count.to_string()).unwrap_or_default());
                condition_facts(&mut facts, said.and_then(|said| said.get("conditions")));
                facts.text("TLS", listener.pointer("/tls/mode").and_then(Value::as_str).unwrap_or_default());
                for certificate in items(listener, "/tls/certificateRefs") {
                    if certificate["kind"].as_str().is_none_or(|kind| kind == "Secret") {
                        let place = certificate["namespace"].as_str().or(namespace);
                        let name = certificate["name"].as_str().unwrap_or_default();
                        facts.link("Certificate", Link::new("", "Secret", place, name));
                    }
                }
                facts.done(into);
            }
        }
        _ if is_route(kind) => {
            let mut facts = Facts::new("Route");
            facts.cell("State", route_status(object));
            facts.text("Hostnames", joined(object, "/spec/hostnames"));
            facts.done(into);
            for parent in items(&object.data, "/spec/parentRefs").filter(|parent| refers_to_gateway(parent)) {
                let mut facts = Facts::new(format!("Parent {}", parent_name(parent)));
                let name = parent["name"].as_str().unwrap_or_default();
                facts.link("Gateway", Link::new(GROUP, "Gateway", Some(namespace_of(object, parent)), name));
                facts.text("Listener", parent["sectionName"].as_str().unwrap_or("Every listener"));
                // What the Gateway's controller answered for this parent.
                let answered = items(&object.data, "/status/parents").find(|said| {
                    let of = &said["parentRef"];
                    of["name"] == parent["name"]
                        && namespace_of(object, of) == namespace_of(object, parent)
                        && of["sectionName"].as_str() == parent["sectionName"].as_str()
                });
                match answered {
                    Some(said) => condition_facts(&mut facts, said.get("conditions")),
                    None => {
                        facts.status("Accepted", Level::Warning, "No answer from the Gateway yet");
                    }
                }
                facts.done(into);
            }
            let mut backends = Facts::new("Backends");
            for backend in items(&object.data, "/spec/rules").flat_map(|rule| items(rule, "/backendRefs")) {
                let name = backend["name"].as_str().unwrap_or_default();
                let port = backend["port"].as_i64().map(|port| format!(":{port}")).unwrap_or_default();
                let weight = backend["weight"].as_i64().map(|weight| format!(", weight {weight}")).unwrap_or_default();
                match backend["kind"].as_str().filter(|kind| *kind != "Service") {
                    Some(other) => {
                        backends.text(other, format!("{name}{port}{weight}"));
                    }
                    None => {
                        let link = Link::new("", "Service", Some(namespace_of(object, backend)), name);
                        backends.link_as("Service", format!("{name}{port}{weight}"), link);
                    }
                }
            }
            backends.done(into);
        }
        "ReferenceGrant" => {
            let mut facts = Facts::new("Reference grant");
            for from in items(&object.data, "/spec/from") {
                let said = |key: &str| from[key].as_str().unwrap_or_default();
                facts.text("From", format!("{} in {}", said("kind"), said("namespace")));
            }
            for to in items(&object.data, "/spec/to") {
                let said = |key: &str| to[key].as_str().unwrap_or_default();
                facts.text("To", [said("kind"), said("name")].join(" ").trim());
            }
            facts.done(into);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;

    use super::*;
    use crate::facts::tests::{object, said};
    use crate::object::ObjKey;
    use crate::relation::{ChildIndex, in_part, parts, relations as all_relations};

    fn kind(kind: &str, namespaced: bool) -> ResourceKind {
        let mut kind = ResourceKind::new(GROUP, "v1", kind, &format!("{}s", kind.to_lowercase()), namespaced);
        kind.custom = true;
        kind
    }

    fn label(cell: CellValue) -> (String, Level) {
        match cell {
            CellValue::Status { label, level } => (label, level),
            other => panic!("{other:?}"),
        }
    }

    fn gateway() -> DynamicObject {
        let fine = json!([{"type": "Accepted", "status": "True"}, {"type": "Programmed", "status": "True"},
            {"type": "ResolvedRefs", "status": "True"}]);
        object(json!({
            "metadata": {"name": "edge", "namespace": "infra"},
            "spec": {"gatewayClassName": "envoy", "listeners": [
                {"name": "http", "port": 80, "protocol": "HTTP", "allowedRoutes": {"namespaces": {"from": "All"}}},
                {"name": "https", "port": 443, "protocol": "HTTPS", "hostname": "*.example.com",
                    "tls": {"mode": "Terminate", "certificateRefs": [{"name": "wildcard"}]}},
            ]},
            "status": {
                "addresses": [{"type": "IPAddress", "value": "203.0.113.7"}],
                "conditions": [{"type": "Accepted", "status": "True"}, {"type": "Programmed", "status": "True"}],
                "listeners": [
                    {"name": "http", "attachedRoutes": 1, "conditions": fine},
                    {"name": "https", "attachedRoutes": 2, "conditions": [
                        {"type": "Accepted", "status": "True"},
                        {"type": "ResolvedRefs", "status": "False", "reason": "InvalidCertificateRef", "message": "Secret infra/wildcard does not exist"},
                        {"type": "Programmed", "status": "False", "reason": "Invalid"}]},
                ],
            },
        }))
    }

    fn route(namespace: &str, name: &str, parents: Value, status: Value) -> DynamicObject {
        object(json!({
            "metadata": {"name": name, "namespace": namespace},
            "spec": {"hostnames": ["shop.example.com"], "parentRefs": parents,
                "rules": [{"backendRefs": [{"name": "web", "port": 80, "weight": 90}, {"name": "canary", "port": 80, "weight": 10}]}]},
            "status": {"parents": status},
        }))
    }

    #[test]
    fn a_gateway_has_listeners_and_routes_attach_to_them() {
        let gateway = gateway();
        let found = parts(&kind("Gateway", true), &gateway);
        let seen: Vec<(String, String)> =
            found.iter().map(|part| (part.cells[0].1.text(), part.status.clone().unwrap().1)).collect();
        assert_eq!(
            seen,
            [
                ("http \u{b7} HTTP 80".to_string(), "Programmed".to_string()),
                ("https \u{b7} HTTPS 443".to_string(), "InvalidCertificateRef".to_string()),
            ]
        );
        assert_eq!(found[1].status.as_ref().unwrap().0, Level::Error);
        assert_eq!(found[1].cells[1], ("Hostnames", CellValue::Text("*.example.com".into())));
        assert_eq!(found[1].cells[2], ("Routes", CellValue::Number(2)));
        assert!(parts(&kind("HTTPRoute", true), &gateway).is_empty());

        // A route in another namespace names the Gateway with its namespace;
        // without a section it attaches to every listener.
        let every = route("shop", "site", json!([{"name": "edge", "namespace": "infra"}]), json!([]));
        let one =
            route("shop", "secure", json!([{"name": "edge", "namespace": "infra", "sectionName": "https"}]), json!([]));
        let by_port = route("infra", "plain", json!([{"name": "edge", "port": 80}]), json!([]));
        let elsewhere = route("shop", "lost", json!([{"name": "edge"}]), json!([]));
        let mesh = route("infra", "mesh", json!([{"name": "edge", "kind": "Service", "group": ""}]), json!([]));
        let of = kind("Gateway", true);
        let attached =
            |route: &DynamicObject| (in_part(&of, &gateway, "http", route), in_part(&of, &gateway, "https", route));
        assert_eq!(attached(&every), (true, true));
        assert_eq!(attached(&one), (false, true));
        assert_eq!(attached(&by_port), (true, false));
        assert_eq!(attached(&elsewhere), (false, false), "a name without a namespace is in the route's own");
        assert_eq!(attached(&mesh), (false, false), "a parent that is not a Gateway");

        // The Gateway finds its routes in every namespace.
        let relations = all_relations(&of);
        assert_eq!(relations.iter().map(|r| r.kind).collect::<Vec<_>>(), ROUTES);
        assert!(relations.iter().all(|r| !r.reach.is_own()));
        let held = [Arc::new(every), Arc::new(one), Arc::new(by_port), Arc::new(elsewhere), Arc::new(mesh)];
        let index = ChildIndex::build(&relations[0], true, true, held.iter());
        let children: Vec<String> = index.children(&relations[0], &gateway).iter().map(ObjKey::to_string).collect();
        assert_eq!(children, ["infra/plain", "shop/secure", "shop/site"]);
        assert!(relations[0].reach.namespaces(&relations[0], &gateway).is_none(), "any namespace");

        // And a class finds its Gateways.
        let classes = all_relations(&kind("GatewayClass", false));
        let class = object(json!({"metadata": {"name": "envoy"}}));
        let held = [Arc::new(gateway)];
        let index = ChildIndex::build(&classes[0], false, true, held.iter());
        assert_eq!(index.children(&classes[0], &class), [ObjKey::new(Some("infra"), "edge")]);
    }

    #[test]
    fn states_say_the_first_thing_that_is_wrong() {
        assert_eq!(label(gateway_status(&gateway())), ("Programmed".to_string(), Level::Ok));
        let with = |conditions: Value| object(json!({"metadata": {"name": "g"}, "status": {"conditions": conditions}}));
        let cases = [
            (
                json!([{"type": "Accepted", "status": "False", "reason": "InvalidParameters"}]),
                "InvalidParameters",
                Level::Error,
            ),
            (
                json!([{"type": "Accepted", "status": "True"}, {"type": "Programmed", "status": "False", "reason": "AddressNotAssigned"}]),
                "AddressNotAssigned",
                Level::Progress,
            ),
            (
                json!([{"type": "Accepted", "status": "True"}, {"type": "Programmed", "status": "False", "reason": "NoResources"}]),
                "NoResources",
                Level::Warning,
            ),
            (json!([{"type": "Ready", "status": "True"}]), "Ready", Level::Ok),
            (json!([{"type": "Accepted", "status": "True"}]), "Accepted", Level::Ok),
            (json!([]), "Pending", Level::Progress),
        ];
        for (conditions, word, level) in cases {
            assert_eq!(label(gateway_status(&with(conditions))), (word.to_string(), level));
        }
        assert_eq!(
            label(class_status(&with(json!([{"type": "Accepted", "status": "True"}])))),
            ("Accepted".to_string(), Level::Ok)
        );

        let parent = json!([{"name": "edge", "namespace": "infra"}]);
        let answer = |conditions: Value| json!([{"parentRef": {"name": "edge", "namespace": "infra"}, "conditions": conditions}]);
        let fine = json!([{"type": "Accepted", "status": "True"}, {"type": "ResolvedRefs", "status": "True"}]);
        let lost = json!([{"type": "Accepted", "status": "True"},
            {"type": "ResolvedRefs", "status": "False", "reason": "BackendNotFound", "message": "Service shop/canary not found"}]);
        let refused = json!([{"type": "Accepted", "status": "False", "reason": "NotAllowedByListeners"}]);
        let status = |status: Value| label(route_status(&route("shop", "site", parent.clone(), status)));
        assert_eq!(status(answer(fine.clone())), ("Accepted".to_string(), Level::Ok));
        assert_eq!(status(answer(lost.clone())), ("BackendNotFound".to_string(), Level::Error));
        assert_eq!(status(answer(refused)), ("NotAllowedByListeners".to_string(), Level::Error));
        assert_eq!(status(json!([])), ("Not attached".to_string(), Level::Warning));
        assert_eq!(label(route_status(&route("shop", "site", json!([]), json!([])))).0, "No parent");

        // The panel of a route: each parent with its answer, and the backends.
        let mut groups = Vec::new();
        facts(&kind("HTTPRoute", true), &route("shop", "site", parent, answer(lost)), &mut groups);
        assert_eq!(
            said(&groups),
            [
                "# Route",
                "State: BackendNotFound [Error]",
                "Hostnames: shop.example.com",
                "# Parent edge",
                "Gateway: edge -> Gateway/infra/edge",
                "Listener: Every listener",
                "Accepted: Accepted [Ok]",
                "ResolvedRefs: BackendNotFound: Service shop/canary not found [Error]",
                "# Backends",
                "Service: web:80, weight 90 -> Service/shop/web",
                "Service: canary:80, weight 10 -> Service/shop/canary",
            ]
        );
    }

    #[test]
    fn the_lists_and_the_panel_of_a_gateway() {
        let view = crate::view::ListView::for_kind(&kind("Gateway", true), &[]);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Class", "Addresses", "Hostnames", "Routes", "Status", "Age"]);
        let cells = view.cells(&gateway());
        assert_eq!(cells[3].text(), "203.0.113.7");
        assert_eq!(cells[4].text(), "*.example.com");
        assert_eq!(cells[5], CellValue::Number(3));
        // A route keeps the roll-up of the pods behind its Services.
        let view = crate::view::ListView::for_kind(&kind("HTTPRoute", true), &[]);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Hostnames", "Parents", "Status", "Pods", "Age"]);
        let secure =
            route("shop", "secure", json!([{"name": "edge", "namespace": "infra", "sectionName": "https"}]), json!([]));
        assert_eq!(view.cells(&secure)[3].text(), "edge/https");

        let mut groups = Vec::new();
        facts(&kind("Gateway", true), &gateway(), &mut groups);
        let said = said(&groups);
        assert_eq!(
            said[..6],
            [
                "# Gateway",
                "State: Programmed [Ok]",
                "Class: envoy -> GatewayClass/envoy",
                "Addresses: 203.0.113.7",
                "Accepted: Accepted [Ok]",
                "Programmed: Programmed [Ok]"
            ]
        );
        assert!(said.contains(&"# Listener https".to_string()));
        assert!(said.contains(&"Protocol: HTTPS 443".to_string()));
        assert!(said.contains(&"Routes from: All namespaces".to_string()));
        assert!(said.contains(&"Attached routes: 2".to_string()));
        assert!(said.contains(
            &"ResolvedRefs: InvalidCertificateRef: Secret infra/wildcard does not exist [Error]".to_string()
        ));
        assert!(said.contains(&"Certificate: wildcard -> Secret/infra/wildcard".to_string()));
        assert!(columns(&kind("BackendTLSPolicy", true)).is_none(), "other kinds keep their printer columns");
    }
}
