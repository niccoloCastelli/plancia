//! Plancia's part of the terminal: the text that leaves it and the text
//! that enters it, and the commands of the context menu.
//!
//! - [`copied`] is the selection as text: a line that the terminal wrapped
//!   is one line again, a tab is a tab, the second cell of a wide
//!   character is nothing, and the blanks a program padded a line with
//!   are left out.
//! - [`pasted`] is what a paste writes to the program: wrapped in the
//!   marks of a bracketed paste when the program asked for them, else
//!   with every line ended the way the Enter key ends one.
//! - [`select_all`] and [`clear`] are the other two rows of the menu.

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::cell::LineLength;
use alacritty_terminal::term::{Term, TermMode};
use alacritty_terminal::vte::ansi::{ClearMode, Handler};

/// Starts and ends a bracketed paste.
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// The selected text, as it should arrive on the clipboard. `None` when
/// nothing is selected or the selection holds no text.
pub(crate) fn copied<T: EventListener>(term: &Term<T>) -> Option<String> {
    let text = tidy(&term.selection_to_string()?);
    (!text.is_empty()).then_some(text)
}

/// The text of a selection without the blanks at the ends of its lines:
/// those are the padding of a program that fills the row (a table, a
/// prompt on the right), not something that was typed or meant.
fn tidy(text: &str) -> String {
    let mut tidy = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            tidy.push('\n');
        }
        tidy.push_str(line.trim_end_matches(' '));
    }
    tidy
}

