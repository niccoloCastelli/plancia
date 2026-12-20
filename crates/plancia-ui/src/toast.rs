//! Toasts: short notes about something that just happened, stacked in the
//! bottom-right corner of a view, newest at the bottom.
//!
//! The application keeps a [`Toasts`], pushes onto it, calls
//! [`Toasts::tick`] as time passes and draws [`stack`] as the top layer of
//! a stack. A success goes away by itself after [`LIFETIME`] seconds
//! unless the pointer is on it; a failure stays until it is dismissed.
//! Toasts never take the keyboard.

use iced::widget::text::{LineHeight, Wrapping};
use iced::widget::{Space, button, column, container, mouse_area, row, text};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{drawer, font, measure, style, widget};

/// How long a success stays, in seconds.
pub const LIFETIME: i64 = 5;
/// The most toasts shown at once; older ones wait their turn.
pub const MAX_SHOWN: usize = 3;
/// The width of a toast.
pub const WIDTH: f32 = 360.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Something is under way.
    Running,
    Success,
    Failure,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub id: u64,
    pub kind: Kind,
    /// One line.
    pub text: String,
    /// The label of an action offered on the right, e.g. "Undo".
    pub action: Option<String>,
    /// When it was pushed or last changed, in Unix seconds.
    since: i64,
    hovered: bool,
}

/// The toasts of a view, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Toasts {
    items: Vec<Toast>,
    next: u64,
}

impl Toasts {
    /// Add a toast at time `now` (Unix seconds); returns its id.
    pub fn push(&mut self, kind: Kind, text: impl Into<String>, now: i64) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.push(Toast { id, kind, text: text.into(), action: None, since: now, hovered: false });
        id
    }

    /// Change a toast, e.g. from running to its outcome. Its time to live
    /// starts again.
    pub fn update(&mut self, id: u64, kind: Kind, text: impl Into<String>, now: i64) {
        if let Some(toast) = self.items.iter_mut().find(|t| t.id == id) {
            toast.kind = kind;
            toast.text = text.into();
            toast.since = now;
        }
    }

    /// Offer an action on a toast.
    pub fn set_action(&mut self, id: u64, label: impl Into<String>) {
        if let Some(toast) = self.items.iter_mut().find(|t| t.id == id) {
            toast.action = Some(label.into());
        }
    }

    pub fn dismiss(&mut self, id: u64) {
        self.items.retain(|t| t.id != id);
    }

    /// The pointer came onto a toast or left it. Leaving starts its time
    /// to live again, so it does not vanish under the pointer's heels.
    pub fn hover(&mut self, id: u64, hovered: bool, now: i64) {
        if let Some(toast) = self.items.iter_mut().find(|t| t.id == id) {
            toast.hovered = hovered;
            if !hovered {
                toast.since = now;
            }
        }
    }

    /// Drop the successes whose time is up.
    pub fn tick(&mut self, now: i64) {
        self.items.retain(|t| t.kind != Kind::Success || t.hovered || now - t.since < LIFETIME);
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// The toasts to draw: the newest [`MAX_SHOWN`], oldest first.
    pub fn shown(&self) -> &[Toast] {
        &self.items[self.items.len().saturating_sub(MAX_SHOWN)..]
    }
}

