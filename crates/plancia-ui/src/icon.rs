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
    Settings => "lucide" / "settings",
    Check => "lucide" / "check",
    Copy => "lucide" / "copy",
    ClipboardPaste => "lucide" / "clipboard-paste",
    TextSelect => "lucide" / "text-select",
    Eraser => "lucide" / "eraser",
    BookOpen => "lucide" / "book-open",
    ChevronDown => "lucide" / "chevron-down",
    ChevronUp => "lucide" / "chevron-up",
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
    Activity => "lucide" / "activity",
    ArrowLeft => "lucide" / "arrow-left",
    ArrowRight => "lucide" / "arrow-right",
    ArrowUpDown => "lucide" / "arrow-up-down",
    Ban => "lucide" / "ban",
    Boxes => "lucide" / "boxes",
    Braces => "lucide" / "braces",
    Bug => "lucide" / "bug",
    Cable => "lucide" / "cable",
    ChartLine => "lucide" / "chart-line",
    ChevronsUpDown => "lucide" / "chevrons-up-down",
    CircleHelp => "lucide" / "circle-help",
    Clock => "lucide" / "clock",
    Columns3 => "lucide" / "columns-3",
    Container => "lucide" / "container",
    Cpu => "lucide" / "cpu",
    Cylinder => "lucide" / "cylinder",
    Database => "lucide" / "database",
    DoorOpen => "lucide" / "door-open",
    EyeOff => "lucide" / "eye-off",
    FileCog => "lucide" / "file-cog",
    Gauge => "lucide" / "gauge",
    HardDriveDownload => "lucide" / "hard-drive-download",
    HardDrive => "lucide" / "hard-drive",
    HeartPulse => "lucide" / "heart-pulse",
    History => "lucide" / "history",
    IdCard => "lucide" / "id-card",
    KeyRound => "lucide" / "key-round",
    Keyboard => "lucide" / "keyboard",
    Layers => "lucide" / "layers",
    LayoutDashboard => "lucide" / "layout-dashboard",
    ListFilter => "lucide" / "list-filter",
    LoaderCircle => "lucide" / "loader-circle",
    MemoryStick => "lucide" / "memory-stick",
    Network => "lucide" / "network",
    Package => "lucide" / "package",
    Pause => "lucide" / "pause",
    Pin => "lucide" / "pin",
    Play => "lucide" / "play",
    PlugZap => "lucide" / "plug-zap",
    Plug => "lucide" / "plug",
    Puzzle => "lucide" / "puzzle",
    RefreshCcwDot => "lucide" / "refresh-ccw-dot",
    RotateCw => "lucide" / "rotate-cw",
    Route => "lucide" / "route",
    Ruler => "lucide" / "ruler",
    Save => "lucide" / "save",
    Scaling => "lucide" / "scaling",
    ScrollText => "lucide" / "scroll-text",
    Server => "lucide" / "server",
    Shield => "lucide" / "shield",
    ShipWheel => "lucide" / "ship-wheel",
    SquareDashed => "lucide" / "square-dashed",
    Square => "lucide" / "square",
    Terminal => "lucide" / "terminal",
    Trash2 => "lucide" / "trash-2",
    Unplug => "lucide" / "unplug",
    UserRoundCog => "lucide" / "user-round-cog",
    UserRoundCheck => "lucide" / "user-round-check",
    Waypoints => "lucide" / "waypoints",
    Workflow => "lucide" / "workflow",
    LayoutGrid => "lucide" / "layout-grid",
    Import => "lucide" / "import",
    LogOut => "lucide" / "log-out",
    ShieldCheck => "lucide" / "shield-check",
    ListOrdered => "lucide" / "list-ordered",
    Cog => "lucide" / "cog",
    Timer => "lucide" / "timer",
    Webhook => "lucide" / "webhook",
    Signpost => "lucide" / "signpost",
    Component => "lucide" / "component",
    Box => "lucide" / "box",
    Pod => "plancia" / "pod",
    Deployment => "plancia" / "deployment",
    ReplicaSet => "plancia" / "replica-set",
    StatefulSet => "plancia" / "stateful-set",
    DaemonSet => "plancia" / "daemon-set",
    Job => "plancia" / "job",
    CronJob => "plancia" / "cron-job",
    OomKilled => "plancia" / "oom-killed",
    Drain => "plancia" / "drain",
    Star => "lucide" / "star",
    StarFilled => "plancia" / "star-filled",
    WindowRestore => "plancia" / "window-restore",
    ZoomIn => "lucide" / "zoom-in",
    ZoomOut => "lucide" / "zoom-out",
    ZoomReset => "plancia" / "zoom-reset",
    // The kinds of Flux, cert-manager, the Gateway API and KEDA.
    Waves => "lucide" / "waves",
    GitBranch => "lucide" / "git-branch",
    Library => "lucide" / "library",
    FileStack => "lucide" / "file-stack",
    FileX => "lucide" / "file-x",
    // A template: the saved and starter templates of Create resource.
    LayoutTemplate => "lucide" / "layout-template",
    // Open a file from this computer.
    FolderOpen => "lucide" / "folder-open",
    Archive => "lucide" / "archive",
    Blocks => "lucide" / "blocks",
    PackageSearch => "lucide" / "package-search",
    Bell => "lucide" / "bell",
    Send => "lucide" / "send",
    Award => "lucide" / "award",
    FileBadge => "lucide" / "file-badge",
    ClipboardList => "lucide" / "clipboard-list",
    Flag => "lucide" / "flag",
    Stamp => "lucide" / "stamp",
    // The routes of the Gateway API use `split`; the file named `route`
    // is the icon of Endpoints and EndpointSlices.
    Split => "lucide" / "split",
    // One path from where traffic enters to where it lands: the Traffic
    // paths view, and nothing else.
    Spline => "lucide" / "spline",
    Ticket => "lucide" / "ticket",
    KeySquare => "lucide" / "key-square",
    CalendarSync => "lucide" / "calendar-sync",
    Gateway => "plancia" / "gateway",
    // What the user kept: a saved view or search, and taking a pin off.
    Bookmark => "lucide" / "bookmark",
    PinOff => "lucide" / "pin-off",
    // The files of a container.
    Folder => "lucide" / "folder",
    File => "lucide" / "file",
    CornerLeftUp => "lucide" / "corner-left-up",
    FolderUp => "lucide" / "folder-up",
}

