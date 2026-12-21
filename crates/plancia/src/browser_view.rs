//! The resource browser on screen: the kinds of a section, the live list
//! of the chosen kind with its filters, and the detail panel of the
//! selected row. Everything is drawn with `plancia-ui` widgets; this file
//! only maps `plancia-core` data onto them.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, mouse_area, responsive, row, stack, text, tooltip};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::object::age;
use plancia_core::view::Source;
use plancia_core::{ApiCatalog, CellValue, Level, WatchStatus};
use plancia_ui::detail::{self, ConditionRow};
use plancia_ui::menu::{self, MenuItem};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::widget;
use plancia_ui::{ColorToken as T, Icon, Status, code, drawer, empty, font, input, picker, toast};

use crate::app::{App, ClusterTab, Message, TabId, table_id, yaml_id};
use crate::browser::{
    Action, Api, CREATED, ChooserChoice, Detail, DetailState, DetailTab, EditEvent, EditState, FocusWant, List,
    MoreChoice,
};
use crate::keys;
use crate::section::Section;

/// What the namespace picker says when nothing is chosen.
pub const ALL_NAMESPACES: &str = "All namespaces";

/// The height of the sidebar's footer that holds the namespace picker:
/// its padding, the eyebrow, the gap and the field.
const NAMESPACE_FOOTER: f32 = 62.0;

/// The width of the side panel on a page `page` pixels wide, and whether
/// it pushes the list. It pushes while the list keeps its minimum width
/// beside it, the panel giving up width down to its own minimum for that
/// (the width the user set comes back when there is room). On a page too
/// narrow for both, the list takes the whole page and the panel lies over
/// its right part.
pub fn panel_layout(drawer: &drawer::State, page: f32) -> (f32, bool) {
    let width = drawer.width_in(page);
    (width, page - width >= SIDE_PANEL_PAGE_MIN)
}

/// The view header: its height, and the widths the filter field takes.
const HEADER_HEIGHT: f32 = 30.0;
const HEADER_FILTER_WIDTH: f32 = 260.0;
const HEADER_FILTER_MIN: f32 = 200.0;
/// The least the filter field keeps on the narrowest page (the side
/// panel open beside a list with namespaces chosen and a button of its
/// own): it then gives up its key hint.
const HEADER_FILTER_FLOOR: f32 = 120.0;

/// The widget ids of the icon buttons of the view header, for tests.
pub const HEADER_CREATE_ID: &str = "header-create";
pub const HEADER_COLUMNS_ID: &str = "header-columns";
pub const HEADER_REFRESH_ID: &str = "header-refresh";
pub const HEADER_MORE_ID: &str = "header-more";

/// The widget id of the list's text filter, which `/` and Ctrl+F focus.
pub const FILTER_ID: &str = "list-filter";

/// The height of the bar with the tabs of the side panel.
const PANEL_BAR_HEIGHT: f32 = 36.0;

/// A level of the core's status vocabulary as the widget library's.
pub fn status_of(level: Level) -> Status {
    match level {
        Level::Ok => Status::Ok,
        Level::Progress => Status::Progress,
        Level::Warning => Status::Warning,
        Level::Error => Status::Error,
        Level::Inactive => Status::Inactive,
        Level::Unknown => Status::Unknown,
    }
}

/// The cells of the line at a display position.
fn cells(list: &List, position: usize, now: i64) -> Vec<Cell<'_>> {
    let values = list.line_cells(position);
    if values.is_empty() {
        return Vec::new();
    }
    let gone = list.is_gone(position);
    let tree = list.is_tree();
    list.shown
        .iter()
        .map(|&index| (index, &values[index], &list.view.columns[index]))
        .map(|(index, cell, column)| match cell {
            // In a list whose rows expand, the name carries the tree.
            _ if index == 0 && tree => tree_cell(list, position, cell),
            // A deleted row says so where its status was.
            CellValue::Status { .. } if gone => Cell::Status(Status::Inactive, Cow::Borrowed("Deleted")),
            CellValue::Empty => Cell::Empty,
            CellValue::Text(value) if matches!(column.source, Source::Namespace) => {
                Cell::Secondary(Cow::Borrowed(value.as_str()))
            }
            CellValue::Text(value) if column.numeric => Cell::Number(Cow::Borrowed(value.as_str())),
            // Addresses and versions read best in figures of one width.
            CellValue::Text(value) if MONO_COLUMNS.contains(&column.title.as_str()) => {
                Cell::Mono(Cow::Borrowed(value.as_str()))
            }
            CellValue::Text(value) => Cell::Text(Cow::Borrowed(value.as_str())),
            CellValue::Number(number) => Cell::Number(Cow::Owned(number.to_string())),
            CellValue::Time(at) => Cell::Number(Cow::Owned(age(now - at))),
            CellValue::Status { label, level } => Cell::Status(status_of(*level), Cow::Borrowed(label.as_str())),
        })
        .collect()
}

/// The name of a line in a list whose rows expand: how deep it is, its
/// chevron, the icon of its kind for a line under a row (the rows of the
/// list are all of its kind, and take none), and what must show beside
/// the name.
fn tree_cell<'a>(list: &'a List, position: usize, name: &'a CellValue) -> Cell<'a> {
    let label = match name {
        CellValue::Text(name) => Cow::Borrowed(name.as_str()),
        other => Cow::Owned(other.text()),
    };
    let Some(look) = list.line_look(position) else { return Cell::Text(label) };
    if let Some(note) = look.note {
        return Cell::Tree(TreeCell {
            flag: None,
            depth: look.depth as u8,
            label: Cow::Borrowed(note),
            note: true,
            ..TreeCell::default()
        });
    }
    let (icon, kind) = match (look.container, look.kind) {
        _ if look.depth == 0 => (None, ""),
        // A part of the object above it (a listener) has no icon, like
        // the rows of a list: its place says what it is.
        _ if look.part.is_some() => (None, look.part.unwrap_or_default()),
        (Some(init), _) => (Icon::by_name("container"), if init { "Init container" } else { "Container" }),
        (None, Some(kind)) => (crate::icons::icon_of(&kind.kind, kind.custom), kind.kind.as_str()),
        (None, None) => (None, ""),
    };
    // A line that is shown further up says so; how it stands is said there.
    let trailing = look.trailing.filter(|_| look.again.is_none());
    let badge = match look.oom {
        0 => None,
        _ if look.again.is_some() => None,
        _ if look.single => Some(Cow::Borrowed("OOM")),
        count => Some(Cow::Owned(format!("{count} OOM"))),
    };
    Cell::Tree(TreeCell {
        flag: None,
        depth: look.depth as u8,
        toggle: look.toggle,
        icon,
        kind: Cow::Borrowed(kind),
        label,
        badge,
        status: trailing.map(|(level, word)| (status_of(*level), Cow::Borrowed(word.as_str()))),
        note: false,
        // Why the line does not open; else where it lives, when no
        // column says so.
        aside: match (look.again, look.namespace) {
            (Some(again), _) => Some((Cow::Borrowed(again.words()), Cow::Borrowed(again.explanation()))),
            (None, Some(namespace)) => {
                Some((Cow::Borrowed(namespace), Cow::Owned(format!("In namespace {namespace}"))))
            }
            (None, None) => None,
        },
    })
}

/// What the view header calls the list: the name the sidebar gives the
/// kind, else the kind itself.
fn list_title(tab: &ClusterTab, list: &List) -> String {
    tab.browser
        .catalog()
        .into_iter()
        .flat_map(|catalog| tab.section.kinds(catalog))
        .flat_map(|group| group.kinds)
        .find(|(_, kind)| *kind == list.kind)
        .map_or_else(|| list.kind.kind.clone(), |(label, _)| label)
}

