//! Semantic colour tokens and the built-in themes.
//!
//! Widgets read colours from a [`Theme`] by [`ColorToken`]; nothing else in
//! the workspace names a colour. The two built-ins are the Notte look: cool
//! blue-black neutrals with an ember accent.

use iced::Color;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ThemeKind {
    Light,
    Dark,
}

macro_rules! color_tokens {
    ($($variant:ident => $name:literal),* $(,)?) => {
        /// Semantic colour tokens.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ColorToken { $($variant),* }

        impl ColorToken {
            pub const ALL: &[ColorToken] = &[$(ColorToken::$variant),*];

            /// The token's name, e.g. `"bg-subtle"`.
            pub const fn name(self) -> &'static str {
                match self { $(ColorToken::$variant => $name),* }
            }
        }
    };
}

color_tokens! {
    Bg => "bg",
    BgSubtle => "bg-subtle",
    Surface => "surface",
    SurfaceRaised => "surface-raised",
    RowHover => "row-hover",
    Border => "border",
    BorderStrong => "border-strong",
    Text => "text",
    TextSecondary => "text-secondary",
    TextMuted => "text-muted",
    Accent => "accent",
    AccentText => "accent-text",
    AccentSoft => "accent-soft",
    Selection => "selection",
    OnAccent => "on-accent",
    AccentStrong => "accent-strong",
    AccentStrongHover => "accent-strong-hover",
    DangerSoft => "danger-soft",
    DangerBorder => "danger-border",
    DangerText => "danger-text",
    DangerHover => "danger-hover",
    WarningBg => "warning-bg",
    WarningText => "warning-text",
    Danger => "danger",
    Success => "success",
    Info => "info",
}

const TOKENS: usize = ColorToken::ALL.len();

/// A set of colours for every [`ColorToken`].
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    pub kind: ThemeKind,
    colors: [Color; TOKENS],
    /// Shadow under floating elements.
    pub shadow: Color,
}

/// Opaque colour from `0xRRGGBB`.
const fn hex(v: u32) -> Color {
    Color {
        r: ((v >> 16) & 0xFF) as f32 / 255.0,
        g: ((v >> 8) & 0xFF) as f32 / 255.0,
        b: (v & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

const fn with_alpha(color: Color, a: f32) -> Color {
    Color { a, ..color }
}

static DARK: Theme = Theme {
    name: "Plancia Dark",
    kind: ThemeKind::Dark,
    // In `ColorToken` order.
    colors: [
        hex(0x0D1218), // bg
        hex(0x111821), // bg-subtle
        hex(0x151D28), // surface
        hex(0x1A2330), // surface-raised
        hex(0x1C2634), // row-hover
        hex(0x263142), // border
        hex(0x3A475B), // border-strong
        hex(0xE6EBF2), // text
        hex(0xA6B1C0), // text-secondary
        hex(0x8492A6), // text-muted
        hex(0xE86A43), // accent
        hex(0xFF8A5C), // accent-text
        hex(0x3A261F), // accent-soft
        hex(0x2C4A73), // selection
        hex(0x0D1218), // on-accent
        hex(0xFF7A45), // accent-strong
        hex(0xFF9466), // accent-strong-hover
        hex(0x2A1518), // danger-soft
        hex(0xB0505C), // danger-border
        hex(0xFF8A95), // danger-text
        hex(0xFF5C6B), // danger-hover
        hex(0x2B2414), // warning-bg
        hex(0xD6A24A), // warning-text
        hex(0xF0707F), // danger
        hex(0x6FBF86), // success
        hex(0x7FB2E5), // info
    ],
    shadow: with_alpha(hex(0x000000), 0.45),
};

static LIGHT: Theme = Theme {
    name: "Plancia Light",
    kind: ThemeKind::Light,
    colors: [
        hex(0xFFFFFF), // bg
        hex(0xF3F5F8), // bg-subtle
        hex(0xFFFFFF), // surface
        hex(0xFAFBFC), // surface-raised
        hex(0xF3F5F8), // row-hover
        hex(0xDDE2E9), // border
        hex(0xBFC7D2), // border-strong
        hex(0x151B24), // text
        hex(0x556070), // text-secondary
        hex(0x616D7F), // text-muted
        hex(0xD9542B), // accent
        hex(0xB8431F), // accent-text
        hex(0xFBE9E2), // accent-soft
        hex(0xC9DCF5), // selection
        hex(0xFFFFFF), // on-accent
        hex(0xD9542B), // accent-strong
        hex(0xC2471F), // accent-strong-hover
        hex(0xFCEBED), // danger-soft
        hex(0xD0707C), // danger-border
        hex(0xB42335), // danger-text
        hex(0xB42335), // danger-hover
        hex(0xFBF0D9), // warning-bg
        hex(0x8A5A00), // warning-text
        hex(0xB42335), // danger
        hex(0x3F7D4E), // success
        hex(0x2F6FAE), // info
    ],
    shadow: with_alpha(hex(0x151B24), 0.10),
};

impl Theme {
    pub fn dark() -> &'static Theme {
        &DARK
    }

    pub fn light() -> &'static Theme {
        &LIGHT
    }

    /// The built-in theme of a kind.
    pub fn for_kind(kind: ThemeKind) -> &'static Theme {
        match kind {
            ThemeKind::Dark => &DARK,
            ThemeKind::Light => &LIGHT,
        }
    }

    pub fn color(&self, token: ColorToken) -> Color {
        self.colors[token as usize]
    }

    /// The iced theme behind built-in widgets that are not restyled
    /// (scrollbars, text selection).
    pub fn iced_theme(&self) -> iced::Theme {
        use ColorToken as T;
        iced::Theme::custom(
            self.name.to_string(),
            iced::theme::Palette {
                background: self.color(T::Bg),
                text: self.color(T::Text),
                primary: self.color(T::Accent),
                success: self.color(T::Success),
                warning: self.color(T::WarningText),
                danger: self.color(T::Danger),
            },
        )
    }
}

