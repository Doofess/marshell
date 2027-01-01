//! OSC 7501, the program status protocol (<https://www.superlogical.com/rex/docs/build/program-status>, #795): a program
//! says in its output what it is doing (`ESC ] 7501 ; state=blocked:kind=permission:app=codex ST`), and asks whether the
//! terminal reads that (`ESC ] 7501 ; ? ST`).
//!
//! The output is untrusted: any program or printed file can write these bytes. So a report is read whole or not at all,
//! within the protocol's limits, and only its state, kind, id and app leave this file. Its title and message are the
//! program's own words: they are checked, since the protocol drops a report whose text is malformed, and dropped here.
//! Whose report counts is `registry::program_status`'s to say.

use super::osc133::{Mark, decode_base64};

/// A state a program reports for one of its records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportedState {
    Idle,
    Working,
    Done,
    /// It waits for the person: `StatusReport::kind` says for what, when the program said it.
    Blocked,
    Error,
    /// The record and every one beneath it are gone; without an id, all of the program's.
    Clear,
}

/// What a `blocked` program waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockedKind {
    Permission,
    Question,
    Auth,
}

/// One report, without its title and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub state: ReportedState,
    /// Only with `Blocked`, and only a kind the protocol names.
    pub kind: Option<BlockedKind>,
    /// The record's id, segments of `[A-Za-z0-9_.+-]` joined by `/`. None is the program's root record.
    pub id: Option<String>,
    /// The program's name for itself, `[A-Za-z0-9_.+-]{1,32}`. None when it gave none, or one the protocol doesn't allow.
    pub app: Option<String>,
}

/// The most bytes a report's body may have: the sequence is at most 4096 bytes from its `ESC ]` through its two-byte ST.
/// One that BEL ends keeps the same bound, a byte stricter than it must be.
pub(super) const MAX_BODY: usize = 4096 - "\x1b]7501;".len() - "\x1b\\".len();
const MAX_KEY: usize = 16;
const MAX_APP: usize = 32;
const MAX_ID: usize = 128;
const MAX_ID_SEGMENT: usize = 32;
const MAX_ID_LEVELS: usize = 8;
/// A message's and a title's limits, each encoded, then decoded.
const MAX_MESSAGE: (usize, usize) = (2732, 2048);
const MAX_TITLE: (usize, usize) = (256, 192);

/// The mark of a body after `7501;`: the query, a report, or none for anything malformed.
pub(super) fn parse(body: &[u8]) -> Option<Mark> {
    if body == b"?" {
        return Some(Mark::StatusQuery);
    }
    // Every pair is checked before any of them counts: one over a limit, or one text that isn't clean, drops the report. A
    // malformed one is skipped alone.
    let (mut state, mut kind, mut id, mut app) = (None, None, None, None);
    let mut malformed_id = false;
    for pair in body.split(|&b| b == b':') {
        let Some(at) = pair.iter().position(|&b| b == b'=') else {
            continue;
        };
        let (key, value) = (pair[..at].trim_ascii(), pair[at + 1..].trim_ascii());
        if key.len() > MAX_KEY {
            return None;
        }
        if key.is_empty() || !value.iter().all(is_value_byte) {
            malformed_id |= key == b"id";
            continue;
        }
        match key {
            b"state" => state = Some(value),
            b"kind" => kind = Some(value),
            b"id" if value.len() > MAX_ID => return None,
            b"id" => id = Some(value),
            b"app" if value.len() > MAX_APP => return None,
            b"app" => app = Some(value),
            b"msg" if !is_clean_text(value, MAX_MESSAGE) => return None,
            b"title" if !is_clean_text(value, MAX_TITLE) => return None,
            _ => {}
        }
    }
    let state = match state? {
        b"idle" => ReportedState::Idle,
        b"working" => ReportedState::Working,
        b"done" => ReportedState::Done,
        b"blocked" => ReportedState::Blocked,
        b"error" => ReportedState::Error,
        b"clear" => ReportedState::Clear,
        _ => return None,
    };
    let kind = match kind {
        _ if state != ReportedState::Blocked => None,
        Some(b"permission") => Some(BlockedKind::Permission),
        Some(b"question") => Some(BlockedKind::Question),
        Some(b"auth") => Some(BlockedKind::Auth),
        _ => None,
    };
    // An id the protocol doesn't allow is no report: it must never pass for the root record.
    let id = match id {
        Some(id) if !is_id(id) => return None,
        None if malformed_id => return None,
        id => id.map(text),
    };
    let app = app.filter(|app| is_name(app)).map(text);
    Some(Mark::Status(StatusReport { state, kind, id, app }))
}

