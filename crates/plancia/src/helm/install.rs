//! Installing a chart and upgrading a release: one page of the Helm
//! section, in three steps.
//!
//! *Chart* says what to install and where: a chart of a repository the
//! user has added to Helm, found by searching them, or anything else
//! `helm install` takes (an `oci://` reference, a folder, an archive, a
//! URL), its version, the release's name and namespace, and whether the
//! hooks run and Helm waits. *Values* is the editor of the values the
//! user supplies, beside the ones the chart comes with. *Preview* is what
//! Helm would make of it, rendered without touching the cluster: the
//! computed values against the chart's own (for an upgrade, against the
//! ones the release computes with now), the manifest, and the hooks.
//!
//! Everything Helm knows is asked of the `helm` command ([`Job`]); the
//! page itself changes nothing until Install or Upgrade is pressed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::widget::text_editor;
use plancia_core::prometheus::Secret;
use plancia_core::{HelmKind, HelmLogin};
use plancia_helm::cli::{self, Access, Action as CliAction, Found, Options, Repo, Target};
use plancia_helm::{DiffLine, Release};
use plancia_ui::code::CodeDoc;
use plancia_ui::editor::{self, Editor};

/// How many unchanged lines show around a change in the preview.
const CONTEXT: usize = 3;

/// What the page is for.
#[derive(Debug, Clone)]
pub enum What {
    Install,
    /// Upgrade this release: its newest revision.
    Upgrade(Arc<Release>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Chart,
    Values,
    Preview,
}

/// What of the preview shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Values,
    Manifest,
    Hooks,
}

/// What Helm would make of the page as it was when the preview was asked.
#[derive(Debug)]
pub struct Preview {
    pub release: Release,
    /// The computed values, against the chart's own or, for an upgrade,
    /// against the ones the release computes with now.
    pub values: Vec<DiffLine>,
    /// For an upgrade: the manifest against the release's.
    pub changes: Vec<DiffLine>,
    /// The rendered manifest.
    pub manifest: CodeDoc,
    /// The page changed since.
    pub stale: bool,
}

impl Preview {
    /// What Helm rendered, set against what there is: the chart's own
    /// values for an install, the release as it is (`current`) for an
    /// upgrade.
    pub fn of(release: Release, current: Option<&Release>) -> Self {
        let computed = plancia_helm::to_yaml(&plancia_helm::merged(&release.defaults, &release.values));
        let (before, changes) = match current {
            None => (plancia_helm::to_yaml(&release.defaults), Vec::new()),
            Some(current) => (
                plancia_helm::to_yaml(&plancia_helm::merged(&current.defaults, &current.values)),
                plancia_helm::diff(&current.manifest, &release.manifest, CONTEXT),
            ),
        };
        let manifest = CodeDoc::new(&release.manifest);
        Self { values: plancia_helm::diff(&before, &computed, CONTEXT), changes, manifest, release, stale: false }
    }
}

/// Something to ask of the `helm` command. None of these changes a
/// cluster; adding, removing and updating repositories change the user's
/// own Helm configuration, as the same commands in a terminal would.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    Repos,
    Search(String),
    Versions(String),
    /// Add a repository under a name, with the login it wants if it
    /// wants one.
    AddRepo(String, String, Option<HelmLogin>),
    RemoveRepo(String),
    UpdateRepos,
    /// The values a chart comes with: the chart and its version.
    Defaults(String, String),
    /// Render without installing. The number says which state of the
    /// page was asked about; the release is the one an upgrade starts
    /// from, to set the rendering against.
    Preview(u64, CliAction, Target, Option<Arc<Release>>),
}

