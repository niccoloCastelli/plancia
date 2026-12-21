//! Saved views and pinned objects on screen: the views control of the
//! view header and its menu, the Pinned and Views groups of the left
//! menu, the pin buttons of the side panels, and the dialogs.

use iced::widget::text::Wrapping;
use iced::widget::{Space, button, column, row, text, text_input};
use iced::{Alignment, Element, Length, Padding};
use plancia_core::Pin;
use plancia_ui::menu::MenuItem;
use plancia_ui::nav::{NavChild, NavGroup, NavLeaf};
use plancia_ui::space::*;
use plancia_ui::style::{self, Btn};
use plancia_ui::typography::*;
use plancia_ui::widget;
use plancia_ui::{ColorToken as T, Icon, chrome, font, form};

use crate::app::{App, ClusterTab, Message, TabId};
use crate::browser::ViewRef;
use crate::pins::{self, Standing};
use crate::shell::Msg;
use crate::views::{self, Ask, Event};

/// What the views control says while no view is applied.
pub const VIEWS: &str = "Views";
/// What it says after the name of a view the list no longer matches.
pub const MODIFIED: &str = "modified";

/// The keys, in the settings' list of open groups, of the two groups of
/// the left menu that hold what the user kept.
pub const PINNED_KEY: &str = "pinned";
pub const VIEWS_KEY: &str = "views";

/// The labels of those groups.
pub const PINNED: &str = "Pinned";
pub const SAVED_VIEWS: &str = "Views";

/// The most letters of a view's name the views control shows.
pub const VIEW_NAME_LETTERS: usize = 24;
/// The side of the dot that says "modified" on the compact control.
const MODIFIED_DOT: f32 = 6.0;
/// The most pinned objects the Pinned group lists before "N more".
pub const PINS_SHOWN: usize = 8;

/// What a pin whose object is gone says where its namespace would be.
pub const MISSING: &str = "missing";

/// A menu's rows with what each does turned into a message.
pub fn map_items<A, B>(items: Vec<MenuItem<A>>, to: impl Fn(A) -> B) -> Vec<MenuItem<B>> {
    items.into_iter().map(|item| item.with_message(&to)).collect()
}

/// A dialog of the views and the pins, as the app's questions are: a
/// title, the body with its buttons at the right of its last row, and
/// no close button in a header. Escape, or a press beside it, cancels.
fn question<'a>(
    t: &'a plancia_ui::Theme,
    title: String,
    body: impl Into<Element<'a, Message>>,
    on_cancel: Message,
) -> Element<'a, Message> {
    use iced::widget::{container, mouse_area, opaque};
    let content = column![widget::heading(t, title), body.into()].spacing(SPACE_3);
    let dialog = container(content).width(DIALOG_WIDTH).padding(20).style(style::dialog(t));
    // The ground takes every press; one beside the dialog cancels.
    let ground = mouse_area(container(opaque(dialog)).center(Length::Fill).style(style::scrim(t))).on_press(on_cancel);
    opaque(ground)
}

/// The width of those dialogs: that of the app's questions.
const DIALOG_WIDTH: f32 = plancia_ui::confirm::WIDTH;

/// The icon of a pinned object.
fn pin_icon(entry: &pins::Entry) -> Option<Icon> {
    if entry.pin.is_release() {
        return Icon::by_name("ship-wheel");
    }
    // Until the cluster says, a kind without an icon of its own is
    // taken for a built-in one when it is in the core group.
    let custom = entry.kind().map_or(entry.pin.group.contains('.'), |kind| kind.custom);
    crate::icons::icon_of(&entry.pin.kind, custom)
}

impl App {
    /// The words of the views control: the applied view, or "Views", and
    /// whether the list no longer matches the view.
    fn views_words(&self, tab: &ClusterTab) -> (String, bool) {
        match tab.browser.applied_view() {
            Some((view, _)) => {
                let existing = views::namespace_names(tab);
                (view.name, tab.browser.view_modified(existing.as_deref()))
            }
            None => (VIEWS.to_string(), false),
        }
    }

