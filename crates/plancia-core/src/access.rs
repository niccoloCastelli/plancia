//! Access checks: what a service account, a user or a group may do in a
//! cluster, and whether it may do one thing.
//!
//! There are two answers, from two sources:
//!
//! - **What can it do** is worked out here from the RBAC objects of the
//!   cluster ([`Rbac`], read with [`ClusterSession::rbac`]): the bindings
//!   that name the subject or one of its groups, the roles they give, and
//!   so every rule with the binding and the role that grant it
//!   ([`resolve`], then [`outline`] for a view). It needs only read access
//!   to `rbac.authorization.k8s.io`, and it knows RBAC alone: a cluster
//!   with a webhook or another authorizer may allow more.
//! - **Can it do this** is asked of the API server
//!   ([`ClusterSession::can`]) with a SubjectAccessReview, or a
//!   SelfSubjectAccessReview for the identity of the kubeconfig. That is
//!   the authoritative answer: every authorizer of the cluster takes part.
//!
//! The reviews are `create` requests that store nothing: the server
//! answers the question and forgets it. They are the one kind of request
//! with that verb a read-only cluster still sends, and they say so where
//! they are sent ([`Gate::allow_review`](crate::Gate::allow_review)).
//! Nothing here changes a cluster.

use k8s_openapi::api::authentication::v1::SelfSubjectReview;
use k8s_openapi::api::authorization::v1::{
    NonResourceAttributes, ResourceAttributes, SelfSubjectAccessReview, SelfSubjectAccessReviewSpec,
    SelfSubjectRulesReview, SelfSubjectRulesReviewSpec, SubjectAccessReview, SubjectAccessReviewSpec,
    SubjectAccessReviewStatus,
};
use k8s_openapi::api::core::v1::ServiceAccount;
use k8s_openapi::api::rbac::v1::{ClusterRole, ClusterRoleBinding, PolicyRule, Role, RoleBinding};
use kube::api::{Api, ListParams, PostParams};

use crate::session::{ClusterSession, SessionError, bounded, classify};

/// The API group of the RBAC kinds.
pub const RBAC: &str = "rbac.authorization.k8s.io";
/// The group every authenticated identity is in.
pub const AUTHENTICATED: &str = "system:authenticated";
/// The group every service account is in.
pub const SERVICE_ACCOUNTS: &str = "system:serviceaccounts";

/// Who is asked about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Subject {
    ServiceAccount { namespace: String, name: String },
    User(String),
    Group(String),
}

impl Subject {
    /// The subject as the authorizer sees it: its user name and the
    /// groups it is in without being named in them. A service account is
    /// in `system:serviceaccounts`, in the group of its namespace and in
    /// `system:authenticated`; a user in `system:authenticated`. A group
    /// stands for itself alone.
    pub fn who(&self) -> Who {
        match self {
            Subject::ServiceAccount { namespace, name } => Who {
                user: format!("system:serviceaccount:{namespace}:{name}"),
                groups: vec![
                    SERVICE_ACCOUNTS.to_string(),
                    format!("{SERVICE_ACCOUNTS}:{namespace}"),
                    AUTHENTICATED.to_string(),
                ],
            },
            Subject::User(name) => Who { user: name.clone(), groups: vec![AUTHENTICATED.to_string()] },
            Subject::Group(name) => Who { user: String::new(), groups: vec![name.clone()] },
        }
    }

    /// `Service account shop/web`, `User jane`, `Group developers`.
    pub fn label(&self) -> String {
        match self {
            Subject::ServiceAccount { namespace, name } => format!("Service account {namespace}/{name}"),
            Subject::User(name) => format!("User {name}"),
            Subject::Group(name) => format!("Group {name}"),
        }
    }
}

/// An identity as the authorizer sees it: a user name and groups.
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct Who {
    /// Empty for a group asked about on its own.
    pub user: String,
    pub groups: Vec<String>,
}

/// One rule of a role, or of what a rules review reports.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rule {
    pub groups: Vec<String>,
    pub resources: Vec<String>,
    /// Empty for every object.
    pub names: Vec<String>,
    pub verbs: Vec<String>,
    /// Paths outside the resources, such as `/healthz`.
    pub urls: Vec<String>,
}

impl Rule {
    fn of(rule: &PolicyRule) -> Self {
        let list = |values: &Option<Vec<String>>| values.clone().unwrap_or_default();
        Self {
            groups: list(&rule.api_groups),
            resources: list(&rule.resources),
            names: list(&rule.resource_names),
            verbs: rule.verbs.clone(),
            urls: list(&rule.non_resource_urls),
        }
    }

    /// Whether the rule allows `query`, as the RBAC authorizer of
    /// Kubernetes reads a rule: `*` stands for every verb, group or
    /// resource, `*/scale` for that subresource of every resource, a
    /// subresource is otherwise named whole (`pods/exec`), a rule with
    /// names allows only requests that name one of them, and a path
    /// ending in `*` allows every path that starts so.
    pub fn allows(&self, query: &Query) -> bool {
        let any = |values: &[String], wanted: &str| values.iter().any(|value| value == "*" || value == wanted);
        if !any(&self.verbs, &query.verb) {
            return false;
        }
        if !query.path.is_empty() {
            return self.urls.iter().any(|url| {
                url == "*"
                    || *url == query.path
                    || url.strip_suffix('*').is_some_and(|head| query.path.starts_with(head))
            });
        }
        let whole = query.whole_resource();
        let resource = self.resources.iter().any(|rule| {
            rule == "*"
                || *rule == whole
                || (!query.subresource.is_empty()
                    && rule.strip_prefix("*/").is_some_and(|sub| sub == query.subresource))
        });
        any(&self.groups, &query.group) && resource && (self.names.is_empty() || self.names.contains(&query.name))
    }
}

/// One thing asked about: a verb on a resource, or on a path.
#[derive(Debug, Clone, PartialEq, Eq, Default, Hash)]
pub struct Query {
    pub verb: String,
    /// The API group; empty for the core group.
    pub group: String,
    /// The plural name, `pods`.
    pub resource: String,
    /// `exec`, `scale`, `status`; empty for the resource itself.
    pub subresource: String,
    /// Empty for every namespace, or for a kind that has none.
    pub namespace: String,
    /// Empty for any object.
    pub name: String,
    /// A path outside the resources (`/healthz`); the fields of a
    /// resource are then unused.
    pub path: String,
}

/// What was typed into the resource field of a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// A path: it started with a slash.
    Path(String),
    /// `resource[.group][/subresource]`, as kubectl writes it. The group
    /// is `None` when none was written: the cluster's kinds say it then.
    Resource { resource: String, group: Option<String>, subresource: String },
}

impl Asked {
    /// Read `pods`, `pods/exec`, `deployments.apps`,
    /// `deployments.apps/scale` or `/healthz`. `None` for nothing.
    pub fn parse(text: &str) -> Option<Asked> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        if text.starts_with('/') {
            return Some(Asked::Path(text.to_string()));
        }
        let (head, subresource) = text.split_once('/').unwrap_or((text, ""));
        let (resource, group) = match head.split_once('.') {
            Some((resource, group)) => (resource, Some(group.to_string())),
            None => (head, None),
        };
        Some(Asked::Resource { resource: resource.to_lowercase(), group, subresource: subresource.to_string() })
    }
}

