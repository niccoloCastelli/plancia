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
use plancia_ui::chrome::{self, ClusterBarActions, ClusterTile};
use plancia_ui::focus::{self, Focus, Region};
use plancia_ui::menu::{self, MenuItem, MenuKey, MenuOutcome};
use plancia_ui::nav::{self, NavChild, NavGroup, NavLeaf, NavNode};
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::tip::{self, Position};
use plancia_ui::{Icon, Status, Theme, ThemeKind, font, widget};

pub const REGIONS: [Region; 3] = [Region("first"), Region("second"), Region("third")];
pub const ITEMS: usize = 3;
/// The region a pop-up menu is while it has focus.
pub const MENU: Region = Region("menu");
pub const WINDOW: iced::Size = iced::Size::new(1000.0, 1330.0);
/// How wide the left menu of the page is drawn.
pub const NESTED_WIDTH: f32 = 208.0;
/// How tall the cluster bars of the page are drawn.
pub const BAR_HEIGHT: f32 = 380.0;

fn tile(name: &'static str, favourite: bool, status: Status, state: &'static str) -> ClusterTile<Message> {
    ClusterTile {
        id: name.to_string(),
        name: name.to_string(),
        short: None,
        favourite,
        status,
        state: state.to_string(),
        active: false,
        protected: false,
        read_only: false,
        shortcut: None,
        on_press: Message::Pressed(name),
        on_menu: None,
    }
}

/// Two favourites and two others: one on screen, one renamed and
/// protected, one read-only, and the connection states.
pub fn few_tiles() -> Vec<ClusterTile<Message>> {
    vec![
        ClusterTile { active: true, ..tile("lab-dev", true, Status::Ok, "Connected") },
        ClusterTile {
            name: "Production".to_string(),
            short: Some("P1".to_string()),
            protected: true,
            ..tile("gke_project_europe-west1_main", true, Status::Inactive, "Not connected")
        },
        tile("staging", false, Status::Progress, "Connecting"),
        ClusterTile { read_only: true, ..tile("edge-berlin", false, Status::Error, "Unreachable") },
    ]
}

/// More clusters than the bar has room for.
pub fn many_tiles() -> Vec<ClusterTile<Message>> {
    const NAMES: [&str; 14] = [
        "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima",
        "mike", "november",
    ];
    NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let (status, state) =
                if index % 4 == 0 { (Status::Ok, "Connected") } else { (Status::Inactive, "Not connected") };
            tile(name, index < 3, status, state)
        })
        .collect()
}

/// The menu shown in place on the page, with the second row highlighted.
fn card_items() -> Vec<MenuItem<Message>> {
    vec![
        MenuItem::action("Connect", Message::Pressed("Connect")).with_icon(Icon::by_name("plug-zap")),
        MenuItem::action("Add to favourites", Message::Pressed("Star"))
            .with_icon(Icon::by_name("star"))
            .with_shortcut(Some("Ctrl+D")),
        MenuItem::checked("Follow the system", true, Message::Pressed("System")).with_icon(Some(Icon::Monitor)),
        MenuItem::disabled("Rename...").with_icon(Some(Icon::Pencil)),
        MenuItem::Separator,
        MenuItem::action("Delete", Message::Pressed("Delete")).with_icon(Icon::by_name("trash-2")).destructive(),
    ]
}

