//! The command palette: a search field over the window and, under it, the
//! rows that match what is typed. A row is anything that has a name and
//! does something: a view, a cluster, a command, an automation.
//!
//! The palette does not know what its rows do. The application builds the
//! [`Entry`] list when the palette opens, keeps a [`State`], shows
//! [`view`] as a layer over the window and passes every [`Event`] to
//! [`State::update`], which says what to run.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, mouse_area, opaque, row, scrollable, stack, text, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style, tip, widget};

/// The widget id of the search field, to give it the keyboard.
pub const SEARCH_ID: &str = "palette-search";
/// The widget id of the scrolling list of rows.
pub const LIST_ID: &str = "palette-list";
/// The most rows the list builds; typing narrows a longer one.
pub const MAX_ROWS: usize = 50;
/// The rows the list shows before it scrolls.
pub const VISIBLE_ROWS: usize = 12;
/// How far Page Up and Page Down move.
pub const PAGE: i32 = 10;
/// The width of the palette where the window has the room.
pub const WIDTH: f32 = 560.0;
/// How far under the top of the window the palette starts.
pub const TOP: f32 = 72.0;
/// The height of the search row.
const SEARCH_HEIGHT: f32 = 40.0;
/// The least room left between the palette and the edges of the window.
const MARGIN: f32 = SPACE_5;

/// What is written at the right of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hint {
    /// What kind of thing the row is: "View", "Cluster", "Pod".
    Kind(String),
    /// The shortcut of a command, e.g. `Ctrl+,`.
    Keys(String),
}

/// One row the palette can show.
#[derive(Debug, Clone)]
pub struct Entry<M> {
    pub icon: Option<Icon>,
    /// The name: what is matched first and shown in the text colour.
    pub label: String,
    /// What the name is about, where the name alone is not enough: the
    /// object a command acts on, the namespace of a resource.
    pub about: String,
    pub hint: Hint,
    /// Deletes or removes something: drawn in `danger-text`.
    pub destructive: bool,
    /// What Enter does.
    pub on_run: M,
    /// Everything the search looks in, in lower case.
    haystack: String,
    /// The name in lower case.
    name: String,
}

impl<M> Entry<M> {
    pub fn new(label: impl Into<String>, hint: Hint, on_run: M) -> Self {
        let mut entry = Self {
            icon: None,
            label: label.into(),
            about: String::new(),
            hint,
            destructive: false,
            on_run,
            haystack: String::new(),
            name: String::new(),
        };
        entry.index();
        entry
    }

    /// A row that is a view, a cluster and the like.
    pub fn of_kind(label: impl Into<String>, kind: &str, on_run: M) -> Self {
        Self::new(label, Hint::Kind(kind.to_string()), on_run)
    }

    pub fn with_icon(mut self, icon: Option<Icon>) -> Self {
        self.icon = icon;
        self
    }

    pub fn about(mut self, about: impl Into<String>) -> Self {
        self.about = about.into();
        self.index();
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    fn index(&mut self) {
        self.name = self.label.to_lowercase();
        // A shortcut is not something to search for; a kind is.
        let kind = match &self.hint {
            Hint::Kind(kind) => kind.as_str(),
            Hint::Keys(_) => "command",
        };
        self.haystack = format!("{} {} {}", self.name, self.about.to_lowercase(), kind.to_lowercase());
    }

    /// How well the row matches the words typed: `None` when a word is
    /// found nowhere in it, else 0 for a name that starts with what was
    /// typed, 1 for a name with a word that starts with it, 2 for the rest.
    fn rank(&self, needle: &str, words: &[&str]) -> Option<u8> {
        if !words.iter().all(|word| self.haystack.contains(word)) {
            return None;
        }
        let first = words.first().copied().unwrap_or_default();
        Some(if self.name.starts_with(needle) {
            0
        } else if word_starts(&self.name, first) {
            1
        } else {
            2
        })
    }
}

/// Whether a word of `name` starts with `prefix`. Words are parted by
/// anything that is not a letter or a digit, so `kube-system` has two.
fn word_starts(name: &str, prefix: &str) -> bool {
    !prefix.is_empty() && name.split(|c: char| !c.is_alphanumeric()).any(|word| word.starts_with(prefix))
}

/// The rows that match `search`, as positions in `entries`: the best
/// first, and in the order given among those that match alike. Nothing
/// typed matches every row.
pub fn matches<M>(entries: &[Entry<M>], search: &str) -> Vec<usize> {
    let needle = search.trim().to_lowercase();
    if needle.is_empty() {
        return (0..entries.len()).collect();
    }
    let words: Vec<&str> = needle.split_whitespace().collect();
    let mut found: Vec<(u8, usize)> = entries
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| entry.rank(&needle, &words).map(|rank| (rank, index)))
        .collect();
    // Stable: rows that match alike keep the order they were given in.
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, index)| index).collect()
}

