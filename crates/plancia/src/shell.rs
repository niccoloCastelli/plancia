//! The chrome of the window: the title bar with its menus, the cluster
//! rail, and the dialogs. Assembled from `plancia_ui::chrome`; this file
//! only decides what goes in them.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length, Point, Subscription, Task};
use plancia_core::display_path;
use plancia_ui::chrome::{self, ClusterBarActions, ClusterTile, MenuItem, WindowControls};
use plancia_ui::focus::Focus;
use plancia_ui::menu::{self, MenuKey, MenuOutcome};
use plancia_ui::nav::{self, HandleEvent, NavKey, Resized};
use plancia_ui::space::*;
use plancia_ui::style::Btn;
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Field};
use plancia_ui::{ColorToken as T, Icon, detail, font, form, input, zoom};

use crate::app::{Active, App, Appearance, Dialog, Message, REPOSITORY, WindowCmd};
use crate::clusters::{ClusterDialog, ClusterMsg};
use crate::icons::{action, named};
use crate::keys::{self, CLUSTER_BAR, Command, DOCK, LEFT_MENU, POD_COMB, POPUP, SIDE_PANEL, TABLE, VIEW_HEADER};
use crate::section::Section;
use crate::sidebar::Group;
use crate::view::connection_status;

/// The titles of the menus in the title bar.
pub const MENUS: [&str; 4] = ["File", "View", "Cluster", "Help"];

/// The widget id of the star of a context in the catalog, for tests.
pub fn star_id(context: &str) -> String {
    format!("star:{context}")
}

/// The message that hands a key to the context menu of a text in a
/// cluster's tab.
type ToTextMenu = fn(crate::app::TabId, MenuKey) -> Message;

impl App {
    /// The rows of the title-bar menu at `index`.
    pub fn menu_items(&self, index: usize) -> Vec<MenuItem<Message>> {
        match index {
            0 => {
                let close = match self.active_tab() {
                    Some(tab) => MenuItem::action(format!("Close {}", tab.context), Message::CloseTab(tab.id))
                        .with_icon(named(action::DISCONNECT)),
                    None => MenuItem::disabled("Close cluster").with_icon(named(action::DISCONNECT)),
                };
                vec![
                    MenuItem::action("Import kubeconfig...", Message::ImportKubeconfig)
                        .with_icon(named(action::IMPORT)),
                    MenuItem::action("Reload kubeconfig", Message::ReloadCatalog).with_icon(named(action::RELOAD)),
                    MenuItem::Separator,
                    close,
                    MenuItem::Separator,
                    MenuItem::action("Command palette\u{2026}", Message::OpenPalette)
                        .with_icon(named("search"))
                        .with_shortcut(keys::keys_of(Command::Palette)),
                    MenuItem::action("Settings", Message::ShowDialog(Some(Dialog::Settings)))
                        .with_icon(named(action::SETTINGS))
                        .with_shortcut(keys::keys_of(Command::Settings)),
                    MenuItem::Separator,
                    MenuItem::action("Quit", Message::Quit)
                        .with_icon(named(action::QUIT))
                        .with_shortcut(keys::keys_of(Command::Quit)),
                ]
            }
            1 => vec![
                MenuItem::checked("Clusters", self.active == Active::Catalog, Message::ShowCatalog)
                    .with_icon(named(action::CATALOG)),
                MenuItem::checked("Fleet", self.active == Active::Fleet, Message::Fleet(crate::fleet::Event::Show))
                    .with_icon(named(action::FLEET))
                    .with_shortcut(keys::keys_of(Command::Fleet)),
                MenuItem::checked(
                    "Collapse left menu",
                    self.settings.sidebar_collapsed,
                    Message::Shell(Msg::ToggleSidebar),
                )
                .with_icon(named("panel-left"))
                .with_shortcut(keys::keys_of(Command::ToggleSidebar)),
                MenuItem::Separator,
                self.zoom_item("Zoom in".to_string(), Zoom::In)
                    .with_icon(named(action::ZOOM_IN))
                    .with_shortcut(keys::keys_of(Command::ZoomIn)),
                self.zoom_item("Zoom out".to_string(), Zoom::Out)
                    .with_icon(named(action::ZOOM_OUT))
                    .with_shortcut(keys::keys_of(Command::ZoomOut)),
                self.zoom_item(self.reset_zoom_label(), Zoom::Reset)
                    .with_icon(named(action::ZOOM_RESET))
                    .with_shortcut(keys::keys_of(Command::ZoomReset)),
                MenuItem::Separator,
                MenuItem::checked(
                    "Theme: follow the system",
                    self.appearance == Appearance::System,
                    Message::SetAppearance(Appearance::System),
                )
                .with_icon(named(action::THEME_SYSTEM)),
                MenuItem::checked(
                    "Theme: light",
                    self.appearance == Appearance::Light,
                    Message::SetAppearance(Appearance::Light),
                )
                .with_icon(named(action::THEME_LIGHT)),
                MenuItem::checked(
                    "Theme: dark",
                    self.appearance == Appearance::Dark,
                    Message::SetAppearance(Appearance::Dark),
                )
                .with_icon(named(action::THEME_DARK)),
            ],
            2 => {
                let tab = self.active_tab();
                let favourite = match tab {
                    Some(tab) => {
                        let label = if self.is_favourite(&tab.context) {
                            "Remove from favourites"
                        } else {
                            "Add to favourites"
                        };
                        MenuItem::action(label, Message::ToggleFavourite(tab.context.clone()))
                    }
                    None => MenuItem::disabled("Add to favourites"),
                };
                vec![
                    match tab {
                        Some(tab) => MenuItem::action("Reconnect", Message::Reconnect(tab.id)),
                        None => MenuItem::disabled("Reconnect"),
                    }
                    .with_icon(named(action::CONNECT)),
                    match tab {
                        Some(tab) => MenuItem::action("Disconnect and close", Message::CloseTab(tab.id)),
                        None => MenuItem::disabled("Disconnect and close"),
                    }
                    .with_icon(named(action::DISCONNECT)),
                    MenuItem::Separator,
                    // Off without a connected cluster, and in a read-only one.
                    match tab.filter(|tab| tab.session.is_some() && !tab.browser.protect.read_only) {
                        Some(_) => MenuItem::action(crate::create_view::MENU_ROW, Message::OpenCreate),
                        None => MenuItem::disabled(crate::create_view::MENU_ROW),
                    }
                    .with_icon(named("plus"))
                    .with_shortcut(keys::keys_of(Command::CreateResource)),
                    MenuItem::Separator,
                    MenuItem::action("Reload kubeconfig", Message::ReloadCatalog).with_icon(named(action::RELOAD)),
                    favourite.with_icon(named(action::FAVOURITE)),
                ]
            }
            _ => vec![
                MenuItem::action("Keyboard shortcuts", Message::Shell(Msg::Shortcuts(true)))
                    .with_icon(named("keyboard"))
                    .with_shortcut(keys::keys_of(Command::ShortcutsHelp)),
                MenuItem::Separator,
                MenuItem::action("About Plancia", Message::ShowDialog(Some(Dialog::About)))
                    .with_icon(named(action::ABOUT)),
            ],
        }
    }

    /// The zoom level in use, in percent.
    pub fn zoom(&self) -> u16 {
        zoom::level(self.settings.zoom)
    }

    /// What the window's scale is multiplied by: the zoom.
    pub fn scale_factor(&self) -> f32 {
        zoom::factor(self.settings.zoom)
    }

    /// The level a step of zoom leads to; `None` when it leads nowhere.
    fn zoom_after(&self, step: Zoom) -> Option<u16> {
        let now = self.zoom();
        match step {
            Zoom::In => zoom::larger(now),
            Zoom::Out => zoom::smaller(now),
            Zoom::Reset => (now != zoom::DEFAULT).then_some(zoom::DEFAULT),
        }
    }

    /// A zoom command of the View menu, disabled when it leads nowhere.
    fn zoom_item(&self, label: String, step: Zoom) -> MenuItem<Message> {
        match self.zoom_after(step) {
            Some(_) => MenuItem::action(label, Message::Shell(Msg::Zoom(step))),
            None => MenuItem::disabled(label),
        }
    }

    /// "Reset zoom", with the level in brackets when it is not 100%.
    fn reset_zoom_label(&self) -> String {
        match self.zoom() {
            zoom::DEFAULT => "Reset zoom".to_string(),
            level => format!("Reset zoom ({level}%)"),
        }
    }

