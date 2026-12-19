//! Headless tests of the accordion navigation.

use std::borrow::Cow;

use iced::{Element, Settings, Size};
use iced_test::selector::id;
use iced_test::{Error, Simulator};
use plancia_ui::nav::{self, HandleEvent, NavChild, NavGroup, NavLeaf, NavNode};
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
                count: None,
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
    assert!(shown(&sidebar, "Pods") && shown(&sidebar, "Jobs") && shown(&sidebar, "apps"));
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
    assert!(ui.find("Namespaces").is_err());

    let mut ui = simulator(view(true));
    ui.find("Namespaces")?;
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Wide {
    Go(&'static str),
    Toggle(&'static str),
    Handle(HandleEvent),
    GroupMenu(usize),
}

fn wide_nodes(open: bool, selected: &'static str) -> Vec<NavNode<Wide>> {
    let leaf = |label: &'static str, icon| NavLeaf::new(label, icon, label == selected, Wide::Go(label));
    vec![
        NavNode::Item(leaf("Overview", Some(Icon::LayoutGrid))),
        NavNode::Group(NavGroup {
            label: "Workloads".to_string(),
            icon: Some(Icon::Pod),
            open,
            on_toggle: Wide::Toggle("Workloads"),
            children: vec![
                NavChild::Item(leaf("Pods", Some(Icon::Pod))),
                NavChild::Item(leaf("Jobs", Some(Icon::Job))),
            ],
            count: None,
        }),
        // No icon: its first letter stands in when collapsed.
        NavNode::Item(leaf("Helm", None)),
    ]
}

fn wide<'a>(element: impl Into<Element<'a, Wide>>, width: f32) -> Simulator<'a, Wide> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    Simulator::with_size(settings, Size::new(width, 400.0), element)
}

#[test]
fn the_resize_handle_starts_a_drag_and_resets_on_double_click() -> Result<(), Error> {
    use iced::{Event, mouse};
    let view = nav::Sidebar::new(Theme::dark(), wide_nodes(true, "Pods")).on_handle(false, Wide::Handle).view();
    let mut ui = wide(view, 208.0);
    let handle = ui.find(id(nav::HANDLE_ID))?.bounds();
    assert_eq!(handle.width, 4.0, "a 4 px hit area");
    assert!((handle.x + handle.width - 208.0).abs() < 0.5, "on the right edge");
    ui.point_at(handle.center());
    let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
    let _ = ui.simulate([press.clone(), release.clone(), press, release]);
    let messages: Vec<Wide> = ui.into_messages().collect();
    assert_eq!(messages.first(), Some(&Wide::Handle(HandleEvent::DragStart)));
    assert!(messages.contains(&Wide::Handle(HandleEvent::Reset)), "{messages:?}");

    // The rest of the menu still works under the handle's layer.
    let view = nav::Sidebar::new(Theme::dark(), wide_nodes(true, "Pods")).on_handle(false, Wide::Handle).view();
    let mut ui = wide(view, 208.0);
    ui.click("Jobs")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Wide::Go("Jobs")]);

    // Without `on_handle` there is no handle.
    let mut plain = wide(nav::Sidebar::new(Theme::dark(), wide_nodes(true, "Pods")).view(), 208.0);
    assert!(plain.find(id(nav::HANDLE_ID)).is_err());
    Ok(())
}

#[test]
fn a_collapsed_sidebar_shows_icons_only() -> Result<(), Error> {
    let view = |selected| {
        nav::Sidebar::new(Theme::dark(), wide_nodes(true, selected))
            .collapsed(true)
            .on_group_menu(Wide::GroupMenu)
            .view()
    };
    let mut ui = wide(view("Pods"), 44.0);
    for hidden in ["Overview", "Workloads", "Pods", "Jobs", "Helm"] {
        assert!(ui.find(hidden).is_err(), "{hidden} is a tooltip now, not a label");
    }
    // An entry without an icon keeps an empty slot: no letter stands in.
    assert!(ui.find("H").is_err());
    ui.find(id(nav::collapsed_id("Helm")))?;
    let overview = ui.find(id(nav::collapsed_id("Overview")))?.bounds();
    assert!(overview.x >= 0.0 && overview.x + overview.width <= 44.0, "inside the 44 px strip: {overview:?}");

    // An item's icon opens its view; a group's icon asks for its menu.
    ui.click(id(nav::collapsed_id("Overview")))?;
    ui.click(id(nav::collapsed_id("Workloads")))?;
    ui.click(id(nav::collapsed_id("Helm")))?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Wide::Go("Overview"), Wide::GroupMenu(1), Wide::Go("Helm")]);
    assert_eq!(nav::collapsed_y(1) - nav::collapsed_y(0), 30.0);

    // The group that holds the current item is marked; pictures for a human.
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for (name, selected) in [("nav-collapsed-group", "Pods"), ("nav-collapsed-item", "Helm")] {
        let mut ui = wide(view(selected), 44.0);
        let snapshot = ui.snapshot(&Theme::dark().iced_theme())?;
        for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if stale.file_name().to_string_lossy().starts_with(&format!("{name}-")) {
                let _ = std::fs::remove_file(stale.path());
            }
        }
        assert!(snapshot.matches_image(dir.join(name))?);
    }
    Ok(())
}