impl Query {
    /// `pods`, or `pods/exec` with its subresource.
    pub fn whole_resource(&self) -> String {
        match self.subresource.is_empty() {
            true => self.resource.clone(),
            false => format!("{}/{}", self.resource, self.subresource),
        }
    }

    /// The question in words: `get pods in shop`, `create
    /// deployments.apps/scale "web" in shop`, `get /healthz`, `list
    /// nodes in the whole cluster`.
    pub fn sentence(&self) -> String {
        if !self.path.is_empty() {
            return format!("{} {}", self.verb, self.path);
        }
        let mut what = self.resource.clone();
        if !self.group.is_empty() {
            what = format!("{what}.{}", self.group);
        }
        if !self.subresource.is_empty() {
            what = format!("{what}/{}", self.subresource);
        }
        let named = if self.name.is_empty() { String::new() } else { format!(" \"{}\"", self.name) };
        let place = match self.namespace.is_empty() {
            true => "in the whole cluster".to_string(),
            false => format!("in {}", self.namespace),
        };
        format!("{} {what}{named} {place}", self.verb)
    }
}

/// A ClusterRole (no namespace) or a Role, with what is kept of it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleDef {
    pub namespace: Option<String>,
    pub name: String,
    /// For an aggregated ClusterRole these are the rules the controller
    /// wrote into it from the roles it gathers.
    pub rules: Vec<Rule>,
}

/// A subject as a binding names it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubjectRef {
    /// `ServiceAccount`, `User` or `Group`.
    pub kind: String,
    /// Of a service account; a RoleBinding may leave it out and mean its own.
    pub namespace: Option<String>,
    pub name: String,
}

/// A ClusterRoleBinding (no namespace) or a RoleBinding.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BindingDef {
    pub namespace: Option<String>,
    pub name: String,
    /// `ClusterRole` or `Role`.
    pub role_kind: String,
    pub role_name: String,
    pub subjects: Vec<SubjectRef>,
}

/// One of the four lists the RBAC of a cluster is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    ClusterRoles,
    Roles,
    ClusterRoleBindings,
    RoleBindings,
}

impl Part {
    pub fn label(self) -> &'static str {
        match self {
            Part::ClusterRoles => "cluster roles",
            Part::Roles => "roles",
            Part::ClusterRoleBindings => "cluster role bindings",
            Part::RoleBindings => "role bindings",
        }
    }
}

/// The RBAC objects of a cluster, as far as they could be read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rbac {
    pub roles: Vec<RoleDef>,
    pub bindings: Vec<BindingDef>,
    /// The lists that could not be read, each with the reason. What is
    /// worked out from the rest is then incomplete.
    pub unread: Vec<(Part, String)>,
}

impl Rbac {
    fn is_unread(&self, part: Part) -> bool {
        self.unread.iter().any(|(unread, _)| *unread == part)
    }

    /// Whether nothing at all could be read.
    pub fn is_blind(&self) -> bool {
        self.unread.len() == 4
    }
}

/// Where a grant holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    /// Everywhere: every namespace and what has none.
    Cluster,
    Namespace(String),
}

impl Scope {
    pub fn label(&self) -> String {
        match self {
            Scope::Cluster => "Cluster-wide".to_string(),
            Scope::Namespace(namespace) => format!("Namespace {namespace}"),
        }
    }
}

/// A role or a binding, by name.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ObjRef {
    /// `ClusterRole`, `Role`, `ClusterRoleBinding` or `RoleBinding`.
    pub kind: &'static str,
    pub namespace: Option<String>,
    pub name: String,
}

impl ObjRef {
    /// `ClusterRole view`, `Role shop/reader`.
    pub fn label(&self) -> String {
        match &self.namespace {
            Some(namespace) => format!("{} {namespace}/{}", self.kind, self.name),
            None => format!("{} {}", self.kind, self.name),
        }
    }
}

/// How a binding names the subject.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Through {
    /// By itself.
    Direct,
    /// By a group it is in.
    Group(String),
}

/// A rule the subject is granted, where, and by what.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub scope: Scope,
    pub rule: Rule,
    /// `None` for a rule the API server reported without saying where it
    /// comes from (a rules review).
    pub role: Option<ObjRef>,
    pub binding: Option<ObjRef>,
    pub through: Through,
}

/// Why the role of a binding gave no rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// The role does not exist: the binding grants nothing.
    Dangling,
    /// The list the role is in could not be read: what it grants is unknown.
    Unread,
}

/// A binding that names the subject and whose role is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub scope: Scope,
    pub role: ObjRef,
    pub binding: ObjRef,
    pub through: Through,
    pub why: Why,
}

/// What RBAC grants a subject.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Resolved {
    pub grants: Vec<Grant>,
    pub missing: Vec<Missing>,
}

impl Resolved {
    /// The grants that allow `query`: those that hold everywhere and, for
    /// a request in a namespace, those of that namespace. A path is only
    /// ever allowed cluster-wide.
    pub fn allowing(&self, query: &Query) -> Vec<&Grant> {
        self.grants
            .iter()
            .filter(|grant| match &grant.scope {
                Scope::Cluster => true,
                Scope::Namespace(namespace) => query.path.is_empty() && *namespace == query.namespace,
            })
            .filter(|grant| grant.rule.allows(query))
            .collect()
    }
}

/// How a binding names `who`, if it does.
fn named(binding: &BindingDef, who: &Who) -> Option<Through> {
    binding.subjects.iter().find_map(|subject| match subject.kind.as_str() {
        "User" => (!who.user.is_empty() && subject.name == who.user).then_some(Through::Direct),
        "Group" => who.groups.contains(&subject.name).then(|| {
            // A group asked about on its own is the subject itself.
            if who.user.is_empty() { Through::Direct } else { Through::Group(subject.name.clone()) }
        }),
        "ServiceAccount" => {
            // A RoleBinding may leave the namespace out and mean its own.
            let namespace =
                subject.namespace.as_deref().filter(|ns| !ns.is_empty()).or(binding.namespace.as_deref())?;
            (who.user == format!("system:serviceaccount:{namespace}:{}", subject.name)).then_some(Through::Direct)
        }
        _ => None,
    })
}