    pub(crate) fn title_bar(&self) -> Element<'_, Message> {
        let t = self.theme();
        // The button shows where a press goes, not where the theme is:
        // it walks System, Light, Dark and round again.
        let (glyph, tip) = match self.appearance {
            Appearance::System => (Icon::Sun, "Switch to the light theme"),
            Appearance::Light => (Icon::Moon, "Switch to the dark theme"),
            Appearance::Dark => (Icon::Monitor, "Follow the system theme"),
        };
        let appearance = widget::icon_button(t, glyph, tip, Some(Message::CycleAppearance));
        let toggle = widget::icon_button_with_keys(
            t,
            Icon::PanelLeft,
            if self.settings.sidebar_collapsed { "Expand left menu" } else { "Collapse left menu" },
            keys::keys_of(Command::ToggleSidebar).as_deref(),
            self.active_tab().is_some().then_some(Message::Shell(Msg::ToggleSidebar)),
        );
        let controls = self.custom_title_bar.then(|| WindowControls {
            maximized: self.maximized,
            on_drag: Message::Window(WindowCmd::Drag),
            on_toggle_maximize: Message::Window(WindowCmd::ToggleMaximize),
            on_minimize: Message::Window(WindowCmd::Minimize),
            on_close: Message::Window(WindowCmd::Close),
        });
        // Under the desktop's own title bar the name is already shown above.
        let title = if self.custom_title_bar { self.window_title() } else { String::new() };
        // The cluster on screen says how careful it is, on every page.
        let mut trailing = row![].spacing(SPACE_1).align_y(iced::Alignment::Center);
        let protect = self.active_tab().map(|tab| self.protection_of(&tab.context)).unwrap_or_default();
        if protect.is_protected() {
            let badge = widget::badge(t, Icon::ShieldCheck, chrome::PROTECTED, true);
            trailing = trailing.push(plancia_ui::tip::tip(t, badge, crate::protect::PROTECTED_TIP));
        }
        if protect.read_only {
            let badge = widget::badge(t, Icon::Lock, chrome::READ_ONLY, false);
            trailing = trailing.push(plancia_ui::tip::tip(t, badge, crate::protect::READ_ONLY_TIP));
        }
        if protect.is_protected() || protect.read_only {
            trailing = trailing.push(Space::new().width(SPACE_1));
        }
        chrome::title_bar(
            t,
            &MENUS,
            self.menu,
            |index| Message::Menu(Some(index)),
            Message::MenuHover,
            title,
            Some(trailing.push(toggle).push(appearance).into()),
            controls,
        )
    }

    /// The window's title: the cluster, a middle dot, then the view, e.g.
    /// "dev · Pods". "Plancia" on the Clusters page.
    pub fn window_title(&self) -> String {
        if self.active == Active::Fleet {
            return "Plancia \u{b7} Fleet".to_string();
        }
        let Some(tab) = self.active_tab() else { return "Plancia".to_string() };
        let view = match tab.browser.current_kind().filter(|_| tab.section.browses()) {
            Some(kind) => tab
                .section
                .builtin_kinds()
                .iter()
                .find(|(group, name, _)| kind.is(group, name))
                .map(|(_, _, label)| label.to_string())
                .unwrap_or_else(|| kind.kind.clone()),
            None => tab.section.label().to_string(),
        };
        format!("{} \u{b7} {view}", self.cluster_label(&tab.context))
    }

    /// The clusters of the cluster bar as `(context, favourite)`, in the
    /// bar's order: favourites first, then the others, each group as it
    /// was arranged.
    pub fn cluster_tiles(&self) -> Vec<(&str, bool)> {
        self.rail_contexts().into_iter().map(|context| (context, self.is_favourite(context))).collect()
    }

    pub(crate) fn rail(&self) -> Element<'_, Message> {
        let t = self.theme();
        let tiles = self.cluster_tiles().into_iter().enumerate().map(|(index, (context, favourite))| {
            let tab = self.tabs.iter().find(|tab| tab.context == context);
            let protect = self.protection_of(context);
            let (status, state) = match tab {
                Some(tab) => connection_status(&tab.state),
                None => (plancia_ui::Status::Inactive, "Not connected"),
            };
            ClusterTile {
                id: context.to_string(),
                name: self.cluster_label(context),
                short: self.cluster_short(context),
                favourite,
                status,
                state: state.to_string(),
                active: tab.is_some_and(|tab| self.active == Active::Cluster(tab.id)),
                protected: protect.is_protected(),
                read_only: protect.read_only,
                shortcut: u8::try_from(index + 1)
                    .ok()
                    .filter(|n| *n <= 9)
                    .and_then(|n| keys::keys_of(Command::OpenCluster(n))),
                on_press: match tab {
                    Some(tab) => Message::SelectTab(tab.id),
                    None => Message::Open(context.to_string()),
                },
                on_menu: Some(Message::RailMenu(Some(context.to_string()))),
            }
        });
        let actions = ClusterBarActions {
            on_home: Message::ShowCatalog,
            home_active: self.active == Active::Catalog,
            on_fleet: Some(Message::Fleet(crate::fleet::Event::Show)),
            fleet_active: self.active == Active::Fleet,
            fleet_shortcut: keys::keys_of(Command::Fleet),
            on_add: Some(Message::ImportKubeconfig),
            on_settings: Some(Message::ShowDialog(Some(Dialog::Settings))),
            settings_shortcut: keys::keys_of(Command::Settings),
            on_scroll: Some(|offset| Message::Shell(Msg::Cluster(ClusterMsg::Scrolled(offset)))),
        };
        let cursor = self.shell.cluster_cursor.filter(|_| self.shows_ring(CLUSTER_BAR));
        chrome::cluster_bar(t, actions, tiles, cursor)
    }

    /// Whether `region` should draw its focus ring now: it has keyboard
    /// focus and nothing floats above the window.
    pub fn shows_ring(&self, region: plancia_ui::focus::Region) -> bool {
        self.shell.focus.shows_ring(region) && !self.popup_open()
    }

    /// Whether a menu or dialog is open.
    fn popup_open(&self) -> bool {
        self.quit_ask
            || self.menu.is_some()
            || self.rail_menu.is_some()
            || self.shell.group_menu.is_some()
            || self.dialog.is_some()
            || self.shell.shortcuts
            || self.palette.is_some()
            || self.shell.cluster_dialog.is_some()
            || self.active_tab().is_some_and(|tab| {
                tab.browser.popup_open()
                    || tab.browser.ask.is_some()
                    || tab.forwards.ask.is_some()
                    || tab.view_ask.is_some()
                    || tab.pins.ask.is_some()
                    || tab.helm.as_ref().is_some_and(|h| h.ask.is_some())
                    || tab.argo.as_ref().is_some_and(|argo| argo.ask.is_some())
                    || tab.automations.ask.is_some()
                    || tab.create.as_ref().is_some_and(|create| create.ask.is_some() || create.discarding)
            })
    }

    /// Whether the menu of this cluster is open where the pointer asked
    /// for it, on its row of the Clusters page or its card of the Fleet
    /// page: the row or the card then keeps its hover fill.
    pub(crate) fn cluster_menu_over(&self, context: &str) -> bool {
        self.shell.cluster_menu_at.is_some() && self.rail_menu.as_deref() == Some(context)
    }

    /// The rows of the pop-up menu of a cluster tile.
    fn cluster_menu_items(&self, context: &str) -> Vec<MenuItem<Message>> {
        let open = match self.tabs.iter().find(|tab| tab.context == context) {
            Some(tab) => MenuItem::action("Disconnect", Message::CloseTab(tab.id)).with_icon(named(action::DISCONNECT)),
            None => MenuItem::action("Connect", Message::Open(context.to_string())).with_icon(named(action::CONNECT)),
        };
        let favourite = if self.is_favourite(context) { "Remove from favourites" } else { "Add to favourites" };
        let cluster = |message: ClusterMsg| Message::Shell(Msg::Cluster(message));
        let known = self.catalog.get(context).is_some();
        let protect = self.protection_of(context);
        let when = |enabled: bool, label: &str, message: ClusterMsg| {
            if enabled { MenuItem::action(label, cluster(message)) } else { MenuItem::disabled(label) }
        };
        let to = || context.to_string();
        vec![
            open,
            MenuItem::action(favourite, Message::ToggleFavourite(to()))
                .with_icon(named(if self.is_favourite(context) { "star-filled" } else { action::FAVOURITE })),
            // Dragging a tile is not there: these two arrange the bar.
            when(self.can_move_cluster(context, true), "Move up", ClusterMsg::Move(to(), true))
                .with_icon(named("arrow-up")),
            when(self.can_move_cluster(context, false), "Move down", ClusterMsg::Move(to(), false))
                .with_icon(named("arrow-down")),
            when(known, "Rename", ClusterMsg::Edit(to(), false)).with_icon(named("pencil")),
            when(known, "Settings", ClusterMsg::Edit(to(), true)).with_icon(named(action::SETTINGS)),
            MenuItem::Separator,
            // The two settings of the dialog's Protection section, at hand.
            when(known, "Protected", ClusterMsg::Protect(to(), !protect.is_protected()))
                .with_icon(named("shield-check"))
                .check(protect.is_protected()),
            when(known, "Read-only", ClusterMsg::Lock(to(), !protect.read_only))
                .with_icon(named("lock"))
                .check(protect.read_only),
            MenuItem::Separator,
            // Out of sight only: nothing is removed anywhere.
            when(known, "Hide", ClusterMsg::Hide(to())).with_icon(named("eye-off")),
            // The one row that edits a kubeconfig file.
            when(known, crate::clusters::REMOVE_ENTRY, ClusterMsg::AskRemoveEntry(to()))
                .with_icon(named("file-x"))
                .destructive(),
        ]
    }

    /// The rows of the menu of a group of the collapsed left menu: its
    /// kinds, the current one checked.
    fn group_menu_items(&self, group: Group) -> Vec<MenuItem<Message>> {
        // The pinned objects, or the saved views.
        let Group::Section(section) = group else { return self.kept_menu_items(group) };
        let Some(tab) = self.active_tab() else { return Vec::new() };
        let Some(catalog) = tab.browser.catalog() else {
            return vec![MenuItem::disabled("Waiting for the cluster...")];
        };
        let current = (section == tab.section).then(|| tab.browser.current_kind()).flatten();
        let mut items = vec![MenuItem::disabled(section.label()), MenuItem::Separator];
        for group in section.kinds(catalog) {
            // A titled set of kinds is a section of the menu.
            if !group.title.is_empty() {
                items.push(MenuItem::Separator);
                items.push(MenuItem::disabled(group.title));
            }
            for (label, kind) in group.kinds {
                let icon = crate::icons::icon_of(&kind.kind, kind.custom);
                let checked = current == Some(&kind);
                items.push(
                    MenuItem::action(label, Message::OpenKind(tab.id, section, kind)).with_icon(icon).check(checked),
                );
            }
        }
        // The views of the group that are not kinds.
        for extra in section.extras() {
            let icon = crate::icons::section_icon(*extra);
            let go = Message::SelectSection(tab.id, *extra);
            items.push(MenuItem::action(extra.label(), go).with_icon(icon).check(*extra == tab.section));
        }
        items
    }

    /// The menu the keyboard is in, if one is open: its rows.
    fn open_menu_items(&self) -> Option<Vec<MenuItem<Message>>> {
        if let Some(index) = self.menu {
            Some(self.menu_items(index))
        } else if let Some(context) = &self.rail_menu {
            Some(self.cluster_menu_items(context))
        } else {
            self.shell.group_menu.map(|group| self.group_menu_items(group))
        }
    }

    /// The layers above the page: an open menu, the rail's pop-up menu, a
    /// dialog, and the window's resize edges.
    pub(crate) fn overlays(&self) -> Vec<Element<'_, Message>> {
        let t = self.theme();
        let mut layers = Vec::new();
        let row = self.shell.menu_row;
        if let Some(index) = self.menu {
            let anchor = iced::Rectangle {
                x: chrome::menu_x(&MENUS, index),
                y: 0.0,
                width: chrome::menu_title_width(MENUS[index]),
                height: TITLE_BAR + BORDER_WIDTH - menu::ANCHOR_GAP,
            };
            layers.push(menu::under(anchor, menu::menu(t, self.menu_items(index), row), Message::Menu(None)));
        }
        if let Some(context) = &self.rail_menu
            && let Some(pointer) = self.shell.cluster_menu_at
        {
            // Asked for on a row of the Clusters page or a card of the
            // Fleet page: where the pointer was, kept inside the window.
            let items = self.cluster_menu_items(context);
            let window = self.shell.window_size().unwrap_or(iced::Size::new(f32::MAX, self.shell.window_height));
            let at = menu::place(pointer, iced::Size::new(MENU_WIDTH, menu::height(&items)), window);
            layers.push(menu::at(at, menu::menu(t, items, row), Message::RailMenu(None)));
        } else if let Some(context) = &self.rail_menu {
            let tiles = self.cluster_tiles();
            if let Some(position) = tiles.iter().position(|(c, _)| c == context) {
                let favourites = tiles.iter().filter(|(_, favourite)| *favourite).count();
                let listed = chrome::cluster_menu_y(position, favourites, tiles.len()) - self.shell.cluster_scroll;
                // A tile scrolled out of sight still opens its menu beside the list.
                let y = TITLE_BAR + BORDER_WIDTH + listed.max(chrome::cluster_list_top());
                let items = self.cluster_menu_items(context);
                let at = menu::place(
                    Point::new(CLUSTER_BAR_WIDTH, y),
                    iced::Size::new(MENU_WIDTH, menu::height(&items)),
                    iced::Size::new(f32::MAX, self.shell.window_height),
                );
                layers.push(menu::at(at, menu::menu(t, items, row), Message::RailMenu(None)));
            }
        }
        if let Some(group) = self.shell.group_menu {
            let groups = self.active_tab().map(|tab| self.sidebar_groups(tab)).unwrap_or_default();
            let index = groups.iter().position(|shown| *shown == group).unwrap_or_default();
            let items = self.group_menu_items(group);
            let (x, y) = match group {
                // Under the row of the pin: the Pinned group is the first
                // of the left menu, so its rows follow its own.
                Group::Pin(at) => (
                    CLUSTER_BAR_WIDTH + BORDER_WIDTH + SPACE_2 + nav::CHILD_INDENT,
                    TITLE_BAR + BORDER_WIDTH + nav::row_bottom(at + 1) - self.shell.nav_scroll,
                ),
                _ => (
                    CLUSTER_BAR_WIDTH + BORDER_WIDTH + SIDEBAR_COLLAPSED_WIDTH,
                    TITLE_BAR + BORDER_WIDTH + nav::collapsed_y(index),
                ),
            };
            let at = menu::place(
                Point::new(x, y),
                iced::Size::new(MENU_WIDTH, menu::height(&items)),
                iced::Size::new(f32::MAX, self.shell.window_height),
            );
            layers.push(menu::at(at, menu::menu(t, items, row), Message::Shell(Msg::GroupMenu(None))));
        }
        match self.dialog {
            Some(Dialog::Settings) => layers.push(self.settings_dialog()),
            Some(Dialog::About) => layers.push(self.about_dialog()),
            None => {}
        }
        if self.shell.shortcuts {
            layers.push(self.shortcuts_dialog());
        }
        if let Some(dialog) = self.cluster_dialog() {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.ask_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.helm_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.forwards_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.quit_dialog() {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.argo_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.views_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.pins_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.automations_dialog(tab)) {
            layers.push(dialog);
        }
        if let Some(dialog) = self.active_tab().and_then(|tab| self.create_dialog(tab)) {
            layers.push(dialog);
        }
        if !self.shell.toasts.is_empty() {
            use crate::clusters::ClusterMsg;
            layers.push(plancia_ui::toast::stack(
                t,
                &self.shell.toasts,
                |toast| Message::Shell(Msg::Cluster(ClusterMsg::DismissToast(toast))),
                |toast, hovered| Message::Shell(Msg::Cluster(ClusterMsg::HoverToast(toast, hovered))),
                |toast| Message::Shell(Msg::Cluster(ClusterMsg::ToastAction(toast))),
            ));
        }
        if let Some(open) = &self.palette {
            layers.push(plancia_ui::palette::view(
                t,
                &open.state,
                &open.entries,
                self.shell.window_width,
                Message::Palette,
            ));
        }
        if self.custom_title_bar && !self.maximized {
            layers.push(chrome::resize_edges(|direction| Message::Window(WindowCmd::Resize(direction))));
        }
        layers
    }

    /// Help > Keyboard shortcuts: every shortcut of the registry.
    fn shortcuts_dialog(&self) -> Element<'_, Message> {
        let t = self.theme();
        let close = Message::Shell(Msg::Shortcuts(false));
        let rows = keys::SHORTCUTS.iter().map(|shortcut| {
            row![
                text(shortcut.label).size(UI).color(t.color(T::Text)).width(Length::Fill),
                plancia_ui::tip::key_caps(t, &shortcut.keys()),
            ]
            .spacing(SPACE_4)
            .align_y(Alignment::Center)
            .into()
        });
        let body = column![
            column(rows).spacing(SPACE_2),
            widget::muted(
                t,
                "In a list, the arrow keys move and single letters act on the selected row. \
                 Letters never act while you type in a field.",
            ),
            row![
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Close", Btn::Secondary, self.dialog_ring(0), Some(close.clone()))
            ],
        ]
        .spacing(SPACE_4);
        chrome::modal(t, chrome::dialog(t, "Keyboard shortcuts", 560.0, body, close.clone()), close)
    }

    fn settings_dialog(&self) -> Element<'_, Message> {
        let t = self.theme();
        let close = Message::ShowDialog(None);
        let theme = detail::segmented(
            t,
            [
                ("System", self.appearance == Appearance::System, Message::SetAppearance(Appearance::System)),
                ("Light", self.appearance == Appearance::Light, Message::SetAppearance(Appearance::Light)),
                ("Dark", self.appearance == Appearance::Dark, Message::SetAppearance(Appearance::Dark)),
            ],
        );

        let mut files = column![].spacing(SPACE_2);
        if self.settings.kubeconfigs.is_empty() {
            files = files.push(widget::muted(t, "No kubeconfig files added yet."));
        }
        for path in &self.settings.kubeconfigs {
            files = files.push(
                row![
                    text(display_path(path)).size(MONO).font(font::MONO).color(t.color(T::Text)).width(Length::Fill),
                    widget::text_button(t, "Remove", Btn::Ghost, Some(Message::RemoveKubeconfig(path.clone()))),
                ]
                .spacing(SPACE_2)
                .align_y(Alignment::Center),
            );
        }
        let typed = !self.import_path.trim().is_empty();
        let add = row![
            input::text_field(
                t,
                "Path to a kubeconfig file",
                &self.import_path,
                Message::ImportPathChanged,
                typed.then_some(Message::ImportPathSubmit),
            ),
            widget::text_button(t, "Add", Btn::Secondary, typed.then_some(Message::ImportPathSubmit)),
            widget::text_button(t, "Browse...", Btn::Secondary, Some(Message::ImportKubeconfig)),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
        let defaults: Vec<String> = plancia_core::kubeconfig::default_paths().iter().map(|p| display_path(p)).collect();
        let explain = format!(
            "Plancia always reads {} (KUBECONFIG, or ~/.kube/config without it). Files added here are read \
             after those, and only their path is kept: credentials stay in the file.",
            defaults.join(", ")
        );

        let about_file = Field::new(
            "Settings file",
            self.settings_path().map(|p| display_path(&p)).unwrap_or_else(|| "not saved".to_string()),
        );
        // Where the logins Plancia keeps are, and why when it is not
        // the keyring.
        let logins = Field::new(
            "Logins",
            match &self.logins_place {
                plancia_core::vault::Place::Asking => "Asking the system keyring".to_string(),
                plancia_core::vault::Place::Keyring => "System keyring, as \"Plancia logins\"".to_string(),
                plancia_core::vault::Place::File(why) => format!("logins.toml, not encrypted. No keyring: {why}"),
            },
        );
        #[cfg_attr(not(feature = "screenshot"), allow(unused_mut))]
        let mut files_rows = vec![about_file];
        // Settings that are not saved keep no login either.
        if self.settings_path().is_some() {
            files_rows.push(logins);
        }
        // For development only: how the title bar came to be drawn.
        #[cfg(feature = "screenshot")]
        files_rows.push(Field::new(
            "Title bar",
            match self.settings.title_bar {
                plancia_core::TitleBar::Auto | plancia_core::TitleBar::Custom => "Drawn by Plancia",
                plancia_core::TitleBar::System => "Drawn by the desktop",
            },
        ));
        // How many runs of an automation go at the same time.
        let chosen = plancia_automation::batch::limit(usize::from(self.settings.automation_runs));
        let choice =
            |label: &'static str, runs: u16| (label, usize::from(runs) == chosen, Message::SetAutomationRuns(runs));
        let runs =
            detail::segmented(t, [choice("1", 1), choice("2", 2), choice("4", 4), choice("8", 8), choice("16", 16)]);
        let runs_explain = format!(
            "An automation started on several resources runs on {chosen} at a time; the others wait their turn."
        );
        let runs = form::Field::new("Runs at a time", row![runs]).segmented().help(t, runs_explain);
        let mut sections = vec![
            form::section(t, "Theme", [form::Field::bare(row![theme]).view(t)]),
            form::section(t, "Kubeconfig files", [widget::muted(t, explain), files.into(), add.into()]),
            form::section(t, "Automations", [runs.view(t)]),
            form::section(t, "Shell on a node", self.node_shell_settings()),
        ];
        if crate::tray::SUPPORTED {
            sections.push(form::section(t, "Window", [self.tray_setting()]));
        }
        if let Some(hidden) = self.hidden_clusters() {
            sections.push(form::section(t, "Hidden clusters", [hidden]));
        }
        sections.push(form::section(t, "Files", [widget::key_value(t, files_rows)]));
        // Every change applies at once: Done only closes, so it is not
        // the one filled button a dialog may have.
        sections.push(form::actions([chrome::dialog_button(
            t,
            "Done",
            Btn::Secondary,
            self.dialog_ring(0),
            Some(close.clone()),
        )]));
        let body = form::body(sections);
        chrome::modal(t, chrome::dialog(t, "Settings", 620.0, body, close.clone()), close)
    }

    /// The files tab that is in front of the dock of the cluster on
    /// screen, when the dock shows its content: the cluster and the tab.
    fn files_on_screen(&self) -> Option<(crate::app::TabId, crate::dock::DockId)> {
        let tab = self.active_tab()?;
        let open = tab.dock.active_tab().filter(|_| tab.dock.shows_content())?;
        open.files().map(|_| (tab.id, open.id))
    }

    /// Whether the path field of that tab holds something else than the
    /// path of the directory it shows.
    fn files_path_is_edited(&self) -> bool {
        self.files_on_screen()
            .and_then(|(id, dock)| self.tab(id)?.dock.tab(dock)?.files())
            .is_some_and(|files| files.typed != files.path())
    }

    /// Settings, Shell on a node: the image and the namespace of the pod
    /// the shell runs through. An empty field is the default, which
    /// shows as its placeholder.
    fn node_shell_settings(&self) -> [Element<'_, Message>; 2] {
        use plancia_core::node_shell::{DEFAULT_IMAGE, DEFAULT_NAMESPACE};
        let t = self.theme();
        let image =
            input::text_field(t, DEFAULT_IMAGE, &self.settings.node_shell_image, Message::SetNodeShellImage, None);
        let namespace = input::text_field(
            t,
            DEFAULT_NAMESPACE,
            &self.settings.node_shell_namespace,
            Message::SetNodeShellNamespace,
            None,
        );
        [
            form::Field::new("Image", image)
                .help(
                    t,
                    "The shell runs through a privileged pod of this image, which needs nsenter and sleep. Name a \
                     copy in your own registry where the nodes cannot pull from Docker Hub.",
                )
                .view(t),
            form::Field::new("Namespace", namespace)
                .help(
                    t,
                    "Where the pod is made. It must admit privileged pods; the pod is deleted when the shell ends.",
                )
                .view(t),
        ]
    }

    /// Settings, Window: whether closing the window leaves Plancia in
    /// the system tray. Disabled, with the reason, where there is none.
    fn tray_setting(&self) -> Element<'_, Message> {
        let t = self.theme();
        let on = self.settings.close_to_tray;
        let (toggle, help) = match &self.tray {
            crate::tray::State::Unavailable(why) if on => (None, why.clone()),
            _ => (
                Some(Message::SetCloseToTray(!on)),
                "Watches, logs, shells, port-forwards and automations go on. Show Plancia or Quit from the tray icon."
                    .to_string(),
            ),
        };
        let label = "Keep running in the system tray when the window is closed";
        form::Field::bare(widget::checkbox(t, label, on, toggle)).help(t, help).view(t)
    }

    fn about_dialog(&self) -> Element<'_, Message> {
        let t = self.theme();
        let close = Message::ShowDialog(None);
        let fields = [
            Field::mono("Version", env!("CARGO_PKG_VERSION")),
            Field::new("Licence", "GPL-3.0-only (GNU General Public License, version 3)"),
            Field::mono("Source", REPOSITORY),
        ];
        let body = column![
            widget::title(t, "Plancia"),
            widget::muted(t, "A lightweight native Kubernetes desktop UI."),
            widget::key_value(t, fields),
            row![
                chrome::dialog_button(
                    t,
                    "Copy source link",
                    Btn::Secondary,
                    self.dialog_ring(0),
                    Some(Message::CopyRepository)
                ),
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Close", Btn::Primary, self.dialog_ring(1), Some(close.clone())),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(SPACE_3);
        chrome::modal(t, chrome::dialog(t, "About Plancia", 520.0, body, close.clone()), close)
    }

    /// A page-wide strip for a problem with the settings file.
    pub(crate) fn notice(&self) -> Option<Element<'_, Message>> {
        let t = self.theme();
        let message = self.notice.clone()?;
        let dismiss = widget::text_button(t, "Dismiss", Btn::Ghost, Some(Message::DismissNotice));
        Some(container(widget::banner(t, plancia_ui::style::Banner::Warning, message, Some(dismiss))).into())
    }
}

