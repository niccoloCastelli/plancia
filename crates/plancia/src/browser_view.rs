//! The resource browser on screen: the kinds of a section, the live list
//! of the chosen kind with its filters, and the detail panel of the
//! selected row. Everything is drawn with `plancia-ui` widgets; this file
//! only maps `plancia-core` data onto them.

use std::borrow::Cow;

use iced::widget::{Space, column, container, mouse_area, responsive, row, stack, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::object::age;
use plancia_core::view::Source;
use plancia_core::{ApiCatalog, CellValue, Level, WatchStatus};
use plancia_ui::detail::{self, ConditionRow};
use plancia_ui::space::*;
use plancia_ui::style::{Banner, Btn};
use plancia_ui::table::{Cell, Table};
use plancia_ui::typography::*;
use plancia_ui::widget;
use plancia_ui::{ColorToken as T, Icon, Status, code, drawer, input, picker};

use crate::app::{App, ClusterTab, Message, TabId, table_id, yaml_id};
use crate::browser::{Action, Api, CREATED, Detail, DetailState, DetailTab, List};
use crate::section::Section;

/// What the namespace picker says when nothing is chosen.
pub const ALL_NAMESPACES: &str = "All namespaces";

/// The height of the sidebar's footer that holds the namespace picker:
/// its padding, the eyebrow, the gap and the field.
const NAMESPACE_FOOTER: f32 = 62.0;

/// The longest label or annotation chip that fits the detail panel.
const PAIR_CHARS: usize = 54;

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

fn watch_status(status: &WatchStatus) -> (Status, &'static str) {
    match status {
        WatchStatus::Loading => (Status::Progress, "Loading"),
        WatchStatus::Live => (Status::Ok, "Live"),
        WatchStatus::Failed(_) => (Status::Error, "Failed"),
    }
}

/// The cells of the row at a display position.
fn cells(list: &List, position: usize, now: i64) -> Vec<Cell<'_>> {
    let Some(row) = list.row(position) else { return Vec::new() };
    row.cells
        .iter()
        .zip(&list.view.columns)
        .map(|(cell, column)| match cell {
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

/// The columns whose text is an address, a version or an image.
const MONO_COLUMNS: [&str; 6] = ["IP", "Cluster IP", "Internal IP", "Version", "Image", "Images"];

impl App {
    /// The page of a section that browses resources.
    pub(crate) fn browser_page<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let body: Element<'a, Message> = match &tab.browser.api {
            Api::NotLoaded if tab.state == plancia_core::ConnectionState::Connecting => {
                widget::muted(t, "Waiting for the connection...")
            }
            Api::NotLoaded => widget::muted(t, "Not connected."),
            Api::Loading => widget::muted(t, "Asking the cluster which kinds it serves..."),
            Api::Failed(error) => {
                let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(tab.id)));
                widget::banner(t, Banner::Error, error.clone(), Some(retry))
            }
            Api::Loaded(catalog) => self.kinds_and_list(tab, catalog),
        };
        let main = container(self.page_header(tab, tab.section.label()).push(body).spacing(SPACE_4))
            .padding(Padding { top: SPACE_5, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill);
        match (&tab.browser.detail, &tab.browser.list) {
            // The drawer lies over the right of the list, which stays
            // usable beside it and is shielded from the pointer under it.
            (Some(panel), Some(list)) => {
                let id = tab.id;
                let drawer = responsive(move |page| {
                    drawer::layer(
                        t,
                        &self.drawer,
                        page.width,
                        move |event| Message::Browse(id, Action::Drawer(event)),
                        self.detail_panel(tab, list, panel),
                    )
                });
                stack![main, drawer].into()
            }
            _ => main.into(),
        }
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
            tab.browser.picker.open,
            width,
            trailing,
            Message::Browse(tab.id, Action::Namespaces(picker::Event::Open)),
        )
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
        let menu = drawer::shield(picker::menu(
            self.theme(),
            &tab.browser.picker,
            &tab.browser.namespace_names,
            &tab.browser.namespaces,
            "namespaces",
            ALL_NAMESPACES,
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

    fn list_area<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let Some(list) = &tab.browser.list else {
            return match &tab.browser.opening {
                Some(kind) => widget::muted(t, format!("Reading the columns of {}...", kind.kind)),
                None => widget::muted(t, "Choose a kind."),
            };
        };

        let mut toolbar = row![].spacing(SPACE_3).align_y(Alignment::Center);
        let count = if list.len() == list.total() {
            format!("{} {}", list.total(), list.kind.plural)
        } else {
            format!("{} of {} {}", list.len(), list.total(), list.kind.plural)
        };
        let (status, label) = watch_status(&list.status);
        toolbar = toolbar
            .push(
                container(input::search(t, "Filter this list", &tab.browser.filter, move |value| {
                    Message::SetFilter(id, value)
                }))
                .width(280),
            )
            .push(Space::new().width(Length::Fill));
        if let Some(note) = tab.browser.copied_note(self.now) {
            toolbar = toolbar.push(text(note).size(UI).color(t.color(T::TextSecondary)));
        }
        toolbar = toolbar
            .push(text(count).size(UI).color(t.color(T::TextSecondary)))
            .push(widget::status_badge(t, status, label));

        let mut area = column![toolbar].spacing(SPACE_3).width(Length::Fill).height(Length::Fill);
        if let WatchStatus::Failed(error) = &list.status {
            area = area.push(widget::banner(t, Banner::Error, format!("{error}. Trying again."), None));
        }
        let body: Element<'a, Message> = if list.len() > 0 {
            let now = self.now;
            Table::new(t, &list.columns, list.len(), move |position| cells(list, position, now))
                .offset(list.offset)
                .sort(list.sort)
                .selected(list.selected_position())
                .focused(tab.browser.table_focused)
                .id(table_id())
                .on_sort(move |column| Message::SortBy(id, column))
                .on_select(move |position| Message::SelectRow(id, position))
                .on_scroll(move |offset| Message::Scrolled(id, offset))
                .on_copy(move |position, column| Message::Browse(id, Action::CopyCell(position, column)))
                .view()
        } else if list.total() > 0 {
            widget::placeholder(t, "Nothing matches", "No row of this list contains the filter text.")
        } else {
            match &list.status {
                WatchStatus::Loading => widget::muted(t, format!("Loading {}...", list.kind.plural)),
                WatchStatus::Failed(_) => Space::new().into(),
                WatchStatus::Live => {
                    let chosen = &tab.browser.namespaces;
                    let scope = match chosen.len() {
                        _ if !list.kind.namespaced => format!("This cluster has no {}.", list.kind.plural),
                        0 => format!("This cluster has no {}.", list.kind.plural),
                        1 => format!(
                            "There are no {} in namespace {}.",
                            list.kind.plural,
                            chosen.iter().next().map(String::as_str).unwrap_or_default()
                        ),
                        count => format!("There are no {} in the {count} chosen namespaces.", list.kind.plural),
                    };
                    widget::placeholder(t, "Nothing here", scope)
                }
            }
        };
        area.push(body).into()
    }

    fn detail_panel<'a>(&'a self, tab: &'a ClusterTab, list: &'a List, panel: &'a Detail) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let tabs = detail::segmented(
            t,
            [
                ("Summary", panel.tab == DetailTab::Summary, Message::ShowDetailTab(id, DetailTab::Summary)),
                ("YAML", panel.tab == DetailTab::Yaml, Message::ShowDetailTab(id, DetailTab::Yaml)),
            ],
        );
        let mut bar = row![tabs, Space::new().width(Length::Fill)].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(note) = tab.browser.copied_note(self.now) {
            bar = bar.push(text(note).size(UI_SMALL).color(t.color(T::TextSecondary)));
        }
        if panel.tab == DetailTab::Yaml {
            let (label, fold) = if panel.yaml.has_folds() { ("Expand all", false) } else { ("Collapse all", true) };
            bar = bar
                .push(widget::text_button(t, label, Btn::Ghost, Some(Message::Browse(id, Action::FoldAll(fold)))))
                .push(widget::icon_button(t, Icon::Copy, "Copy the YAML", Some(Message::Browse(id, Action::CopyYaml))));
        }
        let mut head =
            column![bar].spacing(SPACE_2).padding(Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
        if panel.deleted {
            head = head.push(widget::banner(t, Banner::Warning, "This object was deleted.", None));
        }
        match &panel.state {
            DetailState::Loading => head = head.push(widget::muted(t, "Reading the whole object...")),
            DetailState::Failed(error) => head = head.push(widget::banner(t, Banner::Error, error.clone(), None)),
            DetailState::Ready => {}
        }
        let content: Element<'a, Message> = match panel.tab {
            DetailTab::Summary => self.detail_summary(id, panel),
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
        detail::side_panel(t, &list.kind.kind, panel.key.name.clone(), Message::CloseDetail(id), column![head, content])
    }

    fn detail_summary<'a>(&'a self, id: TabId, panel: &'a Detail) -> Element<'a, Message> {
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
            (label, value)
        });

        let conditions = summary.conditions.iter().map(|condition| {
            let detail = [condition.reason.as_str(), condition.message.as_str()]
                .into_iter()
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(": ");
            ConditionRow {
                name: condition.kind.clone(),
                // Whether True is good depends on the condition; only say
                // what is certain.
                status: match condition.status.as_str() {
                    "True" => Status::Ok,
                    "False" => Status::Inactive,
                    _ => Status::Unknown,
                },
                state: condition.status.clone(),
                detail,
                since: condition.since.map(ago).unwrap_or_default(),
            }
        });
        // Pressing a label or an annotation copies it whole.
        let copy = move |text: String| Message::Browse(id, Action::Copy(text));
        let mut sections = vec![
            detail::section(t, "Properties", detail::fields(t, properties)),
            detail::section(t, "Labels", detail::pairs(t, summary.labels.clone(), PAIR_CHARS, Some(&copy))),
            detail::section(t, "Annotations", detail::pairs(t, summary.annotations.clone(), PAIR_CHARS, Some(&copy))),
        ];
        if panel.state == DetailState::Ready {
            sections.push(detail::section(t, "Conditions", detail::conditions(t, conditions)));
        }
        detail::sections(t, sections)
    }
}
