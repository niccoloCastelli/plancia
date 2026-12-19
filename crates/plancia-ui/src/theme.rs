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
    ($($(#[$doc:meta])* $variant:ident => $name:literal),* $(,)?) => {
        /// Semantic colour tokens. Every colour is solid: no token is meant
        /// to be used with an alpha.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ColorToken { $($(#[$doc])* $variant),* }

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
    /// App background behind tables and content.
    Bg => "bg",
    /// Chrome: cluster bar, left menu, title bar, table header.
    BgSubtle => "bg-subtle",
    /// Cards, the side panel, fields at rest inside panels, secondary buttons.
    Surface => "surface",
    /// Floating things: menus, pop-ups, tooltips, dialogs, toasts.
    SurfaceRaised => "surface-raised",
    /// Hover fill of a row on bg (tables, trees, code lines).
    RowHover => "row-hover",
    /// Hover fill of an item on bg-subtle (left menu, cluster bar, tabs).
    ChromeHover => "chrome-hover",
    /// Hover fill on surface (secondary and ghost buttons, panel rows).
    SurfaceHover => "surface-hover",
    /// Hover fill of an item on surface-raised (menus, pop-up lists).
    MenuHover => "menu-hover",
    /// Neutral selection: current item in the left menu, cluster bar and segmented control.
    Selected => "selected",
    /// Selected table rows while keyboard focus is somewhere else.
    SelectedInactive => "selected-inactive",
    /// Hairlines: row dividers, card and panel edges.
    Border => "border",
    /// Resting border of every control you can type in or toggle; scrollbar thumb; key caps.
    BorderStrong => "border-strong",
    /// Primary text; the only text colour allowed on selected rows.
    Text => "text",
    /// Secondary text, inactive items, key labels, captions.
    TextSecondary => "text-secondary",
    /// Table headers, placeholders, counts; only on bg, bg-subtle and surface.
    TextMuted => "text-muted",
    /// Ember: the line that marks the active cluster and tab; graphics only, never text.
    Accent => "accent",
    /// Ember text and links.
    AccentText => "accent-text",
    /// Selected table and tree rows while the table has keyboard focus.
    AccentSoft => "accent-soft",
    /// Primary button fill, one per view.
    AccentStrong => "accent-strong",
    /// Primary button fill on hover and press.
    AccentStrongHover => "accent-strong-hover",
    /// Label on accent-strong fills.
    OnAccent => "on-accent",
    /// Keyboard focus outline.
    FocusRing => "focus-ring",
    /// Text selection highlight.
    Selection => "selection",
    /// Error status mark, error icons, gauge over its limit.
    Danger => "danger",
    /// Fill of the Delete button on hover and of the confirm button in a destructive dialog.
    DangerFill => "danger-fill",
    /// Hover and press of a filled destructive button.
    DangerFillHover => "danger-fill-hover",
    /// Label on danger-fill.
    OnDanger => "on-danger",
    /// Label of the quiet Delete button and of destructive menu items; error text under a field.
    DangerText => "danger-text",
    /// Border of the quiet Delete button and of a field with an error.
    DangerBorder => "danger-border",
    /// Border of an error banner.
    DangerLine => "danger-line",
    /// Solid ground of error banners, the quiet Delete button and OOM badges.
    DangerSoft => "danger-soft",
    /// Ok status mark; gauge fill under the request line.
    Success => "success",
    /// Solid ground of success banners and toasts.
    SuccessSoft => "success-soft",
    /// Progress status mark; loading line.
    Info => "info",
    /// Solid ground of info banners.
    InfoSoft => "info-soft",
    /// Warning status mark and warning text; gauge fill between request and limit.
    Warning => "warning",
    /// Solid ground of warning banners.
    WarningSoft => "warning-soft",
    /// Solid ground of neutral chips and count badges.
    NeutralSoft => "neutral-soft",
    /// YAML keys and JSON property names in the code view.
    SyntaxKey => "syntax-key",
}

/// Names from before design review 1, kept so code that still uses them
/// compiles. Each maps to the nearest current token. Do not use them in new
/// code; they go away once nothing refers to them.
#[allow(non_upper_case_globals)]
impl ColorToken {
    /// Deprecated: use [`ColorToken::Warning`].
    pub const WarningText: ColorToken = ColorToken::Warning;
    /// Deprecated: use [`ColorToken::WarningSoft`].
    pub const WarningBg: ColorToken = ColorToken::WarningSoft;
    /// Deprecated: use [`ColorToken::DangerFill`] (and [`ColorToken::OnDanger`] for its label).
    pub const DangerHover: ColorToken = ColorToken::DangerFill;
}

const TOKENS: usize = ColorToken::ALL.len();

/// A set of colours for every [`ColorToken`].
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    pub kind: ThemeKind,
    colors: [Color; TOKENS],
    /// Shadow under floating elements; the one colour with an alpha. Its
    /// offset and blur are `SHADOW_OFFSET_Y` and `SHADOW_BLUR` in `space`.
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
        hex(0x19212D), // bg-subtle
        hex(0x212D3C), // surface
        hex(0x2A3849), // surface-raised
        hex(0x212E3E), // row-hover
        hex(0x2A384A), // chrome-hover
        hex(0x324255), // surface-hover
        hex(0x3B4C62), // menu-hover
        hex(0x334357), // selected
        hex(0x353D46), // selected-inactive
        hex(0x313F50), // border
        hex(0x647790), // border-strong
        hex(0xE6EBF2), // text
        hex(0xB4BECC), // text-secondary
        hex(0x8B99AD), // text-muted
        hex(0xE86A43), // accent
        hex(0xFF8A5C), // accent-text
        hex(0x623322), // accent-soft
        hex(0xFF7A45), // accent-strong
        hex(0xFF9466), // accent-strong-hover
        hex(0x0D1218), // on-accent
        hex(0xFF8A5C), // focus-ring
        hex(0x2C4A73), // selection
        hex(0xF26493), // danger
        hex(0xAF1C4D), // danger-fill
        hex(0xC72058), // danger-fill-hover
        hex(0xFFFFFF), // on-danger
        hex(0xFF88B0), // danger-text
        hex(0xC34B73), // danger-border
        hex(0x74374F), // danger-line
        hex(0x321F2C), // danger-soft
        hex(0x6FBF86), // success
        hex(0x1D2E2A), // success-soft
        hex(0x7FB2E5), // info
        hex(0x1F2C39), // info-soft
        hex(0xD6A24A), // warning
        hex(0x2D2920), // warning-soft
        hex(0x212830), // neutral-soft
        hex(0x96B6D7), // syntax-key
    ],
    shadow: with_alpha(hex(0x000000), 0.5),
};

