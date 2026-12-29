//! A new size for the core's own screen, with its lines on the rows where the window's terminal has them (#750).
//!
//! The core answers where the cursor is from its screen, and what a program writes next goes there in the window's terminal. So the
//! cursor has to be on the row where xterm has it. When the width changes, xterm 6 joins the rows of a line that wrapped, or cuts it
//! into more. The older lines above the screen take that up, but where there are none or too few the cursor's row moves. vt100
//! does nothing of it. So the screen is printed again at the new size, as xterm's `Buffer.resize` and `BufferReflow.ts` leave it with
//! `windowsPty` set (windowsPty.ts), and a short history is kept for it.
//!
//! One line can still be off: a typed one of several rows that had the cursor in it at a new width, and at the next width hasn't.
//! xterm leaves such a line's rows as they are but remembers that they are one line, and vt100 can't be told.

use super::buffer::copy_after;
use vt100::{Cell, Color, Parser, Screen};

/// The rows of history a screen keeps, at 32 bytes a cell. xterm keeps ten thousand, but only few can matter: each line of the
/// history takes up a row of what the lines on the screen gain or lose.
const HISTORY: usize = 200;

/// A session's own screen.
pub(super) type SessionScreen = Parser<ClearsHistory>;

pub(super) fn session_screen(rows: u16, cols: u16) -> SessionScreen {
    Parser::new_with_callbacks(rows, cols, HISTORY, ClearsHistory)
}

/// vt100 leaves out `ESC[3J`, with which `clear` empties the history.
pub(super) struct ClearsHistory;

impl vt100::Callbacks for ClearsHistory {
    fn unhandled_csi(&mut self, screen: &mut Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        if (i1, params, c) == (None, &[&[3]], 'J') && !screen.alternate_screen() {
            let mut lines = Lines::read(screen);
            lines.rows.drain(..lines.base);
            lines.cursor.0 -= lines.base;
            lines.saved.0 -= lines.base;
            lines.base = 0;
            let (rows, cols) = screen.size();
            *screen = lines.print(screen, region(screen), rows, cols);
        }
    }
}

/// The scroll region's first and last row. vt100 doesn't tell it, but in origin mode a cursor sent to a corner stops at them.
pub(super) fn region(screen: &Screen) -> (u16, u16) {
    let row_after = |bytes| copy_after(screen, bytes).screen().cursor_position().0;
    (row_after(b"\x1b[?6h"), row_after(b"\x1b[?6h\x1b[65535H"))
}

pub(super) fn origin_mode(screen: &Screen) -> bool {
    copy_after(screen, b"\x1b[2;3r\x1b[H").screen().cursor_position().0 == 1
}

/// Gives the ordinary screen its new size. Also when only the rows change: vt100 forgets which rows are one line at any resize.
pub(super) fn resize(screen: &mut Screen, rows: u16, cols: u16) {
    let old = screen.size();
    if old == (rows, cols) {
        return;
    }
    let mut lines = Lines::read(screen);
    lines.set_rows(usize::from(rows));
    if cols != old.1 {
        lines.set_cols(usize::from(rows), usize::from(old.1), usize::from(cols));
    }
    // The region is what vt100 makes of it.
    let mut sized = screen.clone();
    sized.set_size(rows, cols);
    *screen = lines.print(screen, region(&sized), rows, cols);
}

#[derive(Clone, Default)]
struct Row {
    cells: Vec<Cell>,
    /// The line goes on in the next row.
    wrapped: bool,
}

impl Row {
    /// Up to the last cell with anything in it, a written space included.
    fn len(&self) -> usize {
        let filled = |cell: &Cell| cell.has_contents() || cell.is_wide_continuation();
        self.cells.iter().rposition(filled).map_or(0, |last| last + 1)
    }

    /// A wide character that didn't fit after this row, `cols` wide, stands at the start of `next`: the last cell stayed empty.
    fn pushed_wide(&self, next: &Row, cols: usize) -> bool {
        self.len() + 1 == cols && next.cells.first().is_some_and(Cell::is_wide)
    }