#[test]
fn the_footer_gets_the_compact_content_when_collapsed() -> Result<(), Error> {
    use plancia_ui::nav::NavFooter;
    let footer = |compact: bool| {
        Some(NavFooter {
            label: "Namespaces".to_string(),
            content: iced::widget::text(if compact { "3" } else { "3 namespaces" }).into(),
        })
    };
    let mut full =
        wide(nav::Sidebar::new(Theme::dark(), wide_nodes(false, "Pods")).footer(footer(false)).view(), 208.0);
    full.find("Namespaces")?;
    full.find("3 namespaces")?;
    let mut compact = wide(
        nav::Sidebar::new(Theme::dark(), wide_nodes(false, "Pods")).collapsed(true).footer(footer(true)).view(),
        44.0,
    );
    assert!(compact.find("Namespaces").is_err(), "no caption when collapsed");
    compact.find("3")?;
    let slot = compact.find(id(nav::FOOTER_ID))?.bounds();
    assert_eq!(slot.width, 44.0);
    Ok(())
}

/// A label that does not fit is cut with an ellipsis and stays clear of
/// the count, at every width the menu can have.
#[test]
fn long_labels_are_cut_with_an_ellipsis_at_every_width() -> Result<(), Error> {
    const LONG: &str = "HorizontalPodAutoscalers";
    const LONG_GROUP: &str = "Custom Resources and Definitions";
    let nodes = || {
        let mut long = NavLeaf::new(LONG, Some(Icon::Pod), false, Wide::Go("long"));
        long.count = Some(1234);
        let mut pods = NavLeaf::new("Pods", Some(Icon::Pod), true, Wide::Go("Pods"));
        pods.count = Some(7);
        vec![NavNode::Group(NavGroup {
            label: LONG_GROUP.to_string(),
            icon: Some(Icon::Pod),
            open: true,
            on_toggle: Wide::Toggle("group"),
            children: vec![NavChild::Item(long), NavChild::Item(pods)],
            count: None,
        })]
    };
    // The label of the long kind as a sidebar this wide shows it, and
    // whether the group's label was cut.
    let cut_in = |width: f32| -> Result<(String, bool), Error> {
        let mut ui = wide(nav::Sidebar::new(Theme::dark(), nodes()).width(width).view(), width);
        ui.find("Pods")?;
        let count = ui.find("1234")?.bounds();
        let label = (1..=LONG.len())
            .rev()
            .map(|kept| if kept == LONG.len() { LONG.to_string() } else { format!("{}\u{2026}", &LONG[..kept]) })
            .find(|candidate| ui.find(candidate.as_str()).is_ok())
            .expect("the label is shown, whole or cut");
        let bounds = ui.find(label.as_str())?.bounds();
        assert!(bounds.x + bounds.width <= count.x, "{width}: {label:?} ends at {bounds:?}, the count is at {count:?}");
        assert!(count.x + count.width <= width, "{width}: the count is inside the menu");
        assert!(bounds.height < 30.0, "{width}: one line, {bounds:?}");
        Ok((label, ui.find(LONG_GROUP).is_err()))
    };
    let (narrow, group_cut) = cut_in(176.0)?;
    assert!(group_cut, "the group's label is cut at 176 px");
    let usual = cut_in(208.0)?.0;
    let (widest, group_cut) = cut_in(360.0)?;
    assert!(!group_cut, "and whole at 360 px");
    assert!(narrow.ends_with('\u{2026}') && usual.ends_with('\u{2026}'), "{narrow:?} {usual:?}");
    assert!(narrow.chars().count() < usual.chars().count(), "more room shows more: {narrow:?} {usual:?}");
    assert_eq!(widest, LONG, "at 360 px it fits whole");

    // Without a width the menu does not cut: the caller did not say how
    // much room there is.
    let mut plain = wide(nav::Sidebar::new(Theme::dark(), nodes()).view(), 176.0);
    plain.find(LONG)?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Deep {
    Go(String),
    Toggle(String),
    Handle(HandleEvent),
}

/// A menu with a group that holds groups: which are open, what is selected,
/// and how many kinds the first inner group has.
fn deep_nodes(open: &[&str], selected: &str, kinds: usize) -> Vec<NavNode<Deep>> {
    let leaf = |label: String| {
        let selected = label == selected;
        NavChild::Item(NavLeaf::new(label.clone(), Some(Icon::Pod), selected, Deep::Go(label)))
    };
    let inner = |label: &str, items: Vec<String>| {
        NavChild::Group(NavGroup {
            label: label.to_string(),
            icon: None,
            open: open.contains(&label),
            on_toggle: Deep::Toggle(label.to_string()),
            count: Some(items.len()),
            children: items.into_iter().map(leaf).collect(),
        })
    };
    vec![
        NavNode::Item(NavLeaf::new("Overview", Some(Icon::LayoutGrid), false, Deep::Go("Overview".into()))),
        NavNode::Group(NavGroup {
            label: "Custom Resources".to_string(),
            icon: Some(Icon::Pod),
            open: open.contains(&"Custom Resources"),
            on_toggle: Deep::Toggle("Custom Resources".to_string()),
            children: vec![
                inner("argoproj.io", (0..kinds).map(|n| format!("Kind{n}")).collect()),
                inner("a-very-long-api-group.example.internal.test", vec!["Thing".to_string()]),
            ],
            count: None,
        }),
    ]
}

fn deep<'a>(element: impl Into<Element<'a, Deep>>, width: f32, height: f32) -> Simulator<'a, Deep> {
    let settings =
        Settings { fonts: font::files().map(Cow::Borrowed).collect(), default_font: font::UI, ..Settings::default() };
    Simulator::with_size(settings, Size::new(width, height), element)
}

