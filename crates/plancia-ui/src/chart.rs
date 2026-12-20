//! Instruments: the gauge that shows usage against capacity with the
//! request and the limit marked on its scale, the sparkline that shows
//! how a reading went over time, and the history chart, a sparkline
//! with light axes. They are drawn on a canvas; the labels of the
//! history chart's axes are texts around it.

use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, Text};
use iced::widget::text::Wrapping;
use iced::widget::{Space, column, row, text};
use iced::{Alignment, Element, Length, Point, Rectangle, Renderer, Size, mouse};

use crate::space::*;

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

/// The size of the labels on the axes of a history chart.
const AXIS_LABEL: f32 = 11.0;
/// The room the labels of the y axis are given, so that charts one above
/// the other start at the same place whatever their labels say: enough
/// for "32.0 cores" or "999.9 Mi".
const AXIS_GUTTER: f32 = 68.0;

/// What a history chart shows: readings over a stretch of time, and the
/// words on its axes, which the caller writes with their units.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct History {
    /// `(seconds, value)`, the oldest first.
    pub readings: Vec<(i64, f64)>,
    /// The stretch the chart spans, in the seconds of the readings. A
    /// reading stands where its time falls in it, so a history that
    /// starts late starts late on the chart.
    pub start: i64,
    pub end: i64,
    /// The y axis: the smallest reading, at the bottom, and the largest,
    /// at the top ("250m", "1.5 Gi").
    pub low: String,
    pub high: String,
    /// The x axis: the time at the start, the middle and the end.
    pub times: [String; 3],
}

/// Where the readings of a history fall in a plot `width` by `height`:
/// by their time between `start` and `end`, the smallest reading at the
/// bottom and the largest at the top. Readings that are all the same
/// run along the middle.
pub fn history_points(readings: &[(i64, f64)], start: i64, end: i64, width: f32, height: f32) -> Vec<(f32, f32)> {
    let (low, high) =
        readings.iter().fold((f64::MAX, f64::MIN), |(low, high), reading| (low.min(reading.1), high.max(reading.1)));
    let stretch = (end - start).max(1) as f64;
    readings
        .iter()
        .map(|(at, value)| {
            let along = ((at - start) as f64 / stretch).clamp(0.0, 1.0);
            let up = if high > low { (value - low) / (high - low) } else { 0.5 };
            (along as f32 * width, height - up as f32 * height)
        })
        .collect()
}

struct HistoryProgram<'a> {
    theme: &'a Theme,
    history: History,
}

impl<M> canvas::Program<M> for HistoryProgram<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &iced::Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let (width, height) = (bounds.width, bounds.height);
        let rule = Stroke::default().with_color(self.theme.color(T::Border)).with_width(1.0);
        // The lines the labels of the y axis stand for, and a tick at
        // each time named under the chart.
        for y in [0.5, height - 0.5] {
            frame.stroke(&Path::line(Point::new(0.0, y), Point::new(width, y)), rule);
        }
        for x in [0.5, (width / 2.0).floor() + 0.5, width - 0.5] {
            frame.stroke(&Path::line(Point::new(x, height - 4.0), Point::new(x, height)), rule);
        }
        // The line keeps clear of the rules by its own thickness.
        let history = &self.history;
        let points = history_points(&history.readings, history.start, history.end, width, height - 4.0);
        if let [first, rest @ ..] = points.as_slice()
            && !rest.is_empty()
        {
            let line = Path::new(|path| {
                path.move_to(Point::new(first.0, first.1 + 2.0));
                for (x, y) in rest {
                    path.line_to(Point::new(*x, *y + 2.0));
                }
            });
            frame.stroke(&line, Stroke::default().with_color(self.theme.color(T::Info)).with_width(1.5));
        }
        vec![frame.into_geometry()]
    }
}

/// A history chart: the line of a sparkline, `height` pixels tall, with
/// the smallest and the largest reading named on the left and the time
/// at its start, middle and end named under it. The labels are muted
/// and in the monospace face, as numbers are.
pub fn history<'a, M: 'a>(theme: &'a Theme, history: History, height: f32) -> Element<'a, M> {
    let label = |content: String| {
        text(content).size(AXIS_LABEL).font(font::MONO).color(theme.color(T::TextMuted)).wrapping(Wrapping::None)
    };
    let values = column![label(history.high.clone()), Space::new().height(Length::Fill), label(history.low.clone())]
        .align_x(Alignment::End)
        .width(AXIS_GUTTER)
        .height(height);
    let [start, middle, end] = history.times.clone();
    let times = row![
        label(start),
        Space::new().width(Length::Fill),
        label(middle),
        Space::new().width(Length::Fill),
        label(end),
    ];
    let plot = iced::widget::canvas(HistoryProgram { theme, history }).width(Length::Fill).height(height);
    row![values, column![plot, times].spacing(2).width(Length::Fill)].spacing(SPACE_2).into()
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

    #[test]
    fn a_history_stands_by_its_time_between_its_least_and_its_most() {
        // An hour from 1000: readings at the start, the middle and the end.
        let readings = [(1000, 2.0), (2800, 4.0), (4600, 3.0)];
        assert_eq!(history_points(&readings, 1000, 4600, 200.0, 40.0), [(0.0, 40.0), (100.0, 0.0), (200.0, 20.0)]);
        // A history that starts late starts late on the chart.
        assert_eq!(history_points(&[(3700, 1.0), (4600, 2.0)], 1000, 4600, 200.0, 40.0), [(150.0, 40.0), (200.0, 0.0)]);
        // All the same: along the middle. None: nothing.
        assert_eq!(history_points(&[(1000, 5.0), (4600, 5.0)], 1000, 4600, 200.0, 40.0), [(0.0, 20.0), (200.0, 20.0)]);
        assert_eq!(history_points(&[], 1000, 4600, 200.0, 40.0), []);
        // A reading outside the stretch stays on the chart's edge.
        assert_eq!(history_points(&[(0, 1.0), (9000, 1.0)], 1000, 4600, 200.0, 40.0), [(0.0, 20.0), (200.0, 20.0)]);
    }
}
