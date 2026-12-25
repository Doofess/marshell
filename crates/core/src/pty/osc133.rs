//! Finds OSC 133 prompt and command marks (`ESC ] 133 ; X [; params] BEL|ST`) in shell output,
//! the typed command line a shell reports as `ESC ] 633 ; E ; <escaped text> BEL|ST`, and the directory it
//! reports as `ESC ] 9 ; 9 ; <path>` (cmd, or any shell) or `ESC ] 7 ; file://<host>/<percent-encoded path>`
//! (PowerShell, bash, zsh and fish). A report from another machine (OSC 7 with another host, or systemd's
//! `ESC ] 3008 ; start=…` context) is a remote report, never a local directory.
//! Also finds OSC 9 text, OSC 777 and kitty OSC 99 notifications, OSC 9;4 progress states, and bells
//! outside escape strings.
//! The scanner only reads: the bytes still go to the terminal unchanged, so xterm sees the marks too.

/// A shell integration mark, terminal notification, or bare bell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mark {
    PromptStart,
    CommandStart,
    Executed,
    Finished(Option<i32>),
    /// The command line the user entered, unescaped. Not yet trimmed or capped.
    CommandLine(String),
    /// The shell's current directory on this PC, decoded: from OSC 9;9, or from OSC 7 whose host is this PC.
    Cwd(String),
    /// Where a shell on another machine says it is: OSC 7 with another host, or OSC 3008. Never a local directory.
    Remote(RemoteReport),
    /// Trimmed notification text, capped at 200 characters.
    Notify(Option<String>),
    /// An OSC 9;4 progress state, 0 to 4: 0 clear, 1 normal, 2 error, 3 indeterminate, 4 paused.
    Progress(u8),
    Bell,
    /// The end mark a launch line writes once the harness it started returns to the shell
    /// (`ESC ] 633 ; P ; MarshellEnd=<secret> BEL|ST`), with the secret it was given. Only the session that launched
    /// it knows the secret, so only it can tell a real one from program output.
    HarnessEnd(String),
    /// The tab's shell sent its first mark with the tab's nonce (`Osc133Scanner::with_nonce`, #434): from here on only
    /// its attested marks say what it is doing and where it is. Before it, the tab keeps the rules of a tab without a
    /// nonce, so a shell whose integration never loads is not locked out of them. Comes once, ahead of the marks of the
    /// sequence that brought it.
    Attested,
    /// The shell's answer to one of Marshell's input keys (#450): `ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ST`, with
    /// the tab's nonce, from a shell that attests its marks. `seq` numbers the shell's answers, so a late one is never
    /// taken for the next.
    InputReply {
        seq: u64,
        state: String,
    },
}

/// What an attested prompt said of Marshell's input keys (#450), in the properties before its A.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct InputOffer {
    /// `MarshellInput=1`: the shell's binding is Marshell's.
    ready: bool,
    /// `MarshellInputSeq=<n>`: the last seq the shell answered with, so its next answer is `n + 1`.
    seq: Option<u64>,
    /// `MarshellInputWhy=<reason>`, with `MarshellInput=0`: why the keys aren't there.
    why: Option<String>,
}

/// A directory report from a shell on another machine, decoded. Each part is what the remote shell sent, and only
/// what it sent: OSC 7 gives a host and a directory, OSC 3008 may give a user, a host and a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteReport {
    /// Which sequence it came in.
    pub source: RemoteSource,
    pub user: Option<String>,
    pub host: Option<String>,
    pub directory: Option<String>,
}

/// The sequence a remote report came in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteSource {
    /// OSC 7, whose host is not one of this PC's names. A WSL distro with a host name of its own sends this for its
    /// local directory, so its tab may count that host as its own (`Registry::set_local_host`).
    FileUri,
    /// OSC 3008, systemd's context: always remote, whatever host it names.
    Context,
    /// OSC 9;9, or OSC 7 naming this PC, in a tab whose shell attests its own directory (`Osc133Scanner::with_nonce`),
    /// while that shell runs a program: the program's report, never the tab's directory.
    Unattested,
}

/// What a tab's shell is doing, by its own attested marks (`Osc133Scanner::with_nonce`): nothing attested yet, a
/// command running (an attested C), or at its prompt (an attested A). A D changes nothing (the second review's
/// amendment c).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShellState {
    #[default]
    Unknown,
    Run,
    Prompt,
}

/// What comes before the secret in a launch line's end mark: a VS Code style property (OSC 633;P), which the terminal
/// ignores and the recording drops with every other 633.
pub(crate) const HARNESS_END_PREFIX: &str = "633;P;MarshellEnd=";

const START: &[u8] = b"133;";
const START_LINE: &[u8] = b"633;E;";
const START_CWD9: &[u8] = b"9;9;";
const START_CWD7: &[u8] = b"7;";
const START_CONTEXT: &[u8] = b"3008;";
const START_NOTIFY: &[u8] = b"777;notify;";
const START_PROGRESS: &[u8] = b"9;4;";
const START_KITTY: &[u8] = b"99;";
const START_END: &[u8] = HARNESS_END_PREFIX.as_bytes();
/// The shell's own marks in a tab with a nonce, in VS Code's positional form with the nonce last (#434): the prompt
/// starts, a command starts, a command ended with its code, and the directory, percent-encoded as OSC 7's path is.
const START_ATTESTED_PROMPT: &[u8] = b"633;A;";
const START_ATTESTED_RUN: &[u8] = b"633;C;";
const START_ATTESTED_DONE: &[u8] = b"633;D;";
const START_ATTESTED_CWD: &[u8] = b"633;P;Cwd=";
/// What the shell's next prompt says of its C mark (#538): `1` when it will send one for the next command it runs.
const START_RUNS: &[u8] = b"633;P;MarshellRuns=";
/// What the shell's next prompt says of Marshell's input keys (#450), and its answer to one of them.
const START_INPUT: &[u8] = b"633;P;MarshellInput=";
const START_INPUT_SEQ: &[u8] = b"633;P;MarshellInputSeq=";
const START_INPUT_WHY: &[u8] = b"633;P;MarshellInputWhy=";
const START_INPUT_REPLY: &[u8] = b"633;Q;";
/// The longest state an input reply or reason carries: a word such as `no-buffer`.
const MAX_INPUT_WORD: usize = 32;
/// A mark is a few bytes; anything unterminated past this is not one of ours.
const MAX_CARRY: usize = 128;
/// A command line can be long, but a body past this is dropped.
const MAX_LINE_BODY: usize = 4096;
/// Windows' longest path, in UTF-16 units. A decoded directory (or host, or user) longer than this is no report: it
/// would only carry kilobytes into every tab snapshot.
const MAX_DIRECTORY_UNITS: usize = 32_767;
/// A directory report's bound: the longest path percent-encoded, at up to 9 bytes a unit (a 3-byte UTF-8 character
/// as three `%XX`), with room for the scheme, a host and OSC 3008's other fields. A body past this is dropped.
const MAX_DIRECTORY_BODY: usize = 9 * MAX_DIRECTORY_UNITS + 1024;
const MAX_NOTIFY_CHARS: usize = 200;

#[derive(Clone, Copy, PartialEq, Eq)]
enum StringKind {
    Osc,
    Other,
}

/// String framing survives across reads even when the bounded payload has been dropped.
#[derive(Default)]
pub struct Osc133Scanner {
    string: Option<StringKind>,
    escaped: bool,
    body: OscBody,
    /// The kitty notification whose last chunk has not come yet. At most one: a new id replaces it.
    kitty: Option<KittyPending>,
    /// The tab's nonce (#434), when its shell runs Marshell's script: only a mark that carries it is the shell's own.
    nonce: Option<String>,
    /// The shell has sent a mark with the nonce (`Mark::Attested`): from then on only attested marks count.
    attests: bool,
    /// What the attested marks say the shell is doing.
    state: ShellState,
    /// The shell has sent an attested C: its attested prompt is to be trusted then, or when it came with `marks_runs`,
    /// since a shell that never sends one (pwsh without PSReadLine, bash whose DEBUG trap is someone else's) would stay at
    /// it while a program runs.
    ran: bool,
    /// The `MarshellRuns` property read since the last attested A, which the next attested A takes (#538).
    runs_next: bool,
    /// The latest attested A came with `MarshellRuns=1`.
    marks_runs: bool,
    /// A command ended whose start never came: at an attested prompt with no C since, an attested D gave an exit code
    /// (#538, the owner's answer of 2026-12-25). From then on no `MarshellRuns` is believed, for the scanner's life, which
    /// is its shell's: each shell a tab starts has a scanner of its own.
    unseen_start: bool,
    /// The code of an attested D, which the attested A that follows reports: `Some(None)` for a D with no code.
    ended: Option<Option<i32>>,
    /// The parameter and intermediate bytes of the CSI sequence being read, `None` outside one. Only DECSET and DECRST
    /// of mode 2004 are read from it (`paste_since_prompt`).
    csi: Option<Vec<u8>>,
    /// The program asked for bracketed paste (`ESC[?2004h`) since the latest attested A or C, and hasn't turned it off
    /// since (#411): readline asks for it each time it starts reading a line, just after its prompt.
    paste: bool,
    /// The input properties read since the last attested A or C, which the next attested A takes (#450).
    input_next: InputOffer,
    /// What the latest attested A said of the input keys; cleared by an attested C.
    input: InputOffer,
}

/// A CSI sequence's parameters and intermediates are a few bytes; one longer than this is no mode change of ours.
const MAX_CSI: usize = 32;

impl Osc133Scanner {
    /// A scanner for a tab whose shell attests its own marks with `nonce` (the owner's ruling of 2026-12-09, #434).
    /// From the shell's first mark that carries it (`Mark::Attested`), only an OSC 633 A, C, D, E or `P;Cwd` mark that
    /// carries it is a prompt, command or directory mark; a plain OSC 133 mark changes nothing; and OSC 7, 9;9 and 3008
    /// are never the local directory. Until then, and with `None`, it scans as `default`.
    pub fn with_nonce(nonce: Option<String>) -> Self {
        Self {
            nonce,
            ..Self::default()
        }
    }

    /// Whether the shell has sent a mark with the tab's nonce yet (`Mark::Attested`).
    pub fn attests(&self) -> bool {
        self.attests
    }

    /// What the attested marks so far say the shell is doing. Always `Unknown` until the shell attests.
    pub fn state(&self) -> ShellState {
        self.state
    }

    /// Whether the shell has sent an attested C: its attested prompt is trusted then, or by `marks_runs`.
    pub fn ran(&self) -> bool {
        self.ran
    }

    /// Whether the shell said, in the properties before its latest attested A, that it will send a C for the next command
    /// it runs (`MarshellRuns=1`, #538): that prompt is trusted before the shell's first C. Never again once a command
    /// ended whose C didn't come (`unseen_start`), as in a PowerShell whose profile calls `[Console]::SetOut`: such a
    /// shell is then judged by `ran` alone, as one that never said it.
    pub fn marks_runs(&self) -> bool {
        self.marks_runs && !self.unseen_start
    }

