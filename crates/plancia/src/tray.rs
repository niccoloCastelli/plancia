//! The icon in the system tray, so that closing the window can leave
//! Plancia running: its watches, logs, shells, port-forwards and
//! automations go on, and the icon brings the window back.
//!
//! On Linux this is a StatusNotifierItem on the session's D-Bus (KDE,
//! GNOME with the AppIndicator extension that Ubuntu ships, Xfce, Cinnamon,
//! the bars of the tiling compositors). The menu is drawn by the desktop;
//! Plancia gives it two rows. A desktop without that protocol has no tray:
//! the app is told so, and closing the window then quits.
//!
//! On macOS it is an icon in the menu bar, with the same two rows in its
//! menu (`tray/macos.rs`). An app there goes on without a window anyway,
//! with its icon in the Dock, and a press on that icon brings the window
//! back as well.
//!
//! Other systems have no tray.

use iced::Subscription;

/// What the tray reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The icon is in the tray: closing the window can hide it.
    Ready,
    /// The desktop has no tray, or took it away; with the reason.
    Unavailable(String),
    /// The icon was pressed, or "Show Plancia" was chosen.
    Show,
    /// "Quit" was chosen.
    Quit,
}

/// Whether the tray can hold the app while its window is closed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    /// Not asked for, or not answered yet.
    #[default]
    Unknown,
    Ready,
    /// With the reason, for the settings dialog.
    Unavailable(String),
}

/// Whether this build has a tray at all.
pub const SUPPORTED: bool = cfg!(any(target_os = "linux", target_os = "macos"));

/// The setting, in the words of the system: macOS has a menu bar where
/// the others have a system tray.
pub const SETTING: &str = if cfg!(target_os = "macos") {
    "Keep running in the menu bar when the window is closed"
} else {
    "Keep running in the system tray when the window is closed"
};
/// What the setting says under its name.
pub const SETTING_HELP: &str = if cfg!(target_os = "macos") {
    "Watches, logs, shells, port-forwards and automations go on. Show Plancia or Quit from the icon in the menu bar; the Dock icon shows it too."
} else {
    "Watches, logs, shells, port-forwards and automations go on. Show Plancia or Quit from the tray icon."
};

/// The rows of the tray's menu.
pub const SHOW: &str = "Show Plancia";
pub const QUIT: &str = "Quit";

/// The tray's icon and what happens on it, for as long as the
/// subscription is kept: dropping it takes the icon away.
pub fn events() -> Subscription<Event> {
    #[cfg(target_os = "linux")]
    {
        Subscription::run(linux::events)
    }
    #[cfg(target_os = "macos")]
    {
        Subscription::run(menu_bar)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Subscription::none()
    }
}

#[cfg(target_os = "macos")]
mod macos;

/// The icon in the menu bar of macOS, for as long as the stream is kept.
#[cfg(target_os = "macos")]
fn menu_bar() -> impl iced::futures::Stream<Item = Event> {
    use iced::futures::channel::mpsc;
    use iced::futures::{SinkExt, StreamExt};

    iced::stream::channel(8, async move |mut output: mpsc::Sender<Event>| {
        let (sender, mut receiver) = mpsc::unbounded();
        let icon = crate::icon_rgba(plancia_ui::icon::MENU_BAR_ICON_SVG, macos::PIXELS)
            .and_then(|rgba| macos::png(&rgba, macos::PIXELS))
            .unwrap_or_default();
        // The icon leaves the menu bar when the subscription ends.
        let _guard = macos::install(icon, move |event| {
            let _ = sender.unbounded_send(event);
        });
        while let Some(event) = receiver.next().await {
            let _ = output.send(event).await;
        }
        std::future::pending::<()>().await
    })
}

#[cfg(target_os = "linux")]
mod linux {
    use iced::futures::channel::mpsc;
    use iced::futures::{SinkExt, Stream, StreamExt};
    use ksni::TrayMethods;
    use ksni::menu::{MenuItem, StandardItem};

    use super::{Event, QUIT, SHOW};

    /// The sizes the icon is offered in; a panel takes the nearest.
    const SIZES: [u32; 5] = [16, 22, 24, 32, 48];

    struct Tray {
        events: mpsc::UnboundedSender<Event>,
        icons: Vec<ksni::Icon>,
    }

    impl Tray {
        fn say(&self, event: Event) {
            let _ = self.events.unbounded_send(event);
        }
    }

    impl ksni::Tray for Tray {
        fn id(&self) -> String {
            "plancia".to_string()
        }

        fn title(&self) -> String {
            "Plancia".to_string()
        }

        /// The tray has a drawing of its own, made for a panel's few
        /// pixels, and gives it as pictures: the icon a package installs
        /// under Plancia's name is the application's, which is too fine
        /// there, so no name is given.
        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            self.icons.clone()
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip { title: "Plancia".to_string(), ..Default::default() }
        }

        fn activate(&mut self, _x: i32, _y: i32) {
            self.say(Event::Show);
        }

        fn menu(&self) -> Vec<MenuItem<Self>> {
            let row = |label: &str, event: Event| {
                MenuItem::Standard(StandardItem {
                    label: label.to_string(),
                    activate: Box::new(move |tray: &mut Self| tray.say(event.clone())),
                    ..Default::default()
                })
            };
            vec![row(SHOW, Event::Show), row(QUIT, Event::Quit)]
        }

        fn watcher_online(&self) {
            self.say(Event::Ready);
        }

        /// The desktop's tray went away: say so, and wait for it to come
        /// back (a shell that restarts does).
        fn watcher_offline(&self, _reason: ksni::OfflineReason) -> bool {
            self.say(Event::Unavailable("The system tray of this desktop went away.".to_string()));
            true
        }
    }

    /// The tray's icon as the tray wants it: ARGB, most significant
    /// byte first, not premultiplied.
    fn icon(side: u32) -> Option<ksni::Icon> {
        let rgba = crate::icon_rgba(plancia_ui::icon::TRAY_ICON_SVG, side)?;
        let data = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[3], p[0], p[1], p[2]]).collect();
        Some(ksni::Icon { width: side as i32, height: side as i32, data })
    }

    /// Removes the icon when the subscription ends.
    struct Guard(ksni::Handle<Tray>);

    impl Drop for Guard {
        fn drop(&mut self) {
            drop(self.0.shutdown());
        }
    }

    pub fn events() -> impl Stream<Item = Event> {
        iced::stream::channel(8, async move |mut output: mpsc::Sender<Event>| {
            let (sender, mut receiver) = mpsc::unbounded();
            let tray = Tray { events: sender, icons: SIZES.into_iter().filter_map(icon).collect() };
            let _guard = match tray.spawn().await {
                Ok(handle) => {
                    let _ = output.send(Event::Ready).await;
                    Guard(handle)
                }
                Err(error) => {
                    let why = match error {
                        ksni::Error::WontShow | ksni::Error::Watcher(_) => {
                            "This desktop has no system tray, so closing the window quits.".to_string()
                        }
                        other => {
                            format!("The system tray could not be reached ({other}), so closing the window quits.")
                        }
                    };
                    let _ = output.send(Event::Unavailable(why)).await;
                    // Nothing more will come; the subscription stays quiet.
                    return std::future::pending().await;
                }
            };
            while let Some(event) = receiver.next().await {
                let _ = output.send(event).await;
            }
            std::future::pending::<()>().await
        })
    }
}
