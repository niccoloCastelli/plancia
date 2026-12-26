//! The Access view of a cluster: what a service account, a user, a group
//! or the identity of the kubeconfig may do, and whether it may do one
//! thing.
//!
//! The list comes from the RBAC objects of the cluster, read once when
//! the view opens (and again with Refresh) and resolved here for whoever
//! is chosen: `plancia_core::access` does the work. The one question of
//! the "Can it" row is asked of the API server, whose answer counts.
//! Nothing in this view changes the cluster.
//!
//! The model touches neither the cluster nor the window: it answers what
//! happened with an [`Effect`] for the app to carry out.

use std::collections::BTreeSet;
use std::sync::Arc;

use plancia_core::access::{
    self, Asked, Level, ObjRef, OwnRules, Query, Rbac, Resolved, Risk, Scope, ScopeGroup, Subject, Verdict, What, Who,
    Why,
};
use plancia_core::{ApiCatalog, CellValue, sort};
use plancia_ui::Status;
use plancia_ui::table::Sort;

/// Whose access the view shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    ServiceAccount,
    User,
    Group,
    /// The identity of the kubeconfig.
    Me,
}

impl Kind {
    pub const ALL: [Kind; 4] = [Kind::ServiceAccount, Kind::User, Kind::Group, Kind::Me];

    pub fn label(self) -> &'static str {
        match self {
            Kind::ServiceAccount => "Service account",
            Kind::User => "User",
            Kind::Group => "Group",
            Kind::Me => "Me",
        }
    }
}

/// The verbs the question offers: the ones of every resource, then the
/// ones of a few, then all of them.
pub const VERBS: [&str; 13] = [
    "get",
    "list",
    "watch",
    "create",
    "update",
    "patch",
    "delete",
    "deletecollection",
    "impersonate",
    "bind",
    "escalate",
    "use",
    "*",
];

/// What was read from the cluster for the view.
#[derive(Debug, Clone)]
pub struct Snapshot {
    pub rbac: Rbac,
    /// The service accounts, as `(namespace, name)`, or why they could
    /// not be listed.
    pub accounts: Result<Vec<(String, String)>, String>,
    /// Who the kubeconfig is to the cluster, or why that is not known.
    pub me: Result<Who, String>,
}

/// The answer to the question of the "Can it" row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Who was asked about, in words: `Service account shop/web`, `You`.
    pub subject: String,
    pub query: Query,
    /// What the API server said, or why it could not be asked.
    pub verdict: Result<Verdict, String>,
    /// The roles RBAC allows it through, as Plancia read them; empty
    /// when it found none.
    pub granted: Vec<String>,
    /// Whether every RBAC object was read: then finding no rule means
    /// another authorizer allowed it.
    pub rbac_complete: bool,
}

/// The "Can it" row: one question for the API server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub verb: &'static str,
    /// As typed: `pods`, `pods/exec`, `deployments.apps`, `/healthz`.
    pub resource: String,
    /// Empty for the whole cluster.
    pub namespace: String,
    /// Empty for any object.
    pub name: String,
    pub asking: bool,
    pub answer: Option<Answer>,
    /// Counts the questions: the answer to an earlier one is ignored.
    run: u64,
}

impl Default for Check {
    fn default() -> Self {
        Self {
            verb: VERBS[0],
            resource: String::new(),
            namespace: String::new(),
            name: String::new(),
            asking: false,
            answer: None,
            run: 0,
        }
    }
}

/// What a line of the list is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineKind {
    /// Cluster-wide, or a namespace.
    Scope(Scope),
    /// A resource or a path, with every verb the subject has on it.
    Entry,
    /// One of several roles that grant the entry above it.
    Source,
    /// A binding whose role is not known.
    Missing,
}

/// One line of the list, ready to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// What it is, to find it again after the list was built anew.
    pub id: String,
    pub kind: LineKind,
    pub depth: u8,
    /// `Some(open)` for a line that opens.
    pub toggle: Option<bool>,
    pub label: String,
    pub verbs: String,
    pub names: String,
    pub granted: String,
    /// The mark of the Risk column, and its words.
    pub mark: Option<(Status, String)>,
    /// What Open role and Open binding go to.
    pub role: Option<ObjRef>,
    pub binding: Option<ObjRef>,
}

impl Line {
    /// What the line is worth in a column of the list, for sorting by
    /// it: the columns are Resource, Verbs, Granted by and Risk.
    fn sort_key(&self, column: usize) -> CellValue {
        match column {
            0 => sort::text(&self.label),
            1 => sort::text(&self.verbs),
            2 => sort::text(&self.granted),
            3 => sort::status(self.mark.as_ref().map(|(mark, word)| (crate::sorting::level_of(*mark), word.as_str()))),
            _ => CellValue::Empty,
        }
    }
}