/// What the view header says of the namespaces the list is limited to:
/// the one chosen, or how many; where the header is `tight`, only the
/// number. Nothing for all of them, or for a kind that has none.
fn namespaces_label(tab: &ClusterTab, list: &List, tight: bool) -> Option<String> {
    let chosen = &tab.browser.namespaces;
    (list.kind.namespaced && !chosen.is_empty()).then(|| match chosen.len() {
        count if tight => count.to_string(),
        1 => chosen.iter().next().cloned().unwrap_or_default(),
        count => format!("{count} namespaces"),
    })
}

/// How the view header fits its page ([`App::header_fit`]).
struct HeaderFit {
    /// The namespaces show as a number.
    tight: bool,
    /// The views control shows without its words.
    compact: bool,
    /// The width of what stands before the views control.
    lead: f32,
    /// What is left for the filter field.
    room: f32,
    /// How many of the header's icon buttons show; the others are rows
    /// of More actions.
    icons: usize,
}

/// The columns whose text is an address, a version or an image.
const MONO_COLUMNS: [&str; 6] = ["IP", "Cluster IP", "Internal IP", "Version", "Image", "Images"];

impl App {
    /// The view of a section that browses resources, without what lies
    /// over it. `panel` is the width of the side panel beside it, if one
    /// is open: the view ends where the panel starts.
    fn browser_main<'a>(&'a self, tab: &'a ClusterTab, panel: Option<f32>) -> Element<'a, Message> {
        let t = self.theme();
        let body: Element<'a, Message> = match &tab.browser.api {
            Api::NotLoaded if tab.state == plancia_core::ConnectionState::Connecting => {
                widget::muted(t, "Waiting for the connection...")
            }
            Api::NotLoaded => widget::muted(t, "Not connected."),
            Api::Loading => widget::loading(t, "Asking the cluster which kinds it serves."),
            Api::Failed(error) => {
                let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
                widget::banner(t, Banner::Error, error.clone(), Some(retry))
            }
            Api::Loaded(catalog) => self.kinds_and_list(tab, catalog),
        };
        // A list brings its own header; anything else gets the section's.
        let content = match (&tab.browser.list, &tab.browser.opening) {
            (Some(_), _) if matches!(tab.browser.api, Api::Loaded(_)) => self.connection_problem(tab).push(body),
            // A kind whose columns are being read: its name is the title,
            // as it will be on the list, with no connection status.
            (None, Some(kind)) if matches!(tab.browser.api, Api::Loaded(_)) => {
                self.connection_problem(tab).push(widget::title(t, kind.kind.clone())).push(body)
            }
            _ => self.page_header(tab, tab.section.label()).push(body),
        };
        let right = panel.map_or(SPACE_5, |width| width + SPACE_4);
        container(content.spacing(SPACE_4))
            .padding(Padding { top: SPACE_4, bottom: 0.0, left: SPACE_5, right })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    /// The page of a section that browses resources.
    pub(crate) fn browser_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        // The side panel pushes the view: the list, its filter and its
        // buttons take the room left of it, so nothing hides under it.
        let with_panel =
            tab.browser.list.as_ref().filter(|list| {
                tab.browser.panel_open && (tab.browser.detail.is_some() || list.selected_rows().len() > 1)
            });
        let page: Element<'a, Message> = match with_panel {
            Some(list) => {
                let id = tab.id;
                responsive(move |page| {
                    let (width, pushes) = panel_layout(&self.drawer, page.width);
                    let panel = match &tab.browser.detail {
                        Some(panel) => self.detail_panel(tab, list, panel, width),
                        None => self.selection_panel(tab, list, width),
                    };
                    let drawer = drawer::layer(
                        t,
                        &self.drawer,
                        page.width,
                        move |event| Message::Browse(id, Action::Drawer(event)),
                        panel,
                    );
                    // Where the list could not keep its minimum beside
                    // the panel, the panel lies over it, shielded.
                    stack![self.browser_main(tab, pushes.then_some(width)), drawer].into()
                })
                .into()
            }
            None => self.browser_main(tab, None),
        };
        let mut layers = vec![page];
        if !tab.browser.toasts.is_empty() {
            let id = tab.id;
            layers.push(toast::stack(
                t,
                &tab.browser.toasts,
                move |toast| Message::Browse(id, Action::DismissToast(toast)),
                move |toast, hovered| Message::Browse(id, Action::HoverToast(toast, hovered)),
                move |toast| Message::Browse(id, Action::DismissToast(toast)),
            ));
        }
        if layers.len() == 1 { layers.remove(0) } else { stack(layers).into() }
    }

    fn kinds_and_list<'a>(&'a self, tab: &'a ClusterTab, catalog: &'a ApiCatalog) -> Element<'a, Message> {
        let t = self.theme();
        let groups = tab.section.kinds(catalog);
        if groups.is_empty() {
            let detail = if tab.section == Section::CustomResources {
                "This cluster has no custom resource definitions."
            } else {
                "This cluster serves none of the kinds of this section."
            };
            return widget::placeholder(t, "Nothing to list", detail);
        }
        // The kinds are chosen in the sidebar; the page is the list.
        self.list_area(tab)
    }

    /// The namespace picker of a cluster, closed: what is chosen. It
    /// changes the one choice every namespaced list of the cluster reads
    /// (`ClusterTab::browser.namespaces`). `width` and `trailing` (an icon
    /// name) let it sit in a toolbar or at the foot of the sidebar; the
    /// open menu is placed by [`App::with_namespace_menu`].
    pub(crate) fn namespace_picker<'a>(
        &'a self,
        tab: &'a ClusterTab,
        width: impl Into<Length>,
        trailing: &str,
    ) -> Element<'a, Message> {
        picker::closed(
            self.theme(),
            &tab.browser.namespaces,
            ALL_NAMESPACES,
            "namespaces",
            tab.browser.picker.open,
            width,
            trailing,
            Message::Browse(tab.id, Action::Namespaces(picker::Event::Open)),
        )
    }

    /// The namespace picker of a collapsed left menu: a small button with
    /// how many namespaces are chosen.
    pub(crate) fn compact_namespace_picker<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let open = Message::Browse(tab.id, Action::Namespaces(picker::Event::Open));
        let button =
            picker::compact(self.theme(), &tab.browser.namespaces, ALL_NAMESPACES, tab.browser.picker.open, open);
        container(button).center_x(Length::Fill).into()
    }

    /// Put the open menu of the namespace picker over `content`, the view
    /// of a cluster: at the bottom left, above the picker's field at the
    /// foot of the sidebar, lying over the page. A press anywhere else
    /// closes it. Returns `content` as it is while the menu is closed.
    pub(crate) fn with_namespace_menu<'a>(
        &'a self,
        tab: &'a ClusterTab,
        content: Element<'a, Message>,
    ) -> Element<'a, Message> {
        if !tab.browser.picker.open {
            return content;
        }
        let id = tab.id;
        // How many objects of the view on screen each namespace holds,
        // when the list being watched covers every namespace.
        let counts = tab.browser.list.as_ref().and_then(|list| list.namespace_counts());
        let menu = drawer::shield(picker::menu(
            self.theme(),
            &tab.browser.picker,
            &tab.browser.namespace_names,
            &tab.browser.namespaces,
            "namespaces",
            ALL_NAMESPACES,
            move |name| counts.as_ref().map(|counts| counts.get(name).copied().unwrap_or(0)),
            move |event| Message::Browse(id, Action::Namespaces(event)),
        ));
        let close = Message::Browse(id, Action::Namespaces(picker::Event::Close));
        let backdrop = mouse_area(Space::new().width(Length::Fill).height(Length::Fill)).on_press(close);
        let placed = container(menu).align_bottom(Length::Fill).padding(Padding {
            left: SPACE_2,
            bottom: NAMESPACE_FOOTER + SPACE_1,
            ..Padding::ZERO
        });
        stack![content, backdrop, placed].into()
    }

    /// The error of a failed connection with a way to retry, or nothing.
    fn connection_problem<'a>(&'a self, tab: &'a ClusterTab) -> iced::widget::Column<'a, Message> {
        let t = self.theme();
        let mut content = column![];
        if let plancia_core::ConnectionState::Failed { error } = &tab.state {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
            content = content.push(widget::banner(t, Banner::Error, error.clone(), Some(retry)));
        }
        content
    }

    /// The header above a list: the view's name, the namespaces it is
    /// limited to, how many rows there are; on the right the text filter
    /// and the buttons of the view. A line closes it.
    fn view_header<'a>(&'a self, tab: &'a ClusterTab, list: &'a List) -> Element<'a, Message> {
        // The header knows its width: on a narrow page (the side panel
        // open) the count goes first, then the filter field gets shorter,
        // so that nothing is drawn over the title.
        let header = responsive(move |size| self.header_row(tab, list, size.width));
        column![container(header).height(HEADER_HEIGHT), Space::new().height(SPACE_3), widget::divider_h(self.theme())]
            .into()
    }

    /// The row of the view header for a page `width` pixels wide.
    fn header_row<'a>(&'a self, tab: &'a ClusterTab, list: &'a List, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let name = list_title(tab, list);
        let fit = self.header_fit(tab, list, width);
        let mut left = row![widget::title(t, name)].spacing(SPACE_3).align_y(Alignment::Center);

        // The namespaces the view is limited to, as a way to change them:
        // on the narrowest page, how many they are.
        let chosen = &tab.browser.namespaces;
        if let Some(label) = namespaces_label(tab, list, fit.tight) {
            let mut content = row![].spacing(6).align_y(Alignment::Center);
            if let Some(glyph) = Icon::by_name("square-dashed") {
                content = content.push(widget::icon(t, glyph, ICON_SM, T::TextSecondary));
            }
            content = content.push(text(label).size(UI).color(t.color(T::TextSecondary)).wrapping(Wrapping::None));
            let open = Message::Browse(id, Action::Namespaces(picker::Event::Open));
            let filter = button(content)
                .padding(Padding::from([SPACE_1, SPACE_2]))
                .style(style::btn(t, Btn::Ghost))
                .on_press(open);
            let names = chosen.iter().cloned().collect::<Vec<_>>().join("\n");
            left = left.push(
                tooltip(
                    filter,
                    container(text(names).size(UI_SMALL))
                        .padding(Padding::from([SPACE_1, SPACE_2]))
                        .style(style::popover(t, RADIUS_SM)),
                    tooltip::Position::Bottom,
                )
                .delay(std::time::Duration::from_millis(500)),
            );
        }

        let count = if list.rows_shown() == list.total() {
            list.total().to_string()
        } else {
            format!("{} of {}", list.rows_shown(), list.total())
        };
        let mut right = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if list.kind.is("", "Pod") {
            // One press for the pods that were OOM-killed, another to see all.
            let on = tab.browser.filter.trim().eq_ignore_ascii_case(crate::browser::OOM_FILTER);
            let next = if on { String::new() } else { crate::browser::OOM_FILTER.to_string() };
            right = right.push(widget::text_button(
                t,
                "OOM-killed",
                if on { Btn::Secondary } else { Btn::Ghost },
                Some(Message::SetFilter(id, next)),
            ));
        }
        // The saved views of the kind, after the namespaces.
        left = left.push(self.views_control(tab, fit.compact));
        // What is left for the filter field after the title, the
        // namespaces, the views and the buttons; the count shows only
        // when the field has its whole width and there is still room.
        let room = fit.room;
        // With the views control at its smallest the field gives way too.
        let least = if fit.compact { HEADER_FILTER_FLOOR } else { HEADER_FILTER_MIN };
        let field = room.clamp(least, HEADER_FILTER_WIDTH);
        let hint = (field >= HEADER_FILTER_MIN).then_some("/");
        let search = input::filter(t, "Filter this list", &tab.browser.filter, Some(FILTER_ID), hint, move |value| {
            Message::SetFilter(id, value)
        });
        if room - HEADER_FILTER_WIDTH >= SPACE_3 + plancia_ui::measure::width(&count, MONO, font::MONO) {
            left = left
                .push(text(count).size(MONO).font(font::MONO).wrapping(Wrapping::None).color(t.color(T::TextMuted)));
        }
        let mut right = right.push(container(search).width(field));
        // The icon buttons that have room, each whole; the rest are rows
        // of More actions.
        for choice in &crate::browser::HEADER_ACTIONS[..fit.icons] {
            let (button, name): (Element<'a, Message>, &str) = match choice {
                // Nothing is created in a read-only cluster: the button says why.
                MoreChoice::Create if tab.browser.protect.read_only => {
                    (widget::icon_button(t, Icon::Plus, crate::protect::READ_ONLY, None), HEADER_CREATE_ID)
                }
                MoreChoice::Create => (
                    widget::icon_button_with_keys(
                        t,
                        Icon::Plus,
                        crate::create_view::TITLE,
                        keys::keys_of(keys::Command::CreateResource).as_deref(),
                        Some(Message::OpenCreate),
                    ),
                    HEADER_CREATE_ID,
                ),
                MoreChoice::Columns => (
                    widget::icon_button(
                        t,
                        Icon::Columns3,
                        "Choose columns",
                        Some(Message::Browse(id, Action::Chooser(tab.browser.chooser.is_none()))),
                    ),
                    HEADER_COLUMNS_ID,
                ),
                MoreChoice::Refresh => (
                    widget::icon_button(
                        t,
                        Icon::Refresh,
                        crate::browser::REFRESH,
                        (!list.is_refreshing()).then_some(Message::Browse(id, Action::Refresh)),
                    ),
                    HEADER_REFRESH_ID,
                ),
            };
            right = right.push(container(button).id(name));
        }
        let hidden = crate::browser::HEADER_ACTIONS.len() - fit.icons;
        if hidden > 0 {
            let open = tab.browser.more_menu.is_none().then_some(hidden);
            let more =
                widget::icon_button(t, Icon::Ellipsis, "More actions", Some(Message::Browse(id, Action::More(open))));
            right = right.push(container(more).id(HEADER_MORE_ID));
        }
        row![left, Space::new().width(Length::Fill), right].align_y(Alignment::Center).height(Length::Fill).into()
    }

    /// How the view header is laid out on a page `width` pixels wide.
    /// It gives way in steps as the page narrows: the views control
    /// loses its words, then the filter field shrinks to its floor, and
    /// on the narrowest page the namespaces show as a number.
    fn header_fit(&self, tab: &ClusterTab, list: &List, width: f32) -> HeaderFit {
        let title = plancia_ui::measure::width(&list_title(tab, list), TITLE, font::UI_SEMIBOLD);
        let chip = |label: Option<String>| {
            label.map_or(0.0, |label| {
                SPACE_3 + 2.0 * SPACE_2 + ICON_SM + 6.0 + plancia_ui::measure::width(&label, UI, font::UI)
            })
        };
        // The icon buttons after the field, each 28 px and whole, and on
        // the Pods list the button before it.
        let all = crate::browser::HEADER_ACTIONS.len();
        let icons = |shown: usize| shown as f32 * (SPACE_2 + CONTROL_HEIGHT);
        let pods = match list.kind.is("", "Pod") {
            true => SPACE_2 + 2.0 * SPACE_3 + plancia_ui::measure::width("OOM-killed", UI, font::UI_MEDIUM),
            false => 0.0,
        };
        let room = |lead: f32, compact: bool, buttons: usize| {
            width - lead - SPACE_3 - self.views_control_width(tab, compact) - icons(buttons) - pods - SPACE_3
        };
        let wide = title + chip(namespaces_label(tab, list, false));
        if room(wide, false, all) >= HEADER_FILTER_MIN {
            return HeaderFit { tight: false, compact: false, lead: wide, room: room(wide, false, all), icons: all };
        }
        if room(wide, true, all) >= HEADER_FILTER_FLOOR {
            return HeaderFit { tight: false, compact: true, lead: wide, room: room(wide, true, all), icons: all };
        }
        let narrow = title + chip(namespaces_label(tab, list, true));
        if room(narrow, true, all) >= HEADER_FILTER_FLOOR {
            return HeaderFit { tight: true, compact: true, lead: narrow, room: room(narrow, true, all), icons: all };
        }
        // Still too narrow: the icon buttons go into More actions, the
        // last first, each whole. The button of that menu takes a place.
        let shown = (0..all - 1).rev().find(|shown| room(narrow, true, shown + 1) >= HEADER_FILTER_FLOOR).unwrap_or(0);
        HeaderFit { tight: true, compact: true, lead: narrow, room: room(narrow, true, shown + 1), icons: shown }
    }

    fn list_area<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let Some(list) = &tab.browser.list else {
            return match &tab.browser.opening {
                Some(kind) => widget::loading(t, format!("Reading the columns of {}.", kind.kind)),
                None => widget::muted(t, "Choose a kind."),
            };
        };

        let header = self.view_header(tab, list);
        let mut area = column![header].spacing(SPACE_3).width(Length::Fill).height(Length::Fill);
        let forwarding: Vec<_> = tab.forwards.running().collect();
        if !forwarding.is_empty() {
            // The forwards that are open, on every list of the cluster.
            let mut bar =
                row![text("Forwarding").size(UI_SMALL).font(font::UI_MEDIUM).color(t.color(T::TextSecondary))]
                    .spacing(SPACE_3)
                    .align_y(Alignment::Center);
            for forward in forwarding {
                let address = forward.address().unwrap_or_else(|| "starting".to_string());
                let label = format!("{address} \u{2192} {}:{}", forward.spec.target.name, forward.spec.port);
                bar = bar.push(
                    row![
                        text(label).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::None),
                        widget::text_button(
                            t,
                            "Stop",
                            Btn::Ghost,
                            Some(Message::Forwards(id, crate::forwards::Event::Stop(forward.id)))
                        ),
                    ]
                    .spacing(SPACE_1)
                    .align_y(Alignment::Center),
                );
            }
            area = area.push(
                container(bar).width(Length::Fill).padding(Padding::from([SPACE_1, SPACE_3])).style(style::tag(t)),
            );
        }
        if let WatchStatus::Failed(error) = &list.status {
            // Could not be loaded: an error with a way to try now, never
            // an empty state. The store keeps trying by itself as well.
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Browse(id, Action::Refresh)));
            area = area.push(widget::banner(t, Banner::Error, format!("{error}."), Some(retry)));
        }
        let body: Element<'a, Message> = if list.len() > 0 {
            let now = self.now;
            let ring = self.shows_ring(keys::TABLE);
            // A row's own menu does not take the selection's colour away.
            let focused = self.shell.focus.is_current(keys::TABLE) || tab.browser.context.is_some();
            Table::new(t, &list.columns, list.len(), move |position| cells(list, position, now))
                .offset(list.offset)
                .sort(list.shown_sort())
                .selection(move |position| list.is_selected(position))
                .resizing(list.resizing)
                .dimmed(move |position| list.is_gone(position))
                .notice(match list.waiting() {
                    0 => None,
                    count => Some((format!("{count} new"), Message::Browse(id, Action::ShowNew))),
                })
                .on_hover(move |hovered| Message::Browse(id, Action::TableHover(hovered)))
                .hovered(list.is_hovered())
                .sideways(list.sideways, list.is_dragged_sideways())
                .on_sideways(move |event| Message::Browse(id, Action::Sideways(event)))
                .on_resize(move |column, event| Message::Browse(id, Action::Resize(column, event)))
                .reordering(list.reordering)
                .on_reorder(move |event| Message::Browse(id, Action::Reorder(event)))
                .focused(focused)
                .ring(list.current_position().filter(|_| ring))
                .refreshing(list.is_refreshing())
                .id(table_id())
                .on_sort(move |column| Message::SortBy(id, column))
                .on_select(move |position| Message::SelectRow(id, position))
                .on_scroll(move |offset, height| Message::Browse(id, Action::TableScrolled(offset, height)))
                .on_context(move |position| Message::Browse(id, Action::Context(position)))
                .on_toggle(move |position| Message::Browse(id, Action::Toggle(position)))
                .on_pointer(move |point| Message::Browse(id, Action::Pointer(point)))
                .view()
        } else if list.total() > 0 {
            // A filter hides everything: name it and offer to clear it.
            let clear = widget::text_button(
                t,
                "Clear the filter",
                Btn::Secondary,
                Some(Message::Browse(id, Action::ClearFilter)),
            );
            let detail = format!("None of the {} {} contains it.", list.total(), list.kind.plural);
            let heading = format!("Nothing matches \u{201c}{}\u{201d}", tab.browser.filter.trim());
            empty::empty(t, Icon::Search, heading, detail, Some(clear))
        } else {
            match &list.status {
                // Bars where the rows will be, once loading has taken a
                // moment; nothing before that, so a quick list does not flash.
                WatchStatus::Loading if list.loading_long() => {
                    Table::new(t, &list.columns, 0, |_| Vec::new()).loading(true).view()
                }
                WatchStatus::Loading | WatchStatus::Failed(_) => Space::new().into(),
                WatchStatus::Live => {
                    // Nothing exists; when namespaces are chosen that may be
                    // why, so say so and offer the way out.
                    let chosen = &tab.browser.namespaces;
                    let heading = format!("No {}", list.kind.plural);
                    let icon = Icon::by_name("inbox").unwrap_or(Icon::Info);
                    if list.kind.namespaced && !chosen.is_empty() {
                        let scope = match chosen.len() {
                            1 => format!(
                                "There are none in namespace {}.",
                                chosen.iter().next().map(String::as_str).unwrap_or_default()
                            ),
                            count => format!("There are none in the {count} chosen namespaces."),
                        };
                        let all = widget::text_button(
                            t,
                            "Show all namespaces",
                            Btn::Secondary,
                            Some(Message::Browse(id, Action::Namespaces(picker::Event::All))),
                        );
                        empty::empty(t, icon, heading, scope, Some(all))
                    } else {
                        empty::empty(t, icon, heading, "The cluster has none of this kind.", None)
                    }
                }
            }
        };
        // With several rows selected a bar above the table says how many.
        let chosen = list.selected_rows();
        let selected = chosen.len();
        if selected > 1 {
            // Lines of other kinds under the rows may be among them.
            let what = if chosen.iter().all(|line| line.top) { list.kind.plural.as_str() } else { "resources" };
            let clear = widget::text_button(
                t,
                "Clear selection",
                Btn::Ghost,
                Some(Message::Browse(id, Action::ClearSelection)),
            );
            // The button sits by the count, clear of the side panel.
            let bar = row![text(format!("{selected} {what} selected")).size(UI).font(font::UI_MEDIUM), clear]
                .spacing(SPACE_3)
                .align_y(Alignment::Center)
                .padding(Padding::from([SPACE_1, SPACE_3]));
            area = area.push(container(bar).width(Length::Fill).style(style::tag(t)));
        }
        // The column chooser hangs from the right end of the header, under
        // its button: a checkbox per column, the name's fixed.
        let body: Element<'a, Message> = match tab.browser.chooser {
            Some(highlighted) => {
                let items: Vec<MenuItem<Message>> = tab
                    .browser
                    .chooser_items()
                    .into_iter()
                    .map(|item| {
                        item.with_message(|choice| {
                            Message::Browse(
                                id,
                                match choice {
                                    ChooserChoice::Toggle(column) => Action::ToggleColumn(column),
                                    ChooserChoice::Reset => Action::ResetColumns,
                                },
                            )
                        })
                    })
                    .collect();
                let close = Message::Browse(id, Action::Chooser(false));
                let layer = responsive(move |area| {
                    let at = iced::Point::new((area.width - MENU_WIDTH - SPACE_6).max(0.0), 0.0);
                    menu::at(at, menu::menu(t, items.clone(), highlighted), close.clone())
                });
                stack![body, layer].into()
            }
            None => body,
        };
        // More actions hangs from the right end of the header, under its
        // button.
        let body: Element<'a, Message> = match tab.browser.more_menu {
            Some((hidden, highlighted)) => {
                let items: Vec<MenuItem<Message>> = tab
                    .browser
                    .more_items(hidden)
                    .into_iter()
                    .map(|item| item.with_message(|choice| Message::Browse(id, Action::MoreRun(choice))))
                    .collect();
                let close = Message::Browse(id, Action::More(None));
                let layer = responsive(move |area| {
                    let at = iced::Point::new((area.width - MENU_WIDTH).max(0.0), 0.0);
                    menu::at(at, menu::menu(t, items.clone(), highlighted), close.clone())
                });
                stack![body, layer].into()
            }
            None => body,
        };
        // The menu of the saved views hangs under its control in the header.
        let body: Element<'a, Message> = match tab.browser.views_menu {
            Some(highlighted) => {
                let items = self.views_menu_items(tab);
                let close = Message::Views(id, crate::views::Event::Menu(false));
                let layer = responsive(move |area| {
                    // Under the control, wherever this width puts it.
                    let lead = self.header_fit(tab, list, area.width).lead + SPACE_3;
                    let at = iced::Point::new(lead.min((area.width - MENU_WIDTH).max(0.0)), 0.0);
                    menu::at(at, menu::menu(t, items.clone(), highlighted), close.clone())
                });
                stack![body, layer].into()
            }
            None => body,
        };
        // The context menu opens where the pointer was, kept inside the list.
        let body: Element<'a, Message> = match &tab.browser.context {
            Some(context) => {
                let items: Vec<MenuItem<Message>> = tab
                    .browser
                    .context_items()
                    .into_iter()
                    .map(|item| item.with_message(|command| Message::Browse(id, Action::Run(command))))
                    .collect();
                let (at, highlighted) = (context.at, context.highlighted);
                let close = Message::Browse(id, Action::CloseContext);
                let layer = responsive(move |area| {
                    let size = iced::Size::new(MENU_WIDTH, menu::height(&items));
                    let place = menu::place(at, size, area);
                    menu::at(place, menu::menu(t, items.clone(), highlighted), close.clone())
                });
                stack![body, layer].into()
            }
            None => body,
        };
        area.push(body).into()
    }

    /// The side panel for a selection of several rows: how many, and how
    /// they stand.
    fn selection_panel<'a>(&'a self, tab: &'a ClusterTab, list: &'a List, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        let rows = list.selected_rows();
        let mut by_status: Vec<(plancia_core::Level, String, usize)> = Vec::new();
        for row in &rows {
            if let Some((level, word)) = list.status_of(row) {
                match by_status.iter_mut().find(|(_, w, _)| *w == word) {
                    Some(entry) => entry.2 += 1,
                    None => by_status.push((level, word, 1)),
                }
            }
        }
        by_status.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.1.cmp(&b.1)));
        let breakdown: Element<'a, Message> = if by_status.is_empty() {
            widget::muted(t, "This kind has no status column.")
        } else {
            column(by_status.into_iter().map(|(level, word, count)| {
                row![
                    plancia_ui::status::status(t, status_of(level), word),
                    Space::new().width(Length::Fill),
                    text(count.to_string()).size(MONO).font(font::MONO).color(t.color(T::TextSecondary))
                ]
                .align_y(Alignment::Center)
                .into()
            }))
            .spacing(6)
            .into()
        };
        let same = rows.iter().all(|line| line.top);
        let icon = if same { crate::icons::kind_icon(&list.kind.kind) } else { None };
        let meta = detail::meta_line(t, icon, "selected", None, None);
        let title = format!("{} {}", rows.len(), if same { list.kind.plural.as_str() } else { "resources" });
        let body = detail::sections(t, [detail::section(t, "By status", breakdown)]);
        detail::side_panel(t, title, meta, width, Message::CloseDetail(tab.id), body)
    }

    fn detail_panel<'a>(
        &'a self,
        tab: &'a ClusterTab,
        list: &'a List,
        panel: &'a Detail,
        width: f32,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let choices = [
            ("Summary", panel.tab == DetailTab::Summary, Message::ShowDetailTab(id, DetailTab::Summary)),
            ("YAML", panel.tab == DetailTab::Yaml, Message::ShowDetailTab(id, DetailTab::Yaml)),
        ];
        let tabs = detail::segmented(t, choices);
        // One height on every tab, so the control does not move when the
        // YAML tab adds its buttons.
        let mut bar = row![tabs, Space::new().width(Length::Fill)]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .height(PANEL_BAR_HEIGHT);
        let edit = |event| Message::Browse(id, Action::Edit(event));
        let read_only = tab.browser.protect.read_only;
        match (&panel.edit, panel.tab) {
            // While editing: leave, let the server check, or apply.
            (Some(editing), _) => {
                // Text that is not YAML is not sent: the editor says where.
                let busy = matches!(editing.state, EditState::Loading | EditState::Checking | EditState::Applying)
                    || editing.editor.has_errors();
                bar = bar
                    .push(widget::text_button(t, "Cancel", Btn::Ghost, Some(edit(EditEvent::Cancel))))
                    .push(widget::text_button(
                        t,
                        "Validate",
                        Btn::Secondary,
                        (!busy).then(|| edit(EditEvent::Validate)),
                    ))
                    .push(widget::text_button(
                        t,
                        "Apply",
                        Btn::Primary,
                        (!busy && !read_only).then(|| edit(EditEvent::Apply)),
                    ));
            }
            (None, DetailTab::Yaml) => {
                let (label, fold) = if panel.yaml.has_folds() { ("Expand all", false) } else { ("Collapse all", true) };
                bar = bar
                    .push(widget::text_button(t, label, Btn::Ghost, Some(Message::Browse(id, Action::FoldAll(fold)))))
                    .push(widget::icon_button(
                        t,
                        Icon::by_name("pencil").unwrap_or(Icon::Copy),
                        if read_only { crate::protect::READ_ONLY } else { "Edit the YAML" },
                        (!panel.deleted && !read_only && panel.secret.is_none()).then(|| edit(EditEvent::Begin)),
                    ))
                    .push(widget::icon_button(
                        t,
                        Icon::Copy,
                        "Copy the YAML",
                        Some(Message::Browse(id, Action::CopyYaml)),
                    ));
            }
            // What has containers has logs, and a pod has a shell: both
            // open as tabs of the dock under the page.
            (None, DetailTab::Summary) => {
                // A service account, or a pod that runs as one: what it
                // may do is one press away, in the Access view.
                if let Some((_, account)) = &panel.account {
                    let glyph = crate::icons::named(crate::icons::action::CHECK_ACCESS);
                    let check = Some(Message::Browse(id, Action::CheckAccess));
                    bar = bar.push(match (panel.kind.is("", "Pod"), glyph) {
                        // A pod's row also has Logs and Shell, which do
                        // not fit beside a third label at the panel's
                        // usual width: here it is the icon, with the
                        // words in its tooltip.
                        (true, Some(glyph)) => {
                            let said = format!("Check access: what the pod's service account, {account}, may do");
                            widget::icon_button(t, glyph, said, check)
                        }
                        _ => {
                            let button = widget::labelled_button(t, glyph, "Check access", Btn::Ghost, check);
                            plancia_ui::tip::tip(t, button, "What this service account may do")
                        }
                    });
                }
                if !panel.log_sources.is_empty() {
                    bar = bar.push(widget::labelled_button(
                        t,
                        Some(Icon::ScrollText),
                        "Logs",
                        Btn::Ghost,
                        Some(Message::Browse(id, Action::OpenLogs)),
                    ));
                }
                if panel.shell_in.is_some() {
                    let shell = widget::labelled_button(
                        t,
                        Some(Icon::Terminal),
                        "Shell",
                        Btn::Ghost,
                        (!read_only).then_some(Message::Browse(id, Action::OpenShell)),
                    );
                    // A shell can change anything: a read-only cluster has none.
                    bar = bar.push(match read_only {
                        true => plancia_ui::tip::tip(t, shell, crate::protect::READ_ONLY),
                        false => shell,
                    });
                }
                // The files of the same container: reading them changes
                // nothing, so a read-only cluster has them too.
                if panel.shell_in.is_some() {
                    bar = bar.push(widget::labelled_button(
                        t,
                        Some(crate::files_view::tab_icon()),
                        "Files",
                        Btn::Ghost,
                        Some(Message::Browse(id, Action::OpenFiles)),
                    ));
                }
                if panel.is_node() {
                    let shell = widget::labelled_button(
                        t,
                        Some(Icon::Terminal),
                        "Shell on node\u{2026}",
                        Btn::Ghost,
                        (!read_only).then_some(Message::Browse(id, Action::OpenNodeShell)),
                    );
                    bar = bar.push(match read_only {
                        true => plancia_ui::tip::tip(t, shell, crate::protect::READ_ONLY),
                        false => shell,
                    });
                }
            }
        }
        // Pinned, the object stays at hand in the left menu.
        if panel.edit.is_none() {
            let pinned = tab.browser.is_pinned(&panel.kind, &panel.key);
            bar = bar.push(self.pin_button(pinned, Message::Browse(id, Action::Pin)));
        }
        let mut head =
            column![bar].spacing(SPACE_2).padding(Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
        if panel.deleted {
            head = head.push(widget::banner(t, Banner::Warning, "This object was deleted.", None));
        }
        match panel.edit.as_ref().map(|editing| &editing.state) {
            Some(EditState::Loading) => head = head.push(widget::muted(t, "Reading the latest version...")),
            Some(EditState::Checking) => head = head.push(widget::muted(t, "Asking the server to check it...")),
            Some(EditState::Applying) => head = head.push(widget::muted(t, "Applying...")),
            Some(EditState::Checked) => {
                let said = "The server accepts this. Nothing was changed yet.";
                head = head.push(widget::banner(t, Banner::Success, said, None));
            }
            Some(EditState::Failed(error)) => {
                head = head.push(widget::banner(t, Banner::Error, widget::sentence(error.clone()), None));
            }
            Some(EditState::Editing) | None => {}
        }
        match &panel.state {
            _ if panel.edit.is_some() => {}
            DetailState::Loading => head = head.push(widget::muted(t, "Reading the whole object...")),
            DetailState::Failed(error) => head = head.push(widget::banner(t, Banner::Error, error.clone(), None)),
            DetailState::Ready => {}
        }
        let content: Element<'a, Message> = match panel.tab {
            _ if panel.edit.is_some() => {
                let editing = panel.edit.as_ref().expect("an edit");
                container(plancia_ui::editor::view(t, &editing.editor, move |event| {
                    Message::Browse(id, Action::Edit(EditEvent::Editor(event)))
                }))
                .padding(SPACE_4)
                .height(Length::Fill)
                .into()
            }
            DetailTab::Summary => self.detail_summary(id, panel, width),
            DetailTab::Yaml => container(code::code_view(
                t,
                &panel.yaml,
                "yaml",
                yaml_id(),
                panel.yaml_offset,
                move |action| Message::Browse(id, Action::Yaml(action)),
                move |line| Message::Browse(id, Action::Fold(line)),
                move |offset| Message::Browse(id, Action::YamlScrolled(offset)),
                move |pixels| Message::Browse(id, Action::YamlWheel(pixels)),
            ))
            .padding(SPACE_4)
            .height(Length::Fill)
            .into(),
        };
        let _ = list;
        let meta = detail::meta_line(
            t,
            crate::icons::icon_of(&panel.kind.kind, panel.kind.custom),
            panel.kind.kind.clone(),
            panel.key.namespace.clone(),
            panel.status.clone().map(|(level, word)| (status_of(level), word)),
        );
        detail::side_panel(t, panel.key.name.clone(), meta, width, Message::CloseDetail(id), column![head, content])
    }

    /// The Related section: the owners of the object, what it leads to
    /// and what leads to it, each a line that opens that object in the
    /// list of its kind. Only names show, of a Secret too.
    fn detail_related<'a>(&'a self, id: TabId, panel: &'a Detail, room: f32) -> Element<'a, Message> {
        use plancia_core::related::Title;
        let t = self.theme();
        let related = &panel.related;
        let groups = related.groups.iter().map(|group| {
            let caption = match &group.title {
                Title::Owners => "Owners",
                Title::Kind(kind) => crate::section::kind_label(kind),
            };
            let lines = group.targets.iter().map(|target| detail::Link {
                icon: crate::icons::icon_of(&target.kind.kind, target.kind.custom),
                kind: target.kind.kind.clone(),
                name: target.key.name.clone(),
                place: target.key.namespace.clone(),
                on_press: Some(Message::OpenObject(
                    id,
                    target.kind.group.clone(),
                    target.kind.kind.clone(),
                    target.key.clone(),
                )),
            });
            detail::links(t, caption, lines, room)
        });
        let mut body = column(groups).spacing(SPACE_3).width(Length::Fill);
        // What could not be looked through is said, not left out silently.
        for (kind, error) in related.failures() {
            let said = format!("{} could not be read: {error}", crate::section::kind_label(kind));
            body = body.push(widget::muted(t, widget::sentence(said)));
        }
        if related.loading() {
            body = body.push(widget::muted(t, "Looking for more..."));
        } else if related.groups.is_empty() && related.failures().is_empty() {
            body = body.push(widget::muted(t, "Nothing related."));
        }
        body.into()
    }

    /// One group of facts about the object: texts and states as fields,
    /// then the objects it names, each a line that opens that object.
    fn detail_facts<'a>(&'a self, id: TabId, group: &'a plancia_core::facts::Group, room: f32) -> Element<'a, Message> {
        let t = self.theme();
        let plain = group.facts.iter().filter(|fact| fact.link.is_none()).map(|fact| {
            let value: Element<'a, Message> = match fact.level {
                // A state, and after it what the controller said of it.
                Some(level) => {
                    let (word, said) = fact.value.split_once(": ").unwrap_or((fact.value.as_str(), ""));
                    let mark = plancia_ui::status::status(t, status_of(level), word.to_string());
                    match said {
                        "" => mark,
                        said => {
                            column![mark, text(said).size(UI_SMALL).color(t.color(T::TextSecondary))].spacing(2).into()
                        }
                    }
                }
                None => text(fact.value.as_str()).size(UI).color(t.color(T::Text)).into(),
            };
            (fact.label.clone(), value, Some(Message::Browse(id, Action::Copy(fact.value.clone()))))
        });
        let mut body = column![].spacing(SPACE_3).width(Length::Fill);
        if group.facts.iter().any(|fact| fact.link.is_none()) {
            body = body.push(detail::fields(t, plain));
        }
        // Links under the same label stand together under it.
        let linked: Vec<&plancia_core::facts::Fact> = group.facts.iter().filter(|fact| fact.link.is_some()).collect();
        let mut start = 0;
        while start < linked.len() {
            let label = &linked[start].label;
            let end = start + linked[start..].iter().take_while(|fact| &fact.label == label).count();
            let lines = linked[start..end].iter().filter_map(|fact| {
                let link = fact.link.as_ref()?;
                let custom = self
                    .tab(id)
                    .and_then(|tab| tab.browser.catalog())
                    .and_then(|catalog| catalog.find(&link.group, &link.kind))
                    .is_some_and(|kind| kind.custom);
                Some(detail::Link {
                    icon: crate::icons::icon_of(&link.kind, custom),
                    kind: link.kind.clone(),
                    name: fact.value.clone(),
                    place: link.key.namespace.clone(),
                    on_press: Some(Message::OpenObject(id, link.group.clone(), link.kind.clone(), link.key.clone())),
                })
            });
            body = body.push(detail::links(t, label.clone(), lines, room));
            start = end;
        }
        body.into()
    }

    fn detail_summary<'a>(&'a self, id: TabId, panel: &'a Detail, width: f32) -> Element<'a, Message> {
        let t = self.theme();
        let summary = &panel.summary;
        let ago = |at: i64| format!("{} ago", age(self.now - at));
        // Values are text that can be selected and copied.
        let properties = panel.properties.iter().enumerate().map(|(index, property)| {
            let label = match summary.created.filter(|_| property.label == CREATED) {
                Some(created) => format!("{CREATED} {}", ago(created)),
                None => property.label.to_string(),
            };
            let value = detail::selectable(t, &property.value, property.mono, move |action| {
                Message::Browse(id, Action::Property(index, action))
            });
            (label, value, Some(Message::Browse(id, Action::CopyProperty(index))))
        });

        let conditions = summary.conditions.iter().map(|condition| {
            let detail = [condition.reason.as_str(), condition.message.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(": ");
            ConditionRow {
                name: condition.kind.clone(),
                status: detail::condition_status(&condition.kind, &condition.status),
                state: condition.status.clone(),
                detail,
                since: condition.since.map(ago).unwrap_or_default(),
            }
        });
        // Pressing a label or an annotation copies it whole.
        let copy = move |text: String| Message::Browse(id, Action::Copy(text));
        // A chip is never wider than the body of the panel.
        let room = detail::body_width(width);
        let mut sections = vec![
            detail::section(t, "Properties", detail::fields(t, properties)),
            detail::section(t, "Labels", detail::pairs(t, summary.labels.clone(), room, Some(&copy))),
            detail::section(t, "Annotations", detail::pairs(t, summary.annotations.clone(), room, Some(&copy))),
        ];
        // What the kind has to say about the object, right after its
        // properties: one section for each group of facts.
        // Who sends to a Service, what an Ingress or a route sends to:
        // after what the kind says of itself, before the labels.
        if let Some(traffic) = &panel.traffic {
            let (title, body) = self.detail_traffic(id, traffic, room);
            sections.insert(1, detail::section(t, title, body));
        }
        for (at, group) in panel.facts.iter().enumerate() {
            sections.insert(1 + at, detail::section(t, &group.title, self.detail_facts(id, group, room)));
        }
        if let Some(pods) = &panel.pods {
            // The pods on a node, each a cell; pressing one opens it.
            let body = column![self.pod_comb_caption(pods), self.pod_comb(id, pods)].spacing(SPACE_2);
            sections.insert(1, detail::section(t, "Pods", body));
        }
        let target = Some(&panel.kind)
            .filter(|kind| kind.group.is_empty())
            .and_then(|kind| plancia_core::forward::Target::of(&kind.kind, &panel.key));
        if let (Some(target), Some(tab), false) = (target, self.tab(id), panel.ports.is_empty()) {
            // The ports a pod declares or a Service has, each with a way
            // to reach it from this machine, or the local address while
            // one is open.
            let rows = panel.ports.iter().map(|(container, name, port, protocol)| {
                let label = match name.as_str() {
                    "" => format!("{port}/{protocol}"),
                    name => format!("{port}/{protocol} {name}"),
                };
                let label = if container.is_empty() { label } else { format!("{label} ({container})") };
                let (control, copy) = self.port_control(tab, &target, *port, protocol);
                (label, control, copy)
            });
            sections.insert(1, detail::section(t, "Ports", detail::fields(t, rows)));
        }
        if panel.is_secret() {
            // The values of a Secret stay hidden until they are asked
            // for, one by one or all; they are edited decoded.
            let read_only = self.tab(id).is_some_and(|tab| tab.browser.protect.read_only);
            sections.insert(1, detail::section(t, "Data", self.detail_secret(id, panel, read_only)));
        } else if !panel.data.is_empty() {
            let entries = panel.data.iter().enumerate().map(|(index, entry)| {
                let value = detail::selectable(t, &entry.value, true, move |action| {
                    Message::Browse(id, Action::Data(index, action))
                });
                (entry.key.clone(), value, Some(Message::Browse(id, Action::CopyData(index))))
            });
            sections.insert(1, detail::section(t, "Data", detail::fields(t, entries)));
        }
        if panel.state == DetailState::Ready {
            sections.push(detail::section(t, "Conditions", detail::conditions(t, conditions)));
        }
        sections.push(detail::section(t, "Related", self.detail_related(id, panel, room)));
        if panel.kind.kind != "Event" {
            let events: Element<'a, Message> = match &panel.events {
                None => widget::muted(t, "Reading the events..."),
                Some(Err(error)) => widget::muted(t, widget::sentence(error.clone())),
                Some(Ok(events)) if events.is_empty() => widget::muted(t, "No events."),
                Some(Ok(events)) => column(events.iter().map(|event| {
                    let state = if event.warning { Status::Warning } else { Status::Inactive };
                    let times = match event.count {
                        i32::MIN..=1 => String::new(),
                        count => format!("\u{d7}{count}"),
                    };
                    let seen = event.last_seen.map(ago).unwrap_or_default();
                    column![
                        row![
                            plancia_ui::status::status(t, state, event.reason.clone()),
                            text(times).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)),
                            Space::new().width(Length::Fill),
                            text(seen).size(UI_SMALL).color(t.color(T::TextSecondary)),
                        ]
                        .spacing(SPACE_2)
                        .align_y(Alignment::Center),
                        text(event.message.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)),
                    ]
                    .spacing(2)
                    .into()
                }))
                .spacing(SPACE_2)
                .into(),
            };
            sections.push(detail::section(t, "Events", events));
        }
        // What it used, where the cluster has a Prometheus: after the
        // properties, before the rest.
        if panel.usage_asked {
            let usage: Element<'a, Message> = match &panel.usage {
                None => widget::muted(t, "Asking Prometheus..."),
                Some(Err(error)) => {
                    let context = self.tabs.iter().find(|tab| tab.id == id).map_or("", |tab| tab.context.as_str());
                    crate::overview_view::usage_failure(t, context, error, true)
                }
                Some(Ok(usage)) if usage.is_empty() => widget::muted(t, "Prometheus has no readings of it."),
                Some(Ok(usage)) => {
                    use plancia_core::prometheus::{self, Series};
                    let line = |label: &'static str, series: &Series, say: fn(f64) -> String| {
                        let (latest, peak) = prometheus::latest_and_peak(series).unwrap_or_default();
                        column![
                            row![
                                text(label).size(UI).color(t.color(T::TextSecondary)).width(72),
                                text(say(latest)).size(MONO).font(font::MONO).color(t.color(T::Text)),
                                Space::new().width(Length::Fill),
                                text(format!("peak {}", say(peak))).size(UI_SMALL).color(t.color(T::TextSecondary)),
                            ]
                            .spacing(SPACE_2)
                            .align_y(Alignment::Center),
                            crate::overview_view::usage_chart(t, usage, series, say, 40.0),
                        ]
                        .spacing(SPACE_1)
                    };
                    column![
                        line("CPU", &usage.cpu, prometheus::cores_label),
                        line("Memory", &usage.memory, prometheus::bytes_label)
                    ]
                    .spacing(SPACE_3)
                    .into()
                }
            };
            let span = match &panel.usage {
                Some(Ok(usage)) if !usage.is_empty() => crate::overview_view::span_text(usage.span()),
                _ => self.usage_range.words().to_string(),
            };
            let choice = crate::overview_view::range_choice(t, self.usage_range);
            let body = column![row![choice], usage].spacing(SPACE_3);
            sections.insert(1, detail::section(t, &format!("Usage, the last {span}"), body));
        }
        detail::sections(t, sections)
    }
}