/// The hash of what the simulator draws, kept under this name in
/// `target/snapshots/`.
fn drawn<M>(ui: &mut Simulator<'_, M>, theme: &Theme, name: &str) -> Result<String, Error> {
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    let named = |entry: &std::fs::DirEntry| entry.file_name().to_string_lossy().starts_with(&format!("{name}-"));
    for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten().filter(named) {
        let _ = std::fs::remove_file(stale.path());
    }
    assert!(ui.snapshot(&theme.iced_theme())?.matches_hash(dir.join(name))?);
    let hash = std::fs::read_dir(&dir).into_iter().flatten().flatten().find(named).expect("the hash file");
    Ok(std::fs::read_to_string(hash.path())?)
}

/// A group inside a group opens and closes by itself, shows how many
/// entries it holds, indents them under its label, and is cut like any
/// other label.
#[test]
fn groups_inside_a_group_open_and_close_on_their_own() -> Result<(), Error> {
    let view = |open: &[&str], selected: &str| {
        nav::Sidebar::new(Theme::dark(), deep_nodes(open, selected, 3)).width(208.0).view()
    };

    // Both closed: their rows and counts, none of their entries.
    let mut ui = deep(view(&["Custom Resources"], ""), 208.0, 400.0);
    let group = ui.find("argoproj.io")?.bounds();
    ui.find("3")?;
    assert!(ui.find("Kind0").is_err() && ui.find("Thing").is_err());
    // The long name is cut, and its row still shows its count.
    assert!(ui.find("a-very-long-api-group.example.internal.test").is_err());
    ui.find("1")?;
    // A press asks to open that group only.
    ui.click("argoproj.io")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Deep::Toggle("argoproj.io".into())]);

    // One open: its entries are indented under its label, the other's hidden.
    let mut ui = deep(view(&["Custom Resources", "argoproj.io"], "Kind1"), 208.0, 400.0);
    let label = ui.find("argoproj.io")?.bounds();
    assert_eq!(label.x, group.x, "opening does not move the label");
    let entry = ui.find("Kind1")?.bounds();
    assert!(entry.x > label.x, "entries sit one level in: {entry:?} {label:?}");
    assert!(ui.find("Thing").is_err());
    ui.click("Kind2")?;
    ui.click("argoproj.io")?;
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Deep::Go("Kind2".into()), Deep::Toggle("argoproj.io".into())]);

    // Both open at once.
    let mut ui = deep(
        view(&["Custom Resources", "argoproj.io", "a-very-long-api-group.example.internal.test"], ""),
        208.0,
        400.0,
    );
    ui.find("Kind0")?;
    ui.find("Thing")?;

    // The outer group closed hides everything inside, open or not.
    let mut ui = deep(view(&["argoproj.io"], "Kind1"), 208.0, 400.0);
    assert!(ui.find("argoproj.io").is_err() && ui.find("Kind1").is_err());
    Ok(())
}

