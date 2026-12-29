//! The core's own screen of a terminal, with its lines on the rows where the window's terminal has them, also at a new size (#750).
//!
//! The core answers where the cursor is from its screen, and what a program writes next goes there in the window's terminal. So the
//! cursor has to be on the row where xterm has it. When the width changes, xterm 6 joins the rows of a line that wrapped, or cuts it
//! into more. The older lines above the screen take that up, but where there are none or too few the cursor's row moves. vt100
//! does nothing of it. So the screen is printed again at the new size, as xterm's `Buffer.resize` and `BufferReflow.ts` leave it with
//! `windowsPty` set (windowsPty.ts), and a short history is kept for it. The shell's screen under a full-screen program gets every
//! size too, as in xterm with topAnchor.ts.
//!
//! The window sets `windowsPty` on Windows only. Without it xterm brings older lines back down when a terminal gets taller, which this
//! screen doesn't do, so on Linux and macOS the two can differ there. They aren't checked yet.
//!
//! What vt100 can't be told or doesn't tell can still put the cursor a row off at a new width:
//! - a typed line of several rows that had the cursor in it at a new width, and at the next width hasn't: xterm leaves its rows as
//!   they are but remembers that they are one line;
//! - a line that went on from the history onto the screen when Ctrl+L cleared the screen: vt100 still has the two joined;
//! - a line one cell short of the width before one that begins with a wide character: that reads like one line that wrapped.
//!
//! And from a few columns to very many, the short history can be too short.

use super::buffer::copy_after;
use vt100::{Cell, Color, Parser, Screen};

/// The rows of history a screen keeps, at 32 bytes a cell. xterm keeps ten thousand, but only few can matter: each line of the
/// history takes up a row of what the lines on the screen gain or lose. More of them make a new size slower: with 300, 183 columns
/// and every cell coloured it takes 11 ms, with 500 it is 18 ms.
const HISTORY: usize = 300;

/// vt100 keeps one more, for `ReflowScreen::count`: a cleared row that may still be there is then never read.
const KEPT: usize = HISTORY + 1;

/// The fewest columns a screen has, as in xterm.js (`MINIMUM_COLS`): a wide character takes two, and vt100 panics where there is only
/// one (#748). A terminal of one column is drawn on two in the window as well.
const MINIMUM_COLS: u16 = 2;

/// The core's own screen of one terminal.
pub(super) struct ReflowScreen {
    parser: Parser<ClearsHistory>,
    /// The rows of the shell's screen that went into the history under the full-screen program that runs now. As many come back when
    /// there is room again (`keepShellRows` in topAnchor.ts).
    went_under: usize,
}

impl ReflowScreen {
    pub fn new(rows: u16, cols: u16) -> Self {
        Self {
            parser: Parser::new_with_callbacks(rows, cols.max(MINIMUM_COLS), KEPT, ClearsHistory::default()),
            went_under: 0,
        }
    }

    pub fn screen(&self) -> &Screen {
        self.parser.screen()
    }

    /// An empty screen for this one's place, after a panic that may have left it half done. What the program set is taken over, since
    /// it says that only once: all of `Lines::print_state`, for a full-screen program and for the shell under it. The text and the
    /// history are lost, and the cursor is at the start until the program puts it somewhere.
    ///
    /// Nothing here can panic again, whatever the panic left of the text: vt100 keeps the rest apart from it. The copies of the old
    /// screen take a size, and sequences that only set a mode, a region or the cursor, and none of these looks a cell up.
    pub fn renewed(&self, rows: u16, cols: u16) -> Self {
        let mut renewed = Self::new(rows, cols);
        let cols = cols.max(MINIMUM_COLS);
        let mut old = self.screen().clone();
        old.set_size(rows, cols);
        let mut new = Parser::new(rows, cols, KEPT);
        let print_state = |new: &mut Parser, of: &Screen| {
            let empty = Lines {
                rows: vec![],
                base: 0,
                cursor: (0, 0),
                saved: saved_cursor(of, 0),
            };
            empty.print_state(new, of, region(of), rows, cols);
        };
        print_state(&mut new, &shell_of(&old));
        if old.alternate_screen() {
            new.process(b"\x1b[?47h");
            print_state(&mut new, &old);
        }
        std::mem::swap(renewed.parser.screen_mut(), new.screen_mut());
        renewed
    }