/// A step of zoom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

/// What the shell's own controls and the keyboard report.
#[derive(Debug, Clone)]
pub enum Msg {
    /// A key was pressed. `captured` when a widget (a text field) took it.
    Key(Key, Modifiers, bool),
    /// The resize handle of the left menu.
    SidebarHandle(HandleEvent),
    /// While dragging the handle: the pointer is at this x in the window.
    SidebarDrag(f32),
    SidebarDragEnd,
    /// Collapse or expand the left menu.
    ToggleSidebar,
    /// Open the menu of a group of the collapsed left menu, or of a row
    /// of the Pinned group, or close it.
    GroupMenu(Option<Group>),
    /// The left menu is scrolled this far from its top.
    NavScrolled(f32),
    /// Open or close a group inside a group of the left menu, by its key
    /// in the settings (`sidebar::subgroup_key`).
    ToggleSubgroup(String),
    /// Show or hide the list of keyboard shortcuts.
    Shortcuts(bool),
    /// The window is this large now (for placing menus and the palette).
    WindowSize(iced::Size),
    /// Draw everything larger or smaller, or at the normal size again.
    Zoom(Zoom),
    /// A cluster's own dialogs and its place in the cluster bar.
    Cluster(ClusterMsg),
}

/// The shell's own state: keyboard focus and what belongs to it.
#[derive(Debug, Clone)]
pub struct State {
    /// Which region of the window has keyboard focus.
    pub focus: Focus,
    /// The highlighted row of the open menu.
    pub menu_row: Option<usize>,
    /// The tile of the cluster bar the keyboard is on.
    pub cluster_cursor: Option<usize>,
    /// The row of the left menu the keyboard is on.
    pub nav_cursor: Option<usize>,
    /// The left menu's edge is being dragged.
    pub dragging: bool,
    /// The group of the collapsed left menu whose menu is open.
    pub group_menu: Option<Group>,
    /// The list of keyboard shortcuts is open.
    pub shortcuts: bool,
    /// The dialog of a cluster that is open: rename, settings or remove.
    pub cluster_dialog: Option<ClusterDialog>,
    /// What the shell has to say in passing, over whatever page shows:
    /// that the settings of a cluster were saved.
    pub toasts: plancia_ui::toast::Toasts,
    /// The toast that says a cluster was hidden, and the cluster: its
    /// Undo shows it again.
    pub hide_undo: Option<(u64, plancia_core::Favourite)>,
    /// Where in the window the menu of a cluster opens, when it was
    /// asked for with the pointer outside the cluster bar. `None`: beside
    /// the cluster's tile.
    pub cluster_menu_at: Option<Point>,
    /// How far the tiles of the cluster bar are scrolled.
    pub cluster_scroll: f32,
    /// How far the left menu is scrolled.
    pub nav_scroll: f32,
    /// The button of the open dialog that has focus, left to right.
    /// `None` until a key is used: focus is then on Cancel or Close.
    pub dialog_button: Option<usize>,
    /// Which dialog `dialog_button` belongs to.
    dialog_of: Option<&'static str>,
    /// The message being handled came from the keyboard, so the focus
    /// ring stays.
    from_keyboard: bool,
    /// Which menu `menu_row` belongs to; a different menu starts fresh.
    menu_of: Option<String>,
    window_height: f32,
    window_width: f32,
    /// The window reported its size at least once.
    sized: bool,
}

