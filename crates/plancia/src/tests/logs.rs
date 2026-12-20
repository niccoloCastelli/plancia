//! The log viewer of the dock, through the window: the range of time a
//! log is read for, JSON lines read as fields, highlights, saved searches
//! and writing the lines to a file.

use super::*;
use crate::browser::logs::{Event, HighlightEdit, Panel};
use crate::dock_view::{LOG_FROM_ID, LOG_SEARCH_NAME_ID, LOG_TO_ID, highlight_id};
use plancia_core::{Colour, FieldFilter, Highlight, LogRange, SavedSearch};

const LINES: [(&str, &str); 4] = [
    ("2026-12-01T10:00:00.000000000Z", r#"{"level":"info","msg":"listening","port":8080}"#),
    ("2026-12-01T10:01:00.000000000Z", r#"{"level":"warn","msg":"slow request","path":"/cart"}"#),
    ("2026-12-01T10:02:00.000000000Z", "plain text, not JSON"),
    ("2026-12-01T10:03:00.000000000Z", r#"{"level":"error","msg":"request failed","path":"/pay"}"#),
];

/// An app with a settings file, connected to a cluster whose pod
/// `web-new-b` has written [`LINES`], with the log of that pod open in
/// the dock and read.
fn with_log(runtime: &Runtime, server: &FakeApiServer, settings: Settings, path: &std::path::Path) -> (App, TabId) {
    let (mut app, _) = App::with_settings(None, settings, Some(path.to_path_buf()), None);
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
    open_kind(runtime, &mut app, id, Section::Workloads, "pods");
    let position = (0..3).find(|&at| list(&app, id).row(at).unwrap().key.name == "web-new-b").unwrap();
    select_row(runtime, &mut app, id, position);
    drive(&mut app, |ui| ui.click("Logs").map(drop));
    read_front_log(runtime, &mut app, id);
    // The whole height for the dock, so that a column shows whole.
    let _ = app.update(Message::Dock(id, crate::dock::Event::Mode(plancia_ui::dock::Mode::Maximised)));
    (app, id)
}

fn server_with_lines(runtime: &Runtime) -> FakeApiServer {
    let server = runtime.block_on(FakeApiServer::start(shop_cluster()));
    for (time, line) in LINES {
        server.log_at("web-new-b/main", time, line);
    }
    server
}

/// Do something to the log in front, running what it starts.
fn log(runtime: &Runtime, app: &mut App, id: TabId, event: Event) {
    let dock = app.tab(id).unwrap().dock.active.unwrap();
    let task = app.update(Message::Dock(id, crate::dock::Event::Logs(dock, event)));
    run_task(runtime, app, task);
}

/// The lines of the log in front as they show.
fn lines(app: &App, id: TabId) -> Vec<String> {
    let logs = front_log(app, id);
    (0..logs.len()).map(|at| logs.shown(at, &app.log_marker).unwrap().text.into_owned()).collect()
}

/// The controls of a log open a column beside its lines; the range in it
/// is asked of the API server, and the log is read again.
#[test]
fn a_log_is_read_for_the_range_chosen_in_its_column() {
    let runtime = Runtime::new().unwrap();
    let server = server_with_lines(&runtime);
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id) = with_log(&runtime, &server, Settings::default(), &dir.path().join("settings.toml"));
    shows(&app, &["Searches", "Range", "JSON", "Fields", "Highlights", "Follow", "Previous", "Times", "Wrap"]);
    shows(&app, &["main, ended \u{b7} 4 lines \u{b7} Last 500 lines"]);
    assert!(server.log_queries().pop().unwrap().contains("tailLines=500"));

    // The column lists the ready-made ranges; the one in force is marked
    // by its look, and the status line under the log says it.
    drive(&mut app, |ui| ui.click("Range").map(drop));
    assert_eq!(front_log(&app, id).panel, Some(Panel::Range));
    shows(&app, &["Last 5 minutes", "Last 15 minutes", "Last hour", "Last 24 hours", "Everything", "Between, in UTC"]);
    drive(&mut app, |ui| ui.click("Last 15 minutes").map(drop));
    assert_eq!((front_log(&app, id).range.clone(), front_log(&app, id).total()), (LogRange::Last(900), 0));
    read_front_log(&runtime, &mut app, id);
    let query = server.log_queries().pop().unwrap();
    assert!(query.contains("sinceSeconds=900") && !query.contains("tailLines"), "{query}");
    shows(&app, &["main, ended \u{b7} 4 lines \u{b7} Last 15 minutes"]);

    // Between two moments, typed. What cannot be read is said under the fields.
    drive(&mut app, |ui| {
        ui.click(selector::id(LOG_FROM_ID))?;
        ui.typewrite("yesterday");
        Ok(())
    });
    drive(&mut app, |ui| ui.click("Read this range").map(drop));
    assert!(front_log(&app, id).range_error.is_some());
    shows(&app, &["main, ended \u{b7} 4 lines \u{b7} Last 15 minutes"]);
    log(&runtime, &mut app, id, Event::RangeFrom("2026-12-01 10:01".into()));
    drive(&mut app, |ui| {
        ui.click(selector::id(LOG_TO_ID))?;
        ui.typewrite("2026-12-01 10:02:30");
        Ok(())
    });
    drive(&mut app, |ui| ui.click("Read this range").map(drop));
    let between =
        LogRange::Between { from: Some("2026-12-01T10:01:00Z".into()), to: Some("2026-12-01T10:02:30Z".into()) };
    assert_eq!(front_log(&app, id).range, between);
    read_front_log(&runtime, &mut app, id);
    assert_eq!(lines(&app, id), [LINES[1].1, LINES[2].1]);
    shows(&app, &["main, ended \u{b7} 2 lines \u{b7} From 2026-12-01 10:01:00 to 10:02:30"]);
    // The column closes on its button.
    log(&runtime, &mut app, id, Event::ClosePanel);
    hides(&app, &["Between, in UTC"]);
}

/// Lines that are JSON objects show as their fields; the column lists
/// the fields, hides them and filters by their values.
#[test]
fn json_lines_are_read_as_fields_in_the_window() {
    let runtime = Runtime::new().unwrap();
    let server = server_with_lines(&runtime);
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id) = with_log(&runtime, &server, Settings::default(), &dir.path().join("settings.toml"));
    shows(&app, &[LINES[0].1]);

    drive(&mut app, |ui| ui.click("JSON").map(drop));
    shows(&app, &["INFO listening port=8080", "plain text, not JSON", "ERROR request failed path=/pay"]);
    shows(&app, &["main, ended \u{b7} 4 lines \u{b7} Last 500 lines \u{b7} JSON"]);
    hides(&app, &[LINES[0].1]);

    // The column: the fields with how many lines have them.
    drive(&mut app, |ui| ui.click("Fields").map(drop));
    shows(&app, &["3 of 4 lines are JSON objects.", "level", "msg", "path", "port"]);
    // A box leaves a field out of the lines.
    drive(&mut app, |ui| ui.click("port").map(drop));
    assert_eq!(lines(&app, id)[0], "INFO listening");
    // Opened, a field lists its values; a press on one filters.
    log(&runtime, &mut app, id, Event::FieldOpen("level".into()));
    shows(&app, &["error", "warn", "info"]);
    drive(&mut app, |ui| ui.click("error").map(drop));
    assert_eq!(lines(&app, id), ["ERROR request failed path=/pay"]);
    shows(
        &app,
        &["level=error", "main, ended \u{b7} 1 of 4 lines \u{b7} Last 500 lines \u{b7} JSON \u{b7} 1 field filter"],
    );
    // The chip on top of the column takes the filter off.
    drive(&mut app, |ui| ui.click("level=error").map(drop));
    assert_eq!(lines(&app, id).len(), 4);

    // A log without JSON lines says so.
    log(&runtime, &mut app, id, Event::Previous(true));
    shows(&app, &["No lines read yet."]);
}

/// Highlights and saved searches are made in their columns, kept in the
/// settings file, and there for every log after a restart.
#[test]
fn highlights_and_saved_searches_are_kept_in_the_settings() {
    let runtime = Runtime::new().unwrap();
    let server = server_with_lines(&runtime);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.toml");
    let (mut app, id) = with_log(&runtime, &server, Settings::default(), &path);

    // A highlight: added, its pattern typed, its colour stepped, for the
    // whole line. Every change is written to the settings file.
    drive(&mut app, |ui| ui.click("Highlights").map(drop));
    shows(&app, &["No highlights yet.", "Add a highlight"]);
    drive(&mut app, |ui| ui.click("Add a highlight").map(drop));
    drive(&mut app, |ui| {
        ui.click(selector::id(highlight_id(0)))?;
        ui.typewrite("failed");
        Ok(())
    });
    assert_eq!(
        app.settings.log_highlights,
        [Highlight { pattern: "failed".into(), colour: Colour::Yellow, line: false }]
    );
    log(&runtime, &mut app, id, Event::Highlight(HighlightEdit::Colour(0)));
    drive(&mut app, |ui| ui.click("The whole line").map(drop));
    let rule = Highlight { pattern: "failed".into(), colour: Colour::Red, line: true };
    assert_eq!(app.settings.log_highlights, std::slice::from_ref(&rule));
    // The line that matches has its ground; the others have none.
    let grounds: Vec<bool> =
        (0..4).map(|at| front_log(&app, id).shown(at, &app.log_marker).unwrap().ground.is_some()).collect();
    assert_eq!(grounds, [false, false, false, true]);
    // An expression that cannot be used is said under its field and marks nothing.
    log(&runtime, &mut app, id, Event::Highlight(HighlightEdit::Add));
    log(&runtime, &mut app, id, Event::Highlight(HighlightEdit::Pattern(1, "/(/".into())));
    assert!(simulator(&app).find("The expression cannot be used: unclosed group.").is_ok());
    log(&runtime, &mut app, id, Event::Highlight(HighlightEdit::Remove(1)));

    // A search, saved under a name from the Searches column.
    log(&runtime, &mut app, id, Event::Search("request".into()));
    drive(&mut app, |ui| ui.click("Searches").map(drop));
    shows(&app, &["No saved searches yet.", "Saves the search that is on: request."]);
    drive(&mut app, |ui| {
        ui.click(selector::id(LOG_SEARCH_NAME_ID))?;
        ui.typewrite("Requests");
        Ok(())
    });
    let saved: Vec<iced::Task<Message>> = press(&mut app, "Save");
    saved.into_iter().for_each(|task| run_task(&runtime, &mut app, task));
    let requests = SavedSearch { name: "Requests".into(), text: "request".into(), filters: vec![] };
    assert_eq!(app.settings.log_searches, std::slice::from_ref(&requests));
    shows(&app, &["Requests", "Saved search Requests"]);
    // One with a field filter.
    log(&runtime, &mut app, id, Event::Search(String::new()));
    log(&runtime, &mut app, id, Event::Filter(FieldFilter { field: "level".into(), value: "warn".into() }));
    log(&runtime, &mut app, id, Event::SearchName("Warnings".into()));
    log(&runtime, &mut app, id, Event::SaveSearch);
    assert_eq!(app.settings.log_searches.len(), 2);
    assert_eq!(lines(&app, id), ["WARN slow request path=/cart"]);
    // A press on a saved search applies it.
    drive(&mut app, |ui| ui.click("Requests").map(drop));
    assert_eq!((front_log(&app, id).search.as_str(), front_log(&app, id).filters.len()), ("request", 0));
    assert_eq!(lines(&app, id).len(), 2);

    // The settings file has them, and a restart finds them.
    let text = std::fs::read_to_string(&path).unwrap();
    for part in ["[[log-highlights]]", "pattern = \"failed\"", "colour = \"red\"", "whole-line = true"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    assert!(text.contains("[[log-searches]]") && text.contains("name = \"Warnings\""), "{text}");
    let loaded = Settings::load(&path);
    assert_eq!(loaded.warning, None);
    let (mut restarted, id) = with_log(&runtime, &server, loaded.settings, &path);
    assert_eq!(restarted.settings.log_highlights, [rule]);
    let grounds: Vec<bool> =
        (0..4).map(|at| front_log(&restarted, id).shown(at, &restarted.log_marker).unwrap().ground.is_some()).collect();
    assert_eq!(grounds, [false, false, false, true], "the highlights mark a log from its first line");
    drive(&mut restarted, |ui| ui.click("Searches").map(drop));
    shows(&restarted, &["Requests", "Warnings", "level=warn"]);
    drive(&mut restarted, |ui| ui.click("Warnings").map(drop));
    assert_eq!(lines(&restarted, id), ["WARN slow request path=/cart"]);
    // Removing one forgets it, in the file too.
    log(&runtime, &mut restarted, id, Event::RemoveSearch("Requests".into()));
    assert_eq!(restarted.settings.log_searches.len(), 1);
    assert!(!std::fs::read_to_string(&path).unwrap().contains("Requests"));
}

/// The lines that show are written to the file chosen, as text or as
/// JSON Lines by its name, and a toast says how many went where.
#[test]
fn the_lines_that_show_are_saved_to_a_file() {
    let runtime = Runtime::new().unwrap();
    let server = server_with_lines(&runtime);
    let dir = tempfile::tempdir().unwrap();
    let (mut app, id) = with_log(&runtime, &server, Settings::default(), &dir.path().join("settings.toml"));
    let dock = app.tab(id).unwrap().dock.active.unwrap();
    let toasts =
        |app: &App| -> Vec<String> { app.shell.toasts.shown().iter().map(|toast| toast.text.clone()).collect() };
    let save = |app: &mut App, path: &std::path::Path| {
        let task = app.update(Message::LogExportPicked(id, dock, Some(path.to_path_buf())));
        run_task(&runtime, app, task);
    };

    // The button asks where; the dialog closed without a file writes nothing.
    assert!(simulator(&app).find("Save the lines shown to a file").is_err(), "a tooltip, not a label");
    let effect = app.tabs[0].dock.update(crate::dock::Event::Logs(dock, Event::Export), "fake");
    assert_eq!(effect, crate::dock::Effect::ExportLog(dock));
    let _ = app.update(Message::LogExportPicked(id, dock, None));
    assert!(toasts(&app).is_empty());

    // As text: whole timestamps, the text as it was written.
    let text = dir.path().join("web.log");
    save(&mut app, &text);
    let expected: String = LINES.iter().map(|(time, line)| format!("{time} {line}\n")).collect();
    assert_eq!(std::fs::read_to_string(&text).unwrap(), expected);
    assert_eq!(toasts(&app), [format!("Saved 4 lines to {}", text.display())]);

    // Only what shows, and as JSON Lines when the name says so.
    log(&runtime, &mut app, id, Event::Search("request".into()));
    log(&runtime, &mut app, id, Event::Json(true));
    let json = dir.path().join("web.jsonl");
    save(&mut app, &json);
    let written = std::fs::read_to_string(&json).unwrap();
    let rows: Vec<serde_json::Value> = written.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["pod"], "web-new-b");
    assert_eq!(rows[0]["container"], "main");
    assert_eq!(rows[0]["namespace"], "shop");
    assert_eq!(rows[0]["time"], LINES[1].0);
    assert_eq!(rows[1]["text"], LINES[3].1);
    assert_eq!(toasts(&app).last().unwrap(), &format!("Saved 2 lines to {}", json.display()));

    // A place that cannot be written says so.
    let nowhere = dir.path().join("no/such/folder/web.log");
    save(&mut app, &nowhere);
    let said = toasts(&app).pop().unwrap();
    assert!(said.starts_with(&format!("The log could not be saved to {}", nowhere.display())), "{said}");
}
