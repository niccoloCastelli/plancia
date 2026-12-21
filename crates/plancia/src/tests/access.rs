//! The Access view: it is in the Access Control group, lists what a
//! subject may do from the roles and bindings of the cluster, asks the
//! API server one question, and is reached from a service account or a
//! pod. Nothing in it changes the cluster.

use iced::keyboard::key::Named;
use iced::keyboard::{Key, Modifiers};
use plancia_core::access::{RBAC, Subject};
use plancia_ui::Status;

use super::*;
use crate::access::{Event, Kind, Snapshot};
use crate::browser::Command;
use crate::shell::Msg;

const WEB: &str = "system:serviceaccount:shop:web";

/// The shop, with service accounts, roles and bindings: `shop/web` may
/// read pods and services in its namespace (a ClusterRole through a
/// RoleBinding), read its secrets and exec into pods (a Role), and a
/// ClusterRoleBinding names every service account for a role that is
/// not there.
fn guarded_shop() -> Behaviour {
    let account = |namespace: &str, name: &str| json!({"metadata": {"name": name, "namespace": namespace}});
    let binding = |namespace: Option<&str>, name: &str, kind: &str, role: &str, subject: serde_json::Value| {
        let mut metadata = json!({"name": name});
        if let Some(namespace) = namespace {
            metadata["namespace"] = json!(namespace);
        }
        json!({"metadata": metadata, "roleRef": {"apiGroup": RBAC, "kind": kind, "name": role}, "subjects": [subject]})
    };
    let web = json!({"kind": "ServiceAccount", "name": "web", "namespace": "shop"});
    shop_cluster()
        .with_rbac()
        .with_object("serviceaccounts", account("shop", "web"))
        .with_object("serviceaccounts", account("shop", "default"))
        .with_object("serviceaccounts", account("other", "default"))
        .with_object(
            "clusterroles",
            json!({"metadata": {"name": "view"}, "rules": [
                {"apiGroups": [""], "resources": ["pods", "services"], "verbs": ["get", "list", "watch"]}]}),
        )
        .with_object(
            "roles",
            json!({"metadata": {"name": "operator", "namespace": "shop"}, "rules": [
                {"apiGroups": [""], "resources": ["secrets"], "verbs": ["get"]},
                {"apiGroups": [""], "resources": ["pods/exec"], "verbs": ["create"]},
                {"apiGroups": [""], "resources": ["pods"], "verbs": ["delete"]}]}),
        )
        .with_object("rolebindings", binding(Some("shop"), "web-view", "ClusterRole", "view", web.clone()))
        .with_object("rolebindings", binding(Some("shop"), "web-operator", "Role", "operator", web))
        .with_object(
            "clusterrolebindings",
            binding(None, "ghost", "ClusterRole", "gone", json!({"kind": "Group", "name": "system:serviceaccounts"})),
        )
        .permit(WEB, "get", "pods", "shop")
        .permit("tester", "list", "pods", "")
        .with_identity("tester", &["system:authenticated"])
}

fn access(app: &App, id: TabId) -> &crate::access::Access {
    &app.tab(id).unwrap().access
}

/// Do something in the view and carry out what it asks of the cluster,
/// as the app's runtime would.
fn send(runtime: &Runtime, app: &mut App, id: TabId, event: Event) {
    let task = app.update_access(id, event);
    run_task(runtime, app, task);
}

/// Go to the view and let it read the cluster.
fn shown(runtime: &Runtime, app: &mut App, id: TabId) {
    app.settings.set_sidebar_open(Section::AccessControl.key(), true);
    let _ = app.update(Message::SelectSection(id, Section::Access));
    assert!(access(app, id).loading);
    send(runtime, app, id, Event::Refresh);
    assert!(access(app, id).snapshot.is_some());
}

fn labels(app: &App, id: TabId) -> Vec<String> {
    access(app, id).lines.iter().map(|line| format!("{}{}", "  ".repeat(line.depth.into()), line.label)).collect()
}

