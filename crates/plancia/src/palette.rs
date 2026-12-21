//! The command palette: what it lists and what running a row does. The
//! widget and the matching are `plancia_ui::palette`; this file only
//! gathers the rows from what the app already offers elsewhere (the row
//! menu, the left menu, the cluster bar, the menus of the title bar), so
//! the palette never has a command of its own to keep in step.

use iced::Task;
use iced::widget::operation;
use iced::widget::scrollable::AbsoluteOffset;
use plancia_ui::Icon;
use plancia_ui::menu::MenuItem;
use plancia_ui::palette::{self, Entry, Event, Hint, Outcome, State};

use crate::app::{Active, App, ClusterTab, Message, Namespaces};
use crate::browser::{Action, Command};
use crate::icons::{icon_of, section_icon};
use crate::section::Section;
use crate::shell::MENUS;

/// The palette while it is open: the rows it was opened with and what is
/// typed. The rows are gathered once, when it opens.
#[derive(Debug, Clone)]
pub struct Palette {
    pub state: State,
    pub entries: Vec<Entry<Message>>,
}

/// "…": a command that asks for more before it acts.
const ELLIPSIS: char = '\u{2026}';

impl App {
    /// Open the palette over whatever shows, or close it if it is open.
    pub(crate) fn toggle_palette(&mut self) -> Task<Message> {
        if self.palette.take().is_some() {
            return Task::none();
        }
        // The palette is the only thing that floats while it is open.
        self.menu = None;
        self.rail_menu = None;
        self.shell.group_menu = None;
        if let Active::Cluster(id) = self.active
            && let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id)
        {
            tab.browser.close_popups();
        }
        let entries = self.palette_entries();
        self.palette = Some(Palette { state: State::open(&entries), entries });
        operation::focus(palette::SEARCH_ID)
    }

    /// Something happened in the palette.
    pub(crate) fn update_palette(&mut self, event: Event) -> Task<Message> {
        let Some(open) = &mut self.palette else { return Task::none() };
        match open.state.update(event, &open.entries) {
            Outcome::None => Task::none(),
            Outcome::Scroll(y) => operation::scroll_to(palette::LIST_ID, AbsoluteOffset { x: None, y: Some(y) }),
            Outcome::Close => {
                self.palette = None;
                Task::none()
            }
            // The palette closes first: what runs may open a dialog.
            Outcome::Run(index) => {
                let message = open.entries.get(index).map(|entry| entry.on_run.clone());
                self.palette = None;
                match message {
                    Some(message) => self.update(message),
                    None => Task::none(),
                }
            }
        }
    }

    /// Every row the palette offers now, in the order it shows them when
    /// nothing is typed.
    pub(crate) fn palette_entries(&self) -> Vec<Entry<Message>> {
        let mut entries = Vec::new();
        let tab = self.active_tab();
        if let Some(tab) = tab {
            self.selection_entries(tab, &mut entries);
            // The automations that need no resource.
            for recipe in tab.automations.recipes().into_iter().filter(|recipe| recipe.is_free()) {
                let asks = recipe.destructive || !recipe.params.is_empty();
                let label = format!("Run {}{}", recipe.name, if asks { ELLIPSIS.to_string() } else { String::new() });
                let run = crate::automations::Event::RunOn(recipe.name.clone(), Vec::new());
                entries.push(
                    Entry::of_kind(label, "Automation", Message::Automations(tab.id, run))
                        .with_icon(Some(Icon::Workflow)),
                );
            }
            view_entries(tab, &mut entries);
            kept_entries(tab, &mut entries);
        }
        // The clusters, by the names they go by in the app.
        for context in self.rail_contexts() {
            let label = self.cluster_label(context);
            let about = if label == context { String::new() } else { context.to_string() };
            entries.push(
                Entry::of_kind(label, "Cluster", Message::Open(context.to_string()))
                    .about(about)
                    .with_icon(Some(Icon::Boxes)),
            );
        }
        if let Some(tab) = tab
            && let Namespaces::Loaded(namespaces) = &tab.namespaces
        {
            let show = |names: Vec<String>| Message::Browse(tab.id, Action::ShowNamespaces(names));
            let icon = Icon::by_name("square-dashed");
            entries.push(Entry::of_kind("Show all namespaces", "Namespace", show(Vec::new())).with_icon(icon));
            for namespace in namespaces {
                let label = format!("Show only {}", namespace.name);
                entries.push(Entry::of_kind(label, "Namespace", show(vec![namespace.name.clone()])).with_icon(icon));
            }
        }
        self.command_entries(&mut entries);
        if let Some(tab) = tab {
            resource_entries(tab, &mut entries);
        }
        entries
    }

    /// What can be done with the rows selected in the list on screen: the
    /// commands of their menu, then the automations that apply to them.
    fn selection_entries(&self, tab: &ClusterTab, entries: &mut Vec<Entry<Message>>) {
        if !tab.section.browses() {
            return;
        }
        let targets = tab.browser.targets();
        let (about, kind) = match targets.as_slice() {
            [] => return,
            [only] => (only.key.name.clone(), only.kind.kind.clone()),
            [first, rest @ ..] if rest.iter().all(|target| target.kind == first.kind) => {
                (format!("{} {}", targets.len(), crate::section::kind_label(&first.kind)), first.kind.kind.clone())
            }
            _ => (format!("{} resources", targets.len()), "Resources".to_string()),
        };
        let mut automations = Vec::new();
        for item in tab.browser.context_items() {
            let MenuItem::Action(action) = item else { continue };
            let Some(command) = action.on_press else { continue };
            let run = Message::Browse(tab.id, Action::Run(command));
            match command {
                Command::Automate(_) => automations.push(
                    Entry::of_kind(format!("Run {}", action.label), "Automation", run)
                        .about(about.clone())
                        .with_icon(action.icon),
                ),
                _ => entries.push(
                    Entry::of_kind(action.label, &kind, run)
                        .about(about.clone())
                        .with_icon(action.icon)
                        .destructive(action.destructive),
                ),
            }
        }
        entries.append(&mut automations);
    }

    /// The commands of the menus of the title bar, each once.
    fn command_entries(&self, entries: &mut Vec<Entry<Message>>) {
        let mut seen: Vec<String> = Vec::new();
        for index in 0..MENUS.len() {
            for item in self.menu_items(index) {
                let MenuItem::Action(action) = item else { continue };
                let Some(run) = action.on_press else { continue };
                // The palette does not list itself, and the Clusters page
                // is among the views.
                let view = matches!(run, Message::ShowCatalog | Message::Fleet(_));
                if view || matches!(run, Message::OpenPalette) || seen.contains(&action.label) {
                    continue;
                }
                seen.push(action.label.clone());
                let hint = match action.shortcut {
                    Some(keys) => Hint::Keys(keys),
                    None => Hint::Kind("Command".to_string()),
                };
                entries.push(Entry::new(action.label, hint, run).with_icon(action.icon));
            }
        }
        entries.push(
            Entry::of_kind("Clusters", "View", Message::ShowCatalog).with_icon(crate::icons::named("layout-grid")),
        );
        entries.push(
            Entry::new("Fleet", fleet_hint(), Message::Fleet(crate::fleet::Event::Show))
                .with_icon(crate::icons::named(crate::icons::action::FLEET)),
        );
    }
}

