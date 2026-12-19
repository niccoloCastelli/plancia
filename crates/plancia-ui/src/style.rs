//! iced styles built from theme tokens. Widgets and screens never use a
//! literal colour; they go through these helpers.

use iced::overlay::menu;
use iced::widget::{button, container, pick_list, scrollable, svg, text_editor, text_input};
use iced::{Background, Border, Color, Shadow, Vector, border};

use crate::space::{DISABLED_ALPHA, RADIUS_FULL, RADIUS_MD, RADIUS_SM, SHADOW_BLUR, SHADOW_OFFSET_Y};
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
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_MD.into() },
        ..Default::default()
    }
}

/// Floating surfaces: tooltips, menus, dialogs.
pub fn popover(theme: &Theme, radius: f32) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::SurfaceRaised).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: radius.into() },
        shadow: Shadow { color: theme.shadow, offset: Vector::new(0.0, SHADOW_OFFSET_Y), blur_radius: SHADOW_BLUR },
        snap: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Banner {
    Info,
    Warning,
    Error,
    Success,
}

/// A banner: a solid soft ground in the status colour, text in the text
/// colour. Only an error is outlined.
pub fn banner(theme: &Theme, kind: Banner) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| {
        let (ground, line) = match kind {
            Banner::Info => (T::InfoSoft, None),
            Banner::Warning => (T::WarningSoft, None),
            Banner::Error => (T::DangerSoft, Some(T::DangerLine)),
            Banner::Success => (T::SuccessSoft, None),
        };
        container::Style {
            background: Some(theme.color(ground).into()),
            text_color: Some(theme.color(T::Text)),
            border: Border {
                color: line.map_or(Color::TRANSPARENT, |token| theme.color(token)),
                width: if line.is_some() { 1.0 } else { 0.0 },
                radius: RADIUS_MD.into(),
            },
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
            Btn::Primary => (
                Some(theme.color(if hovered { T::AccentStrongHover } else { T::AccentStrong })),
                theme.color(T::OnAccent),
                Color::TRANSPARENT,
            ),
            Btn::Secondary => (
                Some(theme.color(if hovered { T::SurfaceHover } else { T::Surface })),
                theme.color(T::Text),
                theme.color(T::BorderStrong),
            ),
            // Quiet until hovered: a soft fill and an outline, then solid.
            Btn::Danger if hovered => {
                (Some(theme.color(T::DangerFill)), theme.color(T::OnDanger), theme.color(T::DangerFill))
            }
            Btn::Danger => (Some(theme.color(T::DangerSoft)), theme.color(T::DangerText), theme.color(T::DangerBorder)),
            Btn::Ghost => (
                hovered.then(|| theme.color(T::SurfaceHover)),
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
            style.text_color = with_alpha(style.text_color, DISABLED_ALPHA);
            style.background = style.background.map(|b| b.scale_alpha(DISABLED_ALPHA));
            style.border.color = with_alpha(style.border.color, DISABLED_ALPHA);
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
            Some(theme.color(T::Selected))
        } else if hovered {
            Some(theme.color(T::ChromeHover))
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
            background: hovered.then(|| theme.color(T::RowHover).into()),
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
        background: Some(theme.color(T::NeutralSoft).into()),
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
            Some(theme.color(T::Selected))
        } else if hovered {
            Some(theme.color(T::ChromeHover))
        } else {
            None
        };
        button::Style {
            background: background.map(Background::Color),
            text_color: theme.color(if active || hovered { T::Text } else { T::TextSecondary }),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The track a segmented control's segments sit in: `bg-subtle` with a
/// hairline and `radius-md` corners.
pub fn segment_track(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::BgSubtle).into()),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_MD.into() },
        ..Default::default()
    }
}

/// A single-line text field.
pub fn text_field(theme: &Theme) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style + '_ {
    field(theme, false)
}