/// Work out what RBAC grants `who`: every rule of every role a binding
/// gives it, by itself or through a group. A ClusterRoleBinding grants
/// its ClusterRole everywhere; a RoleBinding grants its Role, or a
/// ClusterRole, in its own namespace only. A binding whose role is not
/// there is reported in `missing` instead.
pub fn resolve(rbac: &Rbac, who: &Who) -> Resolved {
    let mut resolved = Resolved::default();
    for binding in &rbac.bindings {
        let Some(through) = named(binding, who) else { continue };
        let scope = match &binding.namespace {
            Some(namespace) => Scope::Namespace(namespace.clone()),
            None => Scope::Cluster,
        };
        let cluster_role = binding.role_kind == "ClusterRole";
        // A Role is looked for in the namespace of its binding; a
        // ClusterRoleBinding can only name a ClusterRole.
        let role_namespace = if cluster_role { None } else { binding.namespace.clone() };
        let role_ref = ObjRef {
            kind: if cluster_role { "ClusterRole" } else { "Role" },
            namespace: role_namespace.clone(),
            name: binding.role_name.clone(),
        };
        let binding_ref = ObjRef {
            kind: if binding.namespace.is_some() { "RoleBinding" } else { "ClusterRoleBinding" },
            namespace: binding.namespace.clone(),
            name: binding.name.clone(),
        };
        let found = (cluster_role || binding.namespace.is_some())
            .then(|| rbac.roles.iter().find(|role| role.namespace == role_namespace && role.name == binding.role_name))
            .flatten();
        let Some(role) = found else {
            let part = if cluster_role { Part::ClusterRoles } else { Part::Roles };
            let why = if rbac.is_unread(part) { Why::Unread } else { Why::Dangling };
            resolved.missing.push(Missing { scope, role: role_ref, binding: binding_ref, through, why });
            continue;
        };
        for rule in &role.rules {
            let mut rule = rule.clone();
            // Paths are granted by a ClusterRoleBinding only.
            if scope != Scope::Cluster {
                rule.urls.clear();
                if rule.resources.is_empty() {
                    continue;
                }
            }
            resolved.grants.push(Grant {
                scope: scope.clone(),
                rule,
                role: Some(role_ref.clone()),
                binding: Some(binding_ref.clone()),
                through: through.clone(),
            });
        }
    }
    resolved
}

/// What a line of the outline is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum What {
    /// A resource of a group, both as the rule writes them: `*` for all.
    Resource { resource: String, group: String },
    /// A path outside the resources.
    Url(String),
}

impl What {
    /// As kubectl writes it: `pods`, `pods/exec`, `deployments.apps`,
    /// `*.apps` for everything in a group, `*.*` for everything.
    pub fn label(&self) -> String {
        match self {
            What::Url(url) => url.clone(),
            What::Resource { resource, group } if group.is_empty() => resource.clone(),
            What::Resource { resource, group } => format!("{resource}.{group}"),
        }
    }

    fn covers(&self, group: &str, resource: &str) -> bool {
        let What::Resource { resource: mine, group: my_group } = self else { return false };
        let sub = resource.split_once('/').map(|(_, sub)| sub);
        (my_group == "*" || my_group == group)
            && (mine == "*"
                || mine == resource
                || sub.is_some_and(|sub| mine.strip_prefix("*/").is_some_and(|mine| mine == sub)))
    }
}

/// How much a grant should worry whoever reads the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Warning,
    Danger,
}

/// Why a line of the outline is marked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Risk {
    pub level: Level,
    /// A few words: `Full access`, `Reads secrets`.
    pub word: &'static str,
}

/// One role that grants a line of the outline, with the verbs it gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub verbs: Vec<String>,
    pub role: Option<ObjRef>,
    pub binding: Option<ObjRef>,
    pub through: Through,
}

impl Source {
    /// `ClusterRole view through ClusterRoleBinding viewers (group
    /// system:authenticated)`, or `Reported by the API server`.
    pub fn label(&self) -> String {
        let (Some(role), Some(binding)) = (&self.role, &self.binding) else {
            return "Reported by the API server".to_string();
        };
        let group = match &self.through {
            Through::Direct => String::new(),
            Through::Group(group) => format!(" (group {group})"),
        };
        format!("{} through {}{group}", role.label(), binding.label())
    }
}

/// One resource (or path) of a scope: every verb the subject has on it
/// and every role that gives some of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub what: What,
    /// The only objects it holds for; empty for all of them.
    pub names: Vec<String>,
    /// Every verb, in the usual order; `*` alone when all are granted.
    pub verbs: Vec<String>,
    pub sources: Vec<Source>,
    pub risk: Option<Risk>,
}

/// What a subject may do in one scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeGroup {
    pub scope: Scope,
    pub entries: Vec<Entry>,
    /// The bindings of this scope whose role is not known.
    pub missing: Vec<Missing>,
}

impl ScopeGroup {
    /// The worst mark among its lines.
    pub fn risk(&self) -> Option<Level> {
        self.entries.iter().filter_map(|entry| entry.risk.map(|risk| risk.level)).max()
    }
}

const VERB_ORDER: [&str; 8] = ["get", "list", "watch", "create", "update", "patch", "delete", "deletecollection"];

/// Verbs without repeats in the usual order: reading, writing, removing,
/// then the others by name. `*` swallows the rest.
fn tidy_verbs(mut verbs: Vec<String>) -> Vec<String> {
    if verbs.iter().any(|verb| verb == "*") {
        return vec!["*".to_string()];
    }
    let rank = |verb: &str| VERB_ORDER.iter().position(|known| *known == verb).unwrap_or(VERB_ORDER.len());
    verbs.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.cmp(b)));
    verbs.dedup();
    verbs
}

/// Whether `entry` gives one of `verbs` on `resource` of `group`.
fn gives(entry: &Entry, verbs: &[&str], group: &str, resources: &[&str]) -> bool {
    entry.verbs.iter().any(|verb| verb == "*" || verbs.contains(&verb.as_str()))
        && resources.iter().any(|resource| entry.what.covers(group, resource))
}

/// The mark of a line: what it lets the subject do that should not go
/// unnoticed. The strongest reason wins.
fn risk_of(entry: &Entry) -> Option<Risk> {
    let all_verbs = entry.verbs.iter().any(|verb| verb == "*");
    let admin = entry.sources.iter().any(|source| {
        source.role.as_ref().is_some_and(|role| role.kind == "ClusterRole" && role.name == "cluster-admin")
    });
    let danger = |word| Some(Risk { level: Level::Danger, word });
    let warning = |word| Some(Risk { level: Level::Warning, word });
    if let What::Url(url) = &entry.what {
        return if url == "*" && all_verbs && admin { danger("cluster-admin") } else { None };
    }
    let everything = entry.what == What::Resource { resource: "*".into(), group: "*".into() };
    // A grant held to a few named objects is not marked, whatever it is on.
    if !entry.names.is_empty() {
        return None;
    }
    if everything && all_verbs {
        return danger(if admin { "cluster-admin" } else { "Full access" });
    }
    if gives(entry, &["escalate", "bind"], RBAC, &["roles", "clusterroles"]) {
        return danger("Can escalate");
    }
    if gives(entry, &["impersonate"], "", &["users", "groups", "serviceaccounts"])
        || gives(entry, &["impersonate"], "authentication.k8s.io", &["userextras", "uids"])
    {
        return danger("Can impersonate");
    }
    if gives(entry, &["get", "list", "watch"], "", &["secrets"]) {
        return warning("Reads secrets");
    }
    if gives(entry, &["create", "get"], "", &["pods/exec", "pods/attach"]) {
        return warning("Pod exec");
    }
    if all_verbs && matches!(&entry.what, What::Resource { resource, .. } if resource == "*") {
        return warning("Wildcard");
    }
    None
}

