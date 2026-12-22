use crate::actions::Action;
use crate::settings::BackendSettings;
use alacritty_terminal::event::{Event, EventListener, Notify, OnResize, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::{self, cell::Cell, test::TermSize, viewport_to_point, Term, TermMode};
use alacritty_terminal::{tty, Grid};
use iced::keyboard::Modifiers;
use iced_core::Size;
use std::borrow::Cow;
use std::cmp::min;
use std::io::Result;
use std::ops::{Index, RangeInclusive};
use std::sync::Arc;
use tokio::sync::mpsc;

const URL_REGEX: &str = r#"(ipfs:|ipns:|magnet:|mailto:|gemini://|gopher://|https://|http://|news:|file://|git://|ssh:|ftp://)[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>"\s{-}\^⟨⟩`]+"#;

#[derive(Debug, Clone)]
pub enum Command {
    Write(Vec<u8>),
    Scroll(i32),
    Resize(Option<Size<f32>>, Option<Size<f32>>),
    SelectStart(SelectionType, (f32, f32)),
    SelectUpdate((f32, f32)),
    /// Select everything the terminal holds.
    SelectAll,
    /// Let the selection go.
    ClearSelection,
    /// Write this text to the program as a paste.
    Paste(String),
    /// Forget everything above the line of the cursor.
    Clear,
    ProcessLink(LinkAction, Point),
    MouseReport(MouseButton, Modifiers, Point, bool),
    ProcessAlacrittyEvent(Event),
}

#[derive(Debug, Clone)]
pub enum MouseMode {
    Sgr,
    Normal(bool),
}

impl From<TermMode> for MouseMode {
    fn from(term_mode: TermMode) -> Self {
        if term_mode.contains(TermMode::SGR_MOUSE) {
            MouseMode::Sgr
        } else if term_mode.contains(TermMode::UTF8_MOUSE) {
            MouseMode::Normal(true)
        } else {
            MouseMode::Normal(false)
        }
    }
}

#[derive(Debug, Clone)]
pub enum MouseButton {
    LeftButton = 0,
    MiddleButton = 1,
    RightButton = 2,
    LeftMove = 32,
    MiddleMove = 33,
    RightMove = 34,
    NoneMove = 35,
    ScrollUp = 64,
    ScrollDown = 65,
    Other = 99,
}

#[derive(Debug, Clone)]
pub enum LinkAction {
    Clear,
    Hover,
    Open,
}

#[derive(Clone, Copy, Debug)]
pub struct TerminalSize {
    pub cell_width: u16,
    pub cell_height: u16,
    num_cols: u16,
    num_lines: u16,
    layout_width: f32,
    layout_height: f32,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self { cell_width: 1, cell_height: 1, num_cols: 80, num_lines: 50, layout_width: 80.0, layout_height: 50.0 }
    }
}

impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn columns(&self) -> usize {
        self.num_cols as usize
    }

    fn last_column(&self) -> Column {
        Column(self.num_cols as usize - 1)
    }

    fn bottommost_line(&self) -> Line {
        Line(self.num_lines as i32 - 1)
    }

    fn screen_lines(&self) -> usize {
        self.num_lines as usize
    }
}

impl From<TerminalSize> for WindowSize {
    fn from(size: TerminalSize) -> Self {
        Self {
            num_lines: size.num_lines,
            num_cols: size.num_cols,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        }
    }
}

pub struct Backend {
    term: Arc<FairMutex<Term<EventProxy>>>,
    size: TerminalSize,
    notifier: Notifier,
    last_content: RenderableContent,
    pub(crate) url_regex: RegexSearch,
}

