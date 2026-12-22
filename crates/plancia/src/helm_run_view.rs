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
/// How many objects show before their list scrolls.
const OBJECTS_SHOWN: usize = 8;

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
    /// so long, done, failed. Done with objects of the release still in
    /// the cluster is not the green of all is well.
    fn run_state<'a>(&'a self, run: &'a Run) -> Element<'a, Message> {
        let t = self.theme();
        let took = age(run.seconds(self.now));
        match &run.ended {
            None => row![
                widget::icon(t, Icon::LoaderCircle, ICON_MD, T::TextSecondary),
                text(format!("Helm has been running for {took}")).size(UI).color(t.color(T::TextSecondary)),
            ]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .into(),
            Some((_, Ok(_))) => {
                let left = run.is_uninstall() && run.remaining() > 0;
                let mark = if left || !run.held().is_empty() { Status::Warning } else { Status::Ok };
                plancia_ui::status::status(t, mark, format!("Helm was done in {took}"))
            }
            Some((_, Err(_))) => plancia_ui::status::status(t, Status::Error, format!("Helm failed after {took}")),
        }
    }

    /// One banner for what is in the way: what is left or holds the
    /// command, why, and what ends it.
    fn run_held<'a>(&'a self, run: &'a Run) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let name = &run.target.name;
        let counted = |count: usize| if count == 1 { "One object".to_string() } else { format!("{count} objects") };
        let uninstalled = run.is_uninstall() && matches!(run.ended, Some((_, Ok(_))));
        // After an uninstall everything still there counts; otherwise
        // what says something is wrong.
        let (heading, listed) = if uninstalled {
            let left = run.left();
            let heading = match left.len() {
                0 if run.all_gone() => {
                    let said = format!("Everything {name} installed is gone");
                    return Some(widget::banner(t, Banner::Success, said, None));
                }
                0 => return None,
                1 => "One object is still in the cluster".to_string(),
                count => format!("{count} objects are still in the cluster"),
            };
            (heading, left)
        } else {
            let held = run.held();
            if held.is_empty() {
                return None;
            }
            let verb = match (run.is_running(), held.len()) {
                (true, 1) => "holds",
                (true, _) => "hold",
                (false, _) => "held",
            };
            (format!("{} {verb} this back", counted(held.len())), held)
        };
        let mut lines = column![text(heading).size(UI).font(font::UI_SEMIBOLD).color(t.color(T::Text))].spacing(2);
        for one in listed.iter().take(HELD_SHOWN) {
            let said = match one.word.strip_prefix("Deleting, held by ") {
                Some(finalizers) => format!(
                    "{} {} cannot be deleted: it is held by {finalizers}. It stays until whatever set that \
                     finalizer takes it away, or the finalizer is removed from the object by hand.",
                    one.kind, one.name
                ),
                None if one.word == "Deleting" => format!("{} {} is still being deleted.", one.kind, one.name),
                None if uninstalled => format!("{} {} is still there: {}.", one.kind, one.name, one.word),
                None => format!("{} {}: {}.", one.kind, one.name, one.word),
            };
            lines = lines.push(text(said).size(UI).color(t.color(T::Text)));
        }
        if listed.len() > HELD_SHOWN {
            lines = lines.push(widget::muted(t, format!("And {} more, below.", listed.len() - HELD_SHOWN)));
        }
        // How long Helm goes on waiting for what does not come up.
        if let (true, Some(patience)) = (run.is_running() && !run.is_uninstall(), run.patience()) {
            let said = format!("Helm keeps waiting for up to {patience} from when it started to wait, then gives up.");
            lines = lines.push(text(said).size(UI).color(t.color(T::TextSecondary)));
        }
        let mark = widget::icon(t, Icon::TriangleAlert, ICON_MD, T::Warning);
        Some(
            container(row![mark, lines].spacing(SPACE_2))
                .width(Length::Fill)
                .padding(Padding::from([SPACE_2, SPACE_3]))
                .style(style::banner(t, Banner::Warning))
                .into(),
        )
    }

    /// The strip over the releases while a command runs out of sight.
    pub(crate) fn helm_run_strip<'a>(&'a self, id: TabId, run: &'a Run) -> Element<'a, Message> {
        let t = self.theme();
        let show = widget::text_button(t, "Show", Btn::Secondary, Some(Message::Helm(id, Event::ShowRun(true))));
        // The warning mark while something holds it.
        let mark: Element<'a, Message> = match run.held().is_empty() {
            true => Space::new().into(),
            false => widget::icon(t, Icon::TriangleAlert, ICON_MD, T::Warning),
        };
        let line = row![
            mark,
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

        // Helm is a command of Plancia's: it ends with it.
        if run.is_running() {
            page = page.push(widget::muted(t, "Closing Plancia ends this command."));
        }
        // How it ended, and what holds it.
        if let Some((_, Err(said))) = &run.ended {
            let said = format!("{} failed. Helm said: {}", run.action.verb(), said.trim());
            page = page.push(widget::banner(t, Banner::Error, said, None));
        }
        if let Some(held) = self.run_held(run) {
            page = page.push(held);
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
        // As tall as its lines, up to a few; what Helm says takes the rest.
        let lines = run.live.as_ref().map_or(0, |live| live.len());
        let objects = match lines {
            0 => container(objects),
            lines => container(objects)
                .height(TABLE_HEADER_HEIGHT + (ROW_HEIGHT + 1.0) * lines.min(OBJECTS_SHOWN) as f32 + SPACE_1),
        };
        page = page.push(detail::section(t, "Objects of the release", objects));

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
                .height(Length::Fill)
                .style(style::scroll(t))
                .into()
        };
        let framed = container(said).width(Length::Fill).height(Length::Fill).style(style::code_frame(t));
        page = page.push(
            column![widget::label(t, "Helm says"), framed].spacing(SPACE_2).width(Length::Fill).height(Length::Fill),
        );
        container(page.width(Length::Fill).height(Length::Fill))
            .padding(Padding { top: SPACE_4, bottom: SPACE_4, left: SPACE_5, right: SPACE_5 })
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }
}
