//! A `helm` command that runs, on screen: what it is and for how long,
//! what holds it back, the objects of the release as they are in the
//! cluster, and what Helm says as it goes.

use std::borrow::Cow;

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::object::age;
use plancia_ui::space::*;
use plancia_ui::style::{self, Banner, Btn};
use plancia_ui::table::{Cell, Column, ColumnWidth, Table, TreeCell};
use plancia_ui::typography::*;
use plancia_ui::{ColorToken as T, Icon, Status, detail, font, widget};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::browser_view::status_of;
use crate::helm::run::Run;
use crate::helm::{Event, Helm};

/// How many of the things that hold a command back are spelled out.
const HELD_SHOWN: usize = 4;
/// The height of what Helm says, under the objects.
const SAID_HEIGHT: f32 = 168.0;

/// The columns of the objects a command is about.
fn columns() -> Vec<Column> {
    vec![
        Column::new("Name", ColumnWidth::Fill(2)).at_least(220.0),
        Column::new("Status", ColumnWidth::Fill(3)).at_least(200.0),
        Column::new("Ready", ColumnWidth::Fixed(64.0)).right(),
        Column::new("Kind", ColumnWidth::Fixed(148.0)),
    ]
}

static COLUMNS: std::sync::OnceLock<Vec<Column>> = std::sync::OnceLock::new();

