//! cert-manager: Certificates, the requests, orders and challenges that
//! issue them, and the issuers, read from their custom resources.
//!
//! A Certificate opens into its CertificateRequests, those into their
//! ACME Orders and those into their Challenges, all by owner reference;
//! it also names the Secret it writes and the issuer it asks. An issuer
//! opens into the Certificates that name it.

use kube::api::DynamicObject;
use serde_json::{Value, json};

use crate::discovery::ResourceKind;
use crate::facts::{self, Facts, Group, Link, condition, joined, message, reason, state, text, text_cell};
use crate::relation::{Names, Relation, Via, name, owners, uid};
use crate::view::{CellValue, ColumnDef, Level, Size};

pub const GROUP: &str = "cert-manager.io";
pub const ACME: &str = "acme.cert-manager.io";

/// How long past its renewal time a certificate may be before that is
/// worth a warning: cert-manager renews at that moment, give or take.
const RENEWAL_GRACE: i64 = 3600;
/// A certificate without a renewal time warns this long before it expires.
const EXPIRING_SOON: i64 = 7 * 86_400;

fn is_ours(kind: &ResourceKind) -> bool {
    kind.group == GROUP || kind.group == ACME
}

/// The kind of issuer a reference names; `Issuer` unless it says otherwise.
fn issuer_kind(object: &DynamicObject) -> &str {
    match text(object, "/spec/issuerRef/kind") {
        "" => "Issuer",
        kind => kind,
    }
}

/// The name of the issuer, when the reference is to one of `kind`.
fn issuer_ref(object: &DynamicObject, kind: &str) -> Vec<String> {
    if issuer_kind(object) != kind {
        return Vec::new();
    }
    crate::relation::text(object, "/spec/issuerRef/name")
}

fn issuer_link(object: &DynamicObject) -> Link {
    let kind = issuer_kind(object);
    let namespace = object.metadata.namespace.as_deref().filter(|_| kind == "Issuer");
    Link::new(GROUP, kind, namespace, text(object, "/spec/issuerRef/name"))
}

fn secret_name(certificate: &DynamicObject) -> Vec<String> {
    crate::relation::text(certificate, "/spec/secretName")
}

/// The children objects of a cert-manager kind have.
pub(crate) fn relations(kind: &ResourceKind) -> Option<Vec<Relation>> {
    if !is_ours(kind) {
        return None;
    }
    let owned = |group, kind| Relation::new(group, kind, Via::Keys { parent: uid, child: owners }).meta();
    let named = |group, kind, parent: fn(&DynamicObject) -> Vec<String>| {
        Relation::new(group, kind, Via::Keys { parent, child: name }).naming(Names::Name)
    };
    let issuers = || {
        [
            named(GROUP, "Issuer", |o| issuer_ref(o, "Issuer")),
            named(GROUP, "ClusterIssuer", |o| issuer_ref(o, "ClusterIssuer")),
        ]
    };
    Some(match (kind.group.as_str(), kind.kind.as_str()) {
        (GROUP, "Certificate") => {
            let mut relations = vec![owned(GROUP, "CertificateRequest"), named("", "Secret", secret_name)];
            relations.extend(issuers());
            relations
        }
        (GROUP, "CertificateRequest") => {
            let mut relations = vec![owned(ACME, "Order")];
            relations.extend(issuers());
            relations
        }
        (ACME, "Order") => vec![owned(ACME, "Challenge")],
        (GROUP, "Issuer") => vec![
            Relation::new(GROUP, "Certificate", Via::Keys { parent: name, child: |o| issuer_ref(o, "Issuer") }).meta(),
        ],
        (GROUP, "ClusterIssuer") => vec![
            Relation::new(GROUP, "Certificate", Via::Keys { parent: name, child: |o| issuer_ref(o, "ClusterIssuer") })
                .meta(),
        ],
        _ => Vec::new(),
    })
}

