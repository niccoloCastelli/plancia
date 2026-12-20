//! Plancia: a lightweight native Kubernetes desktop UI.
//!
//! This is the only crate where the Kubernetes logic (`plancia-core`) and
//! the widgets (`plancia-ui`) meet.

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
mod devtools;
mod dock;
mod dock_view;
mod helm;
mod helm_view;
mod icons;
mod keys;
mod overview;
mod overview_view;
mod pods;
mod runner;
mod section;
mod shell;
mod sidebar;
mod trace;
mod view;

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
    match cli::parse(std::env::args().skip(1)) {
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
    // The settings decide whether the window has desktop decorations, so
    // they are read here, before the window exists. It is one small file.
    let settings_path = plancia_core::settings::default_path();
    let loaded = settings_path.as_deref().map(plancia_core::Settings::load).unwrap_or_default();
    let custom_title_bar = loaded.settings.title_bar.is_custom();
    // iced opens a window at its size times the scale factor. The zoom is
    // not to make the window larger on screen, only what is in it.
    let zoom = plancia_ui::zoom::factor(loaded.settings.zoom);
    let size = devtools::window_size().unwrap_or(iced::Size::new(1200.0, 800.0));
    let boot = move || {
        App::with_settings(open_context.clone(), loaded.settings.clone(), settings_path.clone(), loaded.warning.clone())
    };
    let app = iced::application(boot, App::update, App::view)
        .title(App::window_title)
        .theme(App::iced_theme)
        .scale_factor(App::scale_factor)
        .subscription(App::subscription)
        .default_font(plancia_ui::font::UI)
        .window(iced::window::Settings {
            size: iced::Size::new(size.width / zoom, size.height / zoom),
            min_size: Some(iced::Size::new(720.0, 480.0)),
            decorations: !custom_title_bar,
            icon: window_icon(),
            #[cfg(target_os = "linux")]
            platform_specific: iced::window::settings::PlatformSpecific {
                application_id: "plancia".into(),
                ..Default::default()
            },
            ..Default::default()
        });
    plancia_ui::font::files().fold(app, |app, bytes| app.font(bytes)).run()
}

/// The application icon for the window and the taskbar, rasterised from
/// its SVG. `None` if that fails, which leaves the desktop's default.
fn window_icon() -> Option<iced::window::Icon> {
    const SIDE: u32 = 128;
    let tree = resvg::usvg::Tree::from_data(plancia_ui::icon::APP_ICON_SVG, &resvg::usvg::Options::default()).ok()?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(SIDE, SIDE)?;
    let scale = SIDE as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // The pixmap is premultiplied; the window wants straight alpha.
    let rgba = pixmap.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    iced::window::icon::from_rgba(rgba.collect(), SIDE, SIDE).ok()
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
