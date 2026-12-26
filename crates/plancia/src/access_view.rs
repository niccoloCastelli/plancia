//! The Access view of a cluster: who is asked about, the question for
//! the API server with its answer, and the list of what the subject may
//! do, by scope and resource. Everything is drawn with `plancia-ui`
//! widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::access::Scope;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, detail, empty, font, input, widget};

use crate::access::{Access, Answer, Event, Kind, Line, LineKind, VERBS};
use crate::app::{App, ClusterTab, Message};
use crate::icons::{kind_icon, named, section_icon};
use crate::section::Section;

pub(crate) fn columns() -> Vec<Column> {
    vec![
        // Verbs and risk keep what they need; the resource and, above
        // all, what grants it share the rest of the width. The names a
        // grant is held to follow the resource, in its own cell.
        Column::new("Resource", ColumnWidth::Fill(1)).at_least(200.0),
        Column::new("Verbs", ColumnWidth::Fixed(204.0)),
        // What does not fit is whole in the cell's tooltip.
        Column::new("Granted by", ColumnWidth::Fill(3)).at_least(220.0),
        Column::new("Risk", ColumnWidth::Fixed(190.0)),
    ]
}

/// The id of the scrolling body of the list.
pub const ACCESS_ID: &str = "access-list";
/// The ids of the fields: the filter, the name of a user or a group (or
/// of a service account that is typed), and the resource of the question.
pub const FILTER_ID: &str = "access-filter";
pub const NAME_ID: &str = "access-name";
pub const RESOURCE_ID: &str = "access-resource";

/// The width of the words that open the question, "Can it" or "Can I".
const QUESTION_LABEL: f32 = 44.0;
/// The widths of the two pickers of a service account, the same before
/// the first choice and after it.
const ACCOUNT_NAMESPACE: f32 = 200.0;
const ACCOUNT_NAME: f32 = 260.0;
/// The width of the resource field of the question.
const QUESTION_RESOURCE: f32 = 240.0;

pub(crate) fn cells(line: &Line) -> Vec<Cell<'_>> {
    let (icon, kind) = match &line.kind {
        LineKind::Scope(Scope::Cluster) => (named("boxes"), "Cluster"),
        LineKind::Scope(Scope::Namespace(_)) => (kind_icon("Namespace"), "Namespace"),
        LineKind::Source => (kind_icon("Role"), line.role.as_ref().map_or("Role", |role| role.kind)),
        LineKind::Missing => (kind_icon("RoleBinding"), "Binding without its role"),
        LineKind::Entry => (None, ""),
    };
    let secondary = |value: &'_ str| -> Cell<'_> {
        if value.is_empty() { Cell::Empty } else { Cell::Secondary(Cow::Owned(value.to_string())) }
    };
    vec![
        Cell::Tree(TreeCell {
            depth: line.depth,
            toggle: line.toggle,
            icon,
            kind: Cow::Borrowed(kind),
            label: Cow::Borrowed(&line.label),
            // A grant that holds for a few named objects says which.
            aside: (!line.names.is_empty()).then(|| {
                let said = format!("Only the objects of these names: {}", line.names);
                (Cow::Owned(format!("only {}", line.names)), Cow::Owned(said))
            }),
            ..TreeCell::default()
        }),
        if line.verbs.is_empty() { Cell::Empty } else { Cell::Mono(Cow::Borrowed(&line.verbs)) },
        secondary(&line.granted),
        match &line.mark {
            Some((status, word)) => Cell::Status(*status, Cow::Borrowed(word)),
            None => Cell::Empty,
        },
    ]
}

/// A plain field of the view, as wide as it is told.
fn field<'a>(
    t: &'a plancia_ui::Theme,
    id: &'static str,
    placeholder: &str,
    value: &str,
    width: impl Into<Length>,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Option<Message>,
) -> Element<'a, Message> {
    text_input(placeholder, value)
        .id(id)
        .size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .width(width)
        .style(style::text_field(t))
        .on_input(on_input)
        .on_submit_maybe(on_submit)
        .into()
}

