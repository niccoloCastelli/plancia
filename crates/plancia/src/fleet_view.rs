//! The fleet page on screen: one card per open cluster, the ones with
//! problems first. Each says how the cluster is connected, how many of
//! its nodes are ready, how many pods fail, how many were OOM-killed, how
//! many are pending and how full it is; the name and each figure lead into the cluster.
//! Everything is drawn with `plancia-ui` widgets from the lines `fleet`
//! makes.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::quantity::{cpu_text, memory_text};
use plancia_core::status::Health;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, Theme, chart, font, widget};

use crate::app::{App, Message};
use crate::fleet::{self, Event, Line, Metering, Standing, Target};
use crate::overview_view::resource_gauge;
use crate::view::connection_status;

/// The width of one figure of a cluster: its nodes, its failing pods,
/// its OOM kills, its pending pods.
const FIGURE: f32 = 124.0;
/// The width of the page under which the gauges go below the figures.
const NARROW: f32 = 960.0;

/// The widget id of a cluster's name on the page, for tests.
pub fn name_id(context: &str) -> String {
    format!("fleet:{context}")
}

/// The widget id of a figure of a cluster, for tests.
pub fn figure_id(context: &str, target: Target) -> String {
    let what = match target {
        Target::Overview => "overview",
        Target::Nodes => "nodes",
        Target::Failing => "failing",
        Target::OomKilled => "oom",
        Target::Pending => "pending",
    };
    format!("fleet:{context}:{what}")
}

impl App {
    /// The open clusters as the fleet page lists them: those with
    /// problems first.
    pub fn fleet_lines(&self) -> Vec<Line> {
        let mut lines: Vec<Line> = self
            .tabs
            .iter()
            .map(|tab| {
                let member = self.fleet.as_ref().and_then(|fleet| fleet.members.get(&tab.id));
                Line::of(tab.id, self.cluster_label(&tab.context), &tab.context, &tab.state, member)
            })
            .collect();
        fleet::sort(&mut lines);
        lines
    }

    pub(crate) fn fleet_view(&self) -> Element<'_, Message> {
        let t = self.theme();
        let lines = self.fleet_lines();
        let subtitle = match lines.len() {
            0 => "The health of every open cluster, side by side".to_string(),
            _ => fleet::summary(&lines),
        };
        let header = column![widget::title(t, "Fleet"), widget::muted(t, subtitle)].spacing(SPACE_1);
        if lines.is_empty() {
            let show = widget::labelled_button(
                t,
                Some(Icon::LayoutGrid),
                "Show clusters",
                Btn::Secondary,
                Some(Message::ShowCatalog),
            );
            let empty = plancia_ui::empty::empty(
                t,
                Icon::HeartPulse,
                "No clusters open",
                "The fleet shows every cluster that is open, the ones with problems first. \
                 Open a cluster from the Clusters page or from the cluster bar.",
                Some(show),
            );
            return column![container(header).padding(SPACE_5), empty].into();
        }
        // The page is as wide as the window less the cluster bar.
        let width = self.shell.window_size().map_or(f32::INFINITY, |size| size.width)
            - CLUSTER_BAR_WIDTH
            - BORDER_WIDTH
            - 2.0 * SPACE_5;
        let mut page = column![header];
        for line in lines {
            // The right button opens the cluster's menu, the one of its tile.
            let context = line.context.clone();
            let held = self.cluster_menu_over(&context);
            let card = fleet_card(t, line, width < NARROW, held);
            page = page
                .push(plancia_ui::menu::context_in_window(card, move |at| Message::ClusterMenu(context.clone(), at)));
        }
        self.page(page)
    }
}