fn web() -> Subject {
    Subject::ServiceAccount { namespace: "shop".into(), name: "web".into() }
}

#[test]
fn the_view_is_in_the_access_control_group_and_lists_what_a_service_account_may_do() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(guarded_shop()));
    let (mut app, id) = connected(&runtime, &server);
    // Only this group open, so that its entries are in the window.
    for section in Section::ALL {
        app.settings.set_sidebar_open(section.key(), section == Section::AccessControl);
    }

    // The entry is under Access Control, after its kinds, and opens the view.
    shows(&app, &["Service accounts", "Cluster role bindings", "Access"]);
    drive(&mut app, |ui| ui.click("Access").map(drop));
    assert_eq!(app.tab(id).unwrap().section, Section::Access);
    assert_eq!(app.window_title(), format!("{} \u{b7} Access", fake_apiserver::CONTEXT));
    shows(
        &app,
        &["Reading the roles and bindings of the cluster.", "Service account", "User", "Group", "Me", "Can it"],
    );
    send(&runtime, &mut app, id, Event::Refresh);
    shows(&app, &["Whose access?"]);
    hides(&app, &["Open role", "Open binding"]);

    // A service account is picked by namespace, then by name.
    assert_eq!(access(&app, id).account_namespaces, ["other", "shop"]);
    send(&runtime, &mut app, id, Event::Namespace("shop".into()));
    send(&runtime, &mut app, id, Event::Name("web".into()));
    assert_eq!(
        labels(&app, id),
        ["Cluster-wide", "  ClusterRole gone", "Namespace shop", "  pods", "  pods/exec", "  secrets", "  services",]
    );
    shows(&app, &["Cluster-wide", "Namespace shop", "pods/exec", "get, list, watch, delete", "2 roles"]);
    shows(&app, &["Risky: reads secrets", "Risky: pod exec"]);
    assert_eq!(access(&app, id).lines[5].granted, "Role shop/operator through RoleBinding shop/web-operator");
    // The binding whose role is gone says so, and through what it comes.
    shows(&app, &["ClusterRole gone", "Role not found", "2 flagged"]);
    assert_eq!(access(&app, id).lines[1].granted, "through ClusterRoleBinding ghost");
    let lines = &access(&app, id).lines;
    assert_eq!(lines[5].mark, Some((Status::Warning, "Risky: reads secrets".to_string())));
    // A binding without its role is not a risk: the unknown mark.
    assert_eq!(lines[1].mark, Some((Status::Unknown, "Role not found".to_string())));

    // A resource two roles grant opens into them, by the chevron or by
    // a press anywhere on its line; another press closes it. A line
    // that groups others does nothing else.
    send(&runtime, &mut app, id, Event::Toggle(3));
    assert_eq!(labels(&app, id)[3..6], ["  pods", "    view", "    shop/operator"]);
    drive(&mut app, |ui| ui.click("pods").map(drop));
    assert_eq!(labels(&app, id).len(), 7);
    drive(&mut app, |ui| ui.click("Namespace shop").map(drop));
    assert_eq!(labels(&app, id), ["Cluster-wide", "  ClusterRole gone", "Namespace shop"]);
    assert_eq!(app.tab(id).unwrap().section, Section::Access);
    assert!(app.tab(id).unwrap().browser.detail.is_none(), "no side panel for a line that groups");
    drive(&mut app, |ui| ui.click("Namespace shop").map(drop));
    drive(&mut app, |ui| ui.click("pods").map(drop));
    assert_eq!(labels(&app, id)[3..6], ["  pods", "    view", "    shop/operator"]);
    // No button that cannot be pressed: a line with several roles has
    // none to go to, one of its roles has.
    hides(&app, &["Open role", "Open binding"]);
    send(&runtime, &mut app, id, Event::Step(1));
    shows(&app, &["Open role", "Open binding"]);
    assert_eq!(access(&app, id).lines[4].granted, "through RoleBinding shop/web-view");

    // The filter shows what matches under its scope.
    send(&runtime, &mut app, id, Event::Filter("exec".into()));
    assert_eq!(labels(&app, id), ["Namespace shop", "  pods/exec"]);
    shows(&app, &["1 of 4 rules"]);
    send(&runtime, &mut app, id, Event::Filter("no-such-thing".into()));
    shows(&app, &["No match", "Clear the filter"]);
    drive(&mut app, |ui| ui.click("Clear the filter").map(drop));
    assert_eq!(labels(&app, id).len(), 9);

    // A line is selected with the pointer, and Open role goes to the
    // role in its list with the side panel on it.
    drive(&mut app, |ui| ui.click("secrets").map(drop));
    assert_eq!(access(&app, id).selected_line().unwrap().label, "secrets");
    drive(&mut app, |ui| ui.click("Open role").map(drop));
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.section, Section::AccessControl);
    assert_eq!(tab.browser.current_kind().map(|kind| kind.kind.as_str()), Some("Role"));
    assert_eq!(tab.browser.filter, "operator");
    // Coming back, the subject and the list are as they were left.
    let _ = app.update(Message::SelectSection(id, Section::Access));
    assert!(!access(&app, id).loading, "what was read is kept");
    assert_eq!(access(&app, id).subject(), Some(web()));
    drive(&mut app, |ui| ui.click("Open binding").map(drop));
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.browser.current_kind().map(|kind| kind.kind.as_str()), Some("RoleBinding"));
    assert_eq!(tab.browser.filter, "web-operator");

    // Someone no binding names is granted nothing, and the view says so.
    let _ = app.update(Message::SelectSection(id, Section::Access));
    send(&runtime, &mut app, id, Event::Kind(Kind::User));
    hides(&app, &["Namespace shop"]);
    shows(&app, &["Whose access?"]);
    send(&runtime, &mut app, id, Event::Typed("jane".into()));
    shows(&app, &["Nothing is granted"]);
    // Enter in the name field goes on to the question.
    assert_eq!(app.tabs[0].access.update(Event::Named, None), crate::access::Effect::FocusQuestion);
    // Me: who the kubeconfig is to the cluster.
    send(&runtime, &mut app, id, Event::Kind(Kind::Me));
    shows(&app, &["tester", "in system:authenticated", "Can I", "Nothing is granted"]);
}

