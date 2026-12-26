//! Development aids, compiled in only with the `screenshot` feature, for
//! checking the app on a real display without a person at the keyboard.
//! Without the feature every function here does nothing.
//!
//! - `PLANCIA_SHOW=<section>/<kind>` (e.g. `workloads/pods`) opens that
//!   list as soon as the first cluster tab knows what its cluster serves.
//! - `PLANCIA_FILTER=<text>`, `PLANCIA_SORT=<column index>[:desc]`,
//!   `PLANCIA_SELECT=<row>` and `PLANCIA_DETAIL=yaml|logs|shell|edit` then filter
//!   and sort the list, select a row and switch the detail panel to that tab.
//!   `PLANCIA_SORT` also sorts the Helm releases, the Argo CD Applications
//!   and the Traffic paths, when `PLANCIA_SHOW` opens one of those.
//!   `PLANCIA_EXPAND=<line,line>` opens those lines of the list, one after
//!   the other, before the row is selected.
//!   `PLANCIA_SCROLL=<pixels>` scrolls the list down by that much before
//!   the row is selected.
//! - `PLANCIA_LOG=<step,step>` with `PLANCIA_DETAIL=logs` then does these
//!   to the log, in order: `json`, `range`, `fields`, `highlights` and
//!   `searches` (the columns), `max` (the dock at full height),
//!   `search:<text>`, `last:<seconds>`, `from:<moment>` and
//!   `to:<moment>` (with dots for the colons of a time) then `between`,
//!   `open:<field>`,
//!   `filter:<field>=<value>`, `highlight:<pattern>` (a new rule; the
//!   settings folder should be a scratch one) and `export:<file>` (three
//!   seconds later, so `PLANCIA_WAIT` should be longer).
//! - `PLANCIA_PIN=1` pins the row `PLANCIA_SELECT` selected.
//!   `PLANCIA_VIEW=<step,step>` does these to the saved views, in order:
//!   `menu` (the menu of the view header), `ask` (the Save view dialog),
//!   `name:<text>`, `save:<name>` (the list as it is, under that name),
//!   `global`, `rename`, `delete` (on the applied view), and
//!   `apply:<kind>/<name>` or `apply-global:<kind>/<name>` (the kind as
//!   kubectl names it, e.g. `pods`). The settings folder should be a
//!   scratch one.
//! - `PLANCIA_NAMESPACES=<a,b>` chooses those namespaces before the list
//!   opens; `PLANCIA_PICKER=open|<search text>` leaves the namespace
//!   picker's menu open; `PLANCIA_DRAWER=<width>` drags the detail drawer
//!   to that width; `PLANCIA_FOLD=<line,line>` folds the YAML blocks that
//!   start at those lines (from 0); `PLANCIA_SIDEWAYS=<pixels>` scrolls
//!   the table sideways by that much, with its scrollbar showing;
//!   `PLANCIA_REORDER=<column>:<gap>[:drop]` drags the header of that
//!   shown column over that gap between columns, where the line marks
//!   it, and with `drop` leaves it there.
//! - `PLANCIA_BENCH_SCROLL=<frames>[:<pixels per frame>]` scrolls the list
//!   by that much on every frame and prints how long the frames took,
//!   and for each slow frame what the app did in it (its update, building
//!   the view, layout, drawing, the widgets' events): what is left of the
//!   frame is the renderer and the display. A frame is slow past 25 ms,
//!   or past `PLANCIA_BENCH_SLOW=<ms>`. Each is printed with the second
//!   of the minute it ended at: slow frames that fall on the same second
//!   in run after run are the desktop's doing, not the app's.
//! - `PLANCIA_MEMORY=<seconds>` waits that long once the list is up, then
//!   prints how much memory the process holds.
//! - `PLANCIA_OPEN=menu:<index>|settings|about|rail-menu:<context>` starts
//!   with that menu or dialog open; `rename:<context>`,
//!   `cluster-settings:<context>` and `cluster-menu:<context>@<x>,<y>`, `fleet-menu:<context>@<x>,<y>` with that dialog
//!   of a cluster.
//! - `PLANCIA_IMPORT=<file>` imports that kubeconfig as if it had been
//!   picked in the file dialog.
//! - `PLANCIA_AUTOMATION=<row>|new|runs|run:<row>|edit:<row>` with
//!   `PLANCIA_SHOW=automations` selects an automation of the library,
//!   starts a new one, shows the runs, runs the one at that row, or types
//!   a character into its text.
//!   `PLANCIA_AUTOMATE=<index>` runs the automation at that position on
//!   the row `PLANCIA_SELECT` selected (on every row of the list with
//!   `PLANCIA_SELECT_ALL=1`, each with a run of its own), `PLANCIA_CONFIRM=1` answers its
//!   question, and `PLANCIA_WAIT=<milliseconds>` waits that long before
//!   the picture, for the run to get somewhere.
//! - `PLANCIA_DETAIL=files` opens the files of the pod `PLANCIA_SELECT`
//!   selected in the dock, and
//!   `PLANCIA_FILES=<path>[,view:<name>][,download:<name>=<local file>][,download:<name>/=<local folder>][,upload:<local path>[+<local path>]][,max]`
//!   goes to that directory, then looks at a file, copies an entry to
//!   this computer or copies local files into the directory (which the
//!   gate and the questions still stand before), or maximises the dock.
//!   `PLANCIA_DETAIL=node-shell` asks for a shell on the node selected;
//!   `PLANCIA_TYPE_NAME` and `PLANCIA_CONFIRM=1` answer the question.
//! - `PLANCIA_CREATE=open|template:<position>|file:<path>[,validate]`
//!   opens the Create resource dialog, on that template or with that
//!   file as if it had been dropped on the window; `validate` asks the
//!   server for a dry run two seconds later. It never applies.
//!   `PLANCIA_SECRET=show:<position>|edit` shows one value of the Secret
//!   `PLANCIA_SELECT` selected, or starts the edit of its values: a
//!   picture taken with a value showing is not one to keep.
//! - `PLANCIA_DO=delete|restart|cordon|drain` asks for that on the row
//!   `PLANCIA_SELECT` selected, as its menu does; on a protected cluster
//!   `PLANCIA_TYPE_NAME=<text>` types that into the question's name
//!   field, and `PLANCIA_CONFIRM=1` answers the question as its button
//!   does (which goes nowhere unless the name is right).
//! - `PLANCIA_ARGO=<row>[:resources|diff|history|refresh|hard|sync|sync-all|refresh-all]` with
//!   `PLANCIA_SHOW=argocd` opens the Application at that row of the flat
//!   list and shows that tab of its side panel, or asks Argo CD for that
//!   as the buttons do (a sync is confirmed as the dialog offers it);
//!   `PLANCIA_WAIT` then says when the picture is taken.
//! - `PLANCIA_FORWARD=<pod|svc>/<namespace>/<name>:<port>[:<local port>][:save][:open][:edit]`
//!   with `PLANCIA_SHOW=portforwards` forwards that port as the side
//!   panel's button does, then saves the forward, gives it that fixed
//!   local port (which saves it too), opens it in the browser or leaves
//!   its edit dialog open;
//!   `PLANCIA_WAIT` then says when the picture is taken.
//! - `PLANCIA_ACCESS=sa/<namespace>/<name>|user/<name>|group/<name>|me`
//!   with `PLANCIA_SHOW=access` shows that subject in the Access view;
//!   after it, `:<verb>,<resource>[,<namespace>[,<name>]]` asks the API
//!   server that question, `:open=<line>` opens that line of the list
//!   and `:filter=<text>` filters it. `PLANCIA_WAIT` then says when the
//!   picture is taken.
//! - `PLANCIA_TRAFFIC=<step>,<step>` with `PLANCIA_SHOW=trafficpaths`
//!   drives the Traffic paths view after `PLANCIA_WAIT` (three seconds
//!   unless said): a number opens or closes the line at that position,
//!   `problems` shows only the entry points with a problem and
//!   `filter:<text>` filters them.
//! - `PLANCIA_SHOW=fleet` shows the fleet page once the first cluster tab
//!   knows what its cluster serves; `PLANCIA_FLEET=<context,context>`
//!   opens those contexts beside it first. The picture is taken after
//!   `PLANCIA_WAIT` (four seconds unless said).
//! - `PLANCIA_RANGE=1h|6h|24h|7d` starts with that range chosen for the
//!   charts of Prometheus.
//! - `PLANCIA_PALETTE=<text>` opens the command palette and types that
//!   into it before the picture (an empty value only opens it).
//! - `PLANCIA_CLOSE_AFTER=<milliseconds>` asks the window to close that
//!   long after it opened, as its close button does, to try the system
//!   tray; `PLANCIA_SHOW_AFTER=<milliseconds>` then asks for it back, as
//!   a press on the tray's icon does.
//! - `PLANCIA_SCREENSHOT=<file.png>` saves a picture of the window once
//!   all of that has happened (or, without `PLANCIA_SHOW`, once the first
//!   cluster tab has connected), then exits.

