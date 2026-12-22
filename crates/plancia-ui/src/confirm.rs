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
//! On a protected cluster the dialog also asks for the cluster's name
//! ([`Typed`], [`typed_name`]): the action stays disabled until the name
//! is typed exactly, letter for letter. The same block goes into the
//! dialogs that are not this one (a sync with its options, a run of an
//! automation), so the question reads the same everywhere. The field
//! takes the keyboard when the dialog opens ([`TYPED_ID`]), in place of
//! Cancel: Enter in it runs the action once the name is right and does
//! nothing before, Escape cancels, and no button wears the ring.
//!
//! Wiring it into the app (M3): `App::key_in_dialog` in
//! `crates/plancia/src/shell.rs` handles this dialog before the shell's
//! own and returns `Some(task)`; the dialog must also count in
//! `App::popup_open` there, so the rings under it hide and focus returns
//! to where it was when the dialog closes.

use iced::widget::text::Wrapping;
use iced::widget::{Space, column, container, opaque, row, text, text_input};
use iced::{Alignment, Element, Length, Padding};

use crate::chrome::{self, DialogKey, DialogOutcome};
use crate::icon::Icon;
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

/// The widget id of the field the cluster's name is typed into.
pub const TYPED_ID: &str = "confirm-cluster-name";

/// What stands above the field of [`typed_name`].
pub const PROTECTED_TITLE: &str = "Protected cluster";
pub const PROTECTED_ASK: &str = "Type the name of this cluster to confirm:";
/// What stands under it while the text typed is not the start of the name.
pub const PROTECTED_WRONG: &str = "That is not the name of this cluster.";

/// Whether what was typed is the cluster's name: exactly, with its
/// capitals, and nothing before or after it.
pub fn is_named(name: &str, typed: &str) -> bool {
    !name.is_empty() && name == typed
}

/// The name a protected cluster wants typed before something destructive
/// goes ahead, and what has been typed so far.
pub struct Typed<'a, M> {
    /// The cluster's name, as the app shows it.
    pub name: &'a str,
    pub typed: &'a str,
    pub on_input: Box<dyn Fn(String) -> M + 'a>,
}

impl<M> Typed<'_, M> {
    /// The name is typed: the action may be offered.
    pub fn is_ready(&self) -> bool {
        is_named(self.name, self.typed)
    }
}

/// The block that asks for the cluster's name: what it is about, the name
/// to type, the field, and a word when what is typed cannot become the
/// name any more. `on_submit` is what Enter does in the field: the
/// dialog's confirmation. It is sent whatever is typed, and whoever
/// receives it must hold it back until [`Typed::is_ready`] (the field
/// has to take Enter in any case, or the key would reach the buttons
/// under it and cancel).
pub fn typed_name<'a, M: Clone + 'a>(theme: &'a Theme, typed: Typed<'a, M>, on_submit: M) -> Element<'a, M> {
    // Wrong from the first letter that departs from the name, not only
    // at the end: a slip shows while it can still be seen.
    let wrong = !typed.name.starts_with(typed.typed);
    let title = row![
        widget::icon(theme, Icon::ShieldCheck, ICON_MD, T::Danger),
        text(PROTECTED_TITLE).size(UI).font(font::UI_SEMIBOLD).color(theme.color(T::DangerText)),
    ]
    .spacing(SPACE_2)
    .align_y(Alignment::Center);
    let field = text_input("", typed.typed)
        .id(TYPED_ID)
        .size(UI)
        .font(font::MONO)
        .padding(Padding::from([5.0, SPACE_2]))
        .style(style::field(theme, wrong))
        .on_input(typed.on_input)
        // Enter is always the field's, so that it never falls through
        // to the dialog's buttons: before the name is right the
        // application drops what it sends.
        .on_submit(on_submit)
        .width(Length::Fill);
    // The line under the field keeps its place when it has nothing to
    // say: the dialog is centred, and would move as the line came and went.
    let under = if wrong { PROTECTED_WRONG } else { " " };
    column![
        title,
        text(PROTECTED_ASK).size(UI).color(theme.color(T::TextSecondary)),
        text(typed.name.to_string()).size(MONO).font(font::MONO).color(theme.color(T::Text)),
        field,
        text(under).size(UI_SMALL).color(theme.color(T::DangerText)).wrapping(Wrapping::None),
    ]
    .spacing(SPACE_1)
    .width(Length::Fill)
    .into()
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
    confirm_typed(theme, ask, ring, on_cancel, on_confirm, None)
}

