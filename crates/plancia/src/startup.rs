//! Telling the desktop that Plancia has started.
//!
//! A Wayland desktop that starts an app from its menu hands it a token
//! (`XDG_ACTIVATION_TOKEN`) and shows a busy pointer until the app gives
//! the token back with its first window, through the compositor's
//! `xdg_activation_v1`. GLib hands the token out whatever the menu entry
//! says about start-up notification, so not asking for one is not enough:
//! an app that never answers keeps the pointer busy until the desktop
//! gives up. iced opens its windows without a token, so Plancia answers
//! itself, on the window's own connection to the compositor.
//!
//! On X11 the menu entry says `StartupNotify=false` and nothing waits.

use std::sync::Mutex;

/// The token the desktop gave, from when the program started until the
/// first window used it.
static TOKEN: Mutex<Option<String>> = Mutex::new(None);

/// Take the token out of the environment. It is the desktop's word to
/// this process alone: the shells and commands Plancia starts later must
/// not inherit it.
pub fn take_token_from_environment() {
    for name in ["XDG_ACTIVATION_TOKEN", "DESKTOP_STARTUP_ID"] {
        let value = std::env::var(name).ok().filter(|value| !value.is_empty());
        // SAFETY: called at the start of `gui`, before iced starts any thread.
        unsafe { std::env::remove_var(name) };
        if name == "XDG_ACTIVATION_TOKEN"
            && let Some(token) = value
            && let Ok(mut held) = TOKEN.lock()
        {
            *held = Some(token);
        }
    }
}

/// Give the token back with this window, once: the desktop then knows
/// the app is up, stops the busy pointer and may bring the window to the
/// front. Does nothing without a token, or off Wayland.
pub fn window_opened(window: &dyn iced::window::Window) {
    let Some(token) = TOKEN.lock().ok().and_then(|mut held| held.take()) else { return };
    #[cfg(target_os = "linux")]
    if let Err(why) = wayland::activate(window, token) {
        crate::trace::mark(&format!("start-up token not given back ({why})"));
    } else {
        crate::trace::mark("start-up token given back");
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (window, token);
}

#[cfg(target_os = "linux")]
mod wayland {
    use iced::window::raw_window_handle::{RawDisplayHandle, RawWindowHandle};
    use wayland_client::backend::{Backend, ObjectId};
    use wayland_client::globals::{GlobalListContents, registry_queue_init};
    use wayland_client::protocol::wl_registry::WlRegistry;
    use wayland_client::protocol::wl_surface::WlSurface;
    use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
    use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

    /// Nothing is kept: the globals are listed once and one request is sent.
    struct Once;

    impl Dispatch<WlRegistry, GlobalListContents> for Once {
        fn event(
            _: &mut Self,
            _: &WlRegistry,
            _: <WlRegistry as Proxy>::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    delegate_noop!(Once: XdgActivationV1);

    pub fn activate(window: &dyn iced::window::Window, token: String) -> Result<(), String> {
        let display = window.display_handle().map_err(|err| err.to_string())?;
        let surface = window.window_handle().map_err(|err| err.to_string())?;
        let (RawDisplayHandle::Wayland(display), RawWindowHandle::Wayland(surface)) =
            (display.as_raw(), surface.as_raw())
        else {
            return Err("not a Wayland window".to_string());
        };
        // SAFETY: the pointers are the window's own display and surface,
        // alive for as long as the window this runs for; the connection
        // made here only borrows the display and does not close it.
        let connection =
            Connection::from_backend(unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) });
        // A queue of its own: the window's events stay on the window's.
        let (globals, queue) = registry_queue_init::<Once>(&connection).map_err(|err| err.to_string())?;
        let activation: XdgActivationV1 =
            globals.bind(&queue.handle(), 1..=1, ()).map_err(|err| format!("no xdg_activation_v1: {err}"))?;
        // SAFETY: as above; the surface is a `wl_surface` of that display.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }
            .map_err(|err| err.to_string())?;
        let surface = WlSurface::from_id(&connection, id).map_err(|err| err.to_string())?;
        activation.activate(token, &surface);
        activation.destroy();
        connection.flush().map_err(|err| err.to_string())
    }
}