#[test]
fn the_question_is_answered_by_the_api_server_also_on_a_read_only_cluster() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(guarded_shop().writable()));
    let (mut app, id) = connected(&runtime, &server);
    // The cluster is read-only in Plancia: the gate is shut.
    let source = server.kubeconfig();
    app.settings.set_guard(&source, fake_apiserver::CONTEXT, false, true);
    let _ = app.update(Message::Tick);
    assert!(app.tab(id).unwrap().gate.is_read_only());
    shown(&runtime, &mut app, id);
    assert!(access(&app, id).snapshot.as_ref().unwrap().me.is_ok(), "who one is was asked through the shut gate");

    send(&runtime, &mut app, id, Event::Show(web()));
    assert!(!access(&app, id).can_ask(), "there is no question yet");
    send(&runtime, &mut app, id, Event::Resource("pods".into()));
    // The namespace starts as the account's.
    assert_eq!(access(&app, id).check.namespace, "shop");
    drive(&mut app, |ui| ui.click("Check").map(drop));
    assert!(access(&app, id).check.asking);
    shows(&app, &["Asking the API server."]);
    // The click's task was dropped by the test: ask again and let it run.
    let _ = app.update(Message::Access(id, Event::Resource("pod".into())));
    send(&runtime, &mut app, id, Event::Ask);
    shows(
        &app,
        &[
            "Allowed",
            "Service account shop/web can get pods in shop.",
            &format!("The API server says: RBAC: allowed by a rule for {WEB}"),
            "RBAC grants it by ClusterRole view through RoleBinding shop/web-view.",
        ],
    );
    let sent = server.reviews().pop().unwrap();
    assert_eq!(sent["spec"]["user"], WEB);
    assert_eq!(sent["spec"]["resourceAttributes"], json!({"namespace": "shop", "resource": "pods", "verb": "get"}));

    // Escape takes the answer off the screen.
    let _ = app.update(Message::Dismiss);
    assert!(access(&app, id).check.answer.is_none());
    hides(&app, &["Allowed"]);

    // Denied: nothing allows it elsewhere.
    send(&runtime, &mut app, id, Event::CheckNamespace("other".into()));
    hides(&app, &["Allowed"]);
    send(&runtime, &mut app, id, Event::Ask);
    shows(
        &app,
        &[
            "Denied",
            "Service account shop/web cannot get pods in other.",
            "No authorizer of the cluster allows it; the API server gives no reason.",
        ],
    );
    // A group is taken from what the cluster serves when it is not written.
    send(&runtime, &mut app, id, Event::Resource("deployments".into()));
    send(&runtime, &mut app, id, Event::Ask);
    shows(&app, &["Service account shop/web cannot get deployments.apps in other."]);

    // Oneself, in the whole cluster: allowed by something that is not a
    // role Plancia read.
    send(&runtime, &mut app, id, Event::Kind(Kind::Me));
    send(&runtime, &mut app, id, Event::Resource("pods".into()));
    send(&runtime, &mut app, id, Event::Verb("list"));
    send(&runtime, &mut app, id, Event::CheckNamespace(String::new()));
    send(&runtime, &mut app, id, Event::Ask);
    shows(
        &app,
        &[
            "You (tester) can list pods in the whole cluster.",
            "No role of the cluster grants it: another authorizer allows it.",
        ],
    );
    // Nothing but reads and the reviews went to the read-only cluster.
    let others: Vec<String> = server
        .requests()
        .into_iter()
        .filter(|request| !request.starts_with("GET ") && !request.contains("reviews"))
        .collect();
    assert_eq!(others, Vec::<String>::new());
}