    /// Takes output. vt100 doesn't tell when a program starts or is left or the terminal is reset, so it is looked at where that
    /// can be.
    pub fn process(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let cleared = self.parser.callbacks().cleared > 0;
            // A mode is set by a sequence that ends in `h` and reset by one in `l`, the history is cleared by one in `J`, and the
            // terminal is reset by `ESC c`, which `DsrFilter` never cuts in two. A start of a program takes `mark` away, so what
            // comes before it is counted first.
            let ends = |at: usize| match bytes[at] {
                b'h' if at > 0 && cleared => Some(at),
                b'l' if self.went_under > 0 || cleared => Some(at + 1),
                b'J' => Some(at + 1),
                b'c' if at > 0 && bytes[at - 1] == 0x1b => Some(at + 1),
                _ => None,
            };
            let end = (0..bytes.len()).find_map(ends).unwrap_or(bytes.len());
            let (now, later) = bytes.split_at(end);
            self.mark();
            if self.screen().size().0 == 1 {
                now.iter().for_each(|&byte| self.process_on_one_row(byte));
            } else {
                self.parser.process(now);
            }
            self.count();
            if now.ends_with(b"\x1bc") {
                self.parser.callbacks_mut().cleared = 0;
            }
            if !self.screen().alternate_screen() {
                self.went_under = 0;
            }
            bytes = later;
        }
    }

    /// Takes output on a screen of one row, where vt100 panics as a line wraps (#748). A byte that can end a character which wraps
    /// gets a second row for it, and the first then goes into the history, as it does at the bottom of a taller screen.
    fn process_on_one_row(&mut self, byte: u8) {
        // The most columns vt100 takes for a character: the Khmer sign U+17D8. An emoji takes two.
        const WIDEST: u16 = 3;
        let screen = self.parser.screen();
        if byte < b' ' || screen.cursor_position().1 + WIDEST <= screen.size().1 {
            return self.parser.process(&[byte]);
        }
        self.set_rows(2);
        self.parser.process(&[byte]);
        // The second row was empty, so text at its start is a character that wrapped. Without any the cursor was only moved there.
        let screen = self.parser.screen_mut();
        let marked = screen.scrollback();
        screen.set_scrollback(0);
        let wrapped = screen.cursor_position().0 == 1 && screen.cell(1, 0).is_some_and(Cell::has_contents);
        screen.set_scrollback(marked);
        if wrapped {
            self.feed(b"\x1b[S");
        }
        self.set_rows(1);
    }

    /// Gives the screen a second row, or takes it away. vt100 moves a cursor that waits past the last column back onto it at any
    /// size, and only a character puts it there again: the one that stands there.
    fn set_rows(&mut self, rows: u16) {
        let screen = self.parser.screen_mut();
        let cols = screen.size().1;
        let waits = screen.cursor_position().1 >= cols;
        screen.set_size(rows, cols);
        if !waits {
            return;
        }
        let marked = screen.scrollback();
        screen.set_scrollback(0);
        let half = screen.cell(0, cols - 1).is_some_and(Cell::is_wide_continuation);
        let at = if half { cols - 2 } else { cols - 1 };
        let last = screen.cell(0, at).map(|cell| {
            let text = if cell.has_contents() { cell.contents() } else { " " };
            format!("\x1b[{}G{}{text}", at + 1, Look::of(cell).sequence())
        });
        let mut out = last.unwrap_or_default().into_bytes();
        out.extend(screen.attributes_formatted());
        screen.set_scrollback(marked);
        self.feed(&out);
    }

    /// Bytes of our own for the screen as it is. They never go to the live parser: it may be in the middle of an escape sequence.
    fn feed(&mut self, bytes: &[u8]) {
        let mut own = Parser::new(1, 1, 0);
        std::mem::swap(own.screen_mut(), self.parser.screen_mut());
        own.process(bytes);
        std::mem::swap(own.screen_mut(), self.parser.screen_mut());
    }

    /// Scrolls the shell's screen back to its newest cleared row. vt100 keeps what it is scrolled back to where it is while new rows
    /// come below, so afterwards `count` reads how many did.
    fn mark(&mut self) {
        let cleared = self.parser.callbacks().cleared;
        if cleared > 0 {
            let screen = self.parser.screen_mut();
            let newest = (history(screen) + 1).saturating_sub(cleared);
            screen.set_scrollback(newest);
        }
    }

    /// How many rows are cleared now, after output that began at `mark`. A full-screen program's screen has no history: 0.
    fn count(&mut self) {
        let screen = self.parser.screen_mut();
        // The marked row, and all that came after it.
        let from_mark = screen.scrollback();
        if from_mark > 0 {
            // At `KEPT` the marked row is gone or the oldest, which isn't read.
            let cleared = if from_mark == KEPT {
                0
            } else {
                history(screen) + 1 - from_mark
            };
            screen.set_scrollback(0);
            self.parser.callbacks_mut().cleared = cleared;
        }
    }

    /// Gives the screen its new size. Also when only the rows change: vt100 forgets which rows are one line at any resize.
    pub fn resize(&mut self, rows: u16, cols: u16) {
        let cols = cols.max(MINIMUM_COLS);
        let screen = self.parser.screen();
        let old = screen.size();
        if old == (rows, cols) {
            return;
        }
        // The regions are what vt100 makes of them, and so is a full-screen program's text: it loses its bottom rows and right
        // columns, as in xterm with topAnchor.ts.
        let mut sized = screen.clone();
        sized.set_size(rows, cols);
        let shell = shell_of(screen);
        let mut lines = Lines::read(&shell, self.parser.callbacks().cleared);
        let row = lines.cursor.0 - lines.base;
        lines.set_rows(usize::from(rows));
        if cols != old.1 {
            lines.set_cols(usize::from(rows), usize::from(old.1), usize::from(cols));
        }
        if screen.alternate_screen() {
            let went = self.went_under;
            self.went_under = lines.keep_rows(row, went, usize::from(old.0), usize::from(rows));
        }
        let mut new = lines.print(&shell, region(&shell_of(&sized)), rows, cols);
        if sized.alternate_screen() {
            // 47 switches screens and nothing else, and this one is still empty. The colours set now are there already, and
            // `Row::print` begins without any.
            let program = Lines::read(&sized, 0);
            program.print_rows(&mut new, b"\x1b[m\x1b[?47h", rows, cols);
            program.print_state(&mut new, &sized, region(&sized), rows, cols);
        }
        *self.parser.screen_mut() = new.screen().clone();
        self.parser.callbacks_mut().cleared = 0;
    }
}

