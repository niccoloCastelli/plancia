//! The command palette (M9): what it lists, how it is driven from the
//! keyboard, and that a row does what the menu it comes from does.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use plancia_ui::palette::{Event, Hint};

use super::*;
use crate::shell::Msg;

fn key(app: &mut App, key: Key, modifiers: Modifiers, captured: bool) {
    let _ = app.update(Message::Shell(Msg::Key(key, modifiers, captured)));
}

fn ctrl_k(app: &mut App) {
    key(app, Key::Character("k".into()), Modifiers::CTRL, false);
}

fn named(app: &mut App, name: Named) {
    key(app, Key::Named(name), Modifiers::empty(), false);
}

fn type_in(app: &mut App, text: &str) {
    let _ = app.update(Message::Palette(Event::Search(text.to_string())));
}

/// The rows on screen, best first: name, what it is about, and the kind
/// or the shortcut at the right.
fn rows(app: &App) -> Vec<(String, String, String)> {
    let open = app.palette.as_ref().expect("the palette is open");
    open.state
        .found
        .iter()
        .map(|index| &open.entries[*index])
        .map(|entry| {
            let hint = match &entry.hint {
                Hint::Kind(kind) => kind.clone(),
                Hint::Keys(keys) => keys.clone(),
            };
            (entry.label.clone(), entry.about.clone(), hint)
        })
        .collect()
}

fn names(app: &App) -> Vec<String> {
    rows(app).into_iter().map(|(name, _, _)| name).collect()
}

/// Type, then press Enter on the first row, as the search field does.
fn run_first(app: &mut App, text: &str) {
    type_in(app, text);
    let _ = app.update(Message::Palette(Event::Submit));
}

#[test]
fn ctrl_k_opens_the_palette_over_any_page_and_escape_closes_it_alone() {
    let mut app = app_with(&["first.yaml"]);
    assert!(app.palette.is_none());

    // Without a cluster open it lists the clusters and the commands.
    ctrl_k(&mut app);
    shows(&app, &["Go to a view, a cluster or a namespace, or run a command", "alpha", "Cluster", "run", "close"]);
    let listed = rows(&app);
    assert_eq!(listed[0], ("alpha".to_string(), String::new(), "Cluster".to_string()));
    assert!(listed.contains(&("Settings".into(), String::new(), "Ctrl+,".into())), "{listed:?}");
    assert!(listed.contains(&("Keyboard shortcuts".into(), String::new(), "Ctrl+/".into())));
    assert!(listed.contains(&("Import kubeconfig...".into(), String::new(), "Command".into())));
    assert!(listed.contains(&("Clusters".into(), String::new(), "View".into())));
    // It does not list itself, a command that cannot run now, or one twice.
    let all = names(&app);
    assert!(!all.iter().any(|name| name.starts_with("Command palette")));
    assert!(!all.contains(&"Reconnect".to_string()), "nothing to reconnect: {all:?}");
    assert_eq!(all.iter().filter(|name| *name == "Reload kubeconfig").count(), 1);

    // Ctrl+K again closes it; so does Escape, which then closes nothing else.
    ctrl_k(&mut app);
    assert!(app.palette.is_none());
    let _ = app.update(Message::ShowDialog(Some(Dialog::About)));
    ctrl_k(&mut app);
    assert!(app.palette.is_none(), "a dialog keeps the keys");
    let _ = app.update(Message::ShowDialog(None));
    ctrl_k(&mut app);
    let _ = app.update(Message::Dismiss);
    assert!(app.palette.is_some(), "Escape reaches the palette through the keyboard");
    named(&mut app, Named::Escape);
    assert!(app.palette.is_none());

    // It is in the File menu with its shortcut, and opens from there.
    let _ = app.update(Message::Menu(Some(0)));
    shows(&app, &["Command palette\u{2026}", "Ctrl+K"]);
    drive(&mut app, |ui| ui.click("Command palette\u{2026}").map(drop));
    assert!(app.palette.is_some() && app.menu.is_none());

    // Typing narrows, the arrows move and go round, Enter runs the row
    // and closes the palette.
    type_in(&mut app, "set");
    assert_eq!(names(&app), ["Settings"]);
    type_in(&mut app, "zzz");
    shows(&app, &["Nothing matches \u{201c}zzz\u{201d}"]);
    type_in(&mut app, "theme");
    assert_eq!(names(&app), ["Theme: follow the system", "Theme: light", "Theme: dark"]);
    named(&mut app, Named::ArrowUp);
    assert_eq!(app.palette.as_ref().unwrap().state.cursor, 2);
    named(&mut app, Named::ArrowDown);
    named(&mut app, Named::ArrowDown);
    assert_eq!(app.palette.as_ref().unwrap().state.cursor, 1);
    // A letter typed while it is open is the field's, not a shortcut.
    key(&mut app, Key::Character("q".into()), Modifiers::empty(), true);
    assert!(app.palette.is_some());
    let _ = app.update(Message::Palette(Event::Submit));
    assert!(app.palette.is_none());
    assert_eq!(app.appearance, Appearance::Light);

    // A row can be pressed, and a cluster's row opens the cluster.
    ctrl_k(&mut app);
    let alpha = names(&app).iter().position(|name| name == "alpha").unwrap();
    let _ = app.update(Message::Palette(Event::Press(alpha)));
    assert!(app.palette.is_none());
    assert_eq!(app.active_tab().map(|tab| tab.context.as_str()), Some("alpha"));
    // The shortcut is in the list of shortcuts.
    let _ = app.update(Message::Shell(Msg::Shortcuts(true)));
    shows(&app, &["Open the command palette: go to a view, a cluster or a namespace, or run a command"]);
}

