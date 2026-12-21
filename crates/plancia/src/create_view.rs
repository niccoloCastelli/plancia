//! Create resource on screen: a tab of the dock, so that the cluster
//! stays in reach while YAML is written. And what the app does for it:
//! opening the tab, reading a dropped file, sending the documents.

use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::create::Change;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, font, toast, widget};

use crate::app::{Active, App, ClusterTab, Message, TabId};
use crate::create::{Create, Effect, Event, NAME_ID, Note, Source, State, Tone};

/// The name of the tab, and the row of the menu that opens it.
pub const TITLE: &str = crate::dock::CREATE_TITLE;
pub const MENU_ROW: &str = "Create resource\u{2026}";
/// The labels of its buttons, for the view and the tests.
pub const OPEN_FILE: &str = "Open file\u{2026}";
pub const SAVE_AS_TEMPLATE: &str = "Save as template\u{2026}";
pub const MY_TEMPLATES: &str = "My templates";
pub const SAVE_TEMPLATE: &str = "Save template";
/// The word of a document the server did not take.
pub const FAILED: &str = "Failed";
/// The question before a text that was typed in is dropped.
pub const DISCARD_TITLE: &str = "Discard the text?";
pub const DISCARD_SENTENCE: &str = "What you typed here is not kept anywhere else.";
pub const DISCARD: &str = "Discard";
/// The room of the status of a line of results: its mark and the
/// longest word, "Would be created".
const STATUS_WIDTH: f32 = 132.0;

/// The widths of the list of templates and of the column of what the
/// server said, in a dock wide enough for them and in a narrow one.
const LIST_WIDTH: f32 = 220.0;
const LIST_WIDTH_NARROW: f32 = 170.0;
const SAID_WIDTH: f32 = 360.0;
const SAID_WIDTH_NARROW: f32 = 260.0;
/// Below this width of the dock the narrow widths are used.
const NARROW: f32 = 900.0;
/// The least width the editor is left with.
const EDITOR_LEAST: f32 = 260.0;

impl App {
    /// Where the user's templates are kept: beside the settings.
    fn templates_root(&self) -> Option<PathBuf> {
        Some(self.settings_path()?.parent()?.join("templates"))
    }

    /// Open Create resource in a tab of the dock of the cluster on
    /// screen, or bring the tab that is open to the front.
    pub(crate) fn open_create(&mut self) -> Task<Message> {
        let now = self.now;
        let root = self.templates_root();
        let Active::Cluster(id) = self.active else {
            self.shell.toasts.push(toast::Kind::Failure, "Open a cluster to create resources in it", now);
            return Task::none();
        };
        let Some(context) = self.tab(id).map(|tab| tab.context.clone()) else { return Task::none() };
        let protect = self.protection_of(&context);
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        if tab.create.is_none() {
            // Nothing is created in a read-only cluster: the button and
            // the menu row are off, and a key or a dropped file says why.
            if protect.read_only {
                tab.browser.toasts.push(toast::Kind::Failure, crate::protect::refusal(TITLE), now);
                return Task::none();
            }
            if tab.session.is_none() {
                self.shell.toasts.push(toast::Kind::Failure, format!("{context} is not connected"), now);
                return Task::none();
            }
            tab.browser.close_popups();
            tab.create = Some(Create::new(&tab.browser.namespaces, &context, protect, root));
        }
        let effect = tab.dock.open_create();
        self.focus_dock();
        self.run_dock(id, effect)
    }

    /// A file was dropped on the window: a YAML or JSON file opens in
    /// Create resource, for the cluster on screen.
    pub(crate) fn file_dropped(&mut self, path: PathBuf) -> Task<Message> {
        if !crate::create::is_manifest_file(&path) {
            let said = "Only .yaml, .yml and .json files can be dropped here";
            self.shell.toasts.push(toast::Kind::Failure, said, self.now);
            return Task::none();
        }
        let opened = self.open_create();
        let Some(id) = self.active_tab().filter(|tab| tab.create.is_some()).map(|tab| tab.id) else { return opened };
        Task::batch([opened, self.update_create(id, Event::File(path))])
    }

    /// Keep the tab of the dock and what it holds together: one is not
    /// there without the other. Runs after every message.
    pub(crate) fn sync_create(&mut self) {
        for tab in &mut self.tabs {
            match (tab.create.is_some(), tab.dock.create_tab()) {
                (true, None) => tab.create = None,
                (false, Some(stray)) => {
                    let _ = tab.dock.close(stray);
                }
                _ => {}
            }
        }
    }