/// A text field: `bg` fill and a `border-strong` line at rest, `text-muted`
/// under the pointer. `invalid` gives it the `danger-border` line. Focus
/// is the ring: iced draws nothing outside a field, so the ring is the
/// field's own outline, 2 px in `focus-ring`.
pub fn field(theme: &Theme, invalid: bool) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style + '_ {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        let hovered = matches!(status, text_input::Status::Hovered);
        let disabled = matches!(status, text_input::Status::Disabled);
        let (line, width) = if focused {
            (T::FocusRing, crate::space::FOCUS_RING_WIDTH)
        } else if invalid {
            (T::DangerBorder, 1.0)
        } else if hovered {
            (T::TextMuted, 1.0)
        } else {
            (T::BorderStrong, 1.0)
        };
        let fade = |color: Color| if disabled { with_alpha(color, DISABLED_ALPHA) } else { color };
        text_input::Style {
            background: theme.color(T::Bg).into(),
            border: Border { color: fade(theme.color(line)), width, radius: RADIUS_MD.into() },
            icon: fade(theme.color(T::TextMuted)),
            placeholder: fade(theme.color(T::TextMuted)),
            value: fade(theme.color(T::Text)),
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
                color: theme.color(if active { T::TextMuted } else { T::BorderStrong }),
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
        selected_background: theme.color(T::MenuHover).into(),
        shadow: Shadow { color: theme.shadow, offset: Vector::new(0.0, SHADOW_OFFSET_Y), blur_radius: SHADOW_BLUR },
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

/// A menu title in the title bar: flat, `accent-soft` while its menu is open.
pub fn menu_title(theme: &Theme, open: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if open {
            Some(theme.color(T::AccentSoft))
        } else if hovered {
            Some(theme.color(T::SurfaceRaised))
        } else {
            None
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: theme.color(if open || hovered { T::Text } else { T::TextSecondary }),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A row of a menu.
pub fn menu_item(theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let disabled = status == button::Status::Disabled;
        button::Style {
            background: hovered.then(|| theme.color(T::MenuHover).into()),
            text_color: if disabled { with_alpha(theme.color(T::Text), DISABLED_ALPHA) } else { theme.color(T::Text) },
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// Minimise, maximise and close in the title bar: square and flat; close
/// turns `danger` on hover.
pub fn window_button(theme: &Theme, close: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = match (hovered, close) {
            (false, _) => None,
            (true, true) => Some(theme.color(T::Danger)),
            (true, false) => Some(theme.color(T::SurfaceRaised)),
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: theme.color(T::TextSecondary),
            border: border::rounded(0),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The glyph of a window button: brighter on hover, `on-accent` on the
/// hovered close button.
pub fn window_glyph(theme: &Theme, close: bool) -> impl Fn(&iced::Theme, svg::Status) -> svg::Style + '_ {
    move |_, status| svg::Style {
        color: Some(theme.color(match status {
            svg::Status::Hovered if close => T::OnAccent,
            svg::Status::Hovered => T::Text,
            svg::Status::Idle => T::TextSecondary,
        })),
    }
}

/// Dimmed backdrop behind a dialog.
pub fn scrim(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style { background: Some(with_alpha(theme.shadow, 0.5).into()), ..Default::default() }
}

/// A dialog: a raised surface with a shadow.
pub fn dialog(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    popover(theme, RADIUS_MD)
}

/// An avatar: a rounded square in the colour of its name. `dim` for one
/// that stands for something not open.
pub fn avatar<'a>(name: &str, dim: bool) -> impl Fn(&iced::Theme) -> container::Style + 'a {
    let color = crate::theme::avatar_color(name);
    move |_| container::Style {
        background: Some(with_alpha(color, if dim { crate::space::DIM_ALPHA } else { 1.0 }).into()),
        text_color: Some(with_alpha(crate::theme::AVATAR_TEXT, if dim { 0.8 } else { 1.0 })),
        border: border::rounded(RADIUS_MD),
        ..Default::default()
    }
}

/// A status dot with a ring in the chrome colour, for sitting on the
/// corner of an avatar.
pub fn ringed_dot(theme: &Theme, status: Status) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(status.token()).into()),
        border: Border { color: theme.color(T::BgSubtle), width: 2.0, radius: RADIUS_FULL.into() },
        ..Default::default()
    }
}

/// A button with no surface of its own; what it holds reacts instead.
pub fn bare(_theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, _| button::Style { background: None, shadow: Shadow::default(), snap: true, ..Default::default() }
}

/// The square behind a rail button that is not an avatar (the catalog).
pub fn rail_button(theme: &Theme, active: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let bg = if active {
            Some(theme.color(T::AccentSoft))
        } else if hovered {
            Some(theme.color(T::SurfaceRaised))
        } else {
            None
        };
        button::Style {
            background: bg.map(Background::Color),
            text_color: theme.color(T::Text),
            border: border::rounded(RADIUS_MD),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A star: `warning-text` when set, muted otherwise, brighter on hover.
pub fn star(theme: &Theme, on: bool) -> impl Fn(&iced::Theme, svg::Status) -> svg::Style + '_ {
    move |_, status| svg::Style {
        color: Some(theme.color(match (on, status) {
            (true, _) => T::Warning,
            (false, svg::Status::Hovered) => T::Text,
            (false, svg::Status::Idle) => T::TextMuted,
        })),
    }
}

/// The line on a drawer's edge: the border when idle, stronger under the
/// pointer, the accent while it is dragged.
pub fn resize_line(theme: &Theme, hovered: bool, dragging: bool) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| {
        let token = if dragging {
            T::Accent
        } else if hovered {
            T::BorderStrong
        } else {
            T::Border
        };
        container::Style { background: Some(theme.color(token).into()), ..Default::default() }
    }
}

/// The closed state of a picker: like a [`select`], as a button.
pub fn picker(theme: &Theme, open: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(theme.color(if open || hovered { T::ChromeHover } else { T::Bg }).into()),
            text_color: theme.color(T::Text),
            border: Border { color: theme.color(T::BorderStrong), width: 1.0, radius: RADIUS_MD.into() },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A row of a picker's menu: filled while hovered or while it is the row
/// the keyboard is on.
pub fn picker_row(theme: &Theme, current: bool) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: (hovered || current).then(|| theme.color(T::MenuHover).into()),
            text_color: theme.color(T::Text),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The box of a checkbox.
pub fn checkbox(theme: &Theme, checked: bool) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        // Neutral, not ember: a checked box is not the one accent of a view.
        background: checked.then(|| theme.color(T::TextSecondary).into()),
        border: Border {
            color: theme.color(if checked { T::TextSecondary } else { T::BorderStrong }),
            width: 1.0,
            radius: RADIUS_SM.into(),
        },
        ..Default::default()
    }
}

/// A text link: accent text, no background.
pub fn link(theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: None,
            text_color: theme.color(if hovered { T::Text } else { T::AccentText }),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The marker that folds or unfolds a block in a code view.
pub fn fold_marker(theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: hovered.then(|| theme.color(T::RowHover).into()),
            text_color: theme.color(T::Text),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The glyph of a fold marker: muted when the block is open, stronger when
/// it is folded, the text colour under the pointer.
pub fn fold_glyph(theme: &Theme, folded: bool) -> impl Fn(&iced::Theme, svg::Status) -> svg::Style + '_ {
    move |_, status| {
        let token = match status {
            svg::Status::Hovered => T::Text,
            svg::Status::Idle if folded => T::TextSecondary,
            svg::Status::Idle => T::TextMuted,
        };
        svg::Style { color: Some(theme.color(token)) }
    }
}

/// The frame around a code view.
pub fn code_frame(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::Bg).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_MD.into() },
        ..Default::default()
    }
}