/// What the palette says beside the fleet page: its keys.
fn fleet_hint() -> Hint {
    match crate::keys::keys_of(crate::keys::Command::Fleet) {
        Some(keys) => Hint::Keys(keys),
        None => Hint::Kind("View".to_string()),
    }
}

/// The views of an open cluster: every section of the left menu and every
/// kind under it.
fn view_entries(tab: &ClusterTab, entries: &mut Vec<Entry<Message>>) {
    let catalog = tab.browser.catalog();
    for section in Section::ALL {
        if !section.browses() {
            entries.push(
                Entry::of_kind(section.label(), "View", Message::SelectSection(tab.id, section))
                    .with_icon(section_icon(section)),
            );
            continue;
        }
        let Some(catalog) = catalog else { continue };
        for group in section.kinds(catalog) {
            for (label, kind) in group.kinds {
                // A custom kind says which group it is of: two groups may
                // have a kind of the same name.
                let about = if section == Section::CustomResources { kind.group.clone() } else { String::new() };
                let icon = icon_of(&kind.kind, kind.custom);
                entries.push(
                    Entry::of_kind(label, "View", Message::OpenKind(tab.id, section, kind))
                        .about(about)
                        .with_icon(icon),
                );
            }
        }
    }
}

/// What the user kept in the cluster: its saved views and its pinned
/// objects, as the left menu lists them.
fn kept_entries(tab: &ClusterTab, entries: &mut Vec<Entry<Message>>) {
    for (global, view) in &tab.browser.views {
        let reference = crate::browser::ViewRef { global: *global, kind: view.kind.clone(), name: view.name.clone() };
        entries.push(
            Entry::of_kind(
                view.name.clone(),
                "Saved view",
                Message::Views(tab.id, crate::views::Event::Apply(reference)),
            )
            .about(crate::views::kind_words(tab, view))
            .with_icon(crate::icons::views()),
        );
    }
    for entry in &tab.pins.entries {
        let open = Message::Pins(tab.id, crate::pins::Event::Open(entry.pin.clone()));
        entries.push(
            Entry::of_kind(entry.pin.name.clone(), "Pinned", open)
                .about(entry.pin.namespace.clone().unwrap_or_default())
                .with_icon(Some(Icon::Pin)),
        );
    }
}

/// The objects of the list on screen, by name.
fn resource_entries(tab: &ClusterTab, entries: &mut Vec<Entry<Message>>) {
    let Some(list) = tab.browser.list.as_ref().filter(|_| tab.section.browses()) else { return };
    let icon = icon_of(&list.kind.kind, list.kind.custom);
    for key in list.shown_keys() {
        entries.push(
            Entry::of_kind(key.name.clone(), &list.kind.kind, Message::ShowRow(tab.id, key.clone()))
                .about(key.namespace.clone().unwrap_or_default())
                .with_icon(icon),
        );
    }
}