    /// Something happened in Create resource, or came back for it.
    pub(crate) fn update_create(&mut self, id: TabId, event: Event) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        let Some(create) = &mut tab.create else { return Task::none() };
        match create.update(event) {
            Effect::None => Task::none(),
            Effect::Editor(effect) => create.editor.task(effect),
            Effect::FocusEditor => operation::focus(create.editor.ids().text),
            Effect::FocusName => operation::focus(NAME_ID),
            Effect::PickFile => Task::perform(
                async {
                    rfd::AsyncFileDialog::new()
                        .set_title("Open a YAML or JSON file")
                        .add_filter("YAML and JSON", &["yaml", "yml", "json"])
                        .add_filter("All files", &["*"])
                        .pick_file()
                        .await
                        .map(|file| file.path().to_path_buf())
                },
                move |picked| Message::Create(id, Event::Picked(picked)),
            ),
            Effect::ReadFile(path) => Task::perform(crate::create::read_file(path.clone()), move |read| {
                Message::Create(id, Event::Read(path.clone(), read.map(Arc::new)))
            }),
            Effect::Send { run, dry_run, manifests, namespace } => {
                let Some(session) = tab.session.clone() else {
                    let gone = manifests.into_iter().map(|(at, _)| (at, Err("the cluster is not connected".into())));
                    return self.update_create(id, Event::Sent(run, dry_run, gone.collect()));
                };
                let catalog = tab.browser.catalog().cloned().unwrap_or_default();
                // One after the other, in the order of the text: a
                // namespace before what goes in it. A document that
                // fails does not stop the ones after it.
                Task::perform(
                    async move {
                        let mut outcomes = Vec::with_capacity(manifests.len());
                        for (at, manifest) in manifests {
                            let sent = session.apply_manifest(&catalog, &manifest, &namespace, dry_run).await;
                            outcomes.push((at, sent.map_err(|err| err.to_string())));
                        }
                        outcomes
                    },
                    move |outcomes| Message::Create(id, Event::Sent(run, dry_run, outcomes)),
                )
            }
            // The tab stays: the object shows in the page above it.
            Effect::Show(kind, key) => self.update(Message::OpenObject(id, kind.group, kind.kind, key)),
            Effect::Close => {
                tab.create = None;
                let effect = match tab.dock.create_tab() {
                    Some(open) => tab.dock.close(open),
                    None => crate::dock::Effect::None,
                };
                self.run_dock(id, effect)
            }
        }
    }

    /// A question of Create resource, as a layer over the window: before
    /// an apply (with the cluster's name on a protected cluster, a plain
    /// one when objects that exist would change), or before a text that
    /// was typed in is dropped.
    pub(crate) fn create_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let create = tab.create.as_ref()?;
        let send = move |event| Message::Create(id, event);
        let ring = |position| self.dialog_ring(position).then_some(position);
        let ring = ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION));
        if let Some(ask) = &create.ask {
            return Some(plancia_ui::confirm::confirm_typed(
                t,
                ask,
                ring,
                send(Event::Cancel),
                send(Event::Confirm),
                self.typed_name(tab),
            ));
        }
        create.discarding.then(|| {
            plancia_ui::confirm::question(
                t,
                DISCARD_TITLE,
                DISCARD_SENTENCE,
                DISCARD,
                true,
                ring,
                send(Event::Cancel),
                send(Event::Discard),
            )
        })
    }

    /// Create resource as the content of its tab of the dock, `width`
    /// wide: a bar of what can be done, then the templates, the editor
    /// and, once there is something to say, what the server said.
    pub(crate) fn create_panel<'a>(&'a self, tab: &'a ClusterTab, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let Some(create) = tab.create.as_ref() else { return Space::new().into() };
        let send = move |event| Message::Create(id, event);
        let busy = create.is_busy();
        let read_only = create.protect.read_only;
        let narrow = width < NARROW;

        // The icon of the kind of its first object; the icon of a
        // template where that is not known.
        let template_row = |at: usize| -> Element<'a, Message> {
            let template = &create.templates[at];
            let selected = create.source == Some(Source::Template(at));
            let glyph = crate::icons::kind_icon(&template.kind).unwrap_or(Icon::LayoutTemplate);
            let weight = if selected { font::UI_SEMIBOLD } else { font::UI };
            let label = row![
                widget::icon(t, glyph, ICON_MD, if selected { T::Text } else { T::TextSecondary }),
                text(template.name.as_str()).size(UI).font(weight).wrapping(Wrapping::None),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center);
            let choose =
                button(container(label).center_y(Length::Fill).padding(Padding::from([0.0, SPACE_2])).clip(true))
                    .width(Length::Fill)
                    .height(NAV_ITEM_HEIGHT)
                    .padding(0)
                    .style(style::nav_item(t, selected))
                    .on_press_maybe((!busy).then(|| send(Event::Choose(at))));
            if template.is_built_in() {
                return choose.into();
            }
            if create.removing == Some(at) {
                // The question before a template goes, in its place.
                return column![
                    text(format!("Delete {}?", template.name)).size(UI).color(t.color(T::Text)),
                    row![
                        widget::text_button(t, "Delete", Btn::Danger, Some(send(Event::RemoveTemplate))),
                        widget::text_button(t, "Cancel", Btn::Ghost, Some(send(Event::Removing(None)))),
                    ]
                    .spacing(SPACE_1),
                ]
                .spacing(SPACE_1)
                .padding(Padding::from([SPACE_1, SPACE_2]))
                .into();
            }
            row![
                choose,
                widget::icon_button(
                    t,
                    Icon::Trash2,
                    format!("Delete the template {}", template.name),
                    (!busy).then(|| send(Event::Removing(Some(at)))),
                ),
            ]
            .align_y(Alignment::Center)
            .into()
        };
        // The user's own come first once there are any; until then
        // their heading is below the starters, saying how to get one.
        let built_in = create.templates.iter().filter(|template| template.is_built_in()).count();
        let saved = built_in..create.templates.len();
        let mut list = column![].spacing(2).width(Length::Fill);
        if !saved.is_empty() {
            list = list.push(widget::label(t, MY_TEMPLATES));
            for at in saved.clone() {
                list = list.push(template_row(at));
            }
            list = list.push(Space::new().height(SPACE_2));
        }
        list = list.push(widget::label(t, "Templates"));
        for at in 0..built_in {
            list = list.push(template_row(at));
        }
        if saved.is_empty() {
            list = list.push(Space::new().height(SPACE_2)).push(widget::label(t, MY_TEMPLATES)).push(
                text("None yet. Save the text as a template to find it here.")
                    .size(UI_SMALL)
                    .color(t.color(T::TextMuted)),
            );
        }
        let list = scrollable(container(list).padding(Padding { right: SPACE_3, ..Padding::ZERO }))
            .direction(plancia_ui::scroll::vertical())
            .height(Length::Fill)
            .width(if narrow { LIST_WIDTH_NARROW } else { LIST_WIDTH })
            // The dock is short: the thumb shows that there is more.
            .style(style::scroll_shown(t));

        let editor = container(plancia_ui::editor::view(t, &create.editor, move |event| send(Event::Editor(event))))
            .height(Length::Fill)
            .width(Length::Fill);

        // The bar: where it goes and where the text came from, then the
        // utilities, then Validate and Apply, the one primary button.
        let came_from = match &create.source {
            Some(Source::File(path)) => {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                format!(" The text is from {name}.")
            }
            _ => String::new(),
        };
        let place = format!("Into {}. Objects without a namespace go to {}.{came_from}", tab.context, create.namespace);
        let ready = create.can_send();
        let apply = widget::text_button(t, "Apply", Btn::Primary, (ready && !read_only).then(|| send(Event::Apply)));
        let mut bar = row![
            container(text(place).size(UI).color(t.color(T::TextSecondary)).wrapping(Wrapping::None))
                .width(Length::Fill)
                .clip(true),
            widget::labelled_button(
                t,
                Some(Icon::FolderOpen),
                OPEN_FILE,
                Btn::Secondary,
                (!busy).then(|| send(Event::OpenFile))
            ),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center)
        .height(CONTROL_HEIGHT);
        // While a template is being named its row is the way to save
        // it: the button that opened it is away.
        if create.naming.is_none() {
            bar = bar.push(widget::labelled_button(
                t,
                Some(Icon::LayoutTemplate),
                SAVE_AS_TEMPLATE,
                Btn::Secondary,
                (!create.editor.text().trim().is_empty()).then(|| send(Event::Naming(true))),
            ));
        }
        bar = bar
            .push(widget::text_button(t, "Validate", Btn::Secondary, ready.then(|| send(Event::Validate))))
            .push(if read_only { plancia_ui::tip::tip(t, apply, crate::protect::READ_ONLY) } else { apply });

        // What there is to say, beside the editor: the name of a new
        // template, a note, what is under way, what the server said.
        let mut said: Vec<Element<'a, Message>> = Vec::new();
        if let Some(name) = &create.naming {
            let field = text_input("Name of the template", name)
                .id(NAME_ID)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .width(Length::Fill)
                .style(style::text_field(t))
                .on_input(move |value| send(Event::Name(value)))
                .on_submit(send(Event::SaveTemplate));
            let ready = !name.trim().is_empty();
            said.push(
                column![
                    widget::label(t, "Save as template"),
                    field,
                    row![
                        Space::new().width(Length::Fill),
                        widget::text_button(t, "Cancel", Btn::Ghost, Some(send(Event::Naming(false)))),
                        widget::labelled_button(
                            t,
                            Some(Icon::Save),
                            SAVE_TEMPLATE,
                            Btn::Secondary,
                            ready.then(|| send(Event::SaveTemplate))
                        ),
                    ]
                    .spacing(SPACE_2),
                ]
                .spacing(SPACE_2)
                .into(),
            );
        }
        match &create.note {
            Some(Note::Said(note)) => said.push(widget::banner(t, Banner::Info, note.clone(), None)),
            Some(Note::Failed(note)) => said.push(widget::banner(t, Banner::Error, note.clone(), None)),
            None => {}
        }
        match create.state {
            State::Reading => said.push(widget::loading(t, "Reading the file...")),
            State::Checking => said.push(widget::loading(t, "Asking the server to check it...")),
            State::Applying => said.push(widget::loading(t, "Applying...")),
            State::Editing => {}
        }
        // What the server said, document by document.
        if let Some((tone, summary)) = create.summary() {
            let look = match tone {
                Tone::Good => Banner::Success,
                Tone::Heed => Banner::Info,
                Tone::Bad => Banner::Error,
            };
            said.push(widget::banner(t, look, summary, None));
            for (at, line) in create.results.iter().enumerate() {
                // The status mark with its word, as everywhere. The ok
                // mark is for what happened: what would, and what did
                // not need to, has the inactive one.
                let (state, word, reason) = match &line.outcome {
                    Ok(applied) => {
                        let done = matches!(applied.change, Change::Created | Change::Updated);
                        (if done { Status::Ok } else { Status::Inactive }, applied.change.word(), None)
                    }
                    Err(error) => (Status::Error, FAILED, Some(widget::sentence(error.clone()))),
                };
                let mut head = row![
                    container(plancia_ui::status::status(t, state, word)).width(STATUS_WIDTH),
                    Space::new().width(Length::Fill),
                ]
                .align_y(Alignment::Center)
                .height(CONTROL_HEIGHT);
                // What was made can be opened in its list.
                if !create.dry_run && line.outcome.is_ok() {
                    head = head.push(widget::text_button(t, "Open", Btn::Ghost, Some(send(Event::Show(at)))));
                }
                let mut block =
                    column![head, text(line.title.as_str()).size(MONO).font(font::MONO).color(t.color(T::Text)),]
                        .spacing(2);
                if let Some(reason) = reason {
                    block = block.push(text(reason).size(UI_SMALL).color(t.color(T::TextSecondary)));
                }
                said.push(block.into());
            }
        }

        // The editor keeps a width worth typing in: in a dock too narrow
        // for all three, what the server said takes the place of the
        // templates for as long as there is something to say.
        let room = width - 2.0 * SPACE_4;
        let list_width = if narrow { LIST_WIDTH_NARROW } else { LIST_WIDTH };
        let said_width = if narrow { SAID_WIDTH_NARROW } else { SAID_WIDTH };
        let crowded = !said.is_empty() && room - list_width - said_width - 2.0 * SPACE_3 < EDITOR_LEAST;
        let mut body = row![].spacing(SPACE_3).height(Length::Fill);
        if !crowded {
            body = body.push(list);
        }
        body = body.push(editor);
        if !said.is_empty() {
            let said = scrollable(column(said).spacing(SPACE_2).padding(Padding { right: SPACE_3, ..Padding::ZERO }))
                .direction(plancia_ui::scroll::vertical())
                .height(Length::Fill)
                .width(said_width)
                .style(style::scroll(t));
            body = body.push(said);
        }
        column![bar, body]
            .spacing(SPACE_2)
            .padding(Padding { top: SPACE_2, bottom: SPACE_3, left: SPACE_4, right: SPACE_4 })
            .height(Length::Fill)
            .into()
    }
}
