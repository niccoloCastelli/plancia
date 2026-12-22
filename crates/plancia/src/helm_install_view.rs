//! The page that installs a chart or upgrades a release, on screen: the
//! three steps (Chart, Values, Preview) under a header that leads back to
//! the releases, and a foot with the command Helm will be given and the
//! buttons that preview and run it.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use plancia_ui::detail;
use plancia_ui::form::Field as Labelled;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, code, font, input, widget};

use crate::app::{App, ClusterTab, Message, TabId, yaml_id};
use crate::helm::install::{Event, LoginForm, Plan, Preview, Shown, Step, What};
use crate::helm::{Event as HelmEvent, Helm};

/// The widest a field of the Chart step grows.
const FIELD_WIDTH: f32 = 480.0;
/// The widest the lists of the Chart step grow: the repositories and
/// the charts found in them.
const LIST_WIDTH: f32 = 760.0;
/// The width of the version beside the chart.
const VERSION_WIDTH: f32 = 200.0;
/// What typing in the user name and in the password of a login says.
type LoginTyped = (fn(String) -> Event, fn(plancia_core::prometheus::Secret) -> Event);

/// The fields of a login, for the keyboard and the tests.
pub const REPO_USER_ID: &str = "helm-repo-user";
pub const REPO_PASSWORD_ID: &str = "helm-repo-password";
pub const REGISTRY_USER_ID: &str = "helm-registry-user";
pub const REGISTRY_PASSWORD_ID: &str = "helm-registry-password";
/// How many charts of a search show.
pub(crate) const FOUND_SHOWN: usize = 40;
/// The room of the command at the foot: two lines of it.
const COMMAND_HEIGHT: f32 = 2.0 * COMMAND_LINE;
/// The height of a line of it.
const COMMAND_LINE: f32 = 16.0;

/// The columns of the charts found in the repositories.
pub(crate) fn chart_columns() -> Vec<plancia_ui::table::Column> {
    use plancia_ui::table::{Column, ColumnWidth};
    vec![
        Column::new("Chart", ColumnWidth::Fill(3)).at_least(120.0),
        Column::new("Newest", ColumnWidth::Fixed(96.0)),
        Column::new("Description", ColumnWidth::Fill(5)).at_least(120.0),
    ]
}