impl App {
    /// The question the resource view asks before a change, as a layer
    /// over the window.
    pub(crate) fn ask_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        use crate::browser::{Ask, AskEvent, SCALE_ID};
        let t = self.theme();
        let id = tab.id;
        let answer = move |event| Message::Browse(id, Action::Ask(event));
        let ring = |position| self.dialog_ring(position).then_some(position);
        Some(match tab.browser.ask.as_ref()? {
            Ask::Confirm { ask, .. }
            | Ask::Apply { ask }
            | Ask::SaveSecret { ask }
            | Ask::NodeShell { ask, .. }
            | Ask::Upload { ask, .. } => plancia_ui::confirm::confirm_typed(
                t,
                ask,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                answer(AskEvent::Cancel),
                answer(AskEvent::Confirm),
                self.typed_name(tab),
            ),
            Ask::DiscardSecret { name } => plancia_ui::confirm::question(
                t,
                format!("Discard the changes to Secret {name}?"),
                crate::secret_view::DISCARD_SENTENCE,
                crate::secret_view::DISCARD,
                true,
                ring(plancia_ui::confirm::CANCEL).or(ring(plancia_ui::confirm::ACTION)),
                answer(AskEvent::Cancel),
                answer(AskEvent::Confirm),
            ),
            Ask::Scale { target, current, text: typed } => {
                let field = iced::widget::text_input("Replicas", typed)
                    .id(SCALE_ID)
                    .size(UI)
                    .padding(Padding::from([5.0, SPACE_2]))
                    .style(style::text_field(t))
                    .on_input(move |value| answer(AskEvent::Input(value)))
                    .on_submit(answer(AskEvent::Confirm))
                    .width(96);
                let wanted = typed.parse::<i32>().ok();
                let note = match wanted {
                    Some(0) => "Scaling to zero stops every pod.".to_string(),
                    Some(count) if count == *current => format!("It has {current} now."),
                    Some(_) => format!("It has {current} now."),
                    None => "Type a number.".to_string(),
                };
                let apply = wanted.filter(|count| count != current).map(|_| answer(AskEvent::Confirm));
                let place = match &target.key.namespace {
                    Some(namespace) => format!("{} in {namespace}", target.key.name),
                    None => target.key.name.clone(),
                };
                let body = column![
                    text(place).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::None),
                    row![text("Replicas").size(UI).color(t.color(T::TextSecondary)), field, widget::muted(t, note)]
                        .spacing(SPACE_3)
                        .align_y(Alignment::Center),
                    row![
                        Space::new().width(Length::Fill),
                        plancia_ui::chrome::dialog_button(
                            t,
                            "Cancel",
                            Btn::Secondary,
                            self.dialog_ring(0),
                            Some(answer(AskEvent::Cancel))
                        ),
                        plancia_ui::chrome::dialog_button(t, "Scale", Btn::Primary, self.dialog_ring(1), apply),
                    ]
                    .spacing(SPACE_2),
                ]
                .spacing(SPACE_4);
                let title = format!("Scale {}", target.kind.kind);
                plancia_ui::chrome::modal(
                    t,
                    plancia_ui::chrome::dialog(t, title, 440.0, body, answer(AskEvent::Cancel)),
                    answer(AskEvent::Cancel),
                )
            }
        })
    }
}