/// How a Certificate stands: Ready, Issuing while a new one is asked
/// for, or the reason it is not ready.
pub fn certificate_status(certificate: &DynamicObject) -> CellValue {
    let ready = condition(certificate, "Ready");
    match state(ready) {
        _ if facts::holds(certificate, "Issuing") => facts::status("Issuing", Level::Progress),
        Some("True") => facts::status("Ready", Level::Ok),
        Some("False") => facts::status(or(reason(ready), "Not ready"), Level::Error),
        Some(_) => facts::status("Unknown", Level::Unknown),
        None => facts::status("Pending", Level::Progress),
    }
}

fn or<'a>(word: &'a str, otherwise: &'a str) -> &'a str {
    if word.is_empty() { otherwise } else { word }
}

/// How a CertificateRequest stands: Denied, Issued, Failed, or how far
/// it has come.
fn request_status(request: &DynamicObject) -> CellValue {
    let ready = condition(request, "Ready");
    if facts::holds(request, "Denied") {
        return facts::status("Denied", Level::Error);
    }
    if facts::holds(request, "InvalidRequest") {
        return facts::status("Invalid", Level::Error);
    }
    match (state(ready), reason(ready)) {
        (Some("True"), _) => facts::status("Issued", Level::Ok),
        (Some("False"), "Failed" | "Denied") => facts::status("Failed", Level::Error),
        (Some(_), _) => facts::status(or(reason(ready), "Pending"), Level::Progress),
        (None, _) if facts::holds(request, "Approved") => facts::status("Approved", Level::Progress),
        (None, _) => facts::status("Pending", Level::Progress),
    }
}

/// The state of an ACME Order or Challenge, in ACME's words.
fn acme_status(object: &DynamicObject) -> CellValue {
    match text(object, "/status/state") {
        "valid" => facts::status("Valid", Level::Ok),
        "ready" => facts::status("Ready", Level::Progress),
        state @ ("pending" | "processing") => facts::status(capital(state), Level::Progress),
        state @ ("invalid" | "expired" | "errored") => facts::status(capital(state), Level::Error),
        "" => facts::status("Pending", Level::Progress),
        other => facts::status(capital(other), Level::Unknown),
    }
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// How an issuer stands: Ready, or why not.
fn issuer_status(issuer: &DynamicObject) -> CellValue {
    let ready = condition(issuer, "Ready");
    match state(ready) {
        Some("True") => facts::status("Ready", Level::Ok),
        Some("False") => facts::status(or(reason(ready), "Not ready"), Level::Error),
        Some(_) => facts::status("Unknown", Level::Unknown),
        None => facts::status("Pending", Level::Progress),
    }
}

/// What an issuer is: the one key of its spec that says how it issues.
fn issuer_type(issuer: &DynamicObject) -> &'static str {
    let has = |key: &str| issuer.data.pointer(&format!("/spec/{key}")).is_some();
    [("acme", "ACME"), ("ca", "CA"), ("selfSigned", "Self-signed"), ("vault", "Vault"), ("venafi", "Venafi")]
        .into_iter()
        .find(|(key, _)| has(key))
        .map_or("", |(_, word)| word)
}

/// How near the end of a certificate is. Expired is an error. Past its
/// renewal time and not renewed, or with less than a week left when it
/// says no renewal time, is a warning. Anything else is fine.
pub fn expiry(not_after: i64, renewal: Option<i64>, now: i64) -> (Level, String) {
    let away = facts::distance(not_after, now);
    if not_after <= now {
        return (Level::Error, format!("Expired {away}"));
    }
    match renewal {
        Some(renewal) if now > renewal + RENEWAL_GRACE => (Level::Warning, format!("{away}, renewal overdue")),
        None if not_after - now < EXPIRING_SOON => (Level::Warning, away),
        _ => (Level::Ok, away),
    }
}

fn expires(certificate: &DynamicObject, now: i64) -> CellValue {
    match facts::time(certificate, "/status/notAfter") {
        Some(not_after) => {
            let (level, word) = expiry(not_after, facts::time(certificate, "/status/renewalTime"), now);
            facts::status(word, level)
        }
        None => CellValue::Empty,
    }
}

fn names(certificate: &DynamicObject) -> String {
    match joined(certificate, "/spec/dnsNames") {
        names if names.is_empty() => text(certificate, "/spec/commonName").to_string(),
        names => names,
    }
}