/// Arrange what was resolved for a view: cluster-wide first, then each
/// namespace by name; in each, one line per resource (and per set of
/// names a grant is held to) with every verb and every role that grants
/// it, then the paths. A rule on several groups and resources gives one
/// line for each pair.
pub fn outline(resolved: &Resolved) -> Vec<ScopeGroup> {
    let mut scopes: Vec<Scope> = resolved.grants.iter().map(|grant| grant.scope.clone()).collect();
    scopes.extend(resolved.missing.iter().map(|missing| missing.scope.clone()));
    scopes.sort();
    scopes.dedup();
    scopes
        .into_iter()
        .map(|scope| {
            let mut entries: Vec<Entry> = Vec::new();
            for grant in resolved.grants.iter().filter(|grant| grant.scope == scope) {
                let rule = &grant.rule;
                let mut whats: Vec<(What, Vec<String>)> = Vec::new();
                for group in &rule.groups {
                    for resource in &rule.resources {
                        let what = What::Resource { resource: resource.clone(), group: group.clone() };
                        whats.push((what, rule.names.clone()));
                    }
                }
                whats.extend(rule.urls.iter().map(|url| (What::Url(url.clone()), Vec::new())));
                for (what, names) in whats {
                    let source = Source {
                        verbs: tidy_verbs(rule.verbs.clone()),
                        role: grant.role.clone(),
                        binding: grant.binding.clone(),
                        through: grant.through.clone(),
                    };
                    match entries.iter_mut().find(|entry| entry.what == what && entry.names == names) {
                        Some(entry) => {
                            let same = |held: &&mut Source| {
                                held.role == source.role
                                    && held.binding == source.binding
                                    && held.through == source.through
                            };
                            // Two rules of one role on the same resource are one source.
                            match entry.sources.iter_mut().find(same) {
                                Some(held) => {
                                    held.verbs = tidy_verbs([held.verbs.clone(), source.verbs].concat());
                                }
                                None => entry.sources.push(source),
                            }
                        }
                        None => {
                            entries.push(Entry { what, names, verbs: Vec::new(), sources: vec![source], risk: None })
                        }
                    }
                }
            }
            for entry in &mut entries {
                entry.verbs = tidy_verbs(entry.sources.iter().flat_map(|source| source.verbs.clone()).collect());
                entry.risk = risk_of(entry);
            }
            entries.sort_by(|a, b| a.what.cmp(&b.what).then_with(|| a.names.cmp(&b.names)));
            let missing = resolved.missing.iter().filter(|missing| missing.scope == scope).cloned().collect();
            ScopeGroup { scope, entries, missing }
        })
        .collect()
}

/// What the API server answered to one question.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Verdict {
    pub allowed: bool,
    /// An authorizer said no outright, rather than none saying yes.
    pub denied: bool,
    /// The reason the server gives, when it gives one.
    pub reason: String,
    /// Something went wrong while the authorizers were asked; the answer
    /// may then be wrong.
    pub error: String,
}

impl Verdict {
    fn of(status: Option<SubjectAccessReviewStatus>) -> Self {
        let status = status.unwrap_or_default();
        Self {
            allowed: status.allowed,
            denied: status.denied.unwrap_or(false),
            reason: status.reason.unwrap_or_default(),
            error: status.evaluation_error.unwrap_or_default(),
        }
    }
}

/// What a rules review reports for the identity of the kubeconfig in one
/// namespace.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct OwnRules {
    pub rules: Vec<Rule>,
    /// The server says the list is not complete: an authorizer that
    /// cannot list its rules takes part.
    pub incomplete: bool,
    pub error: String,
}

impl OwnRules {
    /// The rules as grants of `namespace`, with no role or binding: the
    /// server does not say where they come from.
    pub fn grants(&self, namespace: &str) -> Vec<Grant> {
        self.rules
            .iter()
            .map(|rule| Grant {
                scope: Scope::Namespace(namespace.to_string()),
                rule: rule.clone(),
                role: None,
                binding: None,
                through: Through::Direct,
            })
            .collect()
    }
}

fn attributes(query: &Query) -> (Option<ResourceAttributes>, Option<NonResourceAttributes>) {
    let some = |value: &str| (!value.is_empty()).then(|| value.to_string());
    if !query.path.is_empty() {
        return (None, Some(NonResourceAttributes { path: some(&query.path), verb: some(&query.verb) }));
    }
    let resource = ResourceAttributes {
        verb: some(&query.verb),
        group: some(&query.group),
        resource: some(&query.resource),
        subresource: some(&query.subresource),
        namespace: some(&query.namespace),
        name: some(&query.name),
        ..Default::default()
    };
    (Some(resource), None)
}

impl ClusterSession {
    async fn list_all<K>(&self, what: &str) -> Result<Vec<K>, SessionError>
    where
        K: kube::Resource<DynamicType = ()> + Clone + std::fmt::Debug + serde::de::DeserializeOwned,
    {
        let api: Api<K> = Api::all(self.client.clone());
        let action = format!("list {what}");
        let list = bounded(&self.server, self.options.request_timeout, api.list(&ListParams::default()))
            .await?
            .map_err(|err| classify(err, &self.server, &action))?;
        Ok(list.items)
    }

    /// Read the RBAC objects of the cluster: the four lists side by
    /// side. A list that cannot be read (no permission, as often for
    /// someone who is not an administrator) is named in
    /// [`Rbac::unread`] with the reason, and the rest is still returned.
    pub async fn rbac(&self) -> Rbac {
        let (cluster_roles, roles, cluster_bindings, bindings) = tokio::join!(
            self.list_all::<ClusterRole>(Part::ClusterRoles.label()),
            self.list_all::<Role>(Part::Roles.label()),
            self.list_all::<ClusterRoleBinding>(Part::ClusterRoleBindings.label()),
            self.list_all::<RoleBinding>(Part::RoleBindings.label()),
        );
        let mut rbac = Rbac::default();
        let rules = |rules: Option<Vec<PolicyRule>>| rules.unwrap_or_default().iter().map(Rule::of).collect();
        let subjects = |subjects: Option<Vec<k8s_openapi::api::rbac::v1::Subject>>| {
            subjects
                .unwrap_or_default()
                .into_iter()
                .map(|subject| SubjectRef { kind: subject.kind, namespace: subject.namespace, name: subject.name })
                .collect()
        };
        match cluster_roles {
            Ok(items) => rbac.roles.extend(items.into_iter().map(|role| RoleDef {
                namespace: None,
                name: role.metadata.name.unwrap_or_default(),
                rules: rules(role.rules),
            })),
            Err(err) => rbac.unread.push((Part::ClusterRoles, err.to_string())),
        }
        match roles {
            Ok(items) => rbac.roles.extend(items.into_iter().map(|role| RoleDef {
                namespace: role.metadata.namespace,
                name: role.metadata.name.unwrap_or_default(),
                rules: rules(role.rules),
            })),
            Err(err) => rbac.unread.push((Part::Roles, err.to_string())),
        }
        match cluster_bindings {
            Ok(items) => rbac.bindings.extend(items.into_iter().map(|binding| BindingDef {
                namespace: None,
                name: binding.metadata.name.unwrap_or_default(),
                role_kind: binding.role_ref.kind,
                role_name: binding.role_ref.name,
                subjects: subjects(binding.subjects),
            })),
            Err(err) => rbac.unread.push((Part::ClusterRoleBindings, err.to_string())),
        }
        match bindings {
            Ok(items) => rbac.bindings.extend(items.into_iter().map(|binding| BindingDef {
                namespace: binding.metadata.namespace,
                name: binding.metadata.name.unwrap_or_default(),
                role_kind: binding.role_ref.kind,
                role_name: binding.role_ref.name,
                subjects: subjects(binding.subjects),
            })),
            Err(err) => rbac.unread.push((Part::RoleBindings, err.to_string())),
        }
        rbac
    }

