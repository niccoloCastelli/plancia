//! Development aid, compiled in only with the `screenshot` feature:
//! `PLANCIA_SCREENSHOT=<file.png>` saves a picture of the window shortly
//! after the first cluster tab has settled (connected and namespaces
//! loaded, or failed), then exits. Without the feature this does nothing.

use iced::Task;

use crate::app::Message;

#[cfg(feature = "screenshot")]
#[derive(Debug, Clone)]
pub enum Msg {
    Capture,
    Captured(iced::window::Screenshot),
}

/// Called when a cluster tab has finished loading, one way or the other.
pub fn settled() -> Task<Message> {
    #[cfg(feature = "screenshot")]
    if std::env::var_os("PLANCIA_SCREENSHOT").is_some() {
        // Let the settled state reach the screen before capturing it.
        return Task::perform(tokio::time::sleep(std::time::Duration::from_millis(600)), |()| {
            Message::Dev(Msg::Capture)
        });
    }
    Task::none()
}

#[cfg(feature = "screenshot")]
pub fn update(msg: Msg) -> Task<Message> {
    match msg {
        Msg::Capture => {
            iced::window::latest().and_then(iced::window::screenshot).map(|shot| Message::Dev(Msg::Captured(shot)))
        }
        Msg::Captured(shot) => {
            if let Some(path) = std::env::var_os("PLANCIA_SCREENSHOT") {
                match save(&shot, std::path::Path::new(&path)) {
                    Ok(()) => eprintln!("screenshot: {}x{} saved", shot.size.width, shot.size.height),
                    Err(err) => eprintln!("screenshot: {err}"),
                }
            }
            iced::exit()
        }
    }
}

#[cfg(feature = "screenshot")]
fn save(shot: &iced::window::Screenshot, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::io::BufWriter::new(std::fs::File::create(path)?);
    let mut encoder = png::Encoder::new(file, shot.size.width, shot.size.height);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&shot.rgba)?;
    writer.finish()?;
    Ok(())
}
