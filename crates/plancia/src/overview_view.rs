//! The cluster page on screen: health, capacity, nodes, problems and top
//! consumers, each a card. Everything is drawn with `plancia-ui` widgets
//! from the figures `overview` keeps.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::object::age;
use plancia_core::prometheus::{self, Range, Series};
use plancia_core::quantity::{cpu_text, memory_text};
use plancia_core::status::{Capacity, Consumer, Problem, Trouble};
use plancia_ui::chart::{self, Gauge, Mark};
use plancia_ui::space::*;
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, detail, font, style, widget};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::overview::Overview;

/// The most problems of one kind listed; the rest are counted.
const LISTED: usize = 8;
/// The column of a node's name and state in the Nodes card.
const NODE_NAME_WIDTH: f32 = 180.0;

/// A share of a capacity; nothing of nothing is nothing.
fn share(part: i64, whole: i64) -> f32 {
    if whole > 0 { part as f32 / whole as f32 } else { 0.0 }
}

/// The gauge of CPU or memory of a node or of the cluster: usage against
/// what can be allocated, with requests and limits marked.
pub(crate) fn resource_gauge(
    label: &str,
    capacity: &Capacity,
    memory: bool,
    words: fn(i64) -> String,
    unit: &str,
) -> Gauge {
    let pick = |usage: &plancia_core::Usage| if memory { usage.memory } else { usage.cpu };
    let whole = pick(&capacity.allocatable);
    let (requests, limits) = (pick(&capacity.requests), pick(&capacity.limits));
    let reading = match capacity.usage.as_ref().map(pick) {
        Some(used) => format!("{} of {}{unit}", words(used), words(whole)),
        None => format!("{}{unit}, usage unknown", words(whole)),
    };
    let mark = |amount: i64, name: &str| {
        (amount > 0).then(|| Mark { at: share(amount, whole), label: format!("{name} {}", words(amount)) })
    };
    Gauge {
        label: label.to_string(),
        reading,
        usage: capacity.usage.as_ref().map(|usage| share(pick(usage), whole)),
        request: mark(requests, "req"),
        // Limits that add up to less than the requests are those of the
        // few pods that have one: no cap on the node, so no mark.
        limit: mark(limits, "lim").filter(|_| limits >= requests),
    }
}

fn pods_gauge(capacity: &Capacity) -> Gauge {
    Gauge {
        label: "Pods".to_string(),
        reading: format!("{} of {}", capacity.pods, capacity.pod_limit),
        usage: Some(share(capacity.pods as i64, capacity.pod_limit as i64)),
        request: None,
        limit: None,
    }
}

/// A stretch of history in words, after "the last": "hour", "6 hours",
/// "24 hours" (which says more than "1d"), "7 days"; a shorter one as
/// an age.
pub(crate) fn span_text(seconds: i64) -> String {
    match (seconds + 1800) / 3600 {
        hours if hours >= 48 => format!("{} days", (hours + 12) / 24),
        hours if hours >= 2 => format!("{hours} hours"),
        _ if (3300..5400).contains(&seconds) => "hour".to_string(),
        _ => age(seconds),
    }
}

/// The control that chooses how far back the charts of Prometheus go.
pub(crate) fn range_choice<'a>(t: &'a plancia_ui::Theme, chosen: Range) -> Element<'a, Message> {
    detail::segmented(t, Range::ALL.map(|range| (range.label(), range == chosen, Message::UsageRange(range))))
}

/// The chart of one series of a history: its line, its smallest and
/// largest reading in the words of `say`, and the times it spans on
/// this computer's clock.
pub(crate) fn usage_chart<'a>(
    t: &'a plancia_ui::Theme,
    usage: &prometheus::Usage,
    series: &Series,
    say: fn(f64) -> String,
    height: f32,
) -> Element<'a, Message> {
    let (least, most) = prometheus::least_and_most(series).unwrap_or_default();
    let history = chart::History {
        readings: series.clone(),
        start: usage.start,
        end: usage.end,
        low: say(least),
        high: say(most),
        times: prometheus::local_time_labels(usage.start, usage.end),
    };
    chart::history(t, history, height)
}

