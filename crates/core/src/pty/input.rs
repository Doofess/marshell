//! Marshell's input keys (#450, ADR 0007): how the guarded write asks a shell at its prompt whether its line is empty and
//! ready, has the shell put Marshell's line in, and has it run that line, each through a key only Marshell's
//! integration binds and each answered by the shell with the tab's nonce (`Mark::InputReply`).
//!
//! The keys are VT input. ConPTY turns them into the console keys PSReadLine binds (Ctrl+Shift+F9 to F12); a POSIX
//! shell's line editor binds the same sequences. Every one is answered `ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST`,
//! `seq` counting the shell's answers.
//!
//! Each key is a function key's CSI sequence on purpose, never a Ctrl+letter: PSReadLine names a Ctrl+letter by the
//! letter the active keyboard layout puts on its key (`Ctrl+O` is `Ctrl+ם` with a Hebrew layout active), while it names
//! F1 to F24 by their console key before any layout is read; ConPTY parses the CSI straight to the function key; and
//! readline binds the bytes themselves. So the keys reach the shell's handler whatever layout the person types in.

use std::path::Path;
use std::time::Duration;

/// Asks whether the line is empty and ready: `ready`, or `no-<reason>`.
pub const KEY_QUERY: &[u8] = b"\x1b[20;6~";
/// Reads and deletes the one-shot file, and inserts its line: `inserted`, or `no-<reason>`.
pub const KEY_INSERT: &[u8] = b"\x1b[21;6~";
/// Runs the inserted line, only if the insert armed it and the line is unchanged: `accepted`, or `no-<reason>`.
pub const KEY_ACCEPT: &[u8] = b"\x1b[23;6~";
/// Takes the armed line out again, only if it is unchanged: `aborted`, or `no-<reason>`.
pub const KEY_ABORT: &[u8] = b"\x1b[24;6~";

/// The answers that let the write go on, one per step.
pub const READY: &str = "ready";
pub const INSERTED: &str = "inserted";
pub const ACCEPTED: &str = "accepted";
/// The accept key's refusal when the armed line changed: the handler took the line out, so it didn't run.
pub const CHANGED: &str = "no-changed";

/// Why the shell didn't take Marshell's line (`Session::type_at_prompt`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputRefusal {
    /// The shell's latest attested prompt didn't offer the keys (`MarshellInput=1`): cmd, a shell whose integration
    /// didn't load or is older, PSReadLine missing or replaced. With the reason the shell gave, if it gave one.
    NotOffered(Option<String>),
    /// The offer was spent by an earlier write at this prompt, for this reason. Only the shell's next attested prompt
    /// offers the keys again.
    Spent(Spent),
    /// The tab started without the one-shot file (the toggle was off then), so no line can reach the shell.
    NoFile,
    /// The shell answered with a refusal, `no-<reason>` as it said it.
    Answer(String),
    /// The shell didn't answer its query or its insert key in time. Nothing ran: the abort key followed an insert.
    Timeout,
    /// The shell didn't answer the accept key in time (the owner's ruling 5, 2026-12-10). The key may still be in the
    /// console's queue, so the line may have run, or run later; no abort key followed it.
    AcceptUnanswered,
    /// The shell answered the accept key with this refusal after an attested A or C (review round 3, Minor 1), other
    /// than `no-changed`: its prompt was drawn again or a line ran since the insert, and the answer can't say where
    /// Marshell's line went, so it may have run. No abort key followed it.
    AcceptMoved(String),
    /// An attested A or C came between the query and its answer, or the insert and its answer: the shell ran something
    /// meanwhile, or drew its prompt again. The accept's answer counts at any epoch (`AcceptMoved`).
    Moved,
    /// The one-shot file couldn't be written.
    Write(String),
    /// The person typed into the tab since the shell's last attested prompt (the owner's ruling 2 of 2026-12-12): a key
    /// the shell can't report (a lone Esc, Ctrl+V, an open search) may be half-read. No key went.
    TypedSince,
    /// The write panicked once its first key had gone (#443): what the shell did with Marshell's keys can't be told, so
    /// the line may have run. The offer is spent as by a line that ran, and no further key of Marshell's followed.
    Interrupted,
}