fn words<'a>(t: &'a plancia_ui::Theme, said: impl Into<String>, token: T) -> Element<'a, Message> {
    text(said.into()).size(UI).color(t.color(token)).wrapping(Wrapping::None).into()
}

impl App {
    /// The page of the Access view.
    pub(crate) fn access_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let model = &tab.access;
        let send = move |event| Message::Access(id, event);
        let line = model.selected_line();
        let (shown, total) = model.counts();
        let count = match (total, shown == total) {
            (0, _) => String::new(),
            (1, true) => "1 rule".to_string(),
            (total, true) => format!("{total} rules"),
            (total, false) => format!("{shown} of {total} rules"),
        };
        let filter = input::filter(t, "Filter by resource, verb or role", &model.filter, Some(FILTER_ID), Some("/"), {
            move |value| send(Event::Filter(value))
        });
        // Open role and Open binding show only while the current line
        // has one to go to: no button that can never be pressed.
        let mut opens = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if line.is_some_and(|line| line.role.is_some()) {
            let open = Some(send(Event::OpenRole));
            opens = opens.push(widget::labelled_button(t, kind_icon("Role"), "Open role", Btn::Secondary, open));
        }
        if line.is_some_and(|line| line.binding.is_some()) {
            let open = Some(send(Event::OpenBinding));
            let glyph = kind_icon("RoleBinding");
            opens = opens.push(widget::labelled_button(t, glyph, "Open binding", Btn::Secondary, open));
        }
        let connected = tab.session.is_some();
        let header = column![
            row![
                widget::title(t, Section::Access.label()),
                text(count).size(MONO).font(font::MONO).color(t.color(T::TextMuted)),
                Space::new().width(Length::Fill),
                container(filter).width(240),
                opens,
                widget::icon_button(
                    t,
                    Icon::Refresh,
                    "Read the roles and bindings again",
                    (connected && !model.loading).then(|| send(Event::Refresh)),
                ),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .height(CONTROL_HEIGHT),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ];
        let mut area = column![].spacing(SPACE_3);
        if let plancia_core::ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            area = area.push(widget::banner(t, Banner::Error, error.clone(), Some(retry)));
        }
        area = area.push(header).push(self.access_subject(tab)).push(self.access_question(tab));
        if let Some(answer) = &model.check.answer {
            area = area.push(access_answer(t, answer));
        } else if model.check.asking {
            area = area.push(widget::loading(t, "Asking the API server."));
        }
        area = area.push(widget::divider_h(t));
        // What could not be read, said once, above what was.
        if let Some(snapshot) = &model.snapshot
            && let Some((_, reason)) = snapshot.rbac.unread.first()
            && !model.reported()
        {
            let parts: Vec<&str> = snapshot.rbac.unread.iter().map(|(part, _)| part.label()).collect();
            let said = format!(
                "The {} could not be read, so this list may miss grants: {reason}. \
                 The question above is answered by the API server and is not affected.",
                parts.join(", the "),
            );
            area = area.push(widget::banner(t, Banner::Warning, said, None));
        }
        if model.reported() {
            let said = match &model.own {
                Some((namespace, Ok(rules))) if rules.incomplete => format!(
                    "These are your rules in {namespace} as the API server reports them, and it says the list is \
                     not complete."
                ),
                Some((namespace, Ok(_))) => format!(
                    "These are your rules in {namespace} as the API server reports them: the roles could not be \
                     read, so where each one comes from is not known."
                ),
                Some((_, Err(reason))) => reason.clone(),
                None => "Asking the API server for your rules.".to_string(),
            };
            let kind = if matches!(model.own, Some((_, Err(_)))) { Banner::Error } else { Banner::Info };
            area = area.push(widget::banner(t, kind, said, None));
        }
        let body = self.access_body(tab);
        container(area.push(body).width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// Who is asked about: the kind, then the pickers or the field that
    /// kind takes.
    fn access_subject<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let model = &tab.access;
        let send = move |event| Message::Access(id, event);
        let kinds = Kind::ALL.map(|kind| (kind.label(), model.kind() == kind, send(Event::Kind(kind))));
        let mut line = row![detail::segmented(t, kinds)].spacing(SPACE_2).align_y(Alignment::Center);
        let namespace_select = |model: &'a Access| {
            let chosen = Some(model.namespace.clone()).filter(|namespace| !namespace.is_empty());
            let options = model.account_namespaces.as_slice();
            input::select_sized(t, options, chosen, "namespace", ACCOUNT_NAMESPACE, move |name| {
                send(Event::Namespace(name))
            })
        };
        match model.kind() {
            Kind::ServiceAccount if !model.account_namespaces.is_empty() => {
                let name = Some(model.name.clone()).filter(|name| !name.is_empty());
                line = line.push(words(t, "in", T::TextSecondary)).push(namespace_select(model)).push(
                    input::select_sized(
                        t,
                        model.account_names.as_slice(),
                        name,
                        "service account",
                        ACCOUNT_NAME,
                        move |name| send(Event::Name(name)),
                    ),
                );
            }
            // The accounts are not known (yet, or they may not be
            // listed): namespace and name are typed.
            Kind::ServiceAccount => {
                line = line
                    .push(words(t, "in", T::TextSecondary))
                    .push(field(
                        t,
                        NAME_ID,
                        "namespace",
                        &model.namespace,
                        180,
                        move |v| send(Event::Namespace(v)),
                        None,
                    ))
                    .push(field(t, "access-account", "name", &model.name, 220, move |v| send(Event::Name(v)), None));
                if let Some(Err(reason)) = model.snapshot.as_ref().map(|snapshot| &snapshot.accounts) {
                    let note = widget::icon(t, Icon::TriangleAlert, ICON_SM, T::Warning);
                    let said = format!("The service accounts could not be listed, so type one: {reason}");
                    line = line.push(plancia_ui::tip::tip(t, note, widget::sentence(said)));
                }
            }
            Kind::User => {
                let placeholder = "user name, as the cluster knows it";
                let on = move |v| send(Event::Typed(v));
                line = line.push(field(t, NAME_ID, placeholder, &model.user, 320, on, Some(send(Event::Named))));
            }
            Kind::Group => {
                let placeholder = "group name, e.g. system:masters";
                let on = move |v| send(Event::Typed(v));
                line = line.push(field(t, NAME_ID, placeholder, &model.group, 320, on, Some(send(Event::Named))));
            }
            Kind::Me => match model.snapshot.as_ref().map(|snapshot| &snapshot.me) {
                Some(Ok(who)) => {
                    let groups =
                        if who.groups.is_empty() { String::new() } else { format!("in {}", who.groups.join(", ")) };
                    line = line
                        .push(text(who.user.clone()).size(MONO).font(font::MONO).color(t.color(T::Text)))
                        .push(words(t, groups, T::TextSecondary));
                }
                // Who one is is not known: the rules are asked for by
                // namespace.
                Some(Err(_)) => {
                    line = line.push(words(t, "rules in", T::TextSecondary));
                    line = line.push(match model.account_namespaces.is_empty() {
                        false => namespace_select(model),
                        true => field(
                            t,
                            NAME_ID,
                            "default",
                            &model.namespace,
                            180,
                            move |v| send(Event::Namespace(v)),
                            None,
                        ),
                    });
                }
                None => {}
            },
        }
        line.height(CONTROL_HEIGHT).into()
    }

    /// The one question for the API server.
    fn access_question<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let model = &tab.access;
        let send = move |event| Message::Access(id, event);
        let check = &model.check;
        let ask = model.can_ask().then(|| send(Event::Ask));
        let asks = if model.kind() == Kind::Me { "Can I" } else { "Can it" };
        // The label is as wide for "Can I" as for "Can it", so nothing
        // moves when Me is chosen.
        let label =
            container(text(asks).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)).wrapping(Wrapping::None))
                .width(QUESTION_LABEL);
        // Two halves that stay whole: a narrow view breaks the row
        // before "in", never between a word and its control.
        let what = row![
            label,
            input::select(t, &VERBS[..], Some(check.verb), move |verb| send(Event::Verb(verb))),
            field(
                t,
                RESOURCE_ID,
                "pods, pods/exec, deployments.apps, /healthz",
                &check.resource,
                QUESTION_RESOURCE,
                move |v| send(Event::Resource(v)),
                ask.clone(),
            ),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center)
        .height(CONTROL_HEIGHT);
        let place = row![
            words(t, "in", T::TextSecondary),
            field(
                t,
                "access-check-namespace",
                "the whole cluster",
                &check.namespace,
                150,
                move |v| send(Event::CheckNamespace(v)),
                ask.clone(),
            ),
            words(t, "named", T::TextSecondary),
            field(t, "access-check-name", "any", &check.name, 120, move |v| send(Event::CheckName(v)), ask.clone()),
            // The one accent control of the view.
            widget::text_button(t, "Check", Btn::Primary, ask),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center)
        .height(CONTROL_HEIGHT);
        row![what, place].spacing(SPACE_2).align_y(Alignment::Center).wrap().vertical_spacing(SPACE_2).into()
    }

    /// The list, or what stands in for it.
    fn access_body<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let model = &tab.access;
        let glyph = section_icon(Section::Access).unwrap_or(Icon::Info);
        if tab.session.is_none() {
            return widget::muted(t, "Waiting for the connection...");
        }
        if model.snapshot.is_none() {
            return widget::loading(t, "Reading the roles and bindings of the cluster.");
        }
        if !model.is_chosen() {
            let said = "Pick a service account, or type a user or a group, to see what the roles of this cluster \
                        let it do. Me is whoever your kubeconfig is to the cluster.";
            return empty::empty(t, glyph, "Whose access?", said, None);
        }
        if model.reported() && !matches!(model.own, Some((_, Ok(_)))) {
            return Space::new().into();
        }
        let who = model.subject_label().unwrap_or_default();
        if model.groups.is_empty() {
            let said = format!(
                "No binding names {who} or a group it is in, so RBAC lets it do nothing. Another authorizer of \
                 the cluster may still allow something: the question above asks the API server."
            );
            return empty::empty(t, glyph, "Nothing is granted", said, None);
        }
        if model.lines.is_empty() {
            let clear = widget::text_button(
                t,
                "Clear the filter",
                Btn::Secondary,
                Some(Message::Access(id, Event::Filter(String::new()))),
            );
            let said = format!("Nothing {who} is granted matches \"{}\".", model.filter.trim());
            return empty::empty(t, Icon::Search, "No match", said, Some(clear));
        }
        let grid = self.grids.get(crate::grid::GridId::Access);
        let selected = model.selected_position();
        let ring = self.shows_ring(crate::keys::TABLE);
        grid.on(Table::new(t, grid.columns(), model.lines.len(), move |position| {
            model.lines.get(position).map(cells).unwrap_or_default()
        }))
        .selected(selected)
        .focused(ring)
        .ring(selected.filter(|_| ring))
        .id(ACCESS_ID)
        .offset(model.offset)
        .on_scroll(move |offset, _| Message::Access(id, Event::Scrolled(offset)))
        .sort(model.sort)
        .on_sort(move |column| Message::Access(id, Event::Sort(column)))
        .on_select(move |position| Message::Access(id, Event::Select(position)))
        .on_toggle(move |position| Message::Access(id, Event::Toggle(position)))
        .view()
    }

    /// Keys while the list has focus: Up, Down, Home and End move the
    /// selection, Right and Left open and close a line (Space does
    /// either), Enter goes to the role of the line, or to its binding
    /// when it has no role, and opens or closes a line that groups
    /// others; the slash goes to the filter.
    pub(crate) fn key_in_access(&mut self, key: &iced::keyboard::Key) -> Task<Message> {
        use iced::keyboard::Key;
        use iced::keyboard::key::Named;
        let Some(tab) = self.active_tab() else { return Task::none() };
        let id = tab.id;
        let line = tab.access.selected_line();
        let event = match key.as_ref() {
            Key::Named(Named::ArrowDown) => Event::Step(1),
            Key::Named(Named::ArrowUp) => Event::Step(-1),
            Key::Named(Named::Home) => Event::Step(i32::MIN / 2),
            Key::Named(Named::End) => Event::Step(i32::MAX / 2),
            Key::Named(Named::ArrowRight) => Event::Fold(true),
            Key::Named(Named::ArrowLeft) => Event::Fold(false),
            Key::Named(Named::Space) => match line.and_then(|line| line.toggle) {
                Some(open) => Event::Fold(!open),
                None => return Task::none(),
            },
            Key::Named(Named::Enter) => match line {
                Some(line) if line.role.is_some() => Event::OpenRole,
                Some(line) if line.binding.is_some() => Event::OpenBinding,
                Some(line) if line.toggle.is_some() => Event::Fold(!line.toggle.unwrap_or(false)),
                _ => return Task::none(),
            },
            Key::Character("/") => return iced::widget::operation::focus(FILTER_ID),
            _ => return Task::none(),
        };
        self.shell.focus.used_keyboard();
        self.update(Message::Access(id, event))
    }
}