/// What the user did, or what came back from the cluster.
#[derive(Debug, Clone)]
pub enum Event {
    /// Show this subject: from the menu or the side panel of a service
    /// account or a pod.
    Show(Subject),
    Kind(Kind),
    /// The namespace of the service account, or of one's own rules.
    Namespace(String),
    /// The name of the service account.
    Name(String),
    /// The user or the group, as typed so far.
    Typed(String),
    Filter(String),
    /// The header of a column was pressed: sort by it.
    Sort(usize),
    /// The table was scrolled to this offset.
    Scrolled(f32),
    /// Read the roles and bindings again.
    Refresh,
    /// The read of this number came back.
    Loaded(u64, Arc<Snapshot>),
    /// One's own rules in a namespace, as the API server reports them.
    OwnRules(u64, String, Result<OwnRules, String>),
    /// A line was pressed, by position.
    Select(usize),
    /// The chevron of a line was pressed.
    Toggle(usize),
    /// Move the selection by this many lines.
    Step(i32),
    /// Open (`true`) or close the selected line.
    Fold(bool),
    /// Go to the role, or the binding, of the selected line.
    OpenRole,
    OpenBinding,
    Verb(&'static str),
    Resource(String),
    CheckNamespace(String),
    CheckName(String),
    /// Ask the API server the question.
    Ask,
    /// Escape: take the answer off the screen.
    ClearAnswer,
    /// Enter in the field of a user or a group: the list already follows
    /// what is typed, so the keyboard goes on to the question.
    Named,
    Answered(u64, Result<Verdict, String>),
}

/// What the app is to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    /// Read the RBAC objects, the service accounts and who one is.
    Load(u64),
    /// Ask the API server for one's own rules in this namespace.
    OwnRules(u64, String),
    /// Ask the API server this question: about someone, or about oneself.
    Review(u64, Option<Who>, Query),
    /// Open this role or binding in its list, with the side panel.
    Open(ObjRef),
    /// Give the keyboard to the name field of the subject.
    FocusName,
    /// Give the keyboard to the resource field of the question.
    FocusQuestion,
}

/// The Access view of one cluster.
#[derive(Debug, Default)]
pub struct Access {
    pub kind: Option<Kind>,
    /// Of the service account; for Me, the namespace whose rules the API
    /// server is asked for when the roles cannot be read.
    pub namespace: String,
    /// Of the service account.
    pub name: String,
    pub user: String,
    pub group: String,
    pub filter: String,
    /// The column the list is sorted by: the scopes by it, under each
    /// the roles that grant there, and under each role its rules.
    pub sort: Option<Sort>,
    /// How far the table is scrolled, as it reports: what it goes back
    /// to when the page around it changes.
    pub offset: f32,
    pub snapshot: Option<Arc<Snapshot>>,
    pub loading: bool,
    /// One's own rules as the server reports them, for a namespace: only
    /// asked for when they cannot be worked out from the roles.
    pub own: Option<(String, Result<OwnRules, String>)>,
    /// The namespaces that have service accounts, and the accounts of
    /// the chosen one: what the two pickers offer.
    pub account_namespaces: Vec<String>,
    pub account_names: Vec<String>,
    /// What the subject may do, by scope.
    pub groups: Vec<ScopeGroup>,
    /// The lines on screen.
    pub lines: Vec<Line>,
    pub selected: Option<String>,
    pub check: Check,
    /// The scopes that were closed, and the entries that were opened.
    closed: BTreeSet<String>,
    opened: BTreeSet<String>,
    resolved: Resolved,
    connected: bool,
    run: u64,
}

impl Access {
    pub fn kind(&self) -> Kind {
        self.kind.unwrap_or(Kind::ServiceAccount)
    }

    /// The subject chosen, once it is whole. `None` for Me, and while a
    /// name is missing.
    pub fn subject(&self) -> Option<Subject> {
        let filled = |text: &str| (!text.trim().is_empty()).then(|| text.trim().to_string());
        match self.kind() {
            Kind::ServiceAccount => {
                Some(Subject::ServiceAccount { namespace: filled(&self.namespace)?, name: filled(&self.name)? })
            }
            Kind::User => filled(&self.user).map(Subject::User),
            Kind::Group => filled(&self.group).map(Subject::Group),
            Kind::Me => None,
        }
    }

    /// Who the list is about, as the authorizer sees it.
    fn who(&self) -> Option<Who> {
        match self.kind() {
            Kind::Me => self.snapshot.as_ref().and_then(|snapshot| snapshot.me.clone().ok()),
            _ => self.subject().map(|subject| subject.who()),
        }
    }

    /// Whether someone is chosen: a whole subject, or Me.
    pub fn is_chosen(&self) -> bool {
        self.kind() == Kind::Me || self.subject().is_some()
    }

    /// Who is chosen, in words: `Service account shop/web`, or for Me
    /// the user name the cluster knows the kubeconfig by.
    pub fn subject_label(&self) -> Option<String> {
        match self.kind() {
            Kind::Me => Some(match self.who() {
                Some(who) => format!("You ({})", who.user),
                None => "You".to_string(),
            }),
            _ => self.subject().map(|subject| subject.label()),
        }
    }

