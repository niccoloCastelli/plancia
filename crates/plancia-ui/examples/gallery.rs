//! Every widget of `plancia-ui` on one page, in either theme, with made-up
//! data. Use it to develop widgets without a cluster:
//!
//! ```text
//! cargo run -p plancia-ui --example gallery
//! ```

use std::borrow::Cow;

use iced::widget::{column, container, row, scrollable, text_editor};
use iced::{Element, Length};
use plancia_ui::detail::{self, ConditionRow};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Sort, Table};
use plancia_ui::widget::{self, Field, NavItem, Tab};
use plancia_ui::{Icon, Status, Theme, ThemeKind, font, input};

pub const NAV: [&str; 7] = ["Badges", "Buttons", "Banners", "Details", "Table", "Detail panel", "Empty state"];

/// The rows of the table page: enough to show that length does not matter.
pub const TABLE_ROWS: usize = 5000;
const NAMESPACES: [&str; 4] = ["All namespaces", "shop", "payments", "search"];
const YAML: &str = "apiVersion: v1\nkind: Pod\nmetadata:\n  name: web-7d4b9c-x2x9p\n  namespace: shop\n  labels:\n    app: web\nspec:\n  containers:\n    - name: web\n      image: registry.example.test/shop/web:1.4.0\nstatus:\n  phase: Running\n";

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    ToggleTheme,
    SelectTab(usize),
    CloseTab(usize),
    SelectNav(usize),
    Pressed(&'static str),
    Sort(usize),
    SelectRow(usize),
    Scrolled(f32),
    Filter(String),
    Namespace(&'static str),
    DetailTab(bool),
    Yaml(text_editor::Action),
}

pub struct Gallery {
    pub kind: ThemeKind,
    pub tabs: Vec<(&'static str, Status)>,
    pub active_tab: usize,
    pub nav: usize,
    pub last_pressed: Option<&'static str>,
    pub columns: Vec<Column>,
    pub sort: Option<Sort>,
    pub selected: Option<usize>,
    pub offset: f32,
    pub filter: String,
    pub namespace: &'static str,
    pub show_yaml: bool,
    pub yaml: text_editor::Content,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            kind: ThemeKind::Dark,
            tabs: vec![("staging", Status::Ok), ("production", Status::Progress), ("lab", Status::Error)],
            active_tab: 0,
            nav: 0,
            last_pressed: None,
            columns: vec![
                Column::new("Name", ColumnWidth::Fill(3)),
                Column::new("Namespace", ColumnWidth::Fill(2)),
                Column::new("Status", ColumnWidth::Fill(2)),
                Column::new("Restarts", ColumnWidth::Fixed(76.0)),
                Column::new("Age", ColumnWidth::Fixed(76.0)),
            ],
            sort: None,
            selected: None,
            offset: 0.0,
            filter: String::new(),
            namespace: NAMESPACES[0],
            show_yaml: false,
            yaml: text_editor::Content::with_text(YAML),
        }
    }
}