/// What the API server answered, in a sentence, with its reason and the
/// roles Plancia found for it.
fn access_answer<'a>(t: &'a plancia_ui::Theme, answer: &'a Answer) -> Element<'a, Message> {
    let asked = answer.query.sentence();
    let (status, word, said) = match &answer.verdict {
        Ok(verdict) if verdict.allowed => (Status::Ok, "Allowed", format!("{} can {asked}.", answer.subject)),
        Ok(_) => (Status::Error, "Denied", format!("{} cannot {asked}.", answer.subject)),
        Err(_) => (Status::Unknown, "Not answered", format!("Whether {} can {asked} is not known.", answer.subject)),
    };
    // Each line under the answer, and whether it is one to stop at.
    let mut notes: Vec<(bool, String)> = Vec::new();
    // A few roles by name; the list below has them all.
    let granted = match answer.granted.as_slice() {
        [first, second, third, rest @ ..] if !rest.is_empty() => {
            format!("{first}, and by {second}, and by {third}, and by {} more", rest.len())
        }
        all => all.join(", and by "),
    };
    match &answer.verdict {
        Ok(verdict) => {
            if !verdict.reason.is_empty() {
                notes.push((false, format!("The API server says: {}", verdict.reason)));
            } else if !verdict.allowed {
                notes.push((
                    false,
                    match verdict.denied {
                        true => "An authorizer of the cluster denies it; the API server gives no reason.",
                        false => "No authorizer of the cluster allows it; the API server gives no reason.",
                    }
                    .to_string(),
                ));
            }
            if !verdict.error.is_empty() {
                let said = format!("The authorizers reported a problem, so this may be wrong: {}", verdict.error);
                notes.push((true, said));
            }
            if !answer.granted.is_empty() && verdict.allowed {
                notes.push((false, format!("RBAC grants it by {granted}.")));
            } else if !answer.granted.is_empty() {
                // The server's word counts; what was read here disagrees.
                // The roles and the server disagree: that is worth a mark.
                notes.push((
                    true,
                    format!(
                        "The roles read here would grant it by {granted}: the API server's answer is the one that \
                         counts."
                    ),
                ));
            } else if verdict.allowed && answer.rbac_complete {
                notes.push((false, "No role of the cluster grants it: another authorizer allows it.".to_string()));
            }
        }
        Err(reason) => notes.push((false, widget::sentence(reason.clone()))),
    }
    // Allowed and Denied are both plain answers: the mark carries the
    // colour, the word is in the colour of text.
    let head = row![
        row![
            plancia_ui::status::mark(t, status),
            text(word).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)).wrapping(Wrapping::None),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
        text(said).size(UI).color(t.color(T::Text)),
    ]
    .spacing(SPACE_3)
    .align_y(Alignment::Center);
    let mut lines = column![head].spacing(SPACE_1);
    for (warns, note) in notes {
        let said = text(note).size(UI).color(t.color(T::TextSecondary));
        lines = lines.push(match warns {
            true => Element::from(
                row![plancia_ui::status::mark(t, Status::Warning), said].spacing(6).align_y(Alignment::Center),
            ),
            false => said.into(),
        });
    }
    lines.into()
}