    /// Whether the program asked for bracketed paste (DECSET 2004) after the shell's latest attested A, in the order
    /// the bytes came, and hasn't turned it off since (#411). False before the first attested A and after an attested
    /// C. A mode left on from before the A (a harness that was killed, a printed `ESC[?2004h`) doesn't count: PSReadLine
    /// never asks for it. Only `ESC[?…2004…h` and `l` are read, so a form it misses can only leave this false.
    pub fn paste_since_prompt(&self) -> bool {
        self.paste
    }

    /// The seq the shell last answered with, when its latest attested A offered Marshell's input keys
    /// (`MarshellInput=1`, #450) and no attested C came since: its next answer must carry one more. `None` otherwise.
    pub fn input_offer(&self) -> Option<u64> {
        if self.state != ShellState::Prompt || !self.input.ready {
            return None;
        }
        self.input.seq
    }

    /// Why the latest attested prompt said the input keys aren't there (`MarshellInputWhy`), as the shell said it.
    pub fn input_refused(&self) -> Option<&str> {
        if self.state != ShellState::Prompt || self.input.ready {
            return None;
        }
        self.input.why.as_deref()
    }

    /// A CSI sequence ended with `last`: DECSET or DECRST naming mode 2004 sets or clears `paste`.
    fn finish_csi(&mut self, last: u8) {
        let Some(body) = self.csi.take() else {
            return;
        };
        let on = match last {
            b'h' => true,
            b'l' => false,
            _ => return,
        };
        let Some(params) = body.strip_prefix(b"?") else {
            return;
        };
        // Only at the shell's attested prompt: before its first A, and after a C, nothing counts.
        if params.split(|&b| b == b';').any(|p| p == b"2004") {
            self.paste = on && self.state == ShellState::Prompt;
        }
    }

    pub fn scan(&mut self, bytes: &[u8]) -> Vec<Mark> {
        let mut marks = Vec::new();
        for &byte in bytes {
            if matches!(byte, 0x18 | 0x1a) {
                self.string = None;
                self.escaped = false;
                self.body = OscBody::default();
                self.csi = None;
                continue;
            }
            if let Some(body) = &mut self.csi {
                match byte {
                    0x20..=0x3f => {
                        if body.len() < MAX_CSI {
                            body.push(byte);
                        } else {
                            // Too long to be ours: read on to its end, where no `?` leads it.
                            body[0] = b'!';
                        }
                        continue;
                    }
                    0x40..=0x7e => {
                        self.finish_csi(byte);
                        continue;
                    }
                    // ESC aborts the sequence; any other control acts as it would outside one.
                    0x1b => self.csi = None,
                    _ => {}
                }
            }
            if self.escaped {
                self.escaped = false;
                if self.string.is_some() && byte == b'\\' {
                    if self.string == Some(StringKind::Osc) {
                        self.finish_body(&mut marks);
                    }
                    self.string = None;
                    continue;
                }
                if self.string == Some(StringKind::Other) {
                    // DCS/APC/PM/SOS only end at ST; other escapes are data.
                    self.escaped = byte == 0x1b;
                    continue;
                }
                // A non-ST escape aborts an OSC and may start another string.
                self.string = None;
                self.body = OscBody::default();
                match byte {
                    b']' => self.string = Some(StringKind::Osc),
                    b'P' | b'_' | b'^' | b'X' => self.string = Some(StringKind::Other),
                    b'[' => self.csi = Some(Vec::new()),
                    0x1b => self.escaped = true,
                    0x07 => marks.push(Mark::Bell),
                    _ => {}
                }
                continue;
            }
            match byte {
                0x1b => self.escaped = true,
                0x07 if self.string == Some(StringKind::Osc) => {
                    self.finish_body(&mut marks);
                    self.string = None;
                }
                0x07 if self.string.is_none() => marks.push(Mark::Bell),
                _ if self.string == Some(StringKind::Osc) => self.body.push(byte),
                _ => {}
            }
        }
        marks
    }

    fn finish_body(&mut self, marks: &mut Vec<Mark>) {
        match std::mem::take(&mut self.body) {
            OscBody::Legacy { start, carry } if start == START_KITTY => {
                marks.extend(kitty_chunk(&mut self.kitty, &carry));
            }
            OscBody::Legacy { start, carry } if self.attests || self.switches(start, &carry) => {
                if !self.attests {
                    self.attests = true;
                    marks.push(Mark::Attested);
                }
                self.finish_attested(start, &carry, marks)
            }
            body => marks.extend(body.finish()),
        }
    }

    /// Whether this body is the shell's first attested mark: an A, C, D, E or `P;Cwd` that carries the tab's nonce.
    fn switches(&self, start: &'static [u8], carry: &[u8]) -> bool {
        let Some(nonce) = self.nonce.as_deref().map(str::as_bytes) else {
            return false;
        };
        if start == START_ATTESTED_PROMPT || start == START_ATTESTED_RUN {
            carry == nonce
        } else if start == START_ATTESTED_DONE || start == START_ATTESTED_CWD || start == START_LINE {
            without_nonce(carry, nonce).is_some()
        } else {
            false
        }
    }

    /// A body in a tab whose shell attests its marks. The shell's own marks count only with the nonce; every other kind
    /// is read as before, except the prompt marks of OSC 133 (never the shell's own here) and the folder reports that
    /// aren't attested.
    fn finish_attested(&mut self, start: &'static [u8], carry: &[u8], marks: &mut Vec<Mark>) {
        let nonce = self.nonce.as_deref().unwrap_or_default().as_bytes();
        if start == START_ATTESTED_PROMPT {
            if carry == nonce {
                // Only a D with a code ends a command: an empty Enter or a Ctrl+C sends one without, and a prompt drawn
                // again none. One ahead of the first prompt ends nothing typed there, though PowerShell's has a code.
                if self.state == ShellState::Prompt && matches!(self.ended, Some(Some(_))) {
                    self.unseen_start = true;
                }
                self.state = ShellState::Prompt;
                self.paste = false;
                // The properties since the last A or C are this prompt's; an A without them offers nothing.
                self.input = std::mem::take(&mut self.input_next);
                self.marks_runs = std::mem::take(&mut self.runs_next);
                if let Some(code) = self.ended.take() {
                    marks.push(Mark::Finished(code));
                }
                marks.push(Mark::PromptStart);
            }
        } else if start == START_ATTESTED_RUN {
            if carry == nonce {
                self.state = ShellState::Run;
                self.paste = false;
                self.ran = true;
                self.ended = None;
                self.input = InputOffer::default();
                self.input_next = InputOffer::default();
                marks.push(Mark::Executed);
            }
        } else if start == START_RUNS {
            if let Some(value) = without_nonce(carry, nonce) {
                self.runs_next = value == b"1";
            }
        } else if start == START_INPUT || start == START_INPUT_SEQ || start == START_INPUT_WHY {
            // #450: what the shell's next prompt says of Marshell's input keys. A malformed one leaves no offer.
            let Some(value) = without_nonce(carry, nonce).and_then(|v| std::str::from_utf8(v).ok()) else {
                return;
            };
            let next = &mut self.input_next;
            if start == START_INPUT {
                next.ready = value == "1";
            } else if start == START_INPUT_SEQ {
                next.seq = value.parse().ok();
            } else if is_input_word(value) {
                next.why = Some(value.to_string());
            }
        } else if start == START_INPUT_REPLY {
            // #450: `<seq>;<state>;<nonce>`.
            let Some((seq, state)) = without_nonce(carry, nonce)
                .and_then(|v| std::str::from_utf8(v).ok())
                .and_then(|v| v.split_once(';'))
            else {
                return;
            };
            let (Ok(seq), true) = (seq.parse::<u64>(), is_input_word(state)) else {
                return;
            };
            // Every answer moves the seq on: a later query's answer carries more.
            if self.input.seq.is_some_and(|last| last < seq) {
                self.input.seq = Some(seq);
            }
            marks.push(Mark::InputReply {
                seq,
                state: state.to_string(),
            });
        } else if start == START_ATTESTED_DONE {
            // The code is noted, not reported: only the A that follows ends the command.
            if let Some(code) = without_nonce(carry, nonce) {
                self.ended = Some(std::str::from_utf8(code).ok().and_then(|c| c.parse::<i32>().ok()));
            }
        } else if start == START_ATTESTED_CWD {
            marks.extend(without_nonce(carry, nonce).and_then(local_path).map(Mark::Cwd));
        } else if start == START_LINE {
            marks.extend(without_nonce(carry, nonce).map(|line| Mark::CommandLine(unescape(line))));
        } else if start == START {
            // Another shell's prompt marks, or a theme's: they reach the terminal, and change nothing here.
        } else if start == START_CWD9 || start == START_CWD7 || start == START_CONTEXT {
            // At a prompt the shell is trusted at (`ran`), a background writer's. At one it isn't, a program's.
            if self.state == ShellState::Prompt && self.ran {
                return;
            }
            let body = OscBody::Legacy {
                start,
                carry: carry.to_vec(),
            };
            marks.extend(body.finish().map(|mark| match mark {
                Mark::Cwd(directory) => Mark::Remote(RemoteReport {
                    source: RemoteSource::Unattested,
                    user: None,
                    host: None,
                    directory: Some(directory),
                }),
                other => other,
            }));
        } else {
            let body = OscBody::Legacy {
                start,
                carry: carry.to_vec(),
            };
            marks.extend(body.finish());
        }
    }
}

/// A state or reason in an input reply or property (#450): a short word of lower-case letters, digits and `-`.
fn is_input_word(word: &str) -> bool {
    !word.is_empty()
        && word.len() <= MAX_INPUT_WORD
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `carry` up to its last `;` when what follows it is `nonce`, as VS Code's positional form puts it.
fn without_nonce<'a>(carry: &'a [u8], nonce: &[u8]) -> Option<&'a [u8]> {
    let at = carry.iter().rposition(|&b| b == b';')?;
    (&carry[at + 1..] == nonce).then_some(&carry[..at])
}

