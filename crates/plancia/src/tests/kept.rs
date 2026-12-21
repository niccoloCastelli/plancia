//! What the user keeps at hand in a cluster: saved views (a list as it
//! was arranged, under a name) and pinned objects. Both are read from
//! the settings when a cluster opens and written back when they change.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use plancia_core::{ColumnSettings, Pin, SavedSort, SavedView};

use super::*;
use crate::browser::{Command, PIN, UNPIN, ViewChoice, ViewRef};
use crate::pins::{self, Standing};
use crate::shell::Msg;
use crate::views::{Ask, Event};
use crate::views_view::{MISSING, MODIFIED, PINNED, SAVED_VIEWS};

/// An app with these settings and the fake cluster's tab open and
/// connected.
fn started(runtime: &Runtime, server: &FakeApiServer, settings: Settings) -> (App, TabId) {
    let (mut app, _) = App::with_settings(None, settings, None, None);
    let _ = app.update(Message::CatalogLoaded(Catalog::from_paths(&[server.kubeconfig()])));
    let id = open(&mut app, fake_apiserver::CONTEXT);
    let catalog = app.catalog.clone();
    let session = runtime
        .block_on(ClusterSession::connect(&catalog, fake_apiserver::CONTEXT, ConnectOptions::default()))
        .unwrap();
    let _ = app.update(Message::Connected(id, app.pending_request(id), Ok(session.clone())));
    let listed = runtime.block_on(session.namespaces());
    let _ = app.update(Message::NamespacesLoaded(id, app.pending_request(id), listed));
    let api = runtime.block_on(session.discover());
    let _ = app.update(Message::ApiLoaded(id, app.connection(id), api));
    (app, id)
}

fn views(app: &mut App, id: TabId, event: Event) {
    let _ = app.update(Message::Views(id, event));
}

fn choose_row(app: &mut App, id: TabId, choice: ViewChoice) {
    views(app, id, Event::Choose(choice));
}

fn browser(app: &App, id: TabId) -> &crate::browser::Browser {
    &app.tab(id).unwrap().browser
}

fn chosen(app: &App, id: TabId) -> Vec<&str> {
    browser(app, id).namespaces.iter().map(String::as_str).collect()
}

fn titles(app: &App, id: TabId) -> Vec<String> {
    list(app, id).columns.iter().map(|column| column.title.clone()).collect()
}

fn modified(app: &App, id: TabId) -> bool {
    let tab = app.tab(id).unwrap();
    tab.browser.view_modified(crate::views::namespace_names(tab).as_deref())
}

fn said(app: &App) -> Vec<String> {
    app.shell.toasts.shown().iter().map(|toast| toast.text.clone()).collect()
}

/// The view of this cluster of this kind and name, as the settings keep it.
fn kept<'a>(app: &'a App, server: &FakeApiServer, kind: &str, name: &str) -> Option<&'a SavedView> {
    let source = server.kubeconfig();
    app.settings.view(Some((&source, fake_apiserver::CONTEXT)), kind, name)
}

fn key(app: &mut App, named: Named) {
    let _ = app.update(Message::Shell(Msg::Key(Key::Named(named), Modifiers::default(), false)));
}

fn here(name: &str) -> ViewRef {
    ViewRef { global: false, kind: "pods".into(), name: name.into() }
}