impl Gallery {
    pub fn theme(&self) -> &'static Theme {
        Theme::for_kind(self.kind)
    }

    pub fn update(&mut self, message: Message) {
        match message {
            Message::ToggleTheme => {
                self.kind = match self.kind {
                    ThemeKind::Dark => ThemeKind::Light,
                    ThemeKind::Light => ThemeKind::Dark,
                }
            }
            Message::SelectTab(i) => self.active_tab = i,
            Message::CloseTab(i) => {
                if i < self.tabs.len() {
                    self.tabs.remove(i);
                    self.active_tab = self.active_tab.min(self.tabs.len().saturating_sub(1));
                }
            }
            Message::SelectNav(i) => self.nav = i,
            Message::Pressed(name) => self.last_pressed = Some(name),
            Message::Sort(column) => self.sort = Sort::toggled(self.sort, column),
            Message::SelectRow(row) => self.selected = Some(row),
            Message::Scrolled(offset) => self.offset = offset,
            Message::Filter(filter) => self.filter = filter,
            Message::Namespace(namespace) => self.namespace = namespace,
            Message::DetailTab(yaml) => self.show_yaml = yaml,
            Message::Yaml(action) => detail::apply_read_only(&mut self.yaml, action),
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        let t = self.theme();
        let tabs = self.tabs.iter().enumerate().map(|(i, (label, status))| Tab {
            label: label.to_string(),
            status: Some(*status),
            active: i == self.active_tab,
            on_select: Message::SelectTab(i),
            on_close: Some(Message::CloseTab(i)),
        });
        let (glyph, tip) = match self.kind {
            ThemeKind::Dark => (Icon::Sun, "Switch to the light theme"),
            ThemeKind::Light => (Icon::Moon, "Switch to the dark theme"),
        };
        let toggle = widget::icon_button(t, glyph, tip, Some(Message::ToggleTheme));
        let nav = NAV.iter().enumerate().map(|(i, label)| NavItem {
            label: label.to_string(),
            selected: i == self.nav,
            on_press: Message::SelectNav(i),
        });
        let sidebar =
            container(widget::nav_list(t, nav)).width(SIDEBAR_WIDTH).height(Length::Fill).style(style::chrome(t));

        let page: Element<'_, Message> = match self.nav {
            0 => self.badges(),
            1 => self.buttons(),
            2 => self.banners(),
            3 => self.details(),
            4 => return self.shell(tabs, toggle, sidebar, self.table()),
            5 => return self.shell(tabs, toggle, sidebar, self.detail_panel()),
            _ => {
                widget::placeholder(t, "Nothing here yet", "An empty state says what belongs here and why it is empty.")
            }
        };
        let content =
            column![widget::title(t, NAV[self.nav.min(NAV.len() - 1)]), page].spacing(SPACE_4).padding(SPACE_5);

        let page = scrollable(content).width(Length::Fill).height(Length::Fill).style(style::scroll(t));
        self.shell(tabs, toggle, sidebar, page.into())
    }

    /// The chrome around a page: tab strip on top, sidebar on the left.
    fn shell<'a>(
        &'a self,
        tabs: impl IntoIterator<Item = Tab<Message>>,
        toggle: Element<'a, Message>,
        sidebar: impl Into<Element<'a, Message>>,
        page: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let t = self.theme();
        container(column![widget::tab_bar(t, tabs, Some(toggle)), row![sidebar.into(), widget::divider_v(t), page]])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(style::app_bg(t))
            .into()
    }

    /// The made-up row at a display position, following the sort.
    pub fn table_row(&self, position: usize) -> usize {
        match self.sort {
            Some(Sort { descending: true, .. }) => TABLE_ROWS - 1 - position,
            _ => position,
        }
    }

    fn table(&self) -> Element<'_, Message> {
        let t = self.theme();
        let toolbar = row![
            input::select(t, NAMESPACES, Some(self.namespace), Message::Namespace),
            container(input::search(t, "Filter this list", &self.filter, Message::Filter)).width(260),
        ]
        .spacing(SPACE_3);
        let table = Table::new(t, &self.columns, TABLE_ROWS, |position| {
            let row = self.table_row(position);
            let status = match row % 9 {
                4 => Cell::Status(Status::Error, Cow::Borrowed("CrashLoopBackOff")),
                7 => Cell::Status(Status::Progress, Cow::Borrowed("Pending")),
                _ => Cell::Status(Status::Ok, Cow::Borrowed("Running")),
            };
            vec![
                Cell::Text(Cow::Owned(format!("web-{row:05}"))),
                Cell::Text(Cow::Borrowed(NAMESPACES[1 + row % 3])),
                status,
                Cell::Text(Cow::Owned((row % 4).to_string())),
                Cell::Muted(Cow::Owned(format!("{}d", 1 + row % 40))),
            ]
        })
        .offset(self.offset)
        .sort(self.sort)
        .selected(self.selected)
        .on_sort(Message::Sort)
        .on_select(Message::SelectRow)
        .on_scroll(Message::Scrolled)
        .view();
        column![widget::title(t, "Table"), toolbar, table].spacing(SPACE_4).padding(SPACE_5).into()
    }

    fn detail_panel(&self) -> Element<'_, Message> {
        let t = self.theme();
        let tabs = detail::segmented(
            t,
            [
                ("Summary", !self.show_yaml, Message::DetailTab(false)),
                ("YAML", self.show_yaml, Message::DetailTab(true)),
            ],
        );
        let content: Element<'_, Message> = if self.show_yaml {
            container(detail::code_view(t, &self.yaml, "yaml", Message::Yaml)).padding(SPACE_4).into()
        } else {
            let fields = [Field::mono("Name", "web-7d4b9c-x2x9p"), Field::mono("Namespace", "shop")];
            let labels = [("app", "web"), ("pod-template-hash", "7d4b9c"), ("tier", "")];
            let conditions = [
                ConditionRow {
                    name: "Ready".into(),
                    status: Status::Ok,
                    state: "True".into(),
                    detail: String::new(),
                    since: "3d ago".into(),
                },
                ConditionRow {
                    name: "DiskPressure".into(),
                    status: Status::Inactive,
                    state: "False".into(),
                    detail: "KubeletHasNoDiskPressure: kubelet has no disk pressure".into(),
                    since: "34d ago".into(),
                },
            ];
            detail::sections(
                t,
                [
                    detail::section(t, "Properties", widget::key_value(t, fields)),
                    detail::section(
                        t,
                        "Labels",
                        detail::pairs(t, labels.map(|(k, v)| (k.to_string(), v.to_string())), 54),
                    ),
                    detail::section(t, "Conditions", detail::conditions(t, conditions)),
                ],
            )
        };
        let head = container(tabs).padding(iced::Padding { top: SPACE_3, bottom: 0.0, left: SPACE_4, right: SPACE_4 });
        let panel = detail::side_panel(t, "Pod", "web-7d4b9c-x2x9p", Message::Pressed("Close"), column![head, content]);
        row![
            container(widget::muted(t, "A side panel lies over the right of a page."))
                .padding(SPACE_5)
                .width(Length::Fill),
            widget::divider_v(t),
            panel
        ]
        .into()
    }

    fn badges(&self) -> Element<'_, Message> {
        let t = self.theme();
        let generic = row(Status::ALL.map(|s| widget::status_badge(t, s, s.label()))).spacing(SPACE_2);
        let specific = row![
            widget::status_badge(t, Status::Ok, "Connected"),
            widget::status_badge(t, Status::Progress, "Connecting"),
            widget::status_badge(t, Status::Warning, "OutOfSync"),
            widget::status_badge(t, Status::Error, "CrashLoopBackOff"),
            widget::status_badge(t, Status::Inactive, "Disconnected"),
            widget::chip(t, "current"),
        ]
        .spacing(SPACE_2);
        column![
            widget::card(t, widget::heading(t, "Status vocabulary"), generic),
            widget::card(t, widget::heading(t, "With specific labels"), specific),
        ]
        .spacing(SPACE_4)
        .into()
    }

    fn buttons(&self) -> Element<'_, Message> {
        let t = self.theme();
        let buttons = row![
            widget::text_button(t, "Primary", Btn::Primary, Some(Message::Pressed("Primary"))),
            widget::text_button(t, "Secondary", Btn::Secondary, Some(Message::Pressed("Secondary"))),
            widget::text_button(t, "Ghost", Btn::Ghost, Some(Message::Pressed("Ghost"))),
            widget::text_button(t, "Danger", Btn::Danger, Some(Message::Pressed("Danger"))),
            widget::text_button(t, "Disabled", Btn::Secondary, None),
            widget::icon_button(t, Icon::Refresh, "Refresh", Some(Message::Pressed("Refresh"))),
        ]
        .spacing(SPACE_2);
        let last = match self.last_pressed {
            Some(name) => format!("Last pressed: {name}"),
            None => "Nothing pressed yet".to_string(),
        };
        widget::card(t, widget::heading(t, "Buttons"), column![buttons, widget::muted(t, last)].spacing(SPACE_3))
    }

    fn banners(&self) -> Element<'_, Message> {
        let t = self.theme();
        let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Pressed("Retry")));
        column![
            widget::banner(t, Banner::Info, "2 kubeconfig files loaded.", None),
            widget::banner(t, Banner::Warning, "~/.kube/broken.yaml was skipped: it is not valid YAML.", None),
            widget::banner(
                t,
                Banner::Error,
                "cannot reach https://lab.example.test:6443: Connection refused",
                Some(retry)
            ),
        ]
        .spacing(SPACE_2)
        .into()
    }

    fn details(&self) -> Element<'_, Message> {
        let t = self.theme();
        let fields = [
            Field::new("Context", "staging"),
            Field::mono("Server", "https://staging.example.test:6443"),
            Field::mono("Kubernetes version", "v1.34.1"),
            Field::new("Default namespace", "team-a"),
        ];
        let header = row![widget::heading(t, "Connection"), widget::status_badge(t, Status::Ok, "Connected")]
            .spacing(SPACE_3)
            .align_y(iced::Alignment::Center);
        column![widget::eyebrow(t, "Key-value grid in a card"), widget::card(t, header, widget::key_value(t, fields))]
            .spacing(SPACE_2)
            .into()
    }
}

#[allow(dead_code)] // The headless tests include this file for `Gallery` only.
fn main() -> iced::Result {
    let app = iced::application(Gallery::default, |g: &mut Gallery, m| g.update(m), Gallery::view)
        .title("Plancia widget gallery")
        .theme(|g: &Gallery| g.theme().iced_theme())
        .default_font(font::UI)
        .window_size((1000.0, 640.0));
    font::files().fold(app, |app, bytes| app.font(bytes)).run()
}
