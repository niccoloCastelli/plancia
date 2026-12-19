//! The sidebar of a cluster: an accordion with the sections that have one
//! page as plain items and the sections that list several kinds as groups
//! of those kinds.

use iced::Element;
use plancia_core::WatchStatus;
use plancia_ui::nav::{self, NavChild, NavFooter, NavGroup, NavLeaf, NavNode};

use crate::app::{App, ClusterTab, Message};
use crate::browser::Api;
use crate::icons::{kind_icon, section_icon};
use crate::section::Section;

impl App {
    pub(crate) fn sidebar<'a>(&'a self, tab: &'a ClusterTab) -> Element<'a, Message> {
        let nodes = Section::ALL.into_iter().map(|section| {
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
        });
        nav::sidebar(self.theme(), nodes, self.sidebar_footer(tab))
    }

    /// What sits under the accordion, fixed while it scrolls. Nothing yet:
    /// the namespace selector for the whole cluster is mounted here.
    fn sidebar_footer<'a>(&'a self, _tab: &'a ClusterTab) -> Option<NavFooter<'a, Message>> {
        None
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
                // Icons show only when every kind of the section has one.
                let with_icons = groups.iter().flat_map(|g| &g.kinds).all(|(_, kind)| kind_icon(&kind.kind).is_some());
                for group in groups {
                    if !group.title.is_empty() {
                        children.push(NavChild::Heading(group.title));
                    }
                    for (label, kind) in group.kinds {
                        let selected = current == Some(&kind);
                        let mut leaf = NavLeaf::new(
                            label,
                            kind_icon(&kind.kind).filter(|_| with_icons),
                            selected,
                            Message::OpenKind(tab.id, section, kind),
                        );
                        // The count of the list on screen, once it is complete.
                        leaf.count = tab
                            .browser
                            .list
                            .as_ref()
                            .filter(|list| selected && list.status == WatchStatus::Live)
                            .map(|list| list.total());
                        children.push(NavChild::Item(leaf));
                    }
                }
            }
            // Before the cluster has said what it serves: the usual kinds,
            // which lead to the section; it opens its first kind when it can.
            _ => {
                for (_, _, label) in section.builtin_kinds() {
                    let on_press = Message::SelectSection(tab.id, section);
                    children.push(NavChild::Item(NavLeaf::new(*label, None, false, on_press)));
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
