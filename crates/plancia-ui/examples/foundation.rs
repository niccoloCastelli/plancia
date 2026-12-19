//! The foundation widgets of design review 1 on one page, in either theme:
//! tooltips and key caps, the focus ring and focus regions. Run it with
//!
//! ```text
//! cargo run -p plancia-ui --example foundation
//! ```
//!
//! Tab and Shift+Tab move focus between the three regions, the arrow keys
//! move inside one, and a click focuses without a ring.

use iced::keyboard::{Key, key::Named};
use iced::widget::{button, column, container, row, text};
use iced::{Element, Length, Subscription};
use plancia_ui::focus::{self, Focus, Region};
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::tip::{self, Position};
use plancia_ui::{Icon, Theme, ThemeKind, font, widget};

pub const REGIONS: [Region; 3] = [Region("first"), Region("second"), Region("third")];
pub const ITEMS: usize = 3;

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    ToggleTheme,
    /// A region was pressed with the pointer, on this item.
    Press(usize, usize),
    Tab(bool),
    /// An arrow key: move inside the current region by this much.
    Move(isize),
    Pressed(&'static str),
}

pub struct Foundation {
    pub kind: ThemeKind,
    pub focus: Focus,
    /// The current item of each region.
    pub items: [usize; 3],
    pub last_pressed: Option<&'static str>,
}

impl Default for Foundation {
    fn default() -> Self {
        Self { kind: ThemeKind::Dark, focus: Focus::new(REGIONS), items: [0; 3], last_pressed: None }
    }
}

impl Foundation {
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
            Message::Press(region, item) => {
                self.items[region] = item;
                self.focus.pointer(REGIONS[region]);
            }
            Message::Tab(back) => {
                if back {
                    self.focus.back();
                } else {
                    self.focus.forward();
                }
            }
            Message::Move(by) => {
                if let Some(at) = self.focus.current().and_then(|r| REGIONS.iter().position(|x| *x == r)) {
                    self.items[at] = (self.items[at] as isize + by).rem_euclid(ITEMS as isize) as usize;
                    self.focus.used_keyboard();
                }
            }
            Message::Pressed(name) => self.last_pressed = Some(name),
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => match key.as_ref() {
                Key::Named(Named::Tab) => Some(Message::Tab(modifiers.shift())),
                Key::Named(Named::ArrowDown | Named::ArrowRight) => Some(Message::Move(1)),
                Key::Named(Named::ArrowUp | Named::ArrowLeft) => Some(Message::Move(-1)),
                _ => None,
            },
            _ => None,
        })
    }

    /// Three regions of three items each; the current item of the focused
    /// region wears the ring when focus came by keyboard.
    pub fn regions(&self) -> Element<'_, Message> {
        let t = self.theme();
        let columns = REGIONS.iter().enumerate().map(|(r, region)| {
            let items = (0..ITEMS).map(|i| {
                let current = self.items[r] == i;
                let label = text(format!("Item {}", i + 1)).size(plancia_ui::typography::UI);
                let item =
                    button(label).width(Length::Fill).style(style::nav_item(t, current)).on_press(Message::Press(r, i));
                focus::ring(t, item, current && self.focus.shows_ring(*region), RADIUS_MD)
            });
            container(
                column![widget::label(t, format!("Region {}", region.0)), column(items).spacing(SPACE_1)]
                    .spacing(SPACE_2),
            )
            .width(180)
            .padding(SPACE_3)
            .style(style::chrome(t))
            .into()
        });
        row(columns).spacing(SPACE_4).into()
    }

    pub fn tooltips(&self) -> Element<'_, Message> {
        let t = self.theme();
        let refresh = widget::icon_button(t, Icon::Refresh, "", Some(Message::Pressed("Refresh")));
        row![
            tip::tip(
                t,
                widget::text_button(t, "Plain", Btn::Secondary, Some(Message::Pressed("Plain"))),
                "A tooltip names its target"
            ),
            tip::tip_with_keys(t, refresh, "Refresh", Some("Ctrl+R")),
            tip::tip_at(
                t,
                widget::text_button(t, "At once, to the right", Btn::Secondary, Some(Message::Pressed("Right"))),
                text("No delay").size(plancia_ui::typography::UI_SMALL),
                Position::Right,
                std::time::Duration::ZERO,
            ),
            tip::bubble(
                t,
                row![
                    text("What a tooltip looks like").size(plancia_ui::typography::UI_SMALL),
                    tip::key_caps(t, "Ctrl+Shift+N")
                ]
                .spacing(SPACE_2)
            ),
        ]
        .spacing(SPACE_4)
        .align_y(iced::Alignment::Center)
        .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let t = self.theme();
        let toggle = widget::text_button(t, "Switch theme", Btn::Secondary, Some(Message::ToggleTheme));
        let keys =
            row![tip::key_cap(t, "/"), tip::key_caps(t, "Ctrl+K"), tip::key_caps(t, "Ctrl+Shift+N")].spacing(SPACE_3);
        container(
            column![
                row![widget::title(t, "Foundation"), toggle].spacing(SPACE_4).align_y(iced::Alignment::Center),
                widget::card(t, widget::heading(t, "Focus regions and the ring"), self.regions()),
                widget::card(t, widget::heading(t, "Tooltips"), self.tooltips()),
                widget::card(t, widget::heading(t, "Key caps"), keys),
            ]
            .spacing(SPACE_4)
            .padding(SPACE_5),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::app_bg(t))
        .into()
    }
}

#[allow(dead_code)] // The headless tests include this file for `Foundation` only.
fn main() -> iced::Result {
    let app = iced::application(Foundation::default, |f: &mut Foundation, m| f.update(m), Foundation::view)
        .title("Plancia foundation widgets")
        .theme(|f: &Foundation| f.theme().iced_theme())
        .subscription(Foundation::subscription)
        .default_font(font::UI)
        .window_size((1000.0, 640.0));
    font::files().fold(app, |app, bytes| app.font(bytes)).run()
}
