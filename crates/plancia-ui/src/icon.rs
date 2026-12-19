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

            /// The icon with this file name, if it is bundled. Callers that
            /// map names to uses go through this, so an icon that arrives
            /// later shows up without a change at the call site.
            pub fn by_name(name: &str) -> Option<Icon> {
                match name {
                    $($file => Some(Icon::$variant),)*
                    _ => None,
                }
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
    BookOpen => "lucide" / "book-open",
    ChevronDown => "lucide" / "chevron-down",
    Download => "lucide" / "download",
    Ellipsis => "lucide" / "ellipsis",
    ExternalLink => "lucide" / "external-link",
    Eye => "lucide" / "eye",
    Link => "lucide" / "link",
    Lock => "lucide" / "lock",
    PanelLeft => "lucide" / "panel-left",
    PanelRight => "lucide" / "panel-right",
    Pencil => "lucide" / "pencil",
    Tag => "lucide" / "tag",
    Undo => "lucide" / "undo-2",
    Upload => "lucide" / "upload",
    Pod => "plancia" / "pod",
    Deployment => "plancia" / "deployment",
    ReplicaSet => "plancia" / "replica-set",
    StatefulSet => "plancia" / "stateful-set",
    DaemonSet => "plancia" / "daemon-set",
    Job => "plancia" / "job",
    CronJob => "plancia" / "cron-job",
    OomKilled => "plancia" / "oom-killed",
    Star => "plancia" / "star",
    StarFilled => "plancia" / "star-filled",
    Clusters => "plancia" / "clusters",
}

impl Icon {
    pub fn handle(self) -> svg::Handle {
        svg::Handle::from_memory(self.bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_found_by_its_name_and_is_an_svg() {
        let mut names = std::collections::HashSet::new();
        for &icon in Icon::ALL {
            assert!(names.insert(icon.name()), "two icons share the name {}", icon.name());
            assert_eq!(Icon::by_name(icon.name()), Some(icon));
            let source = std::str::from_utf8(icon.bytes()).expect("utf-8");
            assert!(source.trim_start().starts_with("<svg"), "{}", icon.name());
            assert!(source.contains("viewBox=\"0 0 24 24\""), "{}", icon.name());
            assert!(source.contains("currentColor"), "{} should take the colour of its style", icon.name());
        }
        assert_eq!(Icon::by_name("no-such-icon"), None);
    }
}