impl Backend {
    pub fn new(id: u64, pty_event_proxy_sender: mpsc::Sender<Event>, settings: BackendSettings) -> Result<Self> {
        let pty_config = tty::Options {
            shell: Some(tty::Shell::new(settings.program, settings.args)),
            working_directory: settings.working_directory,
            env: settings.env,
            ..tty::Options::default()
        };

        let config = term::Config::default();
        let terminal_size = TerminalSize::default();
        let pty = tty::new(&pty_config, terminal_size.into(), id)?;

        let event_proxy = EventProxy(pty_event_proxy_sender);

        let mut term = Term::new(config, &terminal_size, event_proxy.clone());

        let cursor = term.grid_mut().cursor_cell().clone();

        let initial_content = RenderableContent {
            grid: term.grid().clone(),
            selectable_range: None,
            terminal_mode: *term.mode(),
            terminal_size,
            cursor: cursor.clone(),
            hovered_hyperlink: None,
        };

        let term = Arc::new(FairMutex::new(term));

        let pty_event_loop = EventLoop::new(term.clone(), event_proxy, pty, false, false)?;

        let notifier = Notifier(pty_event_loop.channel());

        let _ = pty_event_loop.spawn();

        Ok(Self {
            term: term.clone(),
            size: terminal_size,
            notifier,
            last_content: initial_content,
            url_regex: RegexSearch::new(URL_REGEX).expect("invalid url regexp"),
        })
    }

    pub fn handle(&mut self, cmd: Command) -> Action {
        let mut action = Action::default();
        let term = self.term.clone();
        let mut term = term.lock();
        match cmd {
            Command::ProcessAlacrittyEvent(event) => {
                match event {
                    Event::Exit => {
                        action = Action::Shutdown;
                    }
                    Event::Title(title) => {
                        action = Action::ChangeTitle(title);
                    }
                    Event::PtyWrite(pty) => self.notifier.notify(pty.into_bytes()),
                    _ => {}
                };
            }
            Command::Write(input) => {
                self.write(input);
                term.scroll_display(Scroll::Bottom);
            }
            Command::Scroll(delta) => {
                self.scroll(&mut term, delta);
            }
            Command::Resize(layout_size, font_measure) => {
                self.resize(&mut term, layout_size, font_measure);
            }
            Command::SelectStart(selection_type, (x, y)) => {
                self.start_selection(&mut term, selection_type, x, y);
            }
            Command::SelectUpdate((x, y)) => {
                self.update_selection(&mut term, x, y);
            }
            Command::SelectAll => crate::text::select_all(&mut term),
            Command::ClearSelection => term.selection = None,
            Command::Paste(text) => {
                self.write(crate::text::pasted(&text, *term.mode()));
                term.scroll_display(Scroll::Bottom);
            }
            Command::Clear => crate::text::clear(&mut term),
            Command::ProcessLink(link_action, point) => {
                self.process_link_action(&term, link_action, point);
            }
            Command::MouseReport(button, modifiers, point, pressed) => {
                self.process_mouse_report(button, modifiers, point, pressed);
            }
        };

        action
    }

    fn process_link_action(&mut self, terminal: &Term<EventProxy>, link_action: LinkAction, point: Point) {
        match link_action {
            LinkAction::Hover => {
                self.last_content.hovered_hyperlink = self.regex_match_at(terminal, point, &mut self.url_regex.clone());
            }
            LinkAction::Clear => {
                self.last_content.hovered_hyperlink = None;
            }
            LinkAction::Open => {
                self.open_link();
            }
        };
    }

    fn open_link(&self) {
        if let Some(range) = &self.last_content.hovered_hyperlink {
            let start = range.start();
            let end = range.end();

            let mut url = String::from(self.last_content.grid.index(*start).c);
            for indexed in self.last_content.grid.iter_from(*start) {
                url.push(indexed.c);
                if indexed.point == *end {
                    break;
                }
            }

            open::that(url).unwrap_or_else(|_| {
                panic!("link opening is failed");
            })
        }
    }

    fn process_mouse_report(&self, button: MouseButton, modifiers: Modifiers, point: Point, pressed: bool) {
        let mut mods = 0;
        if modifiers.contains(Modifiers::SHIFT) {
            mods += 4;
        }
        if modifiers.contains(Modifiers::ALT) {
            mods += 8;
        }
        if modifiers.contains(Modifiers::COMMAND) {
            mods += 16;
        }

        match MouseMode::from(self.last_content.terminal_mode) {
            MouseMode::Sgr => self.sgr_mouse_report(point, button as u8 + mods, pressed),
            MouseMode::Normal(is_utf8) => {
                if pressed {
                    self.normal_mouse_report(point, button as u8 + mods, is_utf8)
                } else {
                    self.normal_mouse_report(point, 3 + mods, is_utf8)
                }
            }
        }
    }

