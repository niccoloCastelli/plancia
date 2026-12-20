//! The Port forwards view of a cluster: every forward saved for it or
//! running, with how it stands, and what can be done with the selected
//! one. Also the controls of a port in the side panel of a pod or a
//! Service, and the dialog that edits a forward. Everything is drawn
//! with `plancia-ui` widgets.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::forward::{Scheme, Target};
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, chrome, detail, empty, font, form, widget};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::forwards::{Ask, Draft, Entry, Event, State};
use crate::icons::{action, named};

static COLUMNS: std::sync::OnceLock<Vec<Column>> = std::sync::OnceLock::new();

fn columns() -> Vec<Column> {
    vec![
        Column::new("Name", ColumnWidth::Fill(2)).at_least(100.0),
        Column::new("Target", ColumnWidth::Fill(3)).at_least(140.0),
        Column::new("Port", ColumnWidth::Fixed(56.0)).right(),
        Column::new("Local address", ColumnWidth::Fixed(132.0)),
        Column::new("Status", ColumnWidth::Fixed(96.0)),
        Column::new("On connect", ColumnWidth::Fixed(92.0)),
        // What does not fit is whole in the cell's tooltip.
        Column::new("Detail", ColumnWidth::Fill(6)).at_least(100.0),
    ]
}

/// The id of the scrolling body of the list of port-forwards.
pub const FORWARDS_ID: &str = "port-forwards";
/// The ids of the fields of the edit dialog.
pub const LABEL_ID: &str = "forward-label";
pub const LOCAL_ID: &str = "forward-local";

/// How a forward stands, in the vocabulary of every screen.
pub fn forward_status(state: &State) -> Status {
    match state {
        State::Stopped => Status::Inactive,
        State::Starting => Status::Progress,
        State::Active { .. } => Status::Ok,
        State::Retrying { .. } => Status::Warning,
        State::Failed(_) => Status::Error,
    }
}

/// What the Detail column says: the pod a Service is reached through,
/// or why the forward waits or failed.
fn detail_of(entry: &Entry) -> String {
    match &entry.state {
        State::Active { pod } if *pod != entry.spec.target.name => format!("Through pod {pod}"),
        State::Retrying { reason, attempt } => widget::sentence(format!("{reason}; trying again (attempt {attempt})")),
        State::Failed(reason) => widget::sentence(reason.clone()),
        _ => String::new(),
    }
}

fn cells(entry: &Entry) -> Vec<Cell<'_>> {
    let spec = &entry.spec;
    let starts = match (entry.saved, spec.autostart) {
        (false, _) => "Not saved",
        (true, true) => "Starts",
        (true, false) => "Manual",
    };
    let target = &spec.target;
    vec![
        Cell::Text(Cow::Borrowed(entry.name())),
        Cell::Text(Cow::Owned(format!("{} {}/{}", target.kind.word(), target.namespace, target.name))),
        Cell::Number(Cow::Owned(spec.port.to_string())),
        match entry.address() {
            Some(address) => Cell::Mono(Cow::Owned(address)),
            None => Cell::Secondary(Cow::Borrowed("Any free port")),
        },
        Cell::Status(forward_status(&entry.state), Cow::Borrowed(entry.state.word())),
        Cell::Secondary(Cow::Borrowed(starts)),
        Cell::Secondary(Cow::Owned(detail_of(entry))),
    ]
}