    /// The service accounts of the cluster as `(namespace, name)`, sorted.
    pub async fn service_accounts(&self) -> Result<Vec<(String, String)>, SessionError> {
        let items = self.list_all::<ServiceAccount>("service accounts").await?;
        let mut accounts: Vec<(String, String)> = items
            .into_iter()
            .map(|account| (account.metadata.namespace.unwrap_or_default(), account.metadata.name.unwrap_or_default()))
            .collect();
        accounts.sort();
        Ok(accounts)
    }

    /// Who the credentials of the kubeconfig are to the cluster: the user
    /// name and the groups, from a SelfSubjectReview (Kubernetes 1.28 and
    /// later). A query that stores nothing: see [`Gate::allow_review`].
    ///
    /// [`Gate::allow_review`]: crate::Gate::allow_review
    pub async fn whoami(&self) -> Result<Who, SessionError> {
        let action = "ask the cluster who you are";
        self.gate.allow_review(action)?;
        let api: Api<SelfSubjectReview> = Api::all(self.client.clone());
        let review = SelfSubjectReview::default();
        let answer = bounded(&self.server, self.options.request_timeout, api.create(&PostParams::default(), &review))
            .await?
            .map_err(|err| classify(err, &self.server, action))?;
        let info = answer.status.and_then(|status| status.user_info).unwrap_or_default();
        Ok(Who { user: info.username.unwrap_or_default(), groups: info.groups.unwrap_or_default() })
    }