    /// For Me: whether the list is what the API server reports for one
    /// namespace, because it cannot be worked out from the roles (who
    /// one is, or every list of RBAC objects, could not be read).
    pub fn reported(&self) -> bool {
        self.kind() == Kind::Me
            && self.snapshot.as_ref().is_some_and(|snapshot| snapshot.me.is_err() || snapshot.rbac.is_blind())
    }

    /// The namespace one's own rules are asked for.
    fn own_namespace(&self) -> String {
        if self.namespace.trim().is_empty() { "default".to_string() } else { self.namespace.trim().to_string() }
    }

    /// The view came on screen, or the cluster answered: read what the
    /// view shows if it was not read yet.
    pub fn enter(&mut self, connected: bool) -> Effect {
        self.connected = connected;
        if !connected || self.loading || self.snapshot.is_some() {
            return Effect::None;
        }
        self.load()
    }

    fn load(&mut self) -> Effect {
        if !self.connected {
            return Effect::None;
        }
        self.run += 1;
        self.loading = true;
        Effect::Load(self.run)
    }

    /// The cluster was disconnected: what was read is gone.
    pub fn disconnected(&mut self) {
        self.connected = false;
        self.loading = false;
        self.snapshot = None;
        self.own = None;
        self.check.asking = false;
        self.check.answer = None;
        self.run += 1;
        self.check.run += 1;
        self.rebuild();
    }

    /// The line the buttons and the keys act on.
    pub fn selected_line(&self) -> Option<&Line> {
        let id = self.selected.as_ref()?;
        self.lines.iter().find(|line| line.id == *id)
    }

    pub fn selected_position(&self) -> Option<usize> {
        let id = self.selected.as_ref()?;
        self.lines.iter().position(|line| line.id == *id)
    }

    /// How many resources and paths the subject has something on, and
    /// how many of those show under the filter.
    pub fn counts(&self) -> (usize, usize) {
        let total = self.groups.iter().map(|group| group.entries.len()).sum();
        let shown = self.lines.iter().filter(|line| line.kind == LineKind::Entry).count();
        (shown, total)
    }