/// A menu with every kind of row.
pub fn menu_items() -> Vec<MenuItem<Message>> {
    vec![
        MenuItem::action("Import kubeconfig...", Message::Pressed("Import")).with_icon(Icon::by_name("import")),
        MenuItem::action("Reload kubeconfig", Message::Pressed("Reload"))
            .with_icon(Some(Icon::Refresh))
            .with_shortcut(Some("Ctrl+R")),
        MenuItem::Separator,
        MenuItem::checked("Dark theme", true, Message::Pressed("Dark")).with_icon(Some(Icon::Moon)),
        MenuItem::disabled("Close cluster").with_icon(Icon::by_name("unplug")),
        MenuItem::action("Settings", Message::Pressed("Settings"))
            .with_icon(Some(Icon::Settings))
            .with_shortcut(Some("Ctrl+,")),
        MenuItem::Separator,
        MenuItem::action("Remove", Message::Pressed("Remove")).with_icon(Icon::by_name("trash-2")).destructive(),
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    ToggleTheme,
    /// A region was pressed with the pointer, on this item.
    Press(usize, usize),
    Tab(bool),
    /// An arrow key: move inside the current region by this much.
    Move(isize),
    Pressed(&'static str),
    /// Open the menu at this point of the window, or close it.
    Menu(Option<iced::Point>),
    /// A key while the menu is open.
    MenuKey(MenuKey),
}

pub struct Foundation {
    pub kind: ThemeKind,
    pub focus: Focus,
    /// The current item of each region.
    pub items: [usize; 3],
    pub last_pressed: Option<&'static str>,
    /// Where the pop-up menu is open, and its highlighted row.
    pub menu: Option<iced::Point>,
    pub highlighted: Option<usize>,
}

impl Default for Foundation {
    fn default() -> Self {
        Self {
            kind: ThemeKind::Dark,
            focus: Focus::new(REGIONS),
            items: [0; 3],
            last_pressed: None,
            menu: None,
            highlighted: None,
        }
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
            Message::Move(by) if self.menu.is_some() => {
                self.update(Message::MenuKey(if by > 0 { MenuKey::Down } else { MenuKey::Up }));
            }
            Message::Move(by) => {
                if let Some(at) = self.focus.current().and_then(|r| REGIONS.iter().position(|x| *x == r)) {
                    self.items[at] = (self.items[at] as isize + by).rem_euclid(ITEMS as isize) as usize;
                    self.focus.used_keyboard();
                }
            }
            Message::Pressed(name) => {
                self.last_pressed = Some(name);
                self.close_menu();
            }
            Message::Menu(Some(at)) => {
                self.menu = Some(at);
                self.highlighted = None;
                self.focus.enter(MENU);
            }
            Message::Menu(None) => self.close_menu(),
            Message::MenuKey(key) => {
                if self.menu.is_none() {
                    return;
                }
                match menu::handle_key(&mut self.highlighted, &menu_items(), key) {
                    MenuOutcome::Moved => {}
                    MenuOutcome::Close => self.close_menu(),
                    MenuOutcome::Run(message) => self.update(message),
                }
            }
        }
    }

    fn close_menu(&mut self) {
        if self.menu.take().is_some() {
            self.highlighted = None;
            self.focus.leave();
        }
    }

    pub fn subscription(&self) -> Subscription<Message> {
        iced::event::listen_with(|event, _status, _window| match event {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => match key.as_ref() {
                Key::Named(Named::Tab) => Some(Message::Tab(modifiers.shift())),
                Key::Named(Named::Enter) => Some(Message::MenuKey(MenuKey::Enter)),
                Key::Named(Named::Escape) => Some(Message::MenuKey(MenuKey::Escape)),
                Key::Character(c) => c.chars().next().map(|c| Message::MenuKey(MenuKey::Char(c))),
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

    /// The four kinds of button, a disabled one, and an error banner: the
    /// danger colours in use.
    pub fn buttons(&self) -> Element<'_, Message> {
        let t = self.theme();
        let buttons = row![
            widget::text_button(t, "Apply", Btn::Primary, Some(Message::Pressed("Apply"))),
            widget::text_button(t, "Cancel", Btn::Secondary, Some(Message::Pressed("Cancel"))),
            widget::text_button(t, "More", Btn::Ghost, Some(Message::Pressed("More"))),
            widget::text_button(t, "Delete", Btn::Danger, Some(Message::Pressed("Delete"))),
            widget::text_button(t, "Delete", Btn::Danger, None),
        ]
        .spacing(SPACE_2)
        .align_y(iced::Alignment::Center);
        let banner = widget::banner(
            t,
            style::Banner::Error,
            "cannot reach https://lab.example.test:6443: Connection refused",
            Some(widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Pressed("Retry")))),
        );
        column![buttons, banner].spacing(SPACE_3).into()
    }

    /// A left menu whose group holds groups: one open with its entries
    /// one level in, one closed that holds the selected entry and is
    /// filled for it, and one whose long name is cut. The scrollbar has
    /// its lane left of the resize handle.
    pub fn nested_menu(&self) -> Element<'_, Message> {
        let t = self.theme();
        let leaf = |label: &'static str, selected: bool| {
            NavChild::Item(NavLeaf::new(label, Icon::by_name("component"), selected, Message::Pressed(label)))
        };
        let inner = |label: &'static str, open: bool, children: Vec<NavChild<Message>>| {
            NavChild::Group(NavGroup {
                label: label.to_string(),
                icon: None,
                open,
                on_toggle: Message::Pressed(label),
                count: Some(children.len()),
                children,
            })
        };
        let nodes = vec![
            NavNode::Item(NavLeaf::new(
                "Overview",
                Icon::by_name("layout-dashboard"),
                false,
                Message::Pressed("Overview"),
            )),
            NavNode::Group(NavGroup {
                label: "Custom Resources".to_string(),
                icon: Icon::by_name("puzzle"),
                open: true,
                on_toggle: Message::Pressed("Custom Resources"),
                count: None,
                children: vec![
                    inner("argoproj.io", true, vec![leaf("Applications", false), leaf("AppProjects", false)]),
                    inner("cert-manager.io", false, vec![leaf("Certificates", true), leaf("Issuers", false)]),
                    inner("gateway.networking.k8s.io", false, vec![leaf("Gateways", false)]),
                ],
            }),
        ];
        let menu =
            nav::Sidebar::new(t, nodes).width(NESTED_WIDTH).on_handle(false, |_| Message::Pressed("Resize")).view();
        container(menu).width(NESTED_WIDTH).height(BAR_HEIGHT).style(style::chrome(t)).into()
    }

    /// One cluster bar: these tiles, the catalog button on top and the Add
    /// and Settings buttons at the bottom.
    pub fn cluster_bar(&self, tiles: Vec<ClusterTile<Message>>, cursor: Option<usize>) -> Element<'_, Message> {
        let actions = ClusterBarActions {
            on_home: Message::Pressed("Clusters"),
            home_active: false,
            on_fleet: Some(Message::Pressed("Fleet")),
            fleet_active: false,
            fleet_shortcut: Some("Ctrl+Shift+F".to_string()),
            on_add: Some(Message::Pressed("Add cluster")),
            on_settings: Some(Message::Pressed("Settings")),
            settings_shortcut: Some("Ctrl+,".to_string()),
            on_scroll: None,
        };
        container(chrome::cluster_bar(self.theme(), actions, tiles, cursor)).height(BAR_HEIGHT).into()
    }

    /// The states of the cluster bar: favourites above the divider with
    /// one cluster on screen and one renamed; more clusters than fit, where
    /// the list scrolls between the buttons; and the keyboard on a tile.
    pub fn cluster_bars(&self) -> Element<'_, Message> {
        let t = self.theme();
        let described = |tiles, cursor, label: &'static str| {
            column![self.cluster_bar(tiles, cursor), widget::muted(t, label)].spacing(SPACE_2).width(110)
        };
        row![
            described(few_tiles(), None, "Favourites, a divider, the others"),
            described(many_tiles(), None, "More than fit: the list scrolls"),
            described(few_tiles(), Some(2), "The keyboard on a tile"),
        ]
        .spacing(SPACE_5)
        .into()
    }

    /// The mark for this theme, the application icon, and the icons of the
    /// window buttons and the favourite star.
    pub fn logo(&self) -> Element<'_, Message> {
        let t = self.theme();
        let on_light = self.kind == ThemeKind::Light;
        let app_icon = iced::widget::svg::Handle::from_memory(plancia_ui::icon::APP_ICON_SVG);
        let glyphs = [
            Icon::Minus,
            Icon::Square,
            Icon::WindowRestore,
            Icon::Close,
            Icon::Star,
            Icon::StarFilled,
            Icon::LayoutGrid,
        ];
        row![
            iced::widget::svg(plancia_ui::icon::mark(on_light)).width(16).height(16),
            iced::widget::svg(plancia_ui::icon::mark(on_light)).width(64).height(64),
            iced::widget::svg(app_icon).width(96).height(96),
            row(glyphs.map(|glyph| widget::icon(t, glyph, 24.0, plancia_ui::ColorToken::Text))).spacing(SPACE_3),
        ]
        .spacing(SPACE_5)
        .align_y(iced::Alignment::Center)
        .into()
    }

    pub fn view(&self) -> Element<'_, Message> {
        let t = self.theme();
        let toggle = widget::text_button(t, "Switch theme", Btn::Secondary, Some(Message::ToggleTheme));
        let keys =
            row![tip::key_cap(t, "/"), tip::key_caps(t, "Ctrl+K"), tip::key_caps(t, "Ctrl+Shift+N")].spacing(SPACE_3);
        let page = container(
            column![
                row![widget::title(t, "Foundation"), toggle].spacing(SPACE_4).align_y(iced::Alignment::Center),
                widget::card(t, widget::heading(t, "Focus regions and the ring"), self.regions()),
                widget::card(t, widget::heading(t, "Tooltips"), self.tooltips()),
                widget::card(t, widget::heading(t, "Key caps"), keys),
                widget::card(t, widget::heading(t, "Buttons and an error banner"), self.buttons()),
                widget::card(t, widget::heading(t, "Logo and window icons"), self.logo()),
                row![
                    container(widget::card(
                        t,
                        widget::heading(t, "Menu, and groups inside a group of the left menu"),
                        row![
                            column![
                                menu::menu(t, card_items(), Some(1)),
                                widget::text_button(
                                    t,
                                    "Open as a pop-up",
                                    Btn::Secondary,
                                    Some(Message::Menu(Some(iced::Point::new(420.0, 300.0))))
                                ),
                            ]
                            .spacing(SPACE_4),
                            self.nested_menu(),
                        ]
                        .spacing(SPACE_4),
                    ))
                    .width(Length::Fill),
                    container(widget::card(t, widget::heading(t, "Cluster bar"), self.cluster_bars())).width(430),
                ]
                .spacing(SPACE_4),
            ]
            .spacing(SPACE_4)
            .padding(SPACE_5),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(style::app_bg(t));
        match self.menu {
            Some(at) => {
                let items = menu_items();
                let size = iced::Size::new(MENU_WIDTH, menu::height(&items));
                let at = menu::place(at, size, WINDOW);
                iced::widget::stack![page, menu::at(at, menu::menu(t, items, self.highlighted), Message::Menu(None))]
                    .into()
            }
            None => page.into(),
        }
    }
}

#[allow(dead_code)] // The headless tests include this file for `Foundation` only.
fn main() -> iced::Result {
    let app = iced::application(Foundation::default, |f: &mut Foundation, m| f.update(m), Foundation::view)
        .title("Plancia foundation widgets")
        .theme(|f: &Foundation| f.theme().iced_theme())
        .subscription(Foundation::subscription)
        .default_font(font::UI)
        .window_size(WINDOW);
    font::files().fold(app, |app, bytes| app.font(bytes)).run()
}