/// The keyboard of the resource view, on the focus it shares with the shell.
impl App {
    /// A key for a pop-up of the view or one of its own shortcuts, before
    /// the shell's shortcuts and the focused region see it; `None` when it
    /// is not for the view.
    pub(crate) fn key_in_browser(
        &mut self,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
        captured: bool,
    ) -> Option<iced::Task<Message>> {
        let tab = self.active_tab().filter(|tab| tab.section.browses())?;
        if !tab.browser.takes_key(key, modifiers, captured) {
            // A shortcut of the app closes a pop-up of the view and runs.
            let shortcut = keys::command_of(key, modifiers).is_some_and(|command| !keys::is_reserved(command));
            let id = tab.id;
            if shortcut
                && tab.browser.popup_open()
                && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
            {
                tab.browser.close_popups();
            }
            return None;
        }
        Some(self.update(Message::Browse(tab.id, Action::Key(key.clone(), modifiers))))
    }

    /// A key while the table or the side panel has focus.
    pub(crate) fn key_in_browser_region(
        &mut self,
        region: plancia_ui::focus::Region,
        key: &iced::keyboard::Key,
        modifiers: iced::keyboard::Modifiers,
    ) -> iced::Task<Message> {
        use iced::keyboard::Key;
        use iced::keyboard::key::Named;
        let Some(id) = self.active_tab().map(|tab| tab.id) else { return iced::Task::none() };
        if region == keys::SIDE_PANEL {
            // Left and Right move the panel's edge, as on its handle.
            let step = match key.as_ref() {
                Key::Named(Named::ArrowLeft) => DRAWER_KEY_STEP,
                Key::Named(Named::ArrowRight) => -DRAWER_KEY_STEP,
                _ => return iced::Task::none(),
            };
            self.shell.focus.used_keyboard();
            return self.update(Message::Browse(id, Action::Drawer(drawer::Event::Step(step))));
        }
        let moves = matches!(
            key.as_ref(),
            Key::Named(
                Named::ArrowDown
                    | Named::ArrowUp
                    | Named::ArrowLeft
                    | Named::ArrowRight
                    | Named::Home
                    | Named::End
                    | Named::Enter
            )
        );
        if moves {
            self.shell.focus.used_keyboard();
        }
        self.update(Message::Browse(id, Action::TableKey(key.clone(), modifiers)))
    }