#[derive(Debug, Clone)]
pub enum Event {
    Step(Step),
    /// The step after the one that shows.
    Next,
    Chart(String),
    /// Enter in the chart field: read its versions, if it is of a
    /// repository.
    ChartGiven,
    Version(String),
    Name(String),
    Namespace(String),
    RunHooks(bool),
    Wait(bool),
    CreateNamespace(bool),
    Values(editor::Event),
    Search(String),
    Found(String, Result<Vec<Found>, String>),
    /// A chart of the search was pressed.
    Pick(usize),
    Versions(String, Result<Vec<String>, String>),
    Repos(Result<Vec<Repo>, String>),
    /// Open or close the form that adds a repository.
    RepoForm(bool),
    RepoName(String),
    RepoUrl(String),
    /// The login of the repository being added, for one that wants one.
    RepoUser(String),
    RepoPassword(Secret),
    /// Show the password that is being typed, or hide it again.
    Reveal(bool),
    /// Open or close the form that keeps the login of a registry.
    RegistryForm(bool),
    RegistryHost(String),
    RegistryUser(String),
    RegistryPassword(Secret),
    KeepRegistry,
    ForgetRegistry(String),
    /// Type another login for a repository or a registry that has one:
    /// a password that ran out, a user that changed.
    ChangeLogin(HelmKind, String),
    /// Close the form of a repository's other login.
    ChangeCancel,
    /// Keep the other login of a repository.
    KeepLogin,
    AddRepo,
    RemoveRepo(String),
    UpdateRepos,
    RepoDone(Result<String, String>),
    /// Show the values the chart comes with, or the user's.
    Theirs(bool),
    Defaults(String, String, Result<String, String>),
    Preview,
    Previewed(u64, Result<super::Handoff<Preview>, String>),
    Shown(Shown),
    Code(text_editor::Action),
    Fold(usize),
    Scrolled(f32),
    Wheel(f32),
    Copy(String),
    /// Install, or upgrade.
    Run,
    /// Leave the page.
    Back,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect {
    None,
    Copy(String),
    Scroll(f32),
    Editor(editor::Effect),
    Jobs(Vec<Job>),
    /// A login for Helm is to be kept or forgotten, and Helm asked
    /// these afterwards.
    Login(Change, Vec<Job>),
    /// Install or upgrade, with these values.
    Run,
    Close,
}

/// A change to the logins Plancia keeps for Helm.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Keep(HelmKind, HelmLogin),
    Forget(HelmKind, String),
}

/// A login while it is typed: of a repository being added (`name` and
/// `url`), or of a registry (`name` is its host).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoginForm {
    pub name: String,
    pub url: String,
    pub username: String,
    pub password: Secret,
    /// The password shows as typed.
    pub revealed: bool,
}

impl LoginForm {
    /// The login typed, if one was: a user name is what makes one.
    fn login(&self, name: &str) -> Option<HelmLogin> {
        let username = self.username.trim();
        (!username.is_empty()).then(|| HelmLogin {
            name: name.to_string(),
            username: username.to_string(),
            password: self.password.clone(),
        })
    }
}

#[derive(Debug)]
pub struct Plan {
    pub what: What,
    pub step: Step,
    /// The chart as `helm install` takes it.
    pub chart: String,
    pub version: String,
    pub name: String,
    pub namespace: String,
    pub options: Options,
    pub values: Box<Editor>,
    /// The repositories the user has added to Helm; `None` while read.
    pub repos: Option<Result<Vec<Repo>, String>>,
    /// The name and the address of a repository being added, and its
    /// login if it wants one.
    pub repo_form: Option<LoginForm>,
    /// The login of a registry being typed.
    pub registry_form: Option<LoginForm>,
    /// Another login being typed for a repository that has one: `name`
    /// is the repository's.
    pub repo_login: Option<LoginForm>,
    /// The logins Plancia keeps for Helm, to say which repositories and
    /// registries have one. The app keeps this current.
    pub access: Access,
    /// What becomes of the logins when the command that runs has
    /// succeeded.
    pending: Option<Change>,
    /// A repository is being added, removed, or all are being updated.
    pub repo_busy: bool,
    /// What Helm said about that.
    pub repo_said: Option<Result<String, String>>,
    pub search: String,
    pub found: Option<Result<Vec<Found>, String>>,
    /// Every version of the chart, when it is of a repository, and the
    /// chart they are of.
    pub versions: Vec<String>,
    versions_of: String,
    /// The values step shows the chart's own values, not the editor.
    pub theirs: bool,
    /// The chart's own values, and the chart and version they are of.
    pub defaults: Option<Result<CodeDoc, String>>,
    defaults_of: (String, String),
    pub preview: Option<Result<Box<Preview>, String>>,
    pub previewing: bool,
    pub shown: Shown,
    pub offset: f32,
    /// What Helm said when the install or the upgrade failed.
    pub failure: Option<String>,
    /// Counts the changes to what a preview depends on.
    serial: u64,
    /// The values the page opened with.
    opened_with: String,
}

