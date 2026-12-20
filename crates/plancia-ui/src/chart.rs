//! Instruments: the gauge that shows usage against capacity with the
//! request and the limit marked on its scale, and the sparkline that
//! shows how a reading went over time. Both are drawn on a canvas.

use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::widget::text::Wrapping;
use iced::widget::{Space, column, row, text};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, mouse};

use crate::font;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;

/// The height of a gauge's track, of the scale under it, and of the
/// labels of its marks.
const TRACK: f32 = 8.0;
const SCALE: f32 = 5.0;
const MARK_LABEL: f32 = 11.0;

/// A mark on a gauge's scale: where it is, as a share of capacity, and
/// what it says ("req 2").
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub at: f32,
    pub label: String,
}

/// What a gauge shows. Every share is of capacity: 1.0 is all of it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Gauge {
    /// What is measured: "CPU", "Memory".
    pub label: String,
    /// The reading in words: "1.2 of 4 cores".
    pub reading: String,
    /// What is in use; `None` when it is not known, which leaves the
    /// track empty.
    pub usage: Option<f32>,
    pub request: Option<Mark>,
    pub limit: Option<Mark>,
}

impl Gauge {
    /// The colour of the fill. With a request or a limit it says what
    /// usage has crossed: `success` below the request, `warning` between
    /// request and limit, `danger` past the limit. Without either it is
    /// `success` to 80 % of capacity, `warning` to 95 %, then `danger`.
    pub fn fill(&self) -> T {
        let usage = self.usage.unwrap_or(0.0);
        match (&self.request, &self.limit) {
            (None, None) if usage >= 0.95 => T::Danger,
            (None, None) if usage >= 0.8 => T::Warning,
            (None, None) => T::Success,
            (_, Some(limit)) if usage > limit.at => T::Danger,
            (Some(request), _) if usage > request.at => T::Warning,
            (None, Some(_)) if usage >= 0.8 => T::Warning,
            _ => T::Success,
        }
    }
}

struct GaugeProgram<'a> {
    theme: &'a Theme,
    gauge: Gauge,
}

impl<M> canvas::Program<M> for GaugeProgram<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (theme, gauge, width) = (self.theme, &self.gauge, bounds.width);
        let line = |token: T, width: f32| Stroke::default().with_color(theme.color(token)).with_width(width);
        // The track, with its fill.
        let track = Path::rounded_rectangle(Point::ORIGIN, Size::new(width, TRACK), 2.0.into());
        frame.fill(&track, theme.color(T::NeutralSoft));
        if let Some(usage) = gauge.usage {
            let filled = (usage.clamp(0.0, 1.0) * width).max(if usage > 0.0 { 2.0 } else { 0.0 });
            let fill = Path::rounded_rectangle(Point::ORIGIN, Size::new(filled, TRACK), 2.0.into());
            frame.fill(&fill, theme.color(gauge.fill()));
        }
        frame.stroke(&track, line(T::Border, 1.0));
        // The scale: a tick every tenth.
        for tenth in 0..=10 {
            let x = (tenth as f32 / 10.0 * width).clamp(0.5, width - 0.5);
            let tick = Path::line(Point::new(x, TRACK + 2.0), Point::new(x, TRACK + 2.0 + SCALE));
            frame.stroke(&tick, line(T::BorderStrong, 1.0));
        }
        // The request and the limit cross the track and are named under
        // the scale. One past the end of the scale sits at its end.
        let marks = [(&gauge.request, T::TextSecondary), (&gauge.limit, T::Text)];
        let mut taken: Option<(f32, f32)> = None;
        for (mark, token) in marks {
            let Some(mark) = mark else { continue };
            let x = (mark.at.clamp(0.0, 1.0) * width).clamp(1.0, width - 1.0);
            let tick = Path::line(Point::new(x, -2.0), Point::new(x, TRACK + 2.0 + SCALE));
            frame.stroke(&tick, line(token, 1.5));
            // Labels stay inside the gauge and clear of each other.
            let label_width = mark.label.chars().count() as f32 * MARK_LABEL * 0.55;
            let mut left = (x - label_width / 2.0).clamp(0.0, (width - label_width).max(0.0));
            if let Some((from, to)) = taken
                && left < to + 6.0
                && left + label_width > from
            {
                left = (to + 6.0).min((width - label_width).max(0.0));
            }
            taken = Some((left, left + label_width));
            frame.fill_text(Text {
                content: mark.label.clone(),
                position: Point::new(left, TRACK + 2.0 + SCALE + 2.0),
                color: theme.color(T::TextMuted),
                size: MARK_LABEL.into(),
                font: font::UI,
                ..Text::default()
            });
        }
        vec![frame.into_geometry()]
    }
}