    /// Move the shared focus where the resource view asked, and bring it
    /// in line with what is on screen. Runs after every message.
    pub(crate) fn settle_focus(&mut self) {
        let want = self.tabs.iter_mut().filter_map(|tab| tab.browser.focus_want.take()).next_back();
        let focus = &self.shell.focus;
        let ring = focus.current().is_some_and(|region| focus.shows_ring(region));
        let in_popup = focus.in_popup();
        let focus = &mut self.shell.focus;
        match want {
            // Before the regions are brought up to date: closing the side
            // panel drops its region, and the ring would go with it.
            Some(FocusWant::Table) if !in_popup && ring => focus.keyboard(keys::TABLE),
            Some(FocusWant::Table | FocusWant::TableByPointer) if !in_popup => focus.pointer(keys::TABLE),
            Some(FocusWant::Header) if !in_popup => focus.pointer(keys::VIEW_HEADER),
            _ => {}
        }
        self.sync_focus();
        let focus = &mut self.shell.focus;
        if focus.in_popup() || !focus.order().contains(&keys::SIDE_PANEL) {
            return;
        }
        match want {
            Some(FocusWant::Panel) => focus.keyboard(keys::SIDE_PANEL),
            Some(FocusWant::PanelByPointer) => focus.pointer(keys::SIDE_PANEL),
            _ => {}
        }
    }
}