    fn sgr_mouse_report(&self, point: Point, button: u8, pressed: bool) {
        let c = if pressed { 'M' } else { 'm' };

        let msg = format!("\x1b[<{};{};{}{}", button, point.column + 1, point.line + 1, c);

        self.notifier.notify(msg.as_bytes().to_vec());
    }

    fn normal_mouse_report(&self, point: Point, button: u8, is_utf8: bool) {
        let Point { line, column } = point;
        let max_point = if is_utf8 { 2015 } else { 223 };

        if line >= max_point || column >= max_point {
            return;
        }

        let mut msg = vec![b'\x1b', b'[', b'M', 32 + button];

        let mouse_pos_encode = |pos: usize| -> Vec<u8> {
            let pos = 32 + 1 + pos;
            let first = 0xC0 + pos / 64;
            let second = 0x80 + (pos & 63);
            vec![first as u8, second as u8]
        };

        if is_utf8 && column >= Column(95) {
            msg.append(&mut mouse_pos_encode(column.0));
        } else {
            msg.push(32 + 1 + column.0 as u8);
        }

        if is_utf8 && line >= 95 {
            msg.append(&mut mouse_pos_encode(line.0 as usize));
        } else {
            msg.push(32 + 1 + line.0 as u8);
        }

        self.notifier.notify(msg);
    }

    fn start_selection(&mut self, terminal: &mut Term<EventProxy>, selection_type: SelectionType, x: f32, y: f32) {
        let location = Self::selection_point(x, y, &self.size, terminal.grid().display_offset());
        terminal.selection = Some(Selection::new(selection_type, location, self.selection_side(x)));
    }

    fn update_selection(&mut self, terminal: &mut Term<EventProxy>, x: f32, y: f32) {
        let display_offset = terminal.grid().display_offset();
        if let Some(ref mut selection) = terminal.selection {
            let location = Self::selection_point(x, y, &self.size, display_offset);
            selection.update(location, self.selection_side(x));
        }
    }

    pub fn selection_point(x: f32, y: f32, terminal_size: &TerminalSize, display_offset: usize) -> Point {
        let col = (x as usize) / (terminal_size.cell_width as usize);
        let col = min(Column(col), Column(terminal_size.num_cols as usize - 1));

        let line = (y as usize) / (terminal_size.cell_height as usize);
        let line = min(line, terminal_size.num_lines as usize - 1);

        viewport_to_point(display_offset, Point::new(line, col))
    }

    fn selection_side(&self, x: f32) -> Side {
        let cell_x = x as usize % self.size.cell_width as usize;
        let half_cell_width = (self.size.cell_width as f32 / 2.0) as usize;

        if cell_x > half_cell_width {
            Side::Right
        } else {
            Side::Left
        }
    }

    fn resize(
        &mut self,
        terminal: &mut Term<EventProxy>,
        layout_size: Option<Size<f32>>,
        font_measure: Option<Size<f32>>,
    ) {
        if let Some(size) = layout_size {
            self.size.layout_height = size.height;
            self.size.layout_width = size.width;
        };

        if let Some(size) = font_measure {
            self.size.cell_height = size.height as u16;
            self.size.cell_width = size.width as u16;
        }

        let lines = (self.size.layout_height / self.size.cell_height as f32).floor() as u16;
        let cols = (self.size.layout_width / self.size.cell_width as f32).floor() as u16;
        if lines > 0 && cols > 0 {
            self.size.num_lines = lines;
            self.size.num_cols = cols;
            self.notifier.on_resize(self.size.into());
            terminal.resize(TermSize::new(self.size.num_cols as usize, self.size.num_lines as usize));
        }
    }