#[test]
fn a_list_is_saved_as_a_view_applied_changed_renamed_shared_and_deleted() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let (mut app, id) = started(&runtime, &server, Settings::default());
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    // The header has the control, with nothing applied; no group in the
    // left menu while nothing is kept.
    shows(&app, &["Views"]);
    assert!(
        app.sidebar_groups(app.tab(id).unwrap()).iter().all(|group| matches!(group, crate::sidebar::Group::Section(_)))
    );

    // Arrange the list: one namespace, a filter, a hidden column, a sort.
    choose(&mut app, id, &["shop"]);
    pump_live(&runtime, &mut app, id);
    let _ = app.update(Message::SetFilter(id, "pod-0".into()));
    let ip = list(&app, id).view.columns.iter().position(|column| column.title == "IP").unwrap();
    let _ = app.update(Message::Browse(id, Action::ToggleColumn(ip)));
    let restarts = titles(&app, id).iter().position(|title| title == "Restarts").unwrap();
    let _ = app.update(Message::SortBy(id, restarts));
    let _ = app.update(Message::SortBy(id, restarts));
    let arranged = browser(&app, id).capture_view().unwrap();
    assert_eq!(arranged.namespaces, ["shop"]);
    assert_eq!(arranged.sort, Some(SavedSort { column: "Restarts".into(), descending: true }));
    let rows = names(&app, id, 5);

    // Save it: the menu's row opens the dialog, which wants a name.
    views(&mut app, id, Event::Menu(true));
    shows(&app, &[crate::browser::NO_VIEWS, crate::browser::SAVE_VIEW_AS]);
    // What acts on the applied view is there, disabled: none is applied.
    let enabled = |app: &App| -> Vec<String> {
        let items = browser(app, id).view_menu_items(None);
        items.iter().filter(|item| item.is_enabled()).filter_map(|item| item.label().map(str::to_string)).collect()
    };
    shows(&app, &[crate::browser::SAVE_VIEW, crate::browser::RENAME_VIEW, crate::browser::DELETE_VIEW]);
    assert_eq!(enabled(&app), [crate::browser::SAVE_VIEW_AS]);
    choose_row(&mut app, id, ViewChoice::SaveAs);
    assert!(browser(&app, id).views_menu.is_none(), "the menu closed");
    shows(&app, &["Save view", "Available in every cluster"]);
    views(&mut app, id, Event::Confirm);
    assert!(app.tab(id).unwrap().view_ask.is_some(), "a view without a name is not saved");
    views(&mut app, id, Event::Name("  Shop pods ".into()));
    views(&mut app, id, Event::Confirm);
    assert_eq!(app.tab(id).unwrap().view_ask, None);
    let view = kept(&app, &server, "pods", "Shop pods").expect("kept for this cluster").clone();
    assert_eq!(view, SavedView { name: "Shop pods".into(), ..arranged.clone() });
    assert_eq!(view.columns.hidden, ["IP"]);
    assert_eq!(view.filter, "pod-0");
    assert!(app.settings.views.is_empty(), "not a view of every cluster");
    assert_eq!(browser(&app, id).applied, Some(here("Shop pods")));
    assert!(!modified(&app, id));
    assert_eq!(said(&app), ["Saved the view Shop pods"]);
    // Applied and unchanged: all but Save changes.
    assert!(!enabled(&app).contains(&crate::browser::SAVE_VIEW.to_string()));
    assert!(enabled(&app).contains(&crate::browser::DELETE_VIEW.to_string()));
    // The header names it, and the left menu lists it in a group that
    // opened by itself.
    shows(&app, &["Shop pods", SAVED_VIEWS]);
    hides(&app, &[MODIFIED]);
    assert!(app.settings.is_sidebar_open(crate::views_view::VIEWS_KEY));

    // Change the list: the control says the view no longer matches.
    choose(&mut app, id, &[]);
    pump_live(&runtime, &mut app, id);
    let _ = app.update(Message::SetFilter(id, String::new()));
    let _ = app.update(Message::Browse(id, Action::ResetColumns));
    assert!(modified(&app, id));
    shows(&app, &[MODIFIED]);
    assert!(enabled(&app).contains(&crate::browser::SAVE_VIEW.to_string()));
    assert!(titles(&app, id).contains(&"IP".to_string()));

    // Applying puts all of it back in one step.
    choose_row(&mut app, id, ViewChoice::Apply(here("Shop pods")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(chosen(&app, id), ["shop"]);
    assert_eq!(browser(&app, id).filter, "pod-0");
    assert!(!titles(&app, id).contains(&"IP".to_string()));
    assert_eq!(names(&app, id, 5), rows, "sorted as it was saved");
    assert!(!modified(&app, id));
    hides(&app, &[MODIFIED]);
    // What a view sets is what the settings keep for the cluster and
    // the kind, as if it had been arranged by hand.
    let source = server.kubeconfig();
    assert_eq!(app.settings.namespaces_of(&source, fake_apiserver::CONTEXT), ["shop"]);
    assert_eq!(app.settings.columns["pods"].hidden, ["IP"]);

    // From another list, even another section, a view leads to its own.
    let _ = app.update(Message::SelectSection(id, Section::Config));
    choose(&mut app, id, &[]);
    assert_eq!(browser(&app, id).applied, None, "another kind's list has no view of pods applied");
    drive(&mut app, |ui| ui.click("Shop pods").map(drop));
    pump_live(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!(list(&app, id).kind.kind, "Pod");
    assert_eq!(chosen(&app, id), ["shop"]);
    assert_eq!(names(&app, id, 5), rows);

    // Save changes: the view takes the list as it is now.
    views(&mut app, id, Event::Menu(true));
    shows(&app, &[crate::browser::SAVE_VIEW, crate::browser::RENAME_VIEW, crate::browser::DELETE_VIEW]);
    let _ = app.update(Message::SetFilter(id, "pod-1".into()));
    assert!(modified(&app, id));
    choose_row(&mut app, id, ViewChoice::Update);
    assert_eq!(kept(&app, &server, "pods", "Shop pods").unwrap().filter, "pod-1");
    assert!(!modified(&app, id));

    // Saving under a name the kind already has replaces that view, and
    // the dialog says so on its button.
    choose_row(&mut app, id, ViewChoice::SaveAs);
    views(&mut app, id, Event::Name("Other".into()));
    shows(&app, &["Save"]);
    hides(&app, &["Replace view"]);
    views(&mut app, id, Event::Name("Shop pods".into()));
    shows(&app, &["Replace view", "A view of this kind has this name: saving replaces it."]);
    views(&mut app, id, Event::Cancel);

    // Rename: not onto the name of another view of the kind.
    choose_row(&mut app, id, ViewChoice::SaveAs);
    views(&mut app, id, Event::Name("Other".into()));
    views(&mut app, id, Event::Confirm);
    assert_eq!(browser(&app, id).applied, Some(here("Other")), "the new view is the applied one");
    choose_row(&mut app, id, ViewChoice::Rename);
    assert_eq!(app.tab(id).unwrap().view_ask, Some(Ask::Rename { view: here("Other"), name: "Other".into() }));
    views(&mut app, id, Event::Name("Shop pods".into()));
    assert!(app.view_name_taken(app.tab(id).unwrap()));
    shows(&app, &["Another view of this kind has this name."]);
    views(&mut app, id, Event::Confirm);
    assert!(app.tab(id).unwrap().view_ask.is_some(), "the dialog stays");
    views(&mut app, id, Event::Name("Second".into()));
    views(&mut app, id, Event::Confirm);
    assert!(kept(&app, &server, "pods", "Second").is_some() && kept(&app, &server, "pods", "Other").is_none());
    assert_eq!(browser(&app, id).applied, Some(here("Second")));

    // To every cluster: it leaves this cluster's own views.
    choose_row(&mut app, id, ViewChoice::Global(true));
    assert_eq!(app.settings.views.iter().map(|view| view.name.as_str()).collect::<Vec<_>>(), ["Second"]);
    assert!(kept(&app, &server, "pods", "Second").is_none());
    assert_eq!(browser(&app, id).applied, Some(ViewRef { global: true, ..here("Second") }));
    views(&mut app, id, Event::Menu(true));
    shows(&app, &[crate::browser::EVERY_CLUSTER]);
    views(&mut app, id, Event::Menu(false));

    // Delete asks first, and Cancel keeps the view.
    choose_row(&mut app, id, ViewChoice::Delete);
    shows(&app, &["Delete view Second?"]);
    views(&mut app, id, Event::Cancel);
    assert_eq!(app.settings.views.len(), 1);
    choose_row(&mut app, id, ViewChoice::Delete);
    views(&mut app, id, Event::Confirm);
    assert!(app.settings.views.is_empty());
    assert_eq!(browser(&app, id).applied, None);
    assert_eq!(chosen(&app, id), ["shop"], "the list stays as it was");
    shows(&app, &["Views"]);
}

#[test]
fn a_view_of_every_cluster_leaves_out_what_this_cluster_does_not_have() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let view = |name: &str, kind: &str, namespaces: &[&str]| SavedView {
        name: name.into(),
        kind: kind.into(),
        namespaces: namespaces.iter().map(|namespace| namespace.to_string()).collect(),
        ..SavedView::default()
    };
    let mut settings = Settings::default();
    settings.save_view(None, view("Shops", "pods", &["shop", "gone", "search"]));
    settings.save_view(None, view("Elsewhere", "pods", &["gone", "lost"]));
    settings.save_view(None, view("Gadgets", "gadgets.example.test", &[]));
    let odd = SavedView {
        sort: Some(SavedSort { column: "No such column".into(), descending: true }),
        columns: ColumnSettings {
            hidden: vec!["Nothing".into()],
            order: vec!["Gone".into(), "Age".into()],
            ..Default::default()
        },
        ..view("Nodes", "nodes", &["ignored"])
    };
    settings.save_view(None, odd);
    settings.set_sidebar_open(crate::views_view::VIEWS_KEY, true);
    let (mut app, id) = started(&runtime, &server, settings);
    open_kind(&runtime, &mut app, id, Section::Nodes, "nodes");
    let own_sort = list(&app, id).sort;
    let _ = app.update(Message::SelectSection(id, Section::Config));
    choose(&mut app, id, &["payments"]);
    let global = |kind: &str, name: &str| ViewRef { global: true, kind: kind.into(), name: name.into() };

    // The namespaces the cluster has are chosen; the other is named.
    views(&mut app, id, Event::Apply(global("pods", "Shops")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(chosen(&app, id), ["search", "shop"]);
    assert_eq!(said(&app), ["This cluster has no namespace gone: the view shows the others"]);
    assert!(!modified(&app, id), "what was left out is no change to the view");
    // The view itself is untouched.
    assert_eq!(app.settings.views[0].namespaces, ["shop", "gone", "search"]);

    // None of them is here: all namespaces, and it says so.
    views(&mut app, id, Event::Apply(global("pods", "Elsewhere")));
    pump_live(&runtime, &mut app, id);
    assert!(chosen(&app, id).is_empty());
    assert!(
        said(&app).contains(
            &"This cluster does not have the namespaces gone, lost: the view shows all namespaces".to_string()
        )
    );
    assert!(!modified(&app, id));

    // A kind the cluster does not serve: pressing the view does nothing
    // and says nothing; its row is muted and its tooltip has the reason.
    choose(&mut app, id, &["shop"]);
    let before = said(&app);
    views(&mut app, id, Event::Apply(global("gadgets.example.test", "Gadgets")));
    assert_eq!(list(&app, id).kind.kind, "Pod");
    assert_eq!(chosen(&app, id), ["shop"]);
    assert_eq!(said(&app), before);
    let nodes = app.sidebar_nodes(app.tab(id).unwrap());
    let plancia_ui::nav::NavNode::Group(group) = &nodes[0] else { panic!("the Views group") };
    let row = group.children.iter().find_map(|child| match child {
        plancia_ui::nav::NavChild::Item(leaf) if leaf.label == "Gadgets" => Some(leaf),
        _ => None,
    });
    let row = row.expect("the view's row");
    assert!(row.dim && row.tip.as_deref().is_some_and(|tip| tip.contains("does not serve the kind")));

    // A kind without namespaces leaves the choice alone; a sort by a
    // column the list does not have, and columns it does not have, are
    // passed over.
    views(&mut app, id, Event::Apply(global("nodes", "Nodes")));
    pump_live(&runtime, &mut app, id);
    assert_eq!(app.tab(id).unwrap().section, Section::Nodes);
    assert_eq!(chosen(&app, id), ["shop"]);
    assert_eq!(list(&app, id).sort, own_sort, "the sort the list comes with");
    assert_eq!(titles(&app, id)[0], "Name");
    assert!(!modified(&app, id));

    // A view that was deleted behind the menu's back is not applied.
    views(&mut app, id, Event::Apply(global("pods", "No such view")));
    assert!(said(&app).iter().any(|text| text.contains("is not kept any more")));
}

#[test]
fn the_views_menu_is_used_with_the_keyboard() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let mut settings = Settings::default();
    let source = server.kubeconfig();
    for (name, filter) in [("First", "pod-00"), ("Second", "pod-01")] {
        let view = SavedView { name: name.into(), kind: "pods".into(), filter: filter.into(), ..Default::default() };
        settings.save_view(Some((&source, fake_apiserver::CONTEXT)), view);
    }
    let (mut app, id) = started(&runtime, &server, settings);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");

    // The menu takes the keys while it is open: Down, Down, Enter
    // applies the second view.
    views(&mut app, id, Event::Menu(true));
    assert_eq!(browser(&app, id).views_menu, Some(None));
    shows(&app, &["First", "Second"]);
    key(&mut app, Named::ArrowDown);
    key(&mut app, Named::ArrowDown);
    assert_eq!(browser(&app, id).views_menu, Some(Some(1)));
    key(&mut app, Named::Enter);
    assert_eq!(browser(&app, id).views_menu, None);
    assert_eq!(browser(&app, id).applied, Some(here("Second")));
    assert_eq!(browser(&app, id).filter, "pod-01");

    // Ctrl+Shift+B opens the menu from the keyboard, and closes it.
    let chord = |app: &mut App| {
        let key = Key::Character("B".into());
        let _ = app.update(Message::Shell(Msg::Key(key, Modifiers::CTRL | Modifiers::SHIFT, false)));
    };
    chord(&mut app);
    assert_eq!(browser(&app, id).views_menu, Some(None));
    chord(&mut app);
    assert_eq!(browser(&app, id).views_menu, None);
    assert_eq!(crate::keys::keys_of(crate::keys::Command::ViewsMenu).as_deref(), Some("Ctrl+Shift+B"));

    // Escape closes it and nothing else.
    views(&mut app, id, Event::Menu(true));
    key(&mut app, Named::Escape);
    assert_eq!(browser(&app, id).views_menu, None);
    assert_eq!(browser(&app, id).applied, Some(here("Second")));

    // End is the last row, Delete view, which asks; in the dialog Enter
    // on Cancel cancels, Right and Enter delete.
    views(&mut app, id, Event::Menu(true));
    key(&mut app, Named::End);
    key(&mut app, Named::Enter);
    assert_eq!(app.tab(id).unwrap().view_ask, Some(Ask::Delete { view: here("Second") }));
    key(&mut app, Named::Enter);
    assert_eq!(app.tab(id).unwrap().view_ask, None, "focus starts on Cancel");
    assert_eq!(app.settings.cluster_views[0].views.len(), 2);
    choose_row(&mut app, id, ViewChoice::Delete);
    key(&mut app, Named::ArrowRight);
    key(&mut app, Named::Enter);
    assert_eq!(app.settings.cluster_views[0].views.len(), 1);
    // Escape closes a dialog of the views.
    choose_row(&mut app, id, ViewChoice::SaveAs);
    key(&mut app, Named::Escape);
    assert_eq!(app.tab(id).unwrap().view_ask, None);

    // The palette lists the views that are kept.
    let entries = app.palette_entries();
    assert!(entries.iter().any(|entry| entry.label == "First"), "the palette has the saved view");
}

fn pin_web() -> Pin {
    Pin::new("apps", "v1", "Deployment", Some("shop"), "web")
}

fn standing(app: &App, id: TabId, pin: &Pin) -> Standing {
    app.tab(id).unwrap().pins.find(pin).expect("the pin").standing.clone()
}

fn context_labels(app: &App, id: TabId) -> Vec<String> {
    browser(app, id).context_items().iter().filter_map(|item| item.label().map(str::to_string)).collect()
}

#[test]
fn an_object_is_pinned_followed_opened_and_shown_as_missing_when_it_goes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = started(&runtime, &server, Settings::default());
    open_kind(&runtime, &mut app, id, Section::Workloads, "deployments");
    hides(&app, &[PINNED]);

    // The menu of the row pins it.
    let web = names(&app, id, 5).iter().position(|name| name == "web").expect("the deployment web");
    let _ = app.update(Message::Browse(id, Action::Context(web)));
    assert!(context_labels(&app, id).contains(&PIN.to_string()));
    let _ = app.update(Message::Browse(id, Action::Run(Command::Pin(true))));
    let source = server.kubeconfig();
    assert_eq!(app.settings.pins_of(&source, fake_apiserver::CONTEXT), [pin_web()]);
    assert_eq!(said(&app), ["Pinned web to the left menu"]);
    // The left menu has the group, open, with the object and where it is.
    shows(&app, &[PINNED, "shop"]);
    assert!(app.settings.is_sidebar_open(crate::views_view::PINNED_KEY));
    // The row's menu now takes the pin off, and so does the side panel.
    let _ = app.update(Message::Browse(id, Action::Context(web)));
    assert!(context_labels(&app, id).contains(&UNPIN.to_string()));
    let _ = app.update(Message::Browse(id, Action::CloseContext));

    // It is followed: found, with the status of its row.
    pump(&runtime, &mut app, id, "the pin", |app| matches!(standing(app, id, &pin_web()), Standing::Found(_)));
    // (Its own status: the pods under it are not watched for a pin.)
    let Standing::Found(Some((_, word))) = standing(&app, id, &pin_web()) else { panic!("a status") };
    assert_eq!(word, "Progressing");

    // Pressing it from anywhere goes to its list and opens its panel;
    // its namespace joins the ones chosen.
    let _ = app.update(Message::SelectSection(id, Section::Config));
    choose(&mut app, id, &["other"]);
    let _ = app.update(Message::Pins(id, pins::Event::Open(pin_web())));
    pump_live(&runtime, &mut app, id);
    pump(&runtime, &mut app, id, "the panel", |app| browser(app, id).detail.is_some());
    assert_eq!(app.tab(id).unwrap().section, Section::Workloads);
    assert_eq!(list(&app, id).kind.kind, "Deployment");
    assert_eq!(chosen(&app, id), ["other", "shop"]);
    let detail = browser(&app, id).detail.as_ref().unwrap();
    assert_eq!((detail.key.name.as_str(), detail.kind.kind.as_str()), ("web", "Deployment"));
    assert!(browser(&app, id).is_pinned(&detail.kind, &detail.key));

    // A second pin from the side panel's button, taken off again there.
    let _ = app.update(Message::CloseDetail(id));
    let _ = app.update(Message::SetFilter(id, String::new()));
    let idle = names(&app, id, 5).iter().position(|name| name == "idle").expect("the deployment idle");
    select_row(&runtime, &mut app, id, idle);
    let _ = app.update(Message::Browse(id, Action::Pin));
    assert_eq!(app.settings.pins_of(&source, fake_apiserver::CONTEXT).len(), 2);
    let _ = app.update(Message::Browse(id, Action::Pin));
    assert_eq!(app.settings.pins_of(&source, fake_apiserver::CONTEXT), [pin_web()]);

    // The object is deleted: the pin stays, shown as missing.
    server.delete("deployments", Some("shop"), "web");
    pump(&runtime, &mut app, id, "the pin to go missing", |app| standing(app, id, &pin_web()) == Standing::Missing);
    shows(&app, &[MISSING]);
    assert_eq!(app.settings.pins_of(&source, fake_apiserver::CONTEXT), [pin_web()], "it is not dropped");
    // Pressing it asks instead of going nowhere; the pin can be kept.
    let _ = app.update(Message::Pins(id, pins::Event::Open(pin_web())));
    assert_eq!(app.tab(id).unwrap().pins.ask, Some(pin_web()));
    shows(&app, &["Unpin web?", "It no longer exists in shop.", "Keep the pin", "Unpin"]);
    key(&mut app, Named::Enter);
    assert_eq!(app.tab(id).unwrap().pins.ask, None, "focus starts on keeping it");
    assert_eq!(app.settings.pins_of(&source, fake_apiserver::CONTEXT), [pin_web()]);

    // It comes back under the same name: found again.
    server.apply(
        "deployments",
        json!({"metadata": {"name": "web", "namespace": "shop", "uid": "d-web-2"}, "spec": {"replicas": 1}}),
    );
    pump(&runtime, &mut app, id, "the pin to come back", |app| {
        matches!(standing(app, id, &pin_web()), Standing::Found(_))
    });

    // Gone again, and this time the pin is taken off from the question.
    server.delete("deployments", Some("shop"), "web");
    pump(&runtime, &mut app, id, "the pin to go missing", |app| standing(app, id, &pin_web()) == Standing::Missing);
    let _ = app.update(Message::Pins(id, pins::Event::Open(pin_web())));
    drive(&mut app, |ui| ui.click("Unpin").map(drop));
    assert!(app.settings.pins_of(&source, fake_apiserver::CONTEXT).is_empty());
    assert!(app.tab(id).unwrap().pins.entries.is_empty());
    hides(&app, &[PINNED]);
}

#[test]
fn pins_are_read_from_the_settings_and_work_on_a_read_only_cluster() {
    let runtime = Runtime::new().unwrap();
    let release = json!({"metadata": {"name": "sh.helm.release.v1.shop.v2", "namespace": "shop",
        "labels": {"owner": "helm", "name": "shop", "version": "2", "status": "deployed"}},
        "type": "helm.sh/release.v1", "data": {}});
    let server = runtime.block_on(FakeApiServer::start(shop_cluster().with_object("secrets", release)));
    let source = server.kubeconfig();
    let gadget = Pin::new("example.test", "v1", "Gadget", Some("shop"), "one");
    let node = Pin::new("", "v1", "Node", None, "node-00");
    let lost = Pin::new("", "v1", "ConfigMap", Some("shop"), "no-such-map");
    let helm = Pin::release("shop", "shop");
    let mut settings = Settings::default();
    for pin in [&gadget, &node, &lost, &helm] {
        assert!(settings.pin(&source, fake_apiserver::CONTEXT, pin.clone()));
    }
    settings.set_guard(&source, fake_apiserver::CONTEXT, false, true);
    settings.set_sidebar_open(crate::views_view::PINNED_KEY, true);
    let (mut app, id) = started(&runtime, &server, settings);
    assert!(app.tab(id).unwrap().gate.is_read_only());
    // Each is followed as soon as the cluster says what it serves.
    assert_eq!(standing(&app, id, &gadget), Standing::Unserved, "a kind this cluster does not have");
    let _ = app.update(Message::SelectSection(id, Section::Nodes));
    pump(&runtime, &mut app, id, "the pins", |app| {
        matches!(standing(app, id, &node), Standing::Found(_))
            && standing(app, id, &lost) == Standing::Missing
            && matches!(standing(app, id, &helm), Standing::Found(_))
    });
    assert_eq!(standing(&app, id, &helm), Standing::Found(Some((plancia_core::Level::Ok, "deployed".into()))));
    shows(&app, &[PINNED, "node-00", "no-such-map", "one"]);

    // A read-only cluster pins and unpins: nothing in the cluster changes.
    let labels = {
        let _ = app.update(Message::Browse(id, Action::Context(0)));
        context_labels(&app, id)
    };
    assert!(labels.contains(&UNPIN.to_string()), "{labels:?}");
    let unpin = browser(&app, id).context_items().into_iter().find(|item| item.label() == Some(UNPIN)).unwrap();
    assert!(unpin.is_enabled(), "not disabled like what changes the cluster");
    let _ = app.update(Message::Browse(id, Action::Run(Command::Pin(false))));
    assert!(!app.settings.is_pinned(&source, fake_apiserver::CONTEXT, &node));
    let _ = app.update(Message::Browse(id, Action::Run(Command::Pin(true))));
    assert!(app.settings.is_pinned(&source, fake_apiserver::CONTEXT, &node));
    assert!(server.requests().iter().all(|request| request.starts_with("GET ")), "only reads reached the cluster");

    // A pinned release opens in the Helm section.
    let _ = app.update(Message::Pins(id, pins::Event::Open(helm.clone())));
    assert_eq!(app.tab(id).unwrap().section, Section::Helm);
    pump(&runtime, &mut app, id, "the release", |app| {
        app.tab(id).unwrap().helm.as_ref().is_some_and(|helm| helm.detail.is_some())
    });
    let detail = app.tab(id).unwrap().helm.as_ref().unwrap().detail.as_ref().unwrap();
    assert_eq!((detail.namespace.as_str(), detail.name.as_str()), ("shop", "shop"));
    assert!(app.release_pinned(id, "shop", "shop"));

    // A row of the Pinned group has a menu of its own, by the right
    // button or the menu key: Unpin, for any pin, missing or not.
    let at = app.tab(id).unwrap().pins.entries.iter().position(|entry| entry.pin.same(&lost)).unwrap();
    let _ = app.update(Message::Shell(Msg::GroupMenu(Some(crate::sidebar::Group::Pin(at)))));
    shows(&app, &[UNPIN]);
    key(&mut app, Named::ArrowDown);
    key(&mut app, Named::Enter);
    assert!(!app.settings.is_pinned(&source, fake_apiserver::CONTEXT, &lost), "the missing one, without a question");
    assert_eq!(app.shell.group_menu, None);
    assert_eq!(app.tab(id).unwrap().pins.ask, None);
    // A cluster-scoped object that is gone says so of the cluster.
    let _ = app.update(Message::Pins(id, pins::Event::Open(gadget.clone())));
    shows(&app, &["Unpin one?", "This cluster no longer serves its kind."]);
    let _ = app.update(Message::Pins(id, pins::Event::Keep));
    // The tooltip of a row names it and how it stands, in words.
    let words = app.tab(id).unwrap().pins.find(&helm).unwrap().words();
    assert_eq!(words, "shop, Helm release, shop, deployed");

    // The collapsed left menu lists them in a menu beside its icon, and
    // the palette has them.
    let _ = app.update(Message::Shell(Msg::ToggleSidebar));
    let _ = app.update(Message::Shell(Msg::GroupMenu(Some(crate::sidebar::Group::Pinned))));
    shows(&app, &["node-00", "one", MISSING]);
    let _ = app.update(Message::Shell(Msg::GroupMenu(None)));
    assert!(app.palette_entries().iter().any(|entry| entry.label == "node-00"));
}

/// Pictures of what the user kept, in both themes, for looking at:
/// `target/snapshots/kept-<theme>-<what>`.
#[test]
fn views_and_pins_render_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let source = server.kubeconfig();
    let mut settings = Settings::default();
    for pin in [
        pin_web(),
        Pin::new("", "v1", "ConfigMap", Some("shop"), "settings"),
        Pin::new("", "v1", "Node", None, "node-00"),
    ] {
        settings.pin(&source, fake_apiserver::CONTEXT, pin);
    }
    settings.pin(&source, fake_apiserver::CONTEXT, Pin::new("", "v1", "Secret", Some("shop"), "gone-away"));
    let view = SavedView { name: "Crashing in shop".into(), kind: "pods".into(), ..SavedView::default() };
    settings.save_view(Some((&source, fake_apiserver::CONTEXT)), SavedView { namespaces: vec!["shop".into()], ..view });
    settings.save_view(None, SavedView { name: "Everything".into(), kind: "pods".into(), ..SavedView::default() });
    settings.save_view(
        None,
        SavedView { name: "Scaled down".into(), kind: "deployments.apps".into(), ..SavedView::default() },
    );
    for key in [crate::views_view::PINNED_KEY, crate::views_view::VIEWS_KEY] {
        settings.set_sidebar_open(key, true);
    }
    let (mut app, id) = started(&runtime, &server, settings);
    views(&mut app, id, Event::Apply(here("Crashing in shop")));
    pump_live(&runtime, &mut app, id);
    pump(&runtime, &mut app, id, "the pins", |app| {
        app.tab(id).unwrap().pins.entries.iter().all(|entry| entry.standing != Standing::Unknown)
    });
    for (theme, appearance) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let _ = app.update(Message::SetAppearance(appearance));
        picture(&app, &format!("kept-{theme}-applied"));
        let _ = app.update(Message::SetFilter(id, "web".into()));
        views(&mut app, id, Event::Menu(true));
        picture(&app, &format!("kept-{theme}-menu"));
        choose_row(&mut app, id, ViewChoice::SaveAs);
        views(&mut app, id, Event::Name("Web pods".into()));
        picture(&app, &format!("kept-{theme}-save"));
        views(&mut app, id, Event::Cancel);
        let _ = app.update(Message::SetFilter(id, String::new()));
        select_row(&runtime, &mut app, id, 0);
        let _ = app.update(Message::Browse(id, Action::Context(0)));
        picture(&app, &format!("kept-{theme}-row-menu"));
        let _ = app.update(Message::Browse(id, Action::CloseContext));
        let _ = app.update(Message::CloseDetail(id));
        let gone = Pin::new("", "v1", "Secret", Some("shop"), "gone-away");
        let _ = app.update(Message::Pins(id, pins::Event::Open(gone)));
        picture(&app, &format!("kept-{theme}-missing"));
        let _ = app.update(Message::Pins(id, pins::Event::Keep));
    }
}