    pub fn update(&mut self, event: Event, catalog: Option<&ApiCatalog>) -> Effect {
        match event {
            Event::Show(subject) => {
                match subject {
                    Subject::ServiceAccount { namespace, name } => {
                        self.kind = Some(Kind::ServiceAccount);
                        // The question starts in the account's namespace.
                        self.check.namespace.clone_from(&namespace);
                        self.namespace = namespace;
                        self.name = name;
                    }
                    Subject::User(name) => {
                        self.kind = Some(Kind::User);
                        self.user = name;
                    }
                    Subject::Group(name) => {
                        self.kind = Some(Kind::Group);
                        self.group = name;
                    }
                }
                self.filter.clear();
                self.changed()
            }
            Event::Kind(kind) => {
                self.kind = Some(kind);
                let effect = self.changed();
                match (kind, effect) {
                    (Kind::User | Kind::Group, Effect::None) => Effect::FocusName,
                    (_, effect) => effect,
                }
            }
            Event::Namespace(namespace) => {
                if self.kind() == Kind::ServiceAccount && self.namespace != namespace {
                    self.name.clear();
                }
                self.namespace = namespace;
                // The first account of the namespace, so the list is
                // never empty for want of a second choice.
                self.pickers();
                if self.kind() == Kind::ServiceAccount && self.name.is_empty() {
                    self.name = self.account_names.first().cloned().unwrap_or_default();
                }
                self.changed()
            }
            Event::Name(name) => {
                self.name = name;
                self.changed()
            }
            Event::Typed(text) => {
                match self.kind() {
                    Kind::User => self.user = text,
                    Kind::Group => self.group = text,
                    _ => {}
                }
                self.changed()
            }
            Event::Filter(filter) => {
                self.filter = filter;
                self.rebuild();
                Effect::None
            }
            Event::Sort(column) => {
                crate::sorting::pressed(&mut self.sort, column);
                self.rebuild();
                Effect::None
            }
            Event::Scrolled(offset) => {
                self.offset = offset;
                Effect::None
            }
            Event::Refresh => {
                self.own = None;
                self.load()
            }
            Event::Loaded(run, snapshot) => {
                if run != self.run {
                    return Effect::None;
                }
                self.loading = false;
                self.snapshot = Some(snapshot);
                self.changed()
            }
            Event::OwnRules(run, namespace, rules) => {
                if run == self.run {
                    self.own = Some((namespace, rules));
                    self.rebuild();
                }
                Effect::None
            }
            Event::Select(position) => {
                // A line that groups others is no object: pressing it
                // opens or closes it, and nothing else.
                if let Some(line) = self.lines.get(position).cloned() {
                    self.selected = Some(line.id.clone());
                    if let Some(open) = line.toggle {
                        self.fold(&line, !open);
                    }
                }
                Effect::None
            }
            Event::Toggle(position) => {
                if let Some(line) = self.lines.get(position).cloned() {
                    self.selected = Some(line.id.clone());
                    self.fold(&line, !line.toggle.unwrap_or(false));
                }
                Effect::None
            }
            Event::Step(by) => {
                if self.lines.is_empty() {
                    return Effect::None;
                }
                let last = self.lines.len() as i64 - 1;
                let next = match self.selected_position() {
                    Some(at) => (at as i64 + i64::from(by)).clamp(0, last),
                    None if by < 0 => last,
                    None => 0,
                };
                self.selected = Some(self.lines[next as usize].id.clone());
                Effect::None
            }
            Event::Fold(open) => {
                if let Some(line) = self.selected_line().cloned() {
                    self.fold(&line, open);
                }
                Effect::None
            }
            Event::OpenRole => match self.selected_line().and_then(|line| line.role.clone()) {
                Some(role) => Effect::Open(role),
                None => Effect::None,
            },
            Event::OpenBinding => match self.selected_line().and_then(|line| line.binding.clone()) {
                Some(binding) => Effect::Open(binding),
                None => Effect::None,
            },
            Event::Verb(verb) => {
                self.check.verb = verb;
                self.asked_anew();
                Effect::None
            }
            Event::Resource(resource) => {
                self.check.resource = resource;
                self.asked_anew();
                Effect::None
            }
            Event::CheckNamespace(namespace) => {
                self.check.namespace = namespace;
                self.asked_anew();
                Effect::None
            }
            Event::CheckName(name) => {
                self.check.name = name;
                self.asked_anew();
                Effect::None
            }
            Event::Ask => self.ask(catalog),
            Event::ClearAnswer => {
                self.asked_anew();
                Effect::None
            }
            Event::Named => match self.subject() {
                Some(_) => Effect::FocusQuestion,
                None => Effect::None,
            },
            Event::Answered(run, verdict) => {
                if run != self.check.run || !self.check.asking {
                    return Effect::None;
                }
                self.check.asking = false;
                let Some(query) = self.query(catalog) else { return Effect::None };
                let granted: Vec<String> = match &self.who() {
                    Some(_) => {
                        let mut granted: Vec<String> = self
                            .resolved
                            .allowing(&query)
                            .into_iter()
                            .filter_map(|grant| {
                                Some(format!(
                                    "{} through {}",
                                    grant.role.as_ref()?.label(),
                                    grant.binding.as_ref()?.label()
                                ))
                            })
                            .collect();
                        granted.dedup();
                        granted
                    }
                    None => Vec::new(),
                };
                self.check.answer = Some(Answer {
                    subject: self.subject_label().unwrap_or_default(),
                    query,
                    verdict,
                    granted,
                    rbac_complete: self.who().is_some()
                        && self.snapshot.as_ref().is_some_and(|snapshot| snapshot.rbac.unread.is_empty()),
                });
                Effect::None
            }
        }
    }

    /// The question as it would be asked now: the resource typed, with
    /// the group the cluster's kinds give it when none was written.
    pub fn query(&self, catalog: Option<&ApiCatalog>) -> Option<Query> {
        let check = &self.check;
        let verb = check.verb.to_string();
        match Asked::parse(&check.resource)? {
            Asked::Path(path) => Some(Query { verb, path, ..Query::default() }),
            Asked::Resource { resource, group, subresource } => {
                // `pod`, `Deployment` and `deploy`-less plurals alike:
                // the kind the cluster serves under that name.
                let known = match &group {
                    Some(group) => catalog.and_then(|catalog| catalog.lookup(&format!("{resource}.{group}"))),
                    None => catalog.and_then(|catalog| catalog.lookup(&resource)),
                };
                let (resource, group) = match known {
                    Some(kind) => (kind.plural.clone(), kind.group.clone()),
                    None => (resource, group.unwrap_or_default()),
                };
                Some(Query {
                    verb,
                    group,
                    resource,
                    subresource,
                    namespace: check.namespace.trim().to_string(),
                    name: check.name.trim().to_string(),
                    path: String::new(),
                })
            }
        }
    }

    /// Whether the question can be asked now.
    pub fn can_ask(&self) -> bool {
        self.connected && self.is_chosen() && !self.check.asking && Asked::parse(&self.check.resource).is_some()
    }

    fn ask(&mut self, catalog: Option<&ApiCatalog>) -> Effect {
        if !self.can_ask() {
            return Effect::None;
        }
        let Some(query) = self.query(catalog) else { return Effect::None };
        // Me is asked about as oneself; anyone else by name and groups.
        let who = match self.kind() {
            Kind::Me => None,
            _ => match self.subject() {
                Some(subject) => Some(subject.who()),
                None => return Effect::None,
            },
        };
        self.check.run += 1;
        self.check.asking = true;
        self.check.answer = None;
        Effect::Review(self.check.run, who, query)
    }

