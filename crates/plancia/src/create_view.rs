//! The Create resource dialog on screen, and what the app does for it:
//! opening it, reading a dropped file, sending the documents.

use std::path::PathBuf;
use std::sync::Arc;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding, Task};
use plancia_core::create::Change;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, chrome, font, toast, widget};

use crate::app::{Active, App, ClusterTab, Message, TabId};
use crate::create::{Create, Effect, Event, NAME_ID, Note, Source, State};

/// The title of the dialog, and the row of the menu that opens it.
pub const TITLE: &str = "Create resource";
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

/// The most the dialog takes of a large window; in a smaller one it
/// takes what the window leaves, and the editor gives way.
const WIDTH: f32 = 940.0;
const HEIGHT: f32 = 760.0;
const LIST_WIDTH: f32 = 220.0;
/// The most the results take before they scroll.
const RESULTS_HEIGHT: f32 = 132.0;

impl App {
    /// Where the user's templates are kept: beside the settings.
    fn templates_root(&self) -> Option<PathBuf> {
        Some(self.settings_path()?.parent()?.join("templates"))
    }

    /// Open the Create resource dialog for the cluster on screen.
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
        if tab.create.is_some() {
            return operation::focus(plancia_ui::code::EDITOR_ID);
        }
        // Nothing is created in a read-only cluster: the button and the
        // menu row are off, and a key or a dropped file says why.
        if protect.read_only {
            tab.browser.toasts.push(toast::Kind::Failure, crate::protect::refusal(TITLE), now);
            return Task::none();
        }
        if tab.session.is_none() {
            self.shell.toasts.push(toast::Kind::Failure, format!("{context} is not connected"), now);
            return Task::none();
        }
        // One editor has the keyboard at a time.
        if tab.browser.detail.as_ref().is_some_and(crate::browser::Detail::is_editing) {
            tab.browser.toasts.push(toast::Kind::Failure, "Finish or cancel the edit in the side panel first", now);
            return Task::none();
        }
        tab.browser.close_popups();
        tab.create = Some(Create::new(&tab.browser.namespaces, &context, protect, root));
        operation::focus(plancia_ui::code::EDITOR_ID)
    }

    /// A file was dropped on the window: a YAML or JSON file opens in
    /// the dialog, for the cluster on screen.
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

    /// Something happened in the dialog, or came back for it.
    pub(crate) fn update_create(&mut self, id: TabId, event: Event) -> Task<Message> {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
        let Some(create) = &mut tab.create else { return Task::none() };
        match create.update(event) {
            Effect::None => Task::none(),
            Effect::Editor(effect) => create.editor.task(effect),
            Effect::FocusEditor => operation::focus(plancia_ui::code::EDITOR_ID),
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
            Effect::Show(kind, key) => {
                tab.create = None;
                self.update(Message::OpenObject(id, kind.group, kind.kind, key))
            }
            Effect::Close => {
                tab.create = None;
                Task::none()
            }
        }
    }

    /// The Create resource dialog, as a layer over the window; over it,
    /// on a protected cluster, the question before an apply.
    pub(crate) fn create_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let create = tab.create.as_ref()?;
        let send = move |event| Message::Create(id, event);
        // A question lies over the dialog: before an apply, or before a
        // text that was typed in is dropped.
        let ring = |position| self.dialog_ring(position).then_some(position);
        let ring = ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION));
        let question = if let Some(ask) = &create.ask {
            Some(plancia_ui::confirm::confirm_typed(
                t,
                ask,
                ring,
                send(Event::Cancel),
                send(Event::Confirm),
                self.typed_name(tab),
            ))
        } else if create.discarding {
            Some(plancia_ui::confirm::question(
                t,
                DISCARD_TITLE,
                DISCARD_SENTENCE,
                DISCARD,
                true,
                ring,
                send(Event::Cancel),
                send(Event::Discard),
            ))
        } else {
            None
        };
        let busy = create.is_busy();
        let read_only = create.protect.read_only;

        // The templates: the built-in ones, then the user's.
        let template_row = |at: usize| -> Element<'a, Message> {
            let template = &create.templates[at];
            let selected = create.source == Some(Source::Template(at));
            // The icon of the kind of its first object; the icon of a
            // template where that is not known.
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
        let built_in = create.templates.iter().filter(|template| template.is_built_in()).count();
        // The user's own come first once there are any; until then
        // their heading is below the starters, saying how to get one.
        let mut list = column![].spacing(2).width(Length::Fill);
        let saved = built_in..create.templates.len();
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
            .width(LIST_WIDTH)
            .style(style::scroll(t));

        let editor = container(plancia_ui::editor::view(t, &create.editor, move |event| send(Event::Editor(event))))
            .height(Length::Fill)
            .width(Length::Fill);

        // Where it goes, and where the text came from.
        let came_from = match &create.source {
            Some(Source::File(path)) => {
                let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                format!(" The text is from {name}.")
            }
            _ => String::new(),
        };
        let place = format!("Into {}. Objects without a namespace go to {}.{came_from}", tab.context, create.namespace);
        // The list and the editor take the height the rest leaves.
        let mut body = column![widget::muted(t, place), row![list, editor].spacing(SPACE_3).height(Length::Fill)]
            .spacing(SPACE_3)
            .height(Length::Fill);

        // The name of a new template, while it is typed.
        if let Some(name) = &create.naming {
            let field = text_input("Name of the template", name)
                .id(NAME_ID)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .width(280)
                .style(style::text_field(t))
                .on_input(move |value| send(Event::Name(value)))
                .on_submit(send(Event::SaveTemplate));
            let ready = !name.trim().is_empty();
            body = body.push(
                row![
                    text("Template").size(UI).color(t.color(T::TextSecondary)),
                    field,
                    widget::labelled_button(
                        t,
                        Some(Icon::Save),
                        SAVE_TEMPLATE,
                        Btn::Secondary,
                        ready.then(|| send(Event::SaveTemplate))
                    ),
                    widget::text_button(t, "Cancel", Btn::Ghost, Some(send(Event::Naming(false)))),
                ]
                .spacing(SPACE_2)
                .align_y(Alignment::Center),
            );
        }
        match &create.note {
            Some(Note::Said(said)) => body = body.push(widget::banner(t, Banner::Info, said.clone(), None)),
            Some(Note::Failed(said)) => body = body.push(widget::banner(t, Banner::Error, said.clone(), None)),
            None => {}
        }
        match create.state {
            State::Reading => body = body.push(widget::loading(t, "Reading the file...")),
            State::Checking => body = body.push(widget::loading(t, "Asking the server to check it...")),
            State::Applying => body = body.push(widget::loading(t, "Applying...")),
            State::Editing => {}
        }

        // What the server said, document by document.
        if let Some((good, said)) = create.summary() {
            body = body.push(widget::banner(t, if good { Banner::Success } else { Banner::Error }, said, None));
            let lines = create.results.iter().enumerate().map(|(at, line)| {
                // The status mark with its word, as everywhere; what the
                // server said against it follows the name.
                let (state, word, reason) = match &line.outcome {
                    // The ok mark is for what happened: what would, and
                    // what did not need to, has the inactive one.
                    Ok(applied) => {
                        let done = matches!(applied.change, Change::Created | Change::Updated);
                        (if done { Status::Ok } else { Status::Inactive }, applied.change.word(), None)
                    }
                    Err(error) => (Status::Error, FAILED, Some(widget::sentence(error.clone()))),
                };
                let mut content = row![
                    container(plancia_ui::status::status(t, state, word)).width(STATUS_WIDTH),
                    text(line.title.as_str()).size(MONO).font(font::MONO).color(t.color(T::Text)),
                    text(reason.unwrap_or_default()).size(UI).color(t.color(T::TextSecondary)).width(Length::Fill),
                ]
                .spacing(SPACE_3)
                .align_y(Alignment::Start);
                // What was made can be opened in its list.
                if !create.dry_run && line.outcome.is_ok() {
                    content = content.push(widget::text_button(t, "Open", Btn::Ghost, Some(send(Event::Show(at)))));
                }
                content.into()
            });
            body = body.push(
                container(
                    scrollable(column(lines).spacing(SPACE_1).padding(Padding { right: SPACE_3, ..Padding::ZERO }))
                        .direction(plancia_ui::scroll::vertical())
                        .style(style::scroll(t)),
                )
                .max_height(RESULTS_HEIGHT),
            );
        }

        let ready = create.can_send();
        let apply = chrome::dialog_button(
            t,
            "Apply",
            Btn::Primary,
            self.dialog_ring(2),
            (ready && !read_only).then(|| send(Event::Apply)),
        );
        // The utilities at the left, the answers at the right; Apply is
        // the one primary button. While a template is being named its
        // row is the way to save it: the button that opened it is away.
        let mut buttons = row![widget::labelled_button(
            t,
            Some(Icon::FolderOpen),
            OPEN_FILE,
            Btn::Secondary,
            (!busy).then(|| send(Event::OpenFile))
        )]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        if create.naming.is_none() {
            buttons = buttons.push(widget::labelled_button(
                t,
                Some(Icon::LayoutTemplate),
                SAVE_AS_TEMPLATE,
                Btn::Secondary,
                (!create.editor.text().trim().is_empty()).then(|| send(Event::Naming(true))),
            ));
        }
        let validate = chrome::dialog_button(
            t,
            "Validate",
            Btn::Secondary,
            self.dialog_ring(1),
            ready.then(|| send(Event::Validate)),
        );
        let buttons = buttons
            .push(Space::new().width(Length::Fill))
            .push(chrome::dialog_button(t, "Close", Btn::Secondary, self.dialog_ring(0), Some(send(Event::Close))))
            .push(validate)
            .push(if read_only { plancia_ui::tip::tip(t, apply, crate::protect::READ_ONLY) } else { apply });
        body = body.push(buttons);

        // Never larger than the window: the surface fills what the
        // window leaves it, up to its own size.
        let surface = chrome::dialog_filling(t, TITLE, WIDTH, HEIGHT, body, send(Event::Close));
        let dialog = chrome::modal(t, surface, send(Event::Backdrop));
        Some(match question {
            Some(question) => iced::widget::stack![dialog, question].into(),
            None => dialog,
        })
    }
}
