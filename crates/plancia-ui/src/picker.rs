//! A picker for any number of names out of many: a closed button that
//! says what is chosen, and a menu with a search field and a checkbox per
//! name. Nothing checked means all of them.
//!
//! The picker does not know where it is mounted. The application keeps a
//! [`State`] and the set of chosen names, shows [`closed`] wherever the
//! choice belongs, at whatever width, and [`menu`] as a layer below or
//! above it while the state is open, and passes every [`Event`] to
//! [`State::update`].

use std::collections::BTreeSet;

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, style, tip, widget};

/// The widget id of the menu's search field, to focus it when it opens.
pub const SEARCH_ID: &str = "picker-search";
/// The most rows the menu builds; the search narrows a longer list.
pub const MAX_ROWS: usize = 200;

/// What happened in a picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The closed picker was pressed.
    Open,
    /// Escape, or a press outside the menu.
    Close,
    /// The search text changed.
    Search(String),
    /// A name's row was pressed.
    Toggle(String),
    /// The row for all names was pressed.
    All,
    /// "Clear" was pressed.
    Clear,
    /// Up or Down: move the keyboard's row by this much.
    Move(i32),
    /// Space: check or uncheck the keyboard's row.
    Check,
    /// Enter: check or uncheck the keyboard's row and close.
    Confirm,
}

/// Whether the menu is open, what is typed in its search field and which
/// row the keyboard is on (0 is the row for all names).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct State {
    pub open: bool,
    pub search: String,
    pub cursor: usize,
}

/// The names that contain `search`, ignoring case: those that start with
/// it first, each group in the order given.
pub fn matches<'a>(names: &'a [String], search: &str) -> Vec<&'a str> {
    let needle = search.trim().to_lowercase();
    if needle.is_empty() {
        return names.iter().map(String::as_str).collect();
    }
    let lower: Vec<String> = names.iter().map(|n| n.to_lowercase()).collect();
    let starts = names.iter().zip(&lower).filter(|(_, l)| l.starts_with(&needle));
    let contains = names.iter().zip(&lower).filter(|(_, l)| !l.starts_with(&needle) && l.contains(&needle));
    starts.chain(contains).map(|(name, _)| name.as_str()).collect()
}

/// What the closed picker says: `all` for nothing chosen, the one name,
/// or how many `noun` are chosen ("3 namespaces"); never a list of names,
/// which the tooltip gives.
pub fn summary(chosen: &BTreeSet<String>, all: &str, noun: &str) -> String {
    match chosen.len() {
        0 => all.to_string(),
        1 => chosen.iter().next().cloned().unwrap_or_default(),
        count => format!("{count} {noun}"),
    }
}

impl State {
    /// Apply an event to the state and to the set of chosen names.
    /// Returns whether the choice changed.
    pub fn update(&mut self, event: Event, names: &[String], chosen: &mut BTreeSet<String>) -> bool {
        let before = chosen.clone();
        let toggle = |chosen: &mut BTreeSet<String>, name: &str| {
            if !chosen.remove(name) {
                chosen.insert(name.to_string());
            }
        };
        match event {
            Event::Open => {
                *self = State { open: !self.open, ..State::default() };
            }
            Event::Close => *self = State::default(),
            Event::Search(search) => {
                self.search = search;
                // Typing puts the keyboard on the first match.
                self.cursor = usize::from(!self.search.trim().is_empty());
            }
            Event::Toggle(name) => toggle(chosen, &name),
            Event::All | Event::Clear => chosen.clear(),
            Event::Move(by) => {
                let last = matches(names, &self.search).len().min(MAX_ROWS);
                self.cursor = (self.cursor as i64 + by as i64).clamp(0, last as i64) as usize;
            }
            Event::Check | Event::Confirm => {
                let confirm = event == Event::Confirm;
                match self.cursor.checked_sub(1) {
                    None => chosen.clear(),
                    Some(index) => {
                        if let Some(name) = matches(names, &self.search).get(index) {
                            toggle(chosen, name);
                        }
                    }
                }
                if confirm {
                    *self = State::default();
                }
            }
        }
        *chosen != before
    }
}