    /// The question changed: the answer on screen, or on its way, is to
    /// another one.
    fn asked_anew(&mut self) {
        self.check.answer = None;
        self.check.asking = false;
        self.check.run += 1;
    }

    /// Who is shown changed, or what was read: work the list out again.
    fn changed(&mut self) -> Effect {
        self.asked_anew();
        self.pickers();
        self.selected = None;
        self.rebuild();
        // One's own rules, where they cannot be worked out.
        if self.reported() {
            let namespace = self.own_namespace();
            if self.own.as_ref().is_none_or(|(held, _)| *held != namespace) {
                self.own = None;
                return Effect::OwnRules(self.run, namespace);
            }
        }
        Effect::None
    }

    /// What the two pickers of a service account offer.
    fn pickers(&mut self) {
        let accounts = self.snapshot.as_ref().and_then(|snapshot| snapshot.accounts.as_ref().ok());
        let Some(accounts) = accounts else {
            self.account_namespaces.clear();
            self.account_names.clear();
            return;
        };
        let mut namespaces: Vec<String> = accounts.iter().map(|(namespace, _)| namespace.clone()).collect();
        namespaces.dedup();
        self.account_namespaces = namespaces;
        self.account_names = accounts
            .iter()
            .filter(|(namespace, _)| *namespace == self.namespace)
            .map(|(_, name)| name.clone())
            .collect();
    }

    fn fold(&mut self, line: &Line, open: bool) {
        if line.toggle.is_none() {
            return;
        }
        match line.kind {
            LineKind::Scope(_) => {
                if open {
                    self.closed.remove(&line.id);
                } else {
                    self.closed.insert(line.id.clone());
                }
            }
            _ => {
                if open {
                    self.opened.insert(line.id.clone());
                } else {
                    self.opened.remove(&line.id);
                }
            }
        }
        self.rebuild();
    }

    /// Work out the grants of whoever is chosen and lay them out.
    fn rebuild(&mut self) {
        self.resolved = match (&self.snapshot, self.who()) {
            _ if self.reported() => match &self.own {
                Some((namespace, Ok(rules))) => Resolved { grants: rules.grants(namespace), missing: Vec::new() },
                _ => Resolved::default(),
            },
            (Some(snapshot), Some(who)) => access::resolve(&snapshot.rbac, &who),
            _ => Resolved::default(),
        };
        self.groups = access::outline(&self.resolved);
        self.lines = lines(&self.groups, &self.filter, &self.closed, &self.opened);
        crate::sorting::tree(
            &mut self.lines,
            self.sort,
            |line| usize::from(line.depth),
            Line::sort_key,
            |line| line.label.clone(),
        );
        if self.selected_line().is_none() {
            self.selected = None;
        }
    }
}

/// The mark of a risky grant. Both levels take the warning mark, since
/// the error mark means that something is broken, and the level is said
/// in a word before the reason, never by colour alone.
fn mark_of(risk: Risk) -> (Status, String) {
    let level = match risk.level {
        Level::Danger => "Dangerous",
        Level::Warning => "Risky",
    };
    let reason = risk.word;
    // A reason that starts with a name keeps its spelling.
    let reason = match reason.chars().next() {
        Some(first) if first.is_uppercase() => format!("{}{}", first.to_lowercase(), &reason[first.len_utf8()..]),
        _ => reason.to_string(),
    };
    (Status::Warning, format!("{level}: {reason}"))
}

