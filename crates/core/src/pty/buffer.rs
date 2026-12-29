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

/// The bytes that redraw a freshly reset terminal as `screen` stands. While a program is on the alternate screen, the
/// ordinary one comes first, so that the program takes its drawing with it as it leaves (#740).
pub(super) fn snapshot(screen: &vt100::Screen) -> Vec<u8> {
    if !screen.alternate_screen() {
        return screen.state_formatted();
    }
    // vt100 shows only the active screen, so a copy leaves the alternate one: the live parser may be in the middle of an
    // escape sequence. 1049 and not 47, since it puts the cursor where the terminal goes back to: the saved place.
    let mut ordinary = vt100::Parser::new(1, 1, 0);
    *ordinary.screen_mut() = screen.clone();
    ordinary.process(b"\x1b[?1049l");
    let mut bytes = ordinary.screen().contents_formatted();
    // The colours set now are the program's own, and the terminal would save them with the cursor.
    bytes.extend(b"\x1b[m\x1b[?1049h");
    bytes.extend(screen.state_formatted());
    bytes
}

/// A ring of output bytes addressed by absolute byte offset ("seq").
/// Old bytes fall off the front once `cap` is exceeded.
pub struct OutputBuffer {
    data: VecDeque<u8>,
    start: u64,
    cap: usize,
}

impl OutputBuffer {
    pub fn new(cap: usize) -> Self {
        Self {
            data: VecDeque::new(),
            start: 0,
            cap,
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
        }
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

    #[test]
    fn push_and_read() {
        let mut b = OutputBuffer::new(100);
        b.push(b"hello ");
        b.push(b"world");
        assert_eq!(b.end(), 11);
        assert_eq!(b.read_from(0, 100).unwrap(), b"hello world");
        assert_eq!(b.read_from(6, 3).unwrap(), b"wor");
    }

    #[test]
    fn read_at_end_is_empty_not_none() {
        let mut b = OutputBuffer::new(10);
        b.push(b"abc");
        assert_eq!(b.read_from(3, 10).unwrap(), Vec::<u8>::new());
    }

    #[test]
    fn eviction_moves_start_and_old_reads_return_none() {
        let mut b = OutputBuffer::new(4);
        b.push(b"abcdef");
        assert_eq!(b.start(), 2);
        assert_eq!(b.end(), 6);
        assert_eq!(b.read_from(2, 10).unwrap(), b"cdef");
        assert!(b.read_from(1, 10).is_none());
    }

    #[test]
    fn read_past_end_is_clamped_to_empty() {
        let mut b = OutputBuffer::new(10);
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

    #[test]
    fn a_resize_under_a_full_screen_program_keeps_the_ordinary_text() {
        let mut p = vt100::Parser::new(6, 20, 0);
        p.process(b"earlier\r\nPS> claude\r\n\x1b[?1049h\x1b[Hdrawing");
        for (rows, cols) in [(3, 12), (8, 30)] {
            p.screen_mut().set_size(rows, cols);
            let mut q = redrawn(&p);
            assert_eq!(q.screen().contents(), "drawing");
            q.process(b"\x1b[?1049lResume");
            assert_eq!(q.screen().contents(), "earlier\nPS> claude\nResume");
        }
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
