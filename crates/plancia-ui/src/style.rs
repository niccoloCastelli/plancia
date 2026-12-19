//! iced styles built from theme tokens. Widgets and screens never use a
//! literal colour; they go through these helpers.

use iced::overlay::menu;
use iced::widget::{button, container, pick_list, scrollable, svg, text_editor, text_input};
use iced::{Background, Border, Color, Shadow, Vector, border};

use crate::space::{RADIUS_FULL, RADIUS_LG, RADIUS_MD, RADIUS_SM};
use crate::status::Status;
use crate::theme::{ColorToken as T, Theme};

fn with_alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

/// Window background.
pub fn app_bg(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::Bg).into()),
        text_color: Some(theme.color(T::Text)),
        ..Default::default()
    }
}

/// Flat chrome (tab strip, sidebar): `bg-subtle`, no shadow.
pub fn chrome(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::BgSubtle).into()),
        text_color: Some(theme.color(T::TextSecondary)),
        ..Default::default()
    }
}

/// 1 px divider.
pub fn divider(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style { background: Some(theme.color(T::Border).into()), ..Default::default() }
}

/// A bordered panel on the page.
pub fn card(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::Surface).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_LG.into() },
        ..Default::default()
    }
}

/// Floating surfaces: tooltips, menus, dialogs.
pub fn popover(theme: &Theme, radius: f32) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::SurfaceRaised).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: radius.into() },
        shadow: Shadow { color: theme.shadow, offset: Vector::new(0.0, 4.0), blur_radius: 16.0 },
        snap: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Banner {
    Info,
    Warning,
    Error,
}

pub fn banner(theme: &Theme, kind: Banner) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| {
        let (bg, fg, line) = match kind {
            Banner::Info => (theme.color(T::BgSubtle), theme.color(T::Text), theme.color(T::Border)),
            Banner::Warning => (theme.color(T::WarningBg), theme.color(T::WarningText), theme.color(T::Border)),
            Banner::Error => (
                with_alpha(theme.color(T::Danger), 0.10),
                theme.color(T::Text),
                with_alpha(theme.color(T::Danger), 0.45),
            ),
        };
        container::Style {
            background: Some(bg.into()),
            text_color: Some(fg),
            border: Border { color: line, width: 1.0, radius: RADIUS_MD.into() },
            ..Default::default()
        }
    }
}

/// The pill behind a status badge: a faint tint of the status colour.
pub fn status_pill(theme: &Theme, status: Status) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| {
        let tint = theme.color(status.token());
        container::Style {
            background: Some(with_alpha(tint, 0.14).into()),
            text_color: Some(theme.color(T::Text)),
            border: border::rounded(RADIUS_FULL),
            ..Default::default()
        }
    }
}

/// The dot of a status badge.
pub fn status_dot(theme: &Theme, status: Status) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(status.token()).into()),
        border: border::rounded(RADIUS_FULL),
        ..Default::default()
    }
}

/// A small neutral chip, e.g. "current".
pub fn chip(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::AccentSoft).into()),
        text_color: Some(theme.color(T::AccentText)),
        border: border::rounded(RADIUS_SM),
        ..Default::default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Primary,
    Secondary,
    /// No background until hovered.
    Ghost,
    Danger,
}

pub fn btn(theme: &Theme, kind: Btn) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, fg, line) = match kind {
            Btn::Primary => (Some(theme.color(T::Accent)), theme.color(T::OnAccent), Color::TRANSPARENT),
            Btn::Secondary => (
                Some(theme.color(if hovered { T::SurfaceRaised } else { T::Surface })),
                theme.color(T::Text),
                theme.color(if hovered { T::BorderStrong } else { T::Border }),
            ),
            Btn::Danger => (Some(theme.color(T::Danger)), theme.color(T::OnAccent), Color::TRANSPARENT),
            Btn::Ghost => (
                hovered.then(|| theme.color(T::SurfaceRaised)),
                theme.color(if hovered { T::Text } else { T::TextSecondary }),
                Color::TRANSPARENT,
            ),
        };
        let mut style = button::Style {
            background: bg.map(Background::Color),
            text_color: fg,
            border: Border { color: line, width: 1.0, radius: RADIUS_MD.into() },
            shadow: Shadow::default(),
            snap: true,
        };
        if status == button::Status::Disabled {
            style.text_color = with_alpha(style.text_color, 0.4);
            style.background = style.background.map(|b| b.scale_alpha(0.4));
        }
        style
    }
}

/// A tab in the tab strip. The active tab takes the page background; the
/// caller draws the accent line under it.
pub fn tab(theme: &Theme, active: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            theme.color(T::Bg)
        } else if hovered {
            theme.color(T::SurfaceRaised)
        } else {
            theme.color(T::BgSubtle)
        };
        button::Style {
            background: Some(bg.into()),
            text_color: theme.color(if active { T::Text } else { T::TextSecondary }),
            border: border::rounded(0),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The 2 px line under the active tab.
pub fn accent_line(theme: &Theme, on: bool) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(if on { theme.color(T::Accent) } else { Color::TRANSPARENT }.into()),
        ..Default::default()
    }
}