impl Plan {
    /// The page for a new release, in `namespace` unless the user says
    /// otherwise, and what to ask Helm first.
    pub fn install(namespace: &str) -> (Self, Vec<Job>) {
        let plan = Self::new(What::Install, String::new(), String::new(), String::new(), namespace.to_string(), "");
        (plan, vec![Job::Repos, Job::Search(String::new())])
    }

    /// The page that upgrades `release`. Helm does not record where a
    /// chart came from, so the chart's name is only a start: the
    /// reference is the user's to give, each time.
    pub fn upgrade(release: Arc<Release>) -> (Self, Vec<Job>) {
        let values = plancia_helm::to_yaml(&release.values);
        let (chart, version) = (release.chart.clone(), release.chart_version.clone());
        let (name, namespace) = (release.name.clone(), release.namespace.clone());
        let mut plan = Self::new(What::Upgrade(release), chart.clone(), version, name, namespace, &values);
        plan.search = chart.clone();
        (plan, vec![Job::Repos, Job::Search(chart)])
    }

    fn new(what: What, chart: String, version: String, name: String, namespace: String, values: &str) -> Self {
        Self {
            what,
            step: Step::Chart,
            chart,
            version,
            name,
            namespace,
            options: Options::default(),
            values: Box::new(Editor::with_assist(values, crate::assist::Yaml::plain())),
            repos: None,
            repo_form: None,
            registry_form: None,
            repo_login: None,
            access: Access::default(),
            pending: None,
            repo_busy: false,
            repo_said: None,
            search: String::new(),
            found: None,
            versions: Vec::new(),
            versions_of: String::new(),
            theirs: false,
            defaults: None,
            defaults_of: Default::default(),
            preview: None,
            previewing: false,
            shown: Shown::Values,
            offset: 0.0,
            failure: None,
            serial: 0,
            opened_with: values.to_string(),
        }
    }

    /// Whether leaving the page would lose values the user wrote.
    pub fn is_dirty(&self) -> bool {
        self.values.text().trim_end() != self.opened_with.trim_end()
    }

    /// Whether the Preview step has nothing current to show and could
    /// ask Helm for it.
    pub fn wants_preview(&self) -> bool {
        let current = matches!(&self.preview, Some(Ok(preview)) if !preview.stale);
        self.step == Step::Preview && !current && !self.previewing && self.problem().is_none()
    }

    pub fn is_install(&self) -> bool {
        matches!(self.what, What::Install)
    }