/// The gutter of a code view: the frame's background, so it hides the
/// code that scrolls under it.
pub fn code_gutter(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::Bg).into()),
        text_color: Some(theme.color(T::TextMuted)),
        ..Default::default()
    }
}

/// Text that can be selected but not edited, inside a code view or as a
/// value in a panel: no frame, no background of its own.
pub fn selectable(theme: &Theme) -> impl Fn(&iced::Theme, text_editor::Status) -> text_editor::Style + '_ {
    move |_, _| text_editor::Style {
        background: Color::TRANSPARENT.into(),
        border: Border::default(),
        placeholder: theme.color(T::TextMuted),
        value: theme.color(T::Text),
        selection: theme.color(T::Selection),
    }
}

/// A [`tag`] that can be pressed, e.g. to copy it.
pub fn tag_button(theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(theme.color(if hovered { T::SurfaceHover } else { T::NeutralSoft }).into()),
            text_color: theme.color(if hovered { T::Text } else { T::TextSecondary }),
            border: Border {
                color: theme.color(if hovered { T::BorderStrong } else { T::Border }),
                width: 1.0,
                radius: RADIUS_SM.into(),
            },
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// The fill of a selected row of the resource table: stronger while the
/// table has the keyboard, quieter while something else has it.
pub const TABLE_SELECTED: T = T::AccentSoft;
pub const TABLE_SELECTED_INACTIVE: T = T::SelectedInactive;

/// How a row of the resource table stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RowState {
    pub selected: bool,
    /// The table has the keyboard focus.
    pub focused: bool,
}

