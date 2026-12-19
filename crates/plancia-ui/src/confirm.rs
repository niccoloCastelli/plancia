//! The confirmation dialog: one question before something that cannot be
//! taken back, with what it concerns spelled out.
//!
//! It is a layer for the top of a stack: the dialog centred on a dimmed
//! ground that takes every press. The title is the question ("Delete 3
//! pods?"), the body says where (namespace and cluster), what happens in
//! one sentence, and lists the objects; the buttons are Cancel, then the
//! action named by its verb and object.
//!
//! Focus starts on Cancel, so Enter never runs the action unless the user
//! moved to it: Left and Right move between the two buttons ([`key`], on
//! the dialog keys every dialog of the app shares), Enter runs the focused
//! one and Escape cancels. The ring shows once the keyboard is used.
//!
//! Wiring it into the app (M3): `App::key_in_dialog` in
//! `crates/plancia/src/shell.rs` handles this dialog before the shell's
//! own and returns `Some(task)`; the dialog must also count in
//! `App::popup_open` there, so the rings under it hide and focus returns
//! to where it was when the dialog closes.

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, opaque, row, text};
use iced::{Alignment, Element, Length};

use crate::chrome::{self, DialogKey, DialogOutcome};
use crate::space::*;
use crate::style::{self, Btn};
use crate::theme::{ColorToken as T, Theme};
use crate::typography::*;
use crate::{font, widget};

/// The width of the dialog.
pub const WIDTH: f32 = 440.0;
/// The most objects listed by name; the rest are counted.
pub const MAX_LISTED: usize = 8;
/// The positions of the two buttons, left to right. Focus starts on Cancel.
pub const CANCEL: usize = 0;
pub const ACTION: usize = 1;

/// Apply a key to the dialog, where `focused` is the button that has
/// focus: [`DialogOutcome::Activate`] with [`ACTION`] confirms, with
/// [`CANCEL`] or [`DialogOutcome::Cancel`] closes.
pub fn key(focused: &mut usize, key: DialogKey) -> DialogOutcome {
    chrome::dialog_key(focused, 2, key)
}

/// What a confirmation dialog asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirm {
    /// The question, e.g. "Delete 3 pods?".
    pub title: String,
    /// Where: the namespace, if the objects have one, and the cluster.
    pub namespace: Option<String>,
    pub cluster: String,
    /// What happens, in one sentence.
    pub sentence: String,
    /// The objects concerned, by name.
    pub objects: Vec<String>,
    /// The label of the action: its verb and object, e.g. "Delete 3 pods".
    pub action: String,
    /// The action deletes or removes something.
    pub destructive: bool,
}

impl Confirm {
    /// The lines of the object list: up to [`MAX_LISTED`] names, then how
    /// many more there are.
    pub fn listed(&self) -> (Vec<&str>, Option<String>) {
        let names: Vec<&str> = self.objects.iter().take(MAX_LISTED).map(String::as_str).collect();
        let rest = self.objects.len().saturating_sub(MAX_LISTED);
        (names, (rest > 0).then(|| format!("and {rest} more")))
    }
}

/// The dialog as a layer over a view. `ring` is the button that wears the
/// focus ring ([`CANCEL`] or [`ACTION`]), or `None` while the dialog is
/// used with the pointer.
pub fn confirm<'a, M: Clone + 'a>(
    theme: &'a Theme,
    ask: &Confirm,
    ring: Option<usize>,
    on_cancel: M,
    on_confirm: M,
) -> Element<'a, M> {
    let medium = |value: String| text(value).size(UI).font(font::UI_MEDIUM).color(theme.color(T::Text));
    let plain = |value: &str| text(value.to_string()).size(UI).color(theme.color(T::TextSecondary));
    let mut place = row![].spacing(SPACE_1);
    if let Some(namespace) = &ask.namespace {
        place = place.push(plain("Namespace")).push(medium(namespace.clone())).push(plain("in"));
    } else {
        place = place.push(plain("Cluster-wide in"));
    }
    place = place.push(medium(ask.cluster.clone()));

    let (names, rest) = ask.listed();
    let mut objects = column![].spacing(2);
    for name in names {
        objects = objects.push(
            text(name.to_string()).size(MONO).font(font::MONO).color(theme.color(T::Text)).wrapping(Wrapping::None),
        );
    }
    if let Some(rest) = rest {
        objects = objects.push(text(rest).size(UI_SMALL).color(theme.color(T::TextSecondary)));
    }

    let cancel = chrome::dialog_button(theme, "Cancel", Btn::Secondary, ring == Some(CANCEL), Some(on_cancel.clone()));
    let action = chrome::dialog_button(
        theme,
        ask.action.clone(),
        if ask.destructive { Btn::Danger } else { Btn::Primary },
        ring == Some(ACTION),
        Some(on_confirm),
    );
    let buttons = row![Space::new().width(Length::Fill), cancel, action].spacing(SPACE_2);

    let dialog = container(
        column![
            widget::heading(theme, ask.title.clone()),
            place,
            text(ask.sentence.clone()).size(UI).color(theme.color(T::Text)),
            container(objects).clip(true),
            buttons,
        ]
        .spacing(SPACE_3)
        .align_x(Alignment::Start),
    )
    .width(WIDTH)
    .padding(20)
    .style(style::dialog(theme));
    // The ground takes every press; one beside the dialog cancels.
    let ground = iced::widget::mouse_area(container(opaque(dialog)).center(Length::Fill).style(style::scrim(theme)))
        .on_press(on_cancel);
    opaque(ground)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn up_to_eight_objects_are_named_the_rest_counted() {
        let mut ask = Confirm {
            title: "Delete 3 pods?".into(),
            namespace: Some("shop".into()),
            cluster: "staging".into(),
            sentence: "Their controllers will start new ones.".into(),
            objects: (0..3).map(|i| format!("web-{i}")).collect(),
            action: "Delete 3 pods".into(),
            destructive: true,
        };
        assert_eq!(ask.listed(), (vec!["web-0", "web-1", "web-2"], None));
        ask.objects = (0..20).map(|i| format!("web-{i}")).collect();
        let (names, rest) = ask.listed();
        assert_eq!(names.len(), MAX_LISTED);
        assert_eq!(rest.as_deref(), Some("and 12 more"));
    }

    #[test]
    fn enter_cancels_unless_the_user_moved_to_the_action() {
        let mut focused = CANCEL;
        assert_eq!(key(&mut focused, DialogKey::Enter), DialogOutcome::Activate(CANCEL));
        assert_eq!(key(&mut focused, DialogKey::Right), DialogOutcome::Moved);
        assert_eq!(key(&mut focused, DialogKey::Right), DialogOutcome::Moved, "it stops at the end");
        assert_eq!(key(&mut focused, DialogKey::Enter), DialogOutcome::Activate(ACTION));
        assert_eq!(key(&mut focused, DialogKey::Left), DialogOutcome::Moved);
        assert_eq!(focused, CANCEL);
        assert_eq!(key(&mut focused, DialogKey::Escape), DialogOutcome::Cancel);
    }
}