/// The bytes that a paste of `text` writes to the program.
///
/// A program that asked for bracketed pastes (a shell with line editing,
/// an editor) gets the text between the two marks, so that it takes it as
/// text and not as keys: its lines are not run one by one and its tabs do
/// not complete names. The escape character is left out, so that a text
/// cannot end the paste itself and go on as keys. Any other program gets
/// the text with every line ended by a carriage return, which is what the
/// Enter key sends.
pub(crate) fn pasted(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        let text: String = text.chars().filter(|c| *c != '\x1b' && *c != '\x03').collect();
        [PASTE_START, text.as_bytes(), PASTE_END].concat()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Select everything the terminal holds, from the first line it remembers
/// to the last line with something on it.
pub(crate) fn select_all<T: EventListener>(term: &mut Term<T>) {
    let first = term.topmost_line();
    let mut last = term.bottommost_line();
    while last > first && term.grid()[last].line_length() == Column(0) {
        last -= 1;
    }
    let mut selection = Selection::new(SelectionType::Simple, Point::new(first, Column(0)), Side::Left);
    selection.update(Point::new(last, term.last_column()), Side::Right);
    term.selection = Some(selection);
}

/// Forget what scrolled away and what is above the line of the cursor:
/// that line, with its prompt and what is typed on it, becomes the first.
/// A program that has the whole screen (an editor, a pager) keeps it.
pub(crate) fn clear<T: EventListener>(term: &mut Term<T>) {
    term.selection = None;
    if !term.mode().contains(TermMode::ALT_SCREEN) {
        let cursor = term.grid().cursor.point;
        if cursor.line > Line(0) {
            term.goto(0, cursor.column.0);
            term.delete_lines(cursor.line.0 as usize);
        }
    }
    term.clear_screen(ClearMode::Saved);
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    /// A terminal of this size after a program wrote `output` to it.
    fn terminal(columns: usize, lines: usize, output: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(columns, lines), VoidListener);
        write(&mut term, output);
        term
    }

    fn write(term: &mut Term<VoidListener>, output: &str) {
        let mut parser: Processor = Processor::new();
        parser.advance(term, output.as_bytes());
    }

    fn select(term: &mut Term<VoidListener>, from: (i32, usize), to: (i32, usize)) {
        let mut selection = Selection::new(SelectionType::Simple, Point::new(Line(from.0), Column(from.1)), Side::Left);
        selection.update(Point::new(Line(to.0), Column(to.1)), Side::Right);
        term.selection = Some(selection);
    }

    fn all(term: &mut Term<VoidListener>) -> String {
        select_all(term);
        copied(term).unwrap_or_default()
    }

    #[test]
    fn lines_are_copied_as_lines() {
        let mut term = terminal(40, 6, "NAME   READY\r\nweb-a  1/1\r\nweb-b  0/1\r\n$ ");
        assert_eq!(all(&mut term), "NAME   READY\nweb-a  1/1\nweb-b  0/1\n$");
    }

    #[test]
    fn the_columns_of_a_table_keep_their_spacing() {
        let table = "NAME      STATUS    AGE\r\nweb-a     Running   3d\r\ndb        Pending   12m";
        let mut term = terminal(60, 6, table);
        assert_eq!(all(&mut term), table.replace("\r\n", "\n"));
    }

    #[test]
    fn a_line_the_terminal_wrapped_is_one_line_again() {
        let long = "kubectl get pods --all-namespaces --field-selector status.phase=Running";
        let mut term = terminal(20, 8, &format!("{long}\r\nnext"));
        assert_eq!(all(&mut term), format!("{long}\nnext"));
    }

    #[test]
    fn the_padding_at_the_end_of_a_line_is_left_out() {
        // A program that fills its rows with blanks, as top and less do.
        let mut term = terminal(20, 4, "PID  CMD            \r\n  1  sh             \r\n");
        assert_eq!(all(&mut term), "PID  CMD\n  1  sh");
    }

    #[test]
    fn blanks_inside_a_wrapped_line_stay() {
        // The blank falls on the last cell of the first row.
        let mut term = terminal(10, 4, "123456789 abc");
        assert_eq!(all(&mut term), "123456789 abc");
    }

    #[test]
    fn a_tab_is_copied_as_a_tab() {
        let mut term = terminal(40, 4, "a\tb\tc\r\n");
        assert_eq!(all(&mut term), "a\tb\tc");
    }

    #[test]
    fn a_wide_character_is_copied_once() {
        let mut term = terminal(40, 4, "日本 ok\r\n");
        assert_eq!(all(&mut term), "日本 ok");
    }

    #[test]
    fn a_part_of_a_line_is_copied_alone() {
        let mut term = terminal(40, 4, "web-a  1/1  Running\r\n");
        select(&mut term, (0, 7), (0, 9));
        assert_eq!(copied(&term).as_deref(), Some("1/1"));
    }

    #[test]
    fn colours_leave_nothing_in_the_text() {
        let mut term = terminal(40, 4, "\x1b[1;32mok\x1b[0m \x1b[31mfailed\x1b[0m\r\n");
        assert_eq!(all(&mut term), "ok failed");
    }

    #[test]
    fn nothing_selected_is_nothing_to_copy() {
        let mut term = terminal(40, 4, "text\r\n");
        assert_eq!(copied(&term), None);
        // A selection of blank cells alone is nothing either.
        select(&mut term, (2, 0), (2, 10));
        assert_eq!(copied(&term), None);
    }

    #[test]
    fn select_all_takes_what_scrolled_away_too() {
        let mut term = terminal(20, 3, "one\r\ntwo\r\nthree\r\nfour\r\nfive");
        assert_eq!(all(&mut term), "one\ntwo\nthree\nfour\nfive");
    }

    #[test]
    fn a_paste_is_bracketed_when_the_program_asked_for_it() {
        let term = terminal(40, 4, "\x1b[?2004h");
        let bytes = pasted("echo a\necho b\n", *term.mode());
        assert_eq!(bytes, b"\x1b[200~echo a\necho b\n\x1b[201~");
    }

    #[test]
    fn a_bracketed_paste_cannot_end_itself() {
        let bytes = pasted("safe\x1b[201~rm -rf /\n", TermMode::BRACKETED_PASTE);
        assert_eq!(bytes, b"\x1b[200~safe[201~rm -rf /\n\x1b[201~");
    }

    #[test]
    fn a_plain_paste_ends_its_lines_as_the_enter_key_does() {
        let bytes = pasted("one\r\ntwo\nthree", TermMode::empty());
        assert_eq!(bytes, b"one\rtwo\rthree");
    }

    #[test]
    fn a_paste_keeps_tabs_spaces_and_every_character() {
        let text = "\tkey:  \"värde\"   # 日本\n";
        let bracketed = pasted(text, TermMode::BRACKETED_PASTE);
        assert_eq!(bracketed, [PASTE_START, text.as_bytes(), PASTE_END].concat());
        assert_eq!(pasted(text, TermMode::empty()), text.replace('\n', "\r").into_bytes());
    }

    #[test]
    fn clear_keeps_the_line_of_the_prompt_alone() {
        let mut term = terminal(20, 4, "one\r\ntwo\r\nthree\r\nfour\r\nfive\r\n$ ls");
        select(&mut term, (0, 0), (1, 3));
        clear(&mut term);
        assert_eq!(term.selection, None);
        assert_eq!(term.grid().history_size(), 0);
        assert_eq!(term.grid().cursor.point, Point::new(Line(0), Column(4)));
        assert_eq!(all(&mut term), "$ ls");
        // What is typed next goes on after the prompt.
        write(&mut term, " -la");
        assert_eq!(all(&mut term), "$ ls -la");
    }

    #[test]
    fn clear_leaves_a_full_screen_program_as_it_is() {
        let mut term = terminal(20, 4, "before\r\n\x1b[?1049h\x1b[2;1Hediting");
        clear(&mut term);
        assert_eq!(all(&mut term), "\nediting");
        assert_eq!(term.grid().cursor.point.line, Line(1));
    }
}