static LIGHT: Theme = Theme {
    name: "Plancia Light",
    kind: ThemeKind::Light,
    colors: [
        hex(0xFFFFFF), // bg
        hex(0xEBEFF3), // bg-subtle
        hex(0xFFFFFF), // surface
        hex(0xFFFFFF), // surface-raised
        hex(0xD6DEE7), // row-hover
        hex(0xC6CFDB), // chrome-hover
        hex(0xD6DEE7), // surface-hover
        hex(0xD6DEE7), // menu-hover
        hex(0xB5C0CE), // selected
        hex(0xC3C7CC), // selected-inactive
        hex(0xDDE2E9), // border
        hex(0x78889E), // border-strong
        hex(0x151B24), // text
        hex(0x3D4756), // text-secondary
        hex(0x5C6879), // text-muted
        hex(0xD9542B), // accent
        hex(0xB03F1C), // accent-text
        hex(0xF7CAB9), // accent-soft
        hex(0xC2471F), // accent-strong
        hex(0xA83C18), // accent-strong-hover
        hex(0xFFFFFF), // on-accent
        hex(0xB03F1C), // focus-ring
        hex(0xC9DCF5), // selection
        hex(0xA11242), // danger
        hex(0xA11242), // danger-fill
        hex(0x8A0F38), // danger-fill-hover
        hex(0xFFFFFF), // on-danger
        hex(0xA11242), // danger-text
        hex(0xC56585), // danger-border
        hex(0xD594AA), // danger-line
        hex(0xF4E3E8), // danger-soft
        hex(0x2F7042), // success
        hex(0xE6EEE8), // success-soft
        hex(0x2A66A3), // info
        hex(0xE5EDF4), // info-soft
        hex(0x7D5200), // warning
        hex(0xEFEAE0), // warning-soft
        hex(0xEBEDEF), // neutral-soft
        hex(0x2B5F94), // syntax-key
    ],
    shadow: with_alpha(hex(0x151B24), 0.14),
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
                warning: self.color(T::Warning),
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

/// Foreground/ground pairs that must meet a minimum contrast in every
/// theme: WCAG AA 4.5:1 for text, 3:1 for the outlines of controls.
pub fn contrast_pairs() -> Vec<(ColorToken, ColorToken, f32)> {
    use ColorToken::*;
    let grounds = [Bg, BgSubtle, Surface, SurfaceRaised];
    let hovers = [RowHover, ChromeHover, SurfaceHover, MenuHover];
    let selections = [Selected, SelectedInactive, AccentSoft, Selection];
    let softs = [DangerSoft, SuccessSoft, InfoSoft, WarningSoft, NeutralSoft];
    let mut pairs = Vec::new();
    // Text and secondary text on every ground, hover, selection and soft fill.
    for text in [Text, TextSecondary] {
        for ground in grounds.iter().chain(&hovers).chain(&selections).chain(&softs) {
            pairs.push((text, *ground, 4.5));
        }
    }
    for ground in [Bg, BgSubtle, Surface] {
        pairs.push((TextMuted, ground, 4.5));
    }
    for ground in grounds {
        pairs.push((AccentText, ground, 4.5));
        pairs.push((FocusRing, ground, 3.0));
    }
    for ground in [Bg, Surface] {
        pairs.push((SyntaxKey, ground, 4.5));
    }
    for ground in [DangerSoft, SurfaceRaised, Bg, Surface] {
        pairs.push((DangerText, ground, 4.5));
    }
    pairs.push((OnAccent, AccentStrong, 4.5));
    pairs.push((OnAccent, AccentStrongHover, 4.5));
    pairs.push((OnDanger, DangerFill, 4.5));
    pairs.push((OnDanger, DangerFillHover, 4.5));
    // The border of a control on the grounds controls sit on. On
    // `surface-raised` the dark theme falls short; see `KNOWN_SHORTFALLS`.
    for ground in [Bg, BgSubtle, Surface] {
        pairs.push((BorderStrong, ground, 3.0));
    }
    for ground in [DangerSoft, Surface, Bg] {
        pairs.push((DangerBorder, ground, 3.0));
    }
    pairs
}

/// Pairs the design asks for that the current values do not meet, with
/// the theme and the ratio they reach. Listed so the test notices when a
/// value changes, and so the gap is not forgotten.
pub const KNOWN_SHORTFALLS: &[(ThemeKind, ColorToken, ColorToken, f32, f32)] =
    &[(ThemeKind::Dark, ColorToken::BorderStrong, ColorToken::SurfaceRaised, 3.0, 2.60)];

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
        use ColorToken::*;
        let (dark, light) = (Theme::dark(), Theme::light());
        assert_eq!(dark.color(Bg), hex(0x0D1218));
        assert_eq!(dark.color(BgSubtle), hex(0x19212D));
        assert_eq!(dark.color(MenuHover), hex(0x3B4C62));
        assert_eq!(dark.color(Selected), hex(0x334357));
        assert_eq!(dark.color(BorderStrong), hex(0x647790));
        assert_eq!(dark.color(Accent), hex(0xE86A43));
        assert_eq!(dark.color(FocusRing), dark.color(AccentText));
        assert_eq!(dark.color(DangerFill), hex(0xAF1C4D));
        assert_eq!(dark.color(WarningSoft), hex(0x2D2920));
        assert_eq!(dark.color(SyntaxKey), hex(0x96B6D7));
        assert_eq!(light.color(Text), hex(0x151B24));
        assert_eq!(light.color(ChromeHover), hex(0xC6CFDB));
        assert_eq!(light.color(AccentStrong), hex(0xC2471F));
        assert_eq!(light.color(FocusRing), light.color(AccentText));
        assert_eq!(light.color(DangerLine), hex(0xD594AA));
        assert_eq!(light.color(NeutralSoft), hex(0xEBEDEF));
        assert_eq!(light.color(SyntaxKey), hex(0x2B5F94));
        assert_eq!(ColorToken::ALL.len(), TOKENS);
        assert_eq!(TOKENS, 39);
        assert_eq!(SyntaxKey as usize, TOKENS - 1);
        // Every colour is solid.
        for theme in [dark, light] {
            for &token in ColorToken::ALL {
                assert_eq!(theme.color(token).a, 1.0, "{}", token.name());
            }
        }
    }

    #[test]
    fn old_names_map_to_their_successors() {
        assert_eq!(ColorToken::WarningText, ColorToken::Warning);
        assert_eq!(ColorToken::WarningBg, ColorToken::WarningSoft);
        assert_eq!(ColorToken::DangerHover, ColorToken::DangerFill);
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
        let pairs = contrast_pairs();
        assert_eq!(pairs.len(), 61);
        let mut failures = Vec::new();
        for theme in [Theme::dark(), Theme::light()] {
            for &(fg, bg, required) in &pairs {
                let ratio = contrast(theme.color(fg), theme.color(bg));
                if ratio < required {
                    failures.push(format!(
                        "{}: {} on {} is {ratio:.2}, needs {required}",
                        theme.name,
                        fg.name(),
                        bg.name()
                    ));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    #[test]
    fn known_shortfalls_are_still_what_was_reported() {
        for &(kind, fg, bg, required, reported) in KNOWN_SHORTFALLS {
            let theme = Theme::for_kind(kind);
            let ratio = contrast(theme.color(fg), theme.color(bg));
            assert!(ratio < required, "{} on {} now passes: remove it from KNOWN_SHORTFALLS", fg.name(), bg.name());
            assert!((ratio - reported).abs() < 0.01, "{} on {} is {ratio:.2}", fg.name(), bg.name());
        }
    }
}
