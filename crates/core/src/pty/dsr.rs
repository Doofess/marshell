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
        while let Some(esc) = buf[at..].iter().position(|&b| b == 0x1b) {
            at += esc;
            let rest = &buf[at..];
            if rest.starts_with(DSR) {
                if from < at {
                    pieces.push(Piece::Output(buf[from..at].to_vec()));
                }
                pieces.push(Piece::Question);
                at += DSR.len();
                from = at;
            } else if DSR.starts_with(rest) {
                // It may be the start of a question: the next read tells.
                self.carry = rest.to_vec();
                buf.truncate(at);
                break;
            } else {
                at += 1;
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

/// The answer for a cursor at `row` and `col`, counted from 0, on a screen `cols` wide.
///
/// The place on the screen, also in origin mode: ConPTY takes it as that, and the window's terminal answers so too. A cursor that
/// waits past the last column is told as on it.
pub fn reply((row, col): (u16, u16), cols: u16) -> Vec<u8> {
    format!("\x1b[{};{}R", row + 1, (col + 1).min(cols)).into_bytes()
}

/// Whether `input` is an answer to the question. F3 pressed with a modifier looks like one on row 1 (`ESC[1;2R` to
/// `ESC[1;16R`), and is taken for the key.
pub fn is_reply(input: &[u8]) -> bool {
    let place = input
        .strip_prefix(b"\x1b[")
        .and_then(|rest| rest.strip_suffix(b"R"))
        .and_then(|place| std::str::from_utf8(place).ok())
        .and_then(|place| place.split_once(';'));
    let Some((Ok(row), Ok(col))) = place.map(|(row, col)| (row.parse::<u16>(), col.parse::<u16>())) else {
        return false;
    };
    row != 1 || !(2..=16).contains(&col)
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
        assert_eq!(reply((0, 0), 80), DSR_REPLY);
        assert_eq!(reply((8, 3), 80), b"\x1b[9;4R");
        assert_eq!(reply((8, 80), 80), b"\x1b[9;80R");
    }

    #[test]
    fn an_answer_is_told_from_keys_and_other_reports() {
        for answer in ["\x1b[1;1R", "\x1b[9;4R", "\x1b[1;17R", "\x1b[49;183R"] {
            assert!(is_reply(answer.as_bytes()), "{answer:?}");
        }
        for other in [
            "\x1b[1;2R",
            "\x1b[1;16R",
            "\x1b[?9;4R",
            "\x1bOR",
            "\x1b[R",
            "\x1b[0n",
            "R",
            "",
            "\x1b[9;4Rx",
        ] {
            assert!(!is_reply(other.as_bytes()), "{other:?}");
        }
    }
}