    fn write<I: Into<Cow<'static, [u8]>>>(&self, input: I) {
        self.notifier.notify(input);
    }

    fn scroll(&mut self, terminal: &mut Term<EventProxy>, delta_value: i32) {
        if delta_value != 0 {
            let scroll = Scroll::Delta(delta_value);
            if terminal.mode().contains(TermMode::ALTERNATE_SCROLL | TermMode::ALT_SCREEN) {
                let line_cmd = if delta_value > 0 { b'A' } else { b'B' };
                let mut content = vec![];

                for _ in 0..delta_value.abs() {
                    content.push(0x1b);
                    content.push(b'O');
                    content.push(line_cmd);
                }

                self.notifier.notify(content);
            } else {
                terminal.grid_mut().scroll_display(scroll);
            }
        }
    }

    /// The selected text as it goes to the clipboard: `None` when
    /// nothing is selected.
    pub fn selectable_content(&self) -> Option<String> {
        crate::text::copied(&self.term.lock())
    }

    /// Something is selected.
    pub fn has_selection(&self) -> bool {
        self.last_content.selectable_range.is_some()
    }

    pub fn sync(&mut self) {
        let term = self.term.clone();
        let mut term = term.lock();
        self.internal_sync(&mut term);
    }

    fn internal_sync(&mut self, terminal: &mut Term<EventProxy>) {
        let selectable_range = match &terminal.selection {
            Some(s) => s.to_range(terminal),
            None => None,
        };

        let cursor = terminal.grid_mut().cursor_cell().clone();
        self.last_content.grid = terminal.grid().clone();
        self.last_content.selectable_range = selectable_range;
        self.last_content.cursor = cursor.clone();
        self.last_content.terminal_mode = *terminal.mode();
        self.last_content.terminal_size = self.size;
    }

    pub fn renderable_content(&self) -> &RenderableContent {
        &self.last_content
    }

    /// Based on alacritty/src/display/hint.rs > regex_match_at
    /// Retrieve the match, if the specified point is inside the content matching the regex.
    fn regex_match_at(&self, terminal: &Term<EventProxy>, point: Point, regex: &mut RegexSearch) -> Option<Match> {
        let x = visible_regex_match_iter(terminal, regex).find(|rm| rm.contains(&point));
        x
    }
}

/// Copied from alacritty/src/display/hint.rs:
/// Iterate over all visible regex matches.
fn visible_regex_match_iter<'a>(
    term: &'a Term<EventProxy>,
    regex: &'a mut RegexSearch,
) -> impl Iterator<Item = Match> + 'a {
    let viewport_start = Line(-(term.grid().display_offset() as i32));
    let viewport_end = viewport_start + term.bottommost_line();
    let mut start = term.line_search_left(Point::new(viewport_start, Column(0)));
    let mut end = term.line_search_right(Point::new(viewport_end, Column(0)));
    start.line = start.line.max(viewport_start - 100);
    end.line = end.line.min(viewport_end + 100);

    RegexIter::new(start, end, Direction::Right, term, regex)
        .skip_while(move |rm| rm.end().line < viewport_start)
        .take_while(move |rm| rm.start().line <= viewport_end)
}

pub struct RenderableContent {
    pub grid: Grid<Cell>,
    pub hovered_hyperlink: Option<RangeInclusive<Point>>,
    pub selectable_range: Option<SelectionRange>,
    pub cursor: Cell,
    pub terminal_mode: TermMode,
    pub terminal_size: TerminalSize,
}

impl Default for RenderableContent {
    fn default() -> Self {
        Self {
            grid: Grid::new(0, 0, 0),
            hovered_hyperlink: None,
            selectable_range: None,
            cursor: Cell::default(),
            terminal_mode: TermMode::empty(),
            terminal_size: TerminalSize::default(),
        }
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        let _ = self.notifier.0.send(Msg::Shutdown);
    }
}

#[derive(Clone)]
pub struct EventProxy(mpsc::Sender<Event>);

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        let _ = self.0.blocking_send(event);
    }
}