/// Why an earlier write spent the prompt's offer of the input keys (`InputRefusal::Spent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spent {
    /// Its query got no answer, so the shell's seq isn't known: nothing was typed.
    Unanswered,
    /// Its line ran, or may have: the shell accepted it, didn't answer the accept key, or refused it after its prompt
    /// moved (`InputRefusal::AcceptMoved`). Its next prompt follows.
    Used,
    /// Its insert key went, but the line didn't run: the shell refused the insert or didn't answer it (the abort key
    /// followed), or refused the accept key and took the line out itself. No next prompt comes on its own, and after
    /// the abort key the shell's seq isn't known (review round 2, Minor 2).
    NotRun,
}

/// Where a test makes the guarded write panic (`Session::fail_typing_for_tests`), once: never set outside a test.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypingFault {
    /// As the write starts, before any key goes.
    BeforeKeys,
    /// Once the accept key went, before its answer is waited for.
    AfterAccept,
}

/// Where the person's typing stopped, read over every write they sent (#513): inside a key whose bytes aren't all there
/// yet, or not. A shell's line editor still waits on such a key once its next prompt comes, and Marshell's query key
/// would finish it: readline reads a lone Esc and `ESC [20;6~` as `\e\e` (`complete`) and the text `[20;6~`. So a tab
/// whose typing is open stays typed in past that prompt (`Session::write_input`).
///
/// Open is: a lone Esc; Ctrl+V (readline's quoted-insert, which takes the next byte, Ctrl+C included); an Esc followed
/// by `[` (a CSI) until its final byte, 0x40 to 0x7E, parameters or not; an Esc followed by `O` (an SS3) until the byte
/// after it. An Esc followed by any other byte is an Alt key and complete, but for a second Esc: any Esc but the one
/// Ctrl+V quotes starts a key of its own, inside a CSI or SS3 too, so `\e\e`, complete in readline unless a binding
/// goes on from it, counts as open, on the side of refusing; so does a Ctrl+V after any key left open. Ctrl+C ends anything else open: the shell drops a
/// half-read key at its interrupt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum KeyTail {
    #[default]
    Closed,
    Esc,
    Csi,
    Ss3,
    Quoted,
}

impl KeyTail {
    pub(crate) fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            *self = match (*self, b) {
                (KeyTail::Quoted, _) => KeyTail::Closed,
                (_, 0x03) => KeyTail::Closed,
                (_, 0x1b) => KeyTail::Esc,
                (_, 0x16) => KeyTail::Quoted,
                (KeyTail::Esc, b'[') => KeyTail::Csi,
                (KeyTail::Esc, b'O') => KeyTail::Ss3,
                (KeyTail::Csi, 0x20..=0x3f) => KeyTail::Csi,
                _ => KeyTail::Closed,
            };
        }
    }

    /// The last key typed isn't complete.
    pub(crate) fn open(self) -> bool {
        self != KeyTail::Closed
    }
}

/// How long one wait for the shell's answer lasts at most (`Session::answer`), so a wait the PC slept through counts as
/// no more than this.
pub(crate) const ANSWER_SLICE: Duration = Duration::from_millis(100);

/// How much of one wait for the shell's answer counts against its time: what passed, but never more than the slice it
/// asked for. `Instant` counts the time the PC slept on Windows, not on Linux (the ConPTY note), so a lid closed while
/// Marshell waits would otherwise use the whole time up at once, and on a PC so busy a waiting thread doesn't run for
/// seconds, the same: a wait that overran its slice counts as the slice.
pub(crate) fn awake(waited: Duration, slice: Duration) -> Duration {
    waited.min(slice)
}

/// Writes the one-shot file the insert key reads: the seq its answer will carry, then the line, UTF-8 with no BOM.
/// Created new, readable by the user alone (0600 on unix; on Windows it inherits the home's owner-only ACL,
/// `private::secure_home`). A file left from an earlier write is removed first.
pub(crate) fn write_one_shot(path: &Path, seq: u64, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        crate::store::create_private_dir(dir).map_err(std::io::Error::other)?;
    }
    match std::fs::remove_file(path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    crate::store::write_new_private_file(path, format!("{seq}\n{line}").as_bytes())
}