impl App {
    pub(crate) fn helm_plan_page<'a>(
        &'a self,
        tab: &'a ClusterTab,
        helm: &'a Helm,
        plan: &'a Plan,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let title = match &plan.what {
            What::Install => "Install a chart".to_string(),
            What::Upgrade(release) => format!("Upgrade {}", release.name),
        };
        // Numbered: these are steps in an order, not views of one thing.
        let step = |label: &'static str, which: Step| (label, plan.step == which, send(Event::Step(which)));
        let steps = detail::segmented(
            t,
            [step("1 Chart", Step::Chart), step("2 Values", Step::Values), step("3 Preview", Step::Preview)],
        );
        let header = column![
            row![
                widget::icon_button(t, Icon::ArrowLeft, "Back to the releases", Some(send(Event::Back))),
                widget::title(t, title),
                Space::new().width(Length::Fill),
                steps,
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ];
        let body: Element<'a, Message> = match plan.step {
            Step::Chart => self.plan_chart(id, plan),
            Step::Values => self.plan_values(id, plan),
            Step::Preview => self.plan_preview(id, plan),
        };
        // The foot: the command, or the one thing still missing, and the
        // buttons.
        let kubeconfig = self.catalog.get(&tab.context).map(|entry| entry.source.clone()).unwrap_or_default();
        let problem = plan.problem();
        let can = helm.helm.is_some() && !helm.running && !helm.protect.read_only && problem.is_none();
        let said: Element<'a, Message> = match &problem {
            Some(problem) => text(problem.clone()).size(UI).color(t.color(T::TextSecondary)).into(),
            None => {
                let command = plan.command(&kubeconfig, &tab.context);
                let copy =
                    widget::icon_button(t, Icon::Copy, "Copy the command", Some(send(Event::Copy(command.clone()))));
                let line = text(command)
                    .size(MONO)
                    .font(font::MONO)
                    .color(t.color(T::TextSecondary))
                    .line_height(iced::Pixels(COMMAND_LINE))
                    .wrapping(Wrapping::Word);
                // Two whole lines, broken at spaces; the copy has it all.
                row![container(line).width(Length::Fill).max_height(COMMAND_HEIGHT).clip(true), copy]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center)
                    .into()
            }
        };
        let run_icon = helm.running.then_some(Icon::LoaderCircle);
        let mut foot = row![container(said).width(Length::Fill)].spacing(SPACE_2).align_y(Alignment::Center);
        // Until the last step the way on is Next; the preview is asked
        // for by arriving there.
        if plan.step != Step::Preview {
            foot = foot.push(widget::text_button(t, "Next", Btn::Secondary, Some(send(Event::Next))));
        }
        let run = widget::labelled_button(t, run_icon, plan.verb(), Btn::Primary, can.then(|| send(Event::Run)));
        // Disabled, it says what is missing where the pointer is too.
        foot = foot.push(match &problem {
            Some(problem) => plancia_ui::tip::tip(t, run, problem.clone()),
            None => run,
        });
        let mut page = column![header, container(body).height(Length::Fill)].spacing(SPACE_3);
        if let Some(failure) = &plan.failure {
            let said = format!("{} failed. Helm said: {}", plan.verb(), failure.trim());
            page = page.push(widget::banner(t, Banner::Error, said, None));
        }
        page = page.push(widget::divider_h(t)).push(foot);
        container(page.width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: SPACE_3, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// The Chart step: the chart and its version, the repositories and
    /// the search in them, the release, and how Helm goes about it. It
    /// is laid out as every form is: a label above its field.
    fn plan_chart<'a>(&'a self, id: TabId, plan: &'a Plan) -> Element<'a, Message> {
        use plancia_ui::form::{self, Field};
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let chart = input::text_field(
            t,
            "repository/chart, oci://registry/chart, a folder or an archive",
            &plan.chart,
            move |value| send(Event::Chart(value)),
            Some(send(Event::ChartGiven)),
        );
        // The versions of a chart of a repository are a list to pick
        // from; anything else has its version typed.
        let versions = plan.versions();
        let version: Element<'a, Message> = if versions.is_empty() {
            container(input::text_field(t, "the newest", &plan.version, move |value| send(Event::Version(value)), None))
                .width(200)
                .into()
        } else {
            let chosen = versions.iter().find(|version| **version == plan.version.trim()).cloned();
            input::select_sized(t, versions.to_vec(), chosen, "the newest", 200.0, move |version| {
                send(Event::Version(version))
            })
        };
        let mut chart = Field::new("Name or address", chart);
        if matches!(plan.what, What::Upgrade(_)) {
            chart =
                chart.help(t, "Helm does not record where a chart came from: give the chart as helm upgrade takes it.");
        }
        // Side by side, so that the step fits a window of the usual size.
        let source = form::section(
            t,
            "Chart",
            [container(
                row![chart.view(t), container(Field::new("Version", version).view(t)).width(VERSION_WIDTH)]
                    .spacing(SPACE_4),
            )
            .max_width(FIELD_WIDTH + SPACE_4 + VERSION_WIDTH)
            .into()],
        );
        let repositories = form::section(
            t,
            "Repositories",
            [container(self.plan_repositories(id, plan)).max_width(LIST_WIDTH).into()],
        );
        let registries = form::section(
            t,
            "Registry logins",
            [container(self.plan_registries(id, plan)).max_width(LIST_WIDTH).into()],
        );
        let search = form::section(
            t,
            "Charts in the repositories",
            [container(self.plan_search(id, plan)).max_width(LIST_WIDTH).into()],
        );

        let release = match &plan.what {
            What::Install => {
                let name =
                    input::text_field(t, "a name for the release", &plan.name, move |v| send(Event::Name(v)), None);
                let namespace =
                    input::text_field(t, "namespace", &plan.namespace, move |v| send(Event::Namespace(v)), None);
                let create = widget::checkbox(
                    t,
                    "Create the namespace if the cluster has none of this name",
                    plan.options.create_namespace,
                    Some(send(Event::CreateNamespace(!plan.options.create_namespace))),
                );
                let pair = container(
                    row![Field::new("Name", name).view(t), Field::new("Namespace", namespace).view(t)].spacing(SPACE_4),
                )
                .max_width(FIELD_WIDTH);
                form::section(t, "Release", [pair.into(), create])
            }
            What::Upgrade(release) => {
                let fact = |label: &'static str, value: String| {
                    Field::new(label, text(value).size(UI).color(t.color(T::Text))).view(t)
                };
                form::section(
                    t,
                    "Release",
                    [
                        fact("Name", release.name.clone()),
                        fact("Namespace", release.namespace.clone()),
                        fact(
                            "Now",
                            format!("{} {}, revision {}", release.chart, release.chart_version, release.revision),
                        ),
                    ],
                )
            }
        };
        let options = form::section(
            t,
            "Options",
            [column![
                widget::checkbox(
                    t,
                    "Run the chart's hooks",
                    !plan.options.no_hooks,
                    Some(send(Event::RunHooks(plan.options.no_hooks)))
                ),
                widget::checkbox(
                    t,
                    "Wait until what is installed is ready",
                    plan.options.wait,
                    Some(send(Event::Wait(!plan.options.wait)))
                ),
            ]
            .spacing(SPACE_1)
            .into()],
        );
        let body = form::body([source, repositories, search, registries, release, options]);
        scrollable(container(body).padding(Padding { top: SPACE_2, bottom: SPACE_4, left: 0.0, right: SPACE_4 }))
            .direction(plancia_ui::scroll::vertical())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::scroll(t))
            .into()
    }

    /// The repositories the user has added to Helm, with the ways to add
    /// one, to forget one and to fetch what they hold now.
    fn plan_repositories<'a>(&'a self, id: TabId, plan: &'a Plan) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let idle = !plan.repo_busy;
        let mut content = column![].spacing(SPACE_2);
        match &plan.repos {
            None => content = content.push(widget::muted(t, "Reading the repositories...")),
            Some(Err(error)) => content = content.push(widget::banner(t, Banner::Error, error.clone(), None)),
            Some(Ok(repos)) if repos.is_empty() => {
                content = content.push(widget::muted(
                    t,
                    "Helm has no repositories yet. Add one, or give an oci:// reference, a folder or an archive above.",
                ));
            }
            Some(Ok(repos)) => {
                for repo in repos {
                    // The bin stands right after what it removes, and asks first.
                    let forget = widget::icon_button(
                        t,
                        Icon::Trash2,
                        format!("Remove {} from Helm's repositories", repo.name),
                        idle.then(|| send(Event::RemoveRepo(repo.name.clone()))),
                    );
                    let mut line = row![
                        text(repo.name.as_str()).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
                        text(repo.url.as_str())
                            .size(MONO)
                            .font(font::MONO)
                            .color(t.color(T::TextSecondary))
                            .wrapping(Wrapping::None),
                    ]
                    .spacing(SPACE_3)
                    .align_y(Alignment::Center);
                    // A repository Plancia keeps the login of says so.
                    let kept = plan.access.repositories.iter().find(|login| login.name == repo.name);
                    if let Some(login) = kept {
                        line = line.push(self.kept_login(&login.username));
                    }
                    line = line.push(forget);
                    let changing = plan.repo_login.as_ref().filter(|form| form.name == repo.name);
                    // The same form gives a login to a repository that
                    // has none, and another to one that has.
                    if changing.is_none() {
                        let change = Event::ChangeLogin(plancia_core::HelmKind::Repository, repo.name.clone());
                        let label = if kept.is_some() { "Change login" } else { "Add login" };
                        line = line.push(widget::text_button(t, label, Btn::Ghost, Some(send(change))));
                    }
                    content = content.push(line);
                    // Another login for it, typed under its line.
                    if let Some(form) = changing {
                        let keep = (!form.username.trim().is_empty()).then(|| send(Event::KeepLogin));
                        content = content.push(self.helm_login_fields(
                            id,
                            form,
                            ("User name", "Password or token"),
                            (REPO_USER_ID, REPO_PASSWORD_ID),
                            (Event::RepoUser, Event::RepoPassword),
                            keep.clone(),
                        ));
                        content = content.push(
                            row![
                                widget::text_button(t, "Save login", Btn::Secondary, keep),
                                widget::text_button(t, "Cancel", Btn::Ghost, Some(send(Event::ChangeCancel))),
                            ]
                            .spacing(SPACE_2)
                            .align_y(Alignment::Center),
                        );
                    }
                }
            }
        }
        match &plan.repo_form {
            Some(form) => {
                let ready = idle && !form.name.trim().is_empty() && !form.url.trim().is_empty();
                let add = ready.then(|| send(Event::AddRepo));
                let name_field = input::text_field(t, "name", &form.name, move |v| send(Event::RepoName(v)), None);
                let url_field = input::text_field(
                    t,
                    "https://charts.example.com",
                    &form.url,
                    move |v| send(Event::RepoUrl(v)),
                    add.clone(),
                );
                content = content.push(
                    row![
                        container(Labelled::new("Name", name_field).view(t)).width(160),
                        container(Labelled::new("Address", url_field).view(t)).max_width(FIELD_WIDTH),
                    ]
                    .spacing(SPACE_2),
                );
                // The login, for a repository that wants one.
                content = content.push(self.helm_login_fields(
                    id,
                    form,
                    ("User name (optional)", "Password or token (optional)"),
                    (REPO_USER_ID, REPO_PASSWORD_ID),
                    (Event::RepoUser, Event::RepoPassword),
                    add.clone(),
                ));
                content = content.push(widget::muted(t, self.login_kept_note()));
                // The one filled button of the page is Install.
                content = content.push(
                    row![
                        widget::text_button(t, "Add", Btn::Secondary, add),
                        widget::text_button(t, "Cancel", Btn::Ghost, Some(send(Event::RepoForm(false)))),
                    ]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center),
                );
            }
            None => {
                let has_repos = matches!(&plan.repos, Some(Ok(repos)) if !repos.is_empty());
                let mut buttons = row![widget::labelled_button(
                    t,
                    Some(Icon::Plus),
                    "Add a repository",
                    Btn::Secondary,
                    idle.then(|| send(Event::RepoForm(true)))
                )]
                .spacing(SPACE_2)
                .align_y(Alignment::Center);
                if has_repos {
                    buttons = buttons.push(widget::labelled_button(
                        t,
                        Some(if idle { Icon::Refresh } else { Icon::LoaderCircle }),
                        "Update",
                        Btn::Secondary,
                        idle.then(|| send(Event::UpdateRepos)),
                    ));
                }
                content = content.push(buttons);
            }
        }
        match &plan.repo_said {
            Some(Ok(said)) if !said.is_empty() => content = content.push(widget::muted(t, said.clone())),
            Some(Err(said)) => content = content.push(widget::banner(t, Banner::Error, said.clone(), None)),
            _ => {}
        }
        content.into()
    }

    /// The mark of a repository or a registry whose login Plancia keeps:
    /// a lock and the user name, never the password.
    fn kept_login<'a>(&'a self, username: &str) -> Element<'a, Message> {
        let t = self.theme();
        row![
            widget::icon(t, Icon::Lock, 14.0, T::TextSecondary),
            text(format!("Signed in as {username}"))
                .size(UI_SMALL)
                .color(t.color(T::TextSecondary))
                .wrapping(Wrapping::None),
        ]
        .spacing(SPACE_1)
        .align_y(Alignment::Center)
        .into()
    }

    /// Where a login typed here is kept, and who does not have it.
    pub(crate) fn login_kept_note(&self) -> &'static str {
        match &self.logins_place {
            plancia_core::vault::Place::File(_) => {
                "The login is kept in logins.toml beside Plancia's settings, in a file only you can read. The helm \
                 command in a terminal does not have it."
            }
            _ => "The login is kept in the system keyring. The helm command in a terminal does not have it.",
        }
    }

    /// The user name and the password of a login being typed, with the
    /// eye that shows the password.
    fn helm_login_fields<'a>(
        &'a self,
        id: TabId,
        form: &'a LoginForm,
        labels: (&'static str, &'static str),
        ids: (&'static str, &'static str),
        typed: LoginTyped,
        submit: Option<Message>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let field = |id: &'static str, value: &'a str| {
            text_input("", value)
                .id(id)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .style(style::text_field(t))
                .on_submit_maybe(submit.clone())
        };
        let (user, password) = typed;
        let user_field = field(ids.0, &form.username).on_input(move |v| send(user(v)));
        let password_field = field(ids.1, form.password.expose())
            .secure(!form.revealed)
            .on_input(move |v| send(password(plancia_core::prometheus::Secret::new(v))));
        let (glyph, tip) = match form.revealed {
            false => (Icon::Eye, "Show the password"),
            true => (Icon::EyeOff, "Hide the password"),
        };
        row![
            container(Labelled::new(labels.0, user_field).view(t)).width(240),
            container(Labelled::new(labels.1, password_field).view(t)).width(240),
            widget::icon_button(t, glyph, tip, Some(send(Event::Reveal(!form.revealed)))),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::End)
        .into()
    }

    /// The logins of the registries charts are pulled from (`oci://`):
    /// Helm has no list of registries, so the ones here are those
    /// Plancia keeps a login for.
    fn plan_registries<'a>(&'a self, id: TabId, plan: &'a Plan) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let mut content = column![].spacing(SPACE_2);
        if plan.access.registries.is_empty() && plan.registry_form.is_none() {
            content = content.push(widget::muted(
                t,
                "A chart given as oci://registry/chart is pulled from a registry. One that wants a login gets it \
                 from here.",
            ));
        }
        for login in &plan.access.registries {
            let forget = widget::icon_button(
                t,
                Icon::Trash2,
                format!("Remove the login for {}", login.name),
                Some(send(Event::ForgetRegistry(login.name.clone()))),
            );
            let mut line = row![
                text(login.name.as_str()).size(MONO).font(font::MONO).color(t.color(T::Text)),
                self.kept_login(&login.username),
                forget,
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
            if plan.registry_form.as_ref().is_none_or(|form| form.name != login.name) {
                let change = Event::ChangeLogin(plancia_core::HelmKind::Registry, login.name.clone());
                line = line.push(widget::text_button(t, "Change login", Btn::Ghost, Some(send(change))));
            }
            content = content.push(line);
        }
        match &plan.registry_form {
            Some(form) => {
                let host = plancia_core::registry_host(&form.name);
                let ready = !host.is_empty() && !form.username.trim().is_empty();
                let keep = ready.then(|| send(Event::KeepRegistry));
                let host_field = input::text_field(
                    t,
                    "registry.example.com",
                    &form.name,
                    move |v| send(Event::RegistryHost(v)),
                    keep.clone(),
                );
                content = content.push(container(Labelled::new("Registry", host_field).view(t)).max_width(FIELD_WIDTH));
                content = content.push(self.helm_login_fields(
                    id,
                    form,
                    ("User name", "Password or token"),
                    (REGISTRY_USER_ID, REGISTRY_PASSWORD_ID),
                    (Event::RegistryUser, Event::RegistryPassword),
                    keep.clone(),
                ));
                content = content.push(widget::muted(t, self.login_kept_note()));
                content = content.push(
                    row![
                        widget::text_button(t, "Save login", Btn::Secondary, keep),
                        widget::text_button(t, "Cancel", Btn::Ghost, Some(send(Event::RegistryForm(false)))),
                    ]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center),
                );
            }
            None => {
                content = content.push(widget::labelled_button(
                    t,
                    Some(Icon::Plus),
                    "Add a registry login",
                    Btn::Secondary,
                    Some(send(Event::RegistryForm(true))),
                ));
            }
        }
        content.into()
    }

    /// The search in the repositories: a press on a chart gives it to
    /// the Chart field, at its newest version.
    fn plan_search<'a>(&'a self, id: TabId, plan: &'a Plan) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let field =
            input::filter(t, "Search the repositories", &plan.search, None, None, move |v| send(Event::Search(v)));
        let mut content = column![container(field).width(320)].spacing(SPACE_2);
        match &plan.found {
            None => content = content.push(widget::muted(t, "Searching...")),
            Some(Err(error)) => content = content.push(widget::banner(t, Banner::Error, error.clone(), None)),
            Some(Ok(found)) if found.is_empty() => {
                let said = match &plan.repos {
                    Some(Ok(repos)) if repos.is_empty() => "No repositories to search.",
                    _ if plan.search.trim().is_empty() => "The repositories hold no charts. Update may fetch them.",
                    _ => "No chart matches.",
                };
                content = content.push(widget::muted(t, said));
            }
            Some(Ok(found)) => {
                // The version here is the newest the repository has,
                // whichever is chosen above.
                let grid = self.grids.get(crate::grid::GridId::HelmCharts);
                let shown = found.len().min(FOUND_SHOWN);
                let rows = iced::widget::responsive(move |size| {
                    use plancia_ui::table::Edge;
                    // What the check's slot and the row's padding leave.
                    let inner = size.width - 2.0 * SPACE_2 - ICON_SM - SPACE_3;
                    let columns = grid.columns();
                    let widths = crate::grid::bounded(columns, inner, SPACE_3);
                    let room = |column| crate::grid::room(columns, column, inner, SPACE_3);
                    let mut head = row![Space::new().width(ICON_SM)].spacing(SPACE_3).align_y(Alignment::Center);
                    for (index, (column, width)) in columns.iter().zip(&widths).enumerate() {
                        let title = container(widget::table_header(t, column.title.as_str())).center_y(Length::Fill);
                        head = head.push(grid.header(t, title, index, *width, Edge::Right, room(index)));
                    }
                    let mut rows = column![
                        container(head)
                            .height(TABLE_HEADER_HEIGHT)
                            .align_y(Alignment::Center)
                            .padding(Padding::from([0.0, SPACE_2])),
                        widget::divider_h(t),
                    ]
                    .spacing(0);
                    for (at, chart) in found.iter().take(FOUND_SHOWN).enumerate() {
                        // The chart in the field above wears a check, not
                        // the colour of a selection.
                        let chosen = chart.name == plan.chart.trim();
                        let mark: Element<'a, Message> = match chosen {
                            true => widget::icon(t, Icon::Check, ICON_SM, T::Text),
                            false => Space::new().width(ICON_SM).into(),
                        };
                        let cell =
                            |content: iced::widget::Text<'a>, width: f32| container(content).width(width).clip(true);
                        let line = row![
                            mark,
                            cell(
                                text(chart.name.as_str())
                                    .size(UI)
                                    .font(if chosen { font::UI_SEMIBOLD } else { font::UI_MEDIUM })
                                    .color(t.color(T::Text))
                                    .wrapping(Wrapping::None),
                                widths[0]
                            ),
                            cell(
                                text(chart.version.as_str())
                                    .size(MONO)
                                    .font(font::MONO)
                                    .color(t.color(T::TextSecondary))
                                    .wrapping(Wrapping::None),
                                widths[1]
                            ),
                            cell(
                                text(chart.description.as_str())
                                    .size(UI_SMALL)
                                    .color(t.color(T::TextSecondary))
                                    .wrapping(Wrapping::None),
                                widths[2]
                            ),
                        ]
                        .spacing(SPACE_3)
                        .align_y(Alignment::Center);
                        rows = rows.push(
                            button(container(line).center_y(Length::Fill).clip(true))
                                .height(ROW_HEIGHT)
                                .width(Length::Fill)
                                .padding(Padding::from([0.0, SPACE_2]))
                                .style(style::table_row(t, false))
                                .on_press(send(Event::Pick(at))),
                        );
                    }
                    grid.tracked(rows, |column| (Edge::Right, room(column)))
                });
                // As tall as its header and its rows: the page scrolls,
                // so the list cannot take what is left.
                let rows = container(rows).height(TABLE_HEADER_HEIGHT + BORDER_WIDTH + shown as f32 * ROW_HEIGHT);
                content = content.push(rows);
                if found.len() > FOUND_SHOWN {
                    let more = format!("{} more. Search to narrow them down.", found.len() - FOUND_SHOWN);
                    content = content.push(widget::muted(t, more));
                }
            }
        }
        content.into()
    }

    /// The Values step: the editor of the values the user supplies, or
    /// the ones the chart comes with, to read and to copy from.
    fn plan_values<'a>(&'a self, id: TabId, plan: &'a Plan) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let which = detail::segmented(
            t,
            [
                ("Yours", !plan.theirs, send(Event::Theirs(false))),
                ("The chart's", plan.theirs, send(Event::Theirs(true))),
            ],
        );
        let said = if plan.theirs {
            "The values the chart comes with. Yours override them key by key."
        } else {
            "Only what differs from the chart's own values needs to be here."
        };
        let mut bar = row![which, widget::muted(t, said), Space::new().width(Length::Fill)]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
        let body: Element<'a, Message> = if !plan.theirs {
            plancia_ui::editor::view(t, &plan.values, move |event| send(Event::Values(event)))
        } else {
            match &plan.defaults {
                _ if plan.chart.trim().is_empty() => widget::muted(t, "Give the chart first, in the Chart step."),
                None => widget::loading(t, "Reading the chart's values."),
                Some(Err(error)) => widget::banner(
                    t,
                    Banner::Error,
                    format!("The chart's values could not be read. Helm said: {error}"),
                    None,
                ),
                Some(Ok(doc)) => {
                    bar = bar.push(widget::icon_button(
                        t,
                        Icon::Copy,
                        "Copy the chart's values",
                        Some(send(Event::Copy(doc.source()))),
                    ));
                    self.plan_code(id, doc, plan.offset)
                }
            }
        };
        column![bar, container(body).height(Length::Fill)].spacing(SPACE_3).height(Length::Fill).into()
    }

    /// A read-only YAML of the page.
    fn plan_code<'a>(&'a self, id: TabId, doc: &'a code::CodeDoc, offset: f32) -> Element<'a, Message> {
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        code::code_view(
            self.theme(),
            doc,
            "yaml",
            yaml_id(),
            offset,
            move |action| send(Event::Code(action)),
            move |line| send(Event::Fold(line)),
            move |offset| send(Event::Scrolled(offset)),
            move |pixels| send(Event::Wheel(pixels)),
        )
    }

    /// The Preview step: what Helm would make of the page.
    fn plan_preview<'a>(&'a self, id: TabId, plan: &'a Plan) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Helm(id, HelmEvent::Plan(event));
        let again = |label: &'static str| {
            let ready = plan.problem().is_none() && !plan.previewing;
            widget::text_button(t, label, Btn::Secondary, ready.then(|| send(Event::Preview)))
        };
        let preview: &'a Preview = match &plan.preview {
            _ if plan.previewing => return widget::loading(t, "Helm is rendering the chart."),
            None => {
                let said = "Helm renders the chart with the values, without changing anything in the cluster: \
                            the computed values, the manifest and the hooks show here.";
                return column![widget::muted(t, said), again("Preview")].spacing(SPACE_3).into();
            }
            Some(Err(error)) => {
                let said = format!("The chart could not be rendered. Helm said: {}", error.trim());
                return column![widget::banner(t, Banner::Error, said, Some(again("Try again")))].into();
            }
            Some(Ok(preview)) => preview,
        };
        let upgrade = matches!(plan.what, What::Upgrade(_));
        let shown = |label: &'static str, which: Shown| (label, plan.shown == which, send(Event::Shown(which)));
        let hooks = &preview.release.hooks;
        let tabs = detail::segmented(
            t,
            [shown("Computed values", Shown::Values), shown("Manifest", Shown::Manifest), shown("Hooks", Shown::Hooks)],
        );
        let rendered = &preview.release;
        let what = format!("{} {}", rendered.chart, rendered.chart_version);
        let bar = row![
            tabs,
            text(what).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
            widget::muted(
                t,
                match hooks.len() {
                    0 => "no hooks".to_string(),
                    1 => "1 hook".to_string(),
                    count => format!("{count} hooks"),
                }
            ),
            Space::new().width(Length::Fill)
        ]
        .spacing(SPACE_3)
        .align_y(Alignment::Center);
        let mut head = column![bar].spacing(SPACE_2);
        if preview.stale {
            let said = "The chart, the release or the values changed since this preview.";
            head = head.push(widget::banner(t, Banner::Warning, said, Some(again("Preview again"))));
        }
        let scrolled = |body: Element<'a, Message>| -> Element<'a, Message> {
            scrollable(container(body).padding(Padding { top: 0.0, bottom: SPACE_4, left: 0.0, right: SPACE_4 }))
                .direction(plancia_ui::scroll::vertical())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(style::scroll(t))
                .into()
        };
        let body: Element<'a, Message> = match plan.shown {
            Shown::Values => {
                let said = if upgrade {
                    "The values the chart would compute with, against the ones the release computes with now."
                } else {
                    "The values the chart would compute with, against the ones it comes with."
                };
                scrolled(column![widget::muted(t, said), self.diff_view(&preview.values)].spacing(SPACE_2).into())
            }
            Shown::Manifest if upgrade => {
                let said = "What would change in the manifest of the release.";
                scrolled(column![widget::muted(t, said), self.diff_view(&preview.changes)].spacing(SPACE_2).into())
            }
            Shown::Manifest => self.plan_code(id, &preview.manifest, plan.offset),
            Shown::Hooks => scrolled(self.hooks_list(hooks, plan.options.no_hooks, false)),
        };
        column![head, container(body).height(Length::Fill)].spacing(SPACE_3).height(Length::Fill).into()
    }

    /// The hooks of a chart or of a release: what each is, when it
    /// runs, and how its last run ended when `ran` says to show it.
    pub(crate) fn hooks_list<'a>(
        &'a self,
        hooks: &'a [plancia_helm::Hook],
        off: bool,
        ran: bool,
    ) -> Element<'a, Message> {
        let t = self.theme();
        if hooks.is_empty() {
            return widget::muted(t, "The chart has no hooks.");
        }
        let mut list = column![].spacing(SPACE_2);
        if off {
            let said = "Hooks are turned off in the Chart step: none of these would run.";
            list = list.push(widget::banner(t, Banner::Info, said, None));
        }
        let mut ordered: Vec<&plancia_helm::Hook> = hooks.iter().collect();
        ordered.sort_by(|a, b| (a.when(), a.weight, &a.name).cmp(&(b.when(), b.weight, &b.name)));
        for hook in ordered {
            let mut title = row![
                widget::icon(
                    t,
                    crate::icons::icon_of(&hook.kind, false).unwrap_or(Icon::Info),
                    ICON_MD,
                    T::TextSecondary
                ),
                text(hook.name.as_str()).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
                text(hook.kind.as_str()).size(UI_SMALL).color(t.color(T::TextSecondary)),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
            if ran && !hook.last_phase.is_empty() {
                let state = match hook.last_phase.as_str() {
                    "Succeeded" => plancia_ui::Status::Ok,
                    "Failed" => plancia_ui::Status::Error,
                    "Running" => plancia_ui::Status::Progress,
                    _ => plancia_ui::Status::Unknown,
                };
                title = title.push(plancia_ui::status::status(t, state, hook.last_phase.clone()));
            }
            let mut facts = format!("Runs at {}", hook.when());
            if hook.weight != 0 {
                facts.push_str(&format!(", weight {}", hook.weight));
            }
            if !hook.delete_policies.is_empty() {
                facts.push_str(&format!(". Deleted on {}", hook.delete_policies.join(", ")));
            }
            list = list.push(column![title, widget::muted(t, facts)].spacing(2));
        }
        list.into()
    }
}