/// A history that failed, where the chart would be. A failure of the
/// login is said with the lock, what to do about it and the way to the
/// settings of the cluster: one under the other in a side panel
/// (`stacked`), in a row on the cluster page. Anything else is a sentence.
pub(crate) fn usage_failure<'a>(
    t: &'a plancia_ui::Theme,
    context: &str,
    error: &str,
    stacked: bool,
) -> Element<'a, Message> {
    let Some(problem) = prometheus::LoginProblem::of(error) else {
        return widget::muted(t, widget::sentence(format!("{error}.")));
    };
    let title = text(problem.title()).size(UI).font(font::UI_SEMIBOLD).color(t.color(T::Text));
    let advice = text(problem.advice()).size(UI).color(t.color(T::TextSecondary));
    let open = Message::Shell(crate::shell::Msg::Cluster(crate::clusters::ClusterMsg::Edit(context.to_string(), true)));
    let settings =
        widget::labelled_button(t, Some(Icon::Settings), "Cluster settings", style::Btn::Secondary, Some(open));
    if stacked {
        column![
            widget::icon(t, Icon::Lock, 24.0, T::TextMuted),
            title,
            advice.center(),
            Space::new().height(SPACE_1),
            settings
        ]
        .spacing(SPACE_1)
        .padding(Padding::from([SPACE_2, 0.0]))
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .into()
    } else {
        row![widget::icon(t, Icon::Lock, ICON_MD, T::TextMuted), title, container(advice).width(Length::Fill), settings]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .into()
    }
}

impl App {
    /// The cards of the cluster page, or one that says what it waits for.
    pub(crate) fn overview_cards<'a>(&'a self, tab: &'a ClusterTab) -> Vec<Element<'a, Message>> {
        let t = self.theme();
        let Some(overview) = &tab.overview else { return Vec::new() };
        if !overview.is_live("Node") && overview.failure("Node").is_none() {
            return vec![widget::loading(t, "Reading the nodes and the pods of the cluster.")];
        }
        vec![
            self.health_card(overview),
            self.capacity_card(tab, overview),
            widget::card(t, self.pod_comb_header(&overview.comb), self.pod_comb(tab.id, &overview.comb)),
            self.nodes_card(overview),
            self.problems_card(tab.id, overview),
            self.consumers_card(tab.id, overview),
        ]
    }

    fn health_card<'a>(&'a self, overview: &'a Overview) -> Element<'a, Message> {
        let t = self.theme();
        let item = |label: &'static str, state: Status, word: String| -> Element<'a, Message> {
            column![
                text(label).size(UI_SMALL).color(t.color(T::TextSecondary)),
                plancia_ui::status::status(t, state, word),
            ]
            .spacing(SPACE_1)
            .width(Length::Fill)
            .into()
        };
        let api = match (&overview.ready, overview.failing_checks()) {
            (None, _) => (Status::Progress, "Checking".to_string()),
            (Some(Err(_)), _) => (Status::Error, "Not ready".to_string()),
            (_, Some(failing)) if failing.is_empty() => (Status::Ok, "Ready".to_string()),
            (_, Some(failing)) => (Status::Error, format!("{} checks fail", failing.len())),
            (Some(Ok(_)), None) => (Status::Unknown, "Unknown".to_string()),
        };
        let health = overview.health();
        let nodes = match (health.ready(), health.nodes) {
            (_, 0) => (Status::Unknown, "None seen".to_string()),
            (ready, all) if ready == all => (Status::Ok, format!("{all} ready")),
            (ready, all) => (Status::Error, format!("{ready} of {all} ready")),
        };
        let counts = &overview.pods;
        let pods = match (counts.error, counts.warning + counts.progress) {
            _ if counts.total == 0 => (Status::Unknown, "None seen".to_string()),
            (0, 0) => (Status::Ok, format!("{} running", counts.ok)),
            (0, other) => (Status::Progress, format!("{} running, {other} not ready", counts.ok)),
            (failing, _) => (Status::Error, format!("{} running, {failing} failing", counts.ok)),
        };
        let workloads = match overview.workloads {
            (_, 0) => (Status::Unknown, "None seen".to_string()),
            (ready, all) if ready == all => (Status::Ok, format!("{all} ready")),
            (ready, all) => (Status::Warning, format!("{ready} of {all} ready")),
        };
        let mut body = column![
            row![
                item("API server", api.0, api.1),
                item("Nodes", nodes.0, nodes.1),
                item("Pods", pods.0, pods.1),
                item("Workloads", workloads.0, workloads.1),
            ]
            .spacing(SPACE_4)
        ]
        .spacing(SPACE_3);
        // What is not ready, by name.
        match (&overview.ready, overview.failing_checks()) {
            (Some(Err(error)), _) => {
                body = body.push(widget::banner(t, style::Banner::Error, widget::sentence(error.clone()), None));
            }
            (_, Some(failing)) if !failing.is_empty() => {
                let said = format!("Readiness checks that fail: {}.", failing.join(", "));
                body = body.push(widget::banner(t, style::Banner::Error, said, None));
            }
            _ => {}
        }
        if let Some(error) = overview.failure("Pod").or(overview.failure("Node")) {
            body = body.push(widget::banner(t, style::Banner::Warning, widget::sentence(format!("{error}.")), None));
        }
        widget::card(t, widget::heading(t, "Health"), body)
    }