/// Against a real shell in a real pseudo-terminal of this computer:
/// `cargo test -p iced_term -- --ignored`. Not part of the usual run,
/// which starts no processes.
#[cfg(test)]
mod live {
    use super::*;
    use std::time::{Duration, Instant};

    struct Shell {
        backend: Backend,
        events: mpsc::Receiver<Event>,
    }

    impl Shell {
        fn bash() -> Self {
            let (sender, events) = mpsc::channel(100);
            let env = [("PS1", "$ "), ("TERM", "xterm-256color")]
                .into_iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect();
            let settings = BackendSettings {
                program: "bash".into(),
                args: vec!["--norc".into(), "--noprofile".into(), "-i".into()],
                env,
                ..Default::default()
            };
            let mut backend = Backend::new(7, sender, settings).expect("a shell");
            backend.handle(Command::Resize(Some(Size::new(800.0, 240.0)), Some(Size::new(10.0, 20.0))));
            Self { backend, events }
        }

        /// What the terminal holds, as Select all and Copy give it.
        fn text(&mut self) -> String {
            // The answers the terminal owes the program go back to it.
            while let Ok(event) = self.events.try_recv() {
                self.backend.handle(Command::ProcessAlacrittyEvent(event));
            }
            self.backend.handle(Command::SelectAll);
            self.backend.selectable_content().unwrap_or_default()
        }

        fn wait_for(&mut self, what: &str, done: impl Fn(&str) -> bool) -> String {
            let start = Instant::now();
            loop {
                let text = self.text();
                if done(&text) {
                    return text;
                }
                assert!(start.elapsed() < Duration::from_secs(10), "waiting for {what}; the terminal holds:\n{text}");
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        fn bracketed(&self) -> bool {
            self.backend.term.lock().mode().contains(TermMode::BRACKETED_PASTE)
        }
    }

    #[test]
    #[ignore = "starts a shell on this computer"]
    fn a_real_shell_is_copied_and_pasted_into_intact() {
        let mut shell = Shell::bash();
        shell.wait_for("the prompt", |text| text.ends_with('$'));
        // The terminal is 80 columns wide.
        assert_eq!(shell.backend.size.num_cols, 80);

        // A table with tabs, a row padded with blanks, and a line longer
        // than the terminal.
        let long: String = (1..=60).map(|n| n.to_string()).collect::<Vec<_>>().join(" ");
        let typed = format!("printf 'NAME\\tREADY\\n'; printf '%-40s\\n' padded; echo {long}\r");
        shell.backend.handle(Command::Write(typed.into_bytes()));
        let text = shell.wait_for("the output", |text| text.matches("59 60").count() == 2 && text.ends_with('$'));
        let lines: Vec<&str> = text.lines().collect();
        // The command, wrapped by the terminal, is one line; so is the
        // long line of the output. The tab is a tab, the padding is gone.
        assert_eq!(lines.len(), 5, "{text}");
        assert!(lines[0].starts_with("$ printf") && lines[0].ends_with("59 60"), "{text}");
        assert_eq!(lines[1..], ["NAME\tREADY", "padded", long.as_str(), "$"], "{text}");

        // Clear leaves the prompt alone.
        shell.backend.handle(Command::Clear);
        assert_eq!(shell.text(), "$");

        // A paste of two lines into a shell that edits its line is
        // bracketed: nothing runs until Enter, and the tab stays a tab
        // instead of completing a name.
        assert!(shell.bracketed(), "bash asks for bracketed pastes");
        shell.backend.handle(Command::Paste("echo 'a\tb'\necho two".into()));
        let text = shell.wait_for("the pasted text", |text| text.contains("echo two"));
        assert!(!text.contains("\ntwo"), "nothing ran yet:\n{text}");
        shell.backend.handle(Command::Write(b"\r".to_vec()));
        let text = shell.wait_for("both commands", |text| text.contains("\ntwo\n") && text.ends_with('$'));
        assert!(text.contains("\na\tb\n"), "{text}");
    }
}
