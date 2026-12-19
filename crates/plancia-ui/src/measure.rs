//! How wide a piece of text is, and cutting it to fit. iced cannot end a
//! text with an ellipsis by itself, so whoever knows how much room a label
//! has cuts it here and shows the whole text in a tooltip.

use iced::advanced::text::{self, Paragraph as _};
use iced::{Font, Pixels, Size};

type Paragraph = <iced::Renderer as text::Renderer>::Paragraph;

/// The width of `content` on one line, in pixels.
pub fn width(content: &str, size: f32, font: Font) -> f32 {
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
    cut(content, room, |candidate| width(candidate, size, font))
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
}
