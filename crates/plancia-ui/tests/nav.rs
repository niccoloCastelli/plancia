//! Headless tests of the accordion navigation.

use std::borrow::Cow;

use iced::{Element, Settings, Size};
use iced_test::selector::id;
use iced_test::{Error, Simulator};
use plancia_ui::nav::{self, NavChild, NavGroup, NavLeaf, NavNode};
use plancia_ui::{Icon, Theme, font};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Message {
    Go(&'static str),
    Toggle(&'static str),
}

/// A little sidebar: which groups are open and what is selected.
struct Sidebar {
    open: Vec<&'static str>,
    selected: &'static str,
}

const GROUPS: [(&str, &[&str]); 2] =
    [("Workloads", &["Pods", "Deployments", "Jobs"]), ("Network", &["Services", "Ingresses"])];

impl Sidebar {
    fn update(&mut self, message: Message) {
        match message {
            Message::Toggle(group) => match self.open.iter().position(|g| *g == group) {
                Some(at) => drop(self.open.remove(at)),
                None => self.open.push(group),
            },
            Message::Go(item) => {
                self.selected = item;
                // Selecting an item opens its group.
                if let Some((group, _)) = GROUPS.iter().find(|(_, items)| items.contains(&item))
                    && !self.open.contains(group)
                {
                    self.open.push(group);
                }
            }
        }
    }

    fn view(&self) -> Element<'_, Message> {
        let leaf = |label: &'static str, icon| NavLeaf::new(label, icon, self.selected == label, Message::Go(label));
        let mut nodes = vec![NavNode::Item(leaf("Overview", None)), NavNode::Item(leaf("Nodes", None))];
        for (group, items) in GROUPS {
            let mut children = vec![NavChild::Heading("apps".to_string())];
            children.extend(items.iter().map(|item| {
                let mut entry = leaf(item, Some(Icon::Pod));
                entry.count = (*item == "Pods").then_some(131);
                NavChild::Item(entry)
            }));
            nodes.push(NavNode::Group(NavGroup {
                label: group.to_string(),
                icon: Some(Icon::Lock),
                open: self.open.contains(&group),
                on_toggle: Message::Toggle(group),
                children,
            }));
        }
        nodes.push(NavNode::Item(leaf("Helm", None)));
        nav::accordion(Theme::dark(), nodes)
    }
}

fn simulator<'a>(element: impl Into<Element<'a, Message>>) -> Simulator<'a, Message> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    Simulator::with_size(settings, Size::new(260.0, 640.0), element)
}

