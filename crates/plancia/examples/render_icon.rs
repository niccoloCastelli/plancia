//! Draws an SVG as a square PNG: the application icon in the sizes a
//! package wants.
//!
//! ```text
//! cargo run -p plancia --example render_icon -- <file.svg> <side in pixels> <file.png>
//! ```

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [svg, side, png] = args.as_slice() else {
        eprintln!("usage: render_icon <file.svg> <side in pixels> <file.png>");
        return ExitCode::from(2);
    };
    match render(svg, side, png) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("render_icon: {error}");
            ExitCode::FAILURE
        }
    }
}

fn render(svg: &str, side: &str, png: &str) -> Result<(), String> {
    let side: u32 = side.parse().map_err(|_| format!("{side} is not a number of pixels"))?;
    let data = std::fs::read(svg).map_err(|err| format!("{svg}: {err}"))?;
    let tree =
        resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).map_err(|err| format!("{svg}: {err}"))?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(side, side).ok_or("the side must be more than 0")?;
    let scale = side as f32 / tree.size().width().max(tree.size().height());
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap.save_png(png).map_err(|err| format!("{png}: {err}"))
}