/// Whether a value may have `b`: `[A-Za-z0-9_.,+/=-]`.
fn is_value_byte(b: &u8) -> bool {
    b.is_ascii_alphanumeric() || b"_.,+/=-".contains(b)
}

/// Whether `name` is made of the characters an app's name and an id's segments may have.
fn is_name(name: &[u8]) -> bool {
    !name.is_empty()
        && name
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'+' | b'-'))
}

fn is_id(id: &[u8]) -> bool {
    id.split(|&b| b == b'/').count() <= MAX_ID_LEVELS
        && id
            .split(|&b| b == b'/')
            .all(|segment| segment.len() <= MAX_ID_SEGMENT && is_name(segment))
}

/// ASCII, by `is_name` and `is_id`.
fn text(name: &[u8]) -> String {
    String::from_utf8_lossy(name).into_owned()
}

/// Whether `encoded` is base64 of UTF-8 text with no control character, within `limits`. The text goes no further.
fn is_clean_text(encoded: &[u8], (most_encoded, most_decoded): (usize, usize)) -> bool {
    encoded.len() <= most_encoded
        && decode_base64(encoded).is_some_and(|decoded| {
            decoded.len() <= most_decoded
                && std::str::from_utf8(&decoded).is_ok_and(|text| !text.chars().any(char::is_control))
        })
}

/// StackADE's answer to the query (#795; the owner's word of 2026-12-31): that it reads reports, with the states and
/// kinds the protocol names. Always these bytes, so nothing of the program's can be typed into a terminal by asking, and
/// no line break. It isn't the query itself, so a program that prints what it is given asks nothing by it.
pub(super) const ANSWER: &[u8] =
    b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";

#[cfg(test)]
mod tests {
    use super::super::osc133::Osc133Scanner;
    use super::*;

    fn scan(bytes: &[u8]) -> Vec<Mark> {
        Osc133Scanner::default().scan(bytes)
    }

    /// The marks of one report whose body is `body`.
    fn body(body: &str) -> Vec<Mark> {
        scan(format!("\x1b]7501;{body}\x1b\\").as_bytes())
    }

    fn report(state: ReportedState, kind: Option<BlockedKind>, id: Option<&str>, app: Option<&str>) -> Mark {
        Mark::Status(StatusReport {
            state,
            kind,
            id: id.map(String::from),
            app: app.map(String::from),
        })
    }

    use BlockedKind::*;
    use ReportedState::*;

    /// The marks are the same however the bytes are split over reads.
    fn at_every_split(bytes: &[u8], want: &[Mark]) {
        for at in 0..=bytes.len() {
            let mut scanner = Osc133Scanner::default();
            let mut marks = scanner.scan(&bytes[..at]);
            marks.extend(scanner.scan(&bytes[at..]));
            assert_eq!(marks, want, "split at {at}");
        }
        let mut scanner = Osc133Scanner::default();
        let one_by_one: Vec<Mark> = bytes.iter().flat_map(|b| scanner.scan(&[*b])).collect();
        assert_eq!(one_by_one, want, "a byte at a time");
    }