/// [`confirm`] for a cluster that may be protected: with `typed` the
/// dialog asks for the cluster's name, and the action is disabled until
/// it is typed.
pub fn confirm_typed<'a, M: Clone + 'a>(
    theme: &'a Theme,
    ask: &Confirm,
    ring: Option<usize>,
    on_cancel: M,
    on_confirm: M,
    typed: Option<Typed<'a, M>>,
) -> Element<'a, M> {
    let medium = |value: String| text(value).size(UI).font(font::UI_MEDIUM).color(theme.color(T::Text));
    let plain = |value: &str| text(value.to_string()).size(UI).color(theme.color(T::TextSecondary));
    let mut place = row![].spacing(SPACE_1);
    if let Some(namespace) = &ask.namespace {
        place = place.push(plain("Namespace")).push(medium(namespace.clone())).push(plain("in"));
    } else if ask.objects.is_empty() {
        // A question about the cluster's own things that names what it
        // is about in its title, and lists nothing.
        place = place.push(plain("On cluster"));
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
        typed.as_ref().is_none_or(Typed::is_ready).then(|| on_confirm.clone()),
    );
    let buttons = row![Space::new().width(Length::Fill), cancel, action].spacing(SPACE_2);

    let mut body = column![
        widget::heading(theme, ask.title.clone()),
        place,
        text(ask.sentence.clone()).size(UI).color(theme.color(T::Text)),
    ]
    .spacing(SPACE_3)
    .align_x(Alignment::Start);
    if !ask.objects.is_empty() {
        body = body.push(container(objects).clip(true));
    }
    if let Some(typed) = typed {
        body = body.push(typed_name(theme, typed, on_confirm));
    }
    let dialog = container(body.push(buttons)).width(WIDTH).padding(20).style(style::dialog(theme));
    // The ground takes every press; one beside the dialog cancels.
    let ground = iced::widget::mouse_area(container(opaque(dialog)).center(Length::Fill).style(style::scrim(theme)))
        .on_press(on_cancel);
    opaque(ground)
}

/// A small question over a view, about nothing in a cluster: a title, a
/// sentence, Cancel and the action. For "Discard the text?".
#[allow(clippy::too_many_arguments)]
pub fn question<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: impl Into<String>,
    sentence: impl Into<String>,
    action: impl Into<String>,
    destructive: bool,
    ring: Option<usize>,
    on_cancel: M,
    on_confirm: M,
) -> Element<'a, M> {
    let action = chrome::dialog_button(
        theme,
        action.into(),
        if destructive { Btn::Danger } else { Btn::Primary },
        ring == Some(ACTION),
        Some(on_confirm),
    );
    asked(theme, title.into(), sentence.into(), action, ring, on_cancel)
}

/// [`question`] for an answer that cannot be taken back but deletes
/// nothing, as quitting in the middle of something: the action has the
/// colour of danger and no bin.
pub fn grave_question<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: impl Into<String>,
    sentence: impl Into<String>,
    action: impl Into<String>,
    ring: Option<usize>,
    on_cancel: M,
    on_confirm: M,
) -> Element<'a, M> {
    let button = widget::labelled_button(theme, None, action, Btn::Danger, Some(on_confirm));
    let action = crate::focus::ring(theme, button, ring == Some(ACTION), crate::space::RADIUS_MD);
    asked(theme, title.into(), sentence.into(), action, ring, on_cancel)
}

/// The dialog of a small question, around its action button.
fn asked<'a, M: Clone + 'a>(
    theme: &'a Theme,
    title: String,
    sentence: String,
    action: Element<'a, M>,
    ring: Option<usize>,
    on_cancel: M,
) -> Element<'a, M> {
    let cancel = chrome::dialog_button(theme, "Cancel", Btn::Secondary, ring == Some(CANCEL), Some(on_cancel.clone()));
    let body = column![
        widget::heading(theme, title),
        text(sentence).size(UI).color(theme.color(T::Text)),
        row![Space::new().width(Length::Fill), cancel, action].spacing(SPACE_2),
    ]
    .spacing(SPACE_3)
    .align_x(Alignment::Start);
    let dialog = container(body).width(WIDTH).padding(20).style(style::dialog(theme));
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
    fn only_the_exact_name_opens_the_action() {
        let typed = |text: &'static str| Typed::<()> { name: "Prod EU", typed: text, on_input: Box::new(|_| ()) };
        assert!(typed("Prod EU").is_ready());
        for near in ["", "Prod", "prod eu", "PROD EU", "Prod EU ", " Prod EU", "Prod  EU", "Prod EU2"] {
            assert!(!typed(near).is_ready(), "{near:?}");
        }
        // A cluster without a name can never be confirmed by typing nothing.
        assert!(!is_named("", ""));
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
