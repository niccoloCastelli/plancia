//! The bundled fonts: Hanken Grotesk for the UI, JetBrains Mono for values.

use iced::Font;
use iced::font::{Family, Weight};

pub const UI_FAMILY: &str = "Hanken Grotesk";
pub const MONO_FAMILY: &str = "JetBrains Mono";

/// Regular UI text; also the application's default font.
pub const UI: Font = Font { weight: Weight::Normal, ..Font::with_name(UI_FAMILY) };
pub const UI_MEDIUM: Font = Font { weight: Weight::Medium, ..Font::with_name(UI_FAMILY) };
pub const UI_SEMIBOLD: Font = Font { weight: Weight::Semibold, ..Font::with_name(UI_FAMILY) };
pub const MONO: Font = Font { family: Family::Name(MONO_FAMILY), ..Font::MONOSPACE };

/// The bytes of every bundled font file, to load at startup with
/// `Application::font`.
pub fn files() -> impl Iterator<Item = &'static [u8]> {
    const FILES: &[&[u8]] = &[
        include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk-Regular.ttf"),
        include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk-Medium.ttf"),
        include_bytes!("../../../assets/fonts/hanken-grotesk/HankenGrotesk-SemiBold.ttf"),
        include_bytes!("../../../assets/fonts/jetbrains-mono/JetBrainsMono-Regular.ttf"),
    ];
    FILES.iter().copied()
}