#[test]
fn many_pins_wait_behind_one_row_and_a_long_view_name_is_cut() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(small_cluster()));
    let source = server.kubeconfig();
    let mut settings = Settings::default();
    for at in 0..11 {
        settings.pin(
            &source,
            fake_apiserver::CONTEXT,
            Pin::new("", "v1", "ConfigMap", Some("shop"), &format!("map-{at:02}")),
        );
    }
    settings.set_sidebar_open(crate::views_view::PINNED_KEY, true);
    let long = "Everything that restarts in the shop namespaces";
    let view = SavedView { name: long.into(), kind: "pods".into(), ..SavedView::default() };
    settings.save_view(Some((&source, fake_apiserver::CONTEXT)), view);
    let (mut app, id) = started(&runtime, &server, settings);

    // Eight rows and "3 more", which shows them all until the tab closes.
    shows(&app, &["map-00", "map-07", "3 more"]);
    hides(&app, &["map-08", "map-10"]);
    // The keyboard's rows: the group, eight pins, then "3 more".
    let tab = app.tab(id).unwrap();
    assert_eq!((app.pin_at_row(tab, 0), app.pin_at_row(tab, 1), app.pin_at_row(tab, 8)), (None, Some(0), Some(7)));
    assert_eq!(app.pin_at_row(tab, 9), None, "the row that shows the rest is no pin");
    drive(&mut app, |ui| ui.click("3 more").map(drop));
    assert!(app.tab(id).unwrap().pins.expanded);
    shows(&app, &["map-08", "map-10"]);
    hides(&app, &["3 more"]);
    // The menu key on a pin's row opens its menu.
    let _ = app.update(Message::Shell(Msg::Key(Key::Named(Named::Tab), Modifiers::default(), false)));
    app.shell.nav_cursor = Some(2);
    key(&mut app, Named::ArrowDown);
    key(&mut app, Named::ContextMenu);
    assert_eq!(app.shell.group_menu, Some(crate::sidebar::Group::Pin(2)));
    key(&mut app, Named::Escape);

    // The header shows the start of a long name; the whole is kept.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    views(&mut app, id, Event::Apply(here(long)));
    pump_live(&runtime, &mut app, id);
    shows(&app, &["Everything that restart\u{2026}"]);
    assert_eq!(browser(&app, id).applied_view().unwrap().0.name, long);
}