use iced::Task;

use crate::app::{Message, TabId};

#[cfg(feature = "screenshot")]
pub use enabled::{Msg, update};

/// Called when a cluster tab has connected and loaded its namespaces, or
/// failed to.
pub fn settled() -> Task<Message> {
    #[cfg(feature = "screenshot")]
    if std::env::var_os("PLANCIA_SHOW").is_none() {
        return enabled::capture_soon();
    }
    Task::none()
}

/// Called once when the app starts. `PLANCIA_OPEN=menu:<index>`,
/// `settings`, `about`, `rail-menu:<context>` or `remove-entry:<context>` opens that part of the
/// chrome, so a screenshot can show it.
pub fn boot(_app: &mut crate::app::App) {
    #[cfg(feature = "screenshot")]
    if let Ok(range) = std::env::var("PLANCIA_RANGE") {
        use plancia_core::prometheus::Range;
        let chosen = Range::ALL.into_iter().find(|candidate| candidate.label().replace(' ', "") == range);
        _app.usage_range = chosen.unwrap_or_default();
    }
    #[cfg(feature = "screenshot")]
    if let Ok(what) = std::env::var("PLANCIA_OPEN") {
        use crate::app::Dialog;
        match what.split_once(':') {
            Some(("menu", index)) => _app.menu = index.parse().ok(),
            Some(("rail-menu", context)) => _app.rail_menu = Some(context.to_string()),
            Some((kind @ ("rename" | "cluster-settings"), context)) => {
                _app.shell.cluster_dialog = Some(crate::clusters::ClusterDialog::Edit {
                    context: context.to_string(),
                    name: String::new(),
                    short: String::new(),
                    favourite: false,
                    full: kind == "cluster-settings",
                    prometheus: String::new(),
                    login: Default::default(),
                    argo: Default::default(),
                    protected: _app.protection_of(context).is_protected(),
                    read_only: _app.protection_of(context).read_only,
                });
            }
            // The menu of a cluster where the pointer would have asked for
            // it: `cluster-menu:<context>@<x>,<y>`, `fleet-menu:<context>@<x>,<y>`.
            Some((kind @ ("cluster-menu" | "fleet-menu"), rest)) => {
                let (context, at) = rest.split_once('@').unwrap_or((rest, "420,300"));
                let (x, y) = at.split_once(',').unwrap_or(("420", "300"));
                // On a card of the Fleet page: the cluster is opened, and
                // its card says it is connecting.
                if kind == "fleet-menu" {
                    let _ = _app.update(crate::app::Message::Open(context.to_string()));
                    let _ = _app.update(crate::app::Message::Fleet(crate::fleet::Event::Show));
                }
                _app.rail_menu = Some(context.to_string());
                _app.shell.cluster_menu_at =
                    Some(iced::Point::new(x.parse().unwrap_or(420.0), y.parse().unwrap_or(300.0)));
            }
            // The question of "Remove from kubeconfig", with a plan made
            // up for the picture: no file is read or changed.
            Some(("remove-entry", context)) => {
                use plancia_core::kubeconfig_remove::{Entry, Fate, Plan};
                let plan = Plan {
                    path: plancia_core::kubeconfig::default_paths().into_iter().next().unwrap_or_default(),
                    context: context.to_string(),
                    cluster: Some(Entry { name: context.to_string(), fate: Fate::Removed }),
                    user: Some(Entry { name: "admin".into(), fate: Fate::UsedBy(vec!["staging".into()]) }),
                    current: true,
                    rewritten: std::env::var_os("PLANCIA_REWRITTEN").is_some(),
                };
                _app.shell.cluster_dialog = Some(crate::clusters::ClusterDialog::RemoveEntry {
                    context: context.to_string(),
                    plan,
                    typed: String::new(),
                });
            }
            _ if what == "settings" => _app.dialog = Some(Dialog::Settings),
            _ if what == "about" => _app.dialog = Some(Dialog::About),
            _ => {}
        }
    }
}

/// Called when the kubeconfig has loaded and no cluster is being opened.
pub fn catalog_loaded() -> Task<Message> {
    #[cfg(feature = "screenshot")]
    {
        // `PLANCIA_IMPORT=<file>` stands in for picking that file in the
        // import dialog, once; the catalog then loads again.
        static IMPORTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if let Some(path) = std::env::var_os("PLANCIA_IMPORT")
            && !IMPORTED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            return Task::done(Message::ImportPicked(Some(path.into())));
        }
        // With a list to show, the picture waits for the list.
        if std::env::var_os("PLANCIA_SCREENSHOT").is_some() && std::env::var_os("PLANCIA_SHOW").is_none() {
            return enabled::capture_soon();
        }
    }
    Task::none()
}

/// Called when a tab knows what its cluster serves.
pub fn api_loaded(_tab: TabId) -> Task<Message> {
    #[cfg(feature = "screenshot")]
    if std::env::var_os("PLANCIA_SHOW").is_some() {
        return Task::done(Message::Dev(Msg::Show(_tab)));
    }
    Task::none()
}

/// Called when the list on screen has finished loading.
pub fn list_live(_tab: TabId) -> Task<Message> {
    #[cfg(feature = "screenshot")]
    return enabled::list_live(_tab);
    #[cfg(not(feature = "screenshot"))]
    Task::none()
}

pub fn subscription() -> iced::Subscription<Message> {
    #[cfg(feature = "screenshot")]
    return enabled::subscription();
    #[cfg(not(feature = "screenshot"))]
    iced::Subscription::none()
}

/// Called when the window opens for the first time.
pub fn window_opened() -> Task<Message> {
    #[cfg(feature = "screenshot")]
    return enabled::window_opened();
    #[cfg(not(feature = "screenshot"))]
    Task::none()
}

/// The size to open the window at, from `PLANCIA_WINDOW=widthxheight`,
/// for scripted checks of narrow and wide windows.
pub fn window_size() -> Option<iced::Size> {
    #[cfg(feature = "screenshot")]
    {
        let value = std::env::var("PLANCIA_WINDOW").ok()?;
        let (width, height) = value.split_once('x')?;
        Some(iced::Size::new(width.parse().ok()?, height.parse().ok()?))
    }
    #[cfg(not(feature = "screenshot"))]
    None
}

/// Times one call of `view` while a scroll benchmark runs.
pub fn view_timer() -> impl Drop {
    #[cfg(feature = "screenshot")]
    return enabled::ViewTimer(std::time::Instant::now());
    #[cfg(not(feature = "screenshot"))]
    NoTimer
}

/// Times one call of `update` while a scroll benchmark runs.
pub fn update_timer() -> impl Drop {
    #[cfg(feature = "screenshot")]
    return enabled::PhaseTimer::new(enabled::Phase::Update);
    #[cfg(not(feature = "screenshot"))]
    NoTimer
}

/// `window`, with the time its layout, its drawing and its handling of
/// events take measured while a scroll benchmark runs.
pub fn probe<'a>(window: iced::Element<'a, Message>) -> iced::Element<'a, Message> {
    #[cfg(feature = "screenshot")]
    return enabled::probe(window);
    #[cfg(not(feature = "screenshot"))]
    window
}

#[cfg(not(feature = "screenshot"))]
struct NoTimer;

#[cfg(not(feature = "screenshot"))]
impl Drop for NoTimer {
    fn drop(&mut self) {}
}

#[cfg(feature = "screenshot")]
mod enabled {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::{Duration, Instant};

    use iced::widget::operation;
    use iced::widget::scrollable::AbsoluteOffset;
    use iced::{Subscription, Task};

    use crate::app::{App, Message, TabId, table_id};
    use plancia_ui::drawer::Event;
    use plancia_ui::picker;
    use plancia_ui::space::SIDE_PANEL_WIDTH;

    use crate::browser::{Action, DetailTab};
    use crate::section::Section;