impl Icon {
    pub fn handle(self) -> svg::Handle {
        svg::Handle::from_memory(self.bytes())
    }
}

/// The Plancia mark, 16 px: a hexagon outline with an ember compass needle.
/// One file for dark grounds and one for light; unlike the icons it has
/// its own colours.
pub fn mark(on_light: bool) -> svg::Handle {
    svg::Handle::from_memory(if on_light {
        include_bytes!("../../../assets/logo/plancia-mark-16-on-light.svg").as_slice()
    } else {
        include_bytes!("../../../assets/logo/plancia-mark-16.svg").as_slice()
    })
}

/// The application icon as SVG source, to be rasterised for the window.
pub const APP_ICON_SVG: &[u8] = include_bytes!("../../../assets/logo/plancia-app-icon-linux.svg");

/// The icon for the system tray as SVG source: the same mark drawn for
/// 16 to 32 pixels, with a larger needle and no facets.
pub const TRAY_ICON_SVG: &[u8] = include_bytes!("../../../assets/logo/plancia-tray-icon.svg");

/// The icon for the menu bar of macOS as SVG source: the tray's mark in
/// one ink, a template that macOS colours itself.
pub const MENU_BAR_ICON_SVG: &[u8] = include_bytes!("../../../assets/logo/plancia-menu-bar-icon.svg");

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