    /// The verb of the page: "Install" or "Upgrade".
    pub fn verb(&self) -> &'static str {
        if self.is_install() { "Install" } else { "Upgrade" }
    }

    /// The versions of the chart as it is written now, if they are known.
    pub fn versions(&self) -> &[String] {
        if self.versions_of == self.chart.trim() { &self.versions } else { &[] }
    }

    /// Why the page cannot be run or previewed yet, in a sentence.
    pub fn problem(&self) -> Option<String> {
        if self.chart.trim().is_empty() {
            return Some("Give the chart to install.".to_string());
        }
        if let Some(problem) = cli::name_problem(self.name.trim()) {
            return Some(problem.to_string());
        }
        if self.namespace.trim().is_empty() {
            return Some("Give the namespace of the release.".to_string());
        }
        self.values.has_errors().then(|| "The values are not valid YAML.".to_string())
    }

    /// The release the page is about, as the `helm` command addresses it.
    pub fn target(&self, kubeconfig: &Path, context: &str) -> Target {
        Target {
            name: self.name.trim().to_string(),
            namespace: self.namespace.trim().to_string(),
            kubeconfig: kubeconfig.to_path_buf(),
            context: context.to_string(),
        }
    }

    /// The command of the page, with its values in the file at `values`.
    pub fn action(&self, values: PathBuf) -> CliAction {
        let (chart, version, options) = (self.chart.trim().to_string(), self.version.trim().to_string(), self.options);
        match self.what {
            What::Install => CliAction::Install { chart, version, values, options },
            What::Upgrade(_) => CliAction::Upgrade { chart, version, values, options },
        }
    }

    /// The command as the foot of the page shows it.
    pub fn command(&self, kubeconfig: &Path, context: &str) -> String {
        cli::shown_line(&self.action(PathBuf::from("values")), &self.target(kubeconfig, context))
    }

    /// What a preview depends on changed.
    fn touched(&mut self) {
        self.serial += 1;
        self.failure = None;
        if let Some(Ok(preview)) = &mut self.preview {
            preview.stale = true;
        }
    }

    /// Read the chart's own values when they are wanted and not the ones
    /// of the chart as it is written now.
    fn want_defaults(&mut self) -> Vec<Job> {
        let wanted = (self.chart.trim().to_string(), self.version.trim().to_string());
        if wanted.0.is_empty() || (self.defaults.is_some() && self.defaults_of == wanted) {
            return Vec::new();
        }
        self.defaults = None;
        self.defaults_of = wanted.clone();
        vec![Job::Defaults(wanted.0, wanted.1)]
    }

    /// The logins Plancia keeps for Helm, of one kind.
    fn access_of(&self, kind: HelmKind) -> &Vec<HelmLogin> {
        match kind {
            HelmKind::Repository => &self.access.repositories,
            HelmKind::Registry => &self.access.registries,
        }
    }

    /// Ask for the versions of the chart, if it is of a repository and
    /// they are not known.
    fn want_versions(&mut self) -> Vec<Job> {
        let chart = self.chart.trim().to_string();
        if !cli::in_repository(&chart) || self.versions_of == chart {
            return Vec::new();
        }
        vec![Job::Versions(chart)]
    }

    /// Ask Helm to render the page as it is. `values` is the file the
    /// values were written to.
    pub fn preview_job(&mut self, values: PathBuf, kubeconfig: &Path, context: &str) -> Job {
        self.previewing = true;
        self.step = Step::Preview;
        Job::Preview(self.serial, self.action(values), self.target(kubeconfig, context), self.current())
    }

    pub fn update(&mut self, event: Event) -> Effect {
        match event {
            Event::Next => {
                let next = match self.step {
                    Step::Chart => Step::Values,
                    Step::Values | Step::Preview => Step::Preview,
                };
                return self.update(Event::Step(next));
            }
            Event::Step(step) => {
                self.step = step;
                self.offset = 0.0;
                if step == Step::Values && self.theirs {
                    return Effect::Jobs(self.want_defaults());
                }
            }
            Event::Chart(chart) => {
                self.chart = chart;
                self.touched();
            }
            Event::ChartGiven => return Effect::Jobs(self.want_versions()),
            Event::Version(version) => {
                self.version = version;
                self.touched();
            }
            Event::Name(name) => {
                if self.is_install() {
                    self.name = name;
                    self.touched();
                }
            }
            Event::Namespace(namespace) => {
                if self.is_install() {
                    self.namespace = namespace;
                    self.touched();
                }
            }
            Event::RunHooks(run) => {
                self.options.no_hooks = !run;
                self.touched();
            }
            Event::Wait(wait) => self.options.wait = wait,
            Event::CreateNamespace(create) => self.options.create_namespace = create,
            Event::Values(event) => {
                let outcome = self.values.update(event);
                if outcome.edited {
                    self.touched();
                }
                if outcome.save {
                    return Effect::Run;
                }
                return Effect::Editor(outcome.effect);
            }
            Event::Search(text) => {
                self.search = text;
                return Effect::Jobs(vec![Job::Search(self.search.clone())]);
            }
            Event::Found(text, found) => {
                // An answer to an older search is not shown.
                if text == self.search {
                    self.found = Some(found);
                }
            }
            Event::Pick(at) => {
                let Some(Ok(found)) = &self.found else { return Effect::None };
                let Some(found) = found.get(at) else { return Effect::None };
                self.chart = found.name.clone();
                self.version = found.version.clone();
                if self.is_install() && self.name.trim().is_empty() {
                    self.name = found.name.rsplit('/').next().unwrap_or_default().to_string();
                }
                self.touched();
                return Effect::Jobs(self.want_versions());
            }
            Event::Versions(chart, versions) => {
                if let Ok(versions) = versions {
                    self.versions = versions;
                    self.versions_of = chart;
                }
            }
            Event::Repos(repos) => self.repos = Some(repos),
            Event::RepoForm(open) => {
                self.repo_form = open.then(Default::default);
                self.repo_said = None;
                if open {
                    self.registry_form = None;
                    self.repo_login = None;
                }
            }
            Event::RepoName(name) => {
                if let Some(form) = &mut self.repo_form {
                    form.name = name;
                }
            }
            Event::RepoUrl(url) => {
                if let Some(form) = &mut self.repo_form {
                    form.url = url;
                }
            }
            Event::RepoUser(username) => {
                if let Some(form) = self.repo_login.as_mut().or(self.repo_form.as_mut()) {
                    form.username = username;
                }
            }
            Event::RepoPassword(password) => {
                if let Some(form) = self.repo_login.as_mut().or(self.repo_form.as_mut()) {
                    form.password = password;
                }
            }
            Event::Reveal(shown) => {
                let forms = [&mut self.repo_login, &mut self.repo_form, &mut self.registry_form];
                if let Some(form) = forms.into_iter().flatten().next() {
                    form.revealed = shown;
                }
            }
            Event::RegistryForm(open) => {
                self.registry_form = open.then(Default::default);
                if open {
                    self.repo_form = None;
                    self.repo_login = None;
                }
            }
            // One form at a time: the one that opens closes the others.
            // The password is typed again; only the user name is known.
            Event::ChangeLogin(kind, name) => {
                let username = self.access_of(kind).iter().find(|login| login.name == name).map(|l| l.username.clone());
                let form = LoginForm { name, username: username.unwrap_or_default(), ..LoginForm::default() };
                (self.repo_form, self.repo_login, self.registry_form) = match kind {
                    HelmKind::Repository => (None, Some(form), None),
                    HelmKind::Registry => (None, None, Some(form)),
                };
            }
            Event::ChangeCancel => self.repo_login = None,
            Event::KeepLogin => {
                let Some(form) = &self.repo_login else { return Effect::None };
                let Some(login) = form.login(&form.name) else { return Effect::None };
                self.repo_login = None;
                self.repo_said = None;
                // What the repository holds may be read with it now.
                self.versions_of.clear();
                return Effect::Login(Change::Keep(HelmKind::Repository, login), self.want_versions());
            }
            Event::RegistryHost(host) => {
                if let Some(form) = &mut self.registry_form {
                    form.name = host;
                }
            }
            Event::RegistryUser(username) => {
                if let Some(form) = &mut self.registry_form {
                    form.username = username;
                }
            }
            Event::RegistryPassword(password) => {
                if let Some(form) = &mut self.registry_form {
                    form.password = password;
                }
            }
            Event::KeepRegistry => {
                let Some(form) = &self.registry_form else { return Effect::None };
                let host = plancia_core::registry_host(&form.name);
                let Some(login) = form.login(&host).filter(|_| !host.is_empty()) else { return Effect::None };
                self.registry_form = None;
                // The values of a chart of that registry may be read now.
                return Effect::Login(Change::Keep(HelmKind::Registry, login), self.want_defaults());
            }
            Event::ForgetRegistry(host) => {
                return Effect::Login(Change::Forget(HelmKind::Registry, host), Vec::new());
            }
            Event::AddRepo => {
                let Some(form) = &self.repo_form else { return Effect::None };
                let (name, url) = (form.name.trim().to_string(), form.url.trim().to_string());
                if name.is_empty() || url.is_empty() || self.repo_busy {
                    return Effect::None;
                }
                let login = form.login(&name);
                self.repo_busy = true;
                self.pending = login.clone().map(|login| Change::Keep(HelmKind::Repository, login));
                return Effect::Jobs(vec![Job::AddRepo(name, url, login)]);
            }
            Event::RemoveRepo(name) => {
                if !self.repo_busy {
                    self.repo_busy = true;
                    // Its login, if Plancia keeps one, goes with it.
                    self.pending =
                        self.access.knows_repository(&name).then(|| Change::Forget(HelmKind::Repository, name.clone()));
                    return Effect::Jobs(vec![Job::RemoveRepo(name)]);
                }
            }
            Event::UpdateRepos => {
                if !self.repo_busy {
                    self.repo_busy = true;
                    return Effect::Jobs(vec![Job::UpdateRepos]);
                }
            }
            Event::RepoDone(said) => {
                self.repo_busy = false;
                let change = self.pending.take().filter(|_| said.is_ok());
                if said.is_ok() {
                    self.repo_form = None;
                }
                // What Helm prints at length is a line here.
                self.repo_said = Some(match said {
                    Ok(said) => Ok(said.lines().last().unwrap_or_default().to_string()),
                    Err(said) => Err(said),
                });
                // The versions may be others now.
                self.versions_of.clear();
                let mut jobs = vec![Job::Repos, Job::Search(self.search.clone())];
                jobs.extend(self.want_versions());
                return match change {
                    Some(change) => Effect::Login(change, jobs),
                    None => Effect::Jobs(jobs),
                };
            }
            Event::Theirs(theirs) => {
                self.theirs = theirs;
                self.offset = 0.0;
                if theirs {
                    return Effect::Jobs(self.want_defaults());
                }
            }
            Event::Defaults(chart, version, read) => {
                if self.defaults_of == (chart, version) {
                    self.defaults = Some(read.map(|text| {
                        let mut doc = CodeDoc::default();
                        doc.set_source(&text);
                        doc
                    }));
                }
            }
            // The values go to a file first: the section does that.
            Event::Preview | Event::Run => {}
            Event::Previewed(serial, rendered) => {
                self.previewing = false;
                let stale = serial != self.serial;
                self.preview = match rendered.map(|made| made.take()) {
                    Ok(Some(mut preview)) => {
                        preview.stale = stale;
                        Some(Ok(Box::new(preview)))
                    }
                    // Taken already: the event was heard twice.
                    Ok(None) => self.preview.take(),
                    Err(said) => Some(Err(said)),
                };
            }
            Event::Shown(shown) => {
                self.shown = shown;
                self.offset = 0.0;
            }
            Event::Code(action) => {
                if let Some(pixels) = plancia_ui::code::scroll_delta(&action) {
                    return Effect::Scroll(pixels);
                }
                if let Some(doc) = self.doc() {
                    doc.perform(action);
                }
            }
            Event::Fold(line) => {
                if let Some(doc) = self.doc() {
                    doc.toggle(line);
                }
            }
            Event::Scrolled(offset) => self.offset = offset,
            Event::Wheel(pixels) => return Effect::Scroll(pixels),
            Event::Copy(text) => return Effect::Copy(text),
            Event::Back => return Effect::Close,
        }
        Effect::None
    }

    /// The read-only code that shows: the chart's values, or the
    /// manifest of the preview.
    fn doc(&mut self) -> Option<&mut CodeDoc> {
        match self.step {
            Step::Values => self.defaults.as_mut()?.as_mut().ok(),
            Step::Preview => self.preview.as_mut()?.as_mut().ok().map(|preview| &mut preview.manifest),
            Step::Chart => None,
        }
    }

    /// What Helm rendered, set against what there is: the chart's own
    /// values for an install, the release as it is for an upgrade.
    /// The release an upgrade starts from; none for an install.
    pub fn current(&self) -> Option<Arc<Release>> {
        match &self.what {
            What::Install => None,
            What::Upgrade(current) => Some(current.clone()),
        }
    }
}

