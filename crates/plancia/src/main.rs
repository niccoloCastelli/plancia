//! Plancia: a lightweight native Kubernetes desktop UI.
//!
//! This is the only crate where the Kubernetes logic (`plancia-core`) and
//! the widgets (`plancia-ui`) meet.

mod access;
mod access_view;
mod app;
mod argo;
mod argo_view;
mod assist;
mod attach;
mod automations;
mod automations_view;
mod browser;
mod browser_view;
mod cli;
mod clusters;
mod create;
mod create_view;
mod devtools;
mod dock;
mod dock_view;
mod files;
mod files_view;
mod fleet;
mod fleet_view;
mod forwards;
mod forwards_view;
mod grid;
mod helm;
mod helm_install_view;
mod helm_run_view;
mod helm_view;
mod icons;
mod keys;
mod overview;
mod overview_view;
mod palette;
mod pins;
mod pods;
mod protect;
mod runner;
mod secret_view;
mod section;
mod shell;
mod sidebar;
mod sorting;
mod startup;
mod trace;
mod traffic;
mod traffic_view;
mod tray;
mod view;
mod views;
mod views_view;
mod watch;

#[cfg(test)]
mod shell_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod zoom_tests;

use std::process::ExitCode;

use app::App;

fn main() -> ExitCode {
    trace::start();
    let command = cli::parse(std::env::args().skip(1));
    // Everything but the help and the version may log in to a cluster,
    // with a command that only the shell's PATH finds.
    if !matches!(command, Ok(cli::Command::Help | cli::Command::Version) | Err(_)) {
        plancia_core::shell_env::start();
    }
    match command {
        Ok(cli::Command::Help) => {
            print!("{}", cli::USAGE);
            ExitCode::SUCCESS
        }
        Ok(cli::Command::Version) => {
            println!("plancia {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Ok(cli::Command::Check { context, list_only, resources }) => cli::check(context, list_only, resources),
        Ok(cli::Command::Attach { context, namespace, pod, container }) => {
            attach::run(&context, namespace.as_deref(), &pod, &container)
        }
        Ok(cli::Command::NodeShell { context, node }) => attach::run_on_node(&context, &node),
        Ok(cli::Command::RunPlan { file }) => runner::run(&file),
        Ok(cli::Command::Gui { context }) => match gui(context) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("plancia: {err}");
                ExitCode::FAILURE
            }
        },
        Err(message) => {
            eprintln!("plancia: {message}\n\n{}", cli::USAGE);
            ExitCode::from(2)
        }
    }
}

fn gui(open_context: Option<String>) -> iced::Result {
    prefer_vulkan();
    frugal_runtime();
    startup::take_token_from_environment();
    // The settings decide whether the window has desktop decorations, so
    // they are read here, before the window exists. It is one small file.
    let settings_path = plancia_core::settings::default_path();
    let loaded = settings_path.as_deref().map(plancia_core::Settings::load).unwrap_or_default();
    let custom_title_bar = loaded.settings.title_bar.is_custom();
    // iced opens a window at its size times the scale factor. The zoom is
    // not to make the window larger on screen, only what is in it.
    let zoom = plancia_ui::zoom::factor(loaded.settings.zoom);
    let size = devtools::window_size().unwrap_or(iced::Size::new(1200.0, 800.0));
    let window = iced::window::Settings {
        size: iced::Size::new(size.width / zoom, size.height / zoom),
        min_size: Some(iced::Size::new(720.0, 480.0)),
        decorations: !custom_title_bar,
        icon: window_icon(),
        // Closing the window is the app's to decide: it may stay in the
        // system tray.
        exit_on_close_request: false,
        #[cfg(target_os = "linux")]
        platform_specific: iced::window::settings::PlatformSpecific {
            application_id: "plancia".into(),
            ..Default::default()
        },
        ..Default::default()
    };
    let boot = move || {
        let (mut app, start) = App::with_settings(
            open_context.clone(),
            loaded.settings.clone(),
            settings_path.clone(),
            loaded.warning.clone(),
        );
        let open = app.open_window(window.clone());
        (app, iced::Task::batch([open, start]))
    };
    // A daemon, not an application: it goes on without a window, which
    // is what staying in the system tray needs.
    let app = iced::daemon(boot, App::update, view)
        .title(|app: &App, _window| app.window_title())
        .theme(|app: &App, _window| app.iced_theme())
        .scale_factor(|app: &App, _window| app.scale_factor())
        .subscription(App::subscription)
        .default_font(plancia_ui::font::UI);
    plancia_ui::font::files().fold(app, |app, bytes| app.font(bytes)).run()
}

/// The one window of the app.
fn view(app: &App, _window: iced::window::Id) -> iced::Element<'_, app::Message> {
    devtools::probe(app.view())
}

/// An icon as straight RGBA at `side` pixels, rasterised from its SVG.
/// `None` if that fails.
pub(crate) fn icon_rgba(svg: &[u8], side: u32) -> Option<Vec<u8>> {
    let tree = resvg::usvg::Tree::from_data(svg, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side)?;
    let scale = side as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // The pixmap is premultiplied; the window and the tray want straight alpha.
    let rgba = pixmap.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    Some(rgba.collect())
}

/// The application icon for the window and the taskbar. `None` if it
/// cannot be drawn, which leaves the desktop's default.
fn window_icon() -> Option<iced::window::Icon> {
    const SIDE: u32 = 128;
    iced::window::icon::from_rgba(icon_rgba(plancia_ui::icon::APP_ICON_SVG, SIDE)?, SIDE, SIDE).ok()
}

/// Keep the memory of a many-core machine in hand. The async runtime
/// starts a worker for every core, and the C library gives every thread
/// that allocates a pool of its own, which it does not hand back: on 32
/// cores that is several megabytes of nothing. Talking to a few clusters
/// needs neither, so the workers are capped at eight and the pools at
/// two. `TOKIO_WORKER_THREADS` still overrides the first.
fn frugal_runtime() {
    const WORKERS: usize = 8;
    let cores = std::thread::available_parallelism().map_or(WORKERS, usize::from);
    if std::env::var_os("TOKIO_WORKER_THREADS").is_none() && cores > WORKERS {
        // SAFETY: called at the start of `gui`, before iced starts any thread.
        unsafe { std::env::set_var("TOKIO_WORKER_THREADS", WORKERS.to_string()) };
    }
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: `mallopt` only sets a limit of the allocator; nothing else
    // runs yet.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
    }
}

/// wgpu's default is every backend, and on Linux bringing up EGL next to
/// Vulkan costs about 150 ms before the first frame, so use Vulkan alone
/// when a driver for it is installed. `WGPU_BACKEND` still overrides.
/// (Measured in the mdedit project, which shares this stack.)
fn prefer_vulkan() {
    if !cfg!(target_os = "linux") || std::env::var_os("WGPU_BACKEND").is_some() {
        return;
    }
    let has_icd = ["/usr/share/vulkan/icd.d", "/etc/vulkan/icd.d"]
        .iter()
        .any(|d| std::fs::read_dir(d).is_ok_and(|mut e| e.next().is_some()));
    if has_icd {
        // SAFETY: called at the start of `gui`, before iced starts any thread.
        unsafe { std::env::set_var("WGPU_BACKEND", "vulkan") };
    }
}
