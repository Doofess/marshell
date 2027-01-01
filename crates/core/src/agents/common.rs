//! Helpers the agents' conversation parsers share: truncation, paths, card wording and timestamps.

use crate::profiles::detect::posix_quote;
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus};
use stackade_protocol::hook::{DiffKind, DiffLine, PermissionDetail};
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

/// The edit that deletes a status line chain file with a hook removal. It is there only when the file exists
/// and the removal is not for a distro, which has none. The same change set holds it, so one undo brings it back.
pub fn chain_delete(
    chain: Option<&Path>,
    chain_text: Option<&str>,
    distro: Option<&str>,
) -> Option<stackade_protocol::config::FileEdit> {
    use stackade_protocol::config::{Applies, ConfigScope, EditOp, FileEdit};
    if distro.is_some() {
        return None;
    }
    Some(FileEdit {
        path: chain?.to_string_lossy().into_owned(),
        scope: ConfigScope::Stackade,
        op: EditOp::DeleteFile,
        expected_hash: Some(crate::config::hash::hash_bytes(chain_text?.as_bytes())),
        applies: Applies::NewSessions,
    })
}

/// Cap on a tool card's detail, in characters.
pub const DETAIL_CAP: usize = 4_000;

/// What a denial says when the person gave no reason.
pub const DENIED_TEXT: &str = "Denied in StackADE.";

/// A tool's input as `key: value` lines: an object's fields, or the whole value as `input`.
pub fn flatten_input(input: &Value) -> Vec<(String, String)> {
    let render = |value: &Value| value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string());
    match input.as_object() {
        Some(object) => object.iter().map(|(key, value)| (key.clone(), render(value))).collect(),
        None => vec![("input".into(), render(input))],
    }
}

/// "Created src/a.ts, 3 lines".
pub fn created_summary(path: &str, lines: usize) -> String {
    format!("Created {path}, {lines} {}", if lines == 1 { "line" } else { "lines" })
}

/// "Edited src/a.ts, 2 added, 1 removed".
pub fn edited_summary(path: &str, added: usize, removed: usize) -> String {
    format!("Edited {path}, {added} added, {removed} removed")
}

/// `s` cut to `max` characters, with `…` after the cut.
pub fn cap(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_string(),
    }
}

/// An edit's card: the first hunk of the change from `old` to `new`, with the added and removed line counts of all
/// of it.
pub fn edit_detail(path: &str, old: &str, new: &str) -> PermissionDetail {
    let patch = diffy::create_patch(old, new);
    let mut add = 0_u32;
    let mut del = 0_u32;
    for line in patch.hunks().iter().flat_map(|hunk| hunk.lines()) {
        match line {
            diffy::Line::Insert(_) => add = add.saturating_add(1),
            diffy::Line::Delete(_) => del = del.saturating_add(1),
            diffy::Line::Context(_) => {}
        }
    }
    let hunk = patch
        .hunks()
        .first()
        .into_iter()
        .flat_map(|hunk| hunk.lines())
        .map(|line| {
            let (kind, text) = match line {
                diffy::Line::Context(text) => (DiffKind::Context, *text),
                diffy::Line::Insert(text) => (DiffKind::Add, *text),
                diffy::Line::Delete(text) => (DiffKind::Del, *text),
            };
            let text = text.strip_suffix('\n').unwrap_or(text);
            DiffLine {
                kind,
                text: text.strip_suffix('\r').unwrap_or(text).into(),
            }
        })
        .collect();
    PermissionDetail::Edit {
        path: path.into(),
        add,
        del,
        hunk,
    }
}

pub(crate) fn str_at<'a>(body: &'a Value, pointer: &str) -> Option<&'a str> {
    body.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// `path` relative to `cwd` (with `/` separators) when it is inside it, else as given.
pub fn relative(path: &str, cwd: &str) -> String {
    let p = path.replace('\\', "/");
    let c = cwd.replace('\\', "/");
    let c = c.trim_end_matches('/');
    let inside = !c.is_empty()
        && p.len() > c.len()
        && p.is_char_boundary(c.len())
        && p[..c.len()].eq_ignore_ascii_case(c)
        && p.as_bytes()[c.len()] == b'/';
    if inside {
        p[c.len() + 1..].to_string()
    } else {
        path.to_string()
    }
}

