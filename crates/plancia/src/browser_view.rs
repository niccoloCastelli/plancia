//! The resource browser on screen: the kinds of a section, the live list
//! of the chosen kind with its filters, and the detail panel of the
//! selected row. Everything is drawn with `plancia-ui` widgets; this file
//! only maps `plancia-core` data onto them.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, stack, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::object::age;
use plancia_core::{ApiCatalog, CellValue, Level, ResourceKind, WatchStatus};
use plancia_ui::detail::{self, ConditionRow};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Table};
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Field};
use plancia_ui::{ColorToken as T, Status, font, input};

use crate::app::{App, ClusterTab, Message, NamespaceChoice, Namespaces, table_id};
use crate::browser::{Api, Detail, DetailState, DetailTab, List};
use crate::section::{KindGroup, Section};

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
        .map(|cell| match cell {
            CellValue::Empty => Cell::Empty,
            CellValue::Text(value) => Cell::Text(Cow::Borrowed(value.as_str())),
            CellValue::Number(number) => Cell::Text(Cow::Owned(number.to_string())),
            CellValue::Time(at) => Cell::Muted(Cow::Owned(age(now - at))),
            CellValue::Status { label, level } => Cell::Status(status_of(*level), Cow::Borrowed(label.as_str())),
        })
        .collect()
}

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
            // The panel lies over the right of the list, which stays usable.
            (Some(panel), Some(list)) => {
                let panel = row![widget::divider_v(t), self.detail_panel(tab, list, panel)];
                stack![main, container(panel).align_right(Length::Fill).height(Length::Fill)].into()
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
        let current = tab.browser.current_kind();
        let list = self.list_area(tab);
        if tab.section == Section::CustomResources {
            return row![self.kind_list(tab, groups, current), widget::divider_v(t), list]
                .spacing(SPACE_4)
                .height(Length::Fill)
                .into();
        }
        let kinds = groups.into_iter().flat_map(|group| group.kinds).collect::<Vec<_>>();
        if kinds.len() < 2 {
            return list;
        }
        // Icons show only when every kind of the section has one.
        let with_icons = kinds.iter().all(|(_, kind)| crate::icons::kind_icon(&kind.kind).is_some());
        let chips: Vec<Element<'a, Message>> = kinds
            .into_iter()
            .map(|(label, kind)| {
                let active = current == Some(&kind);
                let weight = if active { font::UI_SEMIBOLD } else { font::UI_MEDIUM };
                let mut content = row![].spacing(SPACE_2).align_y(iced::Alignment::Center);
                if let Some(glyph) = crate::icons::kind_icon(&kind.kind).filter(|_| with_icons) {
                    let token = if active { T::Text } else { T::TextSecondary };
                    content = content.push(widget::icon(t, glyph, ICON_MD, token));
                }
                content = content.push(text(label).size(UI).font(weight).wrapping(Wrapping::None));
                button(content)
                    .padding(Padding::from([SPACE_1, SPACE_3]))
                    .style(style::segment(t, active))
                    .on_press(Message::SelectKind(tab.id, kind))
                    .into()
            })
            .collect();
        column![row(chips).spacing(SPACE_1).wrap().vertical_spacing(SPACE_1), list]
            .spacing(SPACE_3)
            .height(Length::Fill)
            .into()
    }

    /// The kinds of Custom Resources: a scrolling list grouped by API group.
    fn kind_list<'a>(
        &'a self,
        tab: &'a ClusterTab,
        groups: Vec<KindGroup>,
        current: Option<&ResourceKind>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let mut list = column![].spacing(2).width(Length::Fill);
        for (index, group) in groups.into_iter().enumerate() {
            let top = if index == 0 { 0.0 } else { SPACE_3 };
            list = list.push(container(widget::eyebrow(t, &group.title)).padding(Padding {
                top,
                bottom: SPACE_1,
                left: SPACE_2,
                right: SPACE_2,
            }));
            for (label, kind) in group.kinds {
                let selected = current == Some(&kind);
                let weight = if selected { font::UI_SEMIBOLD } else { font::UI };
                list = list.push(
                    button(
                        container(text(label).size(UI).font(weight).wrapping(Wrapping::None))
                            .center_y(Length::Fill)
                            .padding(Padding::from([0.0, SPACE_2]))
                            .clip(true),
                    )
                    .width(Length::Fill)
                    .height(NAV_ITEM_HEIGHT - 2.0)
                    .padding(0)
                    .style(style::nav_item(t, selected))
                    .on_press(Message::SelectKind(tab.id, kind)),
                );
            }
        }
        scrollable(container(list).padding(Padding { right: SPACE_3, bottom: SPACE_4, ..Padding::ZERO }))
            .width(250)
            .height(Length::Fill)
            .style(style::scroll(t))
            .into()
    }

    /// The choices of the namespace filter: every namespace the cluster
    /// reported, plus the context's default and the current choice in case
    /// the namespaces could not be listed.
    fn namespace_choices(&self, tab: &ClusterTab) -> Vec<NamespaceChoice> {
        let mut names: Vec<String> = match &tab.namespaces {
            Namespaces::Loaded(list) => list.iter().map(|n| n.name.clone()).collect(),
            _ => Vec::new(),
        };
        let default = self.catalog.get(&tab.context).and_then(|entry| entry.namespace.clone());
        for extra in [default, tab.browser.namespace.clone()].into_iter().flatten() {
            if !names.contains(&extra) {
                names.push(extra);
            }
        }
        names.sort();
        std::iter::once(NamespaceChoice::All).chain(names.into_iter().map(NamespaceChoice::One)).collect()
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
        if list.kind.namespaced {
            let selected = match &tab.browser.namespace {
                Some(name) => NamespaceChoice::One(name.clone()),
                None => NamespaceChoice::All,
            };
            toolbar = toolbar.push(input::select(t, self.namespace_choices(tab), Some(selected), move |choice| {
                Message::SetNamespace(id, choice)
            }));
        }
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
            .push(Space::new().width(Length::Fill))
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
                .id(table_id())
                .on_sort(move |column| Message::SortBy(id, column))
                .on_select(move |position| Message::SelectRow(id, position))
                .on_scroll(move |offset| Message::Scrolled(id, offset))
                .view()
        } else if list.total() > 0 {
            widget::placeholder(t, "Nothing matches", "No row of this list contains the filter text.")
        } else {
            match &list.status {
                WatchStatus::Loading => widget::muted(t, format!("Loading {}...", list.kind.plural)),
                WatchStatus::Failed(_) => Space::new().into(),
                WatchStatus::Live => {
                    let scope = match &list.query.namespace {
                        Some(namespace) => format!("There are no {} in namespace {namespace}.", list.kind.plural),
                        None => format!("This cluster has no {}.", list.kind.plural),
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
        let mut head = column![tabs].spacing(SPACE_2).padding(Padding {
            top: SPACE_3,
            bottom: 0.0,
            left: SPACE_4,
            right: SPACE_4,
        });
        if panel.deleted {
            head = head.push(widget::banner(t, Banner::Warning, "This object was deleted.", None));
        }
        match &panel.state {
            DetailState::Loading => head = head.push(widget::muted(t, "Reading the whole object...")),
            DetailState::Failed(error) => head = head.push(widget::banner(t, Banner::Error, error.clone(), None)),
            DetailState::Ready => {}
        }
        let content: Element<'a, Message> = match panel.tab {
            DetailTab::Summary => self.detail_summary(list, panel),
            DetailTab::Yaml => {
                container(detail::code_view(t, &panel.yaml, "yaml", move |action| Message::YamlAction(id, action)))
                    .padding(SPACE_4)
                    .height(Length::Fill)
                    .into()
            }
        };
        detail::side_panel(t, &list.kind.kind, panel.key.name.clone(), Message::CloseDetail(id), column![head, content])
    }

    fn detail_summary<'a>(&'a self, list: &'a List, panel: &'a Detail) -> Element<'a, Message> {
        let t = self.theme();
        let summary = &panel.summary;
        let ago = |at: i64| format!("{} ago", age(self.now - at));
        let mut fields = vec![Field::mono("Name", summary.name.clone())];
        if let Some(namespace) = &summary.namespace {
            fields.push(Field::mono("Namespace", namespace.clone()));
        }
        fields.push(Field::new("Kind", format!("{} ({})", list.kind.kind, list.kind.api_version())));
        if let Some(created) = summary.created {
            fields.push(Field::new("Created", ago(created)));
        }
        if let Some(since) = summary.deleting_since {
            fields.push(Field::new("Deletion requested", ago(since)));
        }
        if !summary.owners.is_empty() {
            let owners: Vec<String> = summary.owners.iter().map(|o| format!("{}/{}", o.kind, o.name)).collect();
            fields.push(Field::mono("Controlled by", owners.join(", ")));
        }
        if !summary.finalizers.is_empty() {
            fields.push(Field::mono("Finalizers", summary.finalizers.join(", ")));
        }
        fields.push(Field::mono("UID", summary.uid.clone()));
        fields.push(Field::mono("Resource version", summary.resource_version.clone()));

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
        let mut sections = vec![
            detail::section(t, "Properties", widget::key_value(t, fields)),
            detail::section(t, "Labels", detail::pairs(t, summary.labels.clone(), PAIR_CHARS)),
            detail::section(t, "Annotations", detail::pairs(t, summary.annotations.clone(), PAIR_CHARS)),
        ];
        if panel.state == DetailState::Ready {
            sections.push(detail::section(t, "Conditions", detail::conditions(t, conditions)));
        }
        detail::sections(t, sections)
    }
}