    #[derive(Debug, Clone)]
    pub enum Msg {
        /// Open the list `PLANCIA_SHOW` names.
        Show(TabId),
        /// The scripted steps are done: benchmark, or take the picture.
        Ready(TabId),
        Frame(TabId, Instant),
        Capture,
        Captured(iced::window::Screenshot),
    }

    struct Bench {
        frames: Vec<Instant>,
        /// What the app did between each frame and the one before.
        phases: Vec<[u64; PHASES]>,
        /// The time of day each frame came at, in milliseconds of the minute.
        clock: Vec<u64>,
        wanted: usize,
        step: f32,
        last_offset: f32,
    }

    static BENCH: Mutex<Option<Bench>> = Mutex::new(None);
    static BENCHING: AtomicBool = AtomicBool::new(false);
    static VIEWS: AtomicU64 = AtomicU64::new(0);
    static VIEW_NANOS: AtomicU64 = AtomicU64::new(0);
    static VIEW_MAX_NANOS: AtomicU64 = AtomicU64::new(0);

    /// The parts of a frame that are the app's own work. What is left of
    /// a frame's interval is the renderer presenting it and the wait for
    /// the display.
    #[derive(Clone, Copy)]
    pub enum Phase {
        Update,
        View,
        Layout,
        Draw,
        Events,
    }

    const PHASES: usize = 5;
    const PHASE_NAMES: [&str; PHASES] = ["update", "view", "layout", "draw", "events"];
    static PHASE_NANOS: [AtomicU64; PHASES] = [const { AtomicU64::new(0) }; PHASES];

    pub struct PhaseTimer(Phase, Instant);

    impl PhaseTimer {
        pub fn new(phase: Phase) -> Self {
            Self(phase, Instant::now())
        }
    }

    impl Drop for PhaseTimer {
        fn drop(&mut self) {
            if BENCHING.load(Ordering::Relaxed) {
                PHASE_NANOS[self.0 as usize].fetch_add(self.1.elapsed().as_nanos() as u64, Ordering::Relaxed);
            }
        }
    }