/// What happened in the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The search text changed.
    Search(String),
    /// Up, Down, Page Up or Page Down: move the keyboard's row by this much.
    Move(i32),
    /// Enter: run the row the keyboard is on.
    Submit,
    /// The row at this position of the list was pressed.
    Press(usize),
    /// Escape, or a press outside.
    Close,
}

/// What the application has to do after an event.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// Nothing but to draw again.
    None,
    /// The keyboard's row moved: scroll the list to this offset.
    Scroll(f32),
    /// Close the palette and run the entry at this position of the entries.
    Run(usize),
    /// Close the palette.
    Close,
}

/// What is typed, the rows that match it and the row the keyboard is on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub search: String,
    /// The matching rows, as positions in the entries.
    pub found: Vec<usize>,
    /// The row the keyboard is on, as a position in `found`.
    pub cursor: usize,
    /// The first row the list shows, as far as the keyboard moved it.
    top: usize,
}

impl State {
    /// A palette that just opened over `entries`.
    pub fn open<M>(entries: &[Entry<M>]) -> Self {
        Self { found: matches(entries, ""), ..Self::default() }
    }

    /// How many rows the list builds.
    pub fn shown(&self) -> usize {
        self.found.len().min(MAX_ROWS)
    }

    pub fn update<M>(&mut self, event: Event, entries: &[Entry<M>]) -> Outcome {
        match event {
            Event::Search(search) => {
                self.found = matches(entries, &search);
                self.search = search;
                self.cursor = 0;
                self.top = 0;
                Outcome::Scroll(0.0)
            }
            Event::Move(by) => {
                let shown = self.shown() as i32;
                if shown == 0 {
                    return Outcome::None;
                }
                let at = self.cursor as i32 + by;
                // One step past an end goes round; a page stops at it.
                self.cursor = if by.abs() == 1 { at.rem_euclid(shown) } else { at.clamp(0, shown - 1) } as usize;
                if self.cursor < self.top {
                    self.top = self.cursor;
                } else if self.cursor >= self.top + VISIBLE_ROWS {
                    self.top = self.cursor + 1 - VISIBLE_ROWS;
                }
                Outcome::Scroll(self.top as f32 * MENU_ITEM_HEIGHT)
            }
            Event::Submit => match self.found.get(self.cursor).filter(|_| self.cursor < self.shown()) {
                Some(entry) => Outcome::Run(*entry),
                None => Outcome::None,
            },
            Event::Press(position) => match self.found.get(position) {
                Some(entry) => Outcome::Run(*entry),
                None => Outcome::None,
            },
            Event::Close => Outcome::Close,
        }
    }
}

/// The width of the palette in a window this wide.
pub fn width(window: f32) -> f32 {
    WIDTH.min((window - 2.0 * MARGIN).max(0.0))
}

fn one_row<'a, M: Clone + 'a>(theme: &'a Theme, entry: &'a Entry<M>, current: bool, on_press: M) -> Element<'a, M> {
    let ink = if entry.destructive { T::DangerText } else { T::Text };
    let glyph: Element<'a, M> = match entry.icon {
        Some(icon) => {
            widget::icon(theme, icon, ICON_MD, if entry.destructive { T::DangerText } else { T::TextSecondary })
        }
        // The slot stays, so the names line up.
        None => Space::new().width(ICON_MD).into(),
    };
    let mut name = row![text(entry.label.as_str()).size(UI).color(theme.color(ink)).wrapping(Wrapping::None)]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
    if !entry.about.is_empty() {
        name = name.push(
            text(entry.about.as_str())
                .size(MONO)
                .font(font::MONO)
                .color(theme.color(T::TextSecondary))
                .wrapping(Wrapping::None),
        );
    }
    let hint = match &entry.hint {
        Hint::Kind(kind) => text(kind.as_str()).size(UI_SMALL),
        Hint::Keys(keys) => text(keys.as_str()).size(MONO).font(font::MONO),
    }
    .color(theme.color(T::TextSecondary))
    .wrapping(Wrapping::None);
    button(
        row![glyph, container(name).width(Length::Fill).clip(true), hint]
            .spacing(SPACE_2)
            .align_y(Alignment::Center)
            .height(Length::Fill)
            .padding(Padding::from([0.0, SPACE_2])),
    )
    .width(Length::Fill)
    .height(MENU_ITEM_HEIGHT)
    .padding(0)
    .style(style::picker_row(theme, current))
    .on_press(on_press)
    .into()
}

