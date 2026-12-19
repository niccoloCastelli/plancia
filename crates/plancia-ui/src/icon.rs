//! Bundled Lucide icons (ISC licence, see `assets/icons/LICENSE`).

use iced::widget::svg;

macro_rules! icons {
    ($($variant:ident => $file:literal),* $(,)?) => {
        /// An icon drawn with the current text colour of its style.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant),* }

        impl Icon {
            pub const ALL: &[Icon] = &[$(Icon::$variant),*];

            /// The Lucide name, e.g. `"refresh-cw"`.
            pub const fn name(self) -> &'static str {
                match self { $(Icon::$variant => $file),* }
            }

            /// The SVG source.
            pub const fn bytes(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => {
                        include_bytes!(concat!("../../../assets/icons/lucide/", $file, ".svg"))
                    }),*
                }
            }
        }
    };
}

icons! {
    Close => "x",
    Plus => "plus",
    Refresh => "refresh-cw",
    Sun => "sun",
    Moon => "moon",
    Monitor => "monitor",
    CircleAlert => "circle-alert",
    CircleCheck => "circle-check",
    TriangleAlert => "triangle-alert",
    Info => "info",
    ChevronRight => "chevron-right",
    Search => "search",
    ArrowUp => "arrow-up",
    ArrowDown => "arrow-down",
}

impl Icon {
    pub fn handle(self) -> svg::Handle {
        svg::Handle::from_memory(self.bytes())
    }
}
