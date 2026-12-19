//! How wide a piece of text is, and cutting it to fit. iced cannot end a
//! text with an ellipsis by itself, so whoever knows how much room a label
//! has cuts it here and shows the whole text in a tooltip.
//!
//! Shaping text costs time and a view is built on every frame, so what
//! was measured is remembered: a view that shows the same labels in the
//! same room measures nothing. The memory is dropped when a font is
//! loaded, since widths may change with it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use iced::advanced::text::{self, Paragraph as _};
use iced::{Font, Pixels, Size};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

/// What was measured so far, for the fonts loaded at the time.
#[derive(Default)]
struct Memory {
    fonts: Option<iced::advanced::graphics::text::Version>,
    widths: HashMap<(String, Font, u32), f32>,
    fits: HashMap<(String, Font, u32, u32), (String, bool)>,
}

/// More entries than this and the memory starts again: dragging an edge
/// asks for a new fit at every pixel.
const MEMORY_LIMIT: usize = 4096;

thread_local! {
    static MEMORY: RefCell<Memory> = RefCell::default();
    static SHAPED: Cell<usize> = const { Cell::new(0) };
}

/// How many times text was shaped on this thread: a view that finds
/// everything in the memory leaves it unchanged.
pub fn shaped() -> usize {
    SHAPED.with(Cell::get)
}

/// Run `use_memory` on the memory, emptied first if a font was loaded
/// since it was filled or if it has grown too large.
fn with_memory<T>(use_memory: impl FnOnce(&mut Memory) -> T) -> T {
    let fonts = iced::advanced::graphics::text::font_system().read().ok().map(|system| system.version());
    MEMORY.with_borrow_mut(|memory| {
        if memory.fonts != fonts || memory.widths.len() + memory.fits.len() > MEMORY_LIMIT {
            *memory = Memory { fonts, ..Memory::default() };
        }
        use_memory(memory)
    })
}

/// The width of `content` on one line, in pixels.
pub fn width(content: &str, size: f32, font: Font) -> f32 {
    let key = (content.to_string(), font, size.to_bits());
    if let Some(known) = with_memory(|memory| memory.widths.get(&key).copied()) {
        return known;
    }
    let measured = shape(content, size, font);
    with_memory(|memory| memory.widths.insert(key, measured));
    measured
}

fn shape(content: &str, size: f32, font: Font) -> f32 {
    SHAPED.with(|shaped| shaped.set(shaped.get() + 1));
    Paragraph::with_text(text::Text {
        content,
        bounds: Size::INFINITE,
        size: Pixels(size),
        line_height: text::LineHeight::default(),
        font,
        align_x: text::Alignment::Default,
        align_y: iced::alignment::Vertical::Top,
        shaping: text::Shaping::Advanced,
        wrapping: text::Wrapping::None,
    })
    .min_width()
}

/// `content` as it fits in `room` pixels: whole, or cut and ended with an
/// ellipsis. The flag says it was cut.
pub fn fit(content: &str, size: f32, font: Font, room: f32) -> (String, bool) {
    let key = (content.to_string(), font, size.to_bits(), room.to_bits());
    if let Some(known) = with_memory(|memory| memory.fits.get(&key).cloned()) {
        return known;
    }
    // The candidates tried on the way are not worth remembering.
    let fitted = cut(content, room, |candidate| shape(candidate, size, font));
    with_memory(|memory| memory.fits.insert(key, fitted.clone()));
    fitted
}

/// [`fit`] with the measuring passed in.
fn cut(content: &str, room: f32, measure: impl Fn(&str) -> f32) -> (String, bool) {
    if measure(content) <= room {
        return (content.to_string(), false);
    }
    let letters: Vec<char> = content.chars().collect();
    let shown = |kept: usize| {
        let head: String = letters[..kept].iter().collect();
        format!("{}\u{2026}", head.trim_end())
    };
    // The most letters that still fit with the ellipsis after them.
    let (mut fits, mut too_long) = (0, letters.len());
    while fits + 1 < too_long {
        let middle = (fits + too_long) / 2;
        if measure(&shown(middle)) <= room {
            fits = middle;
        } else {
            too_long = middle;
        }
    }
    (shown(fits), true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seven pixels a letter.
    fn fixed(content: &str) -> f32 {
        content.chars().count() as f32 * 7.0
    }

    #[test]
    fn text_that_fits_is_left_whole() {
        assert_eq!(cut("Pods", 28.0, fixed), ("Pods".to_string(), false));
        assert_eq!(cut("", 0.0, fixed), (String::new(), false));
    }

    #[test]
    fn longer_text_is_cut_to_the_most_that_fits_with_the_ellipsis() {
        // Room for ten letters: nine and the ellipsis.
        let (shown, was_cut) = cut("CustomResourceDefinitions", 70.0, fixed);
        assert!(was_cut);
        assert_eq!(shown, "CustomRes\u{2026}");
        assert!(fixed(&shown) <= 70.0);
        // A space before the cut is dropped.
        assert_eq!(cut("Horizontal Pod Autoscalers", 84.0, fixed).0, "Horizontal\u{2026}");
        // No room at all still says something was there.
        assert_eq!(cut("Pods", 3.0, fixed), ("\u{2026}".to_string(), true));
    }

    #[test]
    fn real_text_is_measured() {
        let narrow = width("ill", 13.0, Font::DEFAULT);
        let wide = width("MMMMMMMMMM", 13.0, Font::DEFAULT);
        assert!(narrow > 0.0 && wide > narrow, "{narrow} {wide}");
        let (shown, was_cut) = fit("MMMMMMMMMM", 13.0, Font::DEFAULT, wide / 2.0);
        assert!(was_cut && shown.ends_with('\u{2026}'));
        assert!(width(&shown, 13.0, Font::DEFAULT) <= wide / 2.0);
    }

    #[test]
    fn what_was_measured_is_not_measured_again() {
        let label = "A label nobody else measures";
        let first = (width(label, 13.0, Font::DEFAULT), fit(label, 13.0, Font::DEFAULT, 40.0));
        let before = shaped();
        for _ in 0..10 {
            assert_eq!((width(label, 13.0, Font::DEFAULT), fit(label, 13.0, Font::DEFAULT, 40.0)), first);
        }
        assert_eq!(shaped(), before, "the second time comes from the memory");
        // Another room, size or font is another question.
        let _ = fit(label, 13.0, Font::DEFAULT, 41.0);
        let _ = width(label, 14.0, Font::DEFAULT);
        assert!(shaped() > before);
    }
}