/// The palette as a layer over the whole window: the dimmed ground, which
/// closes it when pressed, and the palette itself near the top.
pub fn view<'a, M: Clone + 'a>(
    theme: &'a Theme,
    state: &'a State,
    entries: &'a [Entry<M>],
    window_width: f32,
    on_event: impl Fn(Event) -> M + 'a,
) -> Element<'a, M> {
    let on_event = std::rc::Rc::new(on_event);
    let search = text_input("Go to a view, a cluster or a namespace, or run a command", &state.search)
        .id(SEARCH_ID)
        .size(UI)
        .padding(Padding::from([5.0, 0.0]))
        .style(style::palette_field(theme))
        .on_input({
            let on_event = on_event.clone();
            move |value| on_event(Event::Search(value))
        })
        .on_submit(on_event(Event::Submit));
    let field = row![widget::icon(theme, Icon::Search, ICON_MD, T::TextSecondary), search]
        .spacing(SPACE_2)
        .align_y(Alignment::Center)
        .height(SEARCH_HEIGHT)
        .padding(Padding::from([0.0, SPACE_3]));

    let shown = state.shown();
    let body: Element<'a, M> = if shown == 0 {
        container(
            text(format!("Nothing matches \u{201c}{}\u{201d}", state.search.trim()))
                .size(UI)
                .color(theme.color(T::TextSecondary)),
        )
        .padding(Padding::from([SPACE_2 + 2.0, SPACE_3]))
        .into()
    } else {
        let rows = state.found.iter().take(MAX_ROWS).enumerate().filter_map(|(position, index)| {
            let entry = entries.get(*index)?;
            Some(one_row(theme, entry, position == state.cursor, on_event(Event::Press(position))))
        });
        let height = shown.min(VISIBLE_ROWS) as f32 * MENU_ITEM_HEIGHT;
        container(
            scrollable(column(rows))
                .id(LIST_ID)
                .direction(crate::scroll::vertical())
                .height(height)
                .style(style::scroll(theme)),
        )
        .padding(SPACE_1)
        .into()
    };

    let key = |keys: &'static str, does: &'static str| -> Element<'a, M> {
        row![tip::key_caps(theme, keys), text(does).size(UI_SMALL).color(theme.color(T::TextSecondary))]
            .spacing(SPACE_1)
            .align_y(Alignment::Center)
            .into()
    };
    let count = match state.found.len() {
        all if all > shown => format!("{shown} of {all}"),
        all => all.to_string(),
    };
    let footer = row![
        key("Enter", "run"),
        key("\u{2191}+\u{2193}", "move"),
        key("Esc", "close"),
        Space::new().width(Length::Fill),
        text(count).size(UI_SMALL).font(font::MONO).color(theme.color(T::TextSecondary)),
    ]
    .spacing(SPACE_3)
    .align_y(Alignment::Center)
    .padding(Padding::from([SPACE_1 + 2.0, SPACE_3]));

    let card = container(column![field, widget::divider_h(theme), body, widget::divider_h(theme), footer])
        .width(width(window_width))
        .style(style::dialog(theme));
    let backdrop =
        mouse_area(container(Space::new()).width(Length::Fill).height(Length::Fill).style(style::scrim(theme)))
            .on_press(on_event(Event::Close));
    stack![backdrop, container(opaque(card)).center_x(Length::Fill).padding(Padding { top: TOP, ..Padding::ZERO }),]
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries() -> Vec<Entry<u8>> {
        vec![
            Entry::of_kind("Restart", "Deployment", 0).about("coredns"),
            Entry::of_kind("Pods", "View", 1),
            Entry::of_kind("ReplicaSets", "View", 2),
            Entry::of_kind("Resource quotas", "View", 3),
            Entry::of_kind("dev", "Cluster", 4),
            Entry::of_kind("Show only kube-system", "Namespace", 5),
            Entry::new("Settings", Hint::Keys("Ctrl+,".into()), 6),
            Entry::of_kind("coredns-6799fbcd5-m8xkq", "Pod", 7).about("kube-system"),
        ]
    }

    fn labels(entries: &[Entry<u8>], search: &str) -> Vec<String> {
        matches(entries, search).into_iter().map(|index| entries[index].label.clone()).collect()
    }

    #[test]
    fn nothing_typed_lists_everything_in_the_order_given() {
        let entries = entries();
        assert_eq!(matches(&entries, "  "), (0..entries.len()).collect::<Vec<_>>());
    }

    #[test]
    fn a_name_that_starts_with_what_is_typed_comes_first() {
        let entries = entries();
        // "re": three names start with it, in the order given; then the
        // name with a word that starts with it would follow, then the rest.
        assert_eq!(labels(&entries, "re"), ["Restart", "ReplicaSets", "Resource quotas", "coredns-6799fbcd5-m8xkq"]);
        // A word inside a name counts before a mere part of one.
        assert_eq!(labels(&entries, "sys"), ["Show only kube-system", "coredns-6799fbcd5-m8xkq"]);
        assert_eq!(labels(&entries, "SET"), ["Settings", "ReplicaSets"]);
    }

    #[test]
    fn every_word_must_be_found_and_the_kind_and_the_object_count() {
        let entries = entries();
        assert_eq!(labels(&entries, "pod kube"), ["coredns-6799fbcd5-m8xkq"]);
        assert_eq!(labels(&entries, "restart coredns"), ["Restart"]);
        assert_eq!(labels(&entries, "view"), ["Pods", "ReplicaSets", "Resource quotas"]);
        // A shortcut is not searched, but its row is a command.
        assert!(labels(&entries, "ctrl").is_empty());
        assert_eq!(labels(&entries, "command"), ["Settings"]);
        assert!(labels(&entries, "nothing here").is_empty());
    }

    #[test]
    fn the_keyboard_moves_round_and_enter_runs_the_row_it_is_on() {
        let entries = entries();
        let mut state = State::open(&entries);
        assert_eq!((state.cursor, state.found.len()), (0, 8));
        assert_eq!(state.update(Event::Move(-1), &entries), Outcome::Scroll(0.0));
        assert_eq!(state.cursor, 7, "Up on the first row goes to the last");
        state.update(Event::Move(1), &entries);
        assert_eq!(state.cursor, 0);
        state.update(Event::Move(PAGE), &entries);
        assert_eq!(state.cursor, 7, "a page stops at the end");
        state.update(Event::Search("re".into()), &entries);
        assert_eq!(state.cursor, 0, "typing puts the keyboard on the best match");
        state.update(Event::Move(1), &entries);
        assert_eq!(state.update(Event::Submit, &entries), Outcome::Run(2));
        assert_eq!(state.update(Event::Press(0), &entries), Outcome::Run(0));
        assert_eq!(state.update(Event::Close, &entries), Outcome::Close);
        state.update(Event::Search("zzz".into()), &entries);
        assert_eq!(state.update(Event::Submit, &entries), Outcome::None);
        assert_eq!(state.update(Event::Move(1), &entries), Outcome::None);
    }

    #[test]
    fn the_list_scrolls_to_keep_the_keyboard_row_in_sight() {
        let many: Vec<Entry<u8>> = (0..80).map(|i| Entry::of_kind(format!("pod-{i:02}"), "Pod", 0)).collect();
        let mut state = State::open(&many);
        assert_eq!(state.shown(), MAX_ROWS);
        for _ in 0..VISIBLE_ROWS - 1 {
            assert_eq!(state.update(Event::Move(1), &many), Outcome::Scroll(0.0));
        }
        assert_eq!(state.update(Event::Move(1), &many), Outcome::Scroll(MENU_ITEM_HEIGHT));
        // Round to the last row that is built, not to the last match.
        state.update(Event::Search(String::new()), &many);
        state.update(Event::Move(-1), &many);
        assert_eq!(state.cursor, MAX_ROWS - 1);
        assert_eq!(
            state.update(Event::Move(0), &many),
            Outcome::Scroll((MAX_ROWS - VISIBLE_ROWS) as f32 * MENU_ITEM_HEIGHT)
        );
    }

    #[test]
    fn matching_stays_quick_with_thousands_of_rows() {
        let many: Vec<Entry<u8>> =
            (0..5000).map(|i| Entry::of_kind(format!("web-{i:04}-7d9f"), "Pod", 0).about("shop")).collect();
        let started = std::time::Instant::now();
        for needle in ["w", "web-1", "web-19 shop", "7d9f", "zzz"] {
            let found = matches(&many, needle);
            assert!(needle == "zzz" || !found.is_empty());
        }
        assert!(started.elapsed() < std::time::Duration::from_millis(250), "{:?}", started.elapsed());
    }

    #[test]
    fn the_palette_is_narrower_in_a_narrow_window() {
        assert_eq!(width(1200.0), WIDTH);
        assert_eq!(width(500.0), 500.0 - 2.0 * MARGIN);
    }
}
