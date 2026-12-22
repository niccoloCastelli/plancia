//! The files of a container on screen: where it is and what can be done
//! there, the entries of the directory, and the copies that run. The
//! model is `crate::files`; this file only decides what is drawn.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, responsive, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::files::listing::Column;
use plancia_core::files::{self, Entry, EntryKind, Modified};
use plancia_ui::space::*;
use plancia_ui::style::{Banner, Btn};
use plancia_ui::table::Align;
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

/// The height of one line of the copies strip, and the gap between two.
pub const COPY_LINE: f32 = 24.0;
pub const COPY_GAP: f32 = 2.0;
/// The height of the Cancel and Dismiss of such a line.
const COPY_BUTTON: f32 = 22.0;

/// The most room the copies strip takes in a tab `height` tall: a third
/// of it, and never less than one line. More copies scroll.
pub fn copies_room(height: f32) -> f32 {
    (height / 3.0).floor().max(COPY_LINE)
}

/// The widget id of the row of an entry, for tests.
pub fn entry_id(name: &str) -> String {
    format!("files-entry:{name}")
}

/// The columns of the list: the name takes what the others leave.
pub(crate) fn columns() -> Vec<plancia_ui::table::Column> {
    use plancia_ui::table::{Column, ColumnWidth};
    vec![
        Column::new("Name", ColumnWidth::Fill(1)).at_least(160.0),
        Column::new("Size", ColumnWidth::Fixed(90.0)).right(),
        Column::new("Mode", ColumnWidth::Fixed(96.0)).right(),
        Column::new("Modified", ColumnWidth::Fixed(132.0)).right(),
    ]
}

/// The columns a list shows, by their place in [`columns`]: the size in
/// a listing that has the details, the permissions and the date where
/// there is room for them.
pub(crate) fn shown_columns(detailed: bool, width: f32) -> Vec<usize> {
    let mut shown = vec![0];
    if detailed {
        shown.push(1);
        if width >= ROOM_FOR_MODE {
            shown.push(2);
        }
        if width >= ROOM_FOR_MODIFIED {
            shown.push(3);
        }
    }
    shown
}

/// The widths of the columns after the name in a list, `None` for one
/// that does not show.
#[derive(Debug, Clone, Copy, Default)]
struct Widths {
    size: Option<f32>,
    mode: Option<f32>,
    modified: Option<f32>,
}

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
        (EntryKind::Link, Some(target)) if entry.broken => Some(format!("\u{2192} {target} (not found)")),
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
        // Built for the height the tab has: the copies take a third of
        // it at most, so the list or the file keeps the rest.
        responsive(move |size| {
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
                        "Listing files runs ls in the container, and copying runs tar. This image has neither, nor \
                         a shell. A debug container with tools can be attached to the pod with kubectl debug.",
                    )));
                } else {
                    if let Some(remark) = files.listing.as_ref().and_then(|listing| listing.remark.clone()) {
                        page = page.push(widget::banner(t, Banner::Info, remark, None));
                    }
                    let grid = self.grids.get(crate::grid::GridId::Files);
                    page = page.push(listing(t, files, grid, width - 2.0 * SPACE_4, keyboard, on));
                }
            }
            if !files.transfers.is_empty() {
                let inner = width - 2.0 * SPACE_4;
                page = page.push(transfers(t, &files.transfers, inner, copies_room(size.height), on));
            }
            page.padding(Padding { top: SPACE_2, bottom: SPACE_2, left: SPACE_4, right: SPACE_4 }).into()
        })
        .into()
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
    let download = widget::icon_button(
        t,
        Icon::Download,
        "Download this directory",
        (listed && !at_top).then(|| on(Event::Download(None))),
    );
    row![
        up,
        path,
        refresh,
        download,
        // What comes down and what goes up are two groups.
        Space::new().width(SPACE_3),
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
    container(value)
        .width(width)
        .align_right(width)
        .padding(Padding { right: SPACE_3, ..Padding::ZERO })
        .clip(true)
        .into()
}

/// The entries of the directory: a header, then the rows in view.
fn listing<'a>(
    t: &'a Theme,
    files: &'a Files,
    grid: &'a crate::grid::Grid,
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
    // The columns that show, and the room they share: what the buttons
    // of a row and the scrollbar leave.
    let places = shown_columns(detailed, width);
    let columns: Vec<plancia_ui::table::Column> = places.iter().map(|at| grid.columns()[*at].clone()).collect();
    let inner = width - ACTIONS_WIDTH - SCROLLBAR_WIDTH;
    let laid = crate::grid::bounded(&columns, inner, 0.0);
    let width_of =
        |column: usize| places.iter().position(|place| *place == column).filter(|at| *at > 0).map(|at| laid[at]);
    let widths = Widths { size: width_of(1), mode: width_of(2), modified: width_of(3) };
    let room = move |column: usize| {
        let at = places.iter().position(|place| *place == column).unwrap_or_default();
        crate::grid::room(&columns, at, inner, 0.0)
    };
    // The titles sort as those of every table do: the same button, the
    // same arrow.
    let title = |label: &str, column: Column, align: Align| {
        let sorted = files.sort.filter(|(sorted, _)| *sorted == column).map(|(_, descending)| descending);
        plancia_ui::table::header_title(t, label, align, sorted, false, Some(on(Event::Sort(column))))
    };
    // The name takes what is left, so the edge between two columns
    // resizes the one at its right.
    let head_cell = |label: &str, column: Column, at: usize, width: f32| {
        grid.header(t, title(label, column, Align::Right), at, width, plancia_ui::table::Edge::Left, room(at))
    };
    let mut head = row![
        container(title("Name", Column::Name, Align::Left))
            .width(Length::Fill)
            .padding(Padding { left: SPACE_2 + ICON_MD + SPACE_2, ..Padding::ZERO })
    ]
    .align_y(Alignment::Center)
    .height(TABLE_HEADER_HEIGHT);
    if let Some(width) = widths.size {
        head = head.push(head_cell("Size", Column::Size, 1, width));
    }
    if let Some(width) = widths.mode {
        head = head.push(head_cell("Mode", Column::Mode, 2, width));
    }
    if let Some(width) = widths.modified {
        head = head.push(head_cell("Modified", Column::Modified, 3, width));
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
            list = list.push(entry_row(t, files, &entries[at], state, ring, widths, on));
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
    let list = column![head, widget::divider_h(t), container(rows).height(Length::Fill)].height(Length::Fill);
    grid.tracked(list, |column| (plancia_ui::table::Edge::Left, room(column)))
}

