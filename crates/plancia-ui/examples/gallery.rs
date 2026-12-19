//! Every widget of `plancia-ui` on one page, in either theme, with made-up
//! data. Use it to develop widgets without a cluster:
//!
//! ```text
//! cargo run -p plancia-ui --example gallery
//! ```

use iced::widget::{column, container, row, scrollable};
use iced::{Element, Length};
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::widget::{self, Field, NavItem, Tab};
use plancia_ui::{Icon, Status, Theme, ThemeKind, font};

pub const NAV: [&str; 5] = ["Badges", "Buttons", "Banners", "Details", "Empty state"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    ToggleTheme,
    SelectTab(usize),
    CloseTab(usize),
    SelectNav(usize),
    Pressed(&'static str),
}

pub struct Gallery {
    pub kind: ThemeKind,
    pub tabs: Vec<(&'static str, Status)>,
    pub active_tab: usize,
    pub nav: usize,
    pub last_pressed: Option<&'static str>,
}

impl Default for Gallery {
    fn default() -> Self {
        Self {
            kind: ThemeKind::Dark,
            tabs: vec![("staging", Status::Ok), ("production", Status::Progress), ("lab", Status::Error)],
            active_tab: 0,
            nav: 0,
            last_pressed: None,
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
            _ => {
                widget::placeholder(t, "Nothing here yet", "An empty state says what belongs here and why it is empty.")
            }
        };
        let content =
            column![widget::title(t, NAV[self.nav.min(NAV.len() - 1)]), page].spacing(SPACE_4).padding(SPACE_5);

        container(column![
            widget::tab_bar(t, tabs, Some(toggle)),
            row![
                sidebar,
                widget::divider_v(t),
                scrollable(content).width(Length::Fill).height(Length::Fill).style(style::scroll(t))
            ],
        ])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::app_bg(t))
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