enum OscBody {
    Prefix(Vec<u8>),
    Legacy { start: &'static [u8], carry: Vec<u8> },
    Notify(NotificationText),
    Title(NotificationText),
    Ignore,
}

impl Default for OscBody {
    fn default() -> Self {
        Self::Prefix(Vec::new())
    }
}

impl OscBody {
    fn push(&mut self, byte: u8) {
        match self {
            Self::Prefix(prefix) => {
                if prefix == b"9;" && !byte.is_ascii_digit() {
                    let mut text = NotificationText::default();
                    text.push(byte);
                    *self = Self::Notify(text);
                    return;
                }
                prefix.push(byte);
                let starts = [
                    START,
                    START_LINE,
                    START_CWD9,
                    START_CWD7,
                    START_CONTEXT,
                    START_NOTIFY,
                    START_PROGRESS,
                    START_KITTY,
                    START_END,
                    START_ATTESTED_PROMPT,
                    START_ATTESTED_RUN,
                    START_ATTESTED_DONE,
                    START_ATTESTED_CWD,
                    START_RUNS,
                    START_INPUT,
                    START_INPUT_SEQ,
                    START_INPUT_WHY,
                    START_INPUT_REPLY,
                ];
                if let Some(start) = starts.into_iter().find(|start| *start == prefix) {
                    *self = if start == START_NOTIFY {
                        Self::Title(NotificationText::default())
                    } else {
                        Self::Legacy {
                            start,
                            carry: Vec::new(),
                        }
                    };
                } else if !starts.iter().any(|start| start.starts_with(prefix)) {
                    *self = Self::Ignore;
                }
            }
            Self::Legacy { start, carry } => {
                let limit = if [
                    START,
                    START_PROGRESS,
                    START_END,
                    START_ATTESTED_PROMPT,
                    START_ATTESTED_RUN,
                    START_ATTESTED_DONE,
                    START_RUNS,
                    START_INPUT,
                    START_INPUT_SEQ,
                    START_INPUT_WHY,
                    START_INPUT_REPLY,
                ]
                .contains(start)
                {
                    MAX_CARRY
                } else if [START_CWD9, START_CWD7, START_CONTEXT, START_ATTESTED_CWD].contains(start) {
                    MAX_DIRECTORY_BODY
                } else {
                    MAX_LINE_BODY
                };
                if carry.len() < limit {
                    carry.push(byte);
                } else {
                    *self = Self::Ignore;
                }
            }
            Self::Title(text) if byte == b';' => {
                // A blank title leaves just the body.
                if text.chars > 0 {
                    text.push(b':');
                    text.push(b' ');
                }
                *self = Self::Notify(std::mem::take(text));
            }
            Self::Title(text) => text.push(byte),
            Self::Notify(text) => text.push(byte),
            Self::Ignore => {}
        }
    }

    fn finish(self) -> Option<Mark> {
        let text = match self {
            Self::Legacy { start, carry } => {
                return if start == START {
                    parse(&carry)
                } else if start == START_LINE {
                    Some(Mark::CommandLine(unescape(&carry)))
                } else if start == START_CWD9 {
                    cwd_from_osc9(&carry)
                } else if start == START_PROGRESS {
                    progress(&carry)
                } else if start == START_END {
                    (!carry.is_empty()).then(|| Mark::HarnessEnd(String::from_utf8_lossy(&carry).into_owned()))
                } else if start == START_KITTY {
                    // Kitty chunks need the scanner's pending notification: `finish_body` takes them.
                    None
                } else if start == START_CONTEXT {
                    context_from_osc3008(&carry)
                } else if start == START_CWD7 {
                    cwd_from_osc7(&carry)
                } else {
                    // An attested mark (`Osc133Scanner::with_nonce`) in a tab without a nonce: nobody's.
                    None
                };
            }
            Self::Prefix(prefix) if prefix == b"9;" => String::new(),
            Self::Notify(text) => text.finish(),
            _ => return None,
        };
        Some(Mark::Notify((!text.is_empty()).then_some(text)))
    }
}

/// Keeps only the first 200 trimmed characters and an incomplete UTF-8 character.
#[derive(Default)]
struct NotificationText {
    text: String,
    chars: usize,
    trimmed_end: usize,
    pending: Vec<u8>,
}

impl NotificationText {
    fn push(&mut self, byte: u8) {
        if self.pending.is_empty() && byte.is_ascii() {
            self.push_char(char::from(byte));
            return;
        }
        self.pending.push(byte);
        while !self.pending.is_empty() {
            let (character, consumed) = match std::str::from_utf8(&self.pending) {
                Ok(text) => {
                    let character = text.chars().next().unwrap();
                    (character, character.len_utf8())
                }
                Err(error) => match error.error_len() {
                    Some(len) => ('\u{fffd}', len),
                    None => break,
                },
            };
            self.pending.drain(..consumed);
            self.push_char(character);
        }
    }

    fn push_char(&mut self, character: char) {
        if self.chars == 0 && character.is_whitespace() {
            return;
        }
        if self.chars < MAX_NOTIFY_CHARS {
            self.text.push(character);
            self.chars += 1;
        }
        // A non-space beyond the cap makes any retained spaces internal, not trailing.
        if !character.is_whitespace() {
            self.trimmed_end = self.text.len();
        }
    }

    fn finish(mut self) -> String {
        if !self.pending.is_empty() {
            self.push_char('\u{fffd}');
        }
        self.text.truncate(self.trimmed_end);
        self.text
    }
}

fn parse(body: &[u8]) -> Option<Mark> {
    let (&kind, rest) = body.split_first()?;
    if !rest.is_empty() && rest[0] != b';' {
        return None;
    }
    match kind {
        b'A' => Some(Mark::PromptStart),
        b'B' => Some(Mark::CommandStart),
        b'C' => Some(Mark::Executed),
        b'D' => {
            let code = rest
                .get(1..)
                .and_then(|p| p.split(|&b| b == b';').next())
                .and_then(|p| std::str::from_utf8(p).ok())
                .and_then(|p| p.parse::<i32>().ok());
            Some(Mark::Finished(code))
        }
        _ => None,
    }
}

/// The state of `9;4;<state>[;<progress>]`: a single digit 0 to 4. Anything else is not a mark.
fn progress(body: &[u8]) -> Option<Mark> {
    let state = body.split(|&b| b == b';').next()?;
    match state {
        [digit @ b'0'..=b'4'] => Some(Mark::Progress(digit - b'0')),
        _ => None,
    }
}

/// A kitty notification still waiting for its last chunk.
struct KittyPending {
    id: Vec<u8>,
    title: NotificationText,
    body: NotificationText,
}

fn split_at_byte(bytes: &[u8], separator: u8) -> Option<(&[u8], &[u8])> {
    let at = bytes.iter().position(|&b| b == separator)?;
    Some((&bytes[..at], &bytes[at + 1..]))
}

/// Folds one `99;<metadata>;<payload>` body into the pending notification. The chunk that is not
/// `d=0` emits it. A chunk with another id replaces the pending one when it is not final, and is
/// emitted alone when it is. An invalid chunk drops its own id's pending text.
fn kitty_chunk(pending: &mut Option<KittyPending>, body: &[u8]) -> Option<Mark> {
    let (metadata, payload) = split_at_byte(body, b';')?;
    let (mut id, mut more, mut is_body, mut base64) = (&b""[..], false, false, false);
    for pair in metadata.split(|&b| b == b':') {
        match split_at_byte(pair, b'=') {
            Some((b"i", value)) => id = value,
            Some((b"d", value)) => more = value == b"0",
            Some((b"e", value)) => base64 = value == b"1",
            Some((b"p", b"title")) => is_body = false,
            Some((b"p", b"body")) => is_body = true,
            // Close, query, icon and every other payload kind is not text for us.
            Some((b"p", _)) => return None,
            _ => {}
        }
    }
    let decoded;
    let payload = if base64 {
        let Some(bytes) = decode_base64(payload) else {
            if pending.as_ref().is_some_and(|note| note.id == id) {
                *pending = None;
            }
            return None;
        };
        decoded = bytes;
        &decoded[..]
    } else {
        payload
    };
    let mut note = match pending.take() {
        Some(note) if note.id == id => note,
        other => {
            // Another id is pending. A final chunk is its own notification and leaves it be.
            if !more {
                *pending = other;
            }
            KittyPending {
                id: id.to_vec(),
                title: NotificationText::default(),
                body: NotificationText::default(),
            }
        }
    };
    let part = if is_body { &mut note.body } else { &mut note.title };
    payload.iter().for_each(|&byte| part.push(byte));
    if more {
        *pending = Some(note);
        return None;
    }
    let (title, body) = (note.title.finish(), note.body.finish());
    let mut text = match (title.is_empty(), body.is_empty()) {
        (false, false) => format!("{title}: {body}"),
        (true, _) => body,
        (_, true) => title,
    };
    if let Some((end, _)) = text.char_indices().nth(MAX_NOTIFY_CHARS) {
        text.truncate(end);
        text.truncate(text.trim_end().len());
    }
    Some(Mark::Notify((!text.is_empty()).then_some(text)))
}

/// Standard base64, with or without `=` padding. None for any other byte or an impossible length.
fn decode_base64(text: &[u8]) -> Option<Vec<u8>> {
    let text = text
        .strip_suffix(b"==")
        .or_else(|| text.strip_suffix(b"="))
        .unwrap_or(text);
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0u32);
    for &byte in text {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    Some(out)
}

/// The body of `9;9;<path>`, without the quotes some shells put around it. The path is raw, so it is taken only as
/// clean text (`clean_text`).
fn cwd_from_osc9(body: &[u8]) -> Option<Mark> {
    let body = body.strip_prefix(b"\"").unwrap_or(body);
    let body = body.strip_suffix(b"\"").unwrap_or(body);
    let path = clean_text(body.to_vec())?;
    (!path.is_empty()).then_some(Mark::Cwd(path))
}

/// The body of `7;file://<host>/<path>`, with the host and the path percent-decoded strictly: anything that can't be
/// decoded cleanly is no report at all. A drive path (`/C:/x`, `/C:\x`) or a UNC path (`/\\server\share`) loses its
/// leading slash, so a Windows path comes back as the shell gave it.
fn cwd_from_osc7(body: &[u8]) -> Option<Mark> {
    let after_scheme = body.strip_prefix(b"file://")?;
    let slash = after_scheme.iter().position(|&b| b == b'/')?;
    let host = percent_decode(&after_scheme[..slash])?;
    let path = local_path(&after_scheme[slash..])?;
    Some(if super::this_pc::is_this_pc(&host) {
        Mark::Cwd(path)
    } else {
        Mark::Remote(RemoteReport {
            source: RemoteSource::FileUri,
            user: None,
            host: Some(host),
            directory: Some(path),
        })
    })
}

/// The path of a `file://` URI, from its first `/`: OSC 7's, and an attested `633;P;Cwd=` mark's, which the scripts
/// encode the same way. Percent-decoded strictly (`percent_decode`); a drive path (`/C:/x`, `/C:\x`) or a UNC path
/// (`/\\server\share`) loses its leading slash, so a Windows path comes back as the shell gave it.
fn local_path(encoded: &[u8]) -> Option<String> {
    if encoded.first() != Some(&b'/') {
        return None;
    }
    let mut path = percent_decode(encoded)?;
    let b = path.as_bytes();
    if (b.len() >= 3 && b[1].is_ascii_alphabetic() && b[2] == b':') || path.starts_with(r"/\\") {
        path.remove(0);
    }
    Some(path)
}

/// The body of `3008;start=<id>;<key>=<value>;…` (systemd's OSC 3008 context): its `user`, `hostname` and `cwd`, each
/// unescaped strictly (`\xHH` is the byte HH, and any other backslash spoils the report). Always a remote report,
/// whatever host it names: nothing but OSC 9;9 and OSC 7 sets a local directory. None for an `end=`, and for a start
/// that names none of the three.
fn context_from_osc3008(body: &[u8]) -> Option<Mark> {
    let mut fields = body.split(|&b| b == b';');
    fields.next()?.strip_prefix(b"start=")?;
    let mut report = RemoteReport {
        source: RemoteSource::Context,
        user: None,
        host: None,
        directory: None,
    };
    for field in fields {
        let Some((key, value)) = split_at_byte(field, b'=') else {
            continue;
        };
        let slot = match key {
            b"user" => &mut report.user,
            b"hostname" => &mut report.host,
            b"cwd" => &mut report.directory,
            _ => continue,
        };
        if slot.is_none() {
            *slot = Some(unescape_strict(value)?);
        }
    }
    (report.user.is_some() || report.host.is_some() || report.directory.is_some()).then_some(Mark::Remote(report))
}

/// Undoes `\xHH` escaping strictly: any other backslash, or text that isn't clean (`clean_text`), is None.
fn unescape_strict(text: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'\\' {
            if text.get(i + 1) != Some(&b'x') {
                return None;
            }
            out.push(hex_byte(text.get(i + 2..i + 4)?)?);
            i += 4;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    clean_text(out)
}

/// Percent-decodes `text` strictly: each `%` starts two hex digits, and the result is clean text (`clean_text`).
fn percent_decode(text: &[u8]) -> Option<String> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        if text[i] == b'%' {
            out.push(hex_byte(text.get(i + 1..i + 3)?)?);
            i += 3;
        } else {
            out.push(text[i]);
            i += 1;
        }
    }
    clean_text(out)
}