    // The three harnesses' own, as recorded on 2026-12-31 (docs/research/2026-12-31-*-waits.md), with other words.
    #[test]
    fn the_harnesses_reports_are_read() {
        at_every_split(
            b"\x1b]7501;state=blocked:app=claude-code:kind=permission:msg=dGVzdA==\x1b\\",
            &[report(Blocked, Some(Permission), None, Some("claude-code"))],
        );
        at_every_split(
            b"a\x1b]7501;state=blocked:app=codex:kind=permission:id=startup/trust\x1b\\b\x1b]7501;state=clear:id=startup/trust\x1b\\",
            &[
                report(Blocked, Some(Permission), Some("startup/trust"), Some("codex")),
                report(Clear, None, Some("startup/trust"), None),
            ],
        );
        at_every_split(
            b"\x1b]7501;state=blocked:kind=question:app=antigravity:msg=dGVzdA\x07",
            &[report(Blocked, Some(Question), None, Some("antigravity"))],
        );
    }

    #[test]
    fn each_state_and_kind_is_read_by_its_exact_name() {
        for (name, state) in [
            ("idle", Idle),
            ("working", Working),
            ("done", Done),
            ("blocked", Blocked),
            ("error", Error),
            ("clear", Clear),
        ] {
            assert_eq!(
                body(&format!("state={name}")),
                [report(state, None, None, None)],
                "{name}"
            );
        }
        for (name, kind) in [
            ("permission", Some(Permission)),
            ("question", Some(Question)),
            ("auth", Some(Auth)),
            ("Permission", None),
            ("review", None),
            ("", None),
        ] {
            let marks = body(&format!("state=blocked:kind={name}"));
            assert_eq!(marks, [report(Blocked, kind, None, None)], "{name}");
        }
        // A kind says something only of a wait.
        assert_eq!(body("state=working:kind=question"), [report(Working, None, None, None)]);
        for bad in [
            "",
            "state",
            "state=",
            "state=Blocked",
            "state=waiting",
            "kind=question",
            "app=codex",
            "x",
        ] {
            assert!(body(bad).is_empty(), "{bad:?}");
        }
    }

    #[test]
    fn a_malformed_pair_is_skipped_and_the_rest_counts() {
        let want = [report(Blocked, Some(Question), None, Some("codex"))];
        for pairs in [
            "state=blocked:kind=question:app=codex",
            "app=codex:kind=question:state=blocked",
            " state = blocked :\tkind=question: app =codex ",
            "state=blocked:none:=x::kind=question:app=codex:",
            "state=blocked:kind=question:app=codex:app=o;ther",
            "state=blocked:kind=question:app=codex:kind=perm\u{e9}",
            "state=blocked:kind=question:app=codex:kind=a\u{1}b",
            // The review of #795: printable, but no character a value may have.
            "state=blocked:kind=question:app=codex:msg=####",
            "state=blocked:kind=question:kind=a b:app=codex",
            "state=blocked:kind=question:app=codex:state=id*le:app=claude~code",
            "state=blocked:progress=50:new-key=x=y:kind=question:app=codex",
            // The last of a key counts.
            "state=idle:app=claude-code:kind=auth:state=blocked:kind=question:app=codex",
        ] {
            assert_eq!(body(pairs), want, "{pairs:?}");
        }
    }