/// The card of one cluster. While its menu is open (`held`) its name
/// keeps the fill it has under the pointer.
fn fleet_card<'a>(t: &'a Theme, line: Line, narrow: bool, held: bool) -> Element<'a, Message> {
    let go = |target| Message::Fleet(Event::Go(line.id, target));
    let (status, word) = match &line.standing {
        Standing::Unreachable(_) => (Status::Error, "Failed"),
        Standing::Connecting => (Status::Progress, "Connecting"),
        Standing::Reading | Standing::Read { .. } => {
            connection_status(&plancia_core::ConnectionState::Connected { version: String::new() })
        }
    };
    // The name in the colour of text: the accent is for the primary
    // action. The fill under the pointer and the chevron say it opens.
    let name = button(
        row![
            container(
                text(line.name.clone())
                    .size(HEADING)
                    .font(font::UI_SEMIBOLD)
                    .color(t.color(T::Text))
                    .wrapping(Wrapping::None)
            )
            .id(name_id(&line.context)),
            widget::icon(t, Icon::ChevronRight, ICON_SM, T::TextSecondary),
        ]
        .spacing(SPACE_1)
        .align_y(Alignment::Center),
    )
    .padding(Padding::from([2.0, SPACE_2]))
    .style(move |theme, status| {
        let status = if held { button::Status::Hovered } else { status };
        style::row_button(t)(theme, status)
    })
    .on_press(go(Target::Overview));
    let mut header =
        row![name, plancia_ui::status::status(t, status, word)].spacing(SPACE_3).align_y(Alignment::Center);
    // The context, when the cluster goes by another name.
    if line.name != line.context {
        header = header
            .push(text(line.context.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)).wrapping(Wrapping::None));
    }
    header = header.push(Space::new().width(Length::Fill));
    if let Some(version) = &line.version {
        header = header.push(plancia_ui::tip::tip(
            t,
            text(version.clone()).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)).wrapping(Wrapping::None),
            "Kubernetes version",
        ));
    }
    let body: Element<'a, Message> = match line.standing {
        Standing::Unreachable(error) => {
            let retry = widget::text_button(t, "Retry", Btn::Secondary, Some(Message::Reconnect(line.id)));
            widget::banner(t, Banner::Error, error, Some(retry))
        }
        Standing::Connecting => widget::loading(t, "Connecting to the cluster."),
        Standing::Reading => widget::loading(t, "Reading the nodes and the pods of the cluster."),
        Standing::Read { health, metering, unread } => {
            let figures = row![
                nodes_figure(t, &line.context, &health, go(Target::Nodes)),
                failing_figure(t, &line.context, &health, go(Target::Failing)),
                oom_figure(t, &line.context, &health, go(Target::OomKilled)),
                pending_figure(t, &line.context, &health, go(Target::Pending)),
            ]
            .spacing(SPACE_2);
            let gauge = |label: &str, memory: bool, words: fn(i64) -> String, unit: &str| -> Element<'a, Message> {
                let gauge = resource_gauge(label, &health.capacity, memory, words, unit);
                // What the colour of the fill says, in words.
                let crossed = crossed_words(&gauge);
                let mut instrument = column![chart::gauge(t, gauge)].width(Length::Fill);
                if let Some(crossed) = crossed {
                    instrument = instrument.push(text(crossed).size(UI_SMALL).color(t.color(T::TextSecondary)));
                }
                instrument.into()
            };
            let gauges =
                row![gauge("CPU", false, cpu_text, " cores"), gauge("Memory", true, memory_text, "")].spacing(SPACE_5);
            let mut body = column![].spacing(SPACE_3);
            body = if narrow {
                body.push(figures).push(gauges)
            } else {
                // The gauges start level with the numbers of the figures.
                let gauges = container(gauges).padding(Padding { top: SPACE_1, ..Padding::ZERO }).width(Length::Fill);
                body.push(row![figures, gauges].spacing(SPACE_5))
            };
            if let Some(error) = unread {
                body = body.push(widget::banner(t, Banner::Warning, widget::sentence(format!("{error}.")), None));
            }
            // What the gauges leave out, said under them.
            if metering == Metering::Missing {
                let said = "Usage is not available: no answer from metrics-server";
                body = body.push(text(said).size(UI_SMALL).color(t.color(T::TextSecondary)));
            }
            body.into()
        }
    };
    widget::card(t, header, body)
}

/// What usage has crossed, where a gauge's fill is not the colour of
/// "fine": the fill is `warning` past the requests and `danger` past the
/// limits (`Gauge::fill`), which a colour alone does not say.
fn crossed_words(gauge: &chart::Gauge) -> Option<&'static str> {
    let usage = gauge.usage?;
    match (gauge.fill(), &gauge.request, &gauge.limit) {
        (T::Danger, _, Some(_)) => Some("above limits"),
        (T::Warning, Some(request), _) if usage > request.at => Some("above requests"),
        (T::Danger | T::Warning, ..) => Some("nearly full"),
        _ => None,
    }
}

/// One figure of a cluster: what it counts, the count with its mark, and
/// a few words under it. A press leads to what it counts.
fn figure<'a>(
    t: &'a Theme,
    id: String,
    label: &'static str,
    count: Element<'a, Message>,
    words: String,
    alarming: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let words = text(words)
        .size(UI_SMALL)
        .font(if alarming { font::UI_SEMIBOLD } else { font::UI })
        .color(t.color(if alarming { T::DangerText } else { T::TextSecondary }))
        .wrapping(Wrapping::None);
    let content = column![text(label).size(UI_SMALL).color(t.color(T::TextSecondary)), count, words].spacing(SPACE_1);
    button(container(content).id(id).width(Length::Fill))
        .width(FIGURE)
        .padding(Padding::from([SPACE_1, SPACE_2]))
        .style(style::row_button(t))
        .on_press(on_press)
        .into()
}