impl App {
    /// The page of the Port forwards view.
    pub(crate) fn forwards_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let model = &tab.forwards;
        let running = model.running().count();
        let count = match (model.entries.len(), running) {
            (0, _) => String::new(),
            (total, 0) => total.to_string(),
            (total, running) => format!("{running} of {total} running"),
        };
        let header = column![
            row![
                widget::title(t, "Port forwards"),
                text(count).size(MONO).font(font::MONO).color(t.color(T::TextMuted)),
                Space::new().width(Length::Fill),
                self.forward_actions(id, model.selected_entry(), model.is_connected()),
            ]
            .spacing(SPACE_3)
            .align_y(Alignment::Center)
            .height(CONTROL_HEIGHT),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ];
        let mut area = column![].spacing(SPACE_3);
        if let plancia_core::ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            area = area.push(widget::banner(t, style::Banner::Error, error.clone(), Some(retry)));
        }
        area = area.push(header);
        let body: Element<'a, Message> = if model.entries.is_empty() {
            let said = "Forward a port from the side panel of a pod or of a Service. A forward that is saved \
                        starts by itself each time the cluster connects.";
            empty::empty(t, named(action::FORWARD).unwrap_or(Icon::Info), "No port forwards", said, None)
        } else {
            let columns: &'static [Column] = COLUMNS.get_or_init(columns);
            let selected = model.selected_position();
            let ring = self.shows_ring(crate::keys::TABLE);
            Table::new(t, columns, model.entries.len(), move |position| {
                model.entries.get(position).map(cells).unwrap_or_default()
            })
            .selected(selected)
            .focused(ring)
            .ring(selected.filter(|_| ring))
            .id(FORWARDS_ID)
            .on_select(move |position| Message::Forwards(id, Event::Select(position)))
            .view()
        };
        container(area.push(body).width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// What can be done with the selected forward: the buttons at the
    /// right of the header. Without a selection they show disabled, so
    /// the header does not jump when a row is pressed.
    fn forward_actions<'a>(&'a self, id: TabId, entry: Option<&'a Entry>, connected: bool) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Forwards(id, event);
        let on = |event: fn(u64) -> Event| entry.map(|entry| send(event(entry.id)));
        let running = entry.is_some_and(|entry| entry.state.is_running());
        let toggle = if running {
            widget::labelled_button(t, named(action::STOP), "Stop", Btn::Secondary, on(Event::Stop))
        } else {
            let start = on(Event::Start).filter(|_| connected);
            widget::labelled_button(t, named(action::START), "Start", Btn::Secondary, start)
        };
        let open = on(Event::Open).filter(|_| entry.is_some_and(|entry| entry.url().is_some()));
        let copy = on(Event::Copy).filter(|_| entry.is_some_and(|entry| entry.address().is_some()));
        let mut actions = row![
            toggle,
            widget::labelled_button(t, named(action::OPEN_EXTERNALLY), "Open in browser", Btn::Secondary, open),
            widget::labelled_button(t, named(action::COPY), "Copy address", Btn::Secondary, copy),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        if entry.is_some_and(|entry| !entry.saved) {
            let save = widget::labelled_button(t, named(action::SAVE), "Save", Btn::Secondary, on(Event::Save));
            actions = actions.push(save);
        }
        actions
            .push(widget::labelled_button(t, named(action::EDIT), "Edit", Btn::Secondary, on(Event::Edit)))
            .push(widget::text_button(t, "Delete", Btn::Danger, on(Event::Delete)))
            .into()
    }

    /// The control of one port in the side panel of a pod or a Service:
    /// a way to forward it, or, while it is forwarded, its local address
    /// with what can be done with it. Returns the control and what the
    /// row's copy button copies.
    pub(crate) fn port_control<'a>(
        &'a self,
        tab: &'a ClusterTab,
        target: &Target,
        port: u16,
        protocol: &str,
    ) -> (Element<'a, Message>, Option<Message>) {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Forwards(id, event);
        let entry = tab.forwards.find(target, port).filter(|entry| entry.state != State::Stopped);
        let Some(entry) = entry else {
            let forward = Message::Browse(id, crate::browser::Action::Forward(port));
            // Only TCP can be carried.
            let ready = protocol == "TCP" && tab.forwards.is_connected();
            return (widget::text_button(t, "Forward", Btn::Secondary, ready.then_some(forward)), None);
        };
        let entry_id = entry.id;
        let stop = widget::icon_button(t, Icon::Square, "Stop forwarding", Some(send(Event::Stop(entry_id))));
        let (Some(address), true) = (entry.address(), entry.state.is_running()) else {
            // It could not start: say so, with a way to try again.
            let again = widget::icon_button(t, Icon::RotateCw, "Try again", Some(send(Event::Start(entry_id))));
            let said = plancia_ui::status::status(t, forward_status(&entry.state), entry.state.word());
            let said = plancia_ui::tip::tip(t, said, detail_of(entry));
            return (row![said, again].spacing(SPACE_2).align_y(Alignment::Center).into(), None);
        };
        let mut control = row![
            plancia_ui::status::mark(t, forward_status(&entry.state)),
            text(address.clone()).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::None),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        let open = entry.url().map(|_| send(Event::Open(entry_id)));
        control = control.push(widget::icon_button(t, Icon::ExternalLink, "Open in browser", open));
        control = control.push(stop);
        if !entry.saved {
            let save = Some(send(Event::Save(entry_id)));
            control = control.push(widget::labelled_button(t, named(action::SAVE), "Save", Btn::Ghost, save));
        }
        (control.into(), Some(Message::Browse(id, crate::browser::Action::Copy(address))))
    }

    /// The dialog of the port-forwards: the one that edits a forward, or
    /// the question before a saved one is deleted.
    pub(crate) fn forwards_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Forwards(id, event);
        let ring = |position| self.dialog_ring(position).then_some(position);
        Some(match tab.forwards.ask.as_ref()? {
            Ask::Delete { ask, .. } => plancia_ui::confirm::confirm(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                send(Event::Cancel),
                send(Event::Confirm),
            ),
            Ask::Edit(draft) => self.forward_edit_dialog(id, draft),
        })
    }

    fn forward_edit_dialog<'a>(&'a self, id: TabId, draft: &'a Draft) -> Element<'a, Message> {
        let t = self.theme();
        let send = move |event| Message::Forwards(id, event);
        let field = |field_id: &'static str, placeholder: &str, value: &str, on_input: fn(String) -> Event| {
            text_input(placeholder, value)
                .id(field_id)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .style(style::text_field(t))
                .on_input(move |value| send(on_input(value)))
                .on_submit(send(Event::Confirm))
        };
        let port = draft.local_port();
        let mut local =
            form::Field::new("Local port", field(LOCAL_ID, "any free", &draft.local, Event::Local).width(96)).help(
                t,
                "Leave empty to take any free port each time it starts. A port given here is the only one tried: \
                 when it is taken, the forward fails and says so.",
            );
        if let Err(problem) = port {
            local = local.note(text(problem).size(UI).color(t.color(T::DangerText)));
        }
        let scheme = |label: &'static str, scheme: Scheme| (label, draft.scheme == scheme, send(Event::Scheme(scheme)));
        let schemes = detail::segmented(t, [scheme("http", Scheme::Http), scheme("https", Scheme::Https)]);
        let autostart = send(Event::Autostart(!draft.autostart));
        let fields: Vec<Element<'a, Message>> = vec![
            form::Field::new(
                "Name",
                field(LABEL_ID, "the name of its target", &draft.label, Event::Label).width(Length::Fill),
            )
            .view(t),
            local.view(t),
            form::Field::new("Open in browser as", row![schemes]).view(t),
            form::Field::bare(widget::checkbox(t, "Start when the cluster connects", draft.autostart, Some(autostart)))
                .view(t),
        ];
        let sections = vec![
            text(draft.place.as_str()).size(MONO).font(font::MONO).color(t.color(T::Text)).into(),
            form::fields(fields),
            widget::muted(t, "Saved port forwards are kept in Plancia's settings, for this cluster."),
            form::actions([
                chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(send(Event::Cancel))),
                chrome::dialog_button(
                    t,
                    "Save",
                    Btn::Primary,
                    self.dialog_ring(1),
                    port.is_ok().then(|| send(Event::Confirm)),
                ),
            ]),
        ];
        let close = send(Event::Cancel);
        chrome::modal(t, chrome::dialog(t, "Edit port forward", 480.0, form::body(sections), close.clone()), close)
    }

    /// Keys while the list of port-forwards has focus: Up, Down, Home and
    /// End move the selection, Enter opens the selected forward in the
    /// browser (or starts it when it does not run), Space starts or stops
    /// it and Delete deletes it.
    pub(crate) fn key_in_forwards(&mut self, key: &iced::keyboard::Key) -> Task<Message> {
        use iced::keyboard::Key;
        use iced::keyboard::key::Named;
        let Some(tab) = self.active_tab() else { return Task::none() };
        let id = tab.id;
        let selected = tab.forwards.selected_entry().map(|entry| (entry.id, entry.url().is_some()));
        let event = match (key.as_ref(), selected) {
            (Key::Named(Named::ArrowDown), _) => Event::Step(1),
            (Key::Named(Named::ArrowUp), _) => Event::Step(-1),
            (Key::Named(Named::Home), _) => Event::Step(i32::MIN / 2),
            (Key::Named(Named::End), _) => Event::Step(i32::MAX / 2),
            (Key::Named(Named::Enter), Some((entry, true))) => Event::Open(entry),
            (Key::Named(Named::Enter), Some((entry, false))) => Event::Start(entry),
            (Key::Named(Named::Space), Some((entry, _))) => Event::Toggle(entry),
            (Key::Named(Named::Delete), Some((entry, _))) => Event::Delete(entry),
            _ => return Task::none(),
        };
        self.shell.focus.used_keyboard();
        self.update(Message::Forwards(id, event))
    }
}
