//! The sidebar of a cluster: an accordion with the sections that have one
//! page as plain items and the sections that list several kinds as groups
//! of those kinds.

use iced::{Element, Length};
use plancia_ui::nav::{self, NavChild, NavFooter, NavGroup, NavLeaf, NavNode};

use crate::app::{App, ClusterTab, Message};
use crate::browser::Api;
use crate::icons::{icon_of, section_icon};
use plancia_core::ResourceKind;

use crate::section::Section;

/// The key, in the settings' list of open groups, of a titled set of kinds
/// inside a section: the section and the title (the API group of custom
/// resources). The same for every cluster.
pub fn subgroup_key(section: Section, title: &str) -> String {
    format!("{}/{title}", section.key())
}

/// An entry of the left menu that the collapsed menu shows as an icon:
/// a section, or one of the two groups of what the user kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    /// The pinned objects of the cluster.
    Pinned,
    /// The saved views of the cluster.
    Views,
    Section(Section),
}

impl Group {
    /// The name of the group in the settings' list of open groups.
    pub fn key(self) -> &'static str {
        match self {
            Group::Pinned => crate::views_view::PINNED_KEY,
            Group::Views => crate::views_view::VIEWS_KEY,
            Group::Section(section) => section.key(),
        }
    }
}

impl From<Section> for Group {
    fn from(section: Section) -> Self {
        Group::Section(section)
    }
}

impl App {
    /// Open the group inside `section` that lists `kind`, if it is in one:
    /// going to a kind shows where it is. Returns whether a group opened.
    pub(crate) fn open_subgroup_of(&mut self, id: crate::app::TabId, section: Section, kind: &ResourceKind) -> bool {
        let Some(catalog) = self.tab(id).and_then(|tab| tab.browser.catalog()) else { return false };
        let title = section
            .kinds(catalog)
            .into_iter()
            .find(|group| !group.title.is_empty() && group.kinds.iter().any(|(_, listed)| listed == kind))
            .map(|group| group.title);
        match title {
            Some(title) => self.settings.set_sidebar_open(&subgroup_key(section, &title), true),
            None => false,
        }
    }

    /// The sections the left menu of `tab` has, top to bottom: all of
    /// them, the integrations only where the cluster has them installed.
    pub(crate) fn sections(tab: &ClusterTab) -> Vec<Section> {
        Section::shown(tab.browser.catalog())
    }

    /// What each entry of the left menu is, top to bottom: what the
    /// user kept in the cluster (pinned objects, saved views) where there
    /// is some, then the sections.
    pub(crate) fn sidebar_groups(&self, tab: &ClusterTab) -> Vec<Group> {
        let kept = self.kept_groups(tab).into_iter().map(|(group, _)| group);
        let sections = Self::sections(tab).into_iter().filter(|section| section.inside().is_none());
        kept.chain(sections.map(Group::Section)).collect()
    }

    /// The entries of the left menu, top to bottom.
    pub(crate) fn sidebar_nodes(&self, tab: &ClusterTab) -> Vec<NavNode<Message>> {
        let kept = self.kept_groups(tab).into_iter().map(|(_, group)| NavNode::Group(group));
        let sections = Self::sections(tab)
            .into_iter()
            // A section that shows inside another one's group has no
            // entry of its own. Those come last, so the positions of the
            // others are the positions of the entries.
            .filter(|section| section.inside().is_none())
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
            });
        kept.chain(sections).collect()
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
            .on_group_menu({
                let groups = self.sidebar_groups(tab);
                move |index| Message::Shell(crate::shell::Msg::GroupMenu(groups.get(index).copied()))
            })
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
        let holds = section == tab.section || tab.section.inside() == Some(section);
        let mut children = Vec::new();
        match &tab.browser.api {
            // A closed group only needs to know that it holds the selection.
            _ if !open => {
                if holds {
                    let on_press = Message::SelectSection(tab.id, tab.section);
                    children.push(NavChild::Item(NavLeaf::new(section.label(), None, true, on_press)));
                }
            }
            Api::Loaded(catalog) => {
                for group in section.kinds(catalog) {
                    let leaves = group.kinds.into_iter().map(|(label, kind)| {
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
                        NavChild::Item(leaf)
                    });
                    if group.title.is_empty() {
                        children.extend(leaves);
                        continue;
                    }
                    // A titled set of kinds (the API group of custom
                    // resources) is a group of its own, closed until asked.
                    let key = subgroup_key(section, &group.title);
                    let kinds: Vec<_> = leaves.collect();
                    children.push(NavChild::Group(NavGroup {
                        open: self.settings.is_sidebar_open(&key),
                        on_toggle: Message::Shell(crate::shell::Msg::ToggleSubgroup(key)),
                        label: group.title,
                        icon: None,
                        count: Some(kinds.len()),
                        children: kinds,
                    }));
                }
            }
            // Before the cluster has said what it serves: the usual kinds,
            // which lead to the section; it opens its first kind when it can.
            _ => {
                // Only what every cluster has: KEDA's kinds wait for the answer.
                let always = |group: &str| !group.contains('.') || group.ends_with(".k8s.io");
                for (_, kind, label) in section.builtin_kinds().iter().filter(|(group, _, _)| always(group)) {
                    let on_press = Message::SelectSection(tab.id, section);
                    // The same icons as when the cluster answers.
                    children.push(NavChild::Item(NavLeaf::new(*label, icon_of(kind, false), false, on_press)));
                }
            }
        }
        // The views that are not kinds, after the kinds: they are there
        // whatever the cluster serves.
        if open {
            for extra in section.extras() {
                let mut leaf = NavLeaf::new(
                    extra.label(),
                    section_icon(*extra),
                    *extra == tab.section,
                    Message::SelectSection(tab.id, *extra),
                );
                if *extra == Section::PortForwards {
                    leaf.count = Some(tab.forwards.running().count()).filter(|count| *count > 0);
                }
                children.push(NavChild::Item(leaf));
            }
        }
        NavGroup {
            label: section.label().to_string(),
            icon: section_icon(section),
            open,
            on_toggle: Message::ToggleGroup(section),
            children,
            count: None,
        }
    }
}
