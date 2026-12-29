//! The question "where is the cursor?" (`ESC[6n`) and its answer.
//!
//! Who asks: ConPTY at a terminal's start (portable-pty 0.9 sets PSEUDOCONSOLE_INHERIT_CURSOR), which holds back all output
//! until it hears; ConPTY after a resize, once a program wants to know the cursor's place, whose next output goes where the
//! answer says (#750); and any program by itself. Nothing in the question tells them apart.
//!
//! Who answers: the window's terminal when it has drawn everything up to the question, and the core otherwise
//! (`Session::ingest`). A question the core answers is taken out of the stream, so that no window answers it a second time.

pub const DSR: &[u8] = b"\x1b[6n";
/// "Cursor is at row 1, column 1": what a terminal answers at its start, before any output.
pub const DSR_REPLY: &[u8] = b"\x1b[1;1R";

/// A piece of the output, in order.
#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    Output(Vec<u8>),
    Question,
}

/// What a text is that begins like the question.
enum Start {
    /// The question, this many bytes long.
    Question(usize),
    /// It may still become one: the next read tells.
    Open,
    Other,
}

/// A longer sequence is no question.
const LONGEST: usize = 64;

/// Reads the question in every spelling xterm answers: a sequence begins with `ESC[` or, in one character, U+009B, the first number
/// may have zeros before it, and more numbers may follow it.
fn start(text: &[u8]) -> Start {
    let open = |end: bool| {
        if end && text.len() < LONGEST {
            Start::Open
        } else {
            Start::Other
        }
    };
    let Some(rest) = text.strip_prefix(b"\x1b[").or(text.strip_prefix("\u{9b}".as_bytes())) else {
        return open(matches!(text, b"\x1b" | b"\xc2"));
    };
    let zeros = rest.iter().take_while(|&&b| b == b'0').count();
    let Some(rest) = rest[zeros..].strip_prefix(b"6") else {
        return open(rest.len() == zeros);
    };
    let more = match rest.first() {
        Some(b';' | b':') => rest
            .iter()
            .take_while(|b| matches!(b, b'0'..=b'9' | b';' | b':'))
            .count(),
        _ => 0,
    };
    match rest.get(more) {
        Some(b'n') => Start::Question(text.len() - rest.len() + more + 1),
        end => open(end.is_none()),
    }
}

/// Finds the questions in the output, also one cut between two reads.
#[derive(Default)]
pub struct DsrFilter {
    carry: Vec<u8>,
}

impl DsrFilter {
    pub fn split(&mut self, input: &[u8]) -> Vec<Piece> {
        let mut buf = std::mem::take(&mut self.carry);
        buf.extend_from_slice(input);
        let mut pieces = Vec::new();
        let (mut from, mut at) = (0, 0);
        while let Some(next) = buf[at..].iter().position(|&b| b == 0x1b || b == 0xc2) {
            at += next;
            match start(&buf[at..]) {
                Start::Question(len) => {
                    if from < at {
                        pieces.push(Piece::Output(buf[from..at].to_vec()));
                    }
                    pieces.push(Piece::Question);
                    at += len;
                    from = at;
                }
                Start::Open => {
                    self.carry = buf.split_off(at);
                    break;
                }
                Start::Other => at += 1,
            }
        }
        if from < buf.len() {
            buf.drain(..from);
            pieces.push(Piece::Output(buf));
        }
        pieces
    }

    /// The bytes held back because they might start a question, once no more output comes.
    pub fn take_carry(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.carry)
    }
}

/// The core's answer: a place, and by its type nothing else that could be typed into a terminal (`tests/no_typed_lines.rs`).
#[derive(Clone, Copy)]
pub struct Answer {
    row: u16,
    col: u16,
}

impl Answer {
    /// For a cursor at `row` and `col`, counted from 0, on a screen `cols` wide.
    ///
    /// The place on the screen, also in origin mode: ConPTY takes it as that, and the window's terminal answers so too. A cursor
    /// that waits past the last column is told as on it.
    pub fn new((row, col): (u16, u16), cols: u16) -> Self {
        Self {
            row: row + 1,
            col: (col + 1).min(cols),
        }
    }

    pub fn bytes(self) -> Vec<u8> {
        format!("\x1b[{};{}R", self.row, self.col).into_bytes()
    }
}

/// What a window sent that reads like an answer.
#[derive(Debug, PartialEq, Eq)]
pub enum Sent {
    Answer,
    /// F3 with a modifier reads like the answer from the first row (`ESC[1;2R` to `ESC[1;16R`). It is one while a question is open.
    AnswerOrKey,
}