/// Ask `helm` one thing for the page, and say what it answered as the
/// event the page hears.
///
/// `access` is lent to the commands that fetch from a repository or a
/// registry: the logins Plancia keeps for them.
pub async fn answer(helm: PathBuf, job: Job, access: Access) -> Event {
    match job {
        Job::Repos => Event::Repos(cli::repos(&helm).await),
        Job::Search(text) => {
            let found = cli::search(&helm, &text).await;
            Event::Found(text, found)
        }
        Job::Versions(chart) => {
            let versions = cli::versions(&helm, &chart).await;
            Event::Versions(chart, versions)
        }
        Job::AddRepo(name, url, login) => Event::RepoDone(cli::add_repo(&helm, &name, &url, login.as_ref()).await),
        Job::RemoveRepo(name) => Event::RepoDone(cli::remove_repo(&helm, &name).await),
        Job::UpdateRepos => Event::RepoDone(cli::update_repos(&helm, &access).await),
        Job::Defaults(chart, version) => {
            let read = cli::show_values(&helm, &chart, &version, &access).await;
            Event::Defaults(chart, version, read)
        }
        Job::Preview(serial, action, target, current) => {
            let rendered = cli::preview(&helm, &action, &target, &access).await;
            // The values were in a file of their own.
            if let CliAction::Upgrade { values, .. } | CliAction::Install { values, .. } = &action {
                let _ = std::fs::remove_file(values);
            }
            // What the page shows of it is made here, away from the
            // window: a big chart's manifest takes a moment to lay out.
            let shown = match rendered {
                Ok(release) => tokio::task::spawn_blocking(move || Preview::of(release, current.as_deref()))
                    .await
                    .map_err(|error| format!("the rendering could not be read: {error}")),
                Err(said) => Err(said),
            };
            Event::Previewed(serial, shown.map(super::Handoff::new))
        }
    }
}