    /// Ask the API server whether `who` may do `query`: a
    /// SubjectAccessReview, or for `None`, the identity of the kubeconfig,
    /// a SelfSubjectAccessReview. Every authorizer of the cluster takes
    /// part in the answer. A query that stores nothing: see
    /// [`Gate::allow_review`].
    ///
    /// [`Gate::allow_review`]: crate::Gate::allow_review
    pub async fn can(&self, who: Option<&Who>, query: &Query) -> Result<Verdict, SessionError> {
        let action = format!("check whether {} is allowed", query.sentence());
        self.gate.allow_review(&action)?;
        let (resource_attributes, non_resource_attributes) = attributes(query);
        let params = PostParams::default();
        let limit = self.options.request_timeout;
        let status = match who {
            Some(who) => {
                let api: Api<SubjectAccessReview> = Api::all(self.client.clone());
                let review = SubjectAccessReview {
                    spec: SubjectAccessReviewSpec {
                        user: (!who.user.is_empty()).then(|| who.user.clone()),
                        groups: (!who.groups.is_empty()).then(|| who.groups.clone()),
                        resource_attributes,
                        non_resource_attributes,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                bounded(&self.server, limit, api.create(&params, &review)).await?.map(|answer| answer.status)
            }
            None => {
                let api: Api<SelfSubjectAccessReview> = Api::all(self.client.clone());
                let review = SelfSubjectAccessReview {
                    spec: SelfSubjectAccessReviewSpec { resource_attributes, non_resource_attributes },
                    ..Default::default()
                };
                bounded(&self.server, limit, api.create(&params, &review)).await?.map(|answer| answer.status)
            }
        };
        Ok(Verdict::of(status.map_err(|err| classify(err, &self.server, &action))?))
    }

    /// The rules the identity of the kubeconfig has in `namespace`, as
    /// the API server reports them (a SelfSubjectRulesReview): what holds
    /// there, cluster-wide grants included, without the roles they come
    /// from. A query that stores nothing: see [`Gate::allow_review`].
    ///
    /// [`Gate::allow_review`]: crate::Gate::allow_review
    pub async fn own_rules(&self, namespace: &str) -> Result<OwnRules, SessionError> {
        let action = format!("ask the cluster for your rules in {namespace}");
        self.gate.allow_review(&action)?;
        let api: Api<SelfSubjectRulesReview> = Api::all(self.client.clone());
        let review = SelfSubjectRulesReview {
            spec: SelfSubjectRulesReviewSpec { namespace: Some(namespace.to_string()) },
            ..Default::default()
        };
        let answer = bounded(&self.server, self.options.request_timeout, api.create(&PostParams::default(), &review))
            .await?
            .map_err(|err| classify(err, &self.server, &action))?;
        let status = answer.status.unwrap_or_default();
        let list = |values: Option<Vec<String>>| values.unwrap_or_default();
        let mut rules: Vec<Rule> = status
            .resource_rules
            .into_iter()
            .map(|rule| Rule {
                groups: list(rule.api_groups),
                resources: list(rule.resources),
                names: list(rule.resource_names),
                verbs: rule.verbs,
                urls: Vec::new(),
            })
            .collect();
        rules.extend(status.non_resource_rules.into_iter().map(|rule| Rule {
            verbs: rule.verbs,
            urls: list(rule.non_resource_urls),
            ..Rule::default()
        }));
        Ok(OwnRules { rules, incomplete: status.incomplete, error: status.evaluation_error.unwrap_or_default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn rule(groups: &[&str], resources: &[&str], verbs: &[&str]) -> Rule {
        Rule { groups: words(groups), resources: words(resources), verbs: words(verbs), ..Rule::default() }
    }

    fn role(namespace: Option<&str>, name: &str, rules: Vec<Rule>) -> RoleDef {
        RoleDef { namespace: namespace.map(str::to_string), name: name.to_string(), rules }
    }

    /// A binding of `name` to `role` ("ClusterRole/view", "Role/reader")
    /// for subjects written "ServiceAccount/shop/web", "User/jane",
    /// "Group/devs".
    fn binding(namespace: Option<&str>, name: &str, role: &str, subjects: &[&str]) -> BindingDef {
        let (role_kind, role_name) = role.split_once('/').unwrap();
        BindingDef {
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
            role_kind: role_kind.to_string(),
            role_name: role_name.to_string(),
            subjects: subjects
                .iter()
                .map(|subject| {
                    let parts: Vec<&str> = subject.split('/').collect();
                    match parts.as_slice() {
                        [kind, namespace, name] => SubjectRef {
                            kind: kind.to_string(),
                            namespace: (!namespace.is_empty()).then(|| namespace.to_string()),
                            name: name.to_string(),
                        },
                        [kind, name] => SubjectRef { kind: kind.to_string(), namespace: None, name: name.to_string() },
                        _ => panic!("{subject}"),
                    }
                })
                .collect(),
        }
    }

    fn web() -> Who {
        Subject::ServiceAccount { namespace: "shop".into(), name: "web".into() }.who()
    }

    fn ask(verb: &str, resource: &str, namespace: &str) -> Query {
        let Some(Asked::Resource { resource, group, subresource }) = Asked::parse(resource) else { panic!() };
        Query {
            verb: verb.to_string(),
            group: group.unwrap_or_default(),
            resource,
            subresource,
            namespace: namespace.to_string(),
            ..Query::default()
        }
    }

    fn entry<'a>(groups: &'a [ScopeGroup], scope: &Scope, label: &str) -> &'a Entry {
        let group = groups.iter().find(|group| group.scope == *scope).unwrap_or_else(|| panic!("no {scope:?}"));
        group.entries.iter().find(|entry| entry.what.label() == label).unwrap_or_else(|| panic!("no {label}"))
    }

    #[test]
    fn a_service_account_is_in_its_implicit_groups_and_a_user_in_authenticated() {
        let who = web();
        assert_eq!(who.user, "system:serviceaccount:shop:web");
        assert_eq!(who.groups, ["system:serviceaccounts", "system:serviceaccounts:shop", "system:authenticated"]);
        assert_eq!(Subject::User("jane".into()).who().groups, ["system:authenticated"]);
        let group = Subject::Group("devs".into()).who();
        assert_eq!((group.user.as_str(), group.groups), ("", vec!["devs".to_string()]));
        assert_eq!(
            Subject::ServiceAccount { namespace: "shop".into(), name: "web".into() }.label(),
            "Service account shop/web"
        );
    }

    #[test]
    fn wildcards_stand_for_every_verb_resource_and_group() {
        let all = rule(&["*"], &["*"], &["*"]);
        assert!(all.allows(&ask("delete", "deployments.apps", "shop")));
        assert!(all.allows(&ask("create", "pods/exec", "shop")));
        // A wildcard in one place only.
        let any_verb = rule(&[""], &["configmaps"], &["*"]);
        assert!(any_verb.allows(&ask("patch", "configmaps", "shop")));
        assert!(!any_verb.allows(&ask("patch", "secrets", "shop")));
        let any_resource = rule(&["apps"], &["*"], &["get"]);
        assert!(any_resource.allows(&ask("get", "statefulsets.apps", "")));
        assert!(!any_resource.allows(&ask("get", "pods", "")), "the core group is not apps");
        assert!(!any_resource.allows(&ask("list", "statefulsets.apps", "")));
        let any_group = rule(&["*"], &["events"], &["list"]);
        assert!(any_group.allows(&ask("list", "events", "")));
        assert!(any_group.allows(&ask("list", "events.events.k8s.io", "")));
    }

    #[test]
    fn a_subresource_is_named_whole_or_for_every_resource() {
        let pods = rule(&[""], &["pods"], &["get", "create"]);
        assert!(pods.allows(&ask("get", "pods", "shop")));
        assert!(!pods.allows(&ask("create", "pods/exec", "shop")), "pods alone does not give pods/exec");
        let exec = rule(&[""], &["pods/exec"], &["create"]);
        assert!(exec.allows(&ask("create", "pods/exec", "shop")));
        assert!(!exec.allows(&ask("create", "pods", "shop")));
        let every_scale = rule(&["apps"], &["*/scale"], &["update"]);
        assert!(every_scale.allows(&ask("update", "deployments.apps/scale", "shop")));
        assert!(!every_scale.allows(&ask("update", "deployments.apps", "shop")));
        assert!(!every_scale.allows(&ask("update", "deployments.apps/status", "shop")));
    }

    #[test]
    fn a_rule_with_names_allows_only_requests_that_name_one_of_them() {
        let named = Rule { names: words(&["app-config"]), ..rule(&[""], &["configmaps"], &["get", "update"]) };
        let get = |name: &str| Query { name: name.to_string(), ..ask("get", "configmaps", "shop") };
        assert!(named.allows(&get("app-config")));
        assert!(!named.allows(&get("other")));
        // A list names no object, so the rule does not allow it.
        assert!(!named.allows(&ask("list", "configmaps", "shop")));
        assert!(!named.allows(&get("")));
    }

    #[test]
    fn paths_match_whole_or_by_a_prefix_that_ends_in_a_star() {
        let health = Rule { urls: words(&["/healthz", "/metrics/*"]), verbs: words(&["get"]), ..Rule::default() };
        let get = |path: &str| Query { verb: "get".into(), path: path.into(), ..Query::default() };
        assert!(health.allows(&get("/healthz")));
        assert!(!health.allows(&get("/healthz/etcd")));
        assert!(health.allows(&get("/metrics/cadvisor")));
        assert!(!health.allows(&get("/api")));
        assert!(!health.allows(&Query { verb: "post".into(), ..get("/healthz") }));
        // A rule on resources says nothing about paths.
        assert!(!rule(&["*"], &["*"], &["*"]).allows(&get("/healthz")));
        assert_eq!(Asked::parse(" /healthz "), Some(Asked::Path("/healthz".into())));
    }

    #[test]
    fn a_role_binding_to_a_cluster_role_grants_it_in_its_namespace_only() {
        let rbac = Rbac {
            roles: vec![role(None, "view", vec![rule(&[""], &["pods", "services"], &["get", "list", "watch"])])],
            bindings: vec![binding(Some("shop"), "web-view", "ClusterRole/view", &["ServiceAccount/shop/web"])],
            unread: Vec::new(),
        };
        let resolved = resolve(&rbac, &web());
        assert_eq!(resolved.grants.len(), 1);
        let grant = &resolved.grants[0];
        assert_eq!(grant.scope, Scope::Namespace("shop".into()));
        assert_eq!(grant.role.as_ref().unwrap().label(), "ClusterRole view");
        assert_eq!(grant.binding.as_ref().unwrap().label(), "RoleBinding shop/web-view");
        assert_eq!(grant.through, Through::Direct);
        assert_eq!(resolved.allowing(&ask("list", "pods", "shop")).len(), 1);
        assert!(resolved.allowing(&ask("list", "pods", "other")).is_empty(), "not in another namespace");
        assert!(resolved.allowing(&ask("list", "pods", "")).is_empty(), "nor across all of them");
        // Another service account of the same name elsewhere gets nothing.
        let other = Subject::ServiceAccount { namespace: "other".into(), name: "web".into() }.who();
        assert!(resolve(&rbac, &other).grants.is_empty());
    }

    #[test]
    fn a_role_binding_may_name_a_service_account_without_its_namespace() {
        let rbac = Rbac {
            roles: vec![role(Some("shop"), "reader", vec![rule(&[""], &["configmaps"], &["get"])])],
            bindings: vec![binding(Some("shop"), "readers", "Role/reader", &["ServiceAccount//web"])],
            unread: Vec::new(),
        };
        let resolved = resolve(&rbac, &web());
        assert_eq!(resolved.grants.len(), 1);
        assert_eq!(resolved.grants[0].role.as_ref().unwrap().label(), "Role shop/reader");
        // A Role of the same name in another namespace is not the one meant.
        let elsewhere = Rbac { roles: vec![role(Some("other"), "reader", Vec::new())], ..rbac.clone() };
        let resolved = resolve(&elsewhere, &web());
        assert!(resolved.grants.is_empty());
        assert_eq!(resolved.missing[0].why, Why::Dangling);
    }

    #[test]
    fn grants_come_through_groups_too_the_implicit_ones_included() {
        let rbac = Rbac {
            roles: vec![
                role(
                    None,
                    "discovery",
                    vec![Rule { urls: words(&["/version"]), verbs: words(&["get"]), ..Rule::default() }],
                ),
                role(None, "node-reader", vec![rule(&[""], &["nodes"], &["get", "list"])]),
                role(Some("shop"), "deployer", vec![rule(&["apps"], &["deployments"], &["patch"])]),
            ],
            bindings: vec![
                binding(None, "everyone", "ClusterRole/discovery", &["Group/system:authenticated"]),
                binding(None, "accounts", "ClusterRole/node-reader", &["Group/system:serviceaccounts"]),
                binding(Some("shop"), "shop-accounts", "Role/deployer", &["Group/system:serviceaccounts:shop"]),
                binding(None, "devs", "ClusterRole/node-reader", &["Group/devs", "User/jane"]),
            ],
            unread: Vec::new(),
        };
        let resolved = resolve(&rbac, &web());
        let through: Vec<&Through> = resolved.grants.iter().map(|grant| &grant.through).collect();
        assert_eq!(
            through,
            [
                &Through::Group("system:authenticated".into()),
                &Through::Group("system:serviceaccounts".into()),
                &Through::Group("system:serviceaccounts:shop".into()),
            ]
        );
        assert_eq!(resolved.allowing(&ask("patch", "deployments.apps", "shop")).len(), 1);
        assert_eq!(
            resolved.allowing(&Query { verb: "get".into(), path: "/version".into(), ..Query::default() }).len(),
            1
        );
        // A user is named directly, and is authenticated.
        let jane = resolve(&rbac, &Subject::User("jane".into()).who());
        assert_eq!(jane.grants.len(), 2);
        assert_eq!(jane.grants[1].through, Through::Direct);
        // A group asked about on its own has what names it, and no more.
        let devs = resolve(&rbac, &Subject::Group("devs".into()).who());
        assert_eq!(devs.grants.len(), 1);
        assert_eq!(devs.grants[0].through, Through::Direct);
        // A service account named as a user is the same identity.
        let as_user = Rbac {
            bindings: vec![binding(
                None,
                "by-name",
                "ClusterRole/node-reader",
                &["User/system:serviceaccount:shop:web"],
            )],
            ..rbac
        };
        assert_eq!(resolve(&as_user, &web()).grants.len(), 1);
    }

    #[test]
    fn an_aggregated_cluster_role_grants_the_rules_written_into_it() {
        // The controller copies the rules of the roles it gathers into
        // the aggregated one: they are read from there.
        let rbac = Rbac {
            roles: vec![
                role(
                    None,
                    "edit",
                    vec![
                        rule(&[""], &["pods"], &["get", "list", "delete"]),
                        rule(&["widgets.example.test"], &["widgets"], &["get", "update"]),
                    ],
                ),
                role(None, "widgets-edit", vec![rule(&["widgets.example.test"], &["widgets"], &["get", "update"])]),
            ],
            bindings: vec![binding(Some("shop"), "web-edit", "ClusterRole/edit", &["ServiceAccount/shop/web"])],
            unread: Vec::new(),
        };
        let resolved = resolve(&rbac, &web());
        assert_eq!(resolved.grants.len(), 2);
        assert!(resolved.grants.iter().all(|grant| grant.role.as_ref().unwrap().name == "edit"));
        assert_eq!(resolved.allowing(&ask("update", "widgets.widgets.example.test", "shop")).len(), 1);
    }

    #[test]
    fn a_binding_to_a_role_that_is_not_there_is_dangling() {
        let rbac = Rbac {
            roles: vec![role(None, "view", vec![rule(&[""], &["pods"], &["get"])])],
            bindings: vec![
                binding(None, "ghost", "ClusterRole/gone", &["ServiceAccount/shop/web"]),
                binding(Some("shop"), "local-ghost", "Role/gone", &["ServiceAccount/shop/web"]),
                binding(Some("shop"), "fine", "ClusterRole/view", &["ServiceAccount/shop/web"]),
            ],
            unread: Vec::new(),
        };
        let resolved = resolve(&rbac, &web());
        assert_eq!(resolved.grants.len(), 1);
        assert_eq!(resolved.missing.len(), 2);
        assert!(resolved.missing.iter().all(|missing| missing.why == Why::Dangling));
        assert_eq!(resolved.missing[0].role.label(), "ClusterRole gone");
        assert_eq!(resolved.missing[0].binding.label(), "ClusterRoleBinding ghost");
        assert_eq!(resolved.missing[1].role.label(), "Role shop/gone");
        let groups = outline(&resolved);
        assert_eq!(groups[0].scope, Scope::Cluster);
        assert!(groups[0].entries.is_empty());
        assert_eq!(groups[0].missing.len(), 1);
        assert_eq!(groups[1].missing.len(), 1);
        // With the list of roles unread the role may well exist.
        let blind = Rbac { unread: vec![(Part::ClusterRoles, "forbidden".into())], roles: Vec::new(), ..rbac };
        let resolved = resolve(&blind, &web());
        let why: Vec<Why> = resolved.missing.iter().map(|missing| missing.why).collect();
        assert_eq!(why, [Why::Unread, Why::Dangling, Why::Unread]);
    }

    #[test]
    fn paths_are_granted_cluster_wide_only() {
        let rbac = Rbac {
            roles: vec![role(
                None,
                "mixed",
                vec![
                    Rule { urls: words(&["/metrics"]), verbs: words(&["get"]), ..Rule::default() },
                    rule(&[""], &["pods"], &["get"]),
                ],
            )],
            bindings: vec![binding(Some("shop"), "mixed", "ClusterRole/mixed", &["ServiceAccount/shop/web"])],
            unread: Vec::new(),
        };
        let resolved = resolve(&rbac, &web());
        assert_eq!(resolved.grants.len(), 1, "the path rule grants nothing through a RoleBinding");
        assert!(
            resolved.allowing(&Query { verb: "get".into(), path: "/metrics".into(), ..Query::default() }).is_empty()
        );
    }

    #[test]
    fn the_outline_groups_by_scope_then_resource_and_merges_what_grants_it() {
        let rbac = Rbac {
            roles: vec![
                role(None, "view", vec![rule(&["", "apps"], &["pods", "deployments"], &["watch", "get", "list"])]),
                role(
                    Some("shop"),
                    "operator",
                    vec![
                        rule(&[""], &["pods"], &["delete", "get"]),
                        rule(&[""], &["pods"], &["deletecollection"]),
                        Rule { names: words(&["app-config"]), ..rule(&[""], &["configmaps"], &["update", "get"]) },
                        rule(&[""], &["configmaps"], &["list"]),
                    ],
                ),
                role(
                    None,
                    "health",
                    vec![Rule { urls: words(&["/healthz"]), verbs: words(&["get"]), ..Rule::default() }],
                ),
            ],
            bindings: vec![
                binding(None, "health", "ClusterRole/health", &["Group/system:authenticated"]),
                binding(Some("shop"), "web-view", "ClusterRole/view", &["ServiceAccount/shop/web"]),
                binding(Some("shop"), "web-operator", "Role/operator", &["ServiceAccount/shop/web"]),
                binding(Some("base"), "web-view", "ClusterRole/view", &["ServiceAccount/shop/web"]),
            ],
            unread: Vec::new(),
        };
        let groups = outline(&resolve(&rbac, &web()));
        let scopes: Vec<String> = groups.iter().map(|group| group.scope.label()).collect();
        assert_eq!(scopes, ["Cluster-wide", "Namespace base", "Namespace shop"]);
        assert_eq!(groups[0].entries[0].what, What::Url("/healthz".into()));
        let shop = Scope::Namespace("shop".into());
        let labels: Vec<String> = groups[2].entries.iter().map(|entry| entry.what.label()).collect();
        // One line for each pair of group and resource a rule spans; the
        // grant held to names is a line of its own.
        assert_eq!(labels, ["configmaps", "configmaps", "deployments", "deployments.apps", "pods", "pods.apps"]);
        let pods = entry(&groups, &shop, "pods");
        assert_eq!(pods.verbs, ["get", "list", "watch", "delete", "deletecollection"]);
        assert_eq!(pods.sources.len(), 2);
        assert_eq!(pods.sources[0].label(), "ClusterRole view through RoleBinding shop/web-view");
        // Two rules of one role on the same resource are one source.
        assert_eq!(pods.sources[1].verbs, ["get", "delete", "deletecollection"]);
        assert_eq!(pods.risk, None);
        let named = groups[2].entries.iter().find(|entry| !entry.names.is_empty()).unwrap();
        assert_eq!((named.what.label().as_str(), named.verbs.clone()), ("configmaps", words(&["get", "update"])));
        let health = &groups[0].entries[0].sources[0];
        assert_eq!(health.label(), "ClusterRole health through ClusterRoleBinding health (group system:authenticated)");
    }

    #[test]
    fn dangerous_grants_are_marked() {
        let risky = |name: &str, rules: Vec<Rule>| {
            let rbac = Rbac {
                roles: vec![role(None, name, rules)],
                bindings: vec![binding(None, "b", &format!("ClusterRole/{name}"), &["ServiceAccount/shop/web"])],
                unread: Vec::new(),
            };
            outline(&resolve(&rbac, &web()))
        };
        let risk = |groups: &[ScopeGroup], label: &str| {
            entry(groups, &Scope::Cluster, label).risk.map(|risk| (risk.level, risk.word))
        };
        let star = Rule { urls: words(&["*"]), verbs: words(&["*"]), ..Rule::default() };
        let admin = risky("cluster-admin", vec![rule(&["*"], &["*"], &["*"]), star]);
        assert_eq!(risk(&admin, "*.*"), Some((Level::Danger, "cluster-admin")));
        assert_eq!(risk(&admin, "*"), Some((Level::Danger, "cluster-admin")));
        assert_eq!(admin[0].risk(), Some(Level::Danger));
        let full = risky("everything", vec![rule(&["*"], &["*"], &["*"])]);
        assert_eq!(risk(&full, "*.*"), Some((Level::Danger, "Full access")));

        let rules = vec![
            rule(&[""], &["secrets"], &["get"]),
            rule(&[""], &["pods/exec"], &["create"]),
            rule(&[""], &["pods"], &["get", "list"]),
            rule(&[RBAC], &["clusterroles"], &["bind"]),
            rule(&[RBAC], &["roles"], &["get", "list"]),
            rule(&[""], &["serviceaccounts"], &["impersonate"]),
            rule(&["apps"], &["*"], &["*"]),
            Rule { names: words(&["tls"]), ..rule(&[""], &["secrets"], &["get"]) },
        ];
        let groups = risky("mixed", rules);
        assert_eq!(risk(&groups, "pods/exec"), Some((Level::Warning, "Pod exec")));
        assert_eq!(risk(&groups, "pods"), None);
        assert_eq!(risk(&groups, &format!("clusterroles.{RBAC}")), Some((Level::Danger, "Can escalate")));
        assert_eq!(risk(&groups, &format!("roles.{RBAC}")), None, "reading roles is not escalating");
        assert_eq!(risk(&groups, "serviceaccounts"), Some((Level::Danger, "Can impersonate")));
        assert_eq!(risk(&groups, "*.apps"), Some((Level::Warning, "Wildcard")));
        // Secrets: every one of them is marked, a named one is not.
        let secrets: Vec<_> = groups[0].entries.iter().filter(|entry| entry.what.label() == "secrets").collect();
        assert_eq!(secrets.len(), 2);
        assert_eq!(secrets[0].risk.map(|risk| risk.word), Some("Reads secrets"));
        assert_eq!(secrets[1].risk, None);
        assert_eq!(groups[0].risk(), Some(Level::Danger));

        // Reading everything reads the secrets too; a wildcard in the
        // core group covers exec.
        let reader = risky("reader", vec![rule(&["*"], &["*"], &["get", "list", "watch"])]);
        assert_eq!(risk(&reader, "*.*"), Some((Level::Warning, "Reads secrets")));
    }

    #[test]
    fn a_question_reads_as_kubectl_writes_resources() {
        let parsed = |text: &str| match Asked::parse(text) {
            Some(Asked::Resource { resource, group, subresource }) => (resource, group, subresource),
            other => panic!("{other:?}"),
        };
        assert_eq!(parsed("pods"), ("pods".into(), None, String::new()));
        assert_eq!(parsed("Pods/exec"), ("pods".into(), None, "exec".into()));
        assert_eq!(parsed("deployments.apps"), ("deployments".into(), Some("apps".into()), String::new()));
        assert_eq!(
            parsed("certificates.cert-manager.io/status"),
            ("certificates".into(), Some("cert-manager.io".into()), "status".into())
        );
        assert_eq!(Asked::parse("  "), None);
        assert_eq!(ask("get", "pods", "shop").sentence(), "get pods in shop");
        let scale = Query { name: "web".into(), ..ask("update", "deployments.apps/scale", "shop") };
        assert_eq!(scale.sentence(), "update deployments.apps/scale \"web\" in shop");
        assert_eq!(ask("list", "nodes", "").sentence(), "list nodes in the whole cluster");
        let path = Query { verb: "get".into(), path: "/healthz".into(), ..Query::default() };
        assert_eq!(path.sentence(), "get /healthz");
    }

    #[test]
    fn rules_the_server_reports_become_grants_of_the_namespace_without_a_source() {
        let own = OwnRules { rules: vec![rule(&[""], &["pods"], &["get"])], incomplete: false, error: String::new() };
        let resolved = Resolved { grants: own.grants("shop"), missing: Vec::new() };
        let groups = outline(&resolved);
        assert_eq!(groups[0].scope, Scope::Namespace("shop".into()));
        assert_eq!(groups[0].entries[0].sources[0].label(), "Reported by the API server");
    }
}