/// The lines of the list: each scope, and under an open one its bindings
/// without a role, then its resources; under a resource that several
/// roles grant, when it is open, those roles. With a filter only what
/// matches shows, under its scope, and every scope is open.
fn lines(groups: &[ScopeGroup], filter: &str, closed: &BTreeSet<String>, opened: &BTreeSet<String>) -> Vec<Line> {
    let needle = filter.trim().to_lowercase();
    let mut lines = Vec::new();
    for group in groups {
        let scope_id = group.scope.label();
        let matches = |text: &str| needle.is_empty() || text.to_lowercase().contains(&needle);
        let whole_scope = matches(&scope_id);
        let mut body: Vec<Line> = Vec::new();
        for missing in &group.missing {
            let (status, word) = match missing.why {
                // Not a risk and not a fault of the subject: what the
                // binding would grant is simply not known.
                Why::Dangling => (Status::Unknown, "Role not found"),
                Why::Unread => (Status::Unknown, "Role not read"),
            };
            let granted = format!("through {}", missing.binding.label());
            if !(whole_scope || matches(&missing.role.label()) || matches(&granted) || matches(word)) {
                continue;
            }
            body.push(Line {
                id: format!("{scope_id}|missing|{}|{}", missing.role.label(), missing.binding.label()),
                kind: LineKind::Missing,
                depth: 1,
                toggle: None,
                label: missing.role.label(),
                verbs: String::new(),
                names: String::new(),
                granted,
                mark: Some((status, word.to_string())),
                // The role is not there to go to: only the binding is.
                role: None,
                binding: Some(missing.binding.clone()),
            });
        }
        for entry in &group.entries {
            let label = match &entry.what {
                // A star alone would read as "every resource".
                What::Url(url) if url == "*" => "* (non-resource paths)".to_string(),
                what => what.label(),
            };
            let verbs = entry.verbs.join(", ");
            let names = entry.names.join(", ");
            let sources: Vec<String> = entry.sources.iter().map(access::Source::label).collect();
            let word = entry.risk.map(|risk| risk.word).unwrap_or_default();
            let hit = whole_scope
                || matches(&label)
                || matches(&verbs)
                || matches(&names)
                || matches(word)
                || sources.iter().any(|source| matches(source));
            if !hit {
                continue;
            }
            let id = format!("{scope_id}|{label}|{names}");
            let several = entry.sources.len() > 1;
            let open = several && opened.contains(&id);
            let single = entry.sources.first().filter(|_| !several);
            body.push(Line {
                id: id.clone(),
                kind: LineKind::Entry,
                depth: 1,
                toggle: several.then_some(open),
                label,
                verbs,
                names,
                granted: match single {
                    Some(_) => sources[0].clone(),
                    None => format!("{} roles", entry.sources.len()),
                },
                mark: entry.risk.map(mark_of),
                role: single.and_then(|source| source.role.clone()),
                binding: single.and_then(|source| source.binding.clone()),
            });
            if open {
                for (at, source) in entry.sources.iter().enumerate() {
                    body.push(Line {
                        id: format!("{id}|{at}"),
                        kind: LineKind::Source,
                        depth: 2,
                        toggle: None,
                        // The name alone: the icon says it is a role, and
                        // its tooltip which kind.
                        label: source.role.as_ref().map_or_else(
                            || sources[at].clone(),
                            |role| match &role.namespace {
                                Some(namespace) => format!("{namespace}/{}", role.name),
                                None => role.name.clone(),
                            },
                        ),
                        verbs: source.verbs.join(", "),
                        names: String::new(),
                        granted: match &source.binding {
                            Some(binding) => {
                                let group = match &source.through {
                                    access::Through::Direct => String::new(),
                                    access::Through::Group(group) => format!(" (group {group})"),
                                };
                                format!("through {}{group}", binding.label())
                            }
                            None => String::new(),
                        },
                        mark: None,
                        role: source.role.clone(),
                        binding: source.binding.clone(),
                    });
                }
            }
        }
        if body.is_empty() && !needle.is_empty() {
            continue;
        }
        let open = !needle.is_empty() || !closed.contains(&scope_id);
        let flagged = group.entries.iter().filter(|entry| entry.risk.is_some()).count();
        let mark = group.risk().map(|_| (Status::Warning, format!("{flagged} flagged")));
        let count = group.entries.len();
        lines.push(Line {
            id: scope_id.clone(),
            kind: LineKind::Scope(group.scope.clone()),
            depth: 0,
            toggle: Some(open),
            label: scope_id,
            verbs: String::new(),
            names: String::new(),
            granted: if count == 1 { "1 resource".to_string() } else { format!("{count} resources") },
            mark,
            role: None,
            binding: None,
        });
        if open {
            lines.extend(body);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use plancia_core::access::{BindingDef, RoleDef, Rule, SubjectRef};

    fn words(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| value.to_string()).collect()
    }

    fn snapshot() -> Arc<Snapshot> {
        let rule = |resources: &[&str], verbs: &[&str]| Rule {
            groups: words(&[""]),
            resources: words(resources),
            verbs: words(verbs),
            ..Rule::default()
        };
        let web = SubjectRef { kind: "ServiceAccount".into(), namespace: Some("shop".into()), name: "web".into() };
        let bind = |namespace: Option<&str>, name: &str, role: &str| BindingDef {
            namespace: namespace.map(str::to_string),
            name: name.to_string(),
            role_kind: "ClusterRole".to_string(),
            role_name: role.to_string(),
            subjects: vec![web.clone()],
        };
        Arc::new(Snapshot {
            rbac: Rbac {
                roles: vec![
                    RoleDef { namespace: None, name: "view".into(), rules: vec![rule(&["pods"], &["get", "list"])] },
                    RoleDef {
                        namespace: None,
                        name: "operator".into(),
                        rules: vec![rule(&["pods"], &["delete"]), rule(&["secrets"], &["get"])],
                    },
                ],
                bindings: vec![
                    bind(Some("shop"), "web-view", "view"),
                    bind(Some("shop"), "web-operator", "operator"),
                    bind(None, "ghost", "gone"),
                ],
                unread: Vec::new(),
            },
            accounts: Ok(vec![
                ("other".into(), "default".into()),
                ("shop".into(), "default".into()),
                ("shop".into(), "web".into()),
            ]),
            me: Err("not known".into()),
        })
    }

    fn loaded() -> Access {
        let mut access = Access::default();
        assert_eq!(access.enter(false), Effect::None, "nothing is read before the cluster answers");
        assert_eq!(access.enter(true), Effect::Load(1));
        assert_eq!(access.enter(true), Effect::None, "one read at a time");
        access.update(Event::Loaded(1, snapshot()), None);
        access
    }

    fn labels(access: &Access) -> Vec<&str> {
        access.lines.iter().map(|line| line.label.as_str()).collect()
    }

    #[test]
    fn a_service_account_is_picked_by_namespace_and_name_and_its_grants_are_listed_by_scope() {
        let mut access = loaded();
        assert!(access.lines.is_empty() && !access.is_chosen());
        assert_eq!(access.account_namespaces, ["other", "shop"]);
        access.update(Event::Namespace("shop".into()), None);
        // The first account of the namespace is taken.
        assert_eq!((access.account_names.clone(), access.name.as_str()), (words(&["default", "web"]), "default"));
        access.update(Event::Name("web".into()), None);
        assert_eq!(access.subject_label().as_deref(), Some("Service account shop/web"));
        assert_eq!(labels(&access), ["Cluster-wide", "ClusterRole gone", "Namespace shop", "pods", "secrets"]);
        let missing = &access.lines[1];
        assert_eq!(missing.mark, Some((Status::Unknown, "Role not found".to_string())));
        assert_eq!(missing.granted, "through ClusterRoleBinding ghost");
        let pods = &access.lines[3];
        assert_eq!(
            (pods.verbs.as_str(), pods.granted.as_str(), pods.toggle),
            ("get, list, delete", "2 roles", Some(false))
        );
        let secrets = &access.lines[4];
        assert_eq!(secrets.granted, "ClusterRole operator through RoleBinding shop/web-operator");
        assert_eq!(secrets.mark, Some((Status::Warning, "Risky: reads secrets".to_string())));
        assert_eq!(access.lines[2].mark, Some((Status::Warning, "1 flagged".to_string())));
        assert_eq!(access.counts(), (2, 2));
    }

    #[test]
    fn a_header_sorts_the_scopes_and_what_is_under_each() {
        let mut access = loaded();
        access.update(Event::Namespace("shop".into()), None);
        access.update(Event::Name("web".into()), None);
        let unsorted = ["Cluster-wide", "ClusterRole gone", "Namespace shop", "pods", "secrets"];
        assert_eq!(labels(&access), unsorted);
        // The selection is on a line, not on a place.
        access.update(Event::Step(1), None);
        access.update(Event::Step(3), None);
        assert_eq!(access.selected_line().map(|line| line.label.as_str()), Some("pods"));
        // By resource, descending: the scopes turn around, and under
        // each what it grants.
        access.update(Event::Sort(0), None);
        assert_eq!(access.sort, Some(Sort { column: 0, descending: false }));
        assert_eq!(labels(&access), unsorted, "it was in that order already");
        access.update(Event::Sort(0), None);
        assert_eq!(labels(&access), ["Namespace shop", "secrets", "pods", "Cluster-wide", "ClusterRole gone"]);
        assert_eq!(access.selected_line().map(|line| line.label.as_str()), Some("pods"));
        // By risk: what is flagged first; a line that opens keeps its
        // lines under it.
        access.update(Event::Sort(3), None);
        access.update(Event::Toggle(access.lines.iter().position(|line| line.label == "pods").unwrap()), None);
        let risk: Vec<(u8, &str, Option<&str>)> = access
            .lines
            .iter()
            .map(|line| (line.depth, line.label.as_str(), line.mark.as_ref().map(|mark| mark.1.as_str())))
            .collect();
        assert_eq!(
            risk,
            [
                (0, "Namespace shop", Some("1 flagged")),
                (1, "secrets", Some("Risky: reads secrets")),
                (1, "pods", None),
                (2, "operator", None),
                (2, "view", None),
                (0, "Cluster-wide", None),
                (1, "ClusterRole gone", Some("Role not found")),
            ]
        );
        // A third press: the order of the scopes again.
        access.update(Event::Sort(3), None);
        access.update(Event::Sort(3), None);
        assert_eq!(access.sort, None);
        assert_eq!(
            labels(&access),
            ["Cluster-wide", "ClusterRole gone", "Namespace shop", "pods", "view", "operator", "secrets"]
        );
    }

    #[test]
    fn lines_open_close_and_filter_and_the_selection_goes_to_the_role_or_binding() {
        let mut access = loaded();
        access.update(Event::Show(Subject::ServiceAccount { namespace: "shop".into(), name: "web".into() }), None);
        assert_eq!(access.check.namespace, "shop");
        // A resource several roles grant opens into them.
        access.update(Event::Toggle(3), None);
        assert_eq!(
            labels(&access),
            ["Cluster-wide", "ClusterRole gone", "Namespace shop", "pods", "view", "operator", "secrets"]
        );
        assert_eq!(access.lines[4].granted, "through RoleBinding shop/web-view");
        assert_eq!(access.selected_position(), Some(3));
        assert_eq!(access.update(Event::OpenRole, None), Effect::None, "two roles: which one is not said");
        access.update(Event::Step(2), None);
        let Effect::Open(role) = access.update(Event::OpenRole, None) else { panic!() };
        assert_eq!(role.label(), "ClusterRole operator");
        let Effect::Open(binding) = access.update(Event::OpenBinding, None) else { panic!() };
        assert_eq!(binding.label(), "RoleBinding shop/web-operator");
        // A scope closes.
        // A scope closes when it is pressed.
        access.update(Event::Select(2), None);
        assert_eq!(labels(&access), ["Cluster-wide", "ClusterRole gone", "Namespace shop"]);
        // The filter shows what matches, under its scope, open.
        access.update(Event::Filter("secret".into()), None);
        assert_eq!(labels(&access), ["Namespace shop", "secrets"]);
        assert_eq!(access.counts(), (1, 2));
        // A line that was opened stays open under the filter.
        access.update(Event::Filter("view".into()), None);
        assert_eq!(labels(&access), ["Namespace shop", "pods", "view", "operator"]);
        access.update(Event::Filter("nothing-like-it".into()), None);
        assert!(access.lines.is_empty());
        // A dangling binding is reached by its binding only.
        access.update(Event::Filter("ghost".into()), None);
        access.update(Event::Select(1), None);
        assert_eq!(access.update(Event::OpenRole, None), Effect::None);
        assert!(matches!(access.update(Event::OpenBinding, None), Effect::Open(_)));
    }

    #[test]
    fn the_question_goes_to_the_server_and_its_answer_names_the_roles_found() {
        let mut access = loaded();
        access.update(Event::Show(Subject::ServiceAccount { namespace: "shop".into(), name: "web".into() }), None);
        assert!(!access.can_ask(), "nothing to ask about yet");
        access.update(Event::Resource("pods".into()), None);
        access.update(Event::Verb("delete"), None);
        let Effect::Review(run, Some(who), query) = access.update(Event::Ask, None) else { panic!() };
        assert_eq!(who.user, "system:serviceaccount:shop:web");
        assert_eq!(query.sentence(), "delete pods in shop");
        assert!(access.check.asking);
        // An answer to an earlier question is not shown.
        access.update(Event::Answered(run - 1, Ok(Verdict::default())), None);
        assert!(access.check.answer.is_none());
        let verdict = Verdict { allowed: true, reason: "RBAC: allowed".into(), ..Verdict::default() };
        access.update(Event::Answered(run, Ok(verdict)), None);
        let answer = access.check.answer.clone().unwrap();
        assert_eq!(answer.subject, "Service account shop/web");
        assert_eq!(answer.granted, ["ClusterRole operator through RoleBinding shop/web-operator"]);
        assert!(answer.rbac_complete);
        // Changing the question takes the answer away.
        access.update(Event::CheckName("web-0".into()), None);
        assert!(access.check.answer.is_none());
        // A path is asked about as a path.
        access.update(Event::Resource("/healthz".into()), None);
        access.update(Event::Verb("get"), None);
        let Effect::Review(_, _, query) = access.update(Event::Ask, None) else { panic!() };
        assert_eq!(query.sentence(), "get /healthz");
    }

    #[test]
    fn a_user_and_a_group_are_typed_and_me_falls_back_to_what_the_server_reports() {
        let mut access = loaded();
        assert_eq!(access.update(Event::Kind(Kind::User), None), Effect::FocusName);
        access.update(Event::Typed("jane".into()), None);
        assert_eq!(access.subject(), Some(Subject::User("jane".into())));
        assert!(access.lines.is_empty(), "nothing names jane");
        access.update(Event::Kind(Kind::Group), None);
        assert_eq!(access.subject(), None);
        access.update(Event::Typed("devs".into()), None);
        assert_eq!(access.subject_label().as_deref(), Some("Group devs"));
        // Who one is could not be read: the server is asked for the rules
        // in a namespace instead.
        assert_eq!(access.update(Event::Kind(Kind::Me), None), Effect::OwnRules(1, "default".into()));
        assert!(access.reported());
        let own = OwnRules {
            rules: vec![Rule {
                groups: words(&[""]),
                resources: words(&["pods"]),
                verbs: words(&["get"]),
                ..Rule::default()
            }],
            incomplete: false,
            error: String::new(),
        };
        access.update(Event::OwnRules(1, "default".into(), Ok(own)), None);
        assert_eq!(labels(&access), ["Namespace default", "pods"]);
        assert_eq!(access.lines[1].granted, "Reported by the API server");
        assert_eq!(access.update(Event::Namespace("shop".into()), None), Effect::OwnRules(1, "shop".into()));
        // Asked about as oneself.
        access.update(Event::Resource("pods".into()), None);
        assert!(matches!(access.update(Event::Ask, None), Effect::Review(_, None, _)));
        // A disconnection forgets what was read.
        access.disconnected();
        assert!(access.snapshot.is_none() && access.lines.is_empty());
        assert_eq!(access.enter(true), Effect::Load(3));
    }
}
