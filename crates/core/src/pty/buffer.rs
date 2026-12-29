use super::reflow;
use stackade_protocol::api::Resize;
use std::collections::VecDeque;

/// Bytes of raw output kept per session for replay (roughly 10k+ lines).
pub const SCROLLBACK_BYTES: usize = 8 * 1024 * 1024;
/// Send output in frames of at most this size; also the "flush now" threshold.
pub const FLUSH_BYTES: usize = 64 * 1024;
/// Stop reading the pty when an attached client is this far behind.
pub const MAX_UNACKED: u64 = 1024 * 1024;

/// The last rendered rows, without formatting, trailing spaces or blank rows at the bottom.
pub(super) fn peek_rows(screen: &vt100::Screen, lines: usize) -> Vec<String> {
    let mut rows: Vec<String> = screen
        .rows(0, screen.size().1)
        .map(|row| row.trim_end_matches(' ').to_string())
        .collect();
    while rows.last().is_some_and(String::is_empty) {
        rows.pop();
    }
    rows.split_off(rows.len().saturating_sub(lines.clamp(1, 100)))
}

/// A copy of `screen` that has taken `bytes`. Bytes of our own never go to the live parser: it may be in the middle of an
/// escape sequence.
pub(super) fn copy_after(screen: &vt100::Screen, bytes: &[u8]) -> vt100::Parser {
    let mut copy = vt100::Parser::new(1, 1, 0);
    *copy.screen_mut() = screen.clone();
    copy.process(bytes);
    copy
}

/// The bytes that redraw a freshly reset terminal as `screen` stands. While a program is on the alternate screen, the
/// ordinary one comes first, so that the program takes its drawing with it as it leaves (#740).
pub(super) fn snapshot(screen: &vt100::Screen) -> Vec<u8> {
    if !screen.alternate_screen() {
        return screen.state_formatted();
    }
    // vt100 shows only the active screen, so a copy leaves the alternate one. 1049 and not 47, since it puts the cursor
    // where the terminal goes back to: the saved place.
    let ordinary = copy_after(screen, b"\x1b[?1049l");
    let mut bytes = ordinary.screen().contents_formatted();
    // The colours set now are the program's own, and the terminal would save them with the cursor.
    bytes.extend(b"\x1b[m\x1b[?1049h");
    bytes.extend(screen.state_formatted());
    bytes
}

/// Gives `screen` its new size. vt100 takes lost rows from the bottom alone, and the prompt with them; xterm takes those
/// below the cursor, then the top ones, so the ordinary screen moves up first. The alternate one doesn't: topAnchor.ts has
/// xterm take that one's rows from the bottom too. A new width moves the ordinary screen's lines as well, which reflow.rs does
/// while no full-screen program runs.
pub(super) fn resize_screen(screen: &mut vt100::Screen, rows: u16, cols: u16) {
    if !screen.alternate_screen() {
        return reflow::resize(screen, rows, cols);
    }
    let old_rows = screen.size().0;
    if rows < old_rows {
        // The width first: the move clamps a cursor waiting past the last column, which may be a column by now.
        screen.set_size(old_rows, cols);
        keep_cursor_row(screen, rows);
    }
    screen.set_size(rows, cols);
}

/// Moves the ordinary screen's text, cursor and saved cursor up until the cursor's row fits in `rows`; all else stays.
fn keep_cursor_row(screen: &mut vt100::Screen, rows: u16) {
    // 47 switches screens and nothing else.
    let mut ordinary = copy_after(screen, b"\x1b[?47l");
    let (row, col) = ordinary.screen().cursor_position();
    let lost = (row + 1).saturating_sub(rows);
    if lost == 0 {
        return;
    }
    let (top, bottom) = reflow::region(ordinary.screen());
    let origin = reflow::origin_mode(ordinary.screen());
    // The region off and the text up; the saved cursor taken, moved and saved again; then region, mode, cursor and colours.
    let mut bytes = format!(
        "\x1b[r\x1b[{lost}S\x1b8\x1b[{lost}A\x1b7\x1b[{};{}r",
        top + 1,
        bottom + 1
    );
    bytes += if origin { "\x1b[?6h" } else { "\x1b[?6l" };
    let row = (row - lost).saturating_sub(if origin { top } else { 0 });
    bytes += &format!("\x1b[{};{}H", row + 1, col + 1);
    let mut bytes = bytes.into_bytes();
    bytes.extend(screen.attributes_formatted());
    if screen.alternate_screen() {
        bytes.extend(b"\x1b[?47h");
    }
    ordinary.process(&bytes);
    std::mem::swap(screen, ordinary.screen_mut());
}

