//! The files of a container on screen: where it is and what can be done
//! there, the entries of the directory, and the copies that run. The
//! model is `crate::files`; this file only decides what is drawn.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, responsive, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::files::{self, Entry, EntryKind, Modified};
use plancia_ui::space::*;
use plancia_ui::style::{Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Theme, font, style, widget};

use crate::app::{App, Message, TabId};
use crate::dock::DockId;
use crate::files::{Event, Files, ROW_HEIGHT, Standing, Transfer, Way};

/// The widget id of the list of a files tab, for scroll operations.
pub fn list_id() -> iced::widget::Id {
    iced::widget::Id::new("dock-files")
}

/// The widget id of the text of a file that is looked at.
pub fn preview_id() -> iced::widget::Id {
    iced::widget::Id::new("dock-files-preview")
}

/// The widget id of the path field.
pub const PATH_ID: &str = "dock-files-path";

/// The most lines of copies that show at once; more scroll.
const COPIES_SHOWN: f32 = 3.0;

/// The widget id of the row of an entry, for tests.
pub fn entry_id(name: &str) -> String {
    format!("files-entry:{name}")
}

/// The widths of the columns after the name.
const SIZE_WIDTH: f32 = 90.0;
const MODE_WIDTH: f32 = 96.0;
const MODIFIED_WIDTH: f32 = 132.0;
const ACTIONS_WIDTH: f32 = 2.0 * CONTROL_HEIGHT;
/// Below this width the permissions go, then the date.
const ROOM_FOR_MODE: f32 = 640.0;
const ROOM_FOR_MODIFIED: f32 = 480.0;

/// The icon of a files tab in the strip of the dock, and of the Files
/// commands.
pub fn tab_icon() -> Icon {
    Icon::FolderOpen
}

/// The icon of a row: a folder for a directory and for a link to one,
/// a file for everything else. What else there is to say about an entry
/// (a link's target, a device) is said in words beside its name.
fn entry_icon(entry: &Entry) -> Icon {
    match entry.opens_as() {
        EntryKind::Directory => Icon::Folder,
        _ => Icon::File,
    }
}

/// What stands after the name of an entry, in the secondary colour:
/// where a link points, and that it cannot be followed; what a special
/// entry is.
pub fn remark(entry: &Entry) -> Option<String> {
    match (entry.kind, &entry.target) {
        (EntryKind::Link, Some(target)) if entry.leads_to.is_none() => Some(format!("\u{2192} {target} (not found)")),
        (EntryKind::Link, Some(target)) => Some(format!("\u{2192} {target}")),
        (EntryKind::Link, None) => Some("link".to_string()),
        (EntryKind::Other, _) => Some("device, socket or pipe".to_string()),
        _ => None,
    }
}

/// When an entry was last changed, as the list shows it.
pub fn modified(entry: &Entry) -> String {
    match &entry.modified {
        Modified::At(seconds) => files::when(*seconds),
        Modified::Text(text) => text.clone(),
        Modified::Unknown => String::new(),
    }
}

/// The size of an entry as the list shows it: a file's in the units
/// people read; a directory has none worth showing.
pub fn size(entry: &Entry) -> String {
    match (entry.kind, entry.size) {
        (EntryKind::File, Some(size)) => files::human_size(size),
        _ => String::new(),
    }
}

impl App {
    /// The files tab `dock` of the cluster `id`, in a dock `width` wide.
    pub(crate) fn dock_files<'a>(
        &'a self,
        id: TabId,
        dock: DockId,
        files: &'a Files,
        read_only: bool,
        width: f32,
    ) -> Element<'a, Message> {
        // The list has the keyboard while the dock has; its current row
        // wears the ring once the keyboard is used.
        let keyboard = Keyboard {
            focused: self.shell.focus.is_current(crate::keys::DOCK),
            ring: self.shows_ring(crate::keys::DOCK),
        };
        let t = self.theme();
        let on = move |event| Message::Files(id, dock, event);
        let mut page = column![].spacing(SPACE_2).height(Length::Fill);
        if let Some(preview) = &files.preview {
            page = page.push(preview_view(t, preview, on));
        } else {
            page = page.push(controls(t, files, read_only, on));
            // An image without tools says so in the middle of the tab.
            if let Some(problem) = files.problem.as_ref().filter(|_| !files.no_tools) {
                page = page.push(widget::banner(t, Banner::Error, problem.clone(), None));
            }
            if files.no_tools {
                page = page.push(container(widget::placeholder(
                    t,
                    "Nothing to browse with",
                    "Listing files runs ls in the container, and copying runs tar. This image has neither, nor a \
                     shell. A debug container with tools can be attached to the pod with kubectl debug.",
                )));
            } else {
                if let Some(remark) = files.listing.as_ref().and_then(|listing| listing.remark.clone()) {
                    page = page.push(widget::banner(t, Banner::Info, remark, None));
                }
                page = page.push(listing(t, files, width - 2.0 * SPACE_4, keyboard, on));
            }
        }
        if !files.transfers.is_empty() {
            page = page.push(transfers(t, &files.transfers, on));
        }
        page.padding(Padding { top: SPACE_2, bottom: SPACE_2, left: SPACE_4, right: SPACE_4 }).into()
    }
}