/// A checkbox, drawn only: the row around it takes the press.
fn checkbox<'a, M: 'a>(theme: &'a Theme, checked: bool) -> Element<'a, M> {
    let mark: Element<'a, M> =
        if checked { widget::icon(theme, Icon::Check, ICON_XS, T::Bg) } else { Space::new().into() };
    container(mark).center(CHECKBOX).style(style::checkbox(theme, checked)).into()
}

/// The closed picker: a field that says what is chosen, with the chosen
/// names in a tooltip. `all` is the wording for nothing chosen, e.g. "All
/// namespaces", and `noun` what the names are in the plural; `width` is
/// the field's width, so it fits a toolbar or the foot of a menu;
/// `trailing` names the icon on the right (e.g. `chevron-down`, or
/// `chevrons-up-down` where the menu opens upward).
#[allow(clippy::too_many_arguments)]
pub fn closed<'a, M: Clone + 'a>(
    theme: &'a Theme,
    chosen: &BTreeSet<String>,
    all: &str,
    noun: &str,
    open: bool,
    width: impl Into<Length>,
    trailing: &str,
    on_press: M,
) -> Element<'a, M> {
    let mut content = row![].spacing(SPACE_2).align_y(Alignment::Center).height(Length::Fill);
    if let Some(glyph) = Icon::by_name("square-dashed") {
        content = content.push(widget::icon(theme, glyph, ICON_SM, T::TextSecondary));
    }
    content = content.push(
        container(text(summary(chosen, all, noun)).size(UI).wrapping(Wrapping::None)).width(Length::Fill).clip(true),
    );
    let trailing = Icon::by_name(trailing).unwrap_or(Icon::ChevronDown);
    content = content.push(widget::icon(theme, trailing, ICON_SM, T::TextSecondary));
    let field: Element<'a, M> = button(content)
        .width(width)
        .height(CONTROL_HEIGHT)
        .padding(Padding::from([0.0, SPACE_2]))
        .style(style::picker(theme, open))
        .on_press(on_press)
        .into();
    // While the menu is open the names are in it; a tooltip would cover it.
    if chosen.is_empty() || open {
        field
    } else {
        tip::tip(theme, field, chosen.iter().cloned().collect::<Vec<_>>().join("\n"))
    }
}

/// The picker where there is no room for a field, e.g. in a collapsed
/// sidebar: a 32 px button with the picker's icon and, when something is
/// chosen, how many on a neutral badge. The tooltip says what is chosen.
pub fn compact<'a, M: Clone + 'a>(
    theme: &'a Theme,
    chosen: &BTreeSet<String>,
    all: &str,
    open: bool,
    on_press: M,
) -> Element<'a, M> {
    let glyph = Icon::by_name("square-dashed").unwrap_or(Icon::ChevronDown);
    let icon = container(widget::icon(theme, glyph, ICON_MD, T::TextSecondary)).center(Length::Fill);
    let face: Element<'a, M> = if chosen.is_empty() {
        icon.into()
    } else {
        let badge = container(text(chosen.len().to_string()).size(TABLE_HEADER).font(font::UI_SEMIBOLD))
            .padding(Padding::from([0.0, SPACE_1]))
            .style(style::count_badge(theme));
        iced::widget::stack![icon, container(badge).align_right(Length::Fill).align_top(Length::Fill)].into()
    };
    let button: Element<'a, M> = button(face)
        .width(COMPACT_PICKER)
        .height(COMPACT_PICKER)
        .padding(0)
        .style(style::picker(theme, open))
        .on_press(on_press)
        .into();
    let label = if chosen.is_empty() { all.to_string() } else { chosen.iter().cloned().collect::<Vec<_>>().join("\n") };
    if open { button } else { tip::tip(theme, button, label) }
}