/// The columns of a cert-manager kind, between its name and its age.
pub(crate) fn columns(kind: &ResourceKind) -> Option<Vec<ColumnDef>> {
    use Size::*;
    if !is_ours(kind) {
        return None;
    }
    let (field, computed) = (ColumnDef::field, ColumnDef::computed);
    let issuer = || field("Issuer", Medium, &["spec", "issuerRef", "name"]);
    Some(match (kind.group.as_str(), kind.kind.as_str()) {
        (GROUP, "Certificate") => vec![
            computed("Status", Medium, certificate_status),
            // The clock is read when the row is made: a certificate's end
            // is days away, and the row is made again when it is renewed.
            computed("Expires", Medium, |o| expires(o, crate::object::now())),
            computed("DNS names", Large, |o| text_cell(names(o))),
            issuer(),
            field("Secret", Medium, &["spec", "secretName"]),
        ],
        (GROUP, "CertificateRequest") => vec![computed("Status", Medium, request_status), issuer()],
        (ACME, "Order") => vec![
            computed("Status", Medium, acme_status),
            computed("DNS names", Large, |o| text_cell(joined(o, "/spec/dnsNames"))),
            issuer(),
        ],
        (ACME, "Challenge") => vec![
            computed("Status", Medium, acme_status),
            field("DNS names", Large, &["spec", "dnsName"]),
            field("Type", Small, &["spec", "type"]),
            issuer(),
        ],
        (GROUP, "Issuer" | "ClusterIssuer") => {
            vec![computed("Status", Medium, issuer_status), computed("Type", Medium, |o| text_cell(issuer_type(o)))]
        }
        _ => Vec::new(),
    })
}

/// What the side panel says about a cert-manager object.
pub(crate) fn facts(kind: &ResourceKind, object: &DynamicObject, now: i64, into: &mut Vec<Group>) {
    if !is_ours(kind) {
        return;
    }
    let ready = condition(object, "Ready");
    match (kind.group.as_str(), kind.kind.as_str()) {
        (GROUP, "Certificate") => {
            let mut facts = Facts::new("Certificate");
            facts.cell("State", certificate_status(object));
            if state(ready) != Some("True") {
                facts.text("Message", message(ready));
            }
            facts.text("Issuing", message(condition(object, "Issuing")));
            facts.cell("Expires", expires(object, now));
            facts.time("Not after", facts::time(object, "/status/notAfter"), now);
            facts.time("Renewal", facts::time(object, "/status/renewalTime"), now);
            facts.time("Not before", facts::time(object, "/status/notBefore"), now);
            facts.text("DNS names", joined(object, "/spec/dnsNames"));
            facts.text("Common name", text(object, "/spec/commonName"));
            facts.text("IP addresses", joined(object, "/spec/ipAddresses"));
            facts.text("Duration", text(object, "/spec/duration"));
            facts.text("Renew before", text(object, "/spec/renewBefore"));
            let revision = facts::number(object, "/status/revision").map(|r| r.to_string()).unwrap_or_default();
            facts.text("Revision", revision);
            facts.link("Issuer", issuer_link(object));
            facts.link(
                "Secret",
                Link::new("", "Secret", object.metadata.namespace.as_deref(), text(object, "/spec/secretName")),
            );
            facts.done(into);
        }
        (GROUP, "CertificateRequest") => {
            let mut facts = Facts::new("Request");
            facts.cell("State", request_status(object));
            facts.text("Message", message(ready));
            facts.text("Asked by", text(object, "/spec/username"));
            facts.text("Duration", text(object, "/spec/duration"));
            facts.link("Issuer", issuer_link(object));
            facts.done(into);
        }
        (ACME, "Order" | "Challenge") => {
            let mut facts = Facts::new(if kind.kind == "Order" { "Order" } else { "Challenge" });
            facts.cell("State", acme_status(object));
            facts.text("Reason", text(object, "/status/reason"));
            facts.text(
                "DNS names",
                match joined(object, "/spec/dnsNames") {
                    names if names.is_empty() => text(object, "/spec/dnsName").to_string(),
                    names => names,
                },
            );
            facts.text("Type", text(object, "/spec/type"));
            for (label, pointer) in [("Presented", "/status/presented"), ("Processing", "/status/processing")] {
                if let Some(flag) = object.data.pointer(pointer).and_then(Value::as_bool) {
                    facts.text(label, if flag { "yes" } else { "no" });
                }
            }
            facts.text("URL", text(object, "/spec/url"));
            facts.link("Issuer", issuer_link(object));
            facts.done(into);
        }
        (GROUP, "Issuer" | "ClusterIssuer") => {
            let mut facts = Facts::new("Issuer");
            facts.cell("State", issuer_status(object));
            facts.text("Message", message(ready));
            facts.text("Type", issuer_type(object));
            facts.text("Server", text(object, "/spec/acme/server"));
            facts.text("Email", text(object, "/spec/acme/email"));
            facts.text("Account", text(object, "/status/acme/uri"));
            facts.text("CA secret", text(object, "/spec/ca/secretName"));
            facts.done(into);
        }
        _ => {}
    }
}