/// An RFC 3339 timestamp (`2026-10-20T09:00:00.123Z`) as ms since the Unix epoch. `None` if it doesn't
/// read, or is before 1970.
pub fn rfc3339_ms(s: &str) -> Option<u64> {
    let b = s.as_bytes();
    if b.len() < 20 || b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i64> {
        let digits = s.get(from..to)?;
        if digits.bytes().all(|c| c.is_ascii_digit()) {
            digits.parse().ok()
        } else {
            None
        }
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, second) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let month_days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return None,
    };
    if !(1..=month_days).contains(&day) || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let mut rest = s.get(19..)?;
    let mut ms = 0;
    if let Some(frac) = rest.strip_prefix('.') {
        let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let head = &frac[..digits.min(3)];
        ms = head.parse::<i64>().ok()? * 10_i64.pow(3 - head.len() as u32);
        rest = &frac[digits..];
    }
    let offset_minutes = match rest {
        "Z" | "z" => 0,
        _ => {
            let sign = match rest.as_bytes().first()? {
                b'+' => 1,
                b'-' => -1,
                _ => return None,
            };
            let (h, m) = (
                rest.get(1..3)?.parse::<i64>().ok()?,
                rest.get(4..6)?.parse::<i64>().ok()?,
            );
            if rest.len() != 6 || rest.as_bytes()[3] != b':' || h > 23 || m > 59 {
                return None;
            }
            sign * (h * 60 + m)
        }
    };
    // Days since 1970-01-01 from the civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    let secs = days * 86_400 + hour * 3_600 + minute * 60 + second - offset_minutes * 60;
    u64::try_from(secs).ok().map(|s| s * 1_000 + ms as u64)
}

/// What marks a hook entry or a status line as StackADE's.
pub const TAG: &str = "stade1";

/// The bridge a plan's hook entries run, and so where the plan is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Bridge {
    /// Windows: the bridge under the StackADE home.
    Local(PathBuf),
    /// Inside a WSL distro: the bridge as the distro's Linux sees it (`/mnt/c/...`), run through interop.
    Distro { name: String, path: String },
}

impl Bridge {
    pub fn local(home: &Path) -> Self {
        Bridge::Local(crate::paths::bridge_exe(home))
    }

    /// The bridge's path as the agent's own system reads it: forward slashes for Windows, the Linux path as given.
    pub fn path(&self) -> String {
        match self {
            Bridge::Local(exe) => exe.to_string_lossy().replace('\\', "/"),
            Bridge::Distro { path, .. } => path.clone(),
        }
    }

    pub fn distro(&self) -> Option<&str> {
        match self {
            Bridge::Local(_) => None,
            Bridge::Distro { name, .. } => Some(name),
        }
    }

    /// The bridge file is there. A distro's bridge is judged by its path as a Windows path (a `/mnt/c/...` path is a
    /// drive, anything else the distro's own share), so a path that has no Windows form counts as missing.
    pub fn exists(&self) -> bool {
        match self {
            Bridge::Local(exe) => exe.exists(),
            Bridge::Distro { name, path } => crate::wsl::to_windows(name, path).is_some_and(|p| p.exists()),
        }
    }
}

const REASON_PERCENT_OR_QUOTE: &str = "the path holds a % or a quote";
const REASON_NO_DRIVE: &str = "the path has no drive letter";

/// The bridge, written so the shell an agent runs a hook through reads it as one word. `agent` is the CLI's
/// display name, which an error names.
///
/// On Windows these agents run `cmd /c "<command>"` and escape every `"` inside the command to `\"`, so a
/// command that starts with a quote fails. What runs, with a space and `& ( ) ; , = ^` in the path, is
/// the folder in quotes from just after the drive to just before the file name, with forward
/// slashes: `C:"/Users/Home Office/.stackade/bin"/stackade-hook.exe`. A `%` can't be protected from
/// cmd, and a `"` is safe only next to a separator, so a path with either is refused, and so is one
/// with no drive letter (a UNC path). A `\?\C:\` prefix is dropped, and `\?\UNC\...` refused as
/// any other UNC path. Elsewhere the path is single-quoted for `sh`.
///
/// In a distro the agent runs the command through `sh`, so the Linux path is single-quoted.
pub fn bridge_prefix_of(agent: &'static str, bridge: &Bridge) -> Result<String, PlanError> {
    let Bridge::Local(exe) = bridge else {
        return Ok(posix_quote(&bridge.path()));
    };
    let forward = bridge.path();
    if cfg!(windows) {
        cmd_form(agent, exe, &forward)
    } else {
        Ok(posix_quote(&forward))
    }
}

/// The Windows `cmd` form of a bridge path (see [`bridge_prefix_of`]).
pub fn cmd_form(agent: &'static str, exe: &Path, forward: &str) -> Result<String, PlanError> {
    let refuse = |reason| PlanError::BridgePath {
        agent,
        path: exe.to_path_buf(),
        reason,
    };
    if forward.contains(['%', '"']) {
        return Err(refuse(REASON_PERCENT_OR_QUOTE));
    }
    let path = forward.strip_prefix("//?/").unwrap_or(forward);
    let bytes = path.as_bytes();
    if !(bytes.len() > 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'/') {
        return Err(refuse(REASON_NO_DRIVE));
    }
    let (drive, tail) = path.split_at(2);
    let (folder, file) = tail.rsplit_once('/').unwrap_or(("", tail));
    Ok(if folder.is_empty() {
        format!("{drive}/{file}")
    } else {
        format!("{drive}\"{folder}\"/{file}")
    })
}