/// The fill of a row of the resource table. Selection wins over hover;
/// the accent line on the left of a selected row is [`table_row_line`].
pub fn table_row_in(theme: &Theme, state: RowState) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = match (state.selected, state.focused) {
            (true, true) => Some(theme.color(TABLE_SELECTED)),
            (true, false) => Some(theme.color(TABLE_SELECTED_INACTIVE)),
            (false, _) => hovered.then(|| theme.color(T::RowHover)),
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

/// The 2 px line on the left edge of a selected row while the table has
/// the keyboard.
pub fn table_row_line(theme: &Theme, state: RowState) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: (state.selected && state.focused).then(|| theme.color(T::Accent).into()),
        ..Default::default()
    }
}

/// The ground of the header of the resource table.
pub fn table_head(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::BgSubtle).into()),
        text_color: Some(theme.color(T::TextMuted)),
        ..Default::default()
    }
}

/// A text field inside a menu or pop-up. Its placeholder is secondary
/// text: muted text is not used on a raised ground.
pub fn menu_field(theme: &Theme) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style + '_ {
    move |base, status| {
        let mut field = text_field(theme)(base, status);
        field.placeholder = theme.color(T::TextSecondary);
        field
    }
}

/// A small count on a neutral ground, e.g. how many namespaces are chosen.
pub fn count_badge(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::NeutralSoft).into()),
        text_color: Some(theme.color(T::Text)),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: RADIUS_FULL.into() },
        ..Default::default()
    }
}

/// The small copy button beside a value in a panel: no fill until the
/// pointer is on it.
pub fn copy_button(theme: &Theme) -> impl Fn(&iced::Theme, button::Status) -> button::Style + '_ {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(theme.color(if hovered { T::SurfaceHover } else { T::Surface }).into()),
            text_color: theme.color(T::TextSecondary),
            border: border::rounded(RADIUS_SM),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// A flat bar that stands for a cell while a table loads: no shimmer.
pub fn skeleton(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style {
        background: Some(theme.color(T::NeutralSoft).into()),
        border: Border { color: theme.color(T::Border), width: 1.0, radius: 2.0.into() },
        ..Default::default()
    }
}

/// The line along the top of a table while it is read again.
pub fn refresh_line(theme: &Theme) -> impl Fn(&iced::Theme) -> container::Style + '_ {
    move |_| container::Style { background: Some(theme.color(T::Info).into()), ..Default::default() }
}