/// The header of a list beside the side panel, where the page is at its
/// narrowest: nothing in it is squashed. An icon button is whole, 28 px
/// wide, or it is a row of More actions.
#[test]
fn the_icon_buttons_of_a_narrow_view_header_are_whole_or_in_more_actions() {
    use crate::browser::MoreChoice;
    use crate::browser_view::{HEADER_COLUMNS_ID, HEADER_CREATE_ID, HEADER_MORE_ID, HEADER_REFRESH_ID};
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let (mut app, id) = started(&runtime, &server, Settings::default());
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    let ids = [HEADER_CREATE_ID, HEADER_COLUMNS_ID, HEADER_REFRESH_ID, HEADER_MORE_ID];
    let settings = || iced::Settings {
        fonts: font::files().map(Cow::Borrowed).collect(),
        default_font: font::UI,
        ..iced::Settings::default()
    };
    // What shows of the four buttons at a window width, each checked for
    // its size and for staying left of the side panel.
    let shown = |app: &App, window: f32| -> Vec<&'static str> {
        let mut ui = Simulator::with_size(settings(), Size::new(window, 800.0), app.view());
        // Where the panel pushes the list, the header ends before it; on
        // a page too narrow for both the panel lies over the list.
        use plancia_ui::space::{BORDER_WIDTH, CLUSTER_BAR_WIDTH};
        let page = window - CLUSTER_BAR_WIDTH - app.sidebar_width() - 2.0 * BORDER_WIDTH;
        let (panel, pushes) = crate::browser_view::panel_layout(&app.drawer, page);
        let edge = match app.tab(id).unwrap().browser.detail.is_some() && pushes {
            true => window - panel,
            false => window,
        };
        ids.into_iter()
            .filter(|name| match ui.find(iced::widget::Id::new(name)) {
                Ok(found) => {
                    let bounds = found.bounds();
                    assert_eq!(bounds.width, 28.0, "{name} at {window}: an icon button is 28 px wide or not there");
                    assert!(
                        bounds.x + bounds.width <= edge,
                        "{name} at {window} ends at {} past {edge}",
                        bounds.x + 28.0
                    );
                    true
                }
                Err(_) => false,
            })
            .collect()
    };
    // A wide page has the three buttons and no menu.
    assert_eq!(shown(&app, 1200.0), [HEADER_CREATE_ID, HEADER_COLUMNS_ID, HEADER_REFRESH_ID]);

    // With namespaces chosen and the side panel open, at every width
    // from a small window up, each button is whole or gone.
    choose(&mut app, id, &["shop", "other"]);
    pump_live(&runtime, &mut app, id);
    select_row(&runtime, &mut app, id, 0);
    for window in [900.0_f32, 1000.0, 1100.0, 1200.0, 1300.0, 1400.0, 1600.0] {
        let buttons = shown(&app, window);
        assert!(!buttons.is_empty(), "at {window} the actions are reachable");
        let whole = buttons.iter().filter(|name| **name != HEADER_MORE_ID).count();
        assert_eq!(buttons.contains(&HEADER_MORE_ID), whole < 3, "at {window}: {buttons:?}");
    }
    // At 1200 the page has no room for the three: More actions holds them.
    let narrow = shown(&app, 1200.0);
    assert!(narrow.contains(&HEADER_MORE_ID), "{narrow:?}");
    let hidden = 3 - narrow.iter().filter(|name| **name != HEADER_MORE_ID).count();

    // Its rows do what the buttons do, by pointer or keyboard.
    let _ = app.update(Message::Browse(id, Action::More(Some(hidden))));
    let labels: Vec<String> =
        browser(&app, id).more_items(hidden).iter().filter_map(|item| item.label().map(str::to_string)).collect();
    assert_eq!(labels.last().map(String::as_str), Some("Read the list again"), "the last button gave way first");
    shows(&app, &["Read the list again"]);
    key(&mut app, Named::End);
    key(&mut app, Named::Enter);
    assert_eq!(browser(&app, id).more_menu, None);
    assert!(list(&app, id).is_refreshing());
    let _ = app.update(Message::Browse(id, Action::More(Some(3))));
    let _ = app.update(Message::Browse(id, Action::MoreRun(MoreChoice::Columns)));
    assert_eq!(browser(&app, id).chooser, Some(None));
    let _ = app.update(Message::Browse(id, Action::Chooser(false)));
    let _ = app.update(Message::Browse(id, Action::MoreRun(MoreChoice::Create)));
    assert!(app.tab(id).unwrap().create.is_some(), "Create resource opens from the menu");
}