#[test]
fn a_service_account_and_a_pod_lead_to_the_view() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(guarded_shop()));
    let (mut app, id) = connected(&runtime, &server);

    // The row menu of a service account.
    open_kind(&runtime, &mut app, id, Section::AccessControl, "serviceaccounts");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web").unwrap();
    select_row(&runtime, &mut app, id, position);
    assert!(menu_labels(&app, id).contains(&"Check access".to_string()));
    // Its side panel has the same.
    shows(&app, &["Check access"]);
    let _ = app.update(Message::Browse(id, Action::Run(Command::CheckAccess)));
    assert_eq!(app.tab(id).unwrap().section, Section::Access);
    assert_eq!(access(&app, id).subject(), Some(web()));
    assert!(access(&app, id).loading, "the roles are read on the way");
    send(&runtime, &mut app, id, Event::Refresh);
    shows(&app, &["Namespace shop", "secrets"]);

    // A pod: the service account it runs as, once the whole pod is read.
    open_kind(&runtime, &mut app, id, Section::Workloads, "pods");
    assert!(!menu_labels(&app, id).contains(&"Check access".to_string()), "the menu of a pod has none");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-a").unwrap();
    select_row(&runtime, &mut app, id, position);
    let detail = app.tab(id).unwrap().browser.detail.as_ref().unwrap();
    assert_eq!(detail.account, Some(("shop".to_string(), "web".to_string())));
    send(&runtime, &mut app, id, Event::Kind(Kind::Group));
    // In a pod's panel it is an icon beside Logs and Shell, which keep
    // their labels whole at the panel's usual width.
    shows(&app, &["Logs", "Shell"]);
    hides(&app, &["Check access"]);
    picture(&app, "access-pod-side-panel");
    let _ = app.update(Message::Browse(id, Action::CheckAccess));
    assert_eq!(app.tab(id).unwrap().section, Section::Access);
    assert_eq!(access(&app, id).subject(), Some(web()));
    // What has no service account has no such button.
    open_kind(&runtime, &mut app, id, Section::Config, "configmaps");
    select_row(&runtime, &mut app, id, 0);
    hides(&app, &["Check access"]);
}