/// Whether the list has the keyboard, and whether the keyboard is in use.
#[derive(Debug, Clone, Copy)]
struct Keyboard {
    focused: bool,
    ring: bool,
}

/// Up, the path, refresh, and the copies that start here.
fn controls<'a>(
    t: &'a Theme,
    files: &'a Files,
    read_only: bool,
    on: impl Fn(Event) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let listed = files.listing.is_some();
    let at_top = files.path() == "/";
    let up = widget::icon_button(t, Icon::CornerLeftUp, "Up one directory", (listed && !at_top).then(|| on(Event::Up)));
    let path = iced::widget::text_input("/path/in/the/container", &files.typed)
        .id(PATH_ID)
        .size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .width(Length::Fill)
        .style(style::text_field(t))
        .on_input(move |typed| on(Event::Typed(typed)))
        .on_submit(on(Event::Go));
    let refresh: Element<'a, Message> = if files.loading.is_some() {
        container(plancia_ui::spinner::spinner(ICON_MD, t.color(T::TextSecondary))).center(CONTROL_HEIGHT).into()
    } else {
        widget::icon_button(t, Icon::Refresh, "Refresh", Some(on(Event::Refresh)))
    };
    let may_upload = listed && !read_only;
    let upload = |glyph: Icon, label: &'static str, folder: bool| {
        let button = widget::labelled_button(
            t,
            Some(glyph),
            label,
            Btn::Secondary,
            may_upload.then(|| on(Event::Upload { folder })),
        );
        match read_only {
            // Copying into a container changes it: a read-only cluster has none.
            true => plancia_ui::tip::tip(t, button, crate::protect::READ_ONLY),
            false => button,
        }
    };
    let download = plancia_ui::tip::tip(
        t,
        widget::icon_button(t, Icon::Download, "", (listed && !at_top).then(|| on(Event::Download(None)))),
        "Download this directory",
    );
    row![
        up,
        path,
        refresh,
        download,
        // Both open a dialog first, and both keep their words: the
        // folder with an arrow alone could be read as "up one directory".
        upload(Icon::Upload, "Upload files\u{2026}", false),
        upload(Icon::FolderUp, "Upload folder\u{2026}", true),
    ]
    .spacing(SPACE_1)
    .align_y(Alignment::Center)
    .height(CONTROL_HEIGHT)
    .into()
}

fn cell<'a>(t: &'a Theme, value: String, width: f32, mono: bool) -> Element<'a, Message> {
    let value = text(value)
        .size(if mono { MONO } else { UI })
        .font(if mono { font::MONO } else { font::UI })
        .color(t.color(T::TextSecondary))
        .wrapping(Wrapping::None);
    container(value).width(width).align_right(width).padding(Padding { right: SPACE_3, ..Padding::ZERO }).into()
}