/// A ring of output bytes addressed by absolute byte offset ("seq").
/// Old bytes fall off the front once `cap` is exceeded.
///
/// It also keeps the size the terminal had for each byte (#745): a program places its text by row and column for that
/// size, so a terminal made anew has to have it while it draws those bytes.
pub struct OutputBuffer {
    data: VecDeque<u8>,
    start: u64,
    cap: usize,
    /// Each size with the offset it holds from, in order, no two alike side by side and two at most of one offset
    /// (`resized`). The first holds at `start`.
    sizes: VecDeque<(u64, Resize)>,
}

impl OutputBuffer {
    pub fn new(cap: usize, size: Resize) -> Self {
        Self {
            data: VecDeque::new(),
            start: 0,
            cap,
            sizes: VecDeque::from([(0, size)]),
        }
    }
    pub fn start(&self) -> u64 {
        self.start
    }
    pub fn end(&self) -> u64 {
        self.start + self.data.len() as u64
    }
    pub fn push(&mut self, bytes: &[u8]) {
        self.data.extend(bytes);
        let excess = self.data.len().saturating_sub(self.cap);
        if excess > 0 {
            self.data.drain(..excess);
            self.start += excess as u64;
            self.drop_old_sizes();
        }
    }
    /// The terminal has `size` from offset `at` on. Of the sizes with no output between them, two at most are kept: the last,
    /// and before it the shortest, when that is shorter than the last and than the size before them all.
    ///
    /// The shortest, since a terminal that loses rows and gets them again isn't the one it was (#751): the prompt stays where
    /// the shorter one had it, in ConPTY and in xterm. A size that was only narrower isn't kept: wider again, the lines are what
    /// they were, but for a line being typed, which xterm leaves cut (#615) and a terminal made anew draws whole.
    pub fn resized(&mut self, at: u64, size: Resize) {
        // Two resizes at once can be told out of order, so a place never goes back.
        let at = self.sizes.back().map_or(at, |&(last, _)| at.max(last));
        let mut shortest = size;
        while let Some((_, kept)) = self.sizes.pop_back_if(|(last, _)| *last == at) {
            if kept.rows <= shortest.rows {
                shortest = kept;
            }
        }
        let before = self.sizes.back().map_or(u16::MAX, |(_, before)| before.rows);
        if shortest.rows < size.rows.min(before) {
            self.sizes.push_back((at, shortest));
        }
        if self.sizes.back().is_none_or(|&(_, last)| last != size) {
            self.sizes.push_back((at, size));
        }
        self.drop_old_sizes();
    }
    /// Drops the sizes that only output from before `start` had, and a shortest one right at `start`: what is replayed from
    /// there starts in an empty terminal, which loses nothing.
    fn drop_old_sizes(&mut self) {
        while self.sizes.get(1).is_some_and(|&(at, _)| at <= self.start) {
            self.sizes.pop_front();
        }
    }
    /// The sizes a terminal takes before it draws the output from offset `from` on: the size that output is written for, until
    /// the next change, and before it the shortest one, where `resized` kept one for that very place.
    pub fn sizes_at(&self, from: u64) -> Vec<Resize> {
        let last = self.next_size(from).saturating_sub(1);
        let first = match last.checked_sub(1) {
            Some(before) if self.sizes[before].0 == from => before,
            _ => last,
        };
        self.sizes.range(first..=last).map(|&(_, size)| size).collect()
    }
    /// The place in `sizes` of the first one that holds from after `from`.
    fn next_size(&self, from: u64) -> usize {
        self.sizes.partition_point(|&(at, _)| at <= from)
    }
    /// `read_from`, stopped where the size changed, with the sizes a terminal takes before it (`sizes_at`).
    pub fn read_sized(&self, from: u64, max: usize) -> Option<(Vec<u8>, Vec<Resize>)> {
        let max = self.sizes.get(self.next_size(from)).map_or(max, |&(at, _)| {
            max.min(usize::try_from(at - from).unwrap_or(usize::MAX))
        });
        Some((self.read_from(from, max)?, self.sizes_at(from)))
    }
    pub fn read_from(&self, from: u64, max: usize) -> Option<Vec<u8>> {
        if from < self.start {
            return None;
        }
        let offset = ((from - self.start) as usize).min(self.data.len());
        let len = max.min(self.data.len() - offset);
        Some(self.data.range(offset..offset + len).copied().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peek_returns_the_last_rows_of_a_tui_redraw() {
        let mut parser = vt100::Parser::new(5, 20, 0);
        parser.process(b"a\r\nb\r\n\x1b[1;1Hz");
        assert_eq!(peek_rows(parser.screen(), 30), ["z", "b"]);
    }

    #[test]
    fn peek_clamps_lines() {
        let mut parser = vt100::Parser::new(110, 20, 0);
        let rows: Vec<String> = (0..105).map(|i| format!("row {i}")).collect();
        parser.process(rows.join("\r\n").as_bytes());
        assert_eq!(peek_rows(parser.screen(), 0), rows[104..]);
        assert_eq!(peek_rows(parser.screen(), 1), rows[104..]);
        assert_eq!(peek_rows(parser.screen(), 30), rows[75..]);
        assert_eq!(peek_rows(parser.screen(), 100), rows[5..]);
        assert_eq!(peek_rows(parser.screen(), usize::MAX), rows[5..]);
    }

    #[test]
    fn peek_trims_trailing_spaces_and_preserves_inner_blank_rows() {
        let mut parser = vt100::Parser::new(8, 20, 0);
        parser.process(b"old\r\n  \x1b[31mred\x1b[0m   \r\n   \r\nlast   \r\n   ");
        assert_eq!(peek_rows(parser.screen(), 3), ["  red", "", "last"]);
    }

    #[test]
    fn peek_blank_screen_has_no_rows() {
        let parser = vt100::Parser::new(5, 20, 0);
        assert!(peek_rows(parser.screen(), 30).is_empty());
    }

    const fn size(cols: u16, rows: u16) -> Resize {
        Resize { cols, rows }
    }

    /// Everything the ring holds, as a replay takes it: each piece with the sizes a terminal takes before it.
    fn replay(b: &OutputBuffer, max: usize) -> Vec<(String, Vec<Resize>)> {
        let (mut at, mut all) = (b.start(), vec![]);
        while at < b.end() {
            let (bytes, sizes) = b.read_sized(at, max).unwrap();
            at += bytes.len() as u64;
            all.push((String::from_utf8(bytes).unwrap(), sizes));
        }
        all
    }

    /// `replay` where each piece has one size, the one it was written for.
    fn pieces(b: &OutputBuffer, max: usize) -> Vec<(String, Resize)> {
        let one = |(text, sizes): (String, Vec<Resize>)| {
            assert_eq!(sizes.len(), 1, "{text}: {sizes:?}");
            (text, sizes[0])
        };
        replay(b, max).into_iter().map(one).collect()
    }

    /// #751: a terminal made shorter and taller again isn't the one it was. xterm and ConPTY keep the prompt where the shorter
    /// one had it, so a terminal made anew has to be that short too, or the next output goes over older lines.
    #[test]
    fn the_shortest_of_the_sizes_between_two_outputs_is_told_before_the_last() {
        let after = |sizes: &[Resize]| {
            let mut b = OutputBuffer::new(100, size(100, 30));
            b.push(b"one");
            for &size in sizes {
                b.resized(3, size);
            }
            b.push(b"two");
            assert!(b.sizes.len() <= 3, "{:?}", b.sizes);
            assert_eq!(b.read_sized(0, 100).unwrap(), (b"one".to_vec(), vec![size(100, 30)]));
            // From inside the piece it is of one size, as it was before.
            let last = sizes[sizes.len() - 1];
            assert_eq!(b.read_sized(4, 100).unwrap(), (b"wo".to_vec(), vec![last]));
            b.sizes_at(3)
        };
        let back = [size(100, 9), size(100, 30)];
        assert_eq!(after(&back), back);
        // With its own width, wherever it came, and whatever came between.
        let drag = [size(90, 20), size(80, 12), size(70, 25), size(100, 26)];
        assert_eq!(after(&drag), [size(80, 12), size(100, 26)]);
        assert_eq!(
            after(&[size(100, 9), size(100, 30), size(100, 14), size(100, 30)]),
            back
        );
        let steps: Vec<_> = (9..30).rev().chain(10..=30).map(|rows| size(100, rows)).collect();
        assert_eq!(after(&steps.repeat(20)), back);
        // The last may be the shortest itself, and one that isn't shorter than the size before them changed nothing.
        assert_eq!(after(&[size(100, 40), size(100, 9)]), [size(100, 9)]);
        assert_eq!(after(&[size(100, 50), size(100, 35), size(100, 40)]), [size(100, 40)]);
        assert_eq!(
            after(&[size(100, 50), size(100, 35), size(100, 20), size(100, 40)]),
            [size(100, 20), size(100, 40)]
        );
    }

    /// The oldest output the ring holds is drawn in an empty terminal, which has no rows to lose.
    #[test]
    fn a_shorter_size_at_the_rings_start_is_not_told() {
        let mut b = OutputBuffer::new(4, size(80, 24));
        b.resized(0, size(80, 9));
        b.resized(0, size(80, 30));
        assert_eq!(b.sizes_at(0), [size(80, 30)]);
        b.push(b"abcd");
        b.resized(4, size(80, 9));
        b.resized(4, size(80, 24));
        assert_eq!(b.sizes_at(4), [size(80, 9), size(80, 24)]);
        b.push(b"ef");
        let two = vec![size(80, 9), size(80, 24)];
        assert_eq!(replay(&b, 100), [("cd".into(), vec![size(80, 30)]), ("ef".into(), two)]);
        // The output before them is gone, one byte at a time.
        b.push(b"g");
        assert_eq!(b.sizes.len(), 3);
        b.push(b"h");
        assert_eq!(pieces(&b, 100), [("efgh".into(), size(80, 24))]);
        assert_eq!(b.sizes.len(), 1);
        // The size before `start` still counts for what comes at the end.
        b.resized(8, size(80, 9));
        b.resized(8, size(80, 24));
        assert_eq!(b.sizes_at(8), [size(80, 9), size(80, 24)]);
    }

    #[test]
    fn a_replay_is_cut_where_the_size_changed() {
        let mut b = OutputBuffer::new(100, size(80, 24));
        b.push(b"small");
        b.resized(5, size(120, 36));
        b.push(b"large");
        let whole = [("small".into(), size(80, 24)), ("large".into(), size(120, 36))];
        assert_eq!(pieces(&b, 100), whole);
        // From inside a piece, and at its end, where nothing is left to read.
        assert_eq!(b.read_sized(2, 2).unwrap(), (b"al".to_vec(), vec![size(80, 24)]));
        assert_eq!(b.read_sized(7, 100).unwrap(), (b"rge".to_vec(), vec![size(120, 36)]));
        assert_eq!(b.read_sized(10, 100).unwrap(), (vec![], vec![size(120, 36)]));
        // Plain reads don't stop there: live output is never cut.
        assert_eq!(b.read_from(0, 100).unwrap(), b"smalllarge");
    }

    #[test]
    fn a_ring_that_was_never_resized_is_read_whole_at_the_size_it_started_with() {
        let mut b = OutputBuffer::new(100, size(80, 24));
        b.push(b"one");
        b.resized(3, size(80, 24));
        b.push(b"two");
        assert_eq!(pieces(&b, 100), [("onetwo".into(), size(80, 24))]);
    }

    #[test]
    fn sizes_that_changed_with_no_output_between_them_are_one() {
        let mut b = OutputBuffer::new(100, size(80, 24));
        b.push(b"one");
        for cols in 81..=500 {
            b.resized(3, size(cols, 24));
        }
        b.push(b"two");
        assert_eq!(
            pieces(&b, 100),
            [("one".into(), size(80, 24)), ("two".into(), size(500, 24))]
        );
        assert_eq!(b.sizes.len(), 2);
        // A drag that never got shorter and comes back to where it began changed nothing.
        b.resized(6, size(90, 24));
        b.resized(6, size(500, 24));
        b.push(b"three");
        assert_eq!(b.sizes.len(), 2);
        assert_eq!(pieces(&b, 100)[1], ("twothree".into(), size(500, 24)));
    }

    /// Two resizes at once may be told out of order: a place never goes back.
    #[test]
    fn a_size_told_late_joins_the_last_one() {
        let mut b = OutputBuffer::new(100, size(80, 24));
        b.push(b"one");
        b.resized(3, size(90, 24));
        b.resized(1, size(100, 24));
        b.push(b"two");
        assert_eq!(
            pieces(&b, 100),
            [("one".into(), size(80, 24)), ("two".into(), size(100, 24))]
        );
    }

    #[test]
    fn the_size_at_the_rings_start_outlives_the_output_it_changed_in() {
        let mut b = OutputBuffer::new(4, size(80, 24));
        b.push(b"ab");
        b.resized(2, size(90, 24));
        b.push(b"cd");
        b.resized(4, size(100, 24));
        b.push(b"e");
        // `a` is gone, `b` is still of the first size.
        assert_eq!(
            pieces(&b, 100),
            [
                ("b".into(), size(80, 24)),
                ("cd".into(), size(90, 24)),
                ("e".into(), size(100, 24))
            ]
        );
        b.push(b"fgh");
        assert_eq!(pieces(&b, 100), [("efgh".into(), size(100, 24))]);
        assert_eq!(b.sizes.len(), 1, "the sizes of output that is gone are dropped");
        assert!(b.read_sized(3, 100).is_none());
        // A size whose place has fallen off by the time it is told is the size of what is left.
        b.push(b"ijklmnop");
        b.resized(5, size(70, 24));
        assert_eq!(pieces(&b, 100), [("mnop".into(), size(70, 24))]);
    }

    #[test]
    fn push_and_read() {
        let mut b = OutputBuffer::new(100, size(80, 24));
        b.push(b"hello ");
        b.push(b"world");
        assert_eq!(b.end(), 11);
        assert_eq!(b.read_from(0, 100).unwrap(), b"hello world");
        assert_eq!(b.read_from(6, 3).unwrap(), b"wor");
    }

    #[test]
    fn read_at_end_is_empty_not_none() {
        let mut b = OutputBuffer::new(10, size(80, 24));
        b.push(b"abc");
        assert_eq!(b.read_from(3, 10).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn eviction_moves_start_and_old_reads_return_none() {
        let mut b = OutputBuffer::new(4, size(80, 24));
        b.push(b"abcdef");
        assert_eq!(b.start(), 2);
        assert_eq!(b.end(), 6);
        assert_eq!(b.read_from(2, 10).unwrap(), b"cdef");
        assert!(b.read_from(1, 10).is_none());
    }

    #[test]
    fn read_past_end_is_clamped_to_empty() {
        let mut b = OutputBuffer::new(10, size(80, 24));
        b.push(b"ab");
        assert_eq!(b.read_from(9, 10).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn vt100_snapshot_reproduces_the_screen() {
        let mut p = vt100::Parser::new(5, 20, 0);
        p.process(b"hello\r\n\x1b[1mbold\x1b[0m world");
        let snapshot = p.screen().state_formatted();
        let mut q = vt100::Parser::new(5, 20, 0);
        q.process(&snapshot);
        assert_eq!(q.screen().contents(), p.screen().contents());
        assert_eq!(q.screen().cursor_position(), p.screen().cursor_position());
    }

    /// A terminal of the same size, redrawn from the snapshot of `p`.
    fn redrawn(p: &vt100::Parser) -> vt100::Parser {
        let (rows, cols) = p.screen().size();
        let mut q = vt100::Parser::new(rows, cols, 0);
        q.process(&snapshot(p.screen()));
        q
    }

    /// #740: a full-screen program takes its drawing with it as it leaves, also from a terminal redrawn meanwhile.
    #[test]
    fn a_snapshot_of_the_alternate_screen_keeps_the_ordinary_one_under_it() {
        let mut p = vt100::Parser::new(6, 20, 0);
        p.process(b"\x1b[32mearlier\x1b[m\r\nPS> claude\r\n\x1b[?1049h");
        // The program's own look and modes: a red cursor-saving bar, a hidden cursor, mouse, paste and cursor keys.
        p.process(b"\x1b[2J\x1b[H\x1b[1mdrawing\x1b[6;1H\x1b[41mbar\x1b7\x1b[3;5Hx");
        p.process(b"\x1b[?25l\x1b[?1h\x1b[?2004h\x1b[?1003h\x1b[?1006h");
        let mut q = redrawn(&p);
        assert!(q.screen().alternate_screen());
        assert_eq!(q.screen().state_formatted(), p.screen().state_formatted());
        assert_eq!(q.screen().cursor_position(), (2, 5));

        q.process(b"\x1b[?1049l\r\nResume");
        assert!(!q.screen().alternate_screen());
        assert_eq!(q.screen().contents(), "earlier\nPS> claude\n\nResume");
        // The program's colours stay behind with its drawing, and the earlier text keeps its own.
        let bg = |row| q.screen().cell(row, 0).unwrap().bgcolor();
        assert_eq!((bg(0), bg(3)), (vt100::Color::Default, vt100::Color::Default));
        assert_eq!(q.screen().cell(0, 0).unwrap().fgcolor(), vt100::Color::Idx(2));
    }

    /// The older way in and out, `ESC 7` with mode 47 and `ESC 8` after it: the cursor goes back to the saved place, not
    /// to where it stood at the switch.
    #[test]
    fn a_program_that_entered_by_mode_47_goes_back_to_the_saved_cursor() {
        let mut p = vt100::Parser::new(6, 20, 0);
        p.process(b"earlier\r\n\x1b7\x1b[5;9H\x1b[?47h\x1b[Hdrawing");
        let mut q = redrawn(&p);
        assert_eq!(q.screen().contents(), "drawing");
        q.process(b"\x1b[?47l\x1b8Resume");
        assert_eq!(q.screen().contents(), "earlier\nResume");
    }

    /// Twelve rows, full: eleven lines and the prompt on the last row.
    fn full_shell() -> vt100::Parser {
        let mut p = vt100::Parser::new(12, 20, 0);
        for line in 1..=11 {
            p.process(format!("line {line}\r\n").as_bytes());
        }
        p.process(b"PS>");
        p
    }

    /// As xterm: the rows go from the top, into its history, and the prompt stays on the last row. A larger screen gets
    /// blank rows below, since what went is gone here.
    #[test]
    fn a_shell_that_loses_rows_keeps_its_prompt() {
        let mut p = full_shell();
        let ten = "line 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\nline 9\nline 10\nline 11\nPS>";
        for (rows, text, cursor) in [
            (11, ten, (10, 3)),
            (2, "line 11\nPS>", (1, 3)),
            (12, "line 11\nPS>", (1, 3)),
        ] {
            resize_screen(p.screen_mut(), rows, 20);
            assert_eq!(p.screen().contents(), text, "{rows} rows");
            assert_eq!(p.screen().cursor_position(), cursor, "{rows} rows");
        }
    }

    #[test]
    fn a_resize_under_a_full_screen_program_keeps_the_ordinary_prompt() {
        for (sizes, text) in [
            (
                &[11][..],
                "line 2\nline 3\nline 4\nline 5\nline 6\nline 7\nline 8\nline 9\nline 10\nline 11\nPS>Resume",
            ),
            (&[2], "line 11\nPS>Resume"),
            (&[2, 12], "line 11\nPS>Resume"),
        ] {
            let mut p = full_shell();
            // The program's own screen loses its bottom rows, as xterm's does by topAnchor.ts, whatever its cursor's row.
            p.process(b"\x1b[?1049h\x1b[Hdrawing\x1b[12;1Hbar");
            for rows in sizes {
                resize_screen(p.screen_mut(), *rows, 20);
            }
            assert!(p.screen().alternate_screen());
            let mut q = redrawn(&p);
            assert_eq!(q.screen().contents(), "drawing", "{sizes:?}");
            q.process(b"\x1b[?1049lResume");
            assert_eq!(q.screen().contents(), text, "{sizes:?}");
        }
    }

    #[test]
    fn a_prompt_near_the_top_stays_where_it_is() {
        for (shell, leave) in [("", ""), ("\x1b[?1049h\x1b[12;1Hbar", "\x1b[?1049l")] {
            let mut p = vt100::Parser::new(12, 20, 0);
            p.process(format!("one\r\ntwo\r\nPS>{shell}").as_bytes());
            for rows in [5, 3, 12] {
                resize_screen(p.screen_mut(), rows, 20);
                let mut q = redrawn(&p);
                q.process(leave.as_bytes());
                assert_eq!(q.screen().contents(), "one\ntwo\nPS>", "{rows} rows");
                assert_eq!(q.screen().cursor_position(), (2, 3), "{rows} rows");
            }
        }
    }

    /// Everything a program set and the screen doesn't show outlives the move, and so does an escape sequence cut in two.
    #[test]
    fn a_shell_that_loses_rows_keeps_what_the_program_set() {
        // A green cursor saved on row 11, then a red one, hidden, on row 12, and a sequence that isn't whole yet.
        let mut p = full_shell();
        p.process(b"\x1b[11;5H\x1b[32m\x1b7\x1b[12;4H\x1b[31m\x1b[?25l\x1b[?2004h\x1b[1");
        resize_screen(p.screen_mut(), 10, 20);
        assert!(p.screen().hide_cursor() && p.screen().bracketed_paste());
        p.process(b"mR\x1b8S");
        assert_eq!(p.screen().contents().lines().nth(9), Some("PS>R"));
        assert_eq!(p.screen().contents().lines().nth(8), Some("lineS11"));
        let (r, s) = (p.screen().cell(9, 3).unwrap(), p.screen().cell(8, 4).unwrap());
        assert_eq!((r.fgcolor(), r.bold()), (vt100::Color::Idx(1), true));
        assert_eq!((s.fgcolor(), s.bold()), (vt100::Color::Idx(2), false));
    }

    /// A full last row leaves the cursor waiting past the last column. More columns in the same resize make that a column of
    /// its own, as in xterm; fewer clamp it.
    #[test]
    fn a_cursor_waiting_past_the_last_column_keeps_its_place_when_rows_go() {
        for (enter, leave) in [("", ""), ("\x1b[?1049h\x1b[Hdrawing", "\x1b[?1049l")] {
            for (cols, text) in [(14, "one\ntwo\n0123456789X"), (6, "one\ntwo\n01234X")] {
                let mut p = vt100::Parser::new(4, 10, 0);
                p.process(format!("zero\r\none\r\ntwo\r\n0123456789{enter}").as_bytes());
                resize_screen(p.screen_mut(), 3, cols);
                let mut q = redrawn(&p);
                for screen in [&mut p, &mut q] {
                    screen.process(format!("{leave}X").as_bytes());
                    assert_eq!(screen.screen().contents(), text, "{cols} columns, {enter:?}");
                }
            }
        }
    }

    #[test]
    fn a_shell_that_loses_rows_keeps_its_scroll_region_and_origin_mode() {
        // Rows 3 to 6, the cursor below them on the last row: a line feed on row 6 scrolls only those.
        let mut p = full_shell();
        p.process(b"\x1b[3;6r\x1b[12;4H");
        resize_screen(p.screen_mut(), 11, 20);
        p.process(b"\x1b[6;1H\n");
        let rows = "line 2\nline 3\nline 5\nline 6\nline 7\n\nline 8\nline 9\nline 10\nline 11\nPS>";
        assert_eq!(p.screen().contents(), rows);

        // Origin mode counts rows from the region's top.
        let mut p = full_shell();
        p.process(b"\x1b[3;12r\x1b[?6h\x1b[10;4H");
        resize_screen(p.screen_mut(), 11, 20);
        assert_eq!(p.screen().cursor_position(), (10, 3));
        p.process(b"\x1b[H");
        assert_eq!(p.screen().cursor_position(), (2, 0));
    }

    /// Literal bytes, so a change to what an ordinary terminal is sent shows here.
    #[test]
    fn a_snapshot_of_the_ordinary_screen_never_names_the_alternate_one() {
        const PLAIN: &[u8] = b"\x1b[?25h\x1b[m\x1b[H\x1b[Jhello\r\nworld\x1b>\x1b[?1l\x1b[?2004l";
        let mut p = vt100::Parser::new(5, 20, 0);
        p.process(b"hello\r\nworld");
        assert_eq!(snapshot(p.screen()), PLAIN);
        // A program that came and went leaves nothing behind.
        p.process(b"\x1b[?1049h\x1b[Hdrawing\x1b[?1049l");
        assert_eq!(snapshot(p.screen()), PLAIN);
    }
}