impl State {
    /// The size of the window as it last reported it, in the app's own
    /// pixels; `None` before it reported one.
    pub(crate) fn window_size(&self) -> Option<iced::Size> {
        self.sized.then(|| iced::Size::new(self.window_width, self.window_height))
    }

    /// The height of the window, as last reported.
    pub(crate) fn window_height(&self) -> f32 {
        self.window_height
    }

    /// The zoom went from one level to another. The window is as large on
    /// screen as before, so it is taller or shorter in the app's own
    /// pixels, and no resize is reported for that.
    pub(crate) fn zoomed(&mut self, from: u16, to: u16) {
        self.window_height *= zoom::factor(from) / zoom::factor(to);
        self.window_width *= zoom::factor(from) / zoom::factor(to);
    }
}

impl Default for State {
    fn default() -> Self {
        Self {
            focus: Focus::new([CLUSTER_BAR]),
            menu_row: None,
            cluster_cursor: None,
            nav_cursor: None,
            dragging: false,
            group_menu: None,
            shortcuts: false,
            cluster_dialog: None,
            toasts: Default::default(),
            hide_undo: None,
            cluster_menu_at: None,
            cluster_scroll: 0.0,
            nav_scroll: 0.0,
            dialog_button: None,
            dialog_of: None,
            from_keyboard: false,
            menu_of: None,
            window_height: 800.0,
            window_width: 1200.0,
            sized: false,
        }
    }
}

impl App {
    /// The regions that can hold keyboard focus now, in reading order.
    /// The view header, the table and the side panel belong to the
    /// resource views: they draw their own ring with
    /// `app.shows_ring(keys::TABLE)` and take their keys in
    /// [`App::key_in_region`].
    fn regions(&self) -> Vec<plancia_ui::focus::Region> {
        match self.active_tab() {
            None => vec![CLUSTER_BAR],
            Some(tab) => {
                let mut regions = vec![CLUSTER_BAR, LEFT_MENU];
                if tab.section.browses() {
                    regions.extend([VIEW_HEADER, TABLE]);
                    if tab.browser.detail.is_some() {
                        regions.push(SIDE_PANEL);
                    }
                }
                // The list of port-forwards, while it has rows.
                if tab.section == Section::PortForwards && !tab.forwards.entries.is_empty() {
                    regions.push(TABLE);
                }
                // The list of the Access view, while it has lines.
                if tab.section == Section::Access && !tab.access.lines.is_empty() {
                    regions.push(TABLE);
                }
                // The tree of the traffic paths, while it has lines.
                if tab.section == Section::TrafficPaths && tab.traffic.as_ref().is_some_and(|t| t.len() > 0) {
                    regions.push(TABLE);
                }
                // The pod honeycomb, where one shows with pods in it.
                if self.pod_comb_on_screen().is_some_and(|pods| !pods.is_empty()) {
                    regions.push(POD_COMB);
                }
                // The dock, under whatever page shows, while it has tabs.
                if !tab.dock.is_empty() {
                    regions.push(DOCK);
                }
                regions
            }
        }
    }

    /// The pod honeycomb on screen: the cluster page's, or that of the
    /// node whose summary the side panel shows.
    pub(crate) fn pod_comb_on_screen(&self) -> Option<&crate::pods::PodComb> {
        let tab = self.active_tab()?;
        match &tab.overview {
            Some(overview) => Some(&overview.comb),
            None => {
                let detail = tab.browser.detail.as_ref().filter(|_| tab.section.browses())?;
                detail.pods.as_ref().filter(|_| detail.tab == crate::browser::DetailTab::Summary)
            }
        }
    }