/// Background colours for avatars (the cluster rail). The same in both
/// themes, each dark enough for [`AVATAR_TEXT`] at 4.5:1.
pub const AVATAR_COLORS: [Color; 8] = [
    hex(0x2F6FAE),
    hex(0x3F7D4E),
    hex(0xB8431F),
    hex(0x7A4FB5),
    hex(0xB42335),
    hex(0x1F7A7A),
    hex(0x8A5A00),
    hex(0x5B5F97),
];

/// The colour of initials on an avatar.
pub const AVATAR_TEXT: Color = hex(0xFFFFFF);

/// The avatar colour for a name: the same name always gets the same one.
pub fn avatar_color(name: &str) -> Color {
    // FNV-1a: stable across runs and platforms, unlike the std hasher.
    let hash = name.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    AVATAR_COLORS[(hash % AVATAR_COLORS.len() as u64) as usize]
}

/// WCAG 2 relative luminance (alpha ignored).
pub fn luminance(color: Color) -> f32 {
    fn channel(c: f32) -> f32 {
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    }
    0.2126 * channel(color.r) + 0.7152 * channel(color.g) + 0.0722 * channel(color.b)
}

/// WCAG 2 contrast ratio between two colours, from 1.0 to 21.0.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Text/background pairs that must meet a minimum contrast in every theme:
/// WCAG AA 4.5:1 for text, 3:1 for the semibold label on accent buttons and
/// for the status dots, which are graphics.
pub const CONTRAST_PAIRS: &[(ColorToken, ColorToken, f32)] = {
    use ColorToken::*;
    &[
        (Text, Bg, 4.5),
        (Text, BgSubtle, 4.5),
        (Text, Surface, 4.5),
        (Text, SurfaceRaised, 4.5),
        (Text, AccentSoft, 4.5),
        (Text, Selection, 4.5),
        (Text, RowHover, 4.5),
        (TextSecondary, RowHover, 4.5),
        (TextMuted, RowHover, 4.5),
        (TextSecondary, Bg, 4.5),
        (TextSecondary, BgSubtle, 4.5),
        (TextSecondary, Surface, 4.5),
        (TextSecondary, SurfaceRaised, 4.5),
        (TextMuted, Bg, 4.5),
        (TextMuted, BgSubtle, 4.5),
        (TextMuted, Surface, 4.5),
        (AccentText, Bg, 4.5),
        (AccentText, Surface, 4.5),
        (AccentText, AccentSoft, 4.5),
        (OnAccent, Accent, 3.0),
        (OnAccent, AccentStrong, 3.0),
        (OnAccent, AccentStrongHover, 3.0),
        (DangerText, DangerSoft, 4.5),
        (OnAccent, DangerHover, 3.0),
        (WarningText, WarningBg, 4.5),
        (Danger, Bg, 4.5),
        (Danger, Surface, 4.5),
        (Success, Bg, 4.5),
        (Success, Surface, 3.0),
        (Info, Bg, 4.5),
        (Info, Surface, 3.0),
        (WarningText, Surface, 3.0),
    ]
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_ins_have_the_right_kind() {
        assert_eq!(Theme::dark().kind, ThemeKind::Dark);
        assert_eq!(Theme::light().kind, ThemeKind::Light);
        assert_eq!(Theme::for_kind(ThemeKind::Dark), Theme::dark());
        assert_eq!(Theme::for_kind(ThemeKind::Light), Theme::light());
        assert!(luminance(Theme::dark().color(ColorToken::Bg)) < 0.1);
        assert!(luminance(Theme::light().color(ColorToken::Bg)) > 0.9);
    }

    #[test]
    fn token_order_matches_the_colour_tables() {
        // Spot checks that the arrays follow `ColorToken` order.
        assert_eq!(Theme::dark().color(ColorToken::Bg), hex(0x0D1218));
        assert_eq!(Theme::dark().color(ColorToken::RowHover), hex(0x1C2634));
        assert_eq!(Theme::light().color(ColorToken::Text), hex(0x151B24));
        assert_eq!(Theme::dark().color(ColorToken::Accent), hex(0xE86A43));
        assert_eq!(Theme::dark().color(ColorToken::Info), hex(0x7FB2E5));
        assert_eq!(Theme::light().color(ColorToken::Accent), hex(0xD9542B));
        assert_eq!(Theme::light().color(ColorToken::Info), hex(0x2F6FAE));
        assert_eq!(ColorToken::ALL.len(), TOKENS);
        assert_eq!(ColorToken::Info as usize, TOKENS - 1);
    }

    #[test]
    fn button_tokens_have_their_values() {
        use ColorToken::*;
        let dark = Theme::dark();
        assert_eq!(dark.color(AccentStrong), hex(0xFF7A45));
        assert_eq!(dark.color(AccentStrongHover), hex(0xFF9466));
        assert_eq!(dark.color(DangerSoft), hex(0x2A1518));
        assert_eq!(dark.color(DangerBorder), hex(0xB0505C));
        assert_eq!(dark.color(DangerText), hex(0xFF8A95));
        assert_eq!(dark.color(DangerHover), hex(0xFF5C6B));
        assert_eq!(dark.color(Accent), hex(0xE86A43), "the accent itself is unchanged");
        let light = Theme::light();
        assert_eq!(light.color(AccentStrong), hex(0xD9542B));
        assert_eq!(light.color(AccentStrongHover), hex(0xC2471F));
        assert_eq!(light.color(DangerSoft), hex(0xFCEBED));
        assert_eq!(light.color(DangerBorder), hex(0xD0707C));
        assert_eq!(light.color(DangerText), hex(0xB42335));
        assert_eq!(light.color(DangerHover), hex(0xB42335));
        // The tokens after them still line up with their values.
        assert_eq!(dark.color(WarningBg), hex(0x2B2414));
        assert_eq!(light.color(Info), hex(0x2F6FAE));
    }

    #[test]
    fn avatar_colours_are_stable_and_readable() {
        for color in AVATAR_COLORS {
            assert!(contrast(AVATAR_TEXT, color) >= 4.5, "{color:?}");
        }
        assert_eq!(avatar_color("magma-dev"), avatar_color("magma-dev"));
        let distinct: std::collections::HashSet<String> =
            ["alpha", "beta", "gamma", "delta", "staging", "production", "lab", "dev"]
                .iter()
                .map(|n| format!("{:?}", avatar_color(n)))
                .collect();
        assert!(distinct.len() >= 4, "names should spread over the palette: {}", distinct.len());
    }

    #[test]
    fn contrast_ratio_matches_wcag() {
        assert!((contrast(hex(0x000000), hex(0xFFFFFF)) - 21.0).abs() < 0.01);
        assert!((contrast(hex(0x777777), hex(0xFFFFFF)) - 4.48).abs() < 0.01);
    }

    #[test]
    fn built_ins_meet_wcag_aa() {
        for theme in [Theme::dark(), Theme::light()] {
            for &(fg, bg, required) in CONTRAST_PAIRS {
                let ratio = contrast(theme.color(fg), theme.color(bg));
                assert!(
                    ratio >= required,
                    "{}: {} on {} is {ratio:.2}, needs {required}",
                    theme.name,
                    fg.name(),
                    bg.name()
                );
            }
        }
    }
}