    /// Prints the row at `cols`, and moves on to `next`. Where that goes on with the line, vt100 wraps by itself.
    fn print(&self, out: &mut Vec<u8>, cols: usize, next: Option<&Row>) {
        let cells = &self.cells[..self.cells.len().min(cols)];
        let len = self.len().min(cells.len());
        let mut set = Look::default();
        for (at, cell) in cells.iter().enumerate() {
            let look = Look::of(cell);
            if at >= len && look == Look::default() {
                continue;
            }
            if set != look {
                out.extend(look.sequence().into_bytes());
                set = look;
            }
            if at >= len {
                // Past the text a cell can still have a colour. Erased with it, it stays without text.
                out.extend(format!("\x1b[{}G\x1b[X", at + 1).into_bytes());
            } else if cell.is_wide_continuation() {
                // It came with the character.
            } else if cell.has_contents() && !(cell.is_wide() && at + 1 >= cols) {
                out.extend(cell.contents().as_bytes());
            } else {
                out.push(b' ');
            }
        }
        out.extend(b"\x1b[m");
        if let Some(next) = next
            && !(self.wrapped && len == cols && next.len() > 0)
        {
            out.extend(b"\r\n");
        }
    }
}

/// The ordinary screen with the history above it, as xterm's `Buffer`. Rows and places count from the oldest row on.
struct Lines {
    rows: Vec<Row>,
    /// The first row on the screen.
    base: usize,
    cursor: (usize, u16),
    saved: (usize, u16),
}

impl Lines {
    fn read(screen: &Screen) -> Self {
        let (height, width) = screen.size();
        let mut view = screen.clone();
        view.set_scrollback(usize::MAX);
        let base = view.scrollback();
        let mut rows = Vec::with_capacity(base + usize::from(height));
        let row = |view: &Screen, at: u16| Row {
            cells: (0..width).map_while(|col| view.cell(at, col).cloned()).collect(),
            wrapped: view.row_wrapped(at),
        };
        for above in (1..=base).rev() {
            view.set_scrollback(above);
            rows.push(row(&view, 0));
        }
        view.set_scrollback(0);
        rows.extend((0..height).map(|at| row(&view, at)));
        // vt100 takes a row that a wide character didn't fit on for the line's end.
        for at in 1..rows.len() {
            rows[at - 1].wrapped |= rows[at - 1].pushed_wide(&rows[at], usize::from(width));
        }
        let place = |(row, col): (u16, u16)| (base + usize::from(row), col);
        Self {
            rows,
            base,
            cursor: place(screen.cursor_position()),
            saved: place(copy_after(screen, b"\x1b8").screen().cursor_position()),
        }
    }

    /// Rows below the cursor go first, then the top ones into the history. More rows are empty ones at the bottom.
    fn set_rows(&mut self, height: usize) {
        self.base += (self.cursor.0 + 1).saturating_sub(self.base + height);
        self.rows.resize_with(self.base + height, Row::default);
    }

    fn set_cols(&mut self, height: usize, old: usize, cols: usize) {
        let (mut before, mut after) = (std::mem::take(&mut self.rows).into_iter(), Vec::new());
        let (mut at, mut joined, mut cut) = (0, 0, 0);
        while let Some(first) = before.next() {
            let mut line = vec![first];
            while line.last().is_some_and(|row| row.wrapped) {
                let Some(next) = before.next() else { break };
                line.push(next);
            }
            let was = line.len();
            let has_cursor = (at..at + was).contains(&self.cursor.0);
            at += was;
            // xterm leaves the line with the cursor to the program: its rows are cut, or get empty cells.
            if has_cursor || (was == 1 && line[0].len() <= cols) {
                after.extend(line);
                continue;
            }
            let mut line = wrapped_at(&line, old, cols);
            if cols > old {
                joined += was.saturating_sub(line.len());
            } else {
                cut += line.len().saturating_sub(was);
                line.resize_with(line.len().max(was), Row::default);
            }
            after.extend(line);
        }
        let mut row = self.cursor.0 - self.base;
        if cols > old {
            // The rows that went come out of the history, and the cursor moves up only for those it hadn't.
            row = row.saturating_sub(joined.saturating_sub(self.base));
            self.base = self.base.saturating_sub(joined);
            self.saved.0 = self.saved.0.saturating_sub(joined).max(self.base);
        } else {
            // With no history the cursor moves down first, as far as there are rows.
            let down = if self.base == 0 { cut.min(height - 1 - row) } else { 0 };
            row += down;
            self.base += cut - down;
            self.saved.0 = (self.saved.0 + cut).min(self.base + height - 1);
        }
        self.cursor.0 = self.base + row;
        self.rows = after;
        self.rows.resize_with(self.base + height, Row::default);
    }

