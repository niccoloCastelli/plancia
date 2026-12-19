//! Toasts: short notes about something that just happened, stacked in the
//! bottom-right corner of a view, newest at the bottom.
//!
//! The application keeps a [`Toasts`], pushes onto it, calls
//! [`Toasts::tick`] as time passes and draws [`stack`] as the top layer of
//! a stack. A success goes away by itself after [`LIFETIME`] seconds
//! unless the pointer is on it; a failure stays until it is dismissed.
//! Toasts never take the keyboard.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, container, mouse_area, row, text};
use iced::{Alignment, Element, Length, Padding};

use crate::icon::Icon;
use crate::space::*;
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{drawer, font, style, widget};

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
        let mut line = row![
            widget::icon(theme, glyph, ICON_MD, token),
            container(text(toast.text.as_str()).size(UI).color(theme.color(T::Text)).wrapping(Wrapping::None))
                .width(Length::Fill)
                .clip(true),
        ]
        .spacing(SPACE_2)
        .align_y(Alignment::Center);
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
                .width(20)
                .height(20)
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

/// An empty layer, for a view without toasts.
pub fn none<'a, M: 'a>() -> Element<'a, M> {
    Space::new().into()
}

#[cfg(test)]
mod tests {
    use super::*;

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