/// The toasts as a layer over a view: in its bottom-right corner, with
/// the rest of the view left to the pointer.
pub fn stack<'a, M: Clone + 'a>(
    theme: &'a Theme,
    toasts: &'a Toasts,
    on_dismiss: impl Fn(u64) -> M + 'a,
    on_hover: impl Fn(u64, bool) -> M + 'a,
    on_action: impl Fn(u64) -> M + 'a,
) -> Element<'a, M> {
    let cards = toasts.shown().iter().map(|toast| {
        let (glyph, token) = match toast.kind {
            Kind::Running => (Icon::LoaderCircle, T::Info),
            Kind::Success => (Icon::CircleCheck, T::Success),
            Kind::Failure => (Icon::CircleAlert, T::Danger),
        };
        // The text takes the room the icon, the action and the dismiss
        // button leave, on as many lines as it needs up to three: the
        // toast grows taller, never wider.
        let action_width = toast
            .action
            .as_deref()
            .map_or(0.0, |action| measure::width(action, UI, font::UI_MEDIUM).ceil() + 2.0 * SPACE_1 + SPACE_2);
        let room = WIDTH - 2.0 * SPACE_3 - ICON_MD - SPACE_2 - action_width - SPACE_2 - DISMISS;
        let (lines, cut) = lines(&toast.text, room);
        let said = column(lines.into_iter().map(|line| {
            text(line)
                .size(UI)
                .line_height(LineHeight::Absolute(LINE.into()))
                .color(theme.color(T::Text))
                .wrapping(Wrapping::None)
                .into()
        }));
        // What did not fit in three lines is whole in a tooltip.
        let said: Element<'a, M> = match cut {
            true => crate::tip::tip_at(
                theme,
                said,
                container(text(toast.text.as_str()).size(UI_SMALL)).max_width(WIDTH),
                iced::widget::tooltip::Position::Top,
                crate::tip::DELAY,
            ),
            false => said.into(),
        };
        // The icon and the buttons keep to the first line.
        let mut line = row![
            container(widget::icon(theme, glyph, ICON_MD, token)).center_y(LINE),
            container(said).width(Length::Fill),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Start);
        if let Some(action) = &toast.action {
            line = line.push(
                button(text(action.as_str()).size(UI).font(font::UI_MEDIUM))
                    .padding(Padding::from([2.0, SPACE_1]))
                    .style(style::link(theme))
                    .on_press(on_action(toast.id)),
            );
        }
        line = line.push(
            button(container(widget::icon(theme, Icon::Close, ICON_XS, T::TextSecondary)).center(Length::Fill))
                .width(DISMISS)
                .height(DISMISS)
                .padding(0)
                .style(style::tag_button(theme))
                .on_press(on_dismiss(toast.id)),
        );
        let card = container(line)
            .width(WIDTH)
            .padding(Padding::from([SPACE_2, SPACE_3]))
            .style(style::popover(theme, RADIUS_MD));
        mouse_area(drawer::shield(card)).on_enter(on_hover(toast.id, true)).on_exit(on_hover(toast.id, false)).into()
    });
    container(column(cards).spacing(SPACE_2))
        .align_right(Length::Fill)
        .align_bottom(Length::Fill)
        .padding(SPACE_4)
        .into()
}

/// The height of a line of a toast's text, and of its first row: the
/// dismiss button's.
pub const LINE: f32 = 20.0;

/// The side of the dismiss button.
const DISMISS: f32 = 20.0;

/// The most lines the text of a toast takes.
pub const MAX_LINES: usize = 3;

/// The height of a toast whose text takes this many lines.
pub fn height(lines: usize) -> f32 {
    2.0 * SPACE_2 + LINE * lines.clamp(1, MAX_LINES) as f32
}

