//! Bundled icons: a Lucide subset (ISC licence, see `assets/icons/LICENSE`)
//! and a few drawn for Plancia.

use iced::widget::svg;

macro_rules! icons {
    ($($variant:ident => $dir:literal / $file:literal),* $(,)?) => {
        /// An icon drawn with the current text colour of its style.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Icon { $($variant),* }

        impl Icon {
            pub const ALL: &[Icon] = &[$(Icon::$variant),*];

            /// The file name without extension, e.g. `"refresh-cw"`.
            pub const fn name(self) -> &'static str {
                match self { $(Icon::$variant => $file),* }
            }

            /// The SVG source.
            pub const fn bytes(self) -> &'static [u8] {
                match self {
                    $(Icon::$variant => {
                        include_bytes!(concat!("../../../assets/icons/", $dir, "/", $file, ".svg"))
                    }),*
                }
            }
        }
    };
}

// `lucide` icons are from the Lucide set; `plancia` icons are drawn for
// this project in the same style.
icons! {
    Close => "lucide" / "x",
    Plus => "lucide" / "plus",
    Refresh => "lucide" / "refresh-cw",
    Sun => "lucide" / "sun",
    Moon => "lucide" / "moon",
    Monitor => "lucide" / "monitor",
    CircleAlert => "lucide" / "circle-alert",
    CircleCheck => "lucide" / "circle-check",
    TriangleAlert => "lucide" / "triangle-alert",
    Info => "lucide" / "info",
    ChevronRight => "lucide" / "chevron-right",
    Search => "lucide" / "search",
    ArrowUp => "lucide" / "arrow-up",
    ArrowDown => "lucide" / "arrow-down",
    Minus => "lucide" / "minus",
    Maximize => "lucide" / "maximize-2",
    Restore => "lucide" / "minimize-2",
    Settings => "lucide" / "settings",
    Check => "lucide" / "check",
    Copy => "lucide" / "copy",
    Star => "plancia" / "star",
    StarFilled => "plancia" / "star-filled",
    Clusters => "plancia" / "clusters",
}

impl Icon {
    pub fn handle(self) -> svg::Handle {
        svg::Handle::from_memory(self.bytes())
    }
}