/// The entries of the directory: a header, then the rows in view.
fn listing<'a>(
    t: &'a Theme,
    files: &'a Files,
    width: f32,
    keyboard: Keyboard,
    on: impl Fn(Event) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let Some(shown) = &files.listing else {
        return match &files.loading {
            Some(path) => container(widget::loading(t, format!("Reading {path}..."))).center(Length::Fill).into(),
            None => Space::new().height(Length::Fill).into(),
        };
    };
    if shown.entries.is_empty() {
        return container(widget::placeholder(t, "Empty directory", format!("{} holds nothing.", shown.path)))
            .height(Length::Fill)
            .into();
    }
    let detailed = shown.detail == files::Detail::Full;
    let (with_mode, with_modified) = (detailed && width >= ROOM_FOR_MODE, detailed && width >= ROOM_FOR_MODIFIED);
    let head_cell = |label: &str, width: f32| {
        container(widget::table_header(t, label))
            .width(width)
            .align_right(width)
            .padding(Padding { right: SPACE_3, ..Padding::ZERO })
    };
    let mut head = row![
        container(widget::table_header(t, "Name"))
            .width(Length::Fill)
            .padding(Padding { left: SPACE_2 + ICON_MD + SPACE_2, ..Padding::ZERO })
    ]
    .align_y(Alignment::Center)
    .height(TABLE_HEADER_HEIGHT);
    if detailed {
        head = head.push(head_cell("Size", SIZE_WIDTH));
    }
    if with_mode {
        head = head.push(head_cell("Mode", MODE_WIDTH));
    }
    if with_modified {
        head = head.push(head_cell("Modified", MODIFIED_WIDTH));
    }
    head = head.push(Space::new().width(ACTIONS_WIDTH + SCROLLBAR_WIDTH));

    let entries = &shown.entries;
    let offset = files.offset;
    let rows = responsive(move |size| {
        // Only the rows in view are built; the room of the others is kept.
        let range = plancia_ui::table::visible_rows(offset, size.height, entries.len());
        let above = range.start as f32 * ROW_HEIGHT;
        let below = (entries.len() - range.end) as f32 * ROW_HEIGHT;
        let mut list = column![Space::new().height(above)];
        for at in range {
            let state = style::RowState { selected: files.current == Some(at), focused: keyboard.focused };
            let ring = keyboard.ring && files.current == Some(at);
            list = list.push(entry_row(t, files, &entries[at], state, ring, detailed, with_mode, with_modified, on));
        }
        list = list.push(Space::new().height(below));
        scrollable(list.padding(Padding { right: SCROLLBAR_WIDTH, ..Padding::ZERO }))
            .id(list_id())
            .direction(plancia_ui::scroll::vertical())
            .width(Length::Fill)
            .height(Length::Fill)
            .on_scroll(move |viewport| on(Event::Scrolled(viewport.absolute_offset().y, viewport.bounds().height)))
            .style(style::scroll(t))
            .into()
    });
    column![head, widget::divider_h(t), container(rows).height(Length::Fill)].height(Length::Fill).into()
}

/// One row: a button as wide as the list, so that the pointer over any
/// part of it fills the whole row, with the buttons of the row inside.
#[allow(clippy::too_many_arguments)]
fn entry_row<'a>(
    t: &'a Theme,
    files: &'a Files,
    entry: &'a Entry,
    state: style::RowState,
    ring: bool,
    detailed: bool,
    with_mode: bool,
    with_modified: bool,
    on: impl Fn(Event) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let mut label = row![
        widget::icon(t, entry_icon(entry), ICON_MD, T::TextSecondary),
        text(entry.name.clone()).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None),
    ]
    .spacing(SPACE_2)
    .align_y(Alignment::Center);
    if let Some(remark) = remark(entry) {
        label = label.push(text(remark).size(UI).color(t.color(T::TextSecondary)).wrapping(Wrapping::None));
    }
    let name = container(label)
        .id(entry_id(&entry.name))
        .width(Length::Fill)
        .padding(Padding::from([0.0, SPACE_2]))
        .clip(true);
    let mut line = row![name].align_y(Alignment::Center).height(ROW_HEIGHT);
    if detailed {
        line = line.push(cell(t, size(entry), SIZE_WIDTH, false));
    }
    if with_mode {
        line = line.push(cell(t, entry.mode.clone(), MODE_WIDTH, true));
    }
    if with_modified {
        line = line.push(cell(t, modified(entry), MODIFIED_WIDTH, false));
    }
    // The eye of a file that cannot be looked at stays, disabled, and
    // its tooltip says why and what to do instead.
    let view: Element<'a, Message> = match (Files::is_file(entry), files.unviewable(entry)) {
        (true, None) => {
            widget::icon_button(t, Icon::Eye, "Look at this file", Some(on(Event::View(entry.name.clone()))))
        }
        // Not a button any more: the eye in the muted colour, under a
        // tooltip that is the explanation.
        (true, Some(why)) => plancia_ui::tip::tip(
            t,
            container(widget::icon(t, Icon::Eye, ICON_MD, T::TextMuted)).center(CONTROL_HEIGHT),
            why,
        ),
        (false, _) => Space::new().width(CONTROL_HEIGHT).into(),
    };
    let download: Element<'a, Message> = if Files::downloadable(entry) {
        let directory = entry.opens_as() == EntryKind::Directory;
        let tip = if directory { "Download this directory" } else { "Download this file" };
        widget::icon_button(t, Icon::Download, tip, Some(on(Event::Download(Some(entry.name.clone())))))
    } else {
        Space::new().width(CONTROL_HEIGHT).into()
    };
    let line = line.push(view).push(download);
    // A press goes into a directory or a link, and looks at a file that
    // can be looked at; on any other row it puts the keyboard there.
    let fill = button(line)
        .width(Length::Fill)
        .height(ROW_HEIGHT)
        .padding(0)
        .style(style::table_row_in(t, state))
        .on_press(on(Event::Open(entry.name.clone())));
    let accent = container(Space::new()).width(2).height(ROW_HEIGHT).style(style::table_row_line(t, state));
    let fill = plancia_ui::focus::ring_inside(t, fill, ring, RADIUS_SM);
    iced::widget::stack![fill, accent].into()
}