/// A row in a navigation list.
pub fn nav_item(theme: &Theme, selected: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if selected {
            Some(theme.color(T::AccentSoft))
        } else if hovered {
            Some(theme.color(T::SurfaceRaised))
        } else {
            None
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: theme.color(if selected || hovered { T::Text } else { T::TextSecondary }),
            border: border::rounded(RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A clickable table row: transparent until hovered.
pub fn row_button(theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then(|| theme.color(T::SurfaceRaised).into()),
            text_color: theme.color(T::Text),
            border: border::rounded(RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// An icon in one token colour.
pub fn icon(theme: &Theme, token: T) -> impl Fn(&iced::Theme, svg::Status) -> svg::Style + '_ {
    move |_, _| svg::Style { color: Some(theme.color(token)) }
}

/// Thin scrollbars in theme colours.
pub fn scroll(theme: &Theme) -> impl Fn(&iced::Theme, scrollable::Status) -> scrollable::Style + '_ {
    move |base, status| {
        let mut style = scrollable::default(base, status);
        let active = matches!(status, scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. });
        let scroller = theme.color(if active { T::TextMuted } else { T::BorderStrong });
        for rail in [&mut style.vertical_rail, &mut style.horizontal_rail] {
            rail.background = None;
            rail.border = border::rounded(RADIUS_FULL);
            rail.scroller.background = scroller.into();
            rail.scroller.border = border::rounded(RADIUS_FULL);
        }
        style
    }
}

/// The background of a whole tab (label and close button).
pub fn tab_surface(theme: &Theme, active: bool) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(if active { T::Bg } else { T::BgSubtle }).into()),
        ..Default::default()
    }
}

/// The fill of a table row: the selected row is tinted, and selection
/// wins over hover; other rows are filled only while hovered. The hairline
/// under each row is a [`divider`].
pub fn table_row(theme: &Theme, selected: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if selected {
            Some(theme.color(T::AccentSoft))
        } else if hovered {
            Some(theme.color(T::RowHover))
        } else {
            None
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: theme.color(T::Text),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A column header: muted text that brightens when hovered.
pub fn table_header(theme: &Theme, sorted: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: None,
            text_color: theme.color(if hovered || sorted { T::Text } else { T::TextMuted }),
            border: border::rounded(0),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A neutral chip for a label or annotation.
pub fn tag(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::BgSubtle).into()),
        text_color: Some(theme.color(T::TextSecondary)),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_SM.into() },
        ..Default::default()
    }
}

/// A panel beside the page, e.g. the detail of a selected row.
pub fn side_panel(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::Surface).into()),
        text_color: Some(theme.color(T::Text)),
        ..Default::default()
    }
}

/// One option of a segmented control.
pub fn segment(theme: &Theme, active: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if active {
            Some(theme.color(T::AccentSoft))
        } else if hovered {
            Some(theme.color(T::SurfaceRaised))
        } else {
            None
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: theme.color(if active || hovered { T::Text } else { T::TextSecondary }),
            border: border::rounded(RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A single-line text field.
pub fn text_field(theme: &Theme) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style + '_ {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        let hovered = matches!(status, text_input::Status::Hovered);
        text_input::Style {
            background: theme.color(T::Surface).into(),
            border: Border {
                color: theme.color(if focused {
                    T::Accent
                } else if hovered {
                    T::BorderStrong
                } else {
                    T::Border
                }),
                width: 1.0,
                radius: RADIUS_MD.into(),
            },
            icon: theme.color(T::TextMuted),
            placeholder: theme.color(T::TextMuted),
            value: theme.color(T::Text),
            selection: theme.color(T::Selection),
        }
    }
}

/// A drop-down for choosing one of a few options.
pub fn select(theme: &Theme) -> impl Fn(&iced::Theme, pick_list::Status) -> pick_list::Style + '_ {
    move |_, status| {
        let active = !matches!(status, pick_list::Status::Active);
        pick_list::Style {
            text_color: theme.color(T::Text),
            placeholder_color: theme.color(T::TextMuted),
            handle_color: theme.color(T::TextSecondary),
            background: theme.color(T::Surface).into(),
            border: Border {
                color: theme.color(if active { T::BorderStrong } else { T::Border }),
                width: 1.0,
                radius: RADIUS_MD.into(),
            },
        }
    }
}

/// The list a [`select`] opens.
pub fn select_menu(theme: &Theme) -> impl Fn(&iced::Theme) -> menu::Style + '_ {
    move |_| menu::Style {
        background: theme.color(T::SurfaceRaised).into(),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_MD.into() },
        text_color: theme.color(T::Text),
        selected_text_color: theme.color(T::Text),
        selected_background: theme.color(T::AccentSoft).into(),
        shadow: Shadow { color: theme.shadow, offset: Vector::new(0.0, 4.0), blur_radius: 16.0 },
    }
}

/// A read-only block of code: no border, the panel's background.
pub fn code(theme: &Theme) -> impl Fn(&iced::Theme, text_editor::Status) -> text_editor::Style + '_ {
    move |_, _| text_editor::Style {
        background: theme.color(T::Bg).into(),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_MD.into() },
        placeholder: theme.color(T::TextMuted),
        value: theme.color(T::Text),
        selection: theme.color(T::Selection),
    }
}