#[test]
fn the_palette_goes_to_views_namespaces_and_the_rows_of_the_list() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = connected(&runtime, &server);

    // Every view of the left menu, custom kinds with their group.
    ctrl_k(&mut app);
    let listed = rows(&app);
    for view in ["Overview", "Nodes", "Pods", "Deployments", "ConfigMaps", "Secrets", "Helm", "Argo CD", "Automations"]
    {
        assert!(listed.contains(&(view.into(), String::new(), "View".into())), "{view} in {listed:?}");
    }
    assert!(listed.contains(&("Widget".into(), "example.test".into(), "View".into())), "{listed:?}");
    assert!(listed.contains(&("Show only shop".into(), String::new(), "Namespace".into())));
    assert!(listed.contains(&("fake".into(), String::new(), "Cluster".into())));
    assert!(listed.contains(&("Reconnect".into(), String::new(), "Command".into())));

    // A view: its list opens, in the section that has it.
    run_first(&mut app, "pods");
    assert!(app.palette.is_none());
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    pump_live(&runtime, &mut app, id);
    assert_eq!(list(&app, id).kind.kind, "Pod");

    // The rows of the list on screen are found by name and by namespace;
    // Enter selects the row and opens the side panel on it.
    let wanted = list(&app, id).row(7).unwrap().key.clone();
    ctrl_k(&mut app);
    type_in(&mut app, &wanted.name);
    let found = rows(&app);
    assert_eq!(found[0], (wanted.name.clone(), wanted.namespace.clone().unwrap(), "Pod".to_string()));
    let _ = app.update(Message::Palette(Event::Submit));
    read_detail(&runtime, &mut app, id);
    let browser = &app.tab(id).unwrap().browser;
    assert_eq!(browser.detail.as_ref().map(|detail| &detail.key), Some(&wanted));
    assert_eq!(list(&app, id).selection.len(), 1);
    assert_eq!(app.tab(id).unwrap().browser.filter, "", "the filter of the list is left alone");

    // With a row selected, what its menu offers comes first, about it.
    ctrl_k(&mut app);
    let listed = rows(&app);
    assert_eq!(listed[0], ("Copy name".into(), wanted.name.clone(), "Pod".into()));
    let delete = listed.iter().position(|row| row.0 == "Delete").expect("Delete is offered");
    let first_view = listed.iter().position(|row| row.2 == "View").unwrap();
    assert!(delete < first_view, "the commands on the selection come before the views");
    run_first(&mut app, "copy name");
    shows(&app, &[&format!("Copied {}", wanted.name)]);
    // Delete still asks.
    ctrl_k(&mut app);
    run_first(&mut app, "delete");
    assert!(app.palette.is_none());
    assert!(app.tab(id).unwrap().browser.ask.is_some(), "the question of Delete");
    let _ = app.update(Message::Browse(id, Action::Ask(crate::browser::AskEvent::Cancel)));

    // A namespace: every namespaced list shows it alone, and all again.
    ctrl_k(&mut app);
    run_first(&mut app, "only shop");
    let chosen: Vec<&str> = app.tab(id).unwrap().browser.namespaces.iter().map(String::as_str).collect();
    assert_eq!(chosen, ["shop"]);
    assert_eq!(scopes(&app, id), [Some("shop")]);
    ctrl_k(&mut app);
    run_first(&mut app, "all namespaces");
    assert!(app.tab(id).unwrap().browser.namespaces.is_empty());

    // A view that is not a list.
    ctrl_k(&mut app);
    run_first(&mut app, "helm");
    assert_eq!(app.tab(id).unwrap().section, Section::Helm);
    // There the palette has no rows of a list and no selection.
    ctrl_k(&mut app);
    assert!(!rows(&app).iter().any(|row| row.2 == "Pod"));
}