/// What a plan says of a status line it leaves in a distro, where there is no chain to keep it in.
pub fn statusline_left_note(distro: &str) -> String {
    format!("{distro} already has a status line, so StackADE leaves it. The row won't show the model or context use.")
}

#[derive(Debug, PartialEq)]
pub enum PlanError {
    /// The config file is not JSON(C); `problem` is the line and what is wrong.
    DoesNotParse { path: PathBuf, problem: (u32, String) },
    /// A value the CLI expects to be an object or array is something else, at `pointer`.
    NotAnObject { path: PathBuf, pointer: String },
    /// The bridge's path can't be written into a command line the agent's shell runs safely.
    BridgePath {
        agent: &'static str,
        path: PathBuf,
        reason: &'static str,
    },
    /// A file StackADE would own whole holds hooks it didn't write (or isn't shaped like its own), so it stays.
    NotStackades { path: PathBuf },
    /// An agent StackADE has no distro removal plan for.
    UnknownAgent { agent: String },
}

impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlanError::DoesNotParse { path, problem } => {
                write!(
                    f,
                    "{} does not parse (line {}): {}",
                    path.display(),
                    problem.0,
                    problem.1
                )
            }
            PlanError::NotAnObject { path, pointer } => {
                write!(
                    f,
                    "{} has a value at {pointer} of a kind the agent does not use",
                    path.display()
                )
            }
            PlanError::BridgePath { agent, path, reason } => {
                write!(f, "{agent} can't run StackADE's hook from {}: {reason}", path.display())
            }
            PlanError::NotStackades { path } => {
                write!(
                    f,
                    "{} holds hooks StackADE didn't write, so StackADE leaves it as it is.",
                    path.display()
                )
            }
            PlanError::UnknownAgent { agent } => {
                write!(f, "StackADE has no plan for {agent} inside a WSL distro.")
            }
        }
    }
}

impl std::error::Error for PlanError {}

/// StackADE's own hook entry: `args` hold `--tag` then the tag, or the command string says so. The
/// bridge's path is not part of the match, so an orphan from another home is still found.
pub fn is_ours(entry: &Value) -> bool {
    let in_args = entry.get("args").and_then(Value::as_array).is_some_and(|args| {
        args.windows(2)
            .any(|w| w[0].as_str() == Some("--tag") && w[1].as_str() == Some(TAG))
    });
    let in_command = entry
        .get("command")
        .and_then(Value::as_str)
        .is_some_and(|c| c.contains(&format!("--tag {TAG}")));
    in_args || in_command
}

/// The row's phrase for a tool it has no phrase for.
pub(crate) const WORKING: &str = "Working";

/// The main turn has stopped while background subagents are still running.
pub(crate) const WAITING_PHRASE: &str = "Waiting for Subagents";

/// How many characters of a command's first line, or a file, a status's `detail` keeps.
pub(crate) const DETAIL_MAX: usize = 200;

/// Whether a tool is an MCP server's, `mcp__<server>__<tool>` with a server part. That part is the server's name with
/// characters lost, so it is never shown: the configured name is looked up.
pub(crate) fn is_mcp_tool(tool: &str) -> bool {
    tool.strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"))
        .is_some_and(|(server, _)| !server.trim().is_empty())
}

/// A tool phrase turned into what a permission asks, "Running Bash" into "Wants to Run Bash". A phrase that
/// names no tool asks to use one.
pub(crate) fn wants(phrase: &str) -> String {
    const VERBS: [(&str, &str); 6] = [
        ("Running ", "Run "),
        ("Editing ", "Edit "),
        ("Reading ", "Read "),
        ("Searching ", "Search "),
        ("Fetching ", "Fetch "),
        ("Using ", "Use "),
    ];
    if phrase.starts_with("Wants to ") {
        return phrase.to_string();
    }
    VERBS
        .iter()
        .find_map(|(seen, verb)| Some(format!("Wants to {verb}{}", phrase.strip_prefix(seen)?)))
        .unwrap_or_else(|| "Wants to Use a Tool".to_string())
}

/// What the core keeps of a person's message, never its text: enough to tell it from another one while the app runs.
pub(crate) fn fingerprint(text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// What the events of a harness say of the turn that its `Stop` ended, beside that event's own word (#813,
/// `claude::turns`, `antigravity::turns`). Nothing for any other event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TurnEnd {
    /// Background work brought its Done (`LiveStatus::woken`).
    pub woken: bool,
    /// Antigravity only: a subagent still works, so it is no Done yet.
    pub subagents_work: bool,
}