    /// Give the dock the keyboard focus the regions share: with the ring
    /// when the keyboard asked for it, without when the pointer did.
    pub(crate) fn focus_dock(&mut self) {
        self.sync_focus();
        if self.shell.focus.in_popup() || !self.shell.focus.order().contains(&DOCK) {
            return;
        }
        if self.shell.from_keyboard {
            self.shell.focus.keyboard(DOCK);
        } else {
            self.shell.focus.pointer(DOCK);
        }
    }

    /// The context menu of a text that is open on the page in front, as
    /// the way to hand it a key: of the dock's shell or log, of the
    /// terminal of an automation's run, of what a past run wrote, of what
    /// Helm said.
    fn open_text_menu(&self) -> Option<(crate::app::TabId, ToTextMenu)> {
        use plancia_ui::output::Event as Output;
        let tab = self.active_tab()?;
        let on_page = |section| tab.section == section;
        let helm_run = || tab.helm.as_ref().and_then(|helm| helm.run.as_ref());
        let to: ToTextMenu = if tab.dock.menu.is_some() {
            |id, key| Message::Dock(id, crate::dock::Event::MenuKey(key))
        } else if on_page(Section::Automations) && tab.automations.menu.is_some() {
            |id, key| Message::Automations(id, crate::automations::Event::TermMenuKey(key))
        } else if on_page(Section::Automations) && tab.automations.output.menu.is_some() {
            |id, key| Message::Automations(id, crate::automations::Event::Output(Output::MenuKey(key)))
        } else if on_page(Section::Helm) && helm_run().is_some_and(|run| run.output.menu.is_some()) {
            |id, key| Message::Helm(id, crate::helm::Event::RunOutput(Output::MenuKey(key)))
        } else {
            return None;
        };
        Some((tab.id, to))
    }

    /// Whether the keyboard is in a shell of the dock: the dock has the
    /// focus and the tab on screen is a terminal. A key the terminal took
    /// is then for the shell in the container.
    fn in_terminal(&self) -> bool {
        self.shell.focus.is_current(DOCK) && self.active_tab().is_some_and(|tab| tab.dock.shell_on_screen())
    }

    /// Bring the focus state in line with what is on screen: the regions
    /// that exist, focus inside an open menu or dialog, and a fresh
    /// highlight for a menu that just opened.
    pub(crate) fn sync_focus(&mut self) {
        let regions = self.regions();
        if self.shell.focus.order() != regions.as_slice() {
            self.shell.focus.set_order(regions);
        }
        let menu = self
            .menu
            .map(|index| format!("bar:{index}"))
            .or_else(|| self.rail_menu.as_ref().map(|context| format!("cluster:{context}")))
            .or_else(|| self.shell.group_menu.map(|group| format!("group:{group:?}")));
        if menu != self.shell.menu_of {
            self.shell.menu_of = menu;
            self.shell.menu_row = None;
        }
        // A dialog that just opened starts with focus on Cancel or Close.
        let dialog = if self.quit_ask {
            Some("quit")
        } else if self.shell.shortcuts {
            Some("shortcuts")
        } else if self.active_tab().is_some_and(|tab| tab.browser.ask.is_some()) {
            Some("ask")
        } else if self.active_tab().is_some_and(|tab| tab.forwards.ask.is_some()) {
            Some("forwards-ask")
        } else if let Some(ask) = self.active_tab().and_then(|tab| tab.view_ask.as_ref()) {
            Some(match ask {
                crate::views::Ask::SaveAs { .. } => "view-save",
                crate::views::Ask::Rename { .. } => "view-rename",
                crate::views::Ask::Delete { .. } => "view-delete",
            })
        } else if self.active_tab().is_some_and(|tab| tab.pins.ask.is_some()) {
            Some("pin-missing")
        } else if self.active_tab().is_some_and(|tab| tab.helm.as_ref().is_some_and(|helm| helm.ask.is_some())) {
            Some("helm-ask")
        } else if self.active_tab().is_some_and(|tab| tab.argo.as_ref().is_some_and(|argo| argo.ask.is_some())) {
            Some("argo-ask")
        } else if self.active_tab().is_some_and(|tab| tab.automations.ask.is_some()) {
            Some("automations-ask")
        } else if self.active_tab().and_then(|tab| tab.create.as_ref()).is_some_and(|create| create.ask.is_some()) {
            Some("create-ask")
        } else if self.active_tab().and_then(|tab| tab.create.as_ref()).is_some_and(|create| create.discarding) {
            Some("create-discard")
        } else if let Some(dialog) = &self.shell.cluster_dialog {
            Some(match dialog {
                ClusterDialog::Edit { .. } => "cluster",
                ClusterDialog::RemoveEntry { .. } => "cluster-remove-entry",
                ClusterDialog::Unguard { .. } => "cluster-unguard",
            })
        } else {
            self.dialog.map(|dialog| match dialog {
                Dialog::Settings => "settings",
                Dialog::About => "about",
            })
        };
        if dialog != self.shell.dialog_of {
            self.shell.dialog_of = dialog;
            self.shell.dialog_button = self.dialog_buttons().map(|(_, cancel)| cancel);
        }
        match (self.popup_open(), self.shell.focus.in_popup()) {
            (true, false) => {
                self.shell.focus.enter(POPUP);
                // Opened with the pointer: no ring inside until a key is used.
                if !self.shell.from_keyboard {
                    self.shell.focus.pointer(POPUP);
                }
            }
            (false, true) => self.shell.focus.leave(),
            _ => {}
        }
    }

    /// Called for every message before it is handled: a press in the
    /// cluster bar or the left menu focuses that region, without the ring
    /// unless the keyboard did it.
    pub(crate) fn observe(&mut self, message: &Message) {
        // Going somewhere closes the menu of a collapsed group.
        if matches!(
            message,
            Message::OpenKind(..)
                | Message::SelectSection(..)
                | Message::Open(_)
                | Message::SelectTab(_)
                | Message::ShowCatalog
                | Message::Fleet(_)
                | Message::Menu(Some(_))
                | Message::RailMenu(Some(_))
                | Message::ClusterMenu(..)
                | Message::ShowDialog(_)
                | Message::Views(..)
                | Message::Pins(..)
        ) {
            self.shell.group_menu = None;
        }
        if self.shell.from_keyboard {
            return;
        }
        let region = match message {
            Message::Open(_)
            | Message::SelectTab(_)
            | Message::ShowCatalog
            | Message::Fleet(crate::fleet::Event::Show)
            | Message::RailMenu(Some(_)) => CLUSTER_BAR,
            Message::SelectSection(..) | Message::OpenKind(..) | Message::ToggleGroup(_) => LEFT_MENU,
            _ => return,
        };
        if self.shell.focus.order().contains(&region) || region == CLUSTER_BAR {
            self.shell.focus.pointer(region);
        }
    }