/// The text of a toast as the lines it takes in `room` pixels: broken
/// between words, a word longer than a line between its letters. Text
/// that needs more than [`MAX_LINES`] ends its last line with an
/// ellipsis; the flag says so.
pub fn lines(content: &str, room: f32) -> (Vec<String>, bool) {
    let fits = |line: &str| measure::width(line, UI, font::UI) <= room;
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();
    for word in content.split_whitespace() {
        let joined = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
        if fits(&joined) {
            line = joined;
            continue;
        }
        if !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        // A word of its own on the line, in pieces when it is too long.
        for letter in word.chars() {
            let mut longer = line.clone();
            longer.push(letter);
            if !line.is_empty() && !fits(&longer) {
                lines.push(std::mem::take(&mut line));
                line.push(letter);
            } else {
                line = longer;
            }
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    let cut = lines.len() > MAX_LINES;
    if cut {
        // The last line that shows says there is more.
        let rest = lines.split_off(MAX_LINES - 1).join(" ");
        lines.push(measure::fit(&rest, UI, font::UI, room).0);
    }
    (lines, cut)
}

/// An empty layer, for a view without toasts.
pub fn none<'a, M: 'a>() -> Element<'a, M> {
    Space::new().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_takes_up_to_three_lines_and_is_never_cut_short_of_them() {
        let room = 284.0;
        let wide = |line: &str| measure::width(line, UI, font::UI);
        // A short one is one line, as it was.
        assert_eq!(lines("Copied web-1", room), (vec!["Copied web-1".to_string()], false));
        assert_eq!(height(1), 36.0);
        // The notice at the end of a batch, which used to be cut.
        let batch = "Environment on 4 resources: 3 succeeded, 1 failed.";
        let (broken, cut) = lines(batch, room);
        assert_eq!((broken.len(), cut), (2, false));
        assert_eq!(broken.join(" "), batch, "every word is there");
        assert!(broken.iter().all(|line| wide(line) <= room), "{broken:?}");
        assert_eq!(height(broken.len()), 56.0, "the toast is taller");
        // A word longer than a line is broken, not cut.
        let name = "plancia-live-options-with-a-very-long-name-that-goes-on-and-on-5cf85fd84d-xpwvq";
        let (broken, cut) = lines(name, room);
        assert!(!cut && broken.len() >= 2 && broken.concat() == name, "{broken:?}");
        // More than three lines: three show, the last ends with an
        // ellipsis, and the caller is told so that it can show the rest.
        let long = "Failed: the container cannot start: CreateContainerConfigError failed to sync secret cache: \
                    timed out waiting for the condition, and the pod was removed after seventy-five seconds of \
                    waiting for the kubelet to read the Secret it names.";
        let (broken, cut) = lines(long, room);
        assert_eq!((broken.len(), cut), (MAX_LINES, true));
        assert!(broken[2].ends_with('\u{2026}'), "{broken:?}");
        assert!(broken.iter().all(|line| wide(line) <= room), "{broken:?}");
        assert_eq!(height(9), 76.0, "never more than three lines tall");
        assert_eq!(lines("", room).0.len(), 1, "an empty text is an empty line");
    }

    #[test]
    fn successes_leave_failures_stay() {
        let mut toasts = Toasts::default();
        let copied = toasts.push(Kind::Success, "Copied", 100);
        let failed = toasts.push(Kind::Failure, "Could not copy", 100);
        toasts.tick(104);
        assert_eq!(toasts.shown().len(), 2);
        toasts.tick(105);
        assert_eq!(toasts.shown().iter().map(|t| t.id).collect::<Vec<_>>(), [failed]);
        toasts.tick(10_000);
        assert_eq!(toasts.shown().len(), 1, "a failure stays until dismissed");
        toasts.dismiss(failed);
        assert!(toasts.is_empty());
        assert_ne!(copied, failed);
    }

    #[test]
    fn a_toast_under_the_pointer_stays_and_a_running_one_becomes_its_outcome() {
        let mut toasts = Toasts::default();
        let id = toasts.push(Kind::Success, "Copied", 100);
        toasts.hover(id, true, 103);
        toasts.tick(200);
        assert_eq!(toasts.shown().len(), 1);
        toasts.hover(id, false, 200);
        toasts.tick(204);
        assert_eq!(toasts.shown().len(), 1, "its five seconds start again when the pointer leaves");
        toasts.tick(205);
        assert!(toasts.is_empty());

        let id = toasts.push(Kind::Running, "Copying", 300);
        toasts.tick(1000);
        assert_eq!(toasts.shown()[0].kind, Kind::Running, "running stays");
        toasts.update(id, Kind::Success, "Copied", 1000);
        toasts.set_action(id, "Undo");
        assert_eq!(toasts.shown()[0].action.as_deref(), Some("Undo"));
        toasts.tick(1005);
        assert!(toasts.is_empty());
    }

    #[test]
    fn only_the_newest_three_show() {
        let mut toasts = Toasts::default();
        let ids: Vec<u64> = (0..5).map(|i| toasts.push(Kind::Failure, format!("failure {i}"), 0)).collect();
        assert_eq!(toasts.shown().iter().map(|t| t.id).collect::<Vec<_>>(), ids[2..]);
        toasts.dismiss(ids[4]);
        assert_eq!(toasts.shown().iter().map(|t| t.id).collect::<Vec<_>>(), ids[1..4], "an older one takes its place");
    }
}