/// Removes the one-shot file, if the shell didn't: after any answer to the insert but `inserted`, and on a timeout.
pub(crate) fn remove_one_shot(path: &Path) {
    let _ = std::fs::remove_file(path);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #450 stage 2: every input key is a modified function key, `ESC [ <n> ; <m> ~`, with no C0 byte and no letter, so
    /// no keyboard layout changes which key the shell's editor sees (the module's doc).
    #[test]
    fn every_input_key_is_a_function_key_no_layout_reads() {
        for key in [KEY_QUERY, KEY_INSERT, KEY_ACCEPT, KEY_ABORT] {
            let body = key
                .strip_prefix(b"\x1b[")
                .and_then(|k| k.strip_suffix(b"~"))
                .unwrap_or_else(|| panic!("{key:?}"));
            let text = std::str::from_utf8(body).unwrap();
            let (code, mods) = text.split_once(';').unwrap();
            assert!(code.parse::<u8>().is_ok() && mods.parse::<u8>().is_ok(), "{text}");
        }
    }

    fn open_after(writes: &[&[u8]]) -> bool {
        let mut tail = KeyTail::default();
        for bytes in writes {
            tail.feed(bytes);
        }
        tail.open()
    }

    /// #513: a key whose bytes aren't all typed yet, as the shell's line editor would still wait on it: a lone Esc as the
    /// last byte, Ctrl+V, a CSI with no final byte (parameters or not), an SS3 with no key byte. In one write or split.
    #[test]
    fn a_key_left_half_typed_is_open() {
        for writes in [
            &[&b"\x1b"[..]][..],
            &[b"abc\x1b"],
            &[b"\x16"],
            &[b"\x1b["],
            &[b"\x1b[1;5"],
            &[b"\x1b[?"],
            &[b"\x1bO"],
            &[b"\x1b[A\x1b"],
            &[b"\x1b[A", b"\x1b"],
            &[b"\x1b", b"["],
            &[b"\x1b[", b"1;"],
            &[b"\x1b[1;", b"\x1b"],
            &[b"x", b"\x16"],
            &[b"\x1b\x1b"],
            &[b"\x1bO", b"\x1b"],
            &[b"\x1b[", b"\x16"],
            &[b"\x1b\x16"],
        ] {
            assert!(open_after(writes), "{writes:?}");
        }
    }

    /// Complete keys and plain text leave nothing open: a CSI ends on its final byte, an SS3 and Ctrl+V on the byte after
    /// them, an Esc on any byte but `[` or `O` (an Alt key). Ctrl+C ends anything open, as the shell drops it then.
    #[test]
    fn complete_keys_and_ctrl_c_leave_nothing_open() {
        for writes in [
            &[&b""[..]][..],
            &[b"abc"],
            &[b"\x1b[A"],
            &[b"\x1b", b"[A"],
            &[b"\x1b[", b"1;5C"],
            &[b"\x1b[20;6~"],
            &[b"\x1b[<0;10;5M"],
            &[b"\x1bOP"],
            &[b"\x1bO", b"P"],
            &[b"\x1bx"],
            &[b"\x16\x1b"],
            &[b"\x16", b"\x03"],
            &[b"\x1b[200~pasted\x1b[201~"],
            &[b"\x1b\x03"],
            &[b"\x1b[1;\x03"],
            &[b"\x1bO\x03"],
            &[b"\x1b[1;", b"\x03"],
        ] {
            assert!(!open_after(writes), "{writes:?}");
        }
    }

    /// The ConPTY note: `Instant` counts sleep on Windows. An hour the PC slept through one wait counts as that wait's
    /// slice; a wait that ended early counts as what it took.
    #[test]
    fn a_wait_the_pc_slept_through_counts_as_its_slice() {
        let slice = Duration::from_millis(100);
        assert_eq!(awake(Duration::from_secs(3600), slice), slice);
        assert_eq!(awake(Duration::from_millis(101), slice), slice);
        assert_eq!(awake(Duration::from_millis(30), slice), Duration::from_millis(30));
    }
}