    pub fn probe<'a>(window: iced::Element<'a, Message>) -> iced::Element<'a, Message> {
        iced::Element::new(Probe(window))
    }

    struct Probe<'a>(iced::Element<'a, Message>);

    impl iced::advanced::Widget<Message, iced::Theme, iced::Renderer> for Probe<'_> {
        fn tag(&self) -> iced::advanced::widget::tree::Tag {
            self.0.as_widget().tag()
        }

        fn state(&self) -> iced::advanced::widget::tree::State {
            self.0.as_widget().state()
        }

        fn children(&self) -> Vec<iced::advanced::widget::Tree> {
            self.0.as_widget().children()
        }

        fn diff(&self, tree: &mut iced::advanced::widget::Tree) {
            let _timer = PhaseTimer::new(Phase::Layout);
            self.0.as_widget().diff(tree);
        }

        fn size(&self) -> iced::Size<iced::Length> {
            self.0.as_widget().size()
        }

        fn layout(
            &mut self,
            tree: &mut iced::advanced::widget::Tree,
            renderer: &iced::Renderer,
            limits: &iced::advanced::layout::Limits,
        ) -> iced::advanced::layout::Node {
            let _timer = PhaseTimer::new(Phase::Layout);
            self.0.as_widget_mut().layout(tree, renderer, limits)
        }

        fn draw(
            &self,
            tree: &iced::advanced::widget::Tree,
            renderer: &mut iced::Renderer,
            theme: &iced::Theme,
            style: &iced::advanced::renderer::Style,
            layout: iced::advanced::Layout<'_>,
            cursor: iced::mouse::Cursor,
            viewport: &iced::Rectangle,
        ) {
            let _timer = PhaseTimer::new(Phase::Draw);
            self.0.as_widget().draw(tree, renderer, theme, style, layout, cursor, viewport);
        }

        fn operate(
            &mut self,
            tree: &mut iced::advanced::widget::Tree,
            layout: iced::advanced::Layout<'_>,
            renderer: &iced::Renderer,
            operation: &mut dyn iced::advanced::widget::Operation,
        ) {
            let _timer = PhaseTimer::new(Phase::Events);
            self.0.as_widget_mut().operate(tree, layout, renderer, operation);
        }

        fn update(
            &mut self,
            tree: &mut iced::advanced::widget::Tree,
            event: &iced::Event,
            layout: iced::advanced::Layout<'_>,
            cursor: iced::mouse::Cursor,
            renderer: &iced::Renderer,
            clipboard: &mut dyn iced::advanced::Clipboard,
            shell: &mut iced::advanced::Shell<'_, Message>,
            viewport: &iced::Rectangle,
        ) {
            let _timer = PhaseTimer::new(Phase::Events);
            self.0.as_widget_mut().update(tree, event, layout, cursor, renderer, clipboard, shell, viewport);
        }

        fn mouse_interaction(
            &self,
            tree: &iced::advanced::widget::Tree,
            layout: iced::advanced::Layout<'_>,
            cursor: iced::mouse::Cursor,
            viewport: &iced::Rectangle,
            renderer: &iced::Renderer,
        ) -> iced::mouse::Interaction {
            self.0.as_widget().mouse_interaction(tree, layout, cursor, viewport, renderer)
        }

        fn overlay<'b>(
            &'b mut self,
            tree: &'b mut iced::advanced::widget::Tree,
            layout: iced::advanced::Layout<'b>,
            renderer: &iced::Renderer,
            viewport: &iced::Rectangle,
            translation: iced::Vector,
        ) -> Option<iced::advanced::overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
            self.0.as_widget_mut().overlay(tree, layout, renderer, viewport, translation)
        }
    }

    pub struct ViewTimer(pub Instant);

    impl Drop for ViewTimer {
        fn drop(&mut self) {
            if BENCHING.load(Ordering::Relaxed) {
                let nanos = self.0.elapsed().as_nanos() as u64;
                PHASE_NANOS[Phase::View as usize].fetch_add(nanos, Ordering::Relaxed);
                VIEWS.fetch_add(1, Ordering::Relaxed);
                VIEW_NANOS.fetch_add(nanos, Ordering::Relaxed);
                VIEW_MAX_NANOS.fetch_max(nanos, Ordering::Relaxed);
            }
        }
    }

    fn env(name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }

    /// The column `PLANCIA_SORT=<column>[:desc]` asks to sort by, and how
    /// many presses on its header that takes.
    fn sort_wanted() -> Option<(usize, usize)> {
        let wanted = env("PLANCIA_SORT")?;
        let (column, direction) = wanted.split_once(':').unwrap_or((&wanted, ""));
        Some((column.parse().ok()?, if direction == "desc" { 2 } else { 1 }))
    }

    /// How long to wait before the picture: `PLANCIA_WAIT`, or `default`.
    fn wait(default: u64) -> Duration {
        Duration::from_millis(env("PLANCIA_WAIT").and_then(|v| v.parse().ok()).unwrap_or(default))
    }

    fn later(after: Duration, msg: Msg) -> Task<Message> {
        Task::perform(tokio::time::sleep(after), move |()| Message::Dev(msg.clone()))
    }

    /// The window opened for the first time: the scripted close and the
    /// return from the tray.
    pub fn window_opened() -> Task<Message> {
        let after = |name: &str, message: Message| match env(name).and_then(|v| v.parse().ok()) {
            Some(millis) => Task::perform(tokio::time::sleep(Duration::from_millis(millis)), move |()| message.clone()),
            None => Task::none(),
        };
        Task::batch([
            after("PLANCIA_CLOSE_AFTER", Message::CloseRequested),
            after("PLANCIA_SHOW_AFTER", Message::Tray(crate::tray::Event::Show)),
        ])
    }

    /// Let the settled state reach the screen before capturing it.
    pub fn capture_soon() -> Task<Message> {
        if std::env::var_os("PLANCIA_SCREENSHOT").is_some() {
            return later(Duration::from_millis(600), Msg::Capture);
        }
        Task::none()
    }

    pub fn list_live(tab: TabId) -> Task<Message> {
        if std::env::var_os("PLANCIA_SHOW").is_none() || BENCHING.load(Ordering::Relaxed) {
            return Task::none();
        }
        // Once: a list that was live when it opened says so twice, and a
        // second press on the selected row would close its panel.
        static DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if DONE.swap(true, Ordering::Relaxed) {
            return Task::none();
        }
        let mut steps = Vec::new();
        if let Some(filter) = env("PLANCIA_FILTER") {
            steps.push(Message::SetFilter(tab, filter));
        }
        if let Some((column, presses)) = sort_wanted() {
            steps.extend((0..presses).map(|_| Message::SortBy(tab, column)));
        }
        // Each line is opened a moment after the one before, so that
        // what it shows has arrived.
        let expand: Vec<usize> =
            env("PLANCIA_EXPAND").iter().flat_map(|v| v.split(',')).filter_map(|v| v.parse().ok()).collect();
        let pause = || {
            Task::perform(tokio::time::sleep(Duration::from_millis(700)), move |()| Message::Browse(tab, Action::Woke))
        };
        let expand = expand
            .into_iter()
            .map(|line| pause().chain(Task::done(Message::Browse(tab, Action::Toggle(line)))).chain(pause()))
            .fold(Task::none(), Task::chain);
        let mut after = Vec::new();
        std::mem::swap(&mut steps, &mut after);
        let before = after;
        if let Some(row) = env("PLANCIA_SELECT").and_then(|v| v.parse().ok()) {
            steps.push(Message::SelectRow(tab, row));
        }
        if env("PLANCIA_SELECT_ALL").is_some() {
            let all = iced::keyboard::Key::Character("a".into());
            steps.push(Message::Shell(crate::shell::Msg::Key(all, iced::keyboard::Modifiers::CTRL, false)));
        }
        match env("PLANCIA_DETAIL").as_deref() {
            Some("yaml") => steps.push(Message::ShowDetailTab(tab, DetailTab::Yaml)),
            // Logs and shells open in the dock.
            Some("logs") => steps.push(Message::Browse(tab, Action::OpenLogs)),
            Some("shell") => steps.push(Message::Browse(tab, Action::OpenShell)),
            Some("files") => steps.push(Message::Browse(tab, Action::OpenFiles)),
            // The question before a shell on a node; `PLANCIA_TYPE_NAME`
            // and `PLANCIA_CONFIRM` answer it.
            Some("node-shell") => {
                steps.push(Message::Browse(tab, Action::OpenNodeShell));
                if let Some(name) = env("PLANCIA_TYPE_NAME") {
                    steps.push(Message::TypeName(tab, name));
                }
                if env("PLANCIA_CONFIRM").is_some() {
                    steps.push(Message::Browse(tab, Action::Ask(crate::browser::AskEvent::Confirm)));
                }
            }
            Some("edit") => {
                steps.push(Message::ShowDetailTab(tab, DetailTab::Yaml));
                steps.push(Message::Browse(tab, Action::Edit(crate::browser::EditEvent::Begin)));
            }
            _ => {}
        }
        // `PLANCIA_PIN=1` pins the row `PLANCIA_SELECT` selected, as its
        // menu does. `PLANCIA_VIEW=<step,step>` does these to the saved
        // views, in order.
        if env("PLANCIA_PIN").is_some() {
            steps.push(Message::Browse(tab, Action::Run(crate::browser::Command::Pin(true))));
        }
        for step in env("PLANCIA_VIEW").iter().flat_map(|steps| steps.split(',')) {
            use crate::browser::{ViewChoice, ViewRef};
            use crate::views::Event as View;
            let (what, value) = step.split_once(':').unwrap_or((step, ""));
            let view = |event| Message::Views(tab, event);
            match what {
                "menu" => steps.push(view(View::Menu(true))),
                "ask" => steps.push(view(View::Choose(ViewChoice::SaveAs))),
                "name" => steps.push(view(View::Name(value.to_string()))),
                "save" => {
                    steps.push(view(View::Choose(ViewChoice::SaveAs)));
                    steps.push(view(View::Name(value.to_string())));
                    steps.push(view(View::Confirm));
                }
                "global" => steps.push(view(View::Choose(ViewChoice::Global(true)))),
                "rename" => steps.push(view(View::Choose(ViewChoice::Rename))),
                "delete" => steps.push(view(View::Choose(ViewChoice::Delete))),
                // `apply:<kind>/<name>`, the kind as kubectl names it.
                "apply" | "apply-global" => {
                    let (kind, name) = value.split_once('/').unwrap_or(("", value));
                    let global = what == "apply-global";
                    let of = ViewRef { global, kind: kind.to_string(), name: name.to_string() };
                    steps.push(view(View::Apply(of)));
                }
                _ => {}
            }
        }
        // The log is the first tab of the dock, which was empty. It is
        // written to a file once its lines have had time to arrive.
        let mut export = None;
        for step in env("PLANCIA_LOG").iter().flat_map(|steps| steps.split(',')) {
            use crate::browser::logs::{Event as Log, HighlightEdit, Panel};
            let (what, value) = step.split_once(':').unwrap_or((step, ""));
            let dock = |event| Message::Dock(tab, crate::dock::Event::Logs(1, event));
            match what {
                "json" => steps.push(dock(Log::Json(true))),
                "range" => steps.push(dock(Log::Panel(Panel::Range))),
                "fields" => steps.push(dock(Log::Panel(Panel::Fields))),
                "highlights" => steps.push(dock(Log::Panel(Panel::Highlights))),
                "searches" => steps.push(dock(Log::Panel(Panel::Searches))),
                "max" => steps.push(Message::Dock(tab, crate::dock::Event::Mode(plancia_ui::dock::Mode::Maximised))),
                "search" => steps.push(dock(Log::Search(value.to_string()))),
                "last" => {
                    let seconds = value.parse().unwrap_or(900);
                    steps.push(dock(Log::Range(plancia_core::LogRange::Last(seconds))));
                }
                // A time has colons of its own: `from:10.05` is 10:05.
                "from" => steps.push(dock(Log::RangeFrom(value.replace('.', ":")))),
                "to" => steps.push(dock(Log::RangeTo(value.replace('.', ":")))),
                "between" => steps.push(dock(Log::RangeApply)),
                "open" => steps.push(dock(Log::FieldOpen(value.to_string()))),
                "filter" => {
                    let (field, value) = value.split_once('=').unwrap_or((value, ""));
                    let filter = plancia_core::FieldFilter { field: field.to_string(), value: value.to_string() };
                    steps.push(dock(Log::Filter(filter)));
                }
                "highlight" => {
                    // The rules of this run come after none: the
                    // settings folder is a scratch one.
                    let added = |m: &Message| {
                        let Message::Dock(_, crate::dock::Event::Logs(_, Log::Highlight(edit))) = m else {
                            return false;
                        };
                        *edit == HighlightEdit::Add
                    };
                    let at = steps.iter().filter(|m| added(m)).count();
                    steps.push(dock(Log::Highlight(HighlightEdit::Add)));
                    steps.push(dock(Log::Highlight(HighlightEdit::Pattern(at, value.to_string()))));
                }
                "export" => export = Some(std::path::PathBuf::from(value)),
                _ => {}
            }
        }
        if let Some(index) = env("PLANCIA_AUTOMATE").and_then(|v| v.parse().ok()) {
            steps.push(Message::Browse(tab, Action::Run(crate::browser::Command::Automate(index))));
            if env("PLANCIA_CONFIRM").is_some() {
                steps.push(Message::Automations(tab, crate::automations::Event::Confirm));
            }
        }
        // `PLANCIA_DO` asks for an operation on what is selected, as its
        // menu row does; `PLANCIA_TYPE_NAME` types into the name field
        // of a protected cluster's question, and `PLANCIA_CONFIRM`
        // answers it as its button does.
        let operation = match env("PLANCIA_DO").as_deref() {
            Some("delete") => Some(plancia_core::Operation::Delete),
            Some("restart") => Some(plancia_core::Operation::Restart),
            Some("cordon") => Some(plancia_core::Operation::Cordon(true)),
            Some("drain") => Some(plancia_core::Operation::Drain),
            _ => None,
        };
        if let Some(operation) = operation {
            steps.push(Message::Browse(tab, Action::Run(crate::browser::Command::Do(operation))));
            if let Some(name) = env("PLANCIA_TYPE_NAME") {
                steps.push(Message::TypeName(tab, name));
            }
            if env("PLANCIA_CONFIRM").is_some() {
                steps.push(Message::Browse(tab, Action::Ask(crate::browser::AskEvent::Confirm)));
            }
        }
        // `PLANCIA_SECRET` on the Secret `PLANCIA_SELECT` selected.
        for step in env("PLANCIA_SECRET").iter().flat_map(|v| v.split(',')) {
            use crate::browser::secret::Event;
            let secret = |event| Message::Browse(tab, Action::Secret(event));
            match step.split_once(':') {
                Some(("show", at)) => steps.extend(at.parse().ok().map(|at| secret(Event::Show(at, true)))),
                _ if step == "edit" => steps.push(secret(Event::Begin)),
                _ => {}
            }
        }
        // `PLANCIA_CREATE` opens the Create resource dialog.
        if let Some(create) = env("PLANCIA_CREATE") {
            use crate::create::Event;
            steps.push(Message::OpenCreate);
            for step in create.split(',') {
                match step.split_once(':') {
                    Some(("file", path)) => steps.push(Message::FileDropped(path.into())),
                    Some(("template", at)) => {
                        steps.extend(at.parse().ok().map(|at| Message::Create(tab, Event::Choose(at))));
                    }
                    _ => {}
                }
            }
        }
        for line in env("PLANCIA_FOLD").iter().flat_map(|v| v.split(',')).filter_map(|v| v.parse().ok()) {
            steps.push(Message::Browse(tab, Action::Fold(line)));
        }
        if let Some(width) = env("PLANCIA_DRAWER").and_then(|v| v.parse::<f32>().ok()) {
            // A drag of the drawer's edge from its default width to this one.
            let events =
                [Event::Grab, Event::Drag(2000.0), Event::Drag(2000.0 + SIDE_PANEL_WIDTH - width), Event::Drop];
            steps.extend(events.map(|event| Message::Browse(tab, Action::Drawer(event))));
        }
        if let Some(by) = env("PLANCIA_SIDEWAYS").and_then(|v| v.parse::<f32>().ok()) {
            // A sideways turn of the wheel, as far as the table goes.
            let wheel = plancia_ui::table::Sideways::Wheel { x: -by, y: 0.0, max: by };
            steps.push(Message::Browse(tab, Action::Sideways(wheel)));
            steps.push(Message::Browse(tab, Action::TableHover(true)));
        }
        // `PLANCIA_REORDER=<column>:<gap>[:drop]`: the header of that
        // shown column dragged over that gap, and dropped there if asked.
        if let Some(drag) = env("PLANCIA_REORDER") {
            use plancia_ui::table::Reorder;
            let mut parts = drag.split(':');
            let mut number = || parts.next().and_then(|part| part.parse::<usize>().ok());
            if let (Some(column), Some(gap)) = (number(), number()) {
                steps.push(Message::Browse(tab, Action::Reorder(Reorder::Over { column, gap })));
                if parts.next() == Some("drop") {
                    steps.push(Message::Browse(tab, Action::Reorder(Reorder::Drop)));
                }
            }
        }
        if let Some(search) = env("PLANCIA_PICKER") {
            let pick = |event| Message::Browse(tab, Action::Namespaces(event));
            steps.push(pick(picker::Event::Open));
            if search != "open" {
                steps.push(pick(picker::Event::Search(search)));
            }
        }
        // `PLANCIA_TYPE` types at the end of the YAML being edited, once
        // it has arrived; "\n" in it is Enter.
        let typing = match env("PLANCIA_TYPE") {
            Some(text) => {
                use iced::widget::text_editor::{Action as Text, Edit, Motion};
                use plancia_ui::editor::{Event as Typed, Key};
                let typed = |event| Message::Browse(tab, Action::Edit(crate::browser::EditEvent::Editor(event)));
                let text = text.replace("\\n", "\n");
                let keys = text.chars().map(move |c| match c {
                    '\n' => typed(Typed::Key(Key::Enter)),
                    c => typed(Typed::Action(Text::Edit(Edit::Insert(c)))),
                });
                let keys: Vec<Message> =
                    std::iter::once(typed(Typed::Action(Text::Move(Motion::DocumentEnd)))).chain(keys).collect();
                Task::perform(tokio::time::sleep(Duration::from_millis(2000)), move |()| {
                    Message::Browse(tab, Action::Woke)
                })
                .chain(keys.into_iter().map(Task::done).fold(Task::none(), Task::chain))
            }
            None => Task::none(),
        };
        // `PLANCIA_FILES` walks the files tab `PLANCIA_DETAIL=files`
        // opened, the first of the dock: a path to go to, then, once
        // its listing has had time to arrive, what to do there.
        let filing = match env("PLANCIA_FILES") {
            Some(walk) => {
                use crate::files::Event as File;
                let files = |event| Message::Files(tab, 1, event);
                let mut parts = walk.split(',');
                let path = parts.next().unwrap_or("/").to_string();
                let first = vec![files(File::Typed(path.clone())), files(File::Go)];
                let then: Vec<Message> = parts
                    .filter_map(|step| {
                        let (what, value) = step.split_once(':').unwrap_or((step, ""));
                        Some(files(match what {
                            "view" => File::View(value.to_string()),
                            "max" => {
                                return Some(Message::Dock(
                                    tab,
                                    crate::dock::Event::Mode(plancia_ui::dock::Mode::Maximised),
                                ));
                            }
                            // `download:<name>=<local file>`, or with a
                            // slash after the name `<local folder>`.
                            "download" => {
                                let (name, to) = value.split_once('=')?;
                                let directory = name.ends_with('/');
                                let path = plancia_core::files::join(&path, name.trim_end_matches('/'));
                                File::SavePicked { path, directory, size: None, to: Some(to.into()) }
                            }
                            "upload" => File::UploadPicked(value.split('+').map(std::path::PathBuf::from).collect()),
                            _ => return None,
                        }))
                    })
                    .collect();
                first
                    .into_iter()
                    .map(Task::done)
                    .fold(Task::none(), Task::chain)
                    .chain(Task::perform(tokio::time::sleep(Duration::from_millis(2500)), move |()| {
                        Message::Browse(tab, Action::Woke)
                    }))
                    .chain(then.into_iter().map(Task::done).fold(Task::none(), Task::chain))
            }
            None => Task::none(),
        };
        // `PLANCIA_FIND` opens the find bar of the YAML being edited on
        // this search and goes to its second match.
        let finding = match env("PLANCIA_FIND") {
            Some(query) => {
                use plancia_ui::editor::{Event as Typed, FindEvent};
                let find =
                    |event| Message::Browse(tab, Action::Edit(crate::browser::EditEvent::Editor(Typed::Find(event))));
                let found = vec![
                    find(FindEvent::Open(true)),
                    find(FindEvent::Query(query)),
                    find(FindEvent::Next),
                    find(FindEvent::Next),
                ];
                Task::perform(tokio::time::sleep(Duration::from_millis(2000)), move |()| {
                    Message::Browse(tab, Action::Woke)
                })
                .chain(found.into_iter().map(Task::done).fold(Task::none(), Task::chain))
            }
            None => Task::none(),
        };
        before
            .into_iter()
            .map(Task::done)
            .fold(Task::none(), Task::chain)
            .chain(expand)
            .chain(match env("PLANCIA_SCROLL").and_then(|v| v.parse::<f32>().ok()) {
                // A moment for the table to say where it now is.
                Some(y) => operation::scroll_to(table_id(), AbsoluteOffset { x: None, y: Some(y) }).chain(pause()),
                None => Task::none(),
            })
            .chain(steps.into_iter().map(Task::done).fold(Task::none(), Task::chain))
            .chain(typing)
            .chain(finding)
            .chain(filing)
            .chain(match env("PLANCIA_CREATE").filter(|create| create.split(',').any(|step| step == "validate")) {
                Some(_) => Task::perform(tokio::time::sleep(Duration::from_millis(2000)), move |()| {
                    Message::Create(tab, crate::create::Event::Validate)
                }),
                None => Task::none(),
            })
            .chain(match export {
                Some(path) => Task::perform(tokio::time::sleep(Duration::from_millis(3000)), move |()| {
                    Message::LogExportPicked(tab, 1, Some(path.clone()))
                }),
                None => Task::none(),
            })
            .chain(later(wait(800), Msg::Ready(tab)))
    }

    pub fn subscription() -> Subscription<Message> {
        if !BENCHING.load(Ordering::Relaxed) {
            return Subscription::none();
        }
        let tab = BENCH_TAB.load(Ordering::Relaxed);
        iced::window::frames().with(tab).map(|(tab, at)| Message::Dev(Msg::Frame(TabId::from_raw(tab), at)))
    }

    static BENCH_TAB: AtomicU64 = AtomicU64::new(0);

    pub fn update(app: &mut App, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Show(tab) => {
                let shown = env("PLANCIA_SHOW").unwrap_or_default();
                // `PLANCIA_SHOW=fleet`: the fleet page, with the contexts
                // of `PLANCIA_FLEET` opened beside the first one.
                if shown == "fleet" {
                    static SHOWN: AtomicBool = AtomicBool::new(false);
                    if SHOWN.swap(true, Ordering::Relaxed) {
                        return Task::none();
                    }
                    let others: Vec<String> =
                        env("PLANCIA_FLEET").iter().flat_map(|v| v.split(',')).map(str::to_string).collect();
                    let open = others.into_iter().map(|context| Task::done(Message::Open(context)));
                    let show = Task::done(Message::Fleet(crate::fleet::Event::Show));
                    return Task::batch(open).chain(show).chain(later(wait(4000), Msg::Capture));
                }
                let (section, kind) = shown.split_once('/').unwrap_or((&shown, ""));
                let plain = |label: &str| label.to_lowercase().replace(' ', "");
                let Some(section) = Section::ALL.into_iter().find(|s| plain(s.label()) == plain(section)) else {
                    eprintln!("devtools: no section called {section}");
                    return iced::exit();
                };
                let kind = app.tab(tab).and_then(|t| t.browser.catalog()).and_then(|c| c.lookup(kind)).cloned();
                // The namespaces are chosen first, so the list opens in them.
                let pick = |event| Task::done(Message::Browse(tab, Action::Namespaces(event)));
                let chosen: Vec<String> =
                    env("PLANCIA_NAMESPACES").iter().flat_map(|v| v.split(',')).map(str::to_string).collect();
                let choose =
                    chosen.into_iter().map(|name| pick(picker::Event::Toggle(name))).fold(Task::none(), Task::chain);
                let open = choose.chain(Task::done(Message::SelectSection(tab, section)));
                match kind {
                    Some(kind) => open.chain(Task::done(Message::OpenKind(tab, section, kind))),
                    // A section without a list of a kind (Helm) has no
                    // moment at which a list is live: give it a while.
                    // `PLANCIA_HELM=<row>[:<tab>]` then opens a release.
                    None if !section.browses() => {
                        // `PLANCIA_SORT` presses the header of a column
                        // of the view, as soon as the view is there.
                        let sorted: Vec<Message> = sort_wanted()
                            .into_iter()
                            .flat_map(|(column, presses)| (0..presses).map(move |_| column))
                            .filter_map(|column| match section {
                                Section::Helm => Some(Message::Helm(tab, crate::helm::Event::Sort(column))),
                                Section::ArgoCd => Some(Message::Argo(tab, crate::argo::Event::Sort(column))),
                                Section::TrafficPaths => {
                                    Some(Message::Traffic(tab, crate::traffic::Event::Sort(column)))
                                }
                                _ => None,
                            })
                            .collect();
                        let sort = |opened: Task<Message>| {
                            sorted.iter().cloned().fold(opened, |steps, message| steps.chain(Task::done(message)))
                        };
                        let open_section = |tab, section| sort(Task::done(Message::SelectSection(tab, section)));
                        let mut steps = sort(open).chain(later(wait(1500), Msg::Ready(tab)));
                        if let Some(choice) = env("PLANCIA_HELM") {
                            let (row, shown) = choice.split_once(':').unwrap_or((&choice, ""));
                            let select = crate::helm::Event::Select(row.parse().unwrap_or(0));
                            let show = match shown {
                                "values" => Some(crate::helm::Tab::Values),
                                "manifest" => Some(crate::helm::Tab::Manifest),
                                "history" => Some(crate::helm::Tab::History),
                                "resources" => Some(crate::helm::Tab::Resources),
                                _ => None,
                            };
                            let pause = Task::perform(tokio::time::sleep(Duration::from_millis(1200)), move |()| {
                                Message::Helm(tab, select.clone())
                            });
                            let (opened, ready) =
                                (open_section(tab, section), later(Duration::from_millis(1500), Msg::Ready(tab)));
                            steps = opened.chain(pause).chain(ready);
                            if let Some(show) = show {
                                steps = steps.chain(Task::done(Message::Helm(tab, crate::helm::Event::Show(show))));
                            }
                            // `PLANCIA_HELM=install` opens the page that
                            // installs a chart, `<row>:upgrade` the one
                            // that upgrades that release. `PLANCIA_HELM_PLAN`
                            // then fills it in, a step every 600 ms:
                            // `chart=..,version=..,name=..,namespace=..,
                            // search=..,pick=<n>,values=<yaml>,nohooks,create,wait,
                            // step=values|preview,theirs,preview,
                            // shown=manifest|hooks,run`.
                            let page = match (row, shown) {
                                ("install", _) => Some(crate::helm::Event::Install),
                                (_, "upgrade") => Some(crate::helm::Event::Upgrade),
                                // `<row>:uninstall` uninstalls that
                                // release, and the picture shows the
                                // command being followed.
                                (_, "uninstall") => Some(crate::helm::Event::Uninstall),
                                _ => None,
                            };
                            if let Some(page) = page {
                                use crate::helm::install::{Event as Plan, Shown, Step};
                                // The picture is taken after the last
                                // step, and no sooner than `PLANCIA_WAIT`.
                                let settle = |ms| {
                                    Task::perform(
                                        async move { tokio::time::sleep(Duration::from_millis(ms)).await },
                                        |()| Message::Tick,
                                    )
                                };
                                steps = match row {
                                    "install" => open_section(tab, section).chain(settle(1500)),
                                    _ => {
                                        let select =
                                            Message::Helm(tab, crate::helm::Event::Select(row.parse().unwrap_or(0)));
                                        open_section(tab, section)
                                            .chain(settle(1500))
                                            .chain(Task::done(select))
                                            .chain(settle(600))
                                    }
                                };
                                let script = env("PLANCIA_HELM_PLAN").unwrap_or_default();
                                let events = script.split(',').filter_map(|step| {
                                    let (key, value) = step.split_once('=').unwrap_or((step, ""));
                                    let value = value.to_string();
                                    Some(match key {
                                        "chart" => Plan::Chart(value),
                                        "version" => Plan::Version(value),
                                        "name" => Plan::Name(value),
                                        "namespace" => Plan::Namespace(value),
                                        "search" => Plan::Search(value),
                                        "pick" => Plan::Pick(value.parse().unwrap_or(0)),
                                        "values" => Plan::Values(plancia_ui::editor::Event::Action(
                                            iced::widget::text_editor::Action::Edit(
                                                iced::widget::text_editor::Edit::Paste(std::sync::Arc::new(
                                                    value.replace("\\n", "\n"),
                                                )),
                                            ),
                                        )),
                                        "nohooks" => Plan::RunHooks(false),
                                        "create" => Plan::CreateNamespace(true),
                                        "wait" => Plan::Wait(true),
                                        "step" if value == "values" => Plan::Step(Step::Values),
                                        "step" if value == "preview" => Plan::Step(Step::Preview),
                                        "theirs" => Plan::Theirs(true),
                                        "preview" => Plan::Preview,
                                        "shown" if value == "manifest" => Plan::Shown(Shown::Manifest),
                                        "shown" if value == "hooks" => Plan::Shown(Shown::Hooks),
                                        "run" => Plan::Run,
                                        _ => return None,
                                    })
                                });
                                let confirm = matches!(page, crate::helm::Event::Uninstall);
                                steps = steps.chain(Task::done(Message::Helm(tab, page)));
                                if confirm {
                                    steps = steps
                                        .chain(settle(300))
                                        .chain(Task::done(Message::Helm(tab, crate::helm::Event::Confirm)));
                                }
                                for event in events {
                                    let message = Message::Helm(tab, crate::helm::Event::Plan(event));
                                    // The sleep starts when its turn comes,
                                    // not when the chain is made.
                                    steps = steps.chain(Task::perform(
                                        async { tokio::time::sleep(Duration::from_millis(600)).await },
                                        move |()| message.clone(),
                                    ));
                                }
                                // `PLANCIA_HELM_AFTER=hide` then goes back to
                                // the releases while the command runs,
                                // `quit` asks to quit.
                                let after = match env("PLANCIA_HELM_AFTER").as_deref() {
                                    Some("hide") => Some(Message::Helm(tab, crate::helm::Event::ShowRun(false))),
                                    Some("quit") => Some(Message::Quit),
                                    _ => None,
                                };
                                if let Some(after) = after {
                                    steps = steps.chain(settle(2500)).chain(Task::done(after));
                                }
                                steps = steps.chain(later(wait(1500), Msg::Ready(tab)));
                            }
                        }
                        // `PLANCIA_TRAFFIC=<step>,<step>` drives the Traffic
                        // paths view once the paths are read: a number
                        // opens or closes that line, `problems` shows only
                        // what has one, `filter:<text>` filters.
                        if let Some(script) = env("PLANCIA_TRAFFIC") {
                            use crate::traffic::Event;
                            let events = script.split(',').filter_map(|step| match step {
                                "problems" => Some(Event::OnlyProblems(true)),
                                step if step.starts_with("filter:") => Some(Event::Filter(step[7..].to_string())),
                                step => step.parse().ok().map(Event::Toggle),
                            });
                            let mut driven = open_section(tab, section);
                            let mut after = wait(3000);
                            for event in events {
                                driven = driven.chain(Task::perform(tokio::time::sleep(after), move |()| {
                                    Message::Traffic(tab, event.clone())
                                }));
                                after = Duration::from_millis(150);
                            }
                            steps = driven.chain(later(Duration::from_millis(600), Msg::Ready(tab)));
                        }
                        // `PLANCIA_ARGO=<row>[:<what>]` opens an Application
                        // and asks Argo CD for something, as its buttons do.
                        if let Some(choice) = env("PLANCIA_ARGO") {
                            use crate::argo::{Event, Grouping, Tab};
                            let (row, what) = choice.split_once(':').unwrap_or((&choice, ""));
                            let mut events =
                                vec![Event::Group(Grouping::None), Event::Select(row.parse().unwrap_or(0))];
                            events.extend(match what {
                                "resources" => vec![Event::Show(Tab::Resources)],
                                "history" => vec![Event::Show(Tab::History)],
                                "diff" => vec![Event::Show(Tab::Diff)],
                                "refresh" => vec![Event::Refresh { hard: false }],
                                "hard" => vec![Event::Refresh { hard: true }],
                                "sync" => vec![Event::Sync, Event::Confirm],
                                "sync-all" => vec![Event::Close, Event::SyncAll, Event::Confirm],
                                "refresh-all" => vec![Event::Close, Event::RefreshAll, Event::Confirm],
                                _ => Vec::new(),
                            });
                            steps = open_section(tab, section)
                                .chain(Task::perform(tokio::time::sleep(Duration::from_millis(1200)), |()| {
                                    Message::Tick
                                }));
                            for event in events {
                                steps = steps.chain(Task::done(Message::Argo(tab, event)));
                            }
                            steps = steps.chain(later(wait(1500), Msg::Ready(tab)));
                        }
                        if let Some(choice) = env("PLANCIA_FORWARD") {
                            use crate::forwards::Event;
                            use plancia_core::forward::Target;
                            let mut parts = choice.split(':');
                            let place: Vec<&str> = parts.next().unwrap_or_default().splitn(3, '/').collect();
                            let port = parts.next().and_then(|port| port.parse::<u16>().ok());
                            let (Some(port), [kind, namespace, name]) = (port, place.as_slice()) else {
                                eprintln!("devtools: PLANCIA_FORWARD wants <pod|svc>/<namespace>/<name>:<port>");
                                return iced::exit();
                            };
                            let target = match *kind {
                                "svc" => Target::service(*namespace, *name),
                                _ => Target::pod(*namespace, *name),
                            };
                            // The row it gets: its own if it is saved
                            // already, else the next one.
                            let forwards = app.tab(tab).map(|t| &t.forwards);
                            let known = forwards.and_then(|f| f.find(&target, port)).map(|entry| entry.id);
                            let row = known.unwrap_or_else(|| forwards.map_or(0, |f| f.next_id()));
                            let mut events = vec![Event::Step(i32::MAX / 2)];
                            for option in parts {
                                match option {
                                    "save" => events.push(Event::Save(row)),
                                    "open" => events.push(Event::Open(row)),
                                    "edit" => events.push(Event::Edit(row)),
                                    local => events.extend([
                                        Event::Edit(row),
                                        Event::Local(local.to_string()),
                                        Event::Confirm,
                                    ]),
                                }
                            }
                            let pause = |then: Message| {
                                Task::perform(tokio::time::sleep(Duration::from_millis(1500)), move |()| then.clone())
                            };
                            steps = open_section(tab, section);
                            if known.is_none() {
                                let forward = Event::Forward(target, port, String::new());
                                steps = steps.chain(Task::done(Message::Forwards(tab, forward)));
                            }
                            for event in events {
                                steps = steps.chain(pause(Message::Forwards(tab, event)));
                            }
                            steps = steps.chain(later(wait(1500), Msg::Ready(tab)));
                        }
                        if let Some(choice) = env("PLANCIA_ACCESS") {
                            use crate::access::{Event, Kind, VERBS};
                            use plancia_core::access::Subject;
                            let mut parts = choice.split(':');
                            let who: Vec<&str> = parts.next().unwrap_or_default().splitn(3, '/').collect();
                            let mut events = match who.as_slice() {
                                ["sa", namespace, name] => vec![Event::Show(Subject::ServiceAccount {
                                    namespace: namespace.to_string(),
                                    name: name.to_string(),
                                })],
                                ["user", name] => vec![Event::Show(Subject::User(name.to_string()))],
                                ["group", name] => vec![Event::Show(Subject::Group(name.to_string()))],
                                ["me"] => vec![Event::Kind(Kind::Me)],
                                _ => {
                                    eprintln!(
                                        "devtools: PLANCIA_ACCESS wants sa/<namespace>/<name>, user/<name>, group/<name> or me"
                                    );
                                    return iced::exit();
                                }
                            };
                            for option in parts {
                                if let Some(line) = option.strip_prefix("open=") {
                                    events.push(Event::Toggle(line.parse().unwrap_or(0)));
                                } else if let Some(filter) = option.strip_prefix("filter=") {
                                    events.push(Event::Filter(filter.to_string()));
                                } else {
                                    let mut asked = option.split(',');
                                    let verb = asked.next().unwrap_or_default();
                                    let verb = VERBS.iter().find(|known| **known == verb).copied().unwrap_or(VERBS[0]);
                                    events.push(Event::Verb(verb));
                                    events.push(Event::Resource(asked.next().unwrap_or_default().to_string()));
                                    events.push(Event::CheckNamespace(asked.next().unwrap_or_default().to_string()));
                                    events.push(Event::CheckName(asked.next().unwrap_or_default().to_string()));
                                    events.push(Event::Ask);
                                }
                            }
                            // The roles are read first: the subject is
                            // shown when they are there.
                            let pause = |then: Message| {
                                Task::perform(tokio::time::sleep(Duration::from_millis(2500)), move |()| then.clone())
                            };
                            steps = open_section(tab, section);
                            let mut first = true;
                            for event in events {
                                let message = Message::Access(tab, event);
                                steps = steps.chain(if first { pause(message) } else { Task::done(message) });
                                first = false;
                            }
                            steps = steps.chain(later(wait(2500), Msg::Ready(tab)));
                        }
                        if let Some(choice) = env("PLANCIA_AUTOMATION") {
                            use crate::automations::{Event, View};
                            let events = match choice.split_once(':') {
                                Some(("run", row)) => vec![Event::Select(row.parse().unwrap_or(0)), Event::Run],
                                _ if choice == "new" => vec![Event::New],
                                _ if choice == "runs" => vec![Event::Show(View::Runs)],
                                Some(("edit", row)) => vec![
                                    Event::Select(row.parse().unwrap_or(0)),
                                    Event::Edit(plancia_ui::editor::Event::Action(
                                        iced::widget::text_editor::Action::Edit(
                                            iced::widget::text_editor::Edit::Insert('#'),
                                        ),
                                    )),
                                ],
                                _ => vec![Event::Select(choice.parse().unwrap_or(0))],
                            };
                            steps = open_section(tab, section);
                            for event in events {
                                steps = steps.chain(Task::done(Message::Automations(tab, event)));
                            }
                            if env("PLANCIA_CONFIRM").is_some() {
                                steps = steps.chain(Task::done(Message::Automations(tab, Event::Confirm)));
                            }
                            steps = steps.chain(later(wait(1500), Msg::Ready(tab)));
                        }
                        steps
                    }
                    None => open,
                }
            }
            Msg::Ready(tab) => {
                let Some(bench) = env("PLANCIA_BENCH_SCROLL") else {
                    return Task::done(Message::Dev(Msg::Capture));
                };
                let (frames, step) = bench.split_once(':').unwrap_or((&bench, "96"));
                *BENCH.lock().unwrap() = Some(Bench {
                    frames: Vec::new(),
                    phases: Vec::new(),
                    clock: Vec::new(),
                    wanted: frames.parse().unwrap_or(300),
                    step: step.parse().unwrap_or(96.0),
                    last_offset: -1.0,
                });
                BENCH_TAB.store(tab.raw(), Ordering::Relaxed);
                BENCHING.store(true, Ordering::Relaxed);
                Task::none()
            }
            Msg::Frame(tab, at) => {
                let mut guard = BENCH.lock().unwrap();
                let Some(bench) = guard.as_mut() else { return Task::none() };
                bench.frames.push(at);
                bench.phases.push(std::array::from_fn(|phase| PHASE_NANOS[phase].swap(0, Ordering::Relaxed)));
                let today = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
                bench.clock.push((today.as_millis() % 60_000) as u64);
                if bench.frames.len() <= bench.wanted {
                    // Turn around at either end of the list.
                    let offset = app.tab(tab).and_then(|t| t.browser.list.as_ref()).map_or(0.0, |l| l.offset);
                    if bench.frames.len() > 2 && offset == bench.last_offset {
                        bench.step = -bench.step;
                    }
                    bench.last_offset = offset;
                    return operation::scroll_by(table_id(), AbsoluteOffset { x: 0.0, y: bench.step });
                }
                BENCHING.store(false, Ordering::Relaxed);
                let rows = app.tab(tab).and_then(|t| t.browser.list.as_ref()).map_or(0, |l| l.len());
                let bench = guard.take().expect("bench");
                report(&bench.frames, &bench.phases, &bench.clock, rows);
                Task::done(Message::Dev(Msg::Capture))
            }
            Msg::Capture => {
                // `PLANCIA_MEMORY=<seconds>`: wait that long, then say how
                // much memory the process holds (Linux only).
                static WAITED: AtomicBool = AtomicBool::new(false);
                if let Some(seconds) = env("PLANCIA_MEMORY").and_then(|v| v.parse().ok()) {
                    if !WAITED.swap(true, Ordering::Relaxed) {
                        return later(Duration::from_secs(seconds), Msg::Capture);
                    }
                    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                    let kilobytes = |field: &str| {
                        let line = status.lines().find(|line| line.starts_with(field))?;
                        line.split_whitespace().nth(1)?.parse::<u64>().ok()
                    };
                    if let (Some(now), Some(peak)) = (kilobytes("VmRSS:"), kilobytes("VmHWM:")) {
                        eprintln!("memory: {} MB resident, {} MB at its highest", now / 1024, peak / 1024);
                    }
                }
                if std::env::var_os("PLANCIA_SCREENSHOT").is_none() {
                    return iced::exit();
                }
                // `PLANCIA_PALETTE=<text>`: the palette, with that typed.
                static PALETTE: AtomicBool = AtomicBool::new(false);
                if let Some(typed) = env("PLANCIA_PALETTE")
                    && !PALETTE.swap(true, Ordering::Relaxed)
                {
                    let open = app.update(Message::OpenPalette);
                    let search = app.update(Message::Palette(plancia_ui::palette::Event::Search(typed)));
                    return Task::batch([open, search, later(Duration::from_millis(300), Msg::Capture)]);
                }
                // The picture is of what was last drawn, and a text editor's
                // text is only in it if nothing was laid out since. So wait
                // for this message's redraw, then capture without another
                // message in between.
                Task::future(tokio::time::sleep(Duration::from_millis(300)))
                    .then(|()| iced::window::latest().and_then(iced::window::screenshot))
                    .map(|shot| Message::Dev(Msg::Captured(shot)))
            }
            Msg::Captured(shot) => {
                if let Some(path) = std::env::var_os("PLANCIA_SCREENSHOT") {
                    match save(&shot, std::path::Path::new(&path)) {
                        Ok(()) => eprintln!("screenshot: {}x{} saved", shot.size.width, shot.size.height),
                        Err(err) => eprintln!("screenshot: {err}"),
                    }
                }
                iced::exit()
            }
        }
    }

    fn report(frames: &[Instant], phases: &[[u64; PHASES]], clock: &[u64], rows: usize) {
        let mut intervals: Vec<f64> = frames.windows(2).map(|w| (w[1] - w[0]).as_secs_f64() * 1000.0).collect();
        if intervals.is_empty() {
            return;
        }
        let total: f64 = intervals.iter().sum();
        // Where the slow frames fall tells a slow start from a hitch mid-run.
        // A frame is slow past 25 ms, one and a half intervals of a 60 Hz
        // display; `PLANCIA_BENCH_SLOW=<ms>` sets another limit, for a
        // display that does not pace the frames.
        let limit: f64 = env("PLANCIA_BENCH_SLOW").and_then(|v| v.parse().ok()).unwrap_or(25.0);
        let late: Vec<String> = intervals
            .iter()
            .enumerate()
            .filter(|(_, ms)| **ms > limit)
            .map(|(frame, ms)| format!("#{frame} {ms:.1} ms"))
            .collect();
        if !late.is_empty() {
            eprintln!("bench: slow frames: {}", late.join(", "));
        }
        // What the app itself did in each slow interval, and in the one
        // before and after it: the rest is the renderer and the display.
        let spent = |frame: usize| {
            let parts: Vec<String> = PHASE_NAMES
                .iter()
                .zip(phases.get(frame + 1).copied().unwrap_or_default())
                .map(|(name, nanos)| format!("{name} {:.2}", nanos as f64 / 1e6))
                .collect();
            parts.join(", ")
        };
        let near: std::collections::BTreeSet<usize> = intervals
            .iter()
            .enumerate()
            .filter(|(_, ms)| **ms > limit)
            .flat_map(|(frame, _)| frame.saturating_sub(1)..=(frame + 1).min(intervals.len() - 1))
            .collect();
        for (frame, ms) in intervals.iter().enumerate().filter(|(frame, _)| near.contains(frame)) {
            // The second of the minute tells a hitch that keeps its own
            // time (the desktop's, every so many seconds whatever the app
            // does) from one that follows the scroll.
            let at = clock.get(frame + 1).copied().unwrap_or_default() as f64 / 1000.0;
            eprintln!("bench: frame #{frame} took {ms:.1} ms, ending at second {at:.2}; app ms: {}", spent(frame));
        }
        let frames_seen = phases.len().max(1) as f64;
        let means: Vec<String> = (0..PHASES)
            .map(|phase| {
                let total: u64 = phases.iter().map(|frame| frame[phase]).sum();
                let worst = phases.iter().map(|frame| frame[phase]).max().unwrap_or(0);
                format!(
                    "{} {:.2} (max {:.2})",
                    PHASE_NAMES[phase],
                    total as f64 / frames_seen / 1e6,
                    worst as f64 / 1e6
                )
            })
            .collect();
        eprintln!("bench: app ms per frame: {}", means.join(", "));
        intervals.sort_by(f64::total_cmp);
        let at = |q: f64| intervals[((intervals.len() - 1) as f64 * q).round() as usize];
        let slow = intervals.iter().filter(|ms| **ms > limit).count();
        eprintln!(
            "bench: scrolled a list of {rows} rows for {} frames in {:.2} s ({:.1} fps)",
            intervals.len(),
            total / 1000.0,
            intervals.len() as f64 * 1000.0 / total
        );
        eprintln!(
            "bench: frame interval ms: mean {:.2}, p50 {:.2}, p95 {:.2}, p99 {:.2}, max {:.2}; {slow} over {limit} ms",
            total / intervals.len() as f64,
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0)
        );
        let views = VIEWS.load(Ordering::Relaxed).max(1);
        eprintln!(
            "bench: view built {views} times: mean {:.0} us, max {:.0} us",
            VIEW_NANOS.load(Ordering::Relaxed) as f64 / views as f64 / 1000.0,
            VIEW_MAX_NANOS.load(Ordering::Relaxed) as f64 / 1000.0
        );
    }

    fn save(shot: &iced::window::Screenshot, path: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
        let file = std::io::BufWriter::new(std::fs::File::create(path)?);
        let mut encoder = png::Encoder::new(file, shot.size.width, shot.size.height);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&shot.rgba)?;
        writer.finish()?;
        Ok(())
    }
}
