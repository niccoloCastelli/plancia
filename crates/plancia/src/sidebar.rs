//! The sidebar of a cluster: an accordion with the sections that have one
//! page as plain items and the sections that list several kinds as groups
//! of those kinds.

use iced::{Element, Length};
use plancia_ui::nav::{self, NavChild, NavFooter, NavGroup, NavLeaf, NavNode};

use crate::app::{App, ClusterTab, Message};
use crate::browser::Api;
use crate::icons::{icon_of, section_icon};
use crate::section::Section;

impl App {
    /// The entries of the left menu, top to bottom.
    pub(crate) fn sidebar_nodes(&self, tab: &ClusterTab) -> Vec<NavNode<Message>> {
        Section::ALL
            .into_iter()
            .map(|section| {
                if section.is_group() {
                    NavNode::Group(self.sidebar_group(tab, section))
                } else {
                    NavNode::Item(NavLeaf::new(
                        section.label(),
                        section_icon(section),
                        section == tab.section,
                        Message::SelectSection(tab.id, section),
                    ))
                }
            })
            .collect()
    }

    pub(crate) fn sidebar<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let collapsed = self.settings.sidebar_collapsed;
        let cursor = self.shell.nav_cursor.filter(|_| self.shows_ring(crate::keys::LEFT_MENU));
        nav::Sidebar::new(self.theme(), self.sidebar_nodes(tab))
            .footer(self.sidebar_footer(tab, collapsed))
            .collapsed(collapsed)
            .width(self.sidebar_width())
            .cursor(cursor)
            .on_handle(self.shell.dragging, |event| Message::Shell(crate::shell::Msg::SidebarHandle(event)))
            .on_group_menu(|index| Message::Shell(crate::shell::Msg::GroupMenu(Section::ALL.get(index).copied())))
            .view()
    }

    /// What sits under the accordion, fixed while it scrolls: the
    /// namespace picker of the cluster. Its menu opens upward, over the
    /// page (`App::with_namespace_menu`). `collapsed` is the compact mode:
    /// the left menu is 44 px wide and the slot holds the picker's small
    /// button, which opens the same menu.
    fn sidebar_footer<'a>(&'a self, tab: &'a ClusterTab, collapsed: bool) -> Option<NavFooter<'a, Message>> {
        let content = if collapsed {
            self.compact_namespace_picker(tab)
        } else {
            self.namespace_picker(tab, Length::Fill, "chevrons-up-down")
        };
        Some(NavFooter { label: "Namespaces".to_string(), content })
    }

    fn sidebar_group(&self, tab: &ClusterTab, section: Section) -> NavGroup<Message> {
        let open = self.settings.is_sidebar_open(section.key());
        let current = (section == tab.section).then(|| tab.browser.current_kind()).flatten();
        let mut children = Vec::new();
        match &tab.browser.api {
            // A closed group only needs to know that it holds the selection.
            _ if !open => {
                if section == tab.section {
                    let on_press = Message::SelectSection(tab.id, section);
                    children.push(NavChild::Item(NavLeaf::new(section.label(), None, true, on_press)));
                }
            }
            Api::Loaded(catalog) => {
                let groups = section.kinds(catalog);
                for group in groups {
                    if !group.title.is_empty() {
                        children.push(NavChild::Heading(group.title));
                    }
                    for (label, kind) in group.kinds {
                        let selected = current == Some(&kind);
                        // How many there are in the chosen namespaces,
                        // for the kinds being watched.
                        let count = tab.browser.count(&kind);
                        let mut leaf = NavLeaf::new(
                            label,
                            icon_of(&kind.kind, kind.custom),
                            selected,
                            Message::OpenKind(tab.id, section, kind),
                        );
                        leaf.count = count;
                        children.push(NavChild::Item(leaf));
                    }
                }
            }
            // Before the cluster has said what it serves: the usual kinds,
            // which lead to the section; it opens its first kind when it can.
            _ => {
                for (_, kind, label) in section.builtin_kinds() {
                    let on_press = Message::SelectSection(tab.id, section);
                    // The same icons as when the cluster answers.
                    children.push(NavChild::Item(NavLeaf::new(*label, icon_of(kind, false), false, on_press)));
                }
            }
        }
        NavGroup {
            label: section.label().to_string(),
            icon: section_icon(section),
            open,
            on_toggle: Message::ToggleGroup(section),
            children,
        }
    }
}