    fn capacity_card<'a>(&'a self, tab: &'a ClusterTab, overview: &'a Overview) -> Element<'a, Message> {
        let t = self.theme();
        let cluster = &overview.cluster;
        // The history from Prometheus where the cluster has one; else
        // what was read from metrics-server while the page showed.
        let long = match &overview.long {
            Some(Ok(usage)) if usage.cpu.len() > 1 || usage.memory.len() > 1 => Some(usage),
            _ => None,
        };
        let note = match &overview.metrics {
            _ if long.is_some() => {
                let span = long.map_or(0, |usage| usage.span());
                format!("History from Prometheus, the last {}", span_text(span))
            }
            None => "Reading usage...".to_string(),
            Some(Ok(_)) if overview.history.len() > 1 => {
                format!("Usage from metrics-server, the last {}", age(overview.history.span()))
            }
            Some(Ok(_)) => "Usage from metrics-server".to_string(),
            Some(Err(_)) => "Usage is not available: no answer from metrics-server".to_string(),
        };
        let mut header = row![
            widget::heading(t, "Capacity"),
            Space::new().width(Length::Fill),
            text(note).size(UI_SMALL).color(t.color(T::TextSecondary)),
        ]
        .spacing(SPACE_3)
        .align_y(Alignment::Center);
        // With a Prometheus, how far back its history goes can be chosen.
        if tab.prometheus.source().is_some() {
            header = header.push(range_choice(t, self.usage_range));
        }
        // The history is drawn between its own least and most, so that
        // its shape shows; the readings of the page against what the
        // cluster can give.
        let with_history = move |gauge: Gauge,
                                 series: Option<&Series>,
                                 say: fn(f64) -> String,
                                 values: Vec<f32>,
                                 ceiling: i64|
              -> Element<'a, Message> {
            let mut instrument = column![chart::gauge(t, gauge)].spacing(SPACE_2).width(Length::Fill);
            match (long, series) {
                (Some(usage), Some(series)) if series.len() > 1 => {
                    instrument = instrument.push(usage_chart(t, usage, series, say, 44.0));
                }
                _ if values.len() > 1 => {
                    instrument = instrument.push(chart::sparkline(t, values, Some(ceiling as f32), 36.0));
                }
                _ => {}
            }
            instrument.into()
        };
        let (cpu, memory) = match long {
            Some(_) => (Vec::new(), Vec::new()),
            None => (overview.history.cpu(), overview.history.memory()),
        };
        let gauges = row![
            with_history(
                resource_gauge("CPU", cluster, false, cpu_text, " cores"),
                long.map(|usage| &usage.cpu),
                prometheus::cores_label,
                cpu,
                cluster.allocatable.cpu
            ),
            with_history(
                resource_gauge("Memory", cluster, true, memory_text, ""),
                long.map(|usage| &usage.memory),
                prometheus::bytes_label,
                memory,
                cluster.allocatable.memory
            ),
            column![chart::gauge(t, pods_gauge(cluster))].width(Length::Fill),
        ]
        .spacing(SPACE_5);
        let mut body = column![gauges].spacing(SPACE_3);
        // Why there is no history from Prometheus, where it would be.
        if let Some(Err(error)) = &overview.long {
            body = body.push(usage_failure(t, &tab.context, error, false));
        }
        widget::card(t, header, body)
    }

    fn nodes_card<'a>(&'a self, overview: &'a Overview) -> Element<'a, Message> {
        let t = self.theme();
        let mut rows = column![].spacing(SPACE_3);
        for (index, node) in overview.nodes.iter().enumerate() {
            if index > 0 {
                rows = rows.push(widget::divider_h(t));
            }
            let (state, word) = match (node.ready, node.cordoned) {
                (true, false) => (Status::Ok, "Ready"),
                (true, true) => (Status::Warning, "Cordoned"),
                (false, _) => (Status::Error, "Not ready"),
            };
            // A long name is cut to its column, whole in a tooltip.
            let (shown, cut) = plancia_ui::measure::fit(&node.name, UI, font::UI_MEDIUM, NODE_NAME_WIDTH);
            let label: Element<'a, Message> =
                text(shown).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)).wrapping(Wrapping::None).into();
            let label = if cut { plancia_ui::tip::tip(t, label, node.name.clone()) } else { label };
            let name = column![label, plancia_ui::status::status(t, state, word)]
                .spacing(SPACE_1)
                .width(NODE_NAME_WIDTH)
                .clip(true);
            rows = rows.push(
                row![
                    name,
                    column![chart::gauge(t, resource_gauge("CPU", node, false, cpu_text, ""))].width(Length::Fill),
                    column![chart::gauge(t, resource_gauge("Memory", node, true, memory_text, ""))].width(Length::Fill),
                    column![chart::gauge(t, pods_gauge(node))].width(140),
                ]
                .spacing(SPACE_5)
                .align_y(Alignment::Start),
            );
        }
        let body: Element<'a, Message> =
            if overview.nodes.is_empty() { widget::muted(t, "No nodes to show.") } else { rows.into() };
        widget::card(t, widget::heading(t, format!("Nodes ({})", overview.nodes.len())), body)
    }

    /// One line of the problems list: what, where, what is wrong, when.
    fn problem_row<'a>(&'a self, id: TabId, problem: &'a Problem) -> Element<'a, Message> {
        let t = self.theme();
        let open = Message::Reveal(id, problem.group.clone(), problem.kind.clone(), problem.key.clone());
        let name = button(text(problem.key.name.clone()).size(UI).font(font::UI_MEDIUM).wrapping(Wrapping::None))
            .padding(0)
            .style(style::link(t))
            .on_press(open);
        let mut line = row![].spacing(SPACE_2).align_y(Alignment::Center);
        if let Some(icon) = crate::icons::icon_of(&problem.kind, false) {
            line = line.push(plancia_ui::tip::tip(
                t,
                widget::icon(t, icon, ICON_MD, T::TextSecondary),
                problem.kind.clone(),
            ));
        }
        line = line.push(name);
        if let Some(namespace) = &problem.key.namespace {
            line = line.push(text(namespace.clone()).size(UI_SMALL).color(t.color(T::TextSecondary)));
        }
        line = line.push(
            container(text(problem.detail.clone()).size(UI).color(t.color(T::Text)).wrapping(Wrapping::None))
                .width(Length::Fill)
                .clip(true),
        );
        if let Some(since) = problem.since {
            let ago = format!("{} ago", age(self.now - since));
            line = line.push(text(ago).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)));
        }
        line.height(ROW_HEIGHT - SPACE_1).into()
    }

    fn problems_card<'a>(&'a self, id: TabId, overview: &'a Overview) -> Element<'a, Message> {
        let t = self.theme();
        let mut body = column![].spacing(SPACE_3);
        let groups = [
            Trouble::OomKilled,
            Trouble::CrashLoop,
            Trouble::ImagePull,
            Trouble::Pending,
            Trouble::BelowDesired,
            Trouble::Warning,
        ];
        for trouble in groups {
            let of_kind: Vec<&Problem> =
                overview.problems.iter().filter(|problem| problem.trouble == trouble).collect();
            if of_kind.is_empty() {
                continue;
            }
            let mut title = row![].spacing(SPACE_2).align_y(Alignment::Center);
            if trouble == Trouble::OomKilled {
                title = title.push(widget::icon(t, Icon::OomKilled, ICON_MD, T::DangerText));
            }
            let count = format!("{} ({})", trouble.title(), of_kind.len());
            let colour = if trouble == Trouble::OomKilled { T::DangerText } else { T::TextSecondary };
            title = title.push(text(count).size(UI_SMALL).font(font::UI_SEMIBOLD).color(t.color(colour)));
            let mut group = column![title].spacing(2);
            for problem in of_kind.iter().take(LISTED) {
                group = group.push(self.problem_row(id, problem));
            }
            if of_kind.len() > LISTED {
                group = group.push(widget::muted(t, format!("and {} more", of_kind.len() - LISTED)));
            }
            body = body.push(group);
        }
        let scope = overview.scope();
        let body: Element<'a, Message> =
            if overview.problems.is_empty() { widget::muted(t, overview.nothing_wrong()) } else { body.into() };
        let heading = match overview.problems.len() {
            0 => "Problems".to_string(),
            count => format!("Problems ({count})"),
        };
        let mut header = row![widget::heading(t, heading), Space::new().width(Length::Fill)].align_y(Alignment::Center);
        if let Some(scope) = scope {
            header = header.push(text(format!("in {scope}")).size(UI_SMALL).color(t.color(T::TextSecondary)));
        }
        widget::card(t, header, body)
    }

    fn consumers_card<'a>(&'a self, id: TabId, overview: &'a Overview) -> Element<'a, Message> {
        let t = self.theme();
        let by_memory = overview.by_memory;
        let choice = detail::segmented(
            t,
            [
                ("CPU", !by_memory, Message::RankByMemory(id, false)),
                ("Memory", by_memory, Message::RankByMemory(id, true)),
            ],
        );
        let mut header = row![widget::heading(t, "Top consumers"), Space::new().width(Length::Fill)]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
        if let Some(scope) = overview.scope() {
            header = header.push(text(format!("in {scope}")).size(UI_SMALL).color(t.color(T::TextSecondary)));
        }
        let header = header.push(choice);
        let Some(_) = overview.usage() else {
            let said = match &overview.metrics {
                None => "Reading usage...",
                _ => "Who uses the most is known only with metrics-server, which did not answer.",
            };
            return widget::card(t, header, widget::muted(t, said));
        };
        let list = |title: &'static str, consumers: &'a [Consumer]| -> Element<'a, Message> {
            let mut rows = column![text(title).size(UI_SMALL).font(font::UI_SEMIBOLD).color(t.color(T::TextSecondary))]
                .spacing(SPACE_1)
                .width(Length::Fill);
            for consumer in consumers {
                let amount = if by_memory { memory_text(consumer.usage.memory) } else { cpu_text(consumer.usage.cpu) };
                let group = match consumer.kind.as_str() {
                    "Deployment" | "StatefulSet" | "DaemonSet" | "ReplicaSet" => "apps",
                    "Job" | "CronJob" => "batch",
                    _ => "",
                };
                let open = Message::Reveal(id, group.to_string(), consumer.kind.clone(), consumer.key.clone());
                let name = button(text(consumer.key.name.clone()).size(UI).wrapping(Wrapping::None))
                    .padding(0)
                    .style(style::link(t))
                    .on_press(open);
                let mut line = row![].spacing(SPACE_2).align_y(Alignment::Center);
                if let Some(icon) = crate::icons::icon_of(&consumer.kind, false) {
                    line = line.push(plancia_ui::tip::tip(
                        t,
                        widget::icon(t, icon, ICON_MD, T::TextSecondary),
                        consumer.kind.clone(),
                    ));
                }
                line = line
                    .push(container(name).width(Length::Fill).clip(true))
                    .push(text(amount).size(MONO).font(font::MONO).color(t.color(T::TextSecondary)));
                rows = rows.push(line.padding(Padding::from([2.0, 0.0])));
            }
            if consumers.is_empty() {
                rows = rows.push(widget::muted(t, "None measured."));
            }
            rows.into()
        };
        let [pods, workloads, namespaces] = &overview.top;
        let body =
            row![list("Pods", pods), list("Workloads", workloads), list("Namespaces", namespaces)].spacing(SPACE_5);
        widget::card(t, header, body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stretch_of_history_is_said_in_hours_or_days() {
        let said = |seconds| span_text(seconds);
        assert_eq!(said(3600), "hour");
        assert_eq!(said(6 * 3600), "6 hours");
        assert_eq!(said(24 * 3600), "24 hours");
        assert_eq!(said(7 * 24 * 3600), "7 days");
        // A Prometheus that has only just started: what it has.
        assert_eq!(said(12 * 60), "12m");
    }
}