#[test]
fn automations_are_in_the_palette() {
    use crate::automations::{Ask, View};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = connected(&runtime, &server);
    let dir = tempfile::tempdir().unwrap();
    with_automations(&mut app, id, dir.path(), &[("environment.yaml", ENVIRONMENT), ("dns.yaml", DNS)]);

    // One that needs no resource is always there; one for pods is not
    // until a pod is selected.
    ctrl_k(&mut app);
    type_in(&mut app, "automation");
    assert_eq!(
        rows(&app),
        [
            // The view's name starts with what was typed, so it is first.
            ("Automations".to_string(), String::new(), "View".to_string()),
            ("Run DNS check\u{2026}".to_string(), String::new(), "Automation".to_string()),
        ]
    );
    // It asks first, as from the library: the palette is gone by then.
    named(&mut app, Named::ArrowDown);
    let _ = app.update(Message::Palette(Event::Submit));
    assert!(app.palette.is_none());
    assert!(matches!(app.tab(id).unwrap().automations.ask, Some(Ask::Run { .. })));
    shows(&app, &["Run DNS check", "$ nslookup -retry=2 kubernetes.default"]);
    let _ = app.update(Message::Automations(id, crate::automations::Event::Cancel));

    // On a selected pod, the automation for pods is offered about it and
    // runs on it with one action.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    select_row(&runtime, &mut app, id, 0);
    let pod = list(&app, id).selected_rows()[0].name.to_string();
    ctrl_k(&mut app);
    type_in(&mut app, "run env");
    assert_eq!(rows(&app), [("Run Environment".to_string(), pod.clone(), "Automation".to_string())]);
    let _ = app.update(Message::Palette(Event::Submit));
    let tab = app.tab(id).unwrap();
    assert_eq!((tab.section, tab.automations.view), (Section::Automations, View::Runs));
    assert_eq!(tab.automations.live().expect("a run").plan.pod.as_deref(), Some(pod.as_str()));
}

/// The palette as it is drawn, in both themes: over a list with a row
/// selected, and with nothing found.
#[test]
fn the_palette_renders_in_both_themes() -> Result<(), Error> {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/snapshots");
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        let _ = app.update(Message::SetAppearance(appearance));
        let _ = app.update(Message::SelectSection(id, Section::Workloads));
        pump_live(&runtime, &mut app, id);
        select_row(&runtime, &mut app, id, 0);
        ctrl_k(&mut app);
        let screens: [(&str, Option<&str>); 3] =
            [("palette", None), ("palette-typed", Some("re")), ("palette-none", Some("zzz"))];
        for (name, typed) in screens {
            if let Some(typed) = typed {
                type_in(&mut app, typed);
            }
            let mut ui = simulator(&app);
            let snapshot = ui.snapshot(&app.iced_theme())?;
            let file = format!("shell-{theme}-{name}");
            for stale in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                if stale.file_name().to_string_lossy().starts_with(&format!("{file}-")) {
                    let _ = std::fs::remove_file(stale.path());
                }
            }
            assert!(snapshot.matches_image(dir.join(&file))?);
        }
    }
    Ok(())
}