fn drive(sidebar: &mut Sidebar, interact: impl FnOnce(&mut Simulator<'_, Message>) -> Result<(), Error>) {
    let mut ui = simulator(sidebar.view());
    interact(&mut ui).expect("interaction");
    let messages: Vec<Message> = ui.into_messages().collect();
    for message in messages {
        sidebar.update(message);
    }
}

fn shown(sidebar: &Sidebar, label: &str) -> bool {
    simulator(sidebar.view()).find(label).is_ok()
}

#[test]
fn groups_open_and_close_independently() {
    let mut sidebar = Sidebar { open: vec![], selected: "Overview" };
    for label in ["Overview", "Nodes", "Workloads", "Network", "Helm"] {
        assert!(shown(&sidebar, label), "{label}");
    }
    assert!(!shown(&sidebar, "Pods") && !shown(&sidebar, "Services"), "closed groups hide their items");

    drive(&mut sidebar, |ui| ui.click("Workloads").map(drop));
    assert_eq!(sidebar.open, ["Workloads"]);
    assert!(shown(&sidebar, "Pods") && shown(&sidebar, "Jobs") && shown(&sidebar, "APPS"));
    assert!(shown(&sidebar, "131"), "an item can show a count");
    assert!(!shown(&sidebar, "Services"));
    assert_eq!(sidebar.selected, "Overview", "opening a group selects nothing");

    // A second group opens beside the first; closing one leaves the other.
    drive(&mut sidebar, |ui| ui.click(id(nav::group_id("Network"))).map(drop));
    assert_eq!(sidebar.open, ["Workloads", "Network"]);
    assert!(shown(&sidebar, "Pods") && shown(&sidebar, "Services"));
    drive(&mut sidebar, |ui| ui.click("Workloads").map(drop));
    assert_eq!(sidebar.open, ["Network"]);
    assert!(!shown(&sidebar, "Pods") && shown(&sidebar, "Services"));
}

#[test]
fn items_report_presses_at_both_levels() {
    let mut sidebar = Sidebar { open: vec!["Workloads"], selected: "Overview" };
    drive(&mut sidebar, |ui| ui.click("Deployments").map(drop));
    assert_eq!(sidebar.selected, "Deployments");
    drive(&mut sidebar, |ui| ui.click("Helm").map(drop));
    assert_eq!(sidebar.selected, "Helm");
    assert_eq!(sidebar.open, ["Workloads"], "a top-level item leaves the groups as they are");
}

#[test]
fn selecting_an_item_opens_its_group() {
    let mut sidebar = Sidebar { open: vec![], selected: "Overview" };
    // Something other than a click selects an item of a closed group.
    sidebar.update(Message::Go("Ingresses"));
    assert_eq!(sidebar.open, ["Network"]);
    assert!(shown(&sidebar, "Ingresses"));
}

/// A closed group around the selection is filled like a selected item.
/// The simulator cannot read a fill, so this checks what it can (the items
/// are hidden, the group still shows) and draws the states for a human.
#[test]
fn a_closed_group_keeps_the_selection_visible() -> Result<(), Error> {
    let mut sidebar = Sidebar { open: vec!["Workloads"], selected: "Pods" };
    drive(&mut sidebar, |ui| ui.click("Workloads").map(drop));
    assert!(sidebar.open.is_empty());
    assert_eq!(sidebar.selected, "Pods", "closing a group keeps the selection");
    assert!(!shown(&sidebar, "Pods") && shown(&sidebar, "Workloads"));

    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    let states = [
        ("closed-selected", Sidebar { open: vec![], selected: "Pods" }),
        ("open-selected", Sidebar { open: vec!["Workloads", "Network"], selected: "Pods" }),
    ];
    for (name, state) in states {
        let mut ui = simulator(state.view());
        let snapshot = ui.snapshot(&Theme::dark().iced_theme())?;
        let file = format!("nav-{name}");
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        assert!(snapshot.matches_image(dir.join(&file))?);
    }
    Ok(())
}

/// The footer keeps its place while the accordion above it scrolls: it
/// sits at the bottom at full width although the list is several times
/// taller than the sidebar, and a scroll does not move it. (The simulator
/// does not report what a nested scrollable clips, so the scrolled state
/// is also drawn into `target/snapshots/` for a human to look at.)
#[test]
fn the_footer_stays_while_the_accordion_scrolls() -> Result<(), Error> {
    use iced::{Event, Point, mouse};
    use plancia_ui::nav::NavFooter;

    let labels: Vec<String> = (0..60).map(|i| format!("Item {i:02}")).collect();
    let view = |with_footer: bool| -> Element<'_, Message> {
        let nodes =
            labels.iter().map(|label| NavNode::Item(NavLeaf::new(label.clone(), None, false, Message::Go("item"))));
        let footer = with_footer.then(|| NavFooter {
            label: "Namespaces".to_string(),
            content: iced::widget::text("the picker goes here").into(),
        });
        nav::sidebar(Theme::dark(), nodes, footer)
    };

    // Without a footer there is none.
    let mut ui = simulator(view(false));
    assert!(ui.find(id(nav::FOOTER_ID)).is_err());
    assert!(ui.find("NAMESPACES").is_err());

    let mut ui = simulator(view(true));
    ui.find("NAMESPACES")?;
    ui.find("the picker goes here")?;
    let footer = ui.find(id(nav::FOOTER_ID))?.bounds();
    assert_eq!(footer.x, 0.0);
    assert_eq!(footer.width, 260.0, "the footer spans the sidebar");
    assert!((footer.y + footer.height - 640.0).abs() < 0.5, "the footer sits at the bottom: {footer:?}");
    // The list is far taller than the room above the footer, so it is the
    // list that scrolls, not the footer that is pushed down.
    assert!(ui.find("Item 00")?.bounds().y < footer.y);
    assert!(ui.find("Item 59")?.bounds().y > 2.0 * 640.0);

    ui.point_at(Point::new(130.0, 200.0));
    let _ = ui.simulate([Event::Mouse(mouse::Event::WheelScrolled {
        delta: mouse::ScrollDelta::Pixels { x: 0.0, y: -900.0 },
    })]);
    assert_eq!(ui.find(id(nav::FOOTER_ID))?.bounds(), footer, "the footer did not move");

    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    let snapshot = ui.snapshot(&Theme::dark().iced_theme())?;
    for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
        if stale.file_name().to_string_lossy().starts_with("nav-footer-scrolled-") {
            let _ = std::fs::remove_file(stale.path());
        }
    }
    assert!(snapshot.matches_image(dir.join("nav-footer-scrolled"))?);
    Ok(())
}