    pub(crate) fn shell_subscription(&self) -> Subscription<Message> {
        let mut subs = vec![iced::event::listen_with(|event, status, _window| match event {
            iced::Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                Some(Message::Shell(Msg::Key(key, modifiers, status == iced::event::Status::Captured)))
            }
            iced::Event::Window(iced::window::Event::Resized(size)) => Some(Message::Shell(Msg::WindowSize(size))),
            _ => None,
        })];
        if self.shell.dragging {
            subs.push(iced::event::listen_with(|event, _status, _window| match event {
                iced::Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                    Some(Message::Shell(Msg::SidebarDrag(position.x)))
                }
                iced::Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => {
                    Some(Message::Shell(Msg::SidebarDragEnd))
                }
                _ => None,
            }));
        }
        Subscription::batch(subs)
    }

    /// Run a message that the keyboard caused, keeping the focus ring.
    fn run_from_keyboard(&mut self, message: Message) -> Task<Message> {
        self.shell.from_keyboard = true;
        let task = self.update(message);
        self.shell.from_keyboard = false;
        task
    }

    pub(crate) fn update_shell(&mut self, message: Msg) -> Task<Message> {
        // A command of the shell's own closes the menu it was chosen from.
        let closes_menus = match &message {
            Msg::ToggleSidebar | Msg::Shortcuts(_) | Msg::GroupMenu(Some(_)) | Msg::SidebarHandle(_) | Msg::Zoom(_) => {
                true
            }
            // The list of tiles also reports a scroll while a menu is open.
            // So may the answer about a kubeconfig file, read meanwhile.
            Msg::Cluster(message) => !matches!(
                message,
                ClusterMsg::Scrolled(_) | ClusterMsg::EntryPlanned(..) | ClusterMsg::EntryRemoved(..)
            ),
            _ => false,
        };
        if closes_menus {
            self.menu = None;
            self.rail_menu = None;
        }
        self.sync_focus();
        let task = match message {
            Msg::Key(key, modifiers, captured) => self.key_pressed(key, modifiers, captured),
            Msg::SidebarHandle(HandleEvent::DragStart) => {
                self.shell.dragging = true;
                Task::none()
            }
            Msg::SidebarHandle(HandleEvent::Reset) => {
                self.shell.dragging = false;
                self.settings.sidebar_width = SIDEBAR_WIDTH as u16;
                self.settings.sidebar_collapsed = false;
                self.save_shell_settings()
            }
            Msg::SidebarDrag(x) => {
                if self.shell.dragging {
                    match nav::resized(x - CLUSTER_BAR_WIDTH - BORDER_WIDTH) {
                        Resized::Width(width) => {
                            self.settings.sidebar_width = width.round() as u16;
                            self.settings.sidebar_collapsed = false;
                        }
                        Resized::Collapsed => self.settings.sidebar_collapsed = true,
                    }
                }
                Task::none()
            }
            Msg::SidebarDragEnd => {
                if std::mem::take(&mut self.shell.dragging) {
                    self.save_shell_settings()
                } else {
                    Task::none()
                }
            }
            Msg::ToggleSidebar => {
                self.settings.sidebar_collapsed = !self.settings.sidebar_collapsed;
                self.shell.group_menu = None;
                self.save_shell_settings()
            }
            Msg::GroupMenu(section) => {
                self.shell.group_menu = section;
                Task::none()
            }
            Msg::NavScrolled(offset) => {
                self.shell.nav_scroll = offset;
                Task::none()
            }
            Msg::ToggleSubgroup(key) => {
                let open = !self.settings.is_sidebar_open(&key);
                self.settings.set_sidebar_open(&key, open);
                if !self.shell.from_keyboard && self.shell.focus.order().contains(&LEFT_MENU) {
                    self.shell.focus.pointer(LEFT_MENU);
                }
                self.save_shell_settings()
            }
            Msg::Shortcuts(open) => {
                self.shell.shortcuts = open;
                Task::none()
            }
            Msg::WindowSize(size) => {
                self.shell.window_height = size.height;
                self.shell.window_width = size.width;
                self.shell.sized = true;
                Task::none()
            }
            Msg::Zoom(step) => match self.zoom_after(step) {
                Some(level) => {
                    self.shell.zoomed(self.zoom(), level);
                    self.shell.group_menu = None;
                    self.settings.zoom = level;
                    self.save_shell_settings()
                }
                None => Task::none(),
            },
            Msg::Cluster(message) => self.update_cluster(message),
        };
        self.sync_focus();
        task
    }

    /// The width of the left menu now.
    pub fn sidebar_width(&self) -> f32 {
        if self.settings.sidebar_collapsed {
            SIDEBAR_COLLAPSED_WIDTH
        } else {
            f32::from(self.settings.sidebar_width).clamp(SIDEBAR_MIN_WIDTH, SIDEBAR_MAX_WIDTH)
        }
    }

    fn key_pressed(&mut self, key: Key, modifiers: Modifiers, captured: bool) -> Task<Message> {
        // A key the terminal of a shell took is for the shell in the
        // container, whatever it is: Ctrl+D, Ctrl+L and Ctrl+W mean
        // something there. Only the keys that leave the tab are the app's:
        // Ctrl+PageUp and Ctrl+PageDown, and Ctrl+Shift+W to close it.
        if captured && self.in_terminal() && !self.popup_open() {
            return match keys::command_of(&key, modifiers) {
                Some(command @ (Command::NextDockTab | Command::PreviousDockTab)) => self.run_command(command),
                Some(Command::CloseDockTab) if modifiers.shift() => self.run_command(Command::CloseDockTab),
                _ => Task::none(),
            };
        }
        // The palette keeps the keys while it is open: what is typed goes
        // to its field, the arrows move through its rows, and Ctrl+K
        // closes it again.
        if self.palette.is_some() {
            use plancia_ui::palette::{Event, PAGE};
            let event = match key.as_ref() {
                Key::Named(Named::ArrowDown) => Event::Move(1),
                Key::Named(Named::ArrowUp) => Event::Move(-1),
                Key::Named(Named::PageDown) => Event::Move(PAGE),
                Key::Named(Named::PageUp) => Event::Move(-PAGE),
                // The field reports Enter itself when it has the keyboard.
                Key::Named(Named::Enter) if !captured => Event::Submit,
                Key::Named(Named::Escape) => Event::Close,
                _ if keys::command_of(&key, modifiers) == Some(Command::Palette) => Event::Close,
                _ => return Task::none(),
            };
            return self.run_from_keyboard(Message::Palette(event));
        }
        // A shortcut of the app closes an open menu and then runs, as it
        // does over a pop-up of the resource view. (A dialog keeps the keys.)
        if modifiers.command() && keys::command_of(&key, modifiers).is_some() {
            self.menu = None;
            self.rail_menu = None;
            self.shell.group_menu = None;
            self.sync_focus();
        }
        // 1. An open menu takes the other keys.
        if let Some(items) = self.open_menu_items() {
            let menu_key = match key.as_ref() {
                Key::Named(Named::ArrowUp) => Some(MenuKey::Up),
                Key::Named(Named::ArrowDown) => Some(MenuKey::Down),
                Key::Named(Named::Home) => Some(MenuKey::Home),
                Key::Named(Named::End) => Some(MenuKey::End),
                Key::Named(Named::Enter) => Some(MenuKey::Enter),
                Key::Named(Named::Escape) => Some(MenuKey::Escape),
                Key::Character(c) if !modifiers.command() && !modifiers.alt() => c.chars().next().map(MenuKey::Char),
                _ => None,
            };
            // Left and Right walk the menus of the title bar.
            if let (Some(index), Key::Named(named @ (Named::ArrowLeft | Named::ArrowRight))) = (self.menu, key.as_ref())
            {
                let count = MENUS.len();
                let next = if named == Named::ArrowRight { (index + 1) % count } else { (index + count - 1) % count };
                return self.run_from_keyboard(Message::Menu(Some(next)));
            }
            let Some(menu_key) = menu_key else { return Task::none() };
            return match menu::handle_key(&mut self.shell.menu_row, &items, menu_key) {
                MenuOutcome::Moved => Task::none(),
                MenuOutcome::Run(message) => {
                    self.shell.group_menu = None;
                    self.run_from_keyboard(message)
                }
                MenuOutcome::Close => {
                    self.shell.group_menu = None;
                    // Escape already closes the bar's and the tiles' menus.
                    Task::none()
                }
            };
        }
        // The context menu of a text takes the keys the same way: of a
        // shell or a log in the dock, of the terminal of an automation's
        // run, of what a past run or Helm wrote. The terminal or the
        // text under it takes none while it is open.
        if let Some((id, to_menu)) = self.open_text_menu() {
            let menu_key = match key.as_ref() {
                Key::Named(Named::ArrowUp) => MenuKey::Up,
                Key::Named(Named::ArrowDown) => MenuKey::Down,
                Key::Named(Named::Home) => MenuKey::Home,
                Key::Named(Named::End) => MenuKey::End,
                Key::Named(Named::Enter) => MenuKey::Enter,
                Key::Named(Named::Escape) => MenuKey::Escape,
                Key::Character(c) if !modifiers.command() && !modifiers.alt() => match c.chars().next() {
                    Some(c) => MenuKey::Char(c),
                    None => return Task::none(),
                },
                _ => return Task::none(),
            };
            return self.run_from_keyboard(to_menu(id, menu_key));
        }
        // 2. A dialog keeps the keys to itself.
        if let Some(task) = self.key_in_dialog(&key, captured) {
            return task;
        }
        // The Diff tab of an Argo CD Application: F8 goes to the next
        // difference and Shift+F8 to the one before, as in the editor.
        if !captured
            && key == Key::Named(Named::F8)
            && let Some(tab) = self.active_tab().filter(|tab| tab.section == Section::ArgoCd)
            && tab.argo.as_ref().is_some_and(|argo| argo.compared().is_some())
        {
            let step = crate::argo::Event::Step(!modifiers.shift());
            return self.run_from_keyboard(Message::Argo(tab.id, step));
        }
        // A log in front of the dock, with the keyboard: Ctrl+C (also with
        // Shift, as in a terminal) copies what is selected in it, Ctrl+A
        // selects all of it. A text field that took the key keeps it.
        if !captured
            && modifiers.command()
            && self.shell.focus.is_current(DOCK)
            && let Key::Character(c) = key.as_ref()
            && let Some(tab) = self.active_tab()
            && let Some(open) = tab.dock.active_tab().filter(|_| tab.dock.shows_content())
            && let Some(logs) = open.logs()
        {
            use crate::browser::logs::Event as Log;
            let event = match c {
                "c" | "C" if logs.selection.is_some() => Some(Log::CopySelection),
                "a" | "A" if !modifiers.shift() => Some(Log::SelectAll),
                _ => None,
            };
            if let Some(event) = event {
                return self.run_from_keyboard(Message::Dock(tab.id, crate::dock::Event::Logs(open.id, event)));
            }
        }
        // The files of a container in front of the dock: Ctrl+L goes to
        // its path field from anywhere, and Escape while the dock has
        // the keyboard puts the path of the directory shown back into
        // the field. Both are the field's keys, so they also work while
        // a field has the keyboard.
        if let Some((id, dock)) = self.files_on_screen() {
            let files = |event| Message::Files(id, dock, event);
            match key.as_ref() {
                Key::Character("l" | "L") if modifiers.command() && !modifiers.shift() && !modifiers.alt() => {
                    return self.run_from_keyboard(files(crate::files::Event::EditPath));
                }
                Key::Named(Named::Escape) if self.shell.focus.is_current(DOCK) && self.files_path_is_edited() => {
                    return self.update(files(crate::files::Event::RestorePath));
                }
                _ => {}
            }
        }
        // The pop-ups and the shortcuts of the resource view.
        if let Some(task) = self.key_in_browser(&key, modifiers, captured) {
            return task;
        }
        // Tab in a text editor is indentation there, not the way to the
        // next part of the window; Escape gives the keyboard back first.
        if captured && matches!(key.as_ref(), Key::Named(Named::Tab)) && !modifiers.control() {
            return Task::none();
        }
        // 3. Shortcuts.
        if let Some(command) = keys::command_of(&key, modifiers) {
            return self.run_command(command);
        }
        // 4. The rest belongs to whatever has focus. A text field that took
        // the key keeps it.
        if captured {
            return Task::none();
        }
        match self.shell.focus.current() {
            Some(region) if region == CLUSTER_BAR => self.key_in_cluster_bar(&key),
            Some(region) if region == LEFT_MENU => self.key_in_left_menu(&key),
            Some(region) => self.key_in_region(region, &key, modifiers),
            None => Task::none(),
        }
    }

    fn run_command(&mut self, command: Command) -> Task<Message> {
        // A reserved shortcut is only kept free: its owner handles the key.
        if keys::is_reserved(command) {
            return Task::none();
        }
        match command {
            Command::OpenCluster(n) => {
                let context = self.cluster_tiles().get(usize::from(n) - 1).map(|(context, _)| context.to_string());
                match context {
                    Some(context) => self.update(Message::Open(context)),
                    None => Task::none(),
                }
            }
            Command::NextCluster => {
                let at = self.tabs.iter().position(|tab| self.active == Active::Cluster(tab.id));
                let next = match at {
                    Some(at) => self.tabs.get((at + 1) % self.tabs.len()),
                    None => self.tabs.first(),
                };
                match next.map(|tab| tab.id) {
                    Some(id) => self.update(Message::SelectTab(id)),
                    None => Task::none(),
                }
            }
            Command::CloseDockTab | Command::NextDockTab | Command::PreviousDockTab => {
                let Active::Cluster(id) = self.active else { return Task::none() };
                let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) else { return Task::none() };
                // Create resource asks before a typed text goes.
                if command == Command::CloseDockTab
                    && tab.dock.active.is_some_and(|open| tab.dock.create_tab() == Some(open))
                {
                    return self.update_create(id, crate::create::Event::Close);
                }
                let effect = match command {
                    Command::CloseDockTab => tab.dock.close_active(),
                    other => tab.dock.step(other == Command::NextDockTab),
                };
                // The keyboard stays in the dock while it has a tab.
                self.shell.from_keyboard = true;
                self.focus_dock();
                self.shell.from_keyboard = false;
                self.run_dock(id, effect)
            }
            Command::Fleet => self.update(Message::Fleet(crate::fleet::Event::Show)),
            Command::ToggleSidebar => self.update_shell(Msg::ToggleSidebar),
            Command::ZoomIn => self.update_shell(Msg::Zoom(Zoom::In)),
            Command::ZoomOut => self.update_shell(Msg::Zoom(Zoom::Out)),
            Command::ZoomReset => self.update_shell(Msg::Zoom(Zoom::Reset)),
            Command::Palette => self.toggle_palette(),
            Command::CreateResource => self.update(Message::OpenCreate),
            Command::ShortcutsHelp => {
                self.shell.shortcuts = true;
                Task::none()
            }
            Command::NextRegion | Command::PreviousRegion => {
                let region =
                    if command == Command::NextRegion { self.shell.focus.forward() } else { self.shell.focus.back() };
                // Entering a region puts the keyboard on its current item.
                if region == Some(CLUSTER_BAR) {
                    let tiles = self.cluster_tiles();
                    let active = self.active_tab().and_then(|tab| tiles.iter().position(|(c, _)| *c == tab.context));
                    self.shell.cluster_cursor = active.or((!tiles.is_empty()).then_some(0));
                } else if region == Some(LEFT_MENU) && self.shell.nav_cursor.is_none() {
                    self.shell.nav_cursor =
                        self.active_tab().and_then(|tab| nav::selected_row(&self.sidebar_nodes(tab)));
                } else if region == Some(POD_COMB)
                    && let Some(id) = self.active_tab().map(|tab| tab.id)
                    && self.pod_comb_on_screen().is_some_and(|pods| pods.state.current.is_none())
                {
                    // The keyboard starts on the first cell.
                    return self.update(Message::Comb(id, plancia_ui::honeycomb::Event::Move(0)));
                }
                Task::none()
            }
            // Settings and Quit are handled where they always were; the
            // reserved ones belong to their owners.
            Command::Settings
            | Command::Quit
            | Command::NamespaceChecklist
            | Command::ViewsMenu
            | Command::FocusFilter
            | Command::FoldYaml
            | Command::UnfoldYaml
            | Command::EditorHints
            | Command::EditorUndo
            | Command::EditorProblem
            | Command::EditorReplace
            | Command::EditorSave => Task::none(),
        }
    }

    /// The buttons of the open dialog's bottom row, left to right, as what
    /// each does, and the position of the one that cancels or closes:
    /// focus starts there.
    fn dialog_buttons(&self) -> Option<(Vec<Message>, usize)> {
        // Quitting while Helm runs: Cancel, then Quit.
        if self.quit_ask {
            return Some((vec![Message::QuitAnswered(false), Message::QuitAnswered(true)], 0));
        }
        if self.shell.shortcuts {
            return Some((vec![Message::Shell(Msg::Shortcuts(false))], 0));
        }
        // A question of the resource view: Cancel, then the action.
        if let Some(tab) = self.active_tab().filter(|tab| tab.browser.ask.is_some()) {
            use crate::browser::{Action, AskEvent};
            let answer = |event| Message::Browse(tab.id, Action::Ask(event));
            return Some((vec![answer(AskEvent::Cancel), answer(AskEvent::Confirm)], 0));
        }
        // A dialog of the port-forwards: Cancel, then the action.
        if let Some(tab) = self.active_tab().filter(|tab| tab.forwards.ask.is_some()) {
            let answer = |event| Message::Forwards(tab.id, event);
            return Some((vec![answer(crate::forwards::Event::Cancel), answer(crate::forwards::Event::Confirm)], 0));
        }
        // A dialog of the saved views: Cancel, then the action.
        if let Some(tab) = self.active_tab().filter(|tab| tab.view_ask.is_some()) {
            let answer = |event| Message::Views(tab.id, event);
            return Some((vec![answer(crate::views::Event::Cancel), answer(crate::views::Event::Confirm)], 0));
        }
        // A pin whose object is gone: keep it, or take it off.
        if let Some(tab) = self.active_tab()
            && let Some(pin) = &tab.pins.ask
        {
            let answer = |event| Message::Pins(tab.id, event);
            let unpin = crate::pins::Event::Set(vec![pin.clone()], false);
            return Some((vec![answer(crate::pins::Event::Keep), answer(unpin)], 0));
        }
        // A question of the Helm section: Cancel, then the action.
        if let Some(tab) = self.active_tab().filter(|tab| tab.helm.as_ref().is_some_and(|helm| helm.ask.is_some())) {
            let answer = |event| Message::Helm(tab.id, event);
            return Some((vec![answer(crate::helm::Event::Cancel), answer(crate::helm::Event::Confirm)], 0));
        }
        // A question of the Argo CD section: Cancel, then the action.
        if let Some(tab) = self.active_tab().filter(|tab| tab.argo.as_ref().is_some_and(|argo| argo.ask.is_some())) {
            let answer = |event| Message::Argo(tab.id, event);
            return Some((vec![answer(crate::argo::Event::Cancel), answer(crate::argo::Event::Confirm)], 0));
        }
        // A question of Create resource: Cancel, then the action.
        if let Some(tab) = self.active_tab()
            && let Some(create) = tab.create.as_ref().filter(|create| create.ask.is_some() || create.discarding)
        {
            use crate::create::Event;
            let answer = |event| Message::Create(tab.id, event);
            let action = if create.ask.is_some() { Event::Confirm } else { Event::Discard };
            return Some((vec![answer(Event::Cancel), answer(action)], 0));
        }
        // A question of the Automations section: Cancel, then the action
        // where there is one.
        if let Some(tab) = self.active_tab()
            && let Some(ask) = &tab.automations.ask
        {
            use crate::automations::{Ask, Event};
            let answer = |event| Message::Automations(tab.id, event);
            return Some(match ask {
                Ask::CopyTo { .. } => (vec![answer(Event::Cancel)], 0),
                _ => (vec![answer(Event::Cancel), answer(Event::Confirm)], 0),
            });
        }
        if let Some(dialog) = &self.shell.cluster_dialog {
            let confirm = match dialog {
                ClusterDialog::Edit { .. } => ClusterMsg::Save,
                ClusterDialog::RemoveEntry { .. } => ClusterMsg::RemoveEntry,
                ClusterDialog::Unguard { .. } => ClusterMsg::Unguard,
            };
            let button = |message| Message::Shell(Msg::Cluster(message));
            return Some((vec![button(ClusterMsg::Close), button(confirm)], 0));
        }
        match self.dialog? {
            Dialog::Settings => Some((vec![Message::ShowDialog(None)], 0)),
            Dialog::About => Some((vec![Message::CopyRepository, Message::ShowDialog(None)], 1)),
        }
    }

    /// Whether the dialog button at `position` wears the focus ring: it
    /// has focus and the dialog is being used with the keyboard.
    /// "Quit while Helm is running?", over everything else.
    fn quit_dialog(&self) -> Option<Element<'_, Message>> {
        if !self.quit_ask {
            return None;
        }
        let running = self.helm_running();
        let what = match running.as_slice() {
            [] => "Helm has just ended.".to_string(),
            [one] => format!("{one} is still going."),
            several => format!("{} are still going.", several.join(", ")),
        };
        let sentence =
            format!("{what} Quitting ends Helm halfway, which can leave the release pending and block later upgrades.");
        // Quitting is the answer that cannot be taken back: it is the
        // danger button (without the bin: nothing is deleted), and Cancel has the focus from the start, shown
        // however the question was opened.
        let focused = match self.shell.dialog_button {
            Some(plancia_ui::confirm::ACTION) => plancia_ui::confirm::ACTION,
            _ => plancia_ui::confirm::CANCEL,
        };
        Some(plancia_ui::confirm::grave_question(
            self.theme(),
            "Quit while Helm is running?",
            sentence,
            "Quit",
            Some(focused),
            Message::QuitAnswered(false),
            Message::QuitAnswered(true),
        ))
    }

    pub fn dialog_ring(&self, position: usize) -> bool {
        // A question that wants the cluster's name starts in its name
        // field, which draws its own focus: no button wears the ring.
        let naming = self.active_tab().is_some_and(|tab| tab.name_wanted().is_some())
            || self.unguard_name().is_some()
            || self.remove_entry_name().is_some();
        !naming && self.shell.focus.shows_ring(POPUP) && self.shell.dialog_button == Some(position)
    }

    /// Keys while a dialog is open. Tab cannot walk a dialog's controls, so
    /// Left and Right move between the buttons of its bottom row, Enter
    /// runs the focused one (focus starts on Cancel or Close) and Escape
    /// cancels. `None` when no dialog is open.
    ///
    /// This is also where a dialog of the resource views plugs in: before
    /// the shell's own dialogs, return `Some(task)` for it, using
    /// `plancia_ui::chrome::dialog_key` for the same behaviour. A key a text
    /// field took (`captured`) is left to the field.
    fn key_in_dialog(&mut self, key: &Key, captured: bool) -> Option<Task<Message>> {
        let (buttons, cancel) = self.dialog_buttons()?;
        let dialog_key = match key.as_ref() {
            Key::Named(Named::Escape) => chrome::DialogKey::Escape,
            _ if captured => return Some(Task::none()),
            Key::Named(Named::ArrowLeft) => chrome::DialogKey::Left,
            Key::Named(Named::ArrowRight) => chrome::DialogKey::Right,
            Key::Named(Named::Enter) => chrome::DialogKey::Enter,
            _ => return Some(Task::none()),
        };
        let mut focused = self.shell.dialog_button.unwrap_or(cancel);
        let outcome = chrome::dialog_key(&mut focused, buttons.len(), dialog_key);
        self.shell.dialog_button = Some(focused);
        Some(match outcome {
            chrome::DialogOutcome::Moved => {
                self.shell.focus.used_keyboard();
                Task::none()
            }
            chrome::DialogOutcome::Activate(position) => self.run_from_keyboard(buttons[position].clone()),
            chrome::DialogOutcome::Cancel => {
                // A question of Create resource is left by its Cancel.
                let asking = |tab: &&crate::app::ClusterTab| {
                    tab.create.as_ref().is_some_and(|create| create.ask.is_some() || create.discarding)
                };
                if let Some(id) = self.active_tab().filter(asking).map(|tab| tab.id) {
                    return Some(self.update_create(id, crate::create::Event::Cancel));
                }
                // Escape already closes the Settings and About dialogs.
                self.shell.shortcuts = false;
                // As its Cancel button: the question of the settings
                // dialog goes back to that dialog.
                let _ = self.update_cluster(ClusterMsg::Close);
                if let Active::Cluster(id) = self.active
                    && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
                {
                    tab.browser.ask = None;
                    tab.forwards.ask = None;
                    tab.view_ask = None;
                    tab.pins.ask = None;
                    if let Some(helm) = &mut tab.helm {
                        helm.ask = None;
                    }
                    if let Some(argo) = &mut tab.argo {
                        argo.ask = None;
                    }
                    tab.automations.ask = None;
                }
                Task::none()
            }
        })
    }

    /// Up and Down move between tiles; Enter opens the tile's cluster.
    fn key_in_cluster_bar(&mut self, key: &Key) -> Task<Message> {
        let tiles: Vec<String> = self.cluster_tiles().into_iter().map(|(context, _)| context.to_string()).collect();
        if tiles.is_empty() {
            return Task::none();
        }
        let last = tiles.len() - 1;
        let at = self.shell.cluster_cursor.map(|at| at.min(last));
        match key.as_ref() {
            Key::Named(Named::ArrowDown) => self.shell.cluster_cursor = Some(at.map_or(0, |at| (at + 1).min(last))),
            Key::Named(Named::ArrowUp) => self.shell.cluster_cursor = Some(at.map_or(0, |at| at.saturating_sub(1))),
            Key::Named(Named::Enter) => {
                if let Some(at) = at {
                    self.shell.focus.used_keyboard();
                    return self.run_from_keyboard(Message::Open(tiles[at].clone()));
                }
            }
            // The menu key opens the menu of the tile.
            Key::Named(Named::ContextMenu) => {
                if let Some(at) = at {
                    self.shell.focus.used_keyboard();
                    return self.run_from_keyboard(Message::RailMenu(Some(tiles[at].clone())));
                }
            }
            _ => return Task::none(),
        }
        self.shell.focus.used_keyboard();
        self.show_cluster_cursor()
    }

    /// Scroll the tiles of the cluster bar so the one the keyboard is on
    /// is in view.
    fn show_cluster_cursor(&self) -> Task<Message> {
        let tiles = self.cluster_tiles();
        let Some(at) = self.shell.cluster_cursor.filter(|at| *at < tiles.len()) else { return Task::none() };
        let favourites = tiles.iter().filter(|(_, favourite)| *favourite).count();
        let viewport = self.shell.window_height
            - TITLE_BAR
            - BORDER_WIDTH
            - chrome::cluster_list_top()
            - chrome::cluster_bar_footer(2);
        match chrome::cluster_scroll_to(at, favourites, tiles.len(), viewport, self.shell.cluster_scroll) {
            Some(y) => iced::widget::operation::scroll_to(
                chrome::CLUSTER_LIST_ID,
                iced::widget::scrollable::AbsoluteOffset { x: 0.0, y },
            ),
            None => Task::none(),
        }
    }

    /// The arrow keys move through the rows of the left menu, open and
    /// close its groups; Enter opens the view.
    fn key_in_left_menu(&mut self, key: &Key) -> Task<Message> {
        let nav_key = match key.as_ref() {
            Key::Named(Named::ArrowUp) => NavKey::Up,
            Key::Named(Named::ArrowDown) => NavKey::Down,
            Key::Named(Named::ArrowLeft) => NavKey::Left,
            Key::Named(Named::ArrowRight) => NavKey::Right,
            Key::Named(Named::Enter) => NavKey::Enter,
            // The menu key opens the menu of a pinned object's row.
            Key::Named(Named::ContextMenu) => {
                let pin = self.active_tab().and_then(|tab| self.pin_at_row(tab, self.shell.nav_cursor?));
                return match pin {
                    Some(at) => {
                        self.shell.focus.used_keyboard();
                        self.run_from_keyboard(Message::Shell(Msg::GroupMenu(Some(Group::Pin(at)))))
                    }
                    None => Task::none(),
                };
            }
            _ => return Task::none(),
        };
        let Some(tab) = self.active_tab() else { return Task::none() };
        let nodes = self.sidebar_nodes(tab);
        let mut cursor = self.shell.nav_cursor;
        let message = nav::handle_key(&mut cursor, &nodes, nav_key);
        drop(nodes);
        self.shell.nav_cursor = cursor;
        self.shell.focus.used_keyboard();
        match message {
            Some(message) => self.run_from_keyboard(message),
            None => Task::none(),
        }
    }

    /// Keys for a region that is not the shell's: the view header, the
    /// table and the side panel. This is where the resource views plug in
    /// their key handling: add an arm per region that returns the task of
    /// the message the key stands for. A key reaches here only when no
    /// menu or dialog is open, it is not a shortcut of the registry, and
    /// no text field took it; plain letters and the slash arrive untouched.
    fn key_in_region(&mut self, region: plancia_ui::focus::Region, key: &Key, modifiers: Modifiers) -> Task<Message> {
        match region {
            _ if region == TABLE && self.active_tab().is_some_and(|tab| tab.section == Section::PortForwards) => {
                self.key_in_forwards(key)
            }
            _ if region == TABLE && self.active_tab().is_some_and(|tab| tab.section == Section::Access) => {
                self.key_in_access(key)
            }
            _ if region == TABLE && self.active_tab().is_some_and(|tab| tab.section == Section::TrafficPaths) => {
                self.key_in_traffic(key)
            }
            _ if region == TABLE || region == SIDE_PANEL => self.key_in_browser_region(region, key, modifiers),
            _ if region == DOCK => self.key_in_dock(key, modifiers),
            _ => Task::none(),
        }
    }

    /// Keys while the dock has focus and nothing in it took the key: Left
    /// and Right move between the tabs, Enter gives the keyboard to what
    /// the tab holds (the shell, or the search field of a log), Delete
    /// closes the tab, Up and Down move the top edge.
    ///
    /// With the files of a container in front the list has the keys a
    /// table has: Up and Down, Page Up and Down, Home and End move the
    /// current row, Enter opens it, Backspace or Alt+Up goes up one
    /// directory (out of a file that is looked at, back to the list).
    fn key_in_dock(&mut self, key: &Key, modifiers: Modifiers) -> Task<Message> {
        use crate::dock::Event;
        if let Some((id, dock)) = self.files_on_screen() {
            use crate::files::{Event as File, ListKey};
            let looking = self.tab(id).and_then(|tab| tab.dock.tab(dock)).and_then(|open| open.files());
            let looking = looking.is_some_and(|files| files.preview.is_some());
            let event = match key.as_ref() {
                Key::Named(Named::Backspace) if looking => Some(File::ClosePreview),
                Key::Named(Named::ArrowUp) if modifiers.alt() && looking => Some(File::ClosePreview),
                Key::Named(Named::Backspace) => Some(File::Up),
                Key::Named(Named::ArrowUp) if modifiers.alt() => Some(File::Up),
                Key::Named(Named::ArrowUp) => Some(File::Key(ListKey::Up)),
                Key::Named(Named::ArrowDown) => Some(File::Key(ListKey::Down)),
                Key::Named(Named::PageUp) => Some(File::Key(ListKey::PageUp)),
                Key::Named(Named::PageDown) => Some(File::Key(ListKey::PageDown)),
                Key::Named(Named::Home) => Some(File::Key(ListKey::Home)),
                Key::Named(Named::End) => Some(File::Key(ListKey::End)),
                Key::Named(Named::Enter) => Some(File::Key(ListKey::Enter)),
                _ => None,
            };
            if let Some(event) = event {
                // The row the keyboard is on shows its ring from now on.
                self.shell.focus.used_keyboard();
                return self.run_from_keyboard(Message::Files(id, dock, event));
            }
        }
        let Some(tab) = self.active_tab() else { return Task::none() };
        let (id, active) = (tab.id, tab.dock.active);
        let event = match key.as_ref() {
            // The menu key opens the menu of the shell or the log on
            // screen, at its corner.
            Key::Named(Named::ContextMenu) => match active.filter(|_| {
                tab.dock.shell_on_screen()
                    || (tab.dock.shows_content() && tab.dock.active_tab().is_some_and(|open| open.logs().is_some()))
            }) {
                Some(open) => Event::Menu(open, iced::Point::new(SPACE_4, SPACE_4), true),
                None => return Task::none(),
            },
            Key::Named(Named::ArrowRight) => return self.run_command(Command::NextDockTab),
            Key::Named(Named::ArrowLeft) => return self.run_command(Command::PreviousDockTab),
            Key::Named(Named::Delete) => return self.run_command(Command::CloseDockTab),
            Key::Named(Named::ArrowUp) => Event::Edge(plancia_ui::dock::Event::Step(DOCK_KEY_STEP)),
            Key::Named(Named::ArrowDown) => Event::Edge(plancia_ui::dock::Event::Step(-DOCK_KEY_STEP)),
            Key::Named(Named::Enter) => {
                let task = match tab.dock.active_tab().filter(|_| tab.dock.shows_content()) {
                    Some(open) if open.is_create() => match &tab.create {
                        Some(create) => iced::widget::operation::focus(create.editor.ids().text),
                        None => Task::none(),
                    },
                    Some(open) if open.is_shell() => match open.terminal() {
                        Some(terminal) => iced_term::TerminalView::focus(terminal.term.widget_id().clone()),
                        None => Task::none(),
                    },
                    Some(_) => iced::widget::operation::focus(crate::dock_view::LOG_SEARCH_ID),
                    // A collapsed dock opens.
                    None => match active {
                        Some(active) => self.run_from_keyboard(Message::Dock(id, Event::Select(active))),
                        None => Task::none(),
                    },
                };
                self.shell.focus.used_keyboard();
                return task;
            }
            _ => return Task::none(),
        };
        self.shell.focus.used_keyboard();
        self.run_from_keyboard(Message::Dock(id, event))
    }

    /// Write the settings after the left menu changed.
    pub(crate) fn save_shell_settings(&mut self) -> Task<Message> {
        self.settings.theme = self.appearance;
        let Some(path) = self.settings_path() else { return Task::none() };
        let settings = self.settings.clone();
        Task::perform(
            async move {
                match tokio::task::spawn_blocking(move || settings.save(&path)).await {
                    Ok(result) => result.map_err(|err| err.to_string()),
                    Err(err) => Err(err.to_string()),
                }
            },
            Message::SettingsSaved,
        )
    }
}
