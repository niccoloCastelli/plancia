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
use crate::browser::{Action, Api, CREATED, Detail, DetailState, DetailTab, EditEvent, EditState, FocusWant, List};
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

/// The widget id of the list's text filter, which `/` and Ctrl+F focus.
pub const FILTER_ID: &str = "list-filter";

/// The widget id of the search field of the log view.
pub const LOG_SEARCH_ID: &str = "log-search";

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
/// chevron, the icon of its kind, and what must show beside the name.
fn tree_cell<'a>(list: &'a List, position: usize, name: &'a CellValue) -> Cell<'a> {
    let label = match name {
        CellValue::Text(name) => Cow::Borrowed(name.as_str()),
        other => Cow::Owned(other.text()),
    };
    let Some(look) = list.line_look(position) else { return Cell::Text(label) };
    if let Some(note) = look.note {
        return Cell::Tree(TreeCell {
            depth: look.depth as u8,
            label: Cow::Borrowed(note),
            note: true,
            ..TreeCell::default()
        });
    }
    let (icon, kind) = match (look.container, look.kind) {
        (Some(init), _) => (Icon::by_name("container"), if init { "Init container" } else { "Container" }),
        (None, Some(kind)) => (crate::icons::icon_of(&kind.kind, kind.custom), kind.kind.as_str()),
        (None, None) => (None, ""),
    };
    let badge = match look.oom {
        0 => None,
        _ if look.single => Some(Cow::Borrowed("OOM")),
        count => Some(Cow::Owned(format!("{count} OOM"))),
    };
    Cell::Tree(TreeCell {
        depth: look.depth as u8,
        toggle: look.toggle,
        icon,
        kind: Cow::Borrowed(kind),
        label,
        badge,
        status: look.trailing.map(|(level, word)| (status_of(*level), Cow::Borrowed(word.as_str()))),
        note: false,
    })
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
        let t = self.theme();
        let id = tab.id;
        // The name the sidebar gives the kind, else the kind itself.
        let name = tab
            .browser
            .catalog()
            .into_iter()
            .flat_map(|catalog| tab.section.kinds(catalog))
            .flat_map(|group| group.kinds)
            .find(|(_, kind)| *kind == list.kind)
            .map_or_else(|| list.kind.kind.clone(), |(label, _)| label);
        let mut left = row![widget::title(t, name)].spacing(SPACE_3).align_y(Alignment::Center);

        // The namespaces the view is limited to, as a way to change them.
        let chosen = &tab.browser.namespaces;
        if list.kind.namespaced && !chosen.is_empty() {
            let label = match chosen.len() {
                1 => chosen.iter().next().cloned().unwrap_or_default(),
                count => format!("{count} namespaces"),
            };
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
        left = left.push(text(count).size(MONO).font(font::MONO).color(t.color(T::TextMuted)));

        let search =
            input::filter(t, "Filter this list", &tab.browser.filter, Some(FILTER_ID), Some("/"), move |value| {
                Message::SetFilter(id, value)
            });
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
        right = right
            .push(container(search).width(260))
            .push(widget::icon_button(
                t,
                Icon::Columns3,
                "Choose columns",
                Some(Message::Browse(id, Action::Chooser(tab.browser.chooser.is_none()))),
            ))
            .push(widget::icon_button(
                t,
                Icon::Refresh,
                "Read the list again",
                (!list.is_refreshing()).then_some(Message::Browse(id, Action::Refresh)),
            ));
        column![
            row![left, Space::new().width(Length::Fill), right].align_y(Alignment::Center),
            Space::new().height(SPACE_3),
            widget::divider_h(t),
        ]
        .into()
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
        if !tab.browser.forwards.is_empty() {
            // The forwards that are open, on every list of the cluster.
            let mut bar =
                row![text("Forwarding").size(UI_SMALL).font(font::UI_MEDIUM).color(t.color(T::TextSecondary))]
                    .spacing(SPACE_3)
                    .align_y(Alignment::Center);
            for (index, forward) in tab.browser.forwards.iter().enumerate() {
                let label = format!("{} \u{2192} {}:{}", forward.address(), forward.pod().name, forward.port());
                bar = bar.push(
                    row![
                        text(label).size(MONO).font(font::MONO).color(t.color(T::Text)).wrapping(Wrapping::None),
                        widget::text_button(
                            t,
                            "Stop",
                            Btn::Ghost,
                            Some(Message::Browse(id, Action::StopForward(index)))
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
                    .map(|item| match item {
                        MenuItem::Action(action) => MenuItem::Action(menu::MenuAction {
                            label: action.label,
                            icon: action.icon,
                            shortcut: action.shortcut,
                            checked: action.checked,
                            destructive: action.destructive,
                            on_press: action.on_press.map(|column| Message::Browse(id, Action::ToggleColumn(column))),
                        }),
                        MenuItem::Separator => MenuItem::Separator,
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
        // The context menu opens where the pointer was, kept inside the list.
        let body: Element<'a, Message> = match &tab.browser.context {
            Some(context) => {
                let items: Vec<MenuItem<Message>> = tab
                    .browser
                    .context_items()
                    .into_iter()
                    .map(|item| match item {
                        MenuItem::Action(action) => MenuItem::Action(menu::MenuAction {
                            label: action.label,
                            icon: action.icon,
                            shortcut: action.shortcut,
                            checked: action.checked,
                            destructive: action.destructive,
                            on_press: action.on_press.map(|command| Message::Browse(id, Action::Run(command))),
                        }),
                        MenuItem::Separator => MenuItem::Separator,
                    })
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
        let mut choices = vec![
            ("Summary", panel.tab == DetailTab::Summary, Message::ShowDetailTab(id, DetailTab::Summary)),
            ("YAML", panel.tab == DetailTab::Yaml, Message::ShowDetailTab(id, DetailTab::Yaml)),
        ];
        // What has containers has logs.
        if !panel.log_sources.is_empty() {
            choices.push(("Logs", panel.tab == DetailTab::Logs, Message::ShowDetailTab(id, DetailTab::Logs)));
        }
        if panel.shell_in.is_some() {
            choices.push(("Shell", panel.tab == DetailTab::Shell, Message::ShowDetailTab(id, DetailTab::Shell)));
        }
        let tabs = detail::segmented(t, choices);
        // One height on every tab, so the control does not move when the
        // YAML tab adds its buttons.
        let mut bar = row![tabs, Space::new().width(Length::Fill)]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .height(PANEL_BAR_HEIGHT);
        let edit = |event| Message::Browse(id, Action::Edit(event));
        match (&panel.edit, panel.tab) {
            // While editing: leave, let the server check, or apply.
            (Some(editing), _) => {
                let busy = matches!(editing.state, EditState::Loading | EditState::Checking | EditState::Applying);
                bar = bar
                    .push(widget::text_button(t, "Cancel", Btn::Ghost, Some(edit(EditEvent::Cancel))))
                    .push(widget::text_button(
                        t,
                        "Validate",
                        Btn::Secondary,
                        (!busy).then(|| edit(EditEvent::Validate)),
                    ))
                    .push(widget::text_button(t, "Apply", Btn::Primary, (!busy).then(|| edit(EditEvent::Apply))));
            }
            (None, DetailTab::Yaml) => {
                let (label, fold) = if panel.yaml.has_folds() { ("Expand all", false) } else { ("Collapse all", true) };
                bar = bar
                    .push(widget::text_button(t, label, Btn::Ghost, Some(Message::Browse(id, Action::FoldAll(fold)))))
                    .push(widget::icon_button(
                        t,
                        Icon::by_name("pencil").unwrap_or(Icon::Copy),
                        "Edit the YAML",
                        (!panel.deleted).then(|| edit(EditEvent::Begin)),
                    ))
                    .push(widget::icon_button(
                        t,
                        Icon::Copy,
                        "Copy the YAML",
                        Some(Message::Browse(id, Action::CopyYaml)),
                    ));
            }
            (None, DetailTab::Summary) => {}
            (None, DetailTab::Shell) => {
                if panel.terminal.as_ref().is_some_and(|terminal| terminal.ended) {
                    bar = bar.push(widget::text_button(
                        t,
                        "Open again",
                        Btn::Secondary,
                        Some(Message::Browse(id, Action::ReopenShell)),
                    ));
                }
            }
            // The log has its own controls, beside its search field.
            (None, DetailTab::Logs) => {}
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
                container(code::code_editor(t, &editing.content, move |action| {
                    Message::Browse(id, Action::Edit(EditEvent::Text(action)))
                }))
                .padding(SPACE_4)
                .height(Length::Fill)
                .into()
            }
            DetailTab::Logs => self.detail_logs(id, panel),
            DetailTab::Shell => {
                let container_name = panel.shell_in.clone().unwrap_or_default();
                let said = widget::muted(t, format!("A shell in container {container_name}."));
                let body: Element<'a, Message> = match &panel.terminal {
                    Some(terminal) => {
                        iced_term::TerminalView::show(&terminal.term).map(move |event| Message::Term(id, event))
                    }
                    None => widget::muted(t, "The terminal could not be started."),
                };
                column![said, container(body).height(Length::Fill).width(Length::Fill)]
                    .spacing(SPACE_2)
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

    /// The Logs tab: a search field and what is being read, then the lines.
    fn detail_logs<'a>(&'a self, id: TabId, panel: &'a Detail) -> Element<'a, Message> {
        use crate::browser::logs::Event;
        let t = self.theme();
        let Some(logs) = &panel.logs else { return widget::muted(t, "No logs.") };
        let log = move |event| Message::Browse(id, Action::Logs(event));
        let search = input::filter(t, "Search the log", &logs.search, Some(LOG_SEARCH_ID), None, move |value| {
            log(Event::Search(value))
        });
        let from = match logs.sources.as_slice() {
            [only] => only.container.clone(),
            several => format!("{} containers", several.len()),
        };
        let lines = if logs.len() == logs.total() {
            format!("{} lines", logs.total())
        } else {
            format!("{} of {} lines", logs.len(), logs.total())
        };
        let state = match (logs.previous, logs.ended) {
            (true, _) => "the previous run",
            (false, true) => "ended",
            (false, false) => "live",
        };
        let said = text(format!("{from}, {state} \u{b7} {lines}")).size(UI_SMALL).color(t.color(T::TextSecondary));
        let toggle = |label: &'static str, on: bool, event: Event| {
            widget::text_button(t, label, if on { Btn::Secondary } else { Btn::Ghost }, Some(log(event)))
        };
        let controls = row![
            container(search).width(Length::Fill),
            toggle("Follow", logs.follow, Event::Follow(!logs.follow)),
            toggle("Previous", logs.previous, Event::Previous(!logs.previous)),
            toggle("Times", logs.timestamps, Event::Timestamps(!logs.timestamps)),
            toggle("Wrap", logs.wrap, Event::Wrap(!logs.wrap)),
            widget::icon_button(t, Icon::Copy, "Copy the lines shown", Some(log(Event::Copy))),
        ]
        .spacing(SPACE_1)
        .align_y(Alignment::Center);
        let mut head = column![controls, said].spacing(SPACE_2);
        if logs.left_out > 0 {
            let note = format!("{} more containers are not read: open one of the pods for its own.", logs.left_out);
            head = head.push(widget::muted(t, note));
        }
        if let Some(error) = logs.failures.first() {
            head = head.push(widget::banner(t, Banner::Error, widget::sentence(error.clone()), None));
        }
        let view = plancia_ui::log::log_view(
            t,
            logs.len(),
            move |position| {
                let (source, line) = logs.line(position).expect("a line in view");
                plancia_ui::log::Line {
                    clock: logs.timestamps.then(|| line.clock()).filter(|clock| !clock.is_empty()),
                    source: logs.label(*source).map(Cow::Owned),
                    text: &line.text,
                }
            },
            logs.longest,
            logs.wrap,
            logs.offset,
            crate::app::log_id(),
            move |scrolled| log(Event::Scrolled(scrolled)),
        );
        column![head, view].spacing(SPACE_3).padding(SPACE_4).height(Length::Fill).into()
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
        if let Some(pods) = &panel.pods {
            // The pods on a node, each a cell; pressing one opens it.
            let body = column![self.pod_comb_caption(pods), self.pod_comb(id, pods)].spacing(SPACE_2);
            sections.insert(1, detail::section(t, "Pods", body));
        }
        if !panel.ports.is_empty() {
            // The ports a pod declares, each with a way to reach it from
            // this machine, or the local address while one is open.
            let forwards = self.active_tab().map(|tab| tab.browser.forwards.as_slice()).unwrap_or_default();
            let rows = panel.ports.iter().map(|(container, name, port, protocol)| {
                let label = match name.as_str() {
                    "" => format!("{port}/{protocol}"),
                    name => format!("{port}/{protocol} {name}"),
                };
                let open = forwards.iter().position(|f| *f.pod() == panel.key && f.port() == *port);
                let control: Element<'a, Message> = match open {
                    Some(index) => row![
                        text(forwards[index].address()).size(MONO).font(font::MONO).color(t.color(T::Text)),
                        widget::text_button(
                            t,
                            "Stop",
                            Btn::Ghost,
                            Some(Message::Browse(id, Action::StopForward(index)))
                        ),
                    ]
                    .spacing(SPACE_2)
                    .align_y(Alignment::Center)
                    .into(),
                    None => widget::text_button(
                        t,
                        "Forward",
                        Btn::Secondary,
                        // Only TCP can be carried.
                        (protocol == "TCP").then_some(Message::Browse(id, Action::Forward(*port))),
                    ),
                };
                let copy = open.map(|index| Message::Browse(id, Action::Copy(forwards[index].address())));
                (format!("{label} ({container})"), control, copy)
            });
            sections.insert(1, detail::section(t, "Ports", detail::fields(t, rows)));
        }
        if !panel.data.is_empty() {
            // The values of a Secret stay hidden until they are asked for;
            // a copy takes the value either way.
            let hidden = panel.is_secret() && !panel.revealed;
            let entries = panel.data.iter().enumerate().map(|(index, entry)| {
                let value: Element<'a, Message> = if hidden {
                    text("\u{2022}".repeat(8)).size(UI).color(t.color(T::TextMuted)).into()
                } else {
                    detail::selectable(t, &entry.value, true, move |action| {
                        Message::Browse(id, Action::Data(index, action))
                    })
                };
                (entry.key.clone(), value, Some(Message::Browse(id, Action::CopyData(index))))
            });
            let mut body = column![detail::fields(t, entries)].spacing(SPACE_2);
            if panel.is_secret() {
                let (label, icon) = if hidden { ("Reveal values", "eye") } else { ("Hide values", "eye-off") };
                let _ = icon;
                body = body.push(widget::text_button(
                    t,
                    label,
                    Btn::Secondary,
                    Some(Message::Browse(id, Action::Reveal(hidden))),
                ));
            }
            sections.insert(1, detail::section(t, "Data", body));
        }
        if panel.state == DetailState::Ready {
            sections.push(detail::section(t, "Conditions", detail::conditions(t, conditions)));
        }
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
        // What it used over the last day, where the cluster has a
        // Prometheus: after the properties, before the rest.
        if panel.usage_asked {
            let usage: Element<'a, Message> = match &panel.usage {
                None => widget::muted(t, "Asking Prometheus..."),
                Some(Err(error)) => widget::muted(t, widget::sentence(format!("{error}."))),
                Some(Ok(usage)) if usage.is_empty() => widget::muted(t, "Prometheus has no readings of it."),
                Some(Ok(usage)) => {
                    // Below a core in millicores, as requests are written.
                    let cores = |value: f64| match (value * 1000.0).round() as i64 {
                        millicores if millicores < 1000 => format!("{millicores}m"),
                        1000 => "1 core".to_string(),
                        millicores => format!("{} cores", plancia_core::quantity::cpu_text(millicores)),
                    };
                    let bytes = |value: f64| plancia_core::quantity::memory_text(value as i64);
                    let line = |label: &'static str,
                                series: &plancia_core::prometheus::Series,
                                say: &dyn Fn(f64) -> String| {
                        let (latest, peak) = plancia_core::prometheus::latest_and_peak(series).unwrap_or_default();
                        column![
                            row![
                                text(label).size(UI).color(t.color(T::TextSecondary)).width(72),
                                text(say(latest)).size(MONO).font(font::MONO).color(t.color(T::Text)),
                                Space::new().width(Length::Fill),
                                text(format!("peak {}", say(peak))).size(UI_SMALL).color(t.color(T::TextSecondary)),
                            ]
                            .spacing(SPACE_2)
                            .align_y(Alignment::Center),
                            plancia_ui::chart::sparkline(
                                t,
                                series.iter().map(|point| point.1 as f32).collect(),
                                None,
                                32.0
                            ),
                        ]
                        .spacing(SPACE_1)
                    };
                    column![line("CPU", &usage.cpu, &cores), line("Memory", &usage.memory, &bytes)]
                        .spacing(SPACE_3)
                        .into()
                }
            };
            let span = match &panel.usage {
                Some(Ok(usage)) if !usage.is_empty() => crate::overview_view::span_text(usage.span()),
                _ => format!("{} hours", crate::app::HISTORY_HOURS),
            };
            sections.insert(1, detail::section(t, &format!("Usage, the last {span}"), usage));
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
            Ask::Confirm { ask, .. } => plancia_ui::confirm::confirm(
                t,
                ask,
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