    /// The name of a view as the control shows it: whole, or its first
    /// letters and an ellipsis. The tooltip has the whole name.
    fn shown_name(name: &str) -> String {
        match name.chars().count() > VIEW_NAME_LETTERS {
            true => format!("{}\u{2026}", name.chars().take(VIEW_NAME_LETTERS - 1).collect::<String>().trim_end()),
            false => name.to_string(),
        }
    }

    /// The width the views control takes in the view header. `compact`
    /// is the control without its words, for a narrow page.
    pub(crate) fn views_control_width(&self, tab: &ClusterTab, compact: bool) -> f32 {
        let (name, modified) = self.views_words(tab);
        let mut width = 2.0 * SPACE_2 + ICON_SM + 6.0 + ICON_SM;
        if !compact {
            width += 6.0 + plancia_ui::measure::width(&Self::shown_name(&name), UI, font::UI);
        }
        if modified {
            width +=
                6.0 + if compact { MODIFIED_DOT } else { plancia_ui::measure::width(MODIFIED, UI_SMALL, font::UI) };
        }
        width
    }

    /// The views control of the view header: the applied view, or
    /// "Views", as a button that opens the menu of the saved views of
    /// the kind on screen.
    pub(crate) fn views_control<'a>(&'a self, tab: &'a ClusterTab, compact: bool) -> Element<'a, Message> {
        let t = self.theme();
        let (name, modified) = self.views_words(tab);
        let applied = tab.browser.applied_view().is_some();
        let mut content = row![].spacing(6).align_y(Alignment::Center);
        if let Some(glyph) = crate::icons::views() {
            content = content.push(widget::icon(t, glyph, ICON_SM, T::TextSecondary));
        }
        let tip = match (applied, modified) {
            (false, _) => "Saved views of this list".to_string(),
            (true, false) => format!("The view {name}"),
            (true, true) => format!("The view {name}, changed since it was applied"),
        };
        if !compact {
            let token = if applied { T::Text } else { T::TextSecondary };
            let shown = Self::shown_name(&name);
            content = content.push(text(shown).size(UI).color(t.color(token)).wrapping(Wrapping::None));
        }
        if modified {
            let mark: Element<'a, Message> = if compact {
                // A neutral dot: a list that parted from its view is no
                // problem.
                let dot = iced::widget::container(Space::new()).width(MODIFIED_DOT).height(MODIFIED_DOT);
                dot.style(move |_| iced::widget::container::Style {
                    background: Some(t.color(T::TextSecondary).into()),
                    border: iced::border::rounded(MODIFIED_DOT / 2.0),
                    ..Default::default()
                })
                .into()
            } else {
                text(MODIFIED).size(UI_SMALL).color(t.color(T::TextSecondary)).wrapping(Wrapping::None).into()
            };
            content = content.push(mark);
        }
        content = content.push(widget::icon(t, Icon::ChevronDown, ICON_SM, T::TextSecondary));
        let open = tab.browser.views_menu.is_some();
        let control = button(content)
            .padding(Padding::from([SPACE_1, SPACE_2]))
            .style(style::btn(t, if open { Btn::Secondary } else { Btn::Ghost }))
            .on_press(Message::Views(tab.id, Event::Menu(!open)));
        let keys = crate::keys::keys_of(crate::keys::Command::ViewsMenu);
        plancia_ui::tip::tip_with_keys(t, control, tip, keys.as_deref())
    }

    /// The menu of the views control, as rows that send messages.
    pub(crate) fn views_menu_items(&self, tab: &ClusterTab) -> Vec<MenuItem<Message>> {
        let id = tab.id;
        let existing = views::namespace_names(tab);
        map_items(tab.browser.view_menu_items(existing.as_deref()), move |choice| {
            Message::Views(id, Event::Choose(choice))
        })
    }

    /// The button of a side panel that pins its object to the left menu,
    /// or takes the pin off.
    pub(crate) fn pin_button<'a>(&'a self, pinned: bool, toggle: Message) -> Element<'a, Message> {
        let t = self.theme();
        match pinned {
            true => widget::icon_button(t, Icon::PinOff, "Unpin from the left menu", Some(toggle)),
            false => widget::icon_button(t, Icon::Pin, "Pin to the left menu", Some(toggle)),
        }
    }

    /// The entry of the left menu for a pinned object: the icon of its
    /// kind, its name, its namespace, and how it stands.
    fn pin_leaf(&self, tab: &ClusterTab, at: usize, entry: &pins::Entry) -> NavLeaf<Message> {
        let open = Message::Pins(tab.id, pins::Event::Open(entry.pin.clone()));
        let missing = entry.standing.is_missing();
        let status = match &entry.standing {
            Standing::Found(Some((level, _))) => Some(crate::browser_view::status_of(*level)),
            _ => None,
        };
        let detail = if missing { Some(MISSING.to_string()) } else { entry.pin.namespace.clone() };
        NavLeaf::new(entry.pin.name.clone(), pin_icon(entry), false, open)
            .with_detail(detail)
            .with_status(status)
            .dimmed(missing)
            .with_tip(entry.words())
            // The right button opens the row's own menu: Unpin.
            .with_menu(Message::Shell(Msg::GroupMenu(Some(crate::sidebar::Group::Pin(at)))))
    }

    /// How many pinned objects the Pinned group lists: all of them, or
    /// the first eight until "N more" is pressed.
    fn pins_listed(tab: &ClusterTab) -> usize {
        let all = tab.pins.entries.len();
        if tab.pins.expanded || all <= PINS_SHOWN { all } else { PINS_SHOWN }
    }

    /// The pinned object whose row of the left menu the keyboard is on,
    /// by its position among the pins: the Pinned group is the first of
    /// the menu, and its rows follow its own.
    pub(crate) fn pin_at_row(&self, tab: &ClusterTab, row: usize) -> Option<usize> {
        let open = !tab.pins.entries.is_empty() && self.settings.is_sidebar_open(PINNED_KEY);
        row.checked_sub(1).filter(|at| open && *at < Self::pins_listed(tab))
    }

    /// The entry of the left menu for a saved view: the icon of its
    /// kind, its name and what it lists.
    fn view_leaf(&self, tab: &ClusterTab, global: bool, view: &plancia_core::SavedView) -> NavLeaf<Message> {
        let kind = views::kind_of(tab, &view.kind);
        let words = views::kind_words(tab, view);
        let icon = match &kind {
            Some(kind) => crate::icons::icon_of(&kind.kind, kind.custom),
            None => crate::icons::views(),
        };
        let reference = ViewRef { global, kind: view.kind.clone(), name: view.name.clone() };
        let twin = tab.browser.views.iter().filter(|(_, other)| other.name == view.name).count() > 1;
        // Until the cluster says what it serves, no view is taken for
        // one it cannot show.
        let unserved = kind.is_none() && tab.browser.catalog().is_some();
        let mut tip = vec![view.name.clone(), words.clone()];
        match view.namespaces.as_slice() {
            [] => {}
            [only] => tip.push(format!("namespace {only}")),
            several => tip.push(format!("{} namespaces", several.len())),
        }
        if !view.filter.trim().is_empty() {
            tip.push(format!("filter \u{201c}{}\u{201d}", view.filter.trim()));
        }
        if global {
            tip.push("in every cluster".to_string());
        }
        if unserved {
            tip.push("this cluster does not serve the kind".to_string());
        }
        NavLeaf::new(view.name.clone(), icon, false, Message::Views(tab.id, Event::Apply(reference)))
            // The icon says the kind; the word is only for telling two
            // views of the same name apart.
            .with_detail(twin.then_some(words))
            .with_whole_detail()
            .dimmed(unserved)
            .with_tip(tip.join(", "))
    }

    /// The groups of the left menu that hold what the user kept in this
    /// cluster: the pinned objects, then the saved views. A group with
    /// nothing in it does not show.
    pub(crate) fn kept_groups(&self, tab: &ClusterTab) -> Vec<(crate::sidebar::Group, NavGroup<Message>)> {
        use crate::sidebar::Group;
        let toggle = |key: &str| Message::Shell(Msg::ToggleSubgroup(key.to_string()));
        let mut groups = Vec::new();
        if !tab.pins.entries.is_empty() {
            let open = self.settings.is_sidebar_open(PINNED_KEY);
            let children = match open {
                true => {
                    let listed = Self::pins_listed(tab);
                    let mut rows: Vec<NavChild<Message>> = tab.pins.entries[..listed]
                        .iter()
                        .enumerate()
                        .map(|(at, entry)| NavChild::Item(self.pin_leaf(tab, at, entry)))
                        .collect();
                    // The rest wait behind one row.
                    let more = tab.pins.entries.len() - listed;
                    if more > 0 {
                        let all = Message::Pins(tab.id, pins::Event::ShowAll);
                        // A chevron where the others have their icon says
                        // that the row opens something.
                        let row = NavLeaf::new(format!("{more} more"), Some(Icon::ChevronDown), false, all)
                            .with_small_icon()
                            .with_tip(format!("Show all {} pinned resources", tab.pins.entries.len()));
                        rows.push(NavChild::Item(row));
                    }
                    rows
                }
                false => Vec::new(),
            };
            let group = NavGroup {
                label: PINNED.to_string(),
                icon: Some(Icon::Pin),
                open,
                on_toggle: toggle(PINNED_KEY),
                children,
                count: None,
            };
            groups.push((Group::Pinned, group));
        }
        if !tab.browser.views.is_empty() {
            let open = self.settings.is_sidebar_open(VIEWS_KEY);
            let children = match open {
                true => tab
                    .browser
                    .views
                    .iter()
                    .map(|(global, view)| NavChild::Item(self.view_leaf(tab, *global, view)))
                    .collect(),
                false => Vec::new(),
            };
            let group = NavGroup {
                label: SAVED_VIEWS.to_string(),
                icon: crate::icons::views(),
                open,
                on_toggle: toggle(VIEWS_KEY),
                children,
                count: None,
            };
            groups.push((Group::Views, group));
        }
        groups
    }

    /// The rows of the menu of the Pinned or the Views group of the
    /// collapsed left menu.
    pub(crate) fn kept_menu_items(&self, group: crate::sidebar::Group) -> Vec<MenuItem<Message>> {
        use crate::sidebar::Group;
        let Some(tab) = self.active_tab() else { return Vec::new() };
        match group {
            Group::Pinned => {
                let mut items = vec![MenuItem::disabled(PINNED), MenuItem::Separator];
                for entry in &tab.pins.entries {
                    let place = if entry.standing.is_missing() {
                        Some(MISSING.to_string())
                    } else {
                        entry.pin.namespace.clone()
                    };
                    let open = Message::Pins(tab.id, pins::Event::Open(entry.pin.clone()));
                    items.push(
                        MenuItem::action(entry.pin.name.clone(), open).with_icon(pin_icon(entry)).with_note(place),
                    );
                }
                items
            }
            Group::Views => {
                let mut items = vec![MenuItem::disabled(SAVED_VIEWS), MenuItem::Separator];
                for (global, view) in &tab.browser.views {
                    let leaf = self.view_leaf(tab, *global, view);
                    items.push(MenuItem::action(leaf.label, leaf.on_press).with_icon(leaf.icon).with_note(leaf.detail));
                }
                items
            }
            // The menu of one pinned object's row.
            Group::Pin(at) => match tab.pins.entries.get(at) {
                Some(entry) => {
                    let unpin = Message::Pins(tab.id, pins::Event::Set(vec![entry.pin.clone()], false));
                    vec![
                        MenuItem::disabled(entry.pin.name.clone()),
                        MenuItem::Separator,
                        MenuItem::action(crate::browser::UNPIN, unpin).with_icon(Some(Icon::PinOff)),
                    ]
                }
                None => Vec::new(),
            },
            Group::Section(_) => Vec::new(),
        }
    }

    /// The dialog of a saved view that is open, as a layer over the
    /// window.
    pub(crate) fn views_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let send = move |event| Message::Views(id, event);
        let ask = tab.view_ask.as_ref()?;
        let taken = self.view_name_taken(tab);
        let named = ask.name().is_some_and(|name| plancia_core::views::view_name(name).is_some());
        let field = |value: &'a str| {
            text_input("A name for the view", value)
                .id(views::NAME_ID)
                .size(UI)
                .padding(Padding::from([5.0, SPACE_2]))
                .style(style::text_field(t))
                .on_input(move |value| send(Event::Name(value)))
                .on_submit(send(Event::Confirm))
                .width(Length::Fill)
        };
        let buttons = |label: &'static str, kind: Btn, enabled: bool| {
            form::actions([
                chrome::dialog_button(t, "Cancel", Btn::Secondary, self.dialog_ring(0), Some(send(Event::Cancel))),
                chrome::dialog_button(t, label, kind, self.dialog_ring(1), enabled.then(|| send(Event::Confirm))),
            ])
        };
        let (title, sections): (String, Vec<Element<'a, Message>>) = match ask {
            Ask::SaveAs { name, global } => {
                let kind = tab.browser.list.as_ref().map_or("", |list| crate::section::kind_label(&list.kind));
                let mut name_field = form::Field::new("Name", field(name));
                if taken {
                    let said = "A view of this kind has this name: saving replaces it.";
                    name_field = name_field.note(text(said).size(UI).color(t.color(T::TextSecondary)));
                }
                let everywhere =
                    widget::checkbox(t, "Available in every cluster", *global, Some(send(Event::Everywhere(!*global))));
                let help = "Otherwise the view belongs to this cluster. Namespaces another cluster does not have \
                            are left out there.";
                let kept = format!(
                    "Keeps this list of {kind} as it is now: the namespaces chosen, the filter, and the columns \
                     with their order, widths and sort."
                );
                (
                    "Save view".to_string(),
                    vec![
                        widget::muted(t, kept),
                        form::fields([name_field.view(t), form::Field::bare(everywhere).help(t, help).view(t)]),
                        // Under a name that is taken the button says what it does.
                        buttons(if taken { "Replace view" } else { "Save" }, Btn::Primary, named),
                    ],
                )
            }
            Ask::Rename { view, name } => {
                let mut name_field = form::Field::new("Name", field(name));
                if taken {
                    let said = "Another view of this kind has this name.";
                    name_field = name_field.note(text(said).size(UI).color(t.color(T::DangerText)));
                }
                let changed = plancia_core::views::view_name(name).is_some_and(|name| name != view.name);
                (
                    "Rename view".to_string(),
                    vec![form::fields([name_field.view(t)]), buttons("Rename", Btn::Primary, changed && !taken)],
                )
            }
            Ask::Delete { view } => {
                let said = match view.global {
                    true => "It is a view of every cluster, and goes from all of them. The lists stay as they are.",
                    false => "The list stays as it is: only the saved view goes.",
                };
                (
                    format!("Delete view {}?", view.name),
                    vec![
                        text(said).size(UI).color(t.color(T::TextSecondary)).into(),
                        buttons("Delete view", Btn::Danger, true),
                    ],
                )
            }
        };
        let close = send(Event::Cancel);
        Some(question(t, title, form::body(sections), close))
    }

    /// The question about a pin whose object is gone: keep the pin, or
    /// take it off.
    pub(crate) fn pins_dialog<'a>(&'a self, tab: &'a ClusterTab) -> Option<Element<'a, Message>> {
        let t = self.theme();
        let id = tab.id;
        let pin = tab.pins.ask.as_ref()?;
        let entry = tab.pins.find(pin)?;
        let said = match (&entry.standing, &pin.namespace) {
            (Standing::Unserved, _) => "This cluster no longer serves its kind.".to_string(),
            (_, Some(namespace)) => format!("It no longer exists in {namespace}."),
            (_, None) => "It no longer exists in this cluster.".to_string(),
        };
        let keep = Message::Pins(id, pins::Event::Keep);
        let unpin = Message::Pins(id, pins::Event::Set(vec![pin.clone()], false));
        let body = column![
            text(said).size(UI).color(t.color(T::TextSecondary)),
            row![
                Space::new().width(Length::Fill),
                chrome::dialog_button(t, "Keep the pin", Btn::Secondary, self.dialog_ring(0), Some(keep.clone())),
                chrome::dialog_button(t, "Unpin", Btn::Primary, self.dialog_ring(1), Some(unpin)),
            ]
            .spacing(SPACE_2),
        ]
        .spacing(SPACE_4);
        let title = format!("Unpin {}?", pin.name);
        Some(question(t, title, body, keep))
    }

    /// Whether a release of Helm is pinned in a cluster.
    pub(crate) fn release_pinned(&self, id: TabId, namespace: &str, name: &str) -> bool {
        let pin = Pin::release(namespace, name);
        self.tab(id).is_some_and(|tab| tab.browser.pins.iter().any(|kept| kept.same(&pin)))
    }
}