#[test]
fn what_may_not_be_read_is_said_and_the_question_still_works() {
    let runtime = Runtime::new().unwrap();
    let mut behaviour = guarded_shop();
    behaviour.forbid = vec!["clusterroles".into(), "serviceaccounts".into()];
    behaviour.identity = None;
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    let (mut app, id) = connected(&runtime, &server);
    shown(&runtime, &mut app, id);
    let snapshot: &Snapshot = access(&app, id).snapshot.as_ref().unwrap();
    assert!(snapshot.accounts.is_err() && snapshot.me.is_err());

    // The accounts cannot be listed: namespace and name are typed.
    assert!(access(&app, id).account_namespaces.is_empty());
    send(&runtime, &mut app, id, Event::Namespace("shop".into()));
    send(&runtime, &mut app, id, Event::Name("web".into()));
    // The list says what it lacks; the ClusterRole behind a binding may
    // exist, so it is "not read", not "not found".
    let reason = &access(&app, id).snapshot.as_ref().unwrap().rbac.unread[0].1;
    assert!(reason.starts_with("not allowed to list cluster roles (403 Forbidden)"), "{reason}");
    let said = format!(
        "The cluster roles could not be read, so this list may miss grants: {reason}. The question above is \
         answered by the API server and is not affected."
    );
    shows(&app, &[&said]);
    let view: Vec<_> = access(&app, id).lines.iter().filter(|line| line.label == "ClusterRole view").collect();
    assert_eq!(view[0].mark, Some((Status::Unknown, "Role not read".to_string())));
    shows(&app, &["Role not read", "secrets"]);
    // The question does not need the roles.
    send(&runtime, &mut app, id, Event::Resource("pods".into()));
    send(&runtime, &mut app, id, Event::CheckNamespace("shop".into()));
    send(&runtime, &mut app, id, Event::Ask);
    shows(&app, &["Allowed", "Service account shop/web can get pods in shop."]);
    hides(&app, &["No role of the cluster grants it: another authorizer allows it."]);

    // Me, on a cluster that does not say who one is: the rules the API
    // server reports for a namespace, without their roles.
    let task = app.update_access(id, Event::Kind(Kind::Me));
    assert!(access(&app, id).reported());
    run_task(&runtime, &mut app, task);
    assert_eq!(labels(&app, id), ["Namespace shop", "  pods"]);
    shows(&app, &["rules in"]);
    assert_eq!(access(&app, id).lines[1].granted, "Reported by the API server");
}

#[test]
fn the_list_is_walked_with_the_keyboard() {
    let runtime = Runtime::new().unwrap();
    let server = runtime.block_on(FakeApiServer::start(guarded_shop()));
    let (mut app, id) = connected(&runtime, &server);
    shown(&runtime, &mut app, id);
    send(&runtime, &mut app, id, Event::Show(web()));
    let key = |app: &mut App, name: Named| {
        let _ = app.update(Message::Shell(Msg::Key(Key::Named(name), Modifiers::empty(), false)));
    };
    // The list is a region of the window's focus order.
    for _ in 0..5 {
        if app.shows_ring(crate::keys::TABLE) {
            break;
        }
        key(&mut app, Named::F6);
    }
    assert!(app.shows_ring(crate::keys::TABLE), "F6 reaches the list");
    let selected = |app: &App| access(app, id).selected_position();
    key(&mut app, Named::ArrowDown);
    assert_eq!(selected(&app), Some(0));
    key(&mut app, Named::End);
    assert_eq!(selected(&app), Some(6));
    key(&mut app, Named::Home);
    // Left closes a scope, Right opens it again; Space does either.
    key(&mut app, Named::ArrowLeft);
    assert_eq!(
        labels(&app, id),
        ["Cluster-wide", "Namespace shop", "  pods", "  pods/exec", "  secrets", "  services"]
    );
    key(&mut app, Named::Space);
    assert_eq!(labels(&app, id).len(), 7);
    // Enter on a line with one role goes to it.
    key(&mut app, Named::End);
    key(&mut app, Named::Enter);
    let tab = app.tab(id).unwrap();
    assert_eq!(tab.section, Section::AccessControl);
    assert_eq!(tab.browser.current_kind().map(|kind| kind.kind.as_str()), Some("ClusterRole"));
    assert_eq!(tab.browser.filter, "view");
}