/// The ordinary screen, also while a full-screen program is on the alternate one.
fn shell_of(screen: &Screen) -> Screen {
    copy_after(screen, b"\x1b[?47l").screen().clone()
}

/// vt100 leaves out `ESC[3J`, with which `clear` empties the history.
#[derive(Default)]
struct ClearsHistory {
    /// So many of the oldest rows in the history are cleared. vt100 can't drop them, and to print the rest again takes too long for
    /// a program that clears without end. So they are left out where the history is read.
    cleared: usize,
}

/// The rows in the history of the screen that is on. It ends up scrolled back to the oldest.
fn history(screen: &mut Screen) -> usize {
    screen.set_scrollback(usize::MAX);
    screen.scrollback()
}

impl vt100::Callbacks for ClearsHistory {
    fn unhandled_csi(&mut self, screen: &mut Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        if (i1, params, c) != (None, &[&[3]], 'J') || screen.alternate_screen() {
            return;
        }
        self.cleared = history(screen);
        // As `ReflowScreen::mark`, for what comes after.
        screen.set_scrollback(1);
    }
}

/// The scroll region's first and last row. vt100 doesn't tell it, but in origin mode a cursor sent to a corner stops at them.
fn region(screen: &Screen) -> (u16, u16) {
    let row_after = |bytes| copy_after(screen, bytes).screen().cursor_position().0;
    (row_after(b"\x1b[?6h"), row_after(b"\x1b[?6h\x1b[65535H"))
}

/// The place `ESC 7` kept, as in `Lines`, with `base` rows above the screen.
fn saved_cursor(screen: &Screen, base: usize) -> (usize, u16) {
    let (row, col) = copy_after(screen, b"\x1b8").screen().cursor_position();
    (base + usize::from(row), col)
}

