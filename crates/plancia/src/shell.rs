//! The chrome of the window: the title bar with its menus, the cluster
//! rail, and the dialogs. Assembled from `plancia_ui::chrome`; this file
//! only decides what goes in them.

use iced::widget::{Space, column, container, row, text};
use iced::{Alignment, Element, Length};
use plancia_core::{TitleBar, display_path};
use plancia_ui::chrome::{self, MenuItem, RailItem, WindowControls};
use plancia_ui::space::*;
use plancia_ui::style::Btn;
use plancia_ui::typography::*;
use plancia_ui::widget::{self, Field};
use plancia_ui::{ColorToken as T, Icon, detail, font, input};

use crate::app::{Active, App, Appearance, Dialog, Message, REPOSITORY, WindowCmd};
use crate::icons::{action, named};
use crate::view::connection_status;

/// The titles of the menus in the title bar.
pub const MENUS: [&str; 3] = ["File", "View", "Help"];

/// The widget id of the star of a context in the catalog, for tests.
pub fn star_id(context: &str) -> String {
    format!("star:{context}")
}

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
                    MenuItem::action("Settings", Message::ShowDialog(Some(Dialog::Settings)))
                        .with_icon(named(action::SETTINGS)),
                    MenuItem::Separator,
                    MenuItem::action("Quit", Message::Quit).with_icon(named(action::QUIT)),
                ]
            }
            1 => vec![
                MenuItem::checked("Clusters", self.active == Active::Catalog, Message::ShowCatalog)
                    .with_icon(named(action::CATALOG)),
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
            _ => vec![
                MenuItem::action("About Plancia", Message::ShowDialog(Some(Dialog::About)))
                    .with_icon(named(action::ABOUT)),
            ],
        }
    }

    pub(crate) fn title_bar(&self) -> Element<'_, Message> {
        let t = self.theme();
        let (glyph, tip) = match self.appearance {
            Appearance::System => (Icon::Monitor, "Theme: follows the system"),
            Appearance::Light => (Icon::Sun, "Theme: light"),
            Appearance::Dark => (Icon::Moon, "Theme: dark"),
        };
        let appearance = widget::icon_button(t, glyph, tip, Some(Message::CycleAppearance));
        let controls = self.custom_title_bar.then(|| WindowControls {
            maximized: self.maximized,
            on_drag: Message::Window(WindowCmd::Drag),
            on_toggle_maximize: Message::Window(WindowCmd::ToggleMaximize),
            on_minimize: Message::Window(WindowCmd::Minimize),
            on_close: Message::Window(WindowCmd::Close),
        });
        // Under the desktop's own title bar the name is already shown above.
        let title = if self.custom_title_bar { self.title() } else { String::new() };
        chrome::title_bar(
            t,
            &MENUS,
            self.menu,
            |index| Message::Menu(Some(index)),
            Message::MenuHover,
            title,
            Some(appearance),
            controls,
        )
    }

    pub(crate) fn rail(&self) -> Element<'_, Message> {
        let t = self.theme();
        let items = self.rail_contexts().into_iter().map(|context| {
            let tab = self.tabs.iter().find(|tab| tab.context == context);
            RailItem {
                name: context.to_string(),
                status: tab.map(|tab| connection_status(&tab.state).0),
                active: tab.is_some_and(|tab| self.active == Active::Cluster(tab.id)),
                on_press: match tab {
                    Some(tab) => Message::SelectTab(tab.id),
                    None => Message::Open(context.to_string()),
                },
                on_menu: Some(Message::RailMenu(Some(context.to_string()))),
            }
        });
        chrome::rail(t, "Clusters", self.active == Active::Catalog, Message::ShowCatalog, items)
    }

    /// The layers above the page: an open menu, the rail's pop-up menu, a
    /// dialog, and the window's resize edges.
    pub(crate) fn overlays(&self) -> Vec<Element<'_, Message>> {
        let t = self.theme();
        let mut layers = Vec::new();
        if let Some(index) = self.menu {
            layers.push(chrome::menu_dropdown(
                t,
                chrome::menu_x(&MENUS, index),
                self.menu_items(index),
                Message::Menu(None),
            ));
        }
        if let Some(context) = &self.rail_menu
            && let Some(position) = self.rail_contexts().iter().position(|c| c == context)
        {
            let open =
                match self.tabs.iter().find(|tab| &tab.context == context) {
                    Some(tab) => MenuItem::action("Close cluster", Message::CloseTab(tab.id))
                        .with_icon(named(action::DISCONNECT)),
                    None => MenuItem::action("Open cluster", Message::Open(context.clone()))
                        .with_icon(named(action::CONNECT)),
                };
            let favourite = if self.is_favourite(context) { "Remove from favourites" } else { "Add to favourites" };
            let items = vec![
                MenuItem::disabled(context.clone()),
                MenuItem::Separator,
                open,
                MenuItem::action(favourite, Message::ToggleFavourite(context.clone()))
                    .with_icon(named(action::FAVOURITE)),
            ];
            let y = TITLE_BAR_HEIGHT + BORDER_WIDTH + chrome::rail_menu_y(position);
            layers.push(chrome::popup_menu(t, RAIL_WIDTH, y, items, Message::RailMenu(None)));
        }
        match self.dialog {
            Some(Dialog::Settings) => layers.push(self.settings_dialog()),
            Some(Dialog::About) => layers.push(self.about_dialog()),
            None => {}
        }
        if self.custom_title_bar && !self.maximized {
            layers.push(chrome::resize_edges(|direction| Message::Window(WindowCmd::Resize(direction))));
        }
        layers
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

        let title_bar = match self.settings.title_bar {
            TitleBar::Auto | TitleBar::Custom => "Drawn by Plancia",
            TitleBar::System => "Drawn by the desktop",
        };
        let about_file = Field::new(
            "Settings file",
            self.settings_path().map(|p| display_path(&p)).unwrap_or_else(|| "not saved".to_string()),
        );
        let body = column![
            detail::section(t, "Theme", theme),
            detail::section(t, "Kubeconfig files", column![widget::muted(t, explain), files, add].spacing(SPACE_3)),
            detail::section(t, "Files", widget::key_value(t, [about_file, Field::new("Title bar", title_bar)])),
            row![Space::new().width(Length::Fill), widget::text_button(t, "Done", Btn::Primary, Some(close.clone()))],
        ]
        .spacing(SPACE_4);
        chrome::modal(t, chrome::dialog(t, "Settings", 620.0, body, close.clone()), close)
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
                widget::text_button(t, "Copy source link", Btn::Secondary, Some(Message::CopyRepository)),
                Space::new().width(Length::Fill),
                widget::text_button(t, "Close", Btn::Primary, Some(close.clone())),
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