/// The view drawn in both themes into `target/snapshots`, for a human to
/// look at: a service account with a dangerous role, an answer, and the
/// empty state. Not compared, as the other screens.
#[test]
fn the_access_view_renders_in_both_themes() {
    let runtime = Runtime::new().unwrap();
    let admin = json!({"metadata": {"name": "cluster-admin"}, "rules": [
        {"apiGroups": ["*"], "resources": ["*"], "verbs": ["*"]},
        {"nonResourceURLs": ["*"], "verbs": ["*"]}]});
    let bound = json!({"metadata": {"name": "web-admin"},
        "roleRef": {"apiGroup": RBAC, "kind": "ClusterRole", "name": "cluster-admin"},
        "subjects": [{"kind": "ServiceAccount", "name": "web", "namespace": "shop"}]});
    let behaviour = guarded_shop().with_object("clusterroles", admin).with_object("clusterrolebindings", bound);
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        shown(&runtime, &mut app, id);
        picture(&app, &format!("access-{theme}-empty"));
        send(&runtime, &mut app, id, Event::Show(web()));
        send(&runtime, &mut app, id, Event::Toggle(5));
        send(&runtime, &mut app, id, Event::Resource("pods".into()));
        send(&runtime, &mut app, id, Event::Ask);
        // Both levels take the warning mark, and say which they are.
        shows(&app, &["Dangerous: cluster-admin", "Risky: reads secrets", "Allowed"]);
        let marks: Vec<Status> =
            access(&app, id).lines.iter().filter_map(|line| line.mark.clone()).map(|m| m.0).collect();
        assert!(marks.iter().all(|status| matches!(status, Status::Warning | Status::Unknown)), "{marks:?}");
        shows(&app, &["6 rules"]);
        assert_eq!(access(&app, id).lines[3].label, "* (non-resource paths)");
        picture(&app, &format!("access-{theme}-service-account"));
        send(&runtime, &mut app, id, Event::CheckNamespace("other".into()));
        send(&runtime, &mut app, id, Event::Verb("delete"));
        send(&runtime, &mut app, id, Event::Ask);
        send(&runtime, &mut app, id, Event::Filter("secret".into()));
        picture(&app, &format!("access-{theme}-denied"));
        // Me, with what the cluster calls the kubeconfig.
        send(&runtime, &mut app, id, Event::Filter(String::new()));
        send(&runtime, &mut app, id, Event::Kind(Kind::Me));
        send(&runtime, &mut app, id, Event::Verb("list"));
        send(&runtime, &mut app, id, Event::CheckNamespace(String::new()));
        send(&runtime, &mut app, id, Event::Ask);
        picture(&app, &format!("access-{theme}-me"));
    }
    // A cluster that will not answer about someone else: Not answered.
    let mut behaviour = guarded_shop();
    behaviour.forbid_reviews = true;
    let server = runtime.block_on(FakeApiServer::start(behaviour));
    for (appearance, theme) in [(Appearance::Dark, "dark"), (Appearance::Light, "light")] {
        let (mut app, id) = connected(&runtime, &server);
        while app.appearance != appearance {
            let _ = app.update(Message::CycleAppearance);
        }
        shown(&runtime, &mut app, id);
        send(&runtime, &mut app, id, Event::Show(web()));
        send(&runtime, &mut app, id, Event::Resource("pods".into()));
        send(&runtime, &mut app, id, Event::Ask);
        shows(&app, &["Not answered", "Whether Service account shop/web can get pods in shop is not known."]);
        picture(&app, &format!("access-{theme}-not-answered"));
    }
}