/// More pictures for looking at, in both themes: the compact control
/// with its dot, Replace view, the menu with no view applied, the two
/// groups closed, and the row that holds the pins past the eighth.
#[test]
fn the_other_states_of_views_and_pins_render_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    let source = server.kubeconfig();
    let mut settings = Settings::default();
    for at in 0..11 {
        let pin = Pin::new("", "v1", "ConfigMap", Some("shop"), &format!("settings-{at:02}"));
        settings.pin(&source, fake_apiserver::CONTEXT, pin);
    }
    settings.pin(&source, fake_apiserver::CONTEXT, pin_web());
    let view = |name: &str, kind: &str| SavedView { name: name.into(), kind: kind.into(), ..SavedView::default() };
    settings.save_view(Some((&source, fake_apiserver::CONTEXT)), view("Crashing in shop", "pods"));
    settings.save_view(Some((&source, fake_apiserver::CONTEXT)), view("Everything", "pods"));
    settings.save_view(None, view("Everything", "deployments.apps"));
    for key in [crate::views_view::PINNED_KEY, crate::views_view::VIEWS_KEY] {
        settings.set_sidebar_open(key, true);
    }
    let (mut app, id) = started(&runtime, &server, settings);
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    pump(&runtime, &mut app, id, "the pins", |app| {
        app.tab(id).unwrap().pins.entries.iter().all(|entry| entry.standing != Standing::Unknown)
    });
    for (theme, appearance) in [("dark", Appearance::Dark), ("light", Appearance::Light)] {
        let _ = app.update(Message::SetAppearance(appearance));
        // No view applied: what acts on one is disabled. Eight pins and
        // "4 more"; two views called Everything say their kinds.
        views(&mut app, id, Event::Menu(true));
        picture(&app, &format!("kept-{theme}-unapplied"));
        views(&mut app, id, Event::Menu(false));
        // Saving under a name the kind has: Replace view.
        choose_row(&mut app, id, ViewChoice::SaveAs);
        views(&mut app, id, Event::Name("Everything".into()));
        picture(&app, &format!("kept-{theme}-replace"));
        views(&mut app, id, Event::Cancel);
        // Beside the side panel, a view applied and then changed: the
        // compact control with its dot, and More actions open.
        views(&mut app, id, Event::Apply(here("Crashing in shop")));
        pump_live(&runtime, &mut app, id);
        choose(&mut app, id, &["shop"]);
        pump_live(&runtime, &mut app, id);
        select_row(&runtime, &mut app, id, 0);
        picture(&app, &format!("kept-{theme}-compact-modified"));
        let _ = app.update(Message::Browse(id, Action::More(Some(3))));
        picture(&app, &format!("kept-{theme}-more-actions"));
        let _ = app.update(Message::Browse(id, Action::More(None)));
        let _ = app.update(Message::CloseDetail(id));
        // The two groups closed.
        for key in [crate::views_view::PINNED_KEY, crate::views_view::VIEWS_KEY] {
            let _ = app.update(Message::Shell(Msg::ToggleSubgroup(key.to_string())));
        }
        picture(&app, &format!("kept-{theme}-groups-closed"));
        for key in [crate::views_view::PINNED_KEY, crate::views_view::VIEWS_KEY] {
            let _ = app.update(Message::Shell(Msg::ToggleSubgroup(key.to_string())));
        }
        choose(&mut app, id, &[]);
        pump_live(&runtime, &mut app, id);
    }
}