    #[test]
    fn an_app_or_an_id_outside_the_protocol_never_passes_for_another() {
        let app = |app: &str| body(&format!("state=blocked:app={app}"));
        let longest = "aZ09_.+-".repeat(4);
        assert_eq!(app(&longest), [report(Blocked, None, None, Some(&longest))]);
        for none in ["", "co dex", "codex/x", "codex\u{e9}", "co=dex"] {
            assert_eq!(app(none), [report(Blocked, None, None, None)], "{none:?}");
        }
        assert!(
            app(&"a".repeat(33)).is_empty(),
            "over its limit, so the whole report goes"
        );

        let id = |id: &str| body(&format!("state=blocked:id={id}"));
        let deepest = ["a"; 8].join("/");
        let longest = ["a".repeat(32), "b".repeat(32), "c".repeat(32), "d".repeat(29)].join("/");
        assert_eq!(longest.len(), 128);
        for good in ["startup/trust", "a", "A.b_c+d-9", &deepest, &longest] {
            assert_eq!(id(good), [report(Blocked, None, Some(good), None)], "{good}");
        }
        let too_deep = ["a"; 9].join("/");
        let too_long = format!("{longest}d");
        let long_segment = "a".repeat(33);
        // Never taken for the root record.
        for bad in [
            "",
            "/",
            "a/",
            "/a",
            "a//b",
            "a b",
            "a\u{e9}",
            "a=b",
            &too_deep,
            &too_long,
            &long_segment,
        ] {
            assert!(id(bad).is_empty(), "{bad:?}");
        }
        // Nor does one keep another from counting.
        for both in ["a:id=b c", "b c:id=a"] {
            assert_eq!(id(both), [report(Blocked, None, Some("a"), None)], "{both}");
        }
    }