/// One row: a button as wide as the list, so that the pointer over any
/// part of it fills the whole row, with the buttons of the row inside.
fn entry_row<'a>(
    t: &'a Theme,
    files: &'a Files,
    entry: &'a Entry,
    state: style::RowState,
    ring: bool,
    widths: Widths,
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
    if let Some(width) = widths.size {
        line = line.push(cell(t, size(entry), width, false));
    }
    if let Some(width) = widths.mode {
        line = line.push(cell(t, entry.mode.clone(), width, true));
    }
    if let Some(width) = widths.modified {
        line = line.push(cell(t, modified(entry), width, false));
    }
    // The eye of a file that cannot be looked at stays, disabled, and
    // its tooltip says why and what to do instead.
    let view: Element<'a, Message> = match (Files::is_file(entry), files.unviewable(entry)) {
        (true, None) => {
            widget::icon_button(t, Icon::Eye, "Look at this file", Some(on(Event::View(entry.name.clone()))))
        }
        // The look of a disabled icon button, under a tooltip that is
        // the explanation.
        (true, Some(why)) => {
            let faded = iced::Color { a: DISABLED_ALPHA, ..t.color(T::TextSecondary) };
            let eye = iced::widget::svg(Icon::Eye.handle())
                .width(ICON_MD)
                .height(ICON_MD)
                .style(move |_, _| iced::widget::svg::Style { color: Some(faded) });
            plancia_ui::tip::tip(t, container(eye).center(CONTROL_HEIGHT), why)
        }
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

/// The copies of the tab, one line each, in at most `room` pixels of
/// height: what runs with its bar and a Cancel, what ended with
/// something to say with its mark, its sentence cut to the `width` there
/// is (whole in a tooltip) and a Dismiss.
fn transfers<'a>(
    t: &'a Theme,
    transfers: &'a [Transfer],
    width: f32,
    room: f32,
    on: impl Fn(Event) -> Message + Copy + 'a,
) -> Element<'a, Message> {
    let small = |label: &'static str, message: Message| {
        button(
            container(text(label).size(UI_SMALL).font(font::UI_MEDIUM).wrapping(Wrapping::None)).center_y(Length::Fill),
        )
        .height(COPY_BUTTON)
        .padding(Padding::from([0.0, SPACE_2]))
        .style(style::btn(t, Btn::Ghost))
        .on_press(message)
    };
    let mut lines = column![].spacing(COPY_GAP);
    for transfer in transfers {
        let line = match &transfer.standing {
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
                    small("Cancel", on(Event::Cancel(transfer.id))),
                ]
            }
            Standing::Ended { failed, said } => {
                let (glyph, token) =
                    if *failed { (Icon::CircleAlert, T::Danger) } else { (Icon::TriangleAlert, T::Warning) };
                // The room the sentence has beside its mark and its button.
                let room = width - ICON_MD - 2.0 * SPACE_2 - 72.0 - SCROLLBAR_WIDTH - SPACE_1;
                let (shown, cut) =
                    plancia_ui::table::fit(said.as_str().into(), room, plancia_ui::table::UI_TEXT_ADVANCE);
                let sentence = text(shown.into_owned()).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None);
                let sentence: Element<'a, Message> = match cut {
                    true => plancia_ui::tip::tip(t, sentence, said.clone()),
                    false => sentence.into(),
                };
                row![
                    widget::icon(t, glyph, ICON_MD, token),
                    sentence,
                    Space::new().width(Length::Fill),
                    small("Dismiss", on(Event::Dismiss(transfer.id))),
                ]
            }
        };
        lines = lines.push(line.spacing(SPACE_2).align_y(Alignment::Center).height(COPY_LINE));
    }
    let lines = scrollable(lines.padding(Padding { right: SCROLLBAR_WIDTH + SPACE_1, ..Padding::ZERO }))
        .direction(plancia_ui::scroll::vertical())
        .width(Length::Fill)
        .style(style::scroll(t));
    column![widget::divider_h(t), container(lines).max_height(room)].spacing(SPACE_1).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copies_take_a_third_of_the_tab_at_most() {
        // A dock of the usual height leaves 244 px to the tab: three
        // lines of copies, and the rest to the list.
        let room = copies_room(244.0);
        assert_eq!(room, 81.0);
        let lines = |count: f32| count * COPY_LINE + (count - 1.0) * COPY_GAP;
        assert!((lines(3.0)..lines(4.0)).contains(&room));
        // Never less than one line, however low the dock.
        assert_eq!(copies_room(40.0), COPY_LINE);
    }
}