/// A gauge: its label and reading, the track with its scale, and the
/// request and limit marked on it.
pub fn gauge<'a, M: 'a>(theme: &'a Theme, gauge: Gauge) -> Element<'a, M> {
    let caption = row![
        text(gauge.label.clone()).size(UI).font(font::UI_MEDIUM).color(theme.color(T::TextSecondary)),
        Space::new().width(Length::Fill),
        text(gauge.reading.clone()).size(MONO).font(font::MONO).color(theme.color(T::Text)).wrapping(Wrapping::None),
    ]
    .align_y(Alignment::Center);
    let marked = gauge.request.is_some() || gauge.limit.is_some();
    let height = TRACK + 2.0 + SCALE + if marked { 2.0 + MARK_LABEL + 4.0 } else { 0.0 };
    // Room above the track for the marks that cross it.
    let instrument = iced::widget::canvas(GaugeProgram { theme, gauge }).width(Length::Fill).height(height);
    column![caption, Space::new().height(2), instrument].spacing(4).into()
}

struct SparkProgram<'a> {
    theme: &'a Theme,
    values: Vec<f32>,
    /// The top of the chart: capacity, when the readings have one.
    ceiling: Option<f32>,
}

impl<M> canvas::Program<M> for SparkProgram<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (width, height) = (bounds.width, bounds.height);
        let base = Path::line(Point::new(0.0, height - 0.5), Point::new(width, height - 0.5));
        frame.stroke(&base, Stroke::default().with_color(self.theme.color(T::Border)).with_width(1.0));
        let points = spark_points(&self.values, self.ceiling, width, height - 2.0);
        if let [first, rest @ ..] = points.as_slice()
            && !rest.is_empty()
        {
            let line = Path::new(|path| {
                path.move_to(Point::new(first.0, first.1 + 1.0));
                for (x, y) in rest {
                    path.line_to(Point::new(*x, *y + 1.0));
                }
            });
            frame.stroke(&line, Stroke::default().with_color(self.theme.color(T::Info)).with_width(1.5));
        }
        vec![frame.into_geometry()]
    }
}

/// Where the readings of a sparkline fall in a chart `width` by `height`:
/// evenly spaced, the latest at the right edge, zero at the bottom and
/// the ceiling (or the largest reading) at the top.
pub fn spark_points(values: &[f32], ceiling: Option<f32>, width: f32, height: f32) -> Vec<(f32, f32)> {
    let top = ceiling.unwrap_or(0.0).max(values.iter().copied().fold(0.0, f32::max)).max(f32::MIN_POSITIVE);
    let step = if values.len() > 1 { width / (values.len() - 1) as f32 } else { 0.0 };
    values
        .iter()
        .enumerate()
        .map(|(at, value)| (at as f32 * step, height - (value / top).clamp(0.0, 1.0) * height))
        .collect()
}

/// A sparkline of `values`, oldest first, `height` pixels tall. With fewer
/// than two readings only its baseline shows.
pub fn sparkline<'a, M: 'a>(theme: &'a Theme, values: Vec<f32>, ceiling: Option<f32>, height: f32) -> Element<'a, M> {
    iced::widget::canvas(SparkProgram { theme, values, ceiling }).width(Length::Fill).height(height).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gauge(usage: f32, request: Option<f32>, limit: Option<f32>) -> Gauge {
        let mark = |at: f32| Mark { at, label: String::new() };
        Gauge { usage: Some(usage), request: request.map(mark), limit: limit.map(mark), ..Gauge::default() }
    }

    #[test]
    fn the_fill_says_what_usage_has_crossed() {
        // With marks: under the request, between request and limit, past the limit.
        assert_eq!(gauge(0.2, Some(0.5), Some(0.8)).fill(), T::Success);
        assert_eq!(gauge(0.6, Some(0.5), Some(0.8)).fill(), T::Warning);
        assert_eq!(gauge(0.9, Some(0.5), Some(0.8)).fill(), T::Danger);
        assert_eq!(gauge(0.9, Some(0.5), None).fill(), T::Warning);
        // Without: by how full it is.
        assert_eq!(gauge(0.5, None, None).fill(), T::Success);
        assert_eq!(gauge(0.85, None, None).fill(), T::Warning);
        assert_eq!(gauge(0.97, None, None).fill(), T::Danger);
        assert_eq!(Gauge::default().fill(), T::Success, "nothing known, nothing wrong");
    }

    #[test]
    fn a_sparkline_spreads_its_readings_over_the_chart() {
        let points = spark_points(&[0.0, 50.0, 100.0], None, 200.0, 40.0);
        assert_eq!(points, [(0.0, 40.0), (100.0, 20.0), (200.0, 0.0)]);
        // Against a ceiling the readings keep their share of it.
        assert_eq!(spark_points(&[50.0, 50.0], Some(200.0), 100.0, 40.0), [(0.0, 30.0), (100.0, 30.0)]);
        assert_eq!(spark_points(&[], None, 100.0, 40.0), []);
        assert_eq!(spark_points(&[0.0], None, 100.0, 40.0), [(0.0, 40.0)]);
    }
}