/// The open menu. `names` are all the names there are, `noun` what they
/// are in the plural ("namespaces"), `all` the wording for nothing chosen.
/// `count` gives the number to show at the right of a name's row, e.g.
/// how many objects of the current view it holds, or `None` for no number.
#[allow(clippy::too_many_arguments)]
pub fn menu<'a, M: Clone + 'a>(
    theme: &'a Theme,
    state: &State,
    names: &'a [String],
    chosen: &BTreeSet<String>,
    noun: &str,
    all: &str,
    count: impl Fn(&str) -> Option<usize>,
    on_event: impl Fn(Event) -> M + 'a,
) -> Element<'a, M> {
    let on_event = std::rc::Rc::new(on_event);
    let found = matches(names, &state.search);
    let line = |cursor: usize, checked: bool, label: Element<'a, M>, event: Event| -> Element<'a, M> {
        button(
            row![checkbox(theme, checked), label]
                .spacing(SPACE_2)
                .align_y(Alignment::Center)
                .height(Length::Fill)
                .padding(Padding::from([0.0, SPACE_2])),
        )
        .width(Length::Fill)
        .height(PICKER_ROW_HEIGHT)
        .padding(0)
        .style(style::picker_row(theme, state.cursor == cursor))
        .on_press(on_event(event))
        .into()
    };

    // A space cannot be part of a name, so in the search field it checks
    // the keyboard's row instead.
    let search = text_input(&format!("Search {} {noun}", names.len()), &state.search)
        .id(SEARCH_ID)
        .size(UI)
        .padding(Padding::from([5.0, SPACE_2]))
        .style(style::menu_field(theme))
        .on_input({
            let (typed, on_event) = (state.search.len(), on_event.clone());
            move |value: String| {
                if value.len() == typed + 1 && value.ends_with(' ') {
                    on_event(Event::Check)
                } else {
                    on_event(Event::Search(value))
                }
            }
        })
        .on_submit(on_event(Event::Confirm));

    let mut list = column![].spacing(2);
    for (index, name) in found.iter().take(MAX_ROWS).enumerate() {
        let label = text(*name).size(MONO).font(font::MONO).wrapping(Wrapping::None);
        let label: Element<'a, M> = match count(name) {
            // Secondary, not muted: the row sits on a raised ground.
            Some(count) => row![
                container(label).width(Length::Fill).clip(true),
                text(count.to_string()).size(MONO).font(font::MONO).color(theme.color(T::TextSecondary)),
                Space::new().width(SPACE_2),
            ]
            .align_y(Alignment::Center)
            .into(),
            None => label.into(),
        };
        list = list.push(line(index + 1, chosen.contains(*name), label, Event::Toggle(name.to_string())));
    }
    let body: Element<'a, M> = if found.is_empty() {
        container(
            text(format!("No {} matches", noun.trim_end_matches('s'))).size(UI).color(theme.color(T::TextSecondary)),
        )
        .padding(Padding::from([SPACE_2, SPACE_2]))
        .into()
    } else {
        if found.len() > MAX_ROWS {
            list = list.push(
                container(
                    text(format!("{} more: search to narrow the list", found.len() - MAX_ROWS))
                        .size(UI_SMALL)
                        .color(theme.color(T::TextSecondary)),
                )
                .padding(Padding::from([SPACE_1, SPACE_2])),
            );
        }
        let height = (found.len().min(MAX_ROWS) as f32).min(PICKER_ROWS) * (PICKER_ROW_HEIGHT + 2.0);
        scrollable(list).direction(crate::scroll::vertical()).height(height).style(style::scroll(theme)).into()
    };

    let footer = row![
        text(format!("{} of {} selected", chosen.len(), names.len()))
            .size(UI_SMALL)
            .color(theme.color(T::TextSecondary)),
        Space::new().width(Length::Fill),
        button(text("Clear").size(UI_SMALL).font(font::UI_MEDIUM))
            .padding(Padding::from([2.0, SPACE_1]))
            .style(style::link(theme))
            .on_press_maybe((!chosen.is_empty()).then(|| on_event(Event::Clear))),
    ]
    .align_y(Alignment::Center)
    .padding(Padding::from([SPACE_1, SPACE_2]));

    let all_row = line(0, chosen.is_empty(), text(all.to_string()).size(UI).into(), Event::All);
    container(
        column![
            container(search).padding(SPACE_2),
            container(column![all_row].padding(Padding::from([0.0, SPACE_1]))),
            container(widget::divider_h(theme)).padding(Padding::from([SPACE_1, 0.0])),
            container(body).padding(Padding::from([0.0, SPACE_1])),
            container(widget::divider_h(theme)).padding(Padding { top: SPACE_1, ..Padding::ZERO }),
            footer,
        ]
        .width(Length::Fill),
    )
    .width(PICKER_MENU_WIDTH)
    .style(style::popover(theme, RADIUS_MD))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Vec<String> {
        ["default", "kube-system", "shop", "shop-staging", "workshop", "payments"].map(String::from).to_vec()
    }

    #[test]
    fn search_ignores_case_and_puts_prefixes_first() {
        let names = names();
        assert_eq!(matches(&names, ""), ["default", "kube-system", "shop", "shop-staging", "workshop", "payments"]);
        assert_eq!(matches(&names, "  SHOP "), ["shop", "shop-staging", "workshop"]);
        assert_eq!(matches(&names, "sys"), ["kube-system"]);
        assert!(matches(&names, "nothing").is_empty());
    }

    #[test]
    fn search_stays_quick_with_hundreds_of_names() {
        let many: Vec<String> = (0..2000).map(|i| format!("team-{i:04}-apps")).collect();
        let started = std::time::Instant::now();
        for needle in ["t", "te", "team-1", "team-19", "team-199", "apps", "zzz"] {
            let found = matches(&many, needle);
            assert!(needle == "zzz" || !found.is_empty());
        }
        assert!(started.elapsed() < std::time::Duration::from_millis(200), "{:?}", started.elapsed());
        assert_eq!(matches(&many, "team-199").len(), 10);
    }

    #[test]
    fn nothing_chosen_means_all() {
        let names = names();
        let mut chosen = BTreeSet::new();
        let mut state = State::default();
        assert_eq!(summary(&chosen, "All namespaces", "namespaces"), "All namespaces");

        assert!(!state.update(Event::Open, &names, &mut chosen));
        assert!(state.open);
        assert!(state.update(Event::Toggle("shop".into()), &names, &mut chosen));
        assert!(state.update(Event::Toggle("default".into()), &names, &mut chosen));
        assert_eq!(summary(&chosen, "All namespaces", "namespaces"), "2 namespaces");
        // Unchecking one, then "all", which unchecks the rest.
        assert!(state.update(Event::Toggle("default".into()), &names, &mut chosen));
        assert_eq!(summary(&chosen, "All namespaces", "namespaces"), "shop");
        assert!(state.update(Event::All, &names, &mut chosen));
        assert!(chosen.is_empty());
        assert!(!state.update(Event::Clear, &names, &mut chosen), "clearing nothing changes nothing");
        assert!(state.open, "choosing keeps the menu open");
        state.update(Event::Close, &names, &mut chosen);
        assert_eq!(state, State::default());
    }

    #[test]
    fn the_keyboard_moves_checks_and_confirms() {
        let names = names();
        let mut chosen = BTreeSet::new();
        let mut state = State::default();
        state.update(Event::Open, &names, &mut chosen);
        state.update(Event::Search("shop".into()), &names, &mut chosen);
        assert_eq!(state.cursor, 1, "typing puts the keyboard on the first match");
        assert!(state.update(Event::Check, &names, &mut chosen));
        assert_eq!(chosen.iter().collect::<Vec<_>>(), ["shop"]);

        state.update(Event::Move(1), &names, &mut chosen);
        state.update(Event::Move(5), &names, &mut chosen);
        assert_eq!(state.cursor, 3, "no further than the last match");
        assert!(state.update(Event::Confirm, &names, &mut chosen));
        assert_eq!(chosen.iter().collect::<Vec<_>>(), ["shop", "workshop"]);
        assert!(!state.open, "Enter closes the menu");

        // Row 0 is "all": confirming it clears the choice.
        state.update(Event::Open, &names, &mut chosen);
        state.update(Event::Move(-3), &names, &mut chosen);
        assert_eq!(state.cursor, 0);
        assert!(state.update(Event::Confirm, &names, &mut chosen));
        assert!(chosen.is_empty());
    }
}