/// Whether objects of `kind` can be renewed.
pub fn renews(kind: &ResourceKind) -> bool {
    kind.is(GROUP, "Certificate")
}

/// Mark a Certificate for renewal, as `cmctl renew` does: set its
/// `Issuing` condition to true with the reason `ManuallyTriggered`.
/// cert-manager then issues it again. `status` is the certificate's
/// status, `generation` its `metadata.generation`, `now` the time as the
/// API writes it. A condition that is already true keeps its time.
pub fn mark_for_renewal(status: &mut Value, generation: Option<i64>, now: &str) {
    if !status.is_object() {
        *status = json!({});
    }
    if !status["conditions"].is_array() {
        status["conditions"] = json!([]);
    }
    let conditions = status["conditions"].as_array_mut().expect("an array");
    let since = match conditions.iter().find(|c| c["type"] == "Issuing") {
        Some(issuing) if issuing["status"] == "True" => issuing["lastTransitionTime"].clone(),
        _ => json!(now),
    };
    conditions.retain(|c| c["type"] != "Issuing");
    let mut issuing = json!({
        "type": "Issuing",
        "status": "True",
        "reason": "ManuallyTriggered",
        "message": "Certificate re-issuance manually triggered",
        "lastTransitionTime": since,
    });
    if let Some(generation) = generation {
        issuing["observedGeneration"] = json!(generation);
    }
    conditions.push(issuing);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::facts::tests::{object, said};
    use crate::object::{ObjKey, parse_time};
    use crate::relation::{ChildIndex, relations as all_relations};

    fn kind(group: &str, kind: &str, namespaced: bool) -> ResourceKind {
        let mut kind = ResourceKind::new(group, "v1", kind, &format!("{}s", kind.to_lowercase()), namespaced);
        kind.custom = true;
        kind
    }

    fn label(cell: CellValue) -> (String, Level) {
        match cell {
            CellValue::Status { label, level } => (label, level),
            other => panic!("{other:?}"),
        }
    }

    fn certificate() -> DynamicObject {
        object(json!({
            "metadata": {"name": "site", "namespace": "shop", "uid": "c-1", "generation": 3},
            "spec": {"secretName": "site-tls", "dnsNames": ["shop.example.com", "www.shop.example.com"],
                "issuerRef": {"name": "letsencrypt", "kind": "ClusterIssuer", "group": "cert-manager.io"}},
            "status": {"notBefore": "2026-11-20T10:00:00Z", "notAfter": "2027-02-18T10:00:00Z",
                "renewalTime": "2027-01-19T10:00:00Z", "revision": 4,
                "conditions": [{"type": "Ready", "status": "True", "reason": "Ready"}]},
        }))
    }

    #[test]
    fn a_certificate_says_when_it_ends_and_whether_that_is_near() {
        let at = |text| parse_time(text).unwrap();
        let (end, renewal) = (at("2027-02-18T10:00:00Z"), Some(at("2027-01-19T10:00:00Z")));
        assert_eq!(expiry(end, renewal, at("2026-12-20T10:00:00Z")), (Level::Ok, "in 60d".to_string()));
        // Past the renewal time and still the old certificate.
        assert_eq!(
            expiry(end, renewal, at("2027-02-08T10:00:00Z")),
            (Level::Warning, "in 10d, renewal overdue".to_string())
        );
        assert_eq!(expiry(end, renewal, at("2027-02-20T10:00:00Z")), (Level::Error, "Expired 2d ago".to_string()));
        // Without a renewal time, the last week warns.
        assert_eq!(expiry(end, None, at("2027-02-14T10:00:00Z")), (Level::Warning, "in 4d".to_string()));
        assert_eq!(expiry(end, None, at("2027-01-14T10:00:00Z")).0, Level::Ok);
        // A certificate that lives a day is not near its end all day long.
        let short = at("2026-12-21T10:00:00Z");
        assert_eq!(expiry(short, Some(short - 8 * 3600), at("2026-12-20T10:00:00Z")).0, Level::Ok);
    }

    #[test]
    fn states_come_from_conditions_and_acme_words() {
        assert_eq!(label(certificate_status(&certificate())), ("Ready".to_string(), Level::Ok));
        let mut issuing = certificate();
        issuing.data["status"]["conditions"] = json!([
            {"type": "Ready", "status": "False", "reason": "DoesNotExist", "message": "Issuing certificate as Secret does not exist"},
            {"type": "Issuing", "status": "True", "reason": "DoesNotExist"}]);
        assert_eq!(label(certificate_status(&issuing)), ("Issuing".to_string(), Level::Progress));
        issuing.data["status"]["conditions"][1]["status"] = json!("False");
        assert_eq!(label(certificate_status(&issuing)), ("DoesNotExist".to_string(), Level::Error));

        let request =
            |conditions: Value| object(json!({"metadata": {"name": "r"}, "status": {"conditions": conditions}}));
        let approved = json!({"type": "Approved", "status": "True"});
        let cases = [
            (json!([approved, {"type": "Ready", "status": "True", "reason": "Issued"}]), "Issued", Level::Ok),
            (json!([approved, {"type": "Ready", "status": "False", "reason": "Pending"}]), "Pending", Level::Progress),
            (json!([approved, {"type": "Ready", "status": "False", "reason": "Failed"}]), "Failed", Level::Error),
            (json!([{"type": "Denied", "status": "True"}]), "Denied", Level::Error),
            (json!([approved]), "Approved", Level::Progress),
            (json!([]), "Pending", Level::Progress),
        ];
        for (conditions, word, level) in cases {
            assert_eq!(label(request_status(&request(conditions))), (word.to_string(), level));
        }
        let order = |state: &str| object(json!({"metadata": {"name": "o"}, "status": {"state": state}}));
        assert_eq!(label(acme_status(&order("valid"))), ("Valid".to_string(), Level::Ok));
        assert_eq!(label(acme_status(&order("pending"))), ("Pending".to_string(), Level::Progress));
        assert_eq!(label(acme_status(&order("invalid"))), ("Invalid".to_string(), Level::Error));
        assert_eq!(label(acme_status(&order(""))), ("Pending".to_string(), Level::Progress));
        let issuer = object(json!({"metadata": {"name": "i"}, "spec": {"acme": {"server": "https://acme.test"}}}));
        assert_eq!(issuer_type(&issuer), "ACME");
    }

    #[test]
    fn a_certificate_leads_to_its_requests_secret_and_issuer() {
        let of = all_relations(&kind(GROUP, "Certificate", true));
        let kinds: Vec<&str> = of.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, ["CertificateRequest", "Secret", "Issuer", "ClusterIssuer"]);
        let certificate = certificate();
        assert_eq!(of[1].named(&certificate, true).unwrap(), [ObjKey::new(Some("shop"), "site-tls")]);
        assert!(of[2].named(&certificate, true).unwrap().is_empty(), "it asks a ClusterIssuer");
        assert_eq!(of[3].named(&certificate, false).unwrap(), [ObjKey::new(None, "letsencrypt")]);

        // Requests, orders and challenges hang together by owner.
        let owned = |name: &str, owner: &str| {
            Arc::new(object(json!({"metadata": {"name": name, "namespace": "shop", "uid": format!("u-{name}"),
                "ownerReferences": [{"apiVersion": "cert-manager.io/v1", "kind": "x", "name": "x", "uid": owner}]}})))
        };
        let requests = [owned("site-1", "c-1"), owned("other-1", "c-2")];
        let index = ChildIndex::build(&of[0], true, true, requests.iter());
        assert_eq!(index.children(&of[0], &certificate), [ObjKey::new(Some("shop"), "site-1")]);
        let orders = all_relations(&kind(GROUP, "CertificateRequest", true));
        assert_eq!((orders[0].group, orders[0].kind), (ACME, "Order"));
        assert_eq!(all_relations(&kind(ACME, "Order", true))[0].kind, "Challenge");

        // An issuer finds the certificates that name it, by kind.
        let of_cluster = all_relations(&kind(GROUP, "ClusterIssuer", false));
        let issuer = object(json!({"metadata": {"name": "letsencrypt"}}));
        let held = [Arc::new(certificate)];
        let index = ChildIndex::build(&of_cluster[0], false, true, held.iter());
        assert_eq!(index.children(&of_cluster[0], &issuer).len(), 1);
        let of_issuer = all_relations(&kind(GROUP, "Issuer", true));
        let namespaced = object(json!({"metadata": {"name": "letsencrypt", "namespace": "shop"}}));
        let index = ChildIndex::build(&of_issuer[0], true, true, held.iter());
        assert!(index.children(&of_issuer[0], &namespaced).is_empty(), "an Issuer is not a ClusterIssuer");
    }

    #[test]
    fn the_list_and_the_panel_show_expiry_issuer_and_secret() {
        let view = crate::view::ListView::for_kind(&kind(GROUP, "Certificate", true), &[]);
        let titles: Vec<&str> = view.columns.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(titles, ["Name", "Namespace", "Status", "Expires", "DNS names", "Issuer", "Secret", "Age"]);
        let cells = view.cells(&certificate());
        assert_eq!(cells[4].text(), "shop.example.com, www.shop.example.com");
        assert_eq!((cells[5].text(), cells[6].text()), ("letsencrypt".to_string(), "site-tls".to_string()));

        let now = parse_time("2026-12-20T10:00:00Z").unwrap();
        let mut groups = Vec::new();
        facts(&kind(GROUP, "Certificate", true), &certificate(), now, &mut groups);
        assert_eq!(
            said(&groups),
            [
                "# Certificate",
                "State: Ready [Ok]",
                "Expires: in 60d [Ok]",
                "Not after: 2027-02-18 10:00 UTC, in 60d",
                "Renewal: 2027-01-19 10:00 UTC, in 30d",
                "Not before: 2026-11-20 10:00 UTC, 30d ago",
                "DNS names: shop.example.com, www.shop.example.com",
                "Revision: 4",
                "Issuer: letsencrypt -> ClusterIssuer/letsencrypt",
                "Secret: site-tls -> Secret/shop/site-tls",
            ]
        );
    }

    #[test]
    fn a_renewal_sets_the_issuing_condition_as_cmctl_does() {
        let mut status = certificate().data["status"].clone();
        mark_for_renewal(&mut status, Some(3), "2026-12-20T10:00:00Z");
        let conditions = status["conditions"].as_array().unwrap();
        assert_eq!(conditions.len(), 2, "Ready stays");
        assert_eq!(
            conditions[1],
            json!({"type": "Issuing", "status": "True", "reason": "ManuallyTriggered",
                "message": "Certificate re-issuance manually triggered",
                "lastTransitionTime": "2026-12-20T10:00:00Z", "observedGeneration": 3})
        );
        // Asked again, the condition is there once and keeps its time.
        mark_for_renewal(&mut status, Some(3), "2026-12-21T00:00:00Z");
        let conditions = status["conditions"].as_array().unwrap();
        assert_eq!(conditions.len(), 2);
        assert_eq!(conditions[1]["lastTransitionTime"], "2026-12-20T10:00:00Z");
        // A certificate without a status gets one.
        let mut none = Value::Null;
        mark_for_renewal(&mut none, None, "2026-12-20T10:00:00Z");
        assert_eq!(none["conditions"][0]["type"], "Issuing");
        assert!(renews(&kind(GROUP, "Certificate", true)) && !renews(&kind(GROUP, "Issuer", true)));
    }
}