    /// The new screen, printed from its start. `old` has everything that isn't text.
    fn print(&self, old: &Screen, (top, bottom): (u16, u16), rows: u16, cols: u16) -> Screen {
        let mut out = Vec::new();
        // What is older would only fall out of the history again.
        let kept = &self.rows[self.base.saturating_sub(HISTORY)..];
        for (at, row) in kept.iter().enumerate() {
            row.print(&mut out, usize::from(cols), kept.get(at + 1));
        }
        let place = |(row, col): (usize, u16), top: u16| {
            let row = u16::try_from(row.saturating_sub(self.base)).map_or(rows - 1, |row| row.min(rows - 1));
            format!("\x1b[{};{}H", row.saturating_sub(top) + 1, col.min(cols - 1) + 1).into_bytes()
        };
        // The saved cursor with its colours, then everything that holds now.
        let saved = copy_after(old, b"\x1b8");
        out.extend(mode(6, origin_mode(saved.screen())));
        out.extend(place(self.saved, 0));
        out.extend(saved.screen().attributes_formatted());
        out.extend(b"\x1b7");
        let origin = origin_mode(old);
        out.extend(format!("\x1b[{};{}r", top + 1, bottom + 1).into_bytes());
        out.extend(mode(6, origin));
        // In origin mode rows count from the region's top.
        out.extend(place(self.cursor, if origin { top } else { 0 }));
        out.extend(old.attributes_formatted());
        out.extend(old.input_mode_formatted());
        out.extend(mode(25, !old.hide_cursor()));
        let mut new = Parser::new(rows, cols, HISTORY);
        new.process(&out);
        new.screen().clone()
    }
}

fn mode(number: u8, on: bool) -> Vec<u8> {
    format!("\x1b[?{number}{}", if on { 'h' } else { 'l' }).into_bytes()
}

/// The rows of one line, wrapped at `cols` instead of `old`. A wide character never stands half on a row.
fn wrapped_at(line: &[Row], old: usize, cols: usize) -> Vec<Row> {
    let mut rows = vec![];
    let mut cells = Vec::with_capacity(cols);
    for (at, row) in line.iter().enumerate() {
        let len = match line.get(at + 1) {
            None => row.len(),
            Some(next) if row.pushed_wide(next, old) => old - 1,
            Some(_) => old,
        };
        for cell in row.cells.iter().take(len) {
            let width = if cell.is_wide() { 2 } else { 1 };
            if !cell.is_wide_continuation() && cells.len() + width > cols && !cells.is_empty() {
                let cells = std::mem::replace(&mut cells, Vec::with_capacity(cols));
                rows.push(Row { cells, wrapped: true });
            }
            cells.push(cell.clone());
        }
    }
    rows.push(Row { cells, wrapped: false });
    rows
}

/// A cell's colours, and whether it is bold, dim, italic, underlined and inverse.
#[derive(Clone, Copy, Default, PartialEq)]
struct Look {
    text: Color,
    ground: Color,
    marks: [bool; 5],
}

impl Look {
    fn of(cell: &Cell) -> Self {
        Self {
            text: cell.fgcolor(),
            ground: cell.bgcolor(),
            marks: [cell.bold(), cell.dim(), cell.italic(), cell.underline(), cell.inverse()],
        }
    }