pub fn sent(input: &[u8]) -> Option<Sent> {
    let place = input.strip_prefix(b"\x1b[")?.strip_suffix(b"R")?;
    let (row, col) = std::str::from_utf8(place).ok()?.split_once(';')?;
    let (row, col): (u16, u16) = (row.parse().ok()?, col.parse().ok()?);
    let key = row == 1 && (2..=16).contains(&col);
    Some(if key { Sent::AnswerOrKey } else { Sent::Answer })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn output(bytes: &[u8]) -> Piece {
        Piece::Output(bytes.to_vec())
    }

    #[test]
    fn a_question_is_cut_out_at_its_place() {
        let mut f = DsrFilter::default();
        assert_eq!(f.split(b"a\x1b[6nb"), [output(b"a"), Piece::Question, output(b"b")]);
        assert_eq!(f.split(b"\x1b[6n\x1b[6n"), [Piece::Question, Piece::Question]);
        assert_eq!(f.split(b"plain"), [output(b"plain")]);
        assert_eq!(f.split(b""), []);
    }

    #[test]
    fn a_question_cut_between_reads_is_one() {
        let mut f = DsrFilter::default();
        assert_eq!(f.split(b"x\x1b["), [output(b"x")]);
        assert_eq!(f.split(b"6"), []);
        assert_eq!(f.split(b"ny"), [Piece::Question, output(b"y")]);
        assert_eq!(f.take_carry(), b"");
    }

    #[test]
    fn sequences_that_look_like_it_pass_whole() {
        let mut f = DsrFilter::default();
        assert_eq!(f.split(b"\x1b[6m\x1b\x1b[2J"), [output(b"\x1b[6m\x1b\x1b[2J")]);
        assert_eq!(f.split(b"z\x1b[6"), [output(b"z")]);
        assert_eq!(f.split(b"0m"), [output(b"\x1b[60m")]);
        f.split(b"\x1b");
        assert_eq!(f.take_carry(), b"\x1b");
    }

    #[test]
    fn the_answer_counts_from_one_and_stays_on_the_screen() {
        assert_eq!(Answer::new((0, 0), 80).bytes(), DSR_REPLY);
        assert_eq!(Answer::new((8, 3), 80).bytes(), b"\x1b[9;4R");
        assert_eq!(Answer::new((8, 80), 80).bytes(), b"\x1b[9;80R");
    }

    #[test]
    fn every_spelling_of_the_question_is_found_and_nothing_else() {
        for asked in [
            "\x1b[06n",
            "\x1b[0006n",
            "\x1b[6;1n",
            "\x1b[6;n",
            "\x1b[6:2n",
            "\u{9b}6n",
        ] {
            let mut f = DsrFilter::default();
            let text = format!("a{asked}b");
            assert_eq!(f.split(text.as_bytes()), [output(b"a"), Piece::Question, output(b"b")]);
            // Cut in two at each place.
            for at in 2..=asked.len() {
                let (one, two) = text.as_bytes().split_at(at);
                assert_eq!(f.split(one), [output(b"a")], "{asked:?} at {at}");
                assert_eq!(f.split(two), [Piece::Question, output(b"b")], "{asked:?} at {at}");
            }
        }
        for other in [
            "\x1b[?6n",
            "\x1b[66n",
            "\x1b[5n",
            "\x1b[;6n",
            "\x1b[6 n",
            "\x1b[6;1H",
            "\u{a9}6n",
        ] {
            let mut f = DsrFilter::default();
            assert_eq!(f.split(other.as_bytes()), [output(other.as_bytes())], "{other:?}");
        }
        // Nothing is held back without end.
        let mut f = DsrFilter::default();
        let zeros = format!("\x1b[{}", "0".repeat(LONGEST));
        assert_eq!(f.split(zeros.as_bytes()), [output(zeros.as_bytes())]);
    }

    #[test]
    fn an_answer_is_told_from_keys_and_other_reports() {
        for answer in ["\x1b[1;1R", "\x1b[9;4R", "\x1b[1;17R", "\x1b[49;183R"] {
            assert_eq!(sent(answer.as_bytes()), Some(Sent::Answer), "{answer:?}");
        }
        for either in ["\x1b[1;2R", "\x1b[1;16R"] {
            assert_eq!(sent(either.as_bytes()), Some(Sent::AnswerOrKey), "{either:?}");
        }
        for other in ["\x1b[?9;4R", "\x1bOR", "\x1b[R", "\x1b[0n", "R", "", "\x1b[9;4Rx"] {
            assert_eq!(sent(other.as_bytes()), None, "{other:?}");
        }
    }
}