impl App {
    /// How the command stands, in a few words after a mark: running for
    /// so long, done, failed.
    fn run_state<'a>(&'a self, run: &'a Run) -> Element<'a, Message> {
        let t = self.theme();
        let took = age(run.seconds(self.now));
        match &run.ended {
            None => row![
                widget::icon(t, Icon::LoaderCircle, ICON_MD, T::TextSecondary),
                text(format!("helm has been running for {took}")).size(UI).color(t.color(T::TextSecondary)),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .into(),
            Some((_, Ok(_))) => plancia_ui::status::status(t, Status::Ok, format!("helm was done in {took}")),
            Some((_, Err(_))) => plancia_ui::status::status(t, Status::Error, format!("helm failed after {took}")),
        }
    }

    /// The strip over the releases while a command runs out of sight.
    pub(crate) fn helm_run_strip<'a>(&'a self, id: TabId, run: &'a Run) -> Element<'a, Message> {
        let t = self.theme();
        let show = widget::text_button(t, "Show", Btn::Secondary, Some(Message::Helm(id, Event::ShowRun(true))));
        let line = row![
            text(run.title()).size(UI).font(font::UI_MEDIUM).color(t.color(T::Text)),
            self.run_state(run),
            Space::new().width(Length::Fill),
            show
        ]
        .spacing(SPACE_3)
        .align_y(Alignment::Center);
        container(line)
            .padding(Padding { top: SPACE_3, bottom: 0.0, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .into()
    }

    /// The page of a command that runs or has ended.
    pub(crate) fn helm_run_page<'a>(
        &'a self,
        tab: &'a ClusterTab,
        helm: &'a Helm,
        run: &'a Run,
    ) -> Element<'a, Message> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Helm(id, event);
        // While it runs the arrow leaves it running; once it has ended
        // the page is put away.
        let back = match run.is_running() {
            true => widget::icon_button(
                t,
                Icon::ArrowLeft,
                "Back to the releases while it runs",
                Some(send(Event::ShowRun(false))),
            ),
            false => widget::icon_button(t, Icon::ArrowLeft, "Close", Some(send(Event::CloseRun))),
        };
        let mut bar = row![back, widget::title(t, run.title()), self.run_state(run), Space::new().width(Length::Fill)]
            .spacing(SPACE_3)
            .align_y(Alignment::Center);
        if !run.is_running() {
            let label = if helm.plan.is_some() { "Back to the chart" } else { "Close" };
            bar = bar.push(widget::text_button(t, label, Btn::Secondary, Some(send(Event::CloseRun))));
        }
        let mut page = column![column![bar, Space::new().height(SPACE_3), widget::divider_h(t)]].spacing(SPACE_3);

        // How it ended, and what holds it.
        let name = &run.target.name;
        if let Some((_, Err(said))) = &run.ended {
            let said = format!("{} failed. Helm said: {}", run.action.verb(), said.trim());
            page = page.push(widget::banner(t, Banner::Error, said, None));
        }
        let held = run.held();
        if run.is_uninstall() && matches!(run.ended, Some((_, Ok(_)))) {
            page = page.push(match run.remaining() {
                0 if run.all_gone() => {
                    widget::banner(t, Banner::Success, format!("Everything {name} installed is gone"), None)
                }
                0 => widget::banner(t, Banner::Info, format!("Helm has uninstalled {name}"), None),
                1 => widget::banner(
                    t,
                    Banner::Warning,
                    format!("Helm has uninstalled {name}, but one of its objects is still in the cluster"),
                    None,
                ),
                left => widget::banner(
                    t,
                    Banner::Warning,
                    format!("Helm has uninstalled {name}, but {left} of its objects are still in the cluster"),
                    None,
                ),
            });
        }
        if !held.is_empty() {
            let heading = match (run.is_running(), held.len()) {
                (true, 1) => "One object holds this back".to_string(),
                (true, count) => format!("{count} objects hold this back"),
                (false, 1) => "One object is not as it should be".to_string(),
                (false, count) => format!("{count} objects are not as they should be"),
            };
            let mut lines = column![text(heading).size(UI).font(font::UI_SEMIBOLD).color(t.color(T::Text))].spacing(2);
            for one in held.iter().take(HELD_SHOWN) {
                let said = match one.word.strip_prefix("Deleting, held by ") {
                    Some(finalizers) => format!(
                        "{} {} cannot be deleted: it is held by {finalizers}. It stays until whatever set that \
                         finalizer takes it away, or the finalizer is removed from the object by hand.",
                        one.kind, one.name
                    ),
                    None => format!("{} {}: {}", one.kind, one.name, one.word),
                };
                lines = lines.push(text(said).size(UI).color(t.color(T::Text)));
            }
            if held.len() > HELD_SHOWN {
                lines = lines.push(widget::muted(t, format!("and {} more, below", held.len() - HELD_SHOWN)));
            }
            let mark = widget::icon(t, Icon::TriangleAlert, ICON_MD, T::Warning);
            page = page.push(
                container(row![mark, lines].spacing(SPACE_2))
                    .width(Length::Fill)
                    .padding(Padding::from([SPACE_2, SPACE_3]))
                    .style(style::banner(t, Banner::Warning)),
            );
        }

        // The objects of the release, live.
        let objects: Element<'a, Message> = match &run.live {
            None if run.is_running() => widget::muted(t, "Helm has not stored the release yet."),
            None => widget::muted(t, "Helm stored no release, so there are no objects to follow."),
            Some(live) if live.len() == 0 => widget::muted(t, "The release holds no objects."),
            Some(live) => {
                let columns: &'static [Column] = COLUMNS.get_or_init(columns);
                Table::new(t, columns, live.len(), move |position| {
                    let Some(line) = live.line(position) else { return Vec::new() };
                    let icon = match line.container {
                        Some(_) => Icon::by_name("container"),
                        None => crate::icons::icon_of(&line.kind, line.custom),
                    };
                    let name = Cell::Tree(TreeCell {
                        flag: None,
                        depth: line.depth,
                        toggle: line.toggle,
                        icon,
                        kind: Cow::Borrowed(line.kind.as_str()),
                        label: Cow::Borrowed(line.name.as_str()),
                        badge: None,
                        status: None,
                        note: false,
                        aside: None,
                    });
                    vec![
                        name,
                        match run.word(line) {
                            Some((level, word)) => Cell::Status(status_of(level), Cow::Owned(word)),
                            None => Cell::Secondary(Cow::Borrowed("Loading\u{2026}")),
                        },
                        line.ready.as_deref().map_or(Cell::Empty, |ready| Cell::Number(Cow::Borrowed(ready))),
                        Cell::Secondary(Cow::Borrowed(line.kind.as_str())),
                    ]
                })
                .offset(live.offset)
                .dimmed(move |position| live.line(position).is_some_and(|line| line.missing))
                .on_toggle(move |position| Message::Helm(id, Event::RunToggle(position)))
                .on_scroll(move |offset, _| Message::Helm(id, Event::RunListed(offset)))
                .on_select(move |position| Message::Helm(id, Event::RunToggle(position)))
                .view()
            }
        };
        page = page.push(container(detail::section(t, "Objects of the release", objects)).height(Length::Fill));

        // What Helm says, the newest line in view.
        let said: Element<'a, Message> = if run.said.is_empty() {
            widget::muted(t, if run.is_running() { "Helm has said nothing yet." } else { "Helm said nothing." })
        } else {
            let lines = column(run.said.iter().map(|line| {
                text(line.as_str())
                    .size(MONO)
                    .font(font::MONO)
                    .color(t.color(T::TextSecondary))
                    .wrapping(Wrapping::WordOrGlyph)
                    .into()
            }))
            .spacing(2);
            scrollable(container(lines).width(Length::Fill).padding(Padding::from([SPACE_2, SPACE_3])))
                .direction(plancia_ui::scroll::vertical())
                .anchor_bottom()
                .width(Length::Fill)
                .height(SAID_HEIGHT)
                .style(style::scroll(t))
                .into()
        };
        page =
            page.push(detail::section(t, "Helm says", container(said).width(Length::Fill).style(style::code_frame(t))));
        container(page.width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: SPACE_4, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}