/// A text file: where it is, what to do with it, and its text, which
/// can be selected and copied.
fn preview_view<'a>(
    t: &'a Theme,
    preview: &'a crate::files::Preview,
    on: impl Fn(Event) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let back =
        widget::labelled_button(t, Some(Icon::ArrowLeft), "Files", Btn::Secondary, Some(on(Event::ClosePreview)));
    let path = text(preview.path.clone()).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::None);
    let mut head = row![back, container(path).width(Length::Fill).clip(true)]
        .spacing(SPACE_2)
        .align_y(Alignment::Center)
        .height(CONTROL_HEIGHT);
    if preview.cut {
        let limit = files::human_size(crate::files::PREVIEW_LIMIT as u64);
        head = head.push(widget::muted(t, format!("The first {limit}. Download the file for the rest.")));
    }
    let body: Element<'a, Message> = match &preview.doc {
        None => container(widget::loading(t, "Reading the file...")).center(Length::Fill).into(),
        Some(doc) if doc.is_empty() => {
            container(widget::placeholder(t, "Empty file", "There is nothing in this file."))
                .height(Length::Fill)
                .into()
        }
        Some(doc) => plancia_ui::code::code_view(
            t,
            doc,
            "",
            preview_id(),
            preview.offset,
            move |action| on(Event::PreviewAction(action)),
            // Plain text has nothing to fold.
            move |_| on(Event::PreviewWheel(0.0)),
            move |offset| on(Event::PreviewScrolled(offset)),
            move |delta| on(Event::PreviewWheel(delta)),
        ),
    };
    column![head, container(body).height(Length::Fill).width(Length::Fill)].spacing(SPACE_2).height(Length::Fill).into()
}

/// The copies of the tab: a line and a bar for each that runs, a line
/// to dismiss for each that ended with something to say.
fn transfers<'a>(
    t: &'a Theme,
    transfers: &'a [Transfer],
    on: impl Fn(Event) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let mut lines = column![].spacing(SPACE_1);
    for transfer in transfers {
        let line: Element<'a, Message> = match &transfer.standing {
            Standing::Running => {
                let glyph = match transfer.way {
                    Way::Download => Icon::Download,
                    Way::Upload => Icon::Upload,
                };
                let bar: Element<'a, Message> = match transfer.fraction() {
                    Some(fraction) => container(widget::progress(t, fraction)).width(160).into(),
                    // The whole is not known: it turns, it does not fill.
                    None => plancia_ui::spinner::spinner(ICON_MD, t.color(T::TextSecondary)),
                };
                row![
                    widget::icon(t, glyph, ICON_MD, T::TextSecondary),
                    text(transfer.line()).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None),
                    bar,
                    Space::new().width(Length::Fill),
                    widget::text_button(t, "Cancel", Btn::Secondary, Some(on(Event::Cancel(transfer.id)))),
                ]
                .spacing(SPACE_2)
                .align_y(Alignment::Center)
                .into()
            }
            Standing::Ended { failed, said } => widget::banner(
                t,
                if *failed { Banner::Error } else { Banner::Warning },
                said.clone(),
                Some(widget::text_button(t, "Dismiss", Btn::Ghost, Some(on(Event::Dismiss(transfer.id))))),
            ),
        };
        lines = lines.push(line);
    }
    // Three lines at most; more scroll.
    let room = COPIES_SHOWN * (CONTROL_HEIGHT + SPACE_2) + (COPIES_SHOWN - 1.0) * SPACE_1;
    let lines = scrollable(lines.padding(Padding { right: SCROLLBAR_WIDTH + SPACE_1, ..Padding::ZERO }))
        .direction(plancia_ui::scroll::vertical())
        .width(Length::Fill)
        .style(style::scroll(t));
    column![widget::divider_h(t), container(lines).max_height(room)].spacing(SPACE_1).into()
}