/// Two hex digits as a byte.
fn hex_byte(hex: &[u8]) -> Option<u8> {
    let digit = |b: &u8| char::from(*b).to_digit(16);
    Some((digit(hex.first()?)? * 16 + digit(hex.get(1)?)?) as u8)
}

/// The bytes as text, when they are UTF-8, hold no control character (C0, DEL or C1) and are no longer than Windows'
/// longest path (`MAX_DIRECTORY_UNITS`). A directory name holding a control character is never taken: once printed,
/// it could end a sequence early or start a new one.
fn clean_text(bytes: Vec<u8>) -> Option<String> {
    let text = String::from_utf8(bytes).ok()?;
    is_clean(&text).then_some(text)
}

/// Whether reported text holds no control character (C0, DEL or C1), no bidi override or isolate character
/// (`is_bidi_override`) and is no longer than Windows' longest path (`MAX_DIRECTORY_UNITS`): the rule for a directory a
/// shell reports, and for one a harness reports (`Registry::report_harness`).
pub fn is_clean(text: &str) -> bool {
    !text.chars().any(|c| c.is_control() || is_bidi_override(c)) && text.encode_utf16().count() <= MAX_DIRECTORY_UNITS
}

/// A bidi embedding, override or isolate character (U+202A to U+202E, U+2066 to U+2069): one in a name can make it
/// display as another path (the owner's ruling of 2026-12-08). They are format characters, not control ones. The
/// zero-width joiner and non-joiner are not among them: real names use them.
fn is_bidi_override(c: char) -> bool {
    matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// Undoes the shell's escaping: `\\` is a backslash and `\xHH` is the byte HH. Any other
/// backslash stays as it is. Invalid UTF-8 is decoded lossily.
fn unescape(body: &[u8]) -> String {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0;
    while i < body.len() {
        if body[i] == b'\\' {
            if body.get(i + 1) == Some(&b'\\') {
                out.push(b'\\');
                i += 2;
                continue;
            }
            if body.get(i + 1) == Some(&b'x')
                && let Some(hex) = body.get(i + 2..i + 4)
                && hex.iter().all(u8::is_ascii_hexdigit)
                && let Some(byte) = std::str::from_utf8(hex)
                    .ok()
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(byte);
                i += 4;
                continue;
            }
        }
        out.push(body[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(bytes: &[u8]) -> Vec<Mark> {
        Osc133Scanner::default().scan(bytes)
    }

    #[test]
    fn osc9_text_is_a_notification() {
        for bytes in [&b"\x1b]9;Build done\x07"[..], &b"\x1b]9;Build done\x1b\\"[..]] {
            assert_eq!(scan(bytes), [Mark::Notify(Some("Build done".into()))]);
        }
        assert_eq!(scan(b"\x1b]9;  done \t\x07"), [Mark::Notify(Some("done".into()))]);
        assert_eq!(scan(b"\x1b]9; \t\x07"), [Mark::Notify(None)]);
        assert_eq!(scan(b"\x1b]9;a\xffb\x07"), [Mark::Notify(Some("a\u{fffd}b".into()))]);
    }

    #[test]
    fn osc9_9_and_osc9_4_are_not_notifications() {
        assert_eq!(scan(b"\x1b]9;9;C:\\work\x07"), [Mark::Cwd("C:\\work".into())]);
        for digit in b'0'..=b'9' {
            let bytes = format!("\x1b]9;{};\x07", char::from(digit));
            assert!(scan(bytes.as_bytes()).is_empty());
        }
    }

    #[test]
    fn osc_9_4_progress_is_a_mark() {
        assert_eq!(scan(b"\x1b]9;4;1;50\x07"), [Mark::Progress(1)]);
        assert_eq!(scan(b"\x1b]9;4;0\x07"), [Mark::Progress(0)]);
        assert_eq!(scan(b"\x1b]9;4;3\x1b\\"), [Mark::Progress(3)]);
        for (tail, state) in [("2;10", 2), ("4;", 4), ("1;", 1)] {
            assert_eq!(scan(format!("\x1b]9;4;{tail}\x07").as_bytes()), [Mark::Progress(state)]);
        }
        for bad in ["9", "5", "10", "x", "", "-1", "1x;50"] {
            assert!(scan(format!("\x1b]9;4;{bad}\x07").as_bytes()).is_empty(), "{bad:?}");
        }
        // A bare 9;4 is not progress, and 9 free text is still a notification.
        assert!(scan(b"\x1b]9;4\x07").is_empty());
        assert_eq!(
            scan(b"\x1b]9;Build done\x07"),
            [Mark::Notify(Some("Build done".into()))]
        );
    }

    #[test]
    fn osc_9_4_progress_survives_split_reads() {
        assert_split(b"a\x1b]9;4;1;50\x07b", &[Mark::Progress(1)]);
        assert_split(b"a\x1b]9;4;0\x1b\\b", &[Mark::Progress(0)]);
        assert_split(b"\x1b]9;4;7\x07\x1b]9;4;4\x07", &[Mark::Progress(4)]);
        // An oversized body is dropped and the scanner recovers.
        let mut s = Osc133Scanner::default();
        let mut long = b"\x1b]9;4;1;".to_vec();
        long.extend(std::iter::repeat_n(b'5', 1000));
        assert!(s.scan(&long).is_empty());
        assert_eq!(s.scan(b"\x07\x1b]133;A\x07"), [Mark::PromptStart]);
    }

    #[test]
    fn osc_99_notifications() {
        // A single chunk is a title.
        for end in ["\x07", "\x1b\\"] {
            assert_eq!(
                scan(format!("\x1b]99;;Build done{end}").as_bytes()),
                [Mark::Notify(Some("Build done".into()))]
            );
        }
        assert_eq!(
            scan(b"\x1b]99;i=1:d=1:p=body;only body\x07"),
            [Mark::Notify(Some("only body".into()))]
        );
        // A d=0 chunk waits for the final one, which joins title and body.
        let mut s = Osc133Scanner::default();
        assert!(s.scan(b"\x1b]99;i=7:d=0:p=title;Tests\x1b\\").is_empty());
        assert!(s.scan(b"\x1b]9;4;9\x07").is_empty());
        assert_eq!(
            s.scan(b"\x1b]99;i=7:p=body;All green\x1b\\"),
            [Mark::Notify(Some("Tests: All green".into()))]
        );
        // The pending notification is gone once emitted.
        assert_eq!(s.scan(b"\x1b]99;i=7;again\x07"), [Mark::Notify(Some("again".into()))]);
        // Title chunks accumulate, and the body may come first.
        assert_eq!(
            scan(b"\x1b]99;i=2:d=0:p=body;Done\x07\x1b]99;i=2:d=0;Te\x07\x1b]99;i=2;sts\x07"),
            [Mark::Notify(Some("Tests: Done".into()))]
        );
        // A base64 payload is decoded, with or without padding.
        assert_eq!(scan(b"\x1b]99;e=1;SGVsbG8=\x07"), [Mark::Notify(Some("Hello".into()))]);
        assert_eq!(scan(b"\x1b]99;e=1;SGVsbG8\x07"), [Mark::Notify(Some("Hello".into()))]);
        assert_eq!(
            scan(b"\x1b]99;e=1:p=body;8J+mgA==\x07"),
            [Mark::Notify(Some("\u{1f980}".into()))]
        );
        // Invalid base64, a p value that is not title or body, and no separator give nothing.
        assert!(scan(b"\x1b]99;e=1;SGV$bG8=\x07").is_empty());
        assert!(scan(b"\x1b]99;e=1;S\x07").is_empty());
        assert!(scan(b"\x1b]99;p=close;x\x07").is_empty());
        assert!(scan(b"\x1b]99;p=?;x\x07").is_empty());
        assert!(scan(b"\x1b]99;no separator\x07").is_empty());
    }

    #[test]
    fn osc_99_keeps_one_pending_notification_and_caps_the_text() {
        // A new id replaces the pending one, so the first id's final chunk stands alone.
        let mut s = Osc133Scanner::default();
        assert!(s.scan(b"\x1b]99;i=1:d=0:p=title;one\x07").is_empty());
        assert!(s.scan(b"\x1b]99;i=2:d=0:p=title;two\x07").is_empty());
        assert_eq!(
            s.scan(b"\x1b]99;i=1:p=body;late\x07"),
            [Mark::Notify(Some("late".into()))]
        );
        assert_eq!(
            s.scan(b"\x1b]99;i=2:p=body;b\x07"),
            [Mark::Notify(Some("two: b".into()))]
        );
        // Chunks that never end cannot grow the text past the cap.
        let mut s = Osc133Scanner::default();
        for _ in 0..50 {
            assert!(
                s.scan(format!("\x1b]99;i=1:d=0;{}\x07", "x".repeat(100)).as_bytes())
                    .is_empty()
            );
        }
        assert_eq!(
            s.scan(b"\x1b]99;i=1:p=body;b\x07"),
            [Mark::Notify(Some("x".repeat(200)))]
        );
        for character in ["x", "界", "🦀"] {
            let bytes = format!("\x1b]99;;{}\x07", character.repeat(500));
            assert_split(bytes.as_bytes(), &[Mark::Notify(Some(character.repeat(200)))]);
        }
    }

    #[test]
    fn osc_99_survives_split_reads() {
        assert_split(b"a\x1b]99;;Build done\x07b", &[Mark::Notify(Some("Build done".into()))]);
        assert_split(b"\x1b]99;e=1;SGVsbG8=\x1b\\", &[Mark::Notify(Some("Hello".into()))]);
        assert_split(
            b"\x1b]99;i=3:d=0:p=title;Tests\x07\x1b]99;i=3:p=body;Green\x1b\\",
            &[Mark::Notify(Some("Tests: Green".into()))],
        );
    }

    #[test]
    fn osc777_notify_joins_title_and_body() {
        assert_eq!(
            scan(b"\x1b]777;notify;Tests;All green\x07"),
            [Mark::Notify(Some("Tests: All green".into()))]
        );
        assert_eq!(
            scan(b"\x1b]777;notify;;All;green\x1b\\"),
            [Mark::Notify(Some("All;green".into()))]
        );
        assert_eq!(scan(b"\x1b]777;notify;; \x07"), [Mark::Notify(None)]);
        assert!(scan(b"\x1b]777;notify;missing body\x07").is_empty());
    }

    #[test]
    fn bare_bel_is_a_bell() {
        assert_eq!(scan(b"abc\x07def"), [Mark::Bell]);
        assert_eq!(scan(b"\x07\x07"), [Mark::Bell, Mark::Bell]);
    }

    #[test]
    fn bel_ending_a_title_osc_is_not_a_bell() {
        assert!(scan(b"\x1b]0;title\x07\x1b]2;t\x07").is_empty());
        assert!(scan(b"\x1b]8;;https://x\x07text\x1b]8;;\x07").is_empty());
    }

    #[test]
    fn bel_inside_a_dcs_is_not_a_bell() {
        for start in *b"P_^X" {
            let bytes = [0x1b, start, b'a', 0x07, b'b', 0x1b, b'\\'];
            assert!(scan(&bytes).is_empty());
            let mut bytes = vec![0x1b, start];
            bytes.extend_from_slice(b"\x1b]9;still data\x07\x1b\x1b\\\x07");
            assert_split(&bytes, &[Mark::Bell]);
        }
    }

    fn assert_split(bytes: &[u8], expected: &[Mark]) {
        for cut in 0..=bytes.len() {
            let mut s = Osc133Scanner::default();
            let mut out = s.scan(&bytes[..cut]);
            out.extend(s.scan(&bytes[cut..]));
            assert_eq!(out, expected, "cut at {cut}");
        }
        let mut s = Osc133Scanner::default();
        let out: Vec<_> = bytes
            .iter()
            .flat_map(|byte| s.scan(std::slice::from_ref(byte)))
            .collect();
        assert_eq!(out, expected, "one byte at a time");
    }

    #[test]
    fn sequence_split_across_reads_is_seen_once() {
        for end in ["\x07", "\x1b\\"] {
            assert_split(
                format!("\x1b]9;Build done{end}").as_bytes(),
                &[Mark::Notify(Some("Build done".into()))],
            );
            assert_split(format!("\x1b]0;t{end}\x07").as_bytes(), &[Mark::Bell]);
            assert_split(format!("\x1b]0;{}{end}\x07", "x".repeat(500)).as_bytes(), &[Mark::Bell]);
            assert_split(
                format!("\x1b]8;;https://{}{end}\x07", "x".repeat(500)).as_bytes(),
                &[Mark::Bell],
            );
        }
        for start in ['P', '_', '^', 'X'] {
            assert_split(
                format!("\x1b{start}{}\x07data\x1b\\\x07", "x".repeat(500)).as_bytes(),
                &[Mark::Bell],
            );
        }
        assert_split(
            "\x1b]777;notify;Tests;All;green\x1b\\".as_bytes(),
            &[Mark::Notify(Some("Tests: All;green".into()))],
        );
    }

    #[test]
    fn notification_text_is_capped() {
        for character in ["x", "界", "🦀"] {
            let bytes = format!("\x1b]9;{}\x07", character.repeat(500));
            assert_split(bytes.as_bytes(), &[Mark::Notify(Some(character.repeat(200)))]);
        }
        let bytes = format!("\x1b]777;notify;{};{}\x1b\\", "界".repeat(100), "🦀".repeat(500));
        assert_split(
            bytes.as_bytes(),
            &[Mark::Notify(Some(format!("{}: {}", "界".repeat(100), "🦀".repeat(98))))],
        );
        let bytes = format!("\x1b]777;notify;{};body\x07", "界".repeat(500));
        assert_split(bytes.as_bytes(), &[Mark::Notify(Some("界".repeat(200)))]);
    }

    #[test]
    fn notification_trimming_precedes_the_character_cap() {
        let text = format!("{}{}z", "x".repeat(199), " ".repeat(500));
        let expected = [Mark::Notify(Some(format!("{} ", "x".repeat(199))))];
        assert_split(format!("\x1b]9;{text}\x07").as_bytes(), &expected);
        assert_split(format!("\x1b]777;notify;;{text}\x07").as_bytes(), &expected);
        assert_split(
            b"\x1b]777;notify; Tests ; All green \x07",
            &[Mark::Notify(Some("Tests :  All green".into()))],
        );
    }

    #[test]
    fn notification_utf8_is_decoded_lossily_across_reads() {
        for body in [&b"a\xffb"[..], &b"\xf0\x9f"[..], &b"\xe2\x82x\xff\xc0\xaf"[..]] {
            let mut bytes = b"\x1b]9;".to_vec();
            bytes.extend_from_slice(body);
            bytes.push(0x07);
            assert_split(
                &bytes,
                &[Mark::Notify(Some(String::from_utf8_lossy(body).into_owned()))],
            );
        }
        assert_split(
            "\x1b]9;\u{2003}🦀界\u{2003}\x07".as_bytes(),
            &[Mark::Notify(Some("🦀界".into()))],
        );
    }

    #[test]
    fn long_strings_keep_framing_and_notifications_stay_bounded() {
        for start in ["\x1b]0;", "\x1b]8;;", "\x1bP", "\x1b_", "\x1b^", "\x1bX"] {
            let bytes = format!("{start}{}\x07\x1b\\\x07", "x".repeat(10_000));
            for size in [1, 127, 4096, bytes.len()] {
                let mut s = Osc133Scanner::default();
                let out: Vec<_> = bytes.as_bytes().chunks(size).flat_map(|chunk| s.scan(chunk)).collect();
                assert_eq!(out, [Mark::Bell]);
            }
        }
        for start in ["\x1b]9;", "\x1b]777;notify;;"] {
            let bytes = format!("{start}{}{}\x07", " ".repeat(10_000), "🦀".repeat(10_000));
            let mut s = Osc133Scanner::default();
            let out: Vec<_> = bytes.as_bytes().chunks(127).flat_map(|chunk| s.scan(chunk)).collect();
            assert_eq!(out, [Mark::Notify(Some("🦀".repeat(200)))]);
        }
    }

    #[test]
    fn legacy_payload_limits_survive_split_terminators() {
        for (start, body, expected) in [
            ("133;", format!("A;{}", "x".repeat(MAX_CARRY - 2)), Mark::PromptStart),
            (
                "633;E;",
                "x".repeat(MAX_LINE_BODY),
                Mark::CommandLine("x".repeat(MAX_LINE_BODY)),
            ),
            // A directory report's body fills its bound only with fields Marshell doesn't read: its directory stays
            // within Windows' longest path.
            (
                "3008;",
                format!(
                    "start=1;machineid={};cwd=/{}",
                    "m".repeat(MAX_DIRECTORY_BODY - "start=1;machineid=;cwd=/".len() - 32_766),
                    "x".repeat(32_766)
                ),
                Mark::Remote(RemoteReport {
                    source: RemoteSource::Context,
                    user: None,
                    host: None,
                    directory: Some(format!("/{}", "x".repeat(32_766))),
                }),
            ),
        ] {
            let mut s = Osc133Scanner::default();
            assert!(s.scan(format!("\x1b]{start}{body}\x1b").as_bytes()).is_empty());
            assert_eq!(s.scan(b"\\"), [expected]);
            assert!(scan(format!("\x1b]{start}{body}x\x07").as_bytes()).is_empty());
        }
    }

    #[test]
    fn strings_abort_and_the_scanner_recovers() {
        assert_split(b"\x1b]9;discard\x1b]133;A\x07", &[Mark::PromptStart]);
        for start in [']', 'P', '_', '^', 'X'] {
            for abort in ['\x18', '\x1a'] {
                assert_split(
                    format!("\x1b{start}discard{abort}\x07\x1b]133;A\x07").as_bytes(),
                    &[Mark::Bell, Mark::PromptStart],
                );
            }
        }
    }

    #[test]
    fn finds_all_four_marks() {
        let out = scan(b"\x1b]133;A\x07$ \x1b]133;B\x1b\\ls\r\n\x1b]133;C\x07files\x1b]133;D;0\x1b\\");
        assert_eq!(
            out,
            [
                Mark::PromptStart,
                Mark::CommandStart,
                Mark::Executed,
                Mark::Finished(Some(0))
            ]
        );
    }

    #[test]
    fn d_with_and_without_code() {
        assert_eq!(scan(b"\x1b]133;D;1\x07"), [Mark::Finished(Some(1))]);
        assert_eq!(scan(b"\x1b]133;D\x07"), [Mark::Finished(None)]);
        assert_eq!(scan(b"\x1b]133;D;x\x07"), [Mark::Finished(None)]);
        assert_eq!(scan(b"\x1b]133;D;0;aid=3\x07"), [Mark::Finished(Some(0))]);
        assert_eq!(scan(b"\x1b]133;D;-1\x07"), [Mark::Finished(Some(-1))]);
    }

    #[test]
    fn split_across_chunks() {
        let all: &[u8] = b"a\x1b]133;D;2\x07b";
        for cut in 0..=all.len() {
            let mut s = Osc133Scanner::default();
            let mut out = s.scan(&all[..cut]);
            out.extend(s.scan(&all[cut..]));
            assert_eq!(out, [Mark::Finished(Some(2))], "cut at {cut}");
        }
    }

    #[test]
    fn split_at_the_st_escape() {
        let mut s = Osc133Scanner::default();
        assert!(s.scan(b"\x1b]133;A\x1b").is_empty());
        assert_eq!(s.scan(b"\\x"), [Mark::PromptStart]);
    }

    #[test]
    fn a_mark_starting_after_another_escape_at_the_end_is_kept() {
        let mut s = Osc133Scanner::default();
        assert!(s.scan(b"\x1b[0m\x1b[\x1b]13").is_empty());
        assert_eq!(s.scan(b"3;C\x07"), [Mark::Executed]);
    }

    #[test]
    fn ignores_other_osc() {
        assert!(scan(b"\x1b]1337;A\x07\x1b]1330;A\x07\x1b]9;4;9\x07\x1b]9;9\x07").is_empty());
        assert!(scan(b"\x1b]133;Z\x07").is_empty());
    }

    #[test]
    fn oversized_carry_is_dropped() {
        let mut s = Osc133Scanner::default();
        let mut long = b"\x1b]133;".to_vec();
        long.extend(std::iter::repeat_n(b'x', 1000));
        assert!(s.scan(&long).is_empty());
        assert_eq!(s.scan(b"\x07 \x1b]133;A\x07"), [Mark::PromptStart]);
    }

    #[test]
    fn command_line_ends_with_bel_or_st() {
        assert_eq!(
            scan(b"\x1b]633;E;git status\x07"),
            [Mark::CommandLine("git status".into())]
        );
        assert_eq!(
            scan(b"\x1b]633;E;git status\x1b\\"),
            [Mark::CommandLine("git status".into())]
        );
    }

    #[test]
    fn command_line_escapes() {
        assert_eq!(
            scan(b"\x1b]633;E;a\\x3bb\\\\c\x07"),
            [Mark::CommandLine("a;b\\c".into())]
        );
        assert_eq!(
            scan(b"\x1b]633;E;a\\x0ab\\x41\x07"),
            [Mark::CommandLine("a\nbA".into())]
        );
        // Invalid UTF-8 is decoded lossily.
        assert_eq!(
            scan(b"\x1b]633;E;a\\xffb\x07"),
            [Mark::CommandLine("a\u{fffd}b".into())]
        );
    }

    #[test]
    fn a_launch_lines_end_mark_carries_its_secret() {
        assert_split(b"a\x1b]633;P;MarshellEnd=0f3a\x07b", &[Mark::HarnessEnd("0f3a".into())]);
        assert_split(b"\x1b]633;P;MarshellEnd=0f3a\x1b\\", &[Mark::HarnessEnd("0f3a".into())]);
        // No secret, another property, and an oversized body are no end mark.
        assert!(scan(b"\x1b]633;P;MarshellEnd=\x07").is_empty());
        assert!(scan(b"\x1b]633;P;Cwd=C:\\x\x07").is_empty());
        let long = format!("\x1b]633;P;MarshellEnd={}\x07", "f".repeat(MAX_CARRY + 1));
        assert!(scan(long.as_bytes()).is_empty());
    }

    #[test]
    fn other_633_letters_are_ignored() {
        assert!(scan(b"\x1b]633;A\x07").is_empty());
        assert!(scan(b"\x1b]633;D;0\x07\x1b]633;P;Cwd=x\x07").is_empty());
    }

    #[test]
    fn command_line_split_across_chunks() {
        let all: &[u8] = b"a\x1b]633;E;ls -la\x1b\\b";
        for cut in 0..=all.len() {
            let mut s = Osc133Scanner::default();
            let mut out = s.scan(&all[..cut]);
            out.extend(s.scan(&all[cut..]));
            assert_eq!(out, [Mark::CommandLine("ls -la".into())], "cut at {cut}");
        }
    }

    #[test]
    fn command_line_and_133_marks_mix() {
        let out = scan(b"\x1b]633;E;x\x07\x1b]133;C\x07\x1b]133;D;0\x07");
        assert_eq!(
            out,
            [Mark::CommandLine("x".into()), Mark::Executed, Mark::Finished(Some(0))]
        );
    }

    #[test]
    fn oversized_command_line_is_dropped_and_the_scanner_recovers() {
        let mut s = Osc133Scanner::default();
        let mut long = b"\x1b]633;E;".to_vec();
        long.extend(std::iter::repeat_n(b'x', 5000));
        assert!(s.scan(&long).is_empty());
        assert_eq!(s.scan(b"\x07 \x1b]133;A\x07"), [Mark::PromptStart]);
        // Terminated in the same read: still no mark.
        long.push(0x07);
        assert!(s.scan(&long).is_empty());
        assert_eq!(s.scan(b"\x1b]633;E;ok\x07"), [Mark::CommandLine("ok".into())]);
    }

    #[test]
    fn a_long_command_line_under_the_limit_survives_a_split() {
        let mut s = Osc133Scanner::default();
        let mut first = b"\x1b]633;E;".to_vec();
        first.extend(std::iter::repeat_n(b'y', 3000));
        assert!(s.scan(&first).is_empty());
        let out = s.scan(b"z\x07");
        assert_eq!(out.len(), 1);
        let Mark::CommandLine(text) = &out[0] else { panic!() };
        assert_eq!(text.len(), 3001);
    }

    /// A tab's nonce: 128 bits as 32 hex characters, as `auth::random_hex(16)` makes it.
    const NONCE: &str = "0123456789abcdef0123456789abcdef";

    /// A scanner built with the tab's nonce whose shell has attested already (a typed line, which changes no state), so
    /// only the attested rules apply.
    fn switched() -> Osc133Scanner {
        let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
        let first = s.scan(mark("E;x").as_bytes());
        assert_eq!(first, [Mark::Attested, Mark::CommandLine("x".into())]);
        s
    }

    fn attested(bytes: &[u8]) -> Vec<Mark> {
        switched().scan(bytes)
    }

    /// `assert_split`, for a scanner whose shell attests its marks (`switched`).
    fn assert_split_attested(bytes: &[u8], expected: &[Mark]) {
        for cut in 0..=bytes.len() {
            let mut s = switched();
            let mut out = s.scan(&bytes[..cut]);
            out.extend(s.scan(&bytes[cut..]));
            assert_eq!(out, expected, "cut at {cut}");
        }
    }

    /// A mark in VS Code's positional form with the tab's nonce last: `ESC ] 633 ; <body> ; <nonce> ST`.
    fn mark(body: &str) -> String {
        format!("\x1b]633;{body};{NONCE}\x1b\\")
    }

    /// Review finding 1 of #434: a tab given a nonce whose integration never loads (WSL's `*)` arm, a failed `wslpath`,
    /// pwsh in Constrained Language Mode) keeps today's rules. The scanner reads plain marks as before until the shell's
    /// first attested mark, which it reports as `Attested` ahead of that mark's own; from then on only attested marks
    /// count.
    #[test]
    fn a_nonce_tab_keeps_todays_rules_until_its_first_attested_mark() {
        let plain = "\x1b]133;C\x07\x1b]133;D;0\x07\x1b]7;file://localhost/home/me\x07\x1b]133;A\x07";
        let today = [
            Mark::Executed,
            Mark::Finished(Some(0)),
            Mark::Cwd("/home/me".into()),
            Mark::PromptStart,
        ];
        let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
        assert_eq!(s.scan(plain.as_bytes()), today);
        // A typed line with no nonce is read as today's too.
        assert_eq!(s.scan(b"\x1b]633;E;ls\x07"), [Mark::CommandLine("ls".into())]);
        assert!(!s.attests());
        assert_eq!(s.state(), ShellState::Unknown);
        // The shell's first attested mark is its D: the switch comes first.
        assert_eq!(s.scan(mark("D;0").as_bytes()), [Mark::Attested]);
        assert!(s.attests());
        // The plain prompt marks now change nothing, and the folder report is only a program's.
        let hint = Mark::Remote(RemoteReport {
            source: RemoteSource::Unattested,
            user: None,
            host: None,
            directory: Some("/home/me".into()),
        });
        assert_eq!(s.scan(plain.as_bytes()), [hint]);
        assert_eq!(
            s.scan(mark("A").as_bytes()),
            [Mark::Finished(Some(0)), Mark::PromptStart]
        );
        // Any of the attested kinds switches, and only once.
        for first in ["A", "C", "D;", "E;ls", "P;Cwd=/home/u"] {
            let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
            let out = s.scan(format!("{}{}", mark(first), mark(first)).as_bytes());
            assert_eq!(out.first(), Some(&Mark::Attested), "{first}");
            assert_eq!(out.iter().filter(|m| **m == Mark::Attested).count(), 1, "{first}");
        }
        // A wrong nonce never switches.
        let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
        assert!(s.scan(b"\x1b]633;A;deadbeef\x07\x1b]633;D;0;deadbeef\x07").is_empty());
        assert!(!s.attests());
        // Split at every offset, the switch is seen once and before the mark that brought it.
        let bytes = format!("\x1b]133;A\x07{}\x1b]133;A\x07", mark("A"));
        let bytes = bytes.as_bytes();
        for cut in 0..=bytes.len() {
            let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
            let mut out = s.scan(&bytes[..cut]);
            out.extend(s.scan(&bytes[cut..]));
            assert_eq!(
                out,
                [Mark::PromptStart, Mark::Attested, Mark::PromptStart],
                "cut at {cut}"
            );
        }
    }

    /// The owner's ruling of 2026-12-09 (#434): in a tab with a nonce, each of the shell's own marks carries it, and
    /// gives its mark. A D only records the code: the A that follows reports it, then the prompt.
    #[test]
    fn each_attested_mark_with_the_tabs_nonce_gives_its_mark() {
        assert_eq!(attested(mark("A").as_bytes()), [Mark::PromptStart]);
        assert_eq!(attested(mark("C").as_bytes()), [Mark::Executed]);
        assert_eq!(
            attested(format!("{}{}", mark("D;3"), mark("A")).as_bytes()),
            [Mark::Finished(Some(3)), Mark::PromptStart]
        );
        assert_eq!(
            attested(mark("E;git status\\x3b ls").as_bytes()),
            [Mark::CommandLine("git status; ls".into())]
        );
        assert_eq!(
            attested(mark("P;Cwd=/C:/a%20b").as_bytes()),
            [Mark::Cwd("C:/a b".into())]
        );
        // BEL ends one as well as ST.
        assert_eq!(attested(format!("\x1b]633;C;{NONCE}\x07").as_bytes()), [Mark::Executed]);
    }

    /// A mark whose last field is not the tab's nonce (another, none, or a cut one) gives nothing: a remote shell, a
    /// server's banner or a `cat`-ed file can't know it.
    #[test]
    fn a_wrong_missing_or_truncated_nonce_gives_nothing() {
        let other = "fedcba9876543210fedcba9876543210";
        let short = &NONCE[..31];
        for nonce in [other, short, "", "deadbeef"] {
            for body in ["A", "C", "D;0", "E;ls", "P;Cwd=/home/u"] {
                let bytes = format!("\x1b]633;{body};{nonce}\x1b\\");
                assert!(attested(bytes.as_bytes()).is_empty(), "{bytes:?}");
            }
        }
        for bytes in [
            "\x1b]633;A\x1b\\".to_string(),
            "\x1b]633;C\x07".to_string(),
            "\x1b]633;E;ls\x07".to_string(),
            "\x1b]633;P;Cwd=/home/u\x07".to_string(),
            format!("\x1b]633;A;{NONCE}x\x07"),
            format!("\x1b]633;A;{NONCE};x\x07"),
            format!("\x1b]633;A;x;{NONCE}\x07"),
            format!("\x1b]633;D;0;{NONCE}\x07\x1b]633;A;{short}\x07"),
        ] {
            assert!(attested(bytes.as_bytes()).is_empty(), "{bytes:?}");
        }
    }

    #[test]
    fn a_nonce_split_across_two_reads_is_seen_at_every_offset() {
        assert_split_attested(format!("a{}b", mark("A")).as_bytes(), &[Mark::PromptStart]);
        assert_split_attested(format!("{}x", mark("C")).as_bytes(), &[Mark::Executed]);
        assert_split_attested(
            format!("{}{}", mark("D;1"), mark("A")).as_bytes(),
            &[Mark::Finished(Some(1)), Mark::PromptStart],
        );
        assert_split_attested(mark("E;ls").as_bytes(), &[Mark::CommandLine("ls".into())]);
        assert_split_attested(mark("P;Cwd=/home/u").as_bytes(), &[Mark::Cwd("/home/u".into())]);
    }

    /// A command that never ran (an empty line) ends with an empty code.
    #[test]
    fn an_attested_d_with_an_empty_code_ends_with_none() {
        assert_eq!(
            attested(format!("{}{}", mark("D;"), mark("A")).as_bytes()),
            [Mark::Finished(None), Mark::PromptStart]
        );
    }

    /// CAN or SUB inside a mark ends it: neither half is a mark, and the next one is read.
    #[test]
    fn can_or_sub_mid_mark_drops_it() {
        for abort in ['\x18', '\x1a'] {
            let (head, tail) = NONCE.split_at(10);
            let bytes = format!("\x1b]633;A;{head}{abort}{tail}\x1b\\{}", mark("C"));
            assert_split_attested(bytes.as_bytes(), &[Mark::Executed]);
        }
    }

    /// A plain OSC 133 mark (a remote shell's, a theme's, a nested shell's) changes nothing in a tab with a nonce. It
    /// still reaches the terminal: the scanner only reads.
    #[test]
    fn a_plain_133_mark_changes_nothing_in_a_nonce_tab() {
        assert!(attested(b"\x1b]133;A\x07\x1b]133;B\x07\x1b]133;C\x07\x1b]133;D;0\x07\x1b]133;D\x07").is_empty());
        // Without a nonce, as before.
        assert_eq!(scan(b"\x1b]133;A\x07"), [Mark::PromptStart]);
    }

    /// A remote shell running VS Code's integration sends its typed line with VS Code's nonce: not this tab's.
    #[test]
    fn a_vs_code_typed_line_with_its_own_nonce_is_dropped() {
        assert!(attested(b"\x1b]633;E;x;4f2b1c3d-aaaa-bbbb-cccc-0123456789ab\x07").is_empty());
        assert!(attested(b"\x1b]633;E;x\x07").is_empty());
    }

    /// Amendment (c) of the second review: only an attested A puts the shell at its prompt. A D alone says nothing,
    /// and a C after it drops its code.
    #[test]
    fn an_attested_d_alone_never_sets_the_prompt() {
        let mut s = switched();
        assert!(s.scan(mark("D;0").as_bytes()).is_empty());
        assert_eq!(s.state(), ShellState::Unknown);
        assert_eq!(s.scan(mark("C").as_bytes()), [Mark::Executed]);
        assert_eq!(s.state(), ShellState::Run);
        assert!(s.scan(mark("D;2").as_bytes()).is_empty());
        assert_eq!(s.state(), ShellState::Run);
        assert_eq!(s.scan(mark("C").as_bytes()), [Mark::Executed]);
        assert_eq!(s.scan(mark("A").as_bytes()), [Mark::PromptStart]);
        assert_eq!(s.state(), ShellState::Prompt);
    }

    /// In a tab with a nonce, OSC 7 (any host), OSC 9;9 and OSC 3008 are never the local directory: while the shell
    /// runs a program they are the program's, a hint for the `ssh` row's remote part, and at an attested prompt they
    /// are dropped (a background writer's).
    #[test]
    fn unattested_folder_reports_are_hints_while_a_program_runs_and_dropped_at_the_prompt() {
        let hint = |dir: &str| {
            Mark::Remote(RemoteReport {
                source: RemoteSource::Unattested,
                user: None,
                host: None,
                directory: Some(dir.into()),
            })
        };
        let reports = "\x1b]7;file://localhost/home/me\x07\x1b]9;9;C:\\x\x07\x1b]7;file://box.example/srv\x07\
                       \x1b]3008;start=1;hostname=box;cwd=/srv/app\x07";
        let remote = [
            hint("/home/me"),
            hint("C:\\x"),
            Mark::Remote(RemoteReport {
                source: RemoteSource::FileUri,
                user: None,
                host: Some("box.example".into()),
                directory: Some("/srv".into()),
            }),
            Mark::Remote(RemoteReport {
                source: RemoteSource::Context,
                user: None,
                host: Some("box".into()),
                directory: Some("/srv/app".into()),
            }),
        ];
        let mut s = switched();
        assert_eq!(s.scan(reports.as_bytes()), remote, "before the first prompt");
        assert_eq!(s.scan(mark("A").as_bytes()), [Mark::PromptStart]);
        // Review finding 2: a prompt is trusted only once the shell has sent an attested C. One that never does (pwsh
        // without PSReadLine) stays at its prompt while `ssh` runs, so what comes then is a program's.
        assert_eq!(s.scan(reports.as_bytes()), remote, "at a prompt, no C ever");
        assert_eq!(s.scan(mark("C").as_bytes()), [Mark::Executed]);
        assert_eq!(s.scan(reports.as_bytes()), remote, "while a program runs");
        assert_eq!(s.scan(mark("A").as_bytes()), [Mark::PromptStart]);
        assert!(s.scan(reports.as_bytes()).is_empty(), "at a trusted prompt");
    }

    /// Review round 2 of #434: a shell's first prompt, in the order `marshell.bash`'s `__marshell_prompt_end` sends it
    /// (zsh, fish and PowerShell send the same): the attested D, folder and A, then the plain D and folder report. That
    /// prompt isn't trusted yet, so the plain report comes out as a hint, naming the very folder the shell attested, in
    /// the same decoded spelling: the registry tells the shell's own plain report by that (`Entry::take_unattested`).
    #[test]
    fn the_first_prompts_plain_folder_report_names_the_attested_folder() {
        let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
        let burst = format!(
            "{}{}{}\x1b]133;D\x1b\\\x1b]7;file://localhost/c/Users/me/My%20Proj\x1b\\",
            mark("D;"),
            mark("P;Cwd=/c/Users/me/My%20Proj"),
            mark("A")
        );
        assert_eq!(
            s.scan(burst.as_bytes()),
            [
                Mark::Attested,
                Mark::Cwd("/c/Users/me/My Proj".into()),
                Mark::Finished(None),
                Mark::PromptStart,
                Mark::Remote(RemoteReport {
                    source: RemoteSource::Unattested,
                    user: None,
                    host: None,
                    directory: Some("/c/Users/me/My Proj".into()),
                }),
            ]
        );
    }

    /// The attested directory is decoded by OSC 7's own strict rules: a drive or UNC path loses its leading slash, and a
    /// bad escape, a control character or a bidi override is no report.
    #[test]
    fn an_attested_directory_goes_through_the_strict_decoder() {
        assert_eq!(
            attested(mark("P;Cwd=/%5C%5Cserver%5Cshare%5Cx").as_bytes()),
            [Mark::Cwd(r"\\server\share\x".into())]
        );
        assert_eq!(
            attested(mark("P;Cwd=/C:%5Cwork").as_bytes()),
            [Mark::Cwd(r"C:\work".into())]
        );
        for bad in ["/a%07b", "/a%1", "/a%zzb", "/a%E2%80%AEb", "/a%FFb", "a\x07b"] {
            let out = attested(mark(&format!("P;Cwd={bad}")).as_bytes());
            assert!(out.is_empty(), "{bad:?}: {out:?}");
        }
        // A `;` in a directory is percent-encoded, so the nonce is still the last field.
        assert_eq!(attested(mark("P;Cwd=/a%3B").as_bytes()), [Mark::Cwd("/a;".into())]);
    }

    /// The harness end mark keeps its own secret check (#376): a tab with a nonce passes it on as before.
    #[test]
    fn a_nonce_tab_still_passes_on_a_launched_harnesss_end_mark() {
        assert_eq!(
            attested(b"\x1b]633;P;MarshellEnd=0f3a\x07"),
            [Mark::HarnessEnd("0f3a".into())]
        );
    }

    /// Without a nonce (cmd, a shell Marshell has no script for), the attested forms are ignored as every other 633 is.
    #[test]
    fn without_a_nonce_the_attested_forms_are_ignored() {
        for body in ["A", "C", "D;0", "P;Cwd=/home/u"] {
            assert!(scan(mark(body).as_bytes()).is_empty(), "{body}");
        }
        assert_eq!(Osc133Scanner::default().state(), ShellState::Unknown);
    }

    #[test]
    fn osc_9_9_gives_the_folder_with_st_or_bel() {
        assert_eq!(scan(b"\x1b]9;9;C:\\x\\y\x1b\\"), [Mark::Cwd("C:\\x\\y".into())]);
        assert_eq!(scan(b"\x1b]9;9;C:\\x\\y\x07"), [Mark::Cwd("C:\\x\\y".into())]);
        assert_eq!(scan(b"\x1b]9;9;\"C:\\a b\"\x07"), [Mark::Cwd("C:\\a b".into())]);
    }

    #[test]
    fn osc_9_9_holding_a_control_character_or_bad_utf8_is_no_report() {
        for bad in [
            &b"C:\\a\x01b"[..],
            b"C:\\a\x7fb",
            "C:\\a\u{85}b".as_bytes(),
            b"C:\\a\xffb",
            b"C:\\a\xc3",
        ] {
            let mut bytes = b"\x1b]9;9;".to_vec();
            bytes.extend_from_slice(bad);
            bytes.push(0x07);
            assert!(scan(&bytes).is_empty(), "{bad:?}");
        }
        assert_eq!(scan("\x1b]9;9;C:\\é 日\x07".as_bytes()), [Mark::Cwd("C:\\é 日".into())]);
    }

    /// The owner's ruling of 2026-12-08: a directory holding a bidi override or isolate character (U+202A to U+202E,
    /// U+2066 to U+2069) could display as another path, so it is no report, in every form a shell sends it. A zero-width
    /// joiner or non-joiner stays: real names use them.
    #[test]
    fn a_directory_holding_a_bidi_override_or_isolate_is_no_report() {
        for bidi in [
            '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}',
        ] {
            let dir = format!("C:\\a{bidi}b");
            assert!(scan(format!("\x1b]9;9;{dir}\x07").as_bytes()).is_empty(), "{bidi:?}");
            let encoded: String = bidi.to_string().bytes().map(|b| format!("%{b:02X}")).collect();
            assert!(
                scan(format!("\x1b]7;file:///a{encoded}b\x07").as_bytes()).is_empty(),
                "{bidi:?}"
            );
            assert!(
                scan(format!("\x1b]7;file://far{encoded}/a\x07").as_bytes()).is_empty(),
                "{bidi:?}"
            );
            assert!(
                scan(format!("\x1b]3008;start=1;cwd=/a{bidi}b\x07").as_bytes()).is_empty(),
                "{bidi:?}"
            );
            assert!(
                scan(format!("\x1b]3008;start=1;user=a{bidi};cwd=/a\x07").as_bytes()).is_empty(),
                "{bidi:?}"
            );
            assert!(!is_clean(&dir), "{bidi:?}");
        }
        // The characters on either side of each range are names' own.
        for kept in ['\u{200c}', '\u{200d}', '\u{2029}', '\u{202f}', '\u{2065}', '\u{206a}'] {
            let dir = format!("C:\\a{kept}b");
            assert_eq!(
                scan(format!("\x1b]9;9;{dir}\x07").as_bytes()),
                [Mark::Cwd(dir.clone())],
                "{kept:?}"
            );
        }
    }

    #[test]
    fn osc_7_on_this_pc_gives_the_decoded_path() {
        assert_eq!(
            scan(b"\x1b]7;file://LocalHost/home/u/a%20b\x07"),
            [Mark::Cwd("/home/u/a b".into())]
        );
        assert_eq!(scan(b"\x1b]7;file:///C:/x\x07"), [Mark::Cwd("C:/x".into())]);
        assert_eq!(scan(b"\x1b]7;file:///home/u\x1b\\"), [Mark::Cwd("/home/u".into())]);
        // PowerShell's UNC location keeps its backslashes, without the slash before them.
        assert_eq!(
            scan(b"\x1b]7;file:///%5C%5Cserver%5Cshare%5Cx\x07"),
            [Mark::Cwd(r"\\server\share\x".into())]
        );
        assert!(scan(b"\x1b]7;http://h/x\x07").is_empty());
        assert!(scan(b"\x1b]7;file://localhost\x07").is_empty());
    }

    #[test]
    fn a_folder_split_across_chunks_is_found() {
        for all in [
            &b"a\x1b]9;9;C:\\x\x1b\\b"[..],
            &b"a\x1b]7;file://localhost/x%20y\x07b"[..],
        ] {
            for cut in 0..=all.len() {
                let mut s = Osc133Scanner::default();
                let mut out = s.scan(&all[..cut]);
                out.extend(s.scan(&all[cut..]));
                assert_eq!(out.len(), 1, "cut at {cut}: {out:?}");
                assert!(matches!(out[0], Mark::Cwd(_)));
            }
        }
    }

    #[test]
    fn a_directory_longer_than_windows_allows_is_no_report() {
        // Windows' longest path is 32,767 UTF-16 units: one more, in any form, is no report.
        let units = 32_767;
        let x = |n: usize| "x".repeat(n);
        let osc9 = |dir: &str| scan(format!("\x1b]9;9;{dir}\x07").as_bytes());
        assert_eq!(osc9(&x(units)), [Mark::Cwd(x(units))]);
        assert!(osc9(&x(units + 1)).is_empty());
        // A character outside the BMP is two units.
        assert!(osc9(&format!("{}\u{1d11e}", x(units - 1))).is_empty());

        let osc7 = |n: usize| scan(format!("\x1b]7;file:///{}\x07", "%78".repeat(n)).as_bytes());
        assert_eq!(osc7(units - 1), [Mark::Cwd(format!("/{}", x(units - 1)))]);
        assert!(osc7(units).is_empty());

        let osc3008 = |n: usize| scan(format!("\x1b]3008;start=1;cwd=/{}\x07", x(n)).as_bytes());
        assert_eq!(
            osc3008(units - 1),
            [Mark::Remote(RemoteReport {
                source: RemoteSource::Context,
                user: None,
                host: None,
                directory: Some(format!("/{}", x(units - 1))),
            })]
        );
        assert!(osc3008(units).is_empty());
    }

    #[test]
    fn an_oversized_folder_is_dropped_and_the_scanner_recovers() {
        let mut s = Osc133Scanner::default();
        let mut long = b"\x1b]9;9;".to_vec();
        long.extend(std::iter::repeat_n(b'x', MAX_DIRECTORY_BODY + 1));
        assert!(s.scan(&long).is_empty());
        assert_eq!(s.scan(b"\x07 \x1b]133;A\x07"), [Mark::PromptStart]);
        // Terminated in the same read: still no mark.
        long.push(0x07);
        assert!(s.scan(&long).is_empty());
        assert_eq!(s.scan(b"\x1b]9;9;ok\x07"), [Mark::Cwd("ok".into())]);
    }

    /// A prompt that offers Marshell's input keys (#450): the attested properties before its A.
    fn offering(seq: u64) -> String {
        format!(
            "{}{}{}",
            mark("P;MarshellInput=1"),
            mark(&format!("P;MarshellInputSeq={seq}")),
            mark("A")
        )
    }

    /// #450: a prompt offers the input keys only when the shell's binding is there, said with the tab's nonce in the
    /// properties before its attested A. The offer belongs to that prompt: an attested C, or an A without it, ends it.
    #[test]
    fn the_input_offer_belongs_to_the_attested_prompt_that_carried_it() {
        let mut s = switched();
        assert_eq!(s.input_offer(), None);
        assert_eq!(s.scan(offering(4).as_bytes()), [Mark::PromptStart]);
        assert_eq!(s.input_offer(), Some(4));
        // A command ends it, and the next prompt without the properties offers nothing.
        s.scan(mark("C").as_bytes());
        assert_eq!(s.input_offer(), None);
        s.scan(mark("A").as_bytes());
        assert_eq!(s.input_offer(), None);
        s.scan(offering(7).as_bytes());
        assert_eq!(s.input_offer(), Some(7));
        s.scan(mark("A").as_bytes());
        assert_eq!(s.input_offer(), None);
        // A shell that says its binding isn't there offers nothing, and says why.
        s.scan(
            format!(
                "{}{}{}",
                mark("P;MarshellInput=0"),
                mark("P;MarshellInputWhy=no-psreadline"),
                mark("A")
            )
            .as_bytes(),
        );
        assert_eq!(s.input_offer(), None);
        assert_eq!(s.input_refused(), Some("no-psreadline"));
        s.scan(offering(1).as_bytes());
        assert_eq!(s.input_refused(), None);
    }

    /// The properties count only with the tab's nonce, and only from a shell that attests: a program can't offer them.
    #[test]
    fn an_input_offer_without_the_nonce_is_nobodys() {
        let mut s = switched();
        let forged = format!(
            "\x1b]633;P;MarshellInput=1\x1b\\\x1b]633;P;MarshellInput=1;deadbeef\x1b\\\x1b]633;P;MarshellInputSeq=2;x\x1b\\{}",
            mark("A")
        );
        s.scan(forged.as_bytes());
        assert_eq!(s.input_offer(), None);
        // A tab whose shell hasn't attested yet takes none either, nor one without a nonce at all.
        let mut s = Osc133Scanner::with_nonce(Some(NONCE.into()));
        assert!(s.scan(mark("P;MarshellInput=1").as_bytes()).is_empty());
        assert!(!s.attests());
        let mut plain = Osc133Scanner::default();
        assert!(plain.scan(offering(2).as_bytes()).is_empty());
        assert_eq!(plain.input_offer(), None);
    }

    /// #538: a shell says before each prompt's attested A whether it will mark the next command. It counts for that prompt
    /// alone, and only with the tab's nonce: a program can't have a prompt trusted. It is no mark, and no C.
    #[test]
    fn a_shell_says_at_each_prompt_whether_it_marks_its_commands() {
        let mut s = switched();
        s.scan(mark("A").as_bytes());
        assert!(!s.marks_runs());
        let says = format!("{}{}", mark("P;MarshellRuns=1"), mark("A"));
        assert_split_attested(says.as_bytes(), &[Mark::PromptStart]);
        s.scan(says.as_bytes());
        assert!(s.marks_runs());
        assert!(!s.ran());
        // The next prompt says nothing, or that it won't.
        s.scan(mark("A").as_bytes());
        assert!(!s.marks_runs());
        s.scan(format!("{}{}", mark("P;MarshellRuns=0"), mark("A")).as_bytes());
        assert!(!s.marks_runs());
        for forged in [
            "\x1b]633;P;MarshellRuns=1\x1b\\",
            "\x1b]633;P;MarshellRuns=1;deadbeef\x1b\\",
            "\x1b]633;P;MarshellRuns=1;\x1b\\",
        ] {
            s.scan(format!("{forged}{}", mark("A")).as_bytes());
            assert!(!s.marks_runs(), "{forged:?}");
        }
        // A tab without a nonce never hears it.
        let mut plain = Osc133Scanner::default();
        assert!(plain.scan(says.as_bytes()).is_empty());
        assert!(!plain.marks_runs());
    }

    /// #538, the owner's answer of 2026-12-25: a command's end (a D with an exit code) at a prompt whose C never came ends
    /// the belief in the shell's `MarshellRuns`, from the A it comes with on and for the shell's life. A D with no code (an
    /// empty Enter, a Ctrl+C), a prompt drawn again (no D), and an end whose C came don't; nor does one without the nonce,
    /// or one ahead of the shell's first prompt, where nothing was typed: PowerShell's first prompt says `D;0`, for the
    /// `-Command` that loaded Marshell's script.
    #[test]
    fn an_end_without_its_start_ends_the_belief_in_the_shells_promise() {
        let says = format!("{}{}", mark("P;MarshellRuns=1"), mark("A"));
        let prompt = |done: &str| format!("{}{says}", mark(done));
        for (case, bytes, believed) in [
            ("an empty Enter or a Ctrl+C", prompt("D;"), true),
            ("a prompt drawn again", says.clone(), true),
            ("a command", format!("{}{}", mark("C"), prompt("D;0")), true),
            ("a forged end", format!("\x1b]633;D;0;deadbeef\x1b\\{says}"), true),
            ("a plain end", format!("\x1b]133;D;0\x1b\\{says}"), true),
            ("an end with no start", prompt("D;0"), false),
            ("a failed one", prompt("D;1"), false),
        ] {
            let mut s = switched();
            s.scan(prompt("D;").as_bytes());
            assert!(s.marks_runs(), "{case}: the first prompt");
            s.scan(bytes.as_bytes());
            assert_eq!(s.marks_runs(), believed, "{case}");
        }

        let mut s = switched();
        s.scan(prompt("D;0").as_bytes());
        assert!(s.marks_runs(), "ahead of the first prompt");
        s.scan(prompt("D;0").as_bytes());
        // No later promise is believed, not after a command the shell did mark either, which `ran` then says.
        for bytes in [prompt("D;"), says.clone(), format!("{}{}", mark("C"), prompt("D;0"))] {
            assert!(!s.marks_runs() && !s.ran());
            s.scan(bytes.as_bytes());
        }
        assert!(!s.marks_runs() && s.ran());
    }

    /// The shell's answer to an input key: `633;Q;<seq>;<state>;<nonce>`, at every cut. A reply without the nonce, or
    /// one whose seq isn't a number, is nobody's. Every answer moves the seq the next one must beat.
    #[test]
    fn an_attested_input_reply_gives_its_seq_and_state() {
        let reply = |seq: u64, state: &str| Mark::InputReply {
            seq,
            state: state.into(),
        };
        let bytes = format!("{}x{}", offering(4), mark("Q;5;ready"));
        assert_split_attested(bytes.as_bytes(), &[Mark::PromptStart, reply(5, "ready")]);
        let mut s = switched();
        s.scan(offering(4).as_bytes());
        assert_eq!(s.scan(mark("Q;5;no-buffer").as_bytes()), [reply(5, "no-buffer")]);
        assert_eq!(s.input_offer(), Some(5));
        // An older seq never moves it back.
        assert_eq!(s.scan(mark("Q;3;ready").as_bytes()), [reply(3, "ready")]);
        assert_eq!(s.input_offer(), Some(5));
        for forged in [
            "\x1b]633;Q;6;ready\x1b\\".to_string(),
            "\x1b]633;Q;6;ready;deadbeef\x1b\\".to_string(),
            mark("Q;x;ready"),
            mark("Q;6"),
            mark("Q;6;rea\x07dy"),
        ] {
            assert!(s.scan(forged.as_bytes()).is_empty(), "{forged:?}");
        }
        assert_eq!(s.input_offer(), Some(5));
        // Without a nonce at all, a reply is ignored as every other 633 is.
        assert!(Osc133Scanner::default().scan(mark("Q;1;ready").as_bytes()).is_empty());
    }
}