/// A count in the monospace face, after its mark.
fn count<'a>(t: &'a Theme, mark: Element<'a, Message>, value: String, token: T) -> Element<'a, Message> {
    row![mark, text(value).size(HEADING).font(font::MONO).color(t.color(token)).wrapping(Wrapping::None)]
        .spacing(6)
        .align_y(Alignment::Center)
        .height(ICON_LG + SPACE_1)
        .into()
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 { format!("1 {noun}") } else { format!("{count} {noun}s") }
}

/// The nodes that are ready, of all of them.
fn nodes_figure<'a>(t: &'a Theme, context: &str, health: &Health, on_press: Message) -> Element<'a, Message> {
    let (status, words) = match (health.nodes, health.not_ready, health.cordoned) {
        (0, ..) => (Status::Unknown, "none seen".to_string()),
        (_, 0, 0) => (Status::Ok, "all ready".to_string()),
        (_, 0, cordoned) => (Status::Warning, format!("{cordoned} cordoned")),
        (_, down, _) => (Status::Error, format!("{down} not ready")),
    };
    let value = format!("{} of {}", health.ready(), health.nodes);
    let shown = count(t, plancia_ui::status::mark(t, status), value, T::Text);
    figure(t, figure_id(context, Target::Nodes), "Nodes ready", shown, words, health.not_ready > 0, on_press)
}

/// The pods that fail.
fn failing_figure<'a>(t: &'a Theme, context: &str, health: &Health, on_press: Message) -> Element<'a, Message> {
    let failing = health.pods.failing;
    let status = if failing > 0 { Status::Error } else { Status::Ok };
    let token = if failing > 0 { T::DangerText } else { T::Text };
    let shown = count(t, plancia_ui::status::mark(t, status), failing.to_string(), token);
    let words = format!("of {}", plural(health.pods.total, "pod"));
    figure(t, figure_id(context, Target::Failing), "Failing pods", shown, words, false, on_press)
}

/// The pods with a container that was OOM-killed: the mark of the OOM
/// kill and the count on the danger ground when there are any.
fn oom_figure<'a>(t: &'a Theme, context: &str, health: &Health, on_press: Message) -> Element<'a, Message> {
    let killed = health.pods.oom;
    let shown: Element<'a, Message> = if killed > 0 {
        let badge = row![
            widget::icon(t, Icon::OomKilled, ICON_MD, T::DangerText),
            text(killed.to_string()).size(HEADING).font(font::MONO).color(t.color(T::DangerText)),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        container(container(badge).padding(Padding::from([0.0, 6.0])).style(style::danger_badge(t)))
            .height(ICON_LG + SPACE_1)
            .center_y(ICON_LG + SPACE_1)
            .into()
    } else {
        count(t, plancia_ui::status::mark(t, Status::Ok), "0".to_string(), T::Text)
    };
    let words = match killed {
        0 => "none".to_string(),
        1 => "1 pod killed".to_string(),
        killed => format!("{killed} pods killed"),
    };
    // The badge says it once: the words are as quiet as their neighbours.
    figure(t, figure_id(context, Target::OomKilled), "OOM kills", shown, words, false, on_press)
}

/// The pods that are pending: not scheduled, or not started. Said, in
/// the colour of something on its way: it is not a failure.
fn pending_figure<'a>(t: &'a Theme, context: &str, health: &Health, on_press: Message) -> Element<'a, Message> {
    let pending = health.pods.pending;
    let status = if pending > 0 { Status::Progress } else { Status::Ok };
    let shown = count(t, plancia_ui::status::mark(t, status), pending.to_string(), T::Text);
    let words = if pending > 0 { "waiting to start" } else { "none" };
    figure(t, figure_id(context, Target::Pending), "Pending pods", shown, words.to_string(), false, on_press)
}

#[cfg(test)]
mod tests {
    use plancia_ui::chart::{Gauge, Mark};

    use super::*;

    #[test]
    fn a_gauge_that_is_not_green_says_what_usage_crossed() {
        let mark = |at: f32| Some(Mark { at, label: String::new() });
        let gauge = |usage: Option<f32>, request: Option<f32>, limit: Option<f32>| Gauge {
            usage,
            request: request.and_then(mark),
            limit: limit.and_then(mark),
            ..Gauge::default()
        };
        assert_eq!(crossed_words(&gauge(Some(0.2), Some(0.3), Some(0.6))), None);
        assert_eq!(crossed_words(&gauge(Some(0.4), Some(0.3), Some(0.6))), Some("above requests"));
        assert_eq!(crossed_words(&gauge(Some(0.7), Some(0.3), Some(0.6))), Some("above limits"));
        // Nothing asked for: only how full it is.
        assert_eq!(crossed_words(&gauge(Some(0.5), None, None)), None);
        assert_eq!(crossed_words(&gauge(Some(0.85), None, None)), Some("nearly full"));
        // Usage that is not known crosses nothing.
        assert_eq!(crossed_words(&gauge(None, Some(0.3), None)), None);
    }
}