    /// Sets it, whatever was set before.
    fn sequence(self) -> String {
        let mut codes = String::from("\x1b[0");
        for (on, code) in self.marks.into_iter().zip([1, 2, 3, 4, 7]) {
            if on {
                codes += &format!(";{code}");
            }
        }
        for (colour, of) in [(self.text, 38), (self.ground, 48)] {
            match colour {
                Color::Default => {}
                Color::Idx(i) => codes += &format!(";{of};5;{i}"),
                Color::Rgb(r, g, b) => codes += &format!(";{of};2;{r};{g};{b}"),
            }
        }
        codes + "m"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(count: usize, line: &str) -> String {
        format!("{line}\r\n").repeat(count)
    }

    /// The cursor's rows, at the start and after each size.
    fn rows(size: (u16, u16), text: &str, sizes: &[(u16, u16)]) -> Vec<u16> {
        let mut p = session_screen(size.1, size.0);
        p.process(text.as_bytes());
        let mut at = vec![p.screen().cursor_position().0];
        for &(cols, rows) in sizes {
            resize(p.screen_mut(), rows, cols);
            assert_eq!(p.screen().size(), (rows, cols));
            at.push(p.screen().cursor_position().0);
        }
        at
    }

    /// The rows are those of the installed xterm 6.0.0 with `windowsPty`, given the same text and sizes.
    #[test]
    fn the_cursor_is_on_the_row_where_xterm_has_it() {
        let long = |count| lines(count, &"x".repeat(50));
        // No history, then one that takes up only a part of what the lines lose.
        let text = long(3) + "PS>";
        let sizes = [(60, 12), (20, 12), (10, 14), (30, 14)];
        assert_eq!(rows((20, 12), &text, &sizes), [9, 3, 9, 13, 6]);
        assert_eq!(rows((20, 6), &(long(4) + "PS>"), &[(60, 6), (20, 6)]), [5, 4, 5]);
        // A long one, also longer than the core keeps.
        for count in [20, 200] {
            let text = long(count) + "PS>";
            assert_eq!(
                rows((20, 6), &text, &[(60, 6), (20, 9), (100, 20)]),
                [5, 5, 5, 5],
                "{count}"
            );
        }
        // `clear` takes the history, Ctrl+L leaves it.
        for (clear, want) in [("\x1b[H\x1b[2J\x1b[3J", [9, 3, 9]), ("\x1b[H\x1b[2J", [9, 9, 9])] {
            let text = long(20) + clear + &long(3) + "PS>";
            assert_eq!(rows((20, 12), &text, &[(60, 12), (20, 12)]), want);
        }
        // Between sizes that change the rows alone.
        let sizes = [(20, 14), (60, 14), (20, 5), (60, 14)];
        assert_eq!(rows((20, 8), &(long(2) + "PS>"), &sizes), [6, 6, 2, 4, 2]);
        // The line being typed stays as it is, and a full row isn't a wrapped one.
        let text = lines(2, "short") + "PS>" + &"y".repeat(30);
        for size in [(60, 12), (10, 12)] {
            assert_eq!(rows((20, 12), &text, &[size]), [3, 3]);
        }
        let text = lines(4, &"x".repeat(20)) + "PS>";
        assert_eq!(rows((20, 12), &text, &[(60, 12), (10, 12)]), [4, 4, 8]);
        // Wide characters leave the last of 21 columns empty.
        let text = lines(3, &"漢".repeat(25)) + "PS>";
        assert_eq!(rows((21, 12), &text, &[(60, 12), (15, 14)]), [9, 3, 12]);
    }

    /// A red line, a blue bar without text, a saved green cursor and a prompt in bold with a sequence that isn't whole yet.
    fn dressed() -> SessionScreen {
        let mut p = session_screen(8, 10);
        p.process("\x1b[31mred漢red漢red\x1b[m\r\n\x1b[44m\x1b[K\x1b[m\r\nsa\x1b[32m\x1b7\x1b[mved\r\n".as_bytes());
        p.process(b"\x1b[?2004h\x1b[?25l\x1b[1mPS>\x1b[3");
        p
    }

    #[test]
    fn a_new_width_keeps_the_text_and_what_the_program_set() {
        let mut p = dressed();
        for cols in [30, 7, 30] {
            resize(p.screen_mut(), 8, cols);
        }
        assert_eq!(p.screen().contents(), "red漢red漢red\n\nsaved\nPS>");
        assert_eq!(p.screen().cell(0, 12).unwrap().fgcolor(), Color::Idx(1));
        let bar = p.screen().cell(1, 6).unwrap();
        assert_eq!((bar.bgcolor(), bar.has_contents()), (Color::Idx(4), false));
        assert!(p.screen().bracketed_paste() && p.screen().hide_cursor());
        p.process(b"4mX\x1b8S");
        let (x, s) = (p.screen().cell(3, 3).unwrap(), p.screen().cell(2, 2).unwrap());
        assert_eq!((x.contents(), x.bold(), x.fgcolor()), ("X", true, Color::Idx(4)));
        assert_eq!((s.contents(), s.bold(), s.fgcolor()), ("S", false, Color::Idx(2)));
    }

    /// #748: vt100 panics when a wide character it cut in half is written over.
    #[test]
    fn a_narrower_screen_never_holds_half_a_character() {
        for cols in 1..10 {
            let mut p = dressed();
            resize(p.screen_mut(), 8, cols);
            p.process(b"m\x1b8");
            for row in 1..=8 {
                p.process(format!("\x1b[{row};{cols}Hx\x1b[{row};1H{}", "y".repeat(usize::from(cols))).as_bytes());
            }
        }
    }

    /// `clear` among a program's own settings: only the history goes.
    #[test]
    fn a_cleared_history_leaves_the_screen_as_it_is() {
        let mut p = session_screen(6, 20);
        p.process(lines(20, "old").as_bytes());
        p.process(b"\x1b[2;5r\x1b[?6h\x1b[2;3Hhere\x1b[35m");
        let before = p.screen().clone();
        p.process(b"\x1b[3J");
        assert_eq!(p.screen().contents(), before.contents());
        assert_eq!(p.screen().cursor_position(), before.cursor_position());
        assert_eq!(p.screen().fgcolor(), Color::Idx(5));
        assert_eq!((region(p.screen()), origin_mode(p.screen())), ((1, 4), true));
        let mut view = p.screen().clone();
        view.set_scrollback(usize::MAX);
        assert_eq!(view.scrollback(), 0);
    }
}