/// The status a session has before anything is known.
pub(crate) fn blank(now_ms: u64) -> LiveStatus {
    LiveStatus {
        state: LiveState::Idle,
        phrase: String::new(),
        detail: None,
        since_ms: now_ms,
        recap: None,
        model: None,
        effort: None,
        context_pct: None,
        five_hour_pct: None,
        five_hour_resets_at: None,
        seven_day_pct: None,
        subagents: 0,
        subagents_finished: 0,
        woken: false,
    }
}

/// A field an event must have for its fold to be trusted, as a JSON pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needed {
    /// Every recording has a value there.
    Value(&'static str),
    /// A recording has null there: the field must be there, not filled.
    Nullable(&'static str),
    /// Every recording has a value at the first, and StackADE reads the second in its place: either will do.
    Either(&'static str, &'static str),
}

/// The events of a harness that StackADE knows, and the fields each needs beside its name (#690): those its hooks are
/// installed for and those its fold reads.
///
/// The rule: a field is needed when the fold of that event reads it, for the status the row shows, and every recording
/// of that event has it. The id of the session it came from is one, of every such event: it says whose event it is, and
/// one of another run below the tab's (`claude -p` in its shell tool) would fold into the row without it. A harness's
/// own list says where it departs from the rule, and why. A field that only a permission mode or an approval card reads
/// isn't needed. `tests/needed_fields.rs` holds each list to the folds and the recordings.
pub type NeededFields = &'static [(&'static str, &'static [Needed])];

/// Whether hook event `body` has the fields its fold needs. It looks whether they are there, not at what they hold: a
/// false alarm costs the person the tab's status until the harness is started again.
///
/// The event's name is needed too. One StackADE doesn't know is readable: the fold ignores it.
pub fn readable(needed: NeededFields, body: &Value) -> bool {
    let Some(name) = body.get("hook_event_name").and_then(Value::as_str) else {
        return false;
    };
    let filled = |at: &str| body.pointer(at).is_some_and(|value| !value.is_null());
    let fields = needed.iter().find(|(event, _)| *event == name);
    fields.is_none_or(|(_, fields)| {
        fields.iter().all(|field| match field {
            Needed::Value(at) => filled(at),
            Needed::Nullable(at) => body.pointer(at).is_some(),
            Needed::Either(at, or) => filled(at) || filled(or),
        })
    })
}

/// Whether StackADE may fold an agent's events into live status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Gate {
    Known,
    /// A release newer than the oldest recorded one, on no recorded minor line (#690): its events fold as a known
    /// version's do while each has the fields its fold needs (`readable`). The status note the row shows from the first
    /// one that doesn't.
    Newer(String),
    /// The status note the row shows instead.
    Unknown(String),
}

/// Known: the same minor line as a recorded fixture set (`known`, one entry per minor line: its oldest
/// recorded patch), and not older than that patch. Newer: a release above the oldest one of them, on none of those
/// lines (one between two of them included). `name` is how the agent is called in the note.
/// Build metadata (`+build`) is the same release; a pre-release suffix (`-alpha.1`) is never Known or Newer,
/// because it is not a build that was or will be recorded.
pub fn version_gate(name: &str, known: &[(u32, u32, u32)], version: Option<&str>) -> Gate {
    let parsed = version.and_then(|v| {
        let (core, suffix) = match v.find(['-', '+']) {
            Some(at) => v.split_at(at),
            None => (v, ""),
        };
        let mut parts = core.split('.').map(|p| p.parse::<u32>().ok());
        let triple = (parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some((v, triple, suffix.starts_with('-')))
    });
    let Some((v, (major, minor, patch), prerelease)) = parsed else {
        return Gate::Unknown(format!("{name}'s version could not be read"));
    };
    match known.iter().find(|f| f.0 == major && f.1 == minor) {
        Some(f) if patch >= f.2 && !prerelease => Gate::Known,
        Some(f) if patch > f.2 => Gate::Unknown(format!("{name} {v} is not one StackADE has recorded yet")),
        Some(_) => Gate::Unknown(format!("{name} {v} is older than the versions StackADE knows")),
        None if known.iter().all(|f| (major, minor) < (f.0, f.1)) => {
            Gate::Unknown(format!("{name} {v} is older than the versions StackADE knows"))
        }
        None if prerelease => Gate::Unknown(format!("{name} {v} is not one StackADE has recorded yet")),
        None => Gate::Newer(format!("{name} {v} sends events StackADE can't read")),
    }
}