/// A closed group that holds the selected entry is filled, at both levels.
#[test]
fn a_closed_inner_group_keeps_the_selection_visible() -> Result<(), Error> {
    let theme = Theme::dark();
    let picture = |open: &[&str], selected: &str| -> Result<String, Error> {
        let view = nav::Sidebar::new(theme, deep_nodes(open, selected, 3)).width(208.0).view();
        drawn(&mut deep(view, 208.0, 400.0), theme, "nav-inner-closed")
    };
    let plain = picture(&["Custom Resources"], "")?;
    let holding = picture(&["Custom Resources"], "Kind1")?;
    assert_ne!(plain, holding, "the closed inner group shows that it holds the selection");
    let elsewhere = picture(&["Custom Resources"], "Nowhere")?;
    assert_eq!(plain, elsewhere);
    Ok(())
}

/// The scrollbar has a lane of its own: its thumb lies over no row and
/// ends before the resize handle, and a press on it drags the list
/// without choosing an entry or starting a resize.
#[test]
fn the_scrollbar_is_clear_of_the_rows_and_of_the_resize_handle() -> Result<(), Error> {
    use iced::{Event, Point, mouse};
    const WIDTH: f32 = 208.0;
    let theme = Theme::dark();
    let open = ["Custom Resources", "argoproj.io"];
    let view =
        || nav::Sidebar::new(theme, deep_nodes(&open, "", 40)).width(WIDTH).on_handle(false, Deep::Handle).view();
    let mut ui = deep(view(), WIDTH, 400.0);
    // The handle is the last 4 px; the scrollbar the 8 px that end 2 px
    // before it; the rows end where the scrollbar starts.
    let handle = ui.find(id(nav::HANDLE_ID))?.bounds();
    assert_eq!((handle.x, handle.width), (WIDTH - 4.0, 4.0));
    let bar = (WIDTH - nav::HANDLE_LANE - 8.0, WIDTH - nav::HANDLE_LANE);
    assert_eq!(bar, (194.0, 202.0));
    let row = ui.find(id(nav::group_id("argoproj.io")))?.bounds();
    assert!(row.x + row.width <= bar.0, "rows end at {} and the scrollbar starts at {}", row.x + row.width, bar.0);
    assert!(bar.1 < handle.x, "2 px between the scrollbar and the handle");

    // Drag the thumb down from the top of its track.
    // Both pictures are taken with the pointer at the same place over
    // the list, so the thumb shows in both and only its place differs.
    let rest = Point::new(60.0, 390.0);
    ui.point_at(rest);
    let before = drawn(&mut ui, theme, "nav-thumb")?;
    let grab = Point::new((bar.0 + bar.1) / 2.0, 20.0);
    ui.point_at(grab);
    let _ = ui.simulate([Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))]);
    ui.point_at(Point::new(grab.x, 220.0));
    let _ = ui.simulate([
        Event::Mouse(mouse::Event::CursorMoved { position: Point::new(grab.x, 220.0) }),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    ui.point_at(rest);
    let after = drawn(&mut ui, theme, "nav-thumb")?;
    assert_ne!(before, after, "the list scrolled");
    let messages: Vec<Deep> = ui.into_messages().collect();
    assert_eq!(messages, [], "no entry was chosen and no resize began");

    // A press in the handle's 4 px starts the resize, and only that.
    let mut ui = deep(view(), WIDTH, 400.0);
    ui.point_at(Point::new(WIDTH - 2.0, 120.0));
    let _ = ui.simulate([
        Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)),
    ]);
    assert_eq!(ui.into_messages().collect::<Vec<_>>(), [Deep::Handle(HandleEvent::DragStart)]);

    // Collapsed, the icons stay centred and the handle keeps its 4 px.
    let collapsed =
        nav::Sidebar::new(theme, deep_nodes(&open, "", 3)).collapsed(true).on_handle(false, Deep::Handle).view();
    let mut ui = deep(collapsed, 44.0, 400.0);
    let icon = ui.find(id(nav::collapsed_id("Overview")))?.bounds();
    assert_eq!((icon.x, icon.width), (8.0, 28.0), "8 px on each side of the icon");
    let handle = ui.find(id(nav::HANDLE_ID))?.bounds();
    assert_eq!(handle.x, 40.0);
    Ok(())
}

/// A view that shows what the last one showed measures no text.
#[test]
fn a_steady_menu_measures_nothing() {
    let open = ["Custom Resources", "argoproj.io"];
    let build = || {
        let view = nav::Sidebar::new(Theme::dark(), deep_nodes(&open, "Kind1", 12)).width(190.0).view();
        drop(deep(view, 190.0, 400.0));
    };
    build();
    build();
    let before = plancia_ui::measure::shaped();
    for _ in 0..5 {
        build();
    }
    assert_eq!(plancia_ui::measure::shaped(), before, "labels come from the memory");
}