fn origin_mode(screen: &Screen) -> bool {
    // A region that begins on the second row takes three.
    let (rows, cols) = screen.size();
    let mut screen = screen.clone();
    screen.set_size(rows.max(3), cols);
    copy_after(&screen, b"\x1b[2;3r\x1b[H").screen().cursor_position().0 == 1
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

/// A screen with the history above it, as xterm's `Buffer`. Rows and places count from the oldest row on.
struct Lines {
    rows: Vec<Row>,
    /// The first row on the screen.
    base: usize,
    cursor: (usize, u16),
    saved: (usize, u16),
}

impl Lines {
    /// Reads what `screen` shows, and the history without its `cleared` oldest rows.
    fn read(screen: &Screen, cleared: usize) -> Self {
        let (height, width) = screen.size();
        let mut view = screen.clone();
        view.set_scrollback(usize::MAX);
        let base = view.scrollback().saturating_sub(cleared).min(HISTORY);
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
        let (row, col) = screen.cursor_position();
        Self {
            rows,
            base,
            cursor: (base + usize::from(row), col),
            saved: saved_cursor(screen, base),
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

    /// `keepShellRows` of topAnchor.ts, after the new size: under a full-screen program rows come back as far as they went since it
    /// started. `row` is the cursor's before, `went` and the answer are the rows that are still gone.
    fn keep_rows(&mut self, row: usize, went: usize, old: usize, height: usize) -> usize {
        if height < old {
            return went + (row + 1).saturating_sub(height);
        }
        let below = height - 1 - (self.cursor.0 - self.base);
        let back = went.min(height - old).min(self.base).min(below);
        self.base -= back;
        self.rows.truncate(self.base + height);
        went - back
    }

    /// A new screen with these lines, printed from its start. `old` has everything that isn't text.
    fn print(&self, old: &Screen, region: (u16, u16), rows: u16, cols: u16) -> Parser {
        let mut new = Parser::new(rows, cols, KEPT);
        self.print_rows(&mut new, b"", rows, cols);
        self.print_state(&mut new, old, region, rows, cols);
        new
    }

    /// Prints the lines on `new`, whose screen is empty, after `before`. vt100 panics where a line wraps on a screen of one row
    /// (#748). So that one has two for it: the lines stop one row higher, and the second goes.
    fn print_rows(&self, new: &mut Parser, before: &[u8], rows: u16, cols: u16) {
        let mut out = before.to_vec();
        // What is older would only fall out of the history again.
        let kept = &self.rows[self.base.saturating_sub(HISTORY)..];
        for (at, row) in kept.iter().enumerate() {
            row.print(&mut out, usize::from(cols), kept.get(at + 1));
        }
        if rows > 1 {
            return new.process(&out);
        }
        out.extend(b"\r\n");
        new.screen_mut().set_size(2, cols);
        new.process(&out);
        new.screen_mut().set_size(rows, cols);
    }

    fn print_state(&self, new: &mut Parser, old: &Screen, (top, bottom): (u16, u16), rows: u16, cols: u16) {
        let mut out = Vec::new();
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
        new.process(&out);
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
        let mut p = ReflowScreen::new(size.1, size.0);
        p.process(text.as_bytes());
        let mut at = vec![p.screen().cursor_position().0];
        for &(cols, rows) in sizes {
            p.resize(rows, cols);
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
        // From the Sidebar Shell's width to a whole window's, where 200 rows were too few.
        let text = lines(500, &"x".repeat(216)) + "PS>";
        assert_eq!(rows((36, 49), &text, &[(220, 49), (36, 49)]), [48, 48, 48]);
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
        // One row or two columns, and back.
        let text = lines(1, &"x".repeat(100)) + "PS>";
        assert_eq!(rows((60, 14), &text, &[(60, 1), (60, 14)]), [2, 0, 0]);
        assert_eq!(rows((60, 14), &text, &[(2, 14), (60, 14)]), [2, 13, 2]);
        // What a clear leaves over in vt100's history isn't counted, and a reset ends that.
        let x = |count| lines(count, &"x".repeat(100));
        let clear = "\x1b[H\x1b[2J\x1b[3J";
        let text = x(8) + clear + &x(2) + "PS>";
        assert_eq!(rows((20, 6), &text, &[(60, 6), (20, 6)]), [5, 4, 5]);
        let text = x(3) + clear + "\x1bc" + &x(3) + "PS>";
        assert_eq!(rows((20, 6), &text, &[(60, 6), (20, 6)]), [5, 5, 5]);
    }

    /// Only the rows from before a `clear` are left out, also once vt100 has dropped them. The rows are xterm's, as above.
    #[test]
    fn a_clear_takes_no_later_row_from_the_history() {
        let clear = "\x1b[H\x1b[2J\x1b[3J";
        let (old, long) = (|count| lines(count, "old"), |count| lines(count, &"x".repeat(180)));
        // More after it than the history holds, and more than one of them.
        let text = old(119) + clear + &long(500) + "PS>";
        assert_eq!(rows((36, 40), &text, &[(183, 49)]), [39, 39]);
        let text = old(119) + clear + &long(20) + clear + &old(130) + clear + &long(500) + "PS>";
        assert_eq!(rows((36, 40), &text, &[(183, 49)]), [39, 39]);
        // Few, with a full-screen program among them.
        let program = "\x1b[?1049h\x1b[2Jhello all\x1b[?1049l";
        let text = old(119) + clear + &long(20) + program + &long(6) + "PS>";
        assert_eq!(rows((36, 40), &text, &[(183, 49), (36, 40)]), [39, 26, 39]);
    }

    /// #748: all that a program set holds on the screen after a fault, for it and for the shell under it. The fault is vt100's own,
    /// which has no room for the Khmer sign U+17D8 on two columns.
    #[test]
    fn the_screen_after_a_fault_has_what_the_program_set() {
        let mut p = ReflowScreen::new(8, 2);
        p.process(b"PS\x1b[?2004h\x1b[?25l\x1b[2;6r\x1b[32m\x1b[4;2H\x1b[?1049h");
        p.process(b"\x1b[3;5r\x1b[?6h\x1b[1;35m");
        assert!(crate::crash::contain(|| p.process("\u{17d8}".as_bytes())).is_err());
        for (rows, cols) in [(8, 2), (7, 30)] {
            let mut new = p.renewed(rows, cols);
            let screen = new.screen();
            assert_eq!((screen.size(), screen.contents()), ((rows, cols), String::new()));
            assert!(screen.alternate_screen() && screen.bracketed_paste() && screen.hide_cursor());
            assert_eq!((region(screen), origin_mode(screen)), ((2, 4), true));
            assert_eq!(screen.cursor_position(), (2, 0));
            new.process(b"X");
            let x = new.screen().cell(2, 0).unwrap();
            assert_eq!((x.contents(), x.bold(), x.fgcolor()), ("X", true, Color::Idx(5)));
            // The shell gets its own back, and the place where it was left.
            new.process(b"\x1b[?1049lS");
            assert_eq!((region(new.screen()), origin_mode(new.screen())), ((1, 5), false));
            let s = new.screen().cell(3, 1).unwrap();
            assert_eq!((s.contents(), s.bold(), s.fgcolor()), ("S", false, Color::Idx(2)));
        }
        assert_eq!(p.renewed(1, 1).screen().size(), (1, 2));
    }

    /// A terminal that was cleared goes on as one that never had the older lines.
    #[test]
    fn after_a_clear_it_is_as_if_nothing_came_before() {
        let program = "\x1b[?1049h\x1b[2J\x1b[Hhello all\r\n\x1b[?1049l";
        for old in [40, 41, 120, HISTORY, HISTORY + 39, HISTORY * 2] {
            // So many rows, the 39 on the screen above the prompt among them.
            for new in [0, 1, 60, HISTORY, HISTORY + 38, HISTORY + 39, HISTORY + 40, HISTORY * 2] {
                let text = lines(new % 6, "hello") + program + &lines(new / 6, &"漢".repeat(60)) + "PS>";
                for clears in ["\x1b[3J", "\x1b[3Jhello\r\n\x1b[H\x1b[2J\x1b[3J"] {
                    let mut p = ReflowScreen::new(40, 20);
                    p.process((lines(old, "old") + "\x1b[H\x1b[2J" + clears).as_bytes());
                    let mut fresh = ReflowScreen::new(40, 20);
                    // In one piece, and in many.
                    p.process(text.as_bytes());
                    for piece in text.as_bytes().chunks(5) {
                        fresh.process(piece);
                    }
                    for (rows, cols) in [(40, 120), (6, 120), (9, 30), (40, 100)] {
                        p.resize(rows, cols);
                        fresh.resize(rows, cols);
                        let (is, want) = (p.screen(), fresh.screen());
                        let name = format!("{old} rows, {clears:?}, {new} lines, {cols}x{rows}");
                        assert_eq!(is.cursor_position(), want.cursor_position(), "{name}");
                        assert!(is.contents() == want.contents(), "{name}");
                    }
                }
            }
        }
    }

    /// A red line, a blue bar without text, a saved green cursor and a prompt in bold with a sequence that isn't whole yet.
    fn dressed() -> ReflowScreen {
        let mut p = ReflowScreen::new(8, 10);
        p.process("\x1b[31mred漢red漢red\x1b[m\r\n\x1b[44m\x1b[K\x1b[m\r\nsa\x1b[32m\x1b7\x1b[mved\r\n".as_bytes());
        p.process(b"\x1b[?2004h\x1b[?25l\x1b[1mPS>\x1b[3");
        p
    }

    #[test]
    fn a_new_width_keeps_the_text_and_what_the_program_set() {
        let mut p = dressed();
        for cols in [30, 7, 30] {
            p.resize(8, cols);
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

    /// Both screens are printed again, each with its own region, origin mode, colours and saved cursor.
    #[test]
    fn a_new_size_keeps_a_full_screen_programs_screen_and_the_shells() {
        let mut p = dressed();
        p.process(b"m\x1b[?1049h\x1b[2J\x1b[H\x1b[45mtop bar---\x1b[m\r\nbody\x1b[8;1Hbottom");
        p.process(b"\x1b[3;6r\x1b[?6h\x1b[2;3H\x1b7\x1b[33m\x1b[3;4H\x1b[?25h\x1b[?1003h\x1b[3");
        p.resize(7, 6);
        p.resize(8, 30);
        assert_eq!(p.screen().contents(), "top ba\nbody");
        assert_eq!(p.screen().cell(0, 5).unwrap().bgcolor(), Color::Idx(5));
        assert_eq!((region(p.screen()), origin_mode(p.screen())), ((2, 5), true));
        assert_eq!(p.screen().cursor_position(), (4, 3));
        assert_eq!(p.screen().mouse_protocol_mode(), vt100::MouseProtocolMode::AnyMotion);
        p.process(b"6mX\x1b8S");
        let (x, s) = (p.screen().cell(4, 3).unwrap(), p.screen().cell(3, 2).unwrap());
        assert_eq!((x.contents(), x.fgcolor()), ("X", Color::Idx(6)));
        assert_eq!((s.contents(), s.fgcolor()), ("S", Color::Default));
        p.process(b"\x1b[?1049l");
        assert_eq!(p.screen().contents(), "red漢red漢red\n\nsaved\nPS>");
        assert_eq!((region(p.screen()), origin_mode(p.screen())), ((0, 7), false));
        assert_eq!(p.screen().cursor_position(), (3, 3));
    }

    /// Its first row too, whatever colours are set as the size changes.
    #[test]
    fn a_new_size_keeps_a_full_screen_programs_plain_top_row_plain() {
        let mut p = ReflowScreen::new(8, 40);
        p.process(b"PS> vim\r\n\x1b[?1049h\x1b[2J\x1b[Hplain top\r\nsecond\x1b[41;1m");
        for (rows, cols) in [(9, 40), (9, 50)] {
            p.resize(rows, cols);
            // Also what a window made anew draws.
            let mut redrawn = Parser::new(rows, cols, 0);
            redrawn.process(&super::super::buffer::snapshot(p.screen()));
            for screen in [p.screen(), redrawn.screen()] {
                for row in 0..2 {
                    let plain = |col| Look::of(screen.cell(row, col).unwrap()) == Look::default();
                    assert!((0..cols).all(plain), "{cols}x{rows}, row {row}");
                }
                assert!(screen.contents().starts_with("plain top\nsecond"));
                assert_eq!((screen.bgcolor(), screen.bold()), (Color::Idx(1), true));
            }
        }
    }

    /// #748: vt100 panics when a wide character it cut in half is written over.
    #[test]
    fn a_narrower_screen_never_holds_half_a_character() {
        for enter in ["", "\x1b[?1049h漢漢漢漢漢\r\n"] {
            for cols in 1..10 {
                let mut p = dressed();
                p.process(format!("m{enter}").as_bytes());
                p.resize(8, cols);
                for row in 1..=8 {
                    p.process(format!("\x1b[{row};{cols}Hx\x1b[{row};1H{}", "y".repeat(usize::from(cols))).as_bytes());
                }
            }
        }
    }

    /// `clear` among a program's own settings: only the history goes. Few rows are left out, and many are really gone.
    #[test]
    fn a_cleared_history_leaves_the_screen_as_it_is() {
        for old in [20, 150] {
            let mut p = ReflowScreen::new(6, 20);
            p.process(lines(old, "old").as_bytes());
            p.process(b"\x1b[2;5r\x1b[?6h\x1b[2;3Hhere\x1b[35m");
            let before = p.screen().clone();
            p.process(b"\x1b[3J");
            assert_eq!(p.screen().contents(), before.contents());
            assert_eq!(p.screen().cursor_position(), before.cursor_position());
            assert_eq!(p.screen().fgcolor(), Color::Idx(5));
            assert_eq!((region(p.screen()), origin_mode(p.screen())), ((1, 4), true));
            assert_eq!(Lines::read(p.screen(), p.parser.callbacks().cleared).base, 0);
        }
    }

    /// After a full row the cursor waits, and the next character begins a new one, as in xterm.
    #[test]
    fn a_cleared_history_leaves_the_cursor_waiting_past_the_last_column() {
        for old in [0, 20, 150, HISTORY * 2] {
            for erased in ["", "\x1b[2K"] {
                let mut p = ReflowScreen::new(6, 20);
                p.process((lines(old, "old") + "\x1b[H" + &"x".repeat(20) + erased).as_bytes());
                p.process(b"\x1b[3Jy");
                assert_eq!(p.screen().cursor_position(), (1, 1), "{old} rows, {erased:?}");
                assert_eq!(p.screen().cell(1, 0).unwrap().contents(), "y");
            }
        }
    }

    /// #748: `漢` in the last two columns, a narrower terminal, and then an erase or a character over what the edge cut.
    #[test]
    fn a_wide_character_the_edge_cut_can_be_erased_and_written_over() {
        for text in ["漢", "👩‍👧", "🙂"] {
            for over in ["\x1b[K", "\x1b[2K", "x", "漢", "\x1b[P", "\x1b[@", "\x1b[X", "\u{301}"] {
                for rows in [4, 1] {
                    let mut p = ReflowScreen::new(rows, 10);
                    p.process(format!("\x1b[9G{text}").as_bytes());
                    p.resize(rows, 9);
                    for col in [9, 8] {
                        p.process(format!("\x1b[{col}G{over}").as_bytes());
                    }
                    p.resize(rows, 10);
                    p.process(over.as_bytes());
                }
            }
        }
    }

    /// #748: vt100 itself panics here. The older rows are one line still, also at the next width.
    #[test]
    fn a_line_wraps_on_a_screen_of_one_row() {
        let mut p = ReflowScreen::new(1, 10);
        p.process("\x1b[32m0123456789".as_bytes());
        assert_eq!(p.screen().cursor_position(), (0, 10));
        // What comes in between moves nothing, and the full row can be written over.
        p.process(b"\x1b[1m\x1b[B");
        assert_eq!(p.screen().cursor_position(), (0, 10));
        assert_eq!(p.screen().contents(), "0123456789");
        p.process("ab".as_bytes());
        assert_eq!(
            (p.screen().contents(), p.screen().cursor_position()),
            ("ab".into(), (0, 2))
        );
        assert!(p.screen().cell(0, 0).unwrap().bold());
        p.process("\r01234567漢\r\n0123456789\rx".as_bytes());
        assert_eq!(p.screen().contents(), "x123456789");
        // A wide character with one column left goes to the next row whole.
        p.process("\r\n012345678漢".as_bytes());
        assert_eq!(
            (p.screen().contents(), p.screen().cursor_position()),
            ("漢".into(), (0, 2))
        );
        let lines = Lines::read(p.screen(), 0);
        let rows: Vec<_> = lines.rows.iter().map(|row| (row.len(), row.wrapped)).collect();
        assert_eq!(rows, [(10, true), (10, false), (10, false), (9, true), (2, false)]);
        assert_eq!(lines.rows[0].cells[9].fgcolor(), Color::Idx(2));
    }

    /// The window's terminal is never narrower than two columns (`MINIMUM_COLS` in xterm.js), so neither is this one.
    #[test]
    fn a_terminal_of_one_column_is_drawn_on_two() {
        for rows in [1, 3] {
            let mut p = ReflowScreen::new(rows, 1);
            p.process("ab漢c\u{301}".as_bytes());
            assert_eq!(p.screen().size(), (rows, 2));
            assert_eq!(p.screen().cursor_position(), (rows - 1, 1));
            assert_eq!(p.screen().cell(rows - 1, 0).unwrap().contents(), "c\u{301}");
            p.resize(rows, 10);
            p.resize(rows, 1);
            assert_eq!(p.screen().size(), (rows, 2));
        }
    }

    fn random_from(mut seed: u64) -> impl FnMut(u64) -> u64 {
        move |below| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) % below
        }
    }

    /// Everything one row shows and has shown is what the last row of a taller terminal of that width shows.
    #[test]
    fn one_row_is_the_last_row_of_a_taller_terminal() {
        let words = ["漢", "a", "bc", "e\u{301}", "👩‍👧", "\x1b[41m", "\x1b[m", "\r\n", "\r"];
        for seed in 1..200 {
            let mut random = random_from(seed);
            let cols = 2 + random(9) as u16;
            let (mut one, mut tall) = (ReflowScreen::new(1, cols), ReflowScreen::new(40, cols));
            for at in 0..60 {
                let word = words[random(9) as usize].as_bytes();
                one.process(word);
                tall.process(word);
                let (is, want) = (Lines::read(one.screen(), 0), Lines::read(tall.screen(), 0));
                let name = format!("seed {seed}, word {at}, {cols} columns");
                assert_eq!(is.cursor, want.cursor, "{name}");
                for (row, want) in is.rows.iter().zip(&want.rows) {
                    assert!(row.cells == want.cells && row.wrapped == want.wrapped, "{name}");
                }
            }
        }
    }

    /// No output may panic at any size (#748). `SEEDS` tries more than the few of a normal run.
    #[test]
    fn no_size_panics() {
        const PIECES: [&str; 41] = [
            "漢字",
            "\u{17d8}",
            "ab ",
            "e\u{301}",
            "👩‍👧",
            "🙂",
            "\u{301}",
            "\t",
            "\r",
            "\n",
            "\x08",
            "\r\n",
            "\x1b[3J",
            "\x1b[2J",
            "\x1b[J",
            "\x1b[1J",
            "\x1b[K",
            "\x1b[1K",
            "\x1b[2K",
            "\x1b7",
            "\x1b8",
            "\x1bM",
            "\x1b[?1049h",
            "\x1b[?1049l",
            "\x1b[?47h",
            "\x1b[?47l",
            "\x1b[?6h",
            "\x1b[?6l",
            "\x1b[44m",
            "\x1b[m",
            "\x1bc",
            // With numbers of its own.
            "r",
            "H",
            "G",
            "@",
            "P",
            "X",
            "L",
            "M",
            "S",
            "T",
        ];
        let seeds = std::env::var("SEEDS").map_or(300, |seeds| seeds.parse().unwrap());
        for seed in 1..=seeds {
            let steps = std::cell::Cell::new(0);
            let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let mut random = random_from(seed);
                // One run in three has no fewer columns than the widest character.
                let least = if seed % 3 == 0 { 3 } else { 1 };
                let mut size = |most: u64| if random(2) == 0 { random(4) } else { random(most) } as u16;
                let mut p = ReflowScreen::new(1 + size(40), least + size(60));
                for step in 0..60 {
                    steps.set(step);
                    let mut text = String::new();
                    for _ in 0..random(40) {
                        match PIECES[random(41) as usize] {
                            // Three columns wide, which no screen of two can take (`no_character_panics`).
                            "\u{17d8}" if least < 3 => {}
                            end if end.len() == 1 && end >= "@" => {
                                text += &format!("\x1b[{};{}{end}", random(12), random(12));
                            }
                            piece => text += &piece.repeat(1 + random(12) as usize),
                        }
                    }
                    // Cut anywhere, as a read of the pty is.
                    let (one, two) = text.as_bytes().split_at(random(1 + text.len() as u64) as usize);
                    p.process(one);
                    if random(3) == 0 {
                        let mut size = |most: u64| if random(2) == 0 { random(4) } else { random(most) } as u16;
                        let (rows, cols) = (1 + size(40), least + size(120));
                        p.resize(rows, cols);
                        assert_eq!(p.screen().size(), (rows, cols.max(2)));
                    }
                    p.process(two);
                    // What reads the screen.
                    let _ = super::super::buffer::peek_rows(p.screen(), 100);
                    let mut redrawn = ReflowScreen::new(p.screen().size().0, p.screen().size().1);
                    redrawn.process(&super::super::buffer::snapshot(p.screen()));
                }
            }));
            assert!(run.is_ok(), "seed {seed}, step {}", steps.get());
        }
    }

    /// The Khmer sign takes three columns, so in a full-screen program's row that is cut to four it no longer fits behind another
    /// wide character, and the row it is printed on again wraps.
    #[test]
    fn a_full_screen_program_is_cut_to_one_row() {
        for (text, left) in [("漢\u{17d8}", "\u{17d8}"), ("漢字漢字", "漢字"), ("ab", "ab")] {
            let mut p = ReflowScreen::new(3, 8);
            p.process(b"shell\x1b[?1049h\x1b[H");
            p.process(text.as_bytes());
            p.resize(1, 4);
            assert_eq!(p.screen().size(), (1, 4));
            assert_eq!(p.screen().contents(), left);
            assert_eq!(p.screen().cursor_position().0, 0);
            p.process(b"\x1b[H\x1b[Kx\x1b[?1049l");
            assert_eq!(p.screen().contents(), "shel");
        }
    }

    /// Every character of the first two planes, at the edge and over the ones before it; the others have only ideographs, tags and
    /// private ones. But for one: vt100 takes three columns for the Khmer sign U+17D8, and panics where there are only two, as it is
    /// printed and as the screen is printed again at such a size. That is caught (`Output::on_screen`), not avoided.
    #[test]
    fn no_character_panics() {
        for (rows, cols) in [(1, 2), (1, 3), (3, 5)] {
            let mut p = ReflowScreen::new(rows, cols);
            for char in ('\0'..='\u{1ffff}').filter(|&char| cols > 2 || char != '\u{17d8}') {
                p.process(char.encode_utf8(&mut [0; 4]).as_bytes());
                if u32::from(char) % 7 == 0 {
                    p.process(b"\x1b[2D");
                }
            }
        }
    }
}