    /// Standard base64, padded.
    fn base64(bytes: &[u8]) -> String {
        const SET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let bits = (0..3).fold(0u32, |n, i| n << 8 | u32::from(*chunk.get(i).unwrap_or(&0)));
            for i in 0..4 {
                let six = (bits >> (18 - 6 * i)) & 63;
                out.push(if i <= chunk.len() {
                    char::from(SET[six as usize])
                } else {
                    '='
                });
            }
        }
        out
    }

    #[test]
    fn a_title_or_message_over_its_limit_or_malformed_drops_the_whole_report() {
        let with = |key: &str, value: &str| body(&format!("state=blocked:{key}={value}"));
        let good = [report(Blocked, None, None, None)];
        for (key, longest) in [("msg", 2048), ("title", 192)] {
            assert_eq!(with(key, &base64(&vec![b'a'; longest])), good, "{key}");
            assert!(
                with(key, &base64(&vec![b'a'; longest + 1])).is_empty(),
                "{key}: a byte more"
            );
            assert_eq!(with(key, ""), good, "{key}: empty");
            assert_eq!(with(key, &base64("ø 界 🦀".as_bytes())), good, "{key}");
            // Base64's own characters, and no base64.
            for bad in ["a", "dGVzdA=x", "dGVz.dA="] {
                assert!(with(key, bad).is_empty(), "{key}: {bad}");
            }
            // A character no value may have breaks its pair alone, whatever the pair's length.
            for skipped in ["####", "dGVz dA==", "dGVz\u{e9}", &"#".repeat(3000)] {
                assert_eq!(with(key, skipped), good, "{key}: {skipped}");
            }
            for text in [&b"a\nb"[..], b"a\tb", b"\x1b[2J", b"\x7f", b"\xff", "\u{85}".as_bytes()] {
                assert!(with(key, &base64(text)).is_empty(), "{key}: {text:?}");
            }
            // One bad value drops the report, though a good one follows it.
            let twice = format!("state=blocked:{key}=a:{key}=dGVzdA==");
            assert!(body(&twice).is_empty(), "{key}");
        }
    }

    #[test]
    fn a_key_or_a_sequence_over_its_limit_drops_the_whole_report() {
        let good = [report(Blocked, None, None, None)];
        assert_eq!(body(&format!("state=blocked:{}=1", "k".repeat(16))), good);
        assert!(body(&format!("state=blocked:{}=1", "k".repeat(17))).is_empty());
        let sized = |total: usize| {
            let mut bytes = b"\x1b]7501;state=blocked:x=".to_vec();
            bytes.resize(total - 2, b'y');
            bytes.extend(b"\x1b\\");
            assert_eq!(bytes.len(), total);
            bytes
        };
        assert_eq!(scan(&sized(4096)), good);
        assert!(scan(&sized(4097)).is_empty());
    }

    // What the program calls its work and what it asks are its own words: no mark holds them, so nothing after the
    // scanner can keep, log or send them.
    #[test]
    fn no_mark_holds_a_title_or_a_message() {
        let words = "Secret plan";
        let marks = body(&format!(
            "state=blocked:msg={0}:title={0}:app=codex",
            base64(words.as_bytes())
        ));
        assert_eq!(marks.len(), 1);
        let debug = format!("{marks:?}");
        assert!(
            !debug.contains("Secret") && !debug.contains(&base64(words.as_bytes())),
            "{debug}"
        );
    }

    #[test]
    fn a_report_cut_off_or_never_closed_is_none_and_the_next_one_is_read() {
        let next = b"\x1b]7501;state=idle\x1b\\";
        let want = [report(Idle, None, None, None)];
        for cut in [&b"\x18"[..], b"\x1a", b"\x1b[0m", b"\x1bc", b""] {
            let bytes = [b"\x1b]7501;state=blocked:app=codex", cut, next].concat();
            let marks: Vec<Mark> = scan(&bytes).into_iter().filter(|m| *m != Mark::FullReset).collect();
            assert_eq!(marks, want, "{cut:?}");
        }
        // Never closed: megabytes of it keep no more than one body, and the scanner reads on after them.
        let mut scanner = Osc133Scanner::default();
        assert!(scanner.scan(b"\x1b]7501;state=blocked:x=").is_empty());
        for _ in 0..64 {
            assert!(scanner.scan(&[b'y'; 65536]).is_empty());
        }
        assert!(scanner.scan(b"\x07").is_empty(), "too long, so nothing");
        assert_eq!(scanner.scan(next), want);
    }

    // Inside another string the bytes are that string's data: a harness's own title, or a sixel.
    #[test]
    fn a_report_inside_another_string_is_none() {
        assert!(scan(b"\x1bPq]7501;state=blocked\x1b\\").is_empty());
        assert!(scan(b"\x1b]0;]7501;state=blocked\x07").is_empty());
        for near in [
            "\x1b]750;state=blocked\x07",
            "\x1b]75011;state=blocked\x07",
            "\x1b]7501\x07",
            "\x1b]7501:state=blocked\x07",
        ] {
            assert!(scan(near.as_bytes()).is_empty(), "{near:?}");
        }
    }

    #[test]
    fn the_query_is_exactly_one_question_mark() {
        at_every_split(
            b"\x1b]7501;?\x07\x1b]7501;?\x1b\\",
            &[Mark::StatusQuery, Mark::StatusQuery],
        );
        for not in ["??", "?=x", " ?", "?;", "?:states=idle"] {
            assert!(body(not).is_empty(), "{not:?}");
        }
    }

    #[test]
    fn a_full_reset_is_a_mark_and_a_soft_one_is_none() {
        at_every_split(b"a\x1bcb", &[Mark::FullReset]);
        assert!(scan(b"\x1b[!p\x1b[?1049h\x1b[?1049l\x1b(0c").is_empty());
        assert!(scan(b"\x1bP\x1bc\x1b\\").is_empty(), "a string's own data");
    }

    // The nonce is for the shell's marks alone: a program's report is read in a tab whose shell attests its own.
    #[test]
    fn a_shell_that_attests_its_marks_changes_nothing() {
        let mut scanner = Osc133Scanner::with_nonce(Some("n0".into()));
        scanner.scan(b"\x1b]633;A;n0\x07\x1b]633;C;n0\x07");
        assert!(scanner.attests());
        assert_eq!(
            scanner.scan(b"\x1b]7501;?\x07\x1b]7501;state=blocked:app=codex\x07\x1bc"),
            [
                Mark::StatusQuery,
                report(Blocked, None, None, Some("codex")),
                Mark::FullReset
            ]
        );
    }
}
