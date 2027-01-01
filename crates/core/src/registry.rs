//! The core's list of sessions: ids, names, order and recently closed.
//! The UI never invents any of these; it reads them from `snapshot()` or
//! follows `subscribe()`.

mod command_end;
mod conversations;
mod joined;
mod plan;
mod program_status;
mod question;
mod reported_end;
mod ssh;
mod turns;
mod unannounced;
mod unreadable;

pub(crate) use conversations::KEPT as CONVERSATIONS_KEPT;
pub use joined::ReportedWaits;
pub(crate) use program_status::now_ms;
pub use question::Typed;
pub use ssh::SshWatch;

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::lock::{Mutex, RwLock};
use crate::pty::{Mark, next_generation};
use crate::stuck::{StuckSignal, StuckTracker};
use stackade_protocol::api::{
    Activity, Attention, CommandState, Foreground, LiveState, LiveStatus, PortChip, ReferenceNote, SavedTab,
    ScriptKind, SessionInfo, SessionMode, SessionState, SessionsSnapshot, SetupResult, ShellPanelTurns, UiView,
};
use tokio::sync::watch;

/// A bell this soon after the person's own typing is its echo (a shell's refused key), not a program asking.
const TYPING_ECHO: Duration = Duration::from_secs(1);

/// Whether a terminal program's signal may become attention on this row. Never on a row with hook status:
/// its hooks already report the same moments. A notification always counts; a bare bell only while a
/// program runs (at the prompt it is a failed Tab completion) and not right after the person typed.
pub(crate) fn attention_allowed(info: &SessionInfo, bell: bool, last_input: Option<Instant>, now: Instant) -> bool {
    if info.live.is_some() {
        return false;
    }
    if !bell {
        return true;
    }
    // A harness running in the session is itself the program running; it has no prompt. One the tab was launched as is
    // gone once it returned to its shell.
    let busy = info.harness.is_some() || info.command == CommandState::Running || info.foreground.is_some();
    busy && last_input.is_none_or(|at| now.saturating_duration_since(at) >= TYPING_ECHO)
}

/// How many port chips a row keeps.
const MAX_PORTS: usize = 8;

/// How many closed sessions we remember for Reopen.
const MAX_CLOSED: usize = 10;

/// How many sessions a row remembers as run behind its shell (`Entry::behind_sessions`): a loop that starts harnesses in
/// the background keeps no more than this.
const BEHIND_SESSIONS: usize = 32;

/// What we need to start the same session again.
#[derive(Debug, Clone)]
pub struct Relaunch {
    pub profile_id: String,
    pub agent: Option<String>,
    pub cwd: String,
    /// The mode it started in. None for a plain shell.
    pub mode: Option<SessionMode>,
    /// The base name, as given (a renamed name when the user renamed it).
    pub name: String,
    /// The preset it started with ("deepseek"). Only the name: a restart or reopen recomputes the preset's
    /// environment, with the key, from the environment at that moment.
    pub preset: Option<String>,
    /// Runs as administrator through the elevated helper. A restart, resume or reopen starts it elevated again
    /// (a new UAC prompt) and never falls back to an ordinary start.
    pub elevated: bool,
}

/// The name a tab running `agent` gets when nobody named it: a supported harness's, or a recognised harness's program
/// name (`GLOSSARY.md`). None for any other id (an own agent): such a tab takes the own agent's name only while the own
/// agent StackADE launched it as runs (`Naming::Follows::own`), and keeps its shell's otherwise.
pub fn harness_name(agent: &str) -> Option<&'static str> {
    match agent {
        "claude" => Some("Claude Code"),
        "codex" => Some("Codex"),
        "antigravity" => Some("Antigravity"),
        _ => crate::agents::recognised::get(agent).map(|r| r.cli),
    }
}

/// What a shell tab's shell itself started, as the foreground watcher read it: the outermost program of the process
/// chain in front of the shell. The row shows the deepest one (`Foreground::program`), which a harness's tool children
/// (`git`, an MCP server, `wslhost`, the bridge through interop) change all the time; this one stays while the program the
/// person ran does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Started {
    /// Not read: no reading of the chain since the command began, or one that couldn't read the chain, whose program
    /// came from the typed line alone. The typed line is never taken for what runs.
    #[default]
    Unread,
    /// The chain was read and nothing runs in front of the shell.
    Nothing,
    /// The chain's outermost program, as the process list names it.
    Program(String),
}

impl Started {
    /// Whether this reading still shows what a hook's name was given over (`then`, `Entry::hook_mark_over`): the same
    /// program (by name, in any case), or still nothing in front. A reading that couldn't read the chain shows nothing
    /// new, so it keeps the name. A name given before any reading (`then` unread) is kept while nothing is read in front,
    /// as one given over nothing is, and when the first reading finds the shell started `bun`, `bunx`, `deno` or `node`,
    /// which runs a harness from its script or package: the owner's ruling on #422 (`bunx`, which Windows shows as its own
    /// process, by #442; `dx` runs as `deno`). That first reading is then what the name was given over
    /// (`Registry::set_read_foreground`). Any other program the watcher reads may be the one that took a crashed harness's
    /// place, so it takes the name.
    fn still_over(&self, then: &Started) -> bool {
        match (self, then) {
            (Started::Unread, _) => true,
            (Started::Nothing, Started::Nothing | Started::Unread) => true,
            (Started::Program(now), Started::Unread) => {
                matches!(
                    crate::profiles::detect::program_name(now).as_str(),
                    "bun" | "bunx" | "deno" | "node"
                )
            }
            (Started::Program(now), Started::Program(then)) => now.eq_ignore_ascii_case(then),
            _ => false,
        }
    }
}

/// What the program a launched own agent's process starts with is, when it is a supported harness's (a preset that runs
/// `codex`): that harness, whose hooks speak for the own agent while it runs (the owner's ruling of 2026-12-09 on #420),
/// and the program's file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnHooks {
    /// The supported harness's id: "claude", "codex" or "antigravity".
    pub harness: String,
    /// The file StackADE launched, whose version gates the harness's status (not the harness on PATH). None where it
    /// wasn't searched for (a WSL distro's program).
    pub program: Option<std::path::PathBuf>,
}

impl From<&str> for OwnHooks {
    /// A harness's hooks, with no file known.
    fn from(harness: &str) -> Self {
        Self {
            harness: harness.to_string(),
            program: None,
        }
    }
}

/// How a row is named.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Naming {
    /// Someone chose the name: the person, in the launcher or by a rename, or the start that asked for it (a script's, a
    /// sign-in's, a conversation's). It never changes by itself.
    Kept,
    /// StackADE named the row, and the name follows what runs in it: the harness's name while one runs
    /// (`harness_name`), else `shell`, the shell profile's name. `own` is the `name` in `agents.json` of the own agent the
    /// tab was launched as, read when it was launched or restored: the row's name while that own agent runs, as launched
    /// (the owner's ruling 3 on #400). An own agent the tab's shell runs, which StackADE only sees, names nothing.
    Follows { shell: String, own: Option<String> },
}

/// The tab a harness's report is for, and which of its processes sent it (#423): the generation its hook bridge names,
/// or None for one that names none (an older bridge), which is taken as the tab's current process's. A write a report
/// makes compares the generation under the registry's lock, so a report of a process a Restart replaced, read before the
/// Restart and written after it, changes nothing. A bare tab id is a report that names no process.
///
/// `agent` is the harness whose hook sent the report (#478, the owner's rules of 2026-12-10): it changes an open row's
/// status, attention or notices only while that harness is the row's (`Entry::takes_reports_of`). None for a write that
/// is no harness's report (an answer to a card, the timer that shows a Done the fold held) or a bare tab id, which leaves
/// that check to its caller.
///
/// `session` is the session of `agent` the report came from, when it names one (the owner's ruling 6 of 2026-12-10, on
/// #478): only the session the tab follows for its harness (`Entry::harness_session`) drives the row. A second session
/// of that harness in the tab (Claude Code's Bash tool running `claude -p`) runs below it and changes nothing on the row.
/// None where the report names no session, which leaves the harness's check alone; read only beside `agent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reporter<'a> {
    pub tab_id: &'a str,
    pub generation: Option<u64>,
    pub agent: Option<&'a str>,
    pub session: Option<&'a str>,
}

impl<'a> Reporter<'a> {
    /// Whether `entry`, the tab's, runs the process this report came from.
    fn sent(&self, entry: &Entry) -> bool {
        self.generation.is_none_or(|g| entry.generation == g)
    }
}

impl<'a> From<&'a str> for Reporter<'a> {
    fn from(tab_id: &'a str) -> Self {
        Self {
            tab_id,
            generation: None,
            agent: None,
            session: None,
        }
    }
}

impl<'a> From<&'a String> for Reporter<'a> {
    fn from(tab_id: &'a String) -> Self {
        tab_id.as_str().into()
    }
}

/// What a harness's own report (one of its hooks) says about the tab it came from, for `Registry::report_harness`.
/// `agent` is a supported harness's id; `session_id` its conversation's, when the report names one; `dir` the directory it
/// works in, exactly as it reported it, when the report names one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HarnessReport<'a> {
    /// A session started (`SessionStart`): as `Running`, a session that ended in the tab before may run again, and a tab
    /// whose launched harness returned to its shell takes this one's reports (`Registry::session_started_in`).
    Started {
        agent: &'a str,
        session_id: Option<&'a str>,
        dir: Option<&'a str>,
        start: Start,
    },
    /// The harness runs in the tab: any report of it but its start and its end.
    Running {
        agent: &'a str,
        session_id: Option<&'a str>,
        dir: Option<&'a str>,
    },
    /// The session ended (`SessionEnd`): its later reports name nothing.
    Ended {
        agent: &'a str,
        session_id: Option<&'a str>,
    },
    /// As `Running`, and a turn of the session started (`starts`: the person's prompt, or a model call where the harness
    /// has no event for one) or ended (`Stop`): a new session between its turns is a new conversation, one in a turn runs
    /// below it (`Entry::conversation_starts`).
    Turn {
        agent: &'a str,
        session_id: Option<&'a str>,
        dir: Option<&'a str>,
        starts: bool,
    },
    /// As a `Turn` that `starts`, for a harness that doesn't announce the conversation a person picks in it or resumes
    /// (Antigravity): the turn may be the first word of that conversation, so between the turns of the followed one it
    /// stands for the conversation's start (`Entry::unannounced_turn`). Send it for the first report of a person's prompt
    /// alone, never for a later one of the same turn, nor for a conversation the harness says another one started (a
    /// subagent): between turns nothing here tells either from a pick.
    UnannouncedTurn {
        agent: &'a str,
        session_id: Option<&'a str>,
        dir: Option<&'a str>,
    },
}

/// How a session's start came about, where its harness says so (`HarnessReport::Started`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// A new conversation, perhaps in a process that already runs (Codex's `/new` and `/clear`, Claude Code's `/clear`,
    /// Antigravity's new conversation), or a start that says no more.
    Conversation,
    /// A new process of the harness (Claude Code's `startup`): never a conversation the process in front switched to.
    Process,
    /// An earlier conversation runs again under its own id (Claude Code's `--resume` and `-c`, Codex's `resume`).
    Resumed,
    /// The conversation goes on in the process it runs in, after a compaction, which Claude Code and Codex also make by
    /// themselves: read as `Conversation`, but that it drops nothing the harness reported.
    Compacted,
}

/// What a CLI's status fold made of one report, for `update_live_turn`.
#[derive(Debug, Clone, PartialEq)]
pub struct Fold {
    pub live: LiveStatus,
    /// The report ended a turn that failed, though `live` is not Error.
    pub failed_turn: bool,
}

impl From<LiveStatus> for Fold {
    fn from(live: LiveStatus) -> Self {
        Fold {
            live,
            failed_turn: false,
        }
    }
}

/// Why `mark_unread` said no.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkRefusal {
    NotFound,
    /// No turn has finished in the tab's process: there is nothing to turn back to unread.
    NoTurn,
}

/// Why `begin_resume` said no.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResumeRefusal {
    NotFound,
    AlreadyRunning,
}

pub struct Entry {
    pub info: SessionInfo,
    /// The live status as the harness's hooks and the person's keys leave it, which the next event folds from. The row's own,
    /// `info.live`, is this with what the harness reports in its output (`registry::joined`), and only `show_status` writes
    /// it. The guard on StackADE's own typing reads this one (`awaits_answer`). Not serialized.
    hooked: Option<LiveStatus>,
    /// What joins the hooks' status and the reports in the output (`registry::joined`). Not serialized.
    joined: joined::Joined,
    /// How to reopen this session.
    pub spec: Relaunch,
    /// Which spawn of this tab is current (`pty::next_generation`). A process reports its exit with the generation it
    /// started with, so an old process (killed by a restart) cannot mark the new one Exited. The row shows it as
    /// `info.generation`, but for a tab restored and never started, whose number is no process's.
    pub generation: u64,
    /// The ids of the subagents the agent reports running. Not serialized; the row shows its size.
    running: std::collections::BTreeSet<String>,
    /// The main turn has stopped while subagents still run. Not serialized.
    waiting: bool,
    /// A finished turn the row has not shown yet: held a moment, so a turn that resumes at once never
    /// reads Done. Cleared by the next hook event, a process change or the end of a subagent wait.
    /// Not serialized.
    pending_done: Option<LiveStatus>,
    /// When the last held Done began that something took off the row before it showed (`registry::reported_end`): the
    /// notifier tells it by this. A new process keeps it. Not serialized.
    passed_done: Option<u64>,
    /// Whether background work brought that one (`LiveStatus::woken`). Not serialized.
    passed_woken: bool,
    /// A `SessionStart`, or any later main-agent hook event but `SessionEnd`, has landed for the current process (a
    /// new process clears it). Claude Code runs its hooks only after its folder-trust dialog is answered. Not
    /// serialized.
    session_started: bool,
    stuck: StuckTracker,
    /// When the person last typed into the session. Not serialized.
    last_input: Option<Instant>,
    /// The same, in ms since the Unix epoch, to compare with a live status's `since_ms`. Not serialized.
    last_input_ms: Option<u64>,
    /// The program reported OSC 9;4 progress (normal or indeterminate) and has not cleared it: the
    /// row holds Working, whatever the output watcher says. Only a row on the output fallback takes
    /// it. Not serialized.
    progress_hold: bool,
    /// Another agent runs in front of a row that was launched as an agent, and the launched one is gone from the
    /// foreground: the agent the watcher saw. The row still says what it was launched as. Not serialized.
    displaced_by: Option<String>,
    /// The harness the row was launched as has returned to its shell, for this process: the launch line's end mark said
    /// so (`set_harness_exited`), and a restart or resume clears it. Not part of the row, so not serialized.
    harness_exited: bool,
    /// Since the launched harness returned to its shell, a new harness's session started in front of it
    /// (`Entry::session_starts`), before the watcher names that harness: the row takes its reports again
    /// (`takes_reports`). Its leaving, the end of the shell's command and a new process take it. Not serialized.
    reopened: bool,
    /// The row's attention is an agent's own prompt that its status line reported (`agent_prompt`). Looking at the
    /// tab does not clear it. Not serialized.
    agent_prompt: bool,
    /// When a call last came (`note_attention`), which the row's attention, by its first one's time, doesn't say. For the
    /// notifier (`ReportedWaits::called`). Not serialized.
    called_ms: Option<u64>,
    /// The permission requests StackADE passed on, each until its question is over, and what was typed since
    /// (`registry::question`). The harness leaving and a new process take them all. Not serialized.
    asked: question::Questions,
    /// What the harness in the tab reported in its output (`registry::program_status`). Not serialized.
    reports: program_status::Reports,
    /// Ports the last port poll saw listening that are not chips yet: a port becomes a chip on its second poll in a row.
    /// Not serialized.
    listen_pending: Vec<u16>,
    /// The row's `foreground` names an agent because that agent's hooks said so (`mark_hook_agent`), not because the
    /// watcher read it: a WSL tab's processes are Linux ones the watcher can't see, and on any other tab the watcher
    /// may not have read it yet. In a WSL tab the watcher leaves such a foreground alone (elsewhere its next reading has
    /// the say, `hook_mark_watched`); the shell's prompt, a restart, an exit or the agent's SessionEnd take it. Not
    /// serialized.
    foreground_from_hooks: bool,
    /// The hook that named the `foreground` came from a tab whose processes the watcher reads (any tab but a WSL one,
    /// `Registry::report_watched_harness`): the name stands for the harness until the watcher reads that harness, which
    /// takes it over, or another program than the one it was given over (`hook_mark_over`), which takes it away. Read
    /// only while `foreground_from_hooks`. Not serialized.
    hook_mark_watched: bool,
    /// What the shell had started, as the watcher last read it, when a hook named the `foreground` on a tab it reads
    /// (`hook_mark_watched`): `wsl.exe` typed in a PowerShell tab, or unread (a `bun` that runs the harness, read after
    /// the hook named it, is then taken as what it was given over). Since #478 a hook names a harness on such a tab
    /// only where it can tell it is in front (`Entry::hook_in_front`). While the watcher reads the shell's same program,
    /// whatever runs below it, and no agent, the hook's name stays (`Started::still_over`). Not serialized.
    hook_mark_over: Started,
    /// What the shell started in the running command, as the watcher last read its process chain (`set_read_foreground`).
    /// Unread again at each command's start and end, and in a new process. Not serialized.
    started: Started,
    /// This process (generation) has sent an Executed mark at least once, so its prompt state can be trusted: a shell
    /// that skips the DEBUG trap (the person has one already) never sends one, and stays at Prompt while an agent runs.
    /// Reset by a restart or resume. Not serialized.
    executed_seen: bool,
    /// The session id of the last SessionEnd a hook reported for this process: a hook of that session that arrives
    /// later (a status line) must not mark the row again. Reset by a restart or resume. Not serialized.
    ended_session: Option<String>,
    /// The sessions whose hooks `hook_in_front` refused as behind the shell in this process (`hook_behind`), each with
    /// why: run in the background, at its trusted prompt, or where only the watcher can tell. A hook of one never names
    /// the row from then on (#478), not in the moment a later command starts before the watcher has read it; the watcher
    /// still can. One refused at the prompt never drives the row either (`runs_below`), unless it is resumed in front
    /// (`resumes`). At most `BEHIND_SESSIONS`, newest last. Reset by a restart or resume. Not serialized.
    behind_sessions: VecDeque<(String, Behind)>,
    /// The conversations that ran in the tab, the latest report last, and whether each one's harness left (#647,
    /// `registry::conversations`). Not serialized.
    conversations: Vec<conversations::Held>,
    /// A session refused at the prompt (`Behind::Prompt`) that was resumed where only the watcher can tell it runs in
    /// front: `agent` and the session's id, for the watcher's next reading in this command to confirm (`resumes`). Not
    /// serialized.
    resuming: Option<(String, String)>,
    /// The harness process in the tab whose events StackADE can't read, and the sentence its row shows while it runs
    /// (#687, `registry::unreadable`). Not serialized.
    unreadable: Option<unreadable::Unreadable>,
    /// Beside `info.turns`: when the last turn finished. Reset with the turns by a restart or resume. Not serialized.
    turn_state: turns::TurnState,
    /// The process (generation) that put `info.current_dir` where it is, by a report or by starting: None while it is
    /// the one the row was made or restored with, but the Sidebar Shell and the tab it becomes have their shell's from the
    /// first (#771). A Restart or Resume keeps the old directory until its process has started (`process_started`), unless
    /// that process reported first. Not serialized.
    dir_generation: Option<u64>,
    /// Counts each clearing of `info.current_project` by a move or an `ssh`, and each lookup of it that began (#524): a
    /// lookup that began before one sets nothing (`Registry::found_current_project`), even when the tab has come back to
    /// the directory it looked up. Not serialized.
    project_epoch: u64,
    /// Whether the row's name follows its harness. Saved with the tab as `named`.
    naming: Naming,
    /// The supported harness a launched own agent's program is (a preset that runs `codex`), read from the program its
    /// process was started with (`set_own_hooks`): its hooks speak for the own agent while that runs
    /// (`reporting_harness`; the owner's ruling of 2026-12-09 on #420). None for any other tab. Not serialized.
    own_hooks: Option<OwnHooks>,
    /// The harness, supported or recognised, a launched own agent's program is (a preset that runs `grok`), read from the
    /// program its process was started with (`set_own_program`): while that own agent runs in front, the delivery seam
    /// judges the tab by it (#464). None for any other tab. Not serialized.
    own_program: Option<String>,
    /// Where the shell side of the tab is: the launch directory, the shell's last report, or the directory the tab was
    /// restored in. The current directory unless a running harness reported its own. Not serialized.
    shell_dir: String,
    /// The session of the row's harness that the tab follows, and the directory it reported: the current directory while
    /// that harness is the row's (`follow_dir`). Not serialized.
    harness_session: Option<HarnessSession>,
    /// While the launched harness runs, the session of another harness that reported before the watcher named it the
    /// row's (`displaced_by`): it becomes the followed session, its directory with it, once the row names its harness.
    /// Gone with that session's end, a new process or the launched harness's return to its shell. Not serialized.
    displacing_session: Option<HarnessSession>,
    /// The `ssh` in front of the shell and the reports around it, beside the row's `ssh`. Not serialized.
    ssh: ssh::SshTrack,
    /// What a Resume click found of the tab's directories and conversation files that the Resume bar can't read, by
    /// each one's path as recorded (#410, the owner's rulings 33 and 41). A directory the tab reports again drops its
    /// own; a new process and a close drop them all. Not serialized.
    click_found: std::collections::HashMap<String, ClickFound>,
    /// The background the tab's last shell started with (`set_background`, #344). Saved with the tab as
    /// `terminal_background`.
    background: Option<String>,
    /// The command that runs in the tab's shell, for the row to say that it ended (`registry::command_end`). A new process
    /// clears it. Not serialized.
    command_end: command_end::CommandEnd,
}

/// What a Resume click found of a directory or a conversation file of a tab that the Resume bar can't read (a WSL
/// tab's, one on a distro's share, a network location): the bar shows the true plan from it, still unread, until the
/// tab tells otherwise (#410, the owner's rulings 33, 41 and 43).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ClickFound {
    /// A directory that no longer exists.
    Gone,
    /// A directory that is a network location, or reached through a link to one.
    Network,
    /// A directory with no form this PC opens.
    NoForm,
    /// A directory in a WSL distro that WSL doesn't list.
    NotInstalled,
    /// A directory in a WSL distro, while WSL didn't answer: the next check may find it.
    WslSilent,
    /// A conversation file that isn't there.
    Missing,
    /// A directory or a conversation file StackADE won't open, for this reason.
    Refused(String),
}

/// The session of the row's harness whose reports move the tab (`Entry::harness_session`): the first one that reported
/// while its harness was the row's, until it ends or its harness leaves. Another session of that harness meanwhile runs
/// below it (Claude Code's Bash tool running `claude -p`), and neither moves the tab nor ends its harness, nor, since the
/// owner's ruling 6 of 2026-12-10 (#478), changes anything else on the row (`Entry::takes_reports_of`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct HarnessSession {
    agent: String,
    /// The session's id, once a report named one.
    id: Option<String>,
    /// The directory it last reported.
    dir: Option<String>,
    /// A turn of it has started and not ended (`HarnessReport::Turn`), by its own events.
    in_turn: bool,
    /// That turn was cut short, by the harness's report alone (`registry::reported_end`).
    cut: Option<reported_end::Cut>,
    /// The session the row followed until such a report gave it to this one, and when that was.
    took_from: Option<(String, Instant)>,
}

/// Why a hook of a session was refused as behind the shell (`Entry::behind_sessions`, `Entry::hook_behind`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Behind {
    /// The shell was at its trusted prompt (`claude -p … &`): the session runs in the background, and never drives the
    /// row, though the watcher names its harness in front later (#478, the review of `ecd9a127`).
    Prompt,
    /// StackADE couldn't tell (another program read in front, a shell that sends no Executed mark): its hooks name
    /// nothing, and once the watcher names its harness in front its reports land (the owner's rule 2 of 2026-12-10).
    CantTell,
}

impl HarnessSession {
    /// Whether `agent`'s session `id` runs below this one: the same harness, and both ids are known and differ.
    fn below(&self, agent: &str, id: Option<&str>) -> bool {
        self.agent == agent && self.id.is_some() && id.is_some() && self.id.as_deref() != id
    }

    /// The id a report gives the session the tab starts to follow. An empty one is no id: Antigravity's status line sends
    /// it while it has no conversation, as it starts and at its `/resume`. So the next report that names one names the
    /// session. Beside a session whose id is known an empty one still runs below (`below`), so the line at `/resume`,
    /// which is no word of the conversation the tab follows, changes nothing on the row.
    fn named(id: Option<&str>) -> Option<String> {
        id.filter(|id| !id.is_empty()).map(str::to_string)
    }
}

impl Entry {
    /// A Running entry for a process `relaunch` started, with nothing reported yet. `reported`: the directory its shell
    /// last reported, where the current directory starts instead of the launch directory. `project`: the launch
    /// directory's (`projects::project_of`), found before the registry's lock is taken, since it may wait for WSL (#503).
    #[allow(clippy::too_many_arguments)]
    fn running(
        tab_id: &str,
        relaunch: Relaunch,
        project: String,
        generation: u64,
        script: Option<ScriptKind>,
        setup: Option<SetupResult>,
        reported: Option<&str>,
        naming: Naming,
    ) -> Self {
        let current = reported.unwrap_or(&relaunch.cwd).to_string();
        let mut entry = Entry {
            info: SessionInfo {
                tab_id: tab_id.to_string(),
                name: relaunch.name.clone(),
                agent: relaunch.agent.clone(),
                harness: None,
                profile_id: relaunch.profile_id.clone(),
                cwd: relaunch.cwd.clone(),
                current_dir: None,
                ssh: None,
                subfolder: String::new(),
                project,
                current_project: None,
                mode: relaunch.mode,
                preset: relaunch.preset.clone(),
                state: SessionState::Running,
                command: CommandState::Unknown,
                paused: false,
                foreground: None,
                live: None,
                activity: None,
                status_note: None,
                muted: false,
                elevated: relaunch.elevated,
                attention: None,
                stuck: None,
                ports: Vec::new(),
                script,
                setup,
                references: None,
                turns: Default::default(),
                generation: Some(generation),
            },
            hooked: None,
            joined: Default::default(),
            spec: relaunch,
            generation,
            running: Default::default(),
            waiting: false,
            pending_done: None,
            passed_done: None,
            passed_woken: false,
            session_started: false,
            stuck: StuckTracker::default(),
            last_input: None,
            last_input_ms: None,
            progress_hold: false,
            displaced_by: None,
            harness_exited: false,
            reopened: false,
            agent_prompt: false,
            called_ms: None,
            asked: Default::default(),
            reports: Default::default(),
            listen_pending: Vec::new(),
            foreground_from_hooks: false,
            hook_mark_watched: false,
            hook_mark_over: Started::Unread,
            started: Started::Unread,
            executed_seen: false,
            ended_session: None,
            behind_sessions: VecDeque::new(),
            conversations: Vec::new(),
            resuming: None,
            unreadable: None,
            turn_state: Default::default(),
            dir_generation: None,
            project_epoch: 0,
            naming,
            own_hooks: None,
            own_program: None,
            shell_dir: String::new(),
            harness_session: None,
            displacing_session: None,
            ssh: Default::default(),
            click_found: Default::default(),
            background: None,
            command_end: Default::default(),
        };
        entry.follow_shell(&current);
        entry.follow_harness();
        entry
    }

    /// The harness the row was launched as is still the one in front: it has not returned to its shell (the launch
    /// line's end mark). Until then the watcher reads the row only for an agent that took its place (`displaced_by`), and
    /// no hook names another; after it, the row is a shell row like any other.
    fn launched_running(&self) -> bool {
        self.info.agent.is_some() && !self.harness_exited
    }

    /// The harness running in the tab now: the launched one while it runs, or the agent that took its place, else the
    /// agent in front of the shell (the watcher's reading, or a hook's mark).
    fn running_harness(&self) -> Option<String> {
        if self.launched_running() {
            self.displaced_by.clone().or_else(|| self.info.agent.clone())
        } else {
            self.info.foreground.as_ref().and_then(|f| f.agent.clone())
        }
    }

    /// The harness whose own reports (its hooks) are the row's harness's: while the own agent the row was launched as runs
    /// in front and its program is a supported harness's (`own_hooks`, a preset that runs `codex`), that harness; else the
    /// row's `harness`. The owner's ruling of 2026-12-09 on #420: such a row keeps the own agent's name and harness, and
    /// shows that harness's hook status (Needs you, Done). The name and the status are separate.
    fn reporting_harness(&self) -> Option<&str> {
        self.own_hooks_in_front().or(self.info.harness.as_deref())
    }

    /// `own_hooks`, while the own agent the row was launched as runs in front: the supported harness whose hooks speak
    /// for it then. None for any other row, and for this one once its own agent returned to its shell or another agent
    /// took its place.
    fn own_hooks_in_front(&self) -> Option<&str> {
        self.own_in_front().map(|own| own.harness.as_str())
    }

    /// `own_hooks`, while the own agent the row was launched as runs in front.
    fn own_in_front(&self) -> Option<&OwnHooks> {
        let harness = self.info.harness.as_deref();
        (self.launched_running() && harness.is_some() && harness == self.info.agent.as_deref())
            .then_some(self.own_hooks.as_ref())
            .flatten()
    }

    /// The one writer of the row's `harness`, and of the name that follows it (`Naming::Follows`). Every change to what
    /// it reads (the foreground, the launched harness's end, a displacing agent, a new process) calls it. A row that is
    /// not Running keeps what ran when it stopped: Resume reads it. True when the row changed.
    fn follow_harness(&mut self) -> bool {
        if self.info.state != SessionState::Running {
            return false;
        }
        self.follow_harness_now()
    }

    /// `follow_harness`, whatever the row's state: for a process that has just started (`process_started_in`), whose
    /// exit may have come first. The harness that row keeps is what this process started, never the old one's (#410).
    fn follow_harness_now(&mut self) -> bool {
        let harness = self.running_harness();
        // The own agent the tab was launched as runs, not one that took its place.
        let own_runs = self.launched_running() && harness.is_some() && harness == self.info.agent;
        let name = match &self.naming {
            Naming::Kept => None,
            Naming::Follows { shell, own } => Some(
                harness
                    .as_deref()
                    .and_then(harness_name)
                    .map(String::from)
                    .or_else(|| own.clone().filter(|_| own_runs))
                    .unwrap_or_else(|| shell.clone()),
            ),
        };
        let mut changed = false;
        if self.info.harness != harness {
            // What the harness that leaves reported goes with it, by whatever path it leaves.
            let left = self.info.harness.is_some();
            if left {
                self.drop_harness_status();
            }
            self.info.harness = harness;
            if self.info.harness.is_some() {
                self.command_end.harness_runs();
            }
            changed = true;
            if left {
                self.reporter_left();
            }
            self.show_status();
            // A shell row no longer running a harness keeps no output activity.
            self.drop_activity_without_agent();
            // A recognised harness in front gets no "needs you" (`note_attention`): attention from before it came takes
            // its reminder with it, since the row and the tray no longer show it.
            if self.runs_recognised() {
                self.drop_attention();
            }
            // The directory a harness reported is the tab's only while that harness runs.
            if self
                .harness_session
                .as_ref()
                .is_some_and(|session| self.reporting_harness() != Some(session.agent.as_str()))
            {
                self.harness_session = None;
                self.follow_dir();
            }
            // A harness that took the launched one's place and reported before it was named: its report counts now.
            if self.harness_session.is_none()
                && self.launched_running()
                && self
                    .displacing_session
                    .as_ref()
                    .is_some_and(|session| self.reporting_harness() == Some(session.agent.as_str()))
            {
                self.harness_session = self.displacing_session.take();
                self.follow_dir();
            }
            // The marked process is named again: after its session's end took the name a hook gave (`/clear`), or in a
            // row the shell panel's shell became.
            self.show_unreadable();
        }
        if let Some(name) = name
            && self.info.name != name
        {
            self.info.name = name;
            changed = true;
        }
        changed
    }

    /// The shell side of the tab is in `dir`: its shell reported it, its process started in its launch directory, or it
    /// was restored there. True when the row changed.
    fn follow_shell(&mut self, dir: &str) -> bool {
        // The shell is in it, a report placed as its own (never an `ssh`'s): whatever a Resume click found of it no
        // longer holds (#410).
        self.click_found.remove(dir);
        dir.clone_into(&mut self.shell_dir);
        self.follow_dir()
    }

    /// The one writer of the tab's current directory, and of the subfolder read from it: the directory the running
    /// harness reported, else the shell side's. True when the row changed.
    fn follow_dir(&mut self) -> bool {
        let dir = match &self.harness_session {
            Some(HarnessSession {
                agent, dir: Some(dir), ..
            }) if self.reporting_harness() == Some(agent.as_str()) => dir,
            _ => &self.shell_dir,
        };
        if self.info.current_dir.as_deref() == Some(dir) {
            return false;
        }
        self.info.subfolder = crate::projects::reported_subfolder(dir, &self.info.project);
        self.info.current_dir = Some(dir.clone());
        // The old directory's project is not this one's: it is found again off the lock (`found_current_project`, #524).
        self.info.current_project = None;
        self.project_epoch += 1;
        true
    }

    /// `agent`'s own report says it runs in this tab, in session `session_id`, working in `dir` if the report names
    /// one. On a shell row it names the harness as `mark_hook` says, `watched` saying whether the watcher reads the tab's
    /// processes; on a row whose launched harness runs, only that harness's report counts. While `agent` is the row's
    /// harness, the session becomes the one the tab follows (`harness_session`) unless another of `agent` is, and its
    /// directory counts; a session that has ended, or one below the followed one, moves nothing. True when the row
    /// changed.
    fn harness_runs(&mut self, agent: &str, session_id: Option<&str>, dir: Option<&str>, watched: bool) -> bool {
        if self.info.state != SessionState::Running || self.info.paused {
            return false;
        }
        let mut changed = false;
        let ended = session_id.is_some() && self.ended_session.as_deref() == session_id;
        if !self.launched_running() {
            self.displacing_session = None;
            changed |= self.mark_hook(agent, session_id, watched);
        } else if !ended
            && self.info.agent.as_deref() != Some(agent)
            && self.info.harness.as_deref() != Some(agent)
            && self.reporting_harness() != Some(agent)
        {
            // Another harness than the launched one, not yet named in its place (`displaced_by`): its report waits for
            // the watcher to name it (`follow_harness`). A newer session of it takes the place of an older one.
            let held = self.displacing_session.take().filter(|held| {
                held.agent == agent && (held.id.is_none() || session_id.is_none() || held.id.as_deref() == session_id)
            });
            self.displacing_session = Some(HarnessSession {
                agent: agent.to_string(),
                id: held
                    .as_ref()
                    .and_then(|h| h.id.clone())
                    .or_else(|| HarnessSession::named(session_id)),
                in_turn: held.as_ref().is_some_and(|h| h.in_turn),
                cut: None,
                took_from: None,
                dir: dir.map(str::to_string).or_else(|| held.and_then(|h| h.dir)),
            });
        }
        // A session refused at the trusted prompt runs below too (`runs_below`), so it never becomes the one the tab
        // follows. One refused where StackADE couldn't tell runs in front, now that the watcher names its harness (the
        // owner's rule 2 of 2026-12-10): it is behind the shell no more.
        if !ended && !self.runs_below(agent, session_id) && self.reporting_harness() == Some(agent) {
            if let Some(id) = session_id {
                self.forget_behind(id);
            }
            let followed = match self.harness_session.take() {
                Some(followed) if followed.agent == agent => followed,
                _ => HarnessSession {
                    agent: agent.to_string(),
                    id: None,
                    dir: None,
                    in_turn: false,
                    cut: None,
                    took_from: None,
                },
            };
            if let Some(dir) = dir {
                // The harness works in it: whatever a Resume click found of it no longer holds (#410).
                self.click_found.remove(dir);
            }
            // A session it reports has its conversation file again, whatever a click found missing before (#410).
            if session_id.is_some() {
                self.click_found.retain(|_, found| *found != ClickFound::Missing);
            }
            self.harness_session = Some(HarnessSession {
                id: followed.id.or_else(|| HarnessSession::named(session_id)),
                dir: dir.map(str::to_string).or(followed.dir),
                ..followed
            });
            changed |= self.follow_dir();
        }
        changed
    }

    /// The program of `agent` when a hook of its session `session_id` may stand for it running in front of this shell:
    /// a supported harness (a recognised one's hooks mark nothing, since StackADE shows no status for one), on a Running,
    /// unpaused row whose launched harness doesn't run, whose shell is not at its prompt (once this process has sent an
    /// Executed mark, so its prompt state can be trusted: a background `claude -p … &` or a `/clear` after `/exit`
    /// reports from there), whose foreground names no other agent, and not for a session that ended here.
    ///
    /// On a tab whose processes the watcher reads (`watched`), the owner's rule 2 of 2026-12-10 (#478): a hook stands for
    /// its harness in front only where it can tell, in a shell that has sent an Executed mark and whose command the
    /// watcher has read nothing else in front of (`other_program_read`). Where it can't (another program in front, as
    /// `npm test` while `claude -p … &` reports; a shell that sends no Executed mark, cmd or one whose integration is off)
    /// only the watcher's own reading names the harness, and its reports land from then on. A WSL tab's watcher reads
    /// no Linux process, so there the hooks alone name it, as before. A session a hook was refused for that way runs
    /// behind the shell (`behind_sessions`, which `mark_hook` keeps): its hooks are refused from then on, in a later
    /// command too, where before the watcher's first reading nothing else could tell it from one in front.
    fn hook_in_front(&self, agent: &str, session_id: Option<&str>, watched: bool) -> Option<&'static str> {
        self.hook_in_front_now(agent, session_id, watched)
            .filter(|_| !session_id.is_some_and(|id| self.behind_of(id).is_some()))
    }

    /// `hook_in_front` by the tab's state alone: whatever the session's hooks were refused as before
    /// (`behind_sessions`).
    fn hook_in_front_now(&self, agent: &str, session_id: Option<&str>, watched: bool) -> Option<&'static str> {
        // The program names of the supported harnesses (`ADAPTER_EXES` in the manifest).
        let program = crate::profiles::detect::agent_command(agent)
            .filter(|_| crate::agents::recognised::get(agent).is_none())?;
        let other_agent = self
            .info
            .foreground
            .as_ref()
            .and_then(|f| f.agent.as_deref())
            .is_some_and(|a| a != agent);
        let refused = self.info.state != SessionState::Running
            || self.info.paused
            || self.launched_running()
            || (session_id.is_some() && self.ended_session.as_deref() == session_id)
            || other_agent
            || self.hook_behind(program, watched).is_some();
        (!refused).then_some(program)
    }

    /// The watcher's own reading names `agent` in front of the shell: not a name a hook gave.
    fn watcher_names(&self, agent: &str) -> bool {
        !self.foreground_from_hooks && self.info.foreground.as_ref().and_then(|f| f.agent.as_deref()) == Some(agent)
    }

    /// `agent`'s session `session_id` says it runs again: its start says it was resumed (`Start::Resumed`: Claude Code,
    /// Codex), or, for a harness whose resume sends no start (Antigravity's `--conversation`), the first model call of a
    /// person's prompt starts a turn of it (`HarnessReport::UnannouncedTurn`). A background run's later start says no
    /// resume (`compact`), and a background Antigravity run sends its one prompt as it starts, so neither says this of a
    /// session refused at the trusted prompt (`Behind::Prompt`) while it runs on. Such a session is
    /// resumed in front (the owner's ruling 6 of 2026-12-10, #478) where the watcher's own reading names `agent` in front,
    /// or a hook of it may stand in front of the shell but for that refusal and the session's end (`hook_in_front_now`;
    /// a resume runs an ended session again, as `session_starts` says): in a tab whose processes the watcher can't read
    /// (`watched` false), or one where it reads `agent` in front already, it runs behind the shell no more. In a watched
    /// tab whose watcher hasn't read the command yet, its next reading that names `agent` does that (`resuming`). Not
    /// before: a later command's start is the moment a background run's hook can't be told from one in front
    /// (`e620b19c`).
    fn resumes(&mut self, agent: &str, session_id: Option<&str>, watched: bool) {
        let Some(id) = session_id.filter(|id| self.behind_of(id) == Some(Behind::Prompt)) else {
            return;
        };
        let read = watched && self.watcher_names(agent);
        if !read && self.hook_in_front_now(agent, None, watched).is_none() {
            return;
        }
        if !watched || read {
            self.forget_behind(id);
        } else {
            self.resuming = Some((agent.to_string(), id.to_string()));
        }
    }

    /// Why a hook of the harness whose program is `program` can't stand for it in front of the shell, as
    /// `hook_in_front` says, or None where it can: the shell is at its trusted prompt (`Behind::Prompt`), or, on a
    /// watched tab, only the watcher can tell (`Behind::CantTell`). The session of such a hook runs behind the shell, as
    /// far as StackADE can know (`behind_sessions`).
    fn hook_behind(&self, program: &str, watched: bool) -> Option<Behind> {
        let at_prompt = self.executed_seen && matches!(self.info.command, CommandState::Prompt { .. });
        // A shell that sends no Executed mark is cmd (or one whose integration is off): there StackADE can't tell a
        // harness started in the background (`start /b claude -p`) from one in front, so the watcher's reading decides.
        // The owner's ruling 4 of 2026-12-11 (#478) keeps this as a known limit: #384 drops cmd as a shell.
        let cant_tell = watched && (!self.executed_seen || self.other_program_read(program));
        if at_prompt {
            Some(Behind::Prompt)
        } else {
            cant_tell.then_some(Behind::CantTell)
        }
    }

    /// Why the session `id`'s hooks were refused as behind the shell, if they were (`behind_sessions`).
    fn behind_of(&self, id: &str) -> Option<Behind> {
        self.behind_sessions
            .iter()
            .find(|(behind, _)| behind == id)
            .map(|(_, why)| *why)
    }

    /// Whether session `session_id` was refused at the shell's trusted prompt (`Behind::Prompt`): it runs in the
    /// background, and drives nothing on the row.
    fn behind_at_prompt(&self, session_id: Option<&str>) -> bool {
        session_id.and_then(|id| self.behind_of(id)) == Some(Behind::Prompt)
    }

    /// The watcher has read another program than `harness` (a harness's program name) in front of the shell in its
    /// running command, or nothing there: what the shell started (`started`), else, where it couldn't read the chain,
    /// what the row shows from the typed line. `wsl.exe` is never one, since a harness inside it is one the watcher can't
    /// see: a hook names it there, as the owner ruled on #408
    /// (`a_hooks_name_stays_while_the_program_it_was_given_over_stays_in_front`).
    fn other_program_read(&self, harness: &str) -> bool {
        let other = |program: &str| {
            let name = crate::profiles::detect::program_name(program);
            name != "wsl" && !name.eq_ignore_ascii_case(harness)
        };
        match &self.started {
            Started::Unread => self
                .info
                .foreground
                .as_ref()
                .is_some_and(|f| f.agent.is_none() && other(&f.program)),
            Started::Nothing => true,
            Started::Program(program) => other(program),
        }
    }

    /// `agent`'s session `session_id` started in this tab (its own start report). A session that ended here may run
    /// again under its own id (`claude --resume`). On a row whose launched harness has returned to its shell, which
    /// takes no report (`takes_reports`), the start is never the late word of the harness that left: where a hook may
    /// stand for `agent` in front of the shell (`hook_in_front`), the row takes this harness's reports from now on,
    /// before the watcher names it. `watched`: the watcher reads the tab's processes. Changes nothing the row shows.
    fn session_starts(&mut self, agent: &str, session_id: Option<&str>, watched: bool) {
        self.ended_session = None;
        if !self.takes_reports() && self.hook_in_front(agent, session_id, watched).is_some() {
            self.reopened = true;
        }
    }

    /// `agent`'s session `session_id` started while the tab follows another of its sessions (`harness_session`). The owner's
    /// ruling of 2026-12-09 (#423): a tab runs one conversation of a harness at a time, so a new one that starts between
    /// the followed one's turns (Codex's `/new`, `/clear` or `/resume`, which send no end for the old one; Antigravity,
    /// which has no end hook) ends the followed one, and the new one becomes the tab's (`harness_runs`). One that starts
    /// in a turn runs below it (Claude Code's Bash tool running `claude -p`): the followed one goes on. The turns are the
    /// followed session's own events (`HarnessReport::Turn`), so a row with no live status (a version StackADE has no
    /// status for, or status off) tells the two apart too. Returns whether the row changed.
    ///
    /// The owner's ruling 3 of 2026-12-11 (#478) overrides #423's here: the new one takes the row only where it is
    /// accepted as in front. Not a new process of the harness (`Start::Process`: a `claude -p` the followed session's
    /// Bash tool started in the background, whose start comes after that session's turn ended), which can't be the
    /// conversation the process in front switched to; not a session refused at the trusted prompt (`Behind::Prompt`);
    /// and on a shell row only where a hook of it may stand in front (`hook_in_front`) or the watcher's own reading names
    /// its harness there, which in cmd decides (the owner's ruling 4). A launched harness that runs is the one in front.
    ///
    /// A conversation picked in a harness that announces none starts so too, by its first turn (`unannounced_turn`).
    fn conversation_starts(&mut self, agent: &str, session_id: Option<&str>, start: Start, watched: bool) -> bool {
        let in_front = start != Start::Process
            && !self.behind_at_prompt(session_id)
            && (self.launched_running()
                || self.watcher_names(agent)
                || self.hook_in_front(agent, session_id, watched).is_some());
        let Some(followed) = self
            .harness_session
            .as_ref()
            .filter(|f| in_front && f.below(agent, session_id) && !f.in_turn)
        else {
            return false;
        };
        let old = followed.id.clone();
        // Only a running turn queues a question, so one that stands says that the row may have missed the turn's start (it
        // was the Sidebar Shell then, or the watcher read the harness later), and `session_id` may be what a tool of that
        // turn runs. Nor is it known to be: after a turn that failed it is `/new`, whose waits are the row's. So the row
        // follows it all the same, and the question is put aside, not ended with the followed session (#797).
        let queued = self.asked.take_aside();
        let had_status = self.hooked.is_some();
        let changed = self.harness_ended(agent, old.as_deref()).1;
        match queued {
            Some(queued) => self.still_queued(queued, had_status) | changed,
            None => changed,
        }
    }

    /// A turn of `agent`'s session `session_id` started (`starts`) or ended: the followed session's own, or one of a
    /// session whose id the reports don't name, marks it in a turn or between turns. A session below it changes nothing.
    /// A model call that is still on its way from a turn that was cut short leaves that as it is: the next message does not.
    fn turn(&mut self, agent: &str, session_id: Option<&str>, starts: bool) {
        let Some(followed) = self.harness_session.as_mut().filter(|f| f.agent == agent) else {
            return;
        };
        if session_id.is_none() || followed.id.is_none() || followed.id.as_deref() == session_id {
            followed.in_turn = starts;
            followed.cut.take_if(|_| !starts);
        } else if let Some(cut) = followed.cut.as_mut().filter(|_| !starts) {
            cut.forget(session_id);
        }
    }

    /// A hook of `agent` names it in front of this shell row: see `Registry::mark_hook_agent`. `watched`: the watcher
    /// reads this tab's processes, so its next reading has the say (`hook_mark_watched`). True when the row changed.
    fn mark_hook(&mut self, agent: &str, session_id: Option<&str>, watched: bool) -> bool {
        let Some(program) = self.hook_in_front(agent, session_id, watched) else {
            self.note_behind(agent, session_id, watched);
            return false;
        };
        // The watcher already sees it in front: the watcher, which also sees it leave, keeps the say.
        let seen = !self.foreground_from_hooks
            && self.info.foreground.as_ref().and_then(|f| f.agent.as_deref()) == Some(agent);
        if seen {
            return false;
        }
        let foreground = Some(Foreground {
            program: program.into(),
            command_line: None,
            agent: Some(agent.into()),
        });
        // A mark already standing stays as it was made: whether the watcher reads the tab doesn't change.
        if self.foreground_from_hooks && self.info.foreground == foreground {
            return false;
        }
        // What stood in front until now is the watcher's reading: a hook's mark of another agent refuses this one
        // (`hook_in_front`), and one of this agent returned above. The name is given over what the shell started, as the
        // watcher last read its chain, never over the program the row shows (the chain's deepest, which the harness's
        // tool children change) nor one taken from the typed line.
        self.hook_mark_over = self.started.clone();
        // Also for Antigravity's status line on its first screens, whose question is reported by then: a printed file's wait
        // looks the same, and only the watcher's own reading, which returned above, tells the two apart (#799).
        self.reported_before_a_hook();
        self.foreground_from_hooks = true;
        self.hook_mark_watched = watched;
        if self.info.foreground == foreground {
            return false;
        }
        self.info.foreground = foreground;
        self.follow_harness();
        true
    }

    /// A hook of `agent`'s session `session_id` was refused: where that was because it runs behind the shell
    /// (`hook_behind`), on a Running, unpaused shell row, the session is remembered as such, with why
    /// (`behind_sessions`). One refused where StackADE couldn't tell and then at the trusted prompt is remembered as
    /// refused at the prompt. A session the row's harness already is, by the watcher's reading, is not: it runs in front.
    /// Nor is an empty id, which names no session (`HarnessSession::named`): the next harness's first lines send it too.
    fn note_behind(&mut self, agent: &str, session_id: Option<&str>, watched: bool) {
        let Some(id) = session_id.filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(program) = crate::profiles::detect::agent_command(agent) else {
            return;
        };
        if self.info.state != SessionState::Running
            || self.info.paused
            || self.launched_running()
            || self.info.harness.as_deref() == Some(agent)
        {
            return;
        }
        let Some(why) = self.hook_behind(program, watched) else {
            return;
        };
        if let Some((_, known)) = self.behind_sessions.iter_mut().find(|(behind, _)| behind == id) {
            if why == Behind::Prompt {
                *known = why;
            }
            return;
        }
        if self.behind_sessions.len() == BEHIND_SESSIONS {
            self.behind_sessions.pop_front();
        }
        self.behind_sessions.push_back((id.to_string(), why));
    }

    /// The session `id` runs behind the shell no more (`behind_sessions`): it was resumed in front, or the row follows it.
    fn forget_behind(&mut self, id: &str) {
        self.behind_sessions.retain(|(behind, _)| behind != id);
    }

    /// `agent`'s session `session_id` ended: a hook of it can't name the row again, the foreground its hooks set goes
    /// with the status they reported, and the directory it reported is the tab's no more. A session below the one the
    /// tab follows (`HarnessSession::below`) ends alone: the harness it runs in goes on. Returns whether a hook's mark
    /// was taken, and whether the row changed.
    fn harness_ended(&mut self, agent: &str, session_id: Option<&str>) -> (bool, bool) {
        self.conversation_ended(agent, session_id);
        if let Some(id) = session_id {
            self.ended_session = Some(id.to_string());
        }
        if self.runs_below(agent, session_id) {
            return (false, false);
        }
        if self.displacing_session.as_ref().is_some_and(|s| s.agent == agent) {
            self.displacing_session = None;
        }
        let had_status = self.hooked.is_some();
        let anothers = self.asked.take_anothers(agent, session_id);
        let cleared = self.foreground_from_hooks
            && self.info.foreground.as_ref().and_then(|f| f.agent.as_deref()) == Some(agent)
            && self.drop_hook_agent();
        let mut changed = cleared;
        // The watcher named it (or took a hook's mark over): it keeps the harness until it sees the process go, but what
        // the harness reported goes now. A launched harness's end is folded instead: its row shows Ended.
        if !cleared
            && !self.launched_running()
            && self.info.harness.as_deref() == Some(agent)
            && self.info.state == SessionState::Running
        {
            let before = self.info.clone();
            self.drop_harness_status();
            // A session's end is not its process's (`/clear`).
            self.show_unreadable();
            changed |= self.info != before;
        }
        if self.harness_session.as_ref().is_some_and(|s| s.agent == agent) {
            self.harness_session = None;
            changed |= self.follow_dir();
        }
        if let Some(queued) = anothers {
            changed |= self.still_queued(queued, had_status);
        }
        (cleared, changed)
    }

    /// Whether `agent`'s session `session_id` runs beside the tab's front, so that it drives nothing on the row and its end
    /// ends only itself: below the session the tab follows, in that session's harness, or in the background, as its
    /// hooks were refused at the shell's trusted prompt (`Behind::Prompt`; #478, the review of `ecd9a127`). The latter
    /// holds once the watcher names its harness in front too, while the tab follows no session of it yet.
    fn runs_below(&self, agent: &str, session_id: Option<&str>) -> bool {
        self.harness_session
            .as_ref()
            .is_some_and(|followed| followed.below(agent, session_id))
            || self.behind_at_prompt(session_id)
    }

    /// True for a row the output watcher fills: Running, not paused, without live status, and a harness runs in it
    /// (`harness`), launched as one or typed into a shell.
    fn takes_activity(&self) -> bool {
        self.info.state == SessionState::Running
            && !self.info.paused
            && self.info.live.is_none()
            && !self.runs_recognised()
            && self.info.harness.is_some()
    }

    /// The harness running in the row (`harness`) is a recognised one, launched as one or in front of a shell. StackADE
    /// shows no status for one: no live status, no output activity, no turns and no "needs you".
    fn runs_recognised(&self) -> bool {
        self.info
            .harness
            .as_deref()
            .is_some_and(|agent| crate::agents::recognised::get(agent).is_some())
    }

    /// A shell row that no longer runs a harness keeps no output activity or hold.
    fn drop_activity_without_agent(&mut self) {
        if !self.takes_activity() && self.info.harness.is_none() {
            self.info.activity = None;
            self.progress_hold = false;
        }
    }

    /// Whether the row waits for subagents, and the last one has ended: Claude Code's, or Antigravity's (#813).
    fn awaits_subagents_end(&self) -> bool {
        let none_works = if self.reports_its_ends() {
            self.awaits_its_parents_end()
        } else {
            self.waiting && self.running.is_empty()
        };
        none_works
            && self.info.state == SessionState::Running
            && self
                .hooked
                .as_ref()
                .is_some_and(|live| live.state == LiveState::Working)
    }

    /// Forgets what the old process reported: its live status, its output activity and the note
    /// that said why there was no status. A new process, or none, starts blank.
    fn clear_live(&mut self) {
        self.unreadable = None;
        self.clear_agent_status();
        self.forget_command();
        self.drop_reports();
        self.info.ports.clear();
        self.listen_pending.clear();
    }

    /// `clear_live`, but the ports stay: they belong to the row's shell, not to the agent that reported.
    fn clear_agent_status(&mut self) {
        self.drop_harness_status();
        self.displaced_by = None;
    }

    /// Forgets what a harness reported, when it leaves the tab: its live status, its attention, its stuck verdict, its
    /// output activity, its note, its subagents and a held Done, that its session started (`session_started`), and the
    /// reports it took on a row it reopened (`reopened`). What it says in its output stands until its process goes
    /// (`registry::program_status`): a session's end (`/clear`) is not that.
    fn drop_harness_status(&mut self) {
        self.reopened = false;
        self.drop_held();
        self.hooked = None;
        self.joined = Default::default();
        self.asked = Default::default();
        self.drop_attention();
        self.info.stuck = None;
        self.stuck = StuckTracker::default();
        self.info.activity = None;
        self.progress_hold = false;
        self.info.status_note = None;
        self.running.clear();
        self.waiting = false;
        self.session_started = false;
        self.show_status();
    }

    /// Whether a harness's report (a hook's fold) may land on the row: not on one whose launched harness has returned to
    /// its shell while nothing runs in front, where only the late word of the harness that left (a SessionEnd after the
    /// end mark) could come from. A new harness's session that started in front of the shell since (`reopened`) is one
    /// the watcher has not named yet: its reports land.
    fn takes_reports(&self) -> bool {
        !(self.info.agent.is_some() && self.harness_exited && self.info.harness.is_none() && !self.reopened)
    }

    /// `takes_reports`, for a report of `agent` (None: one that names no harness). The owner's rules of 2026-12-10
    /// (#478): a harness's report changes the row's live status, attention or notices only while it is the tab's
    /// foreground harness, the row's `harness`: the one it was launched as while that runs, the one the watcher reads in
    /// front, or one whose hook named it while it was in front (`hook_in_front`, which waits for the watcher's reading
    /// where it can't tell), or, for a launched own agent whose program is a supported harness's, that harness
    /// (`reporting_harness`). A harness started in the background of the tab (`claude -p … &` at the prompt, or behind
    /// another program) is none of them, so what it reports lands nowhere.
    ///
    /// `session`: the session of `agent` the report came from (None: it names none). The owner's ruling 6 of 2026-12-10:
    /// of the row's harness only the session the tab follows (`harness_session`) drives it. Another session of that
    /// harness runs below it (`runs_below`): Claude Code's Bash tool running `claude -p`, which starts in the followed
    /// session's turn, changes nothing on the row. A new conversation in front takes the followed session's place
    /// (`conversation_starts`, or the old one's end: `/clear`, `/resume`) before its first report folds, and a subagent
    /// reports its parent's session, so both drive it. A report that names no session is taken by its harness alone. A
    /// session refused at the trusted prompt runs below too (`runs_below`), once the watcher names its harness as well.
    fn takes_reports_of(&self, agent: Option<&str>, session: Option<&str>) -> bool {
        self.takes_reports()
            && agent.is_none_or(|agent| self.reporting_harness() == Some(agent) && !self.runs_below(agent, session))
    }

    /// Takes away the agent a hook named: the foreground, and the status that agent reported. False when no hook
    /// had named one.
    fn drop_hook_agent(&mut self) -> bool {
        if !std::mem::take(&mut self.foreground_from_hooks) {
            return false;
        }
        self.info.foreground = None;
        self.clear_agent_status();
        self.follow_harness();
        true
    }

    /// The person typed `typed` into the session: whatever asked for them is seen, and a question that waited may be
    /// answered (`Entry::answered_by`). True when the row changed.
    fn typed(&mut self, typed: Typed) -> bool {
        self.last_input = Some(Instant::now());
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .map(|d| d.as_millis() as u64);
        self.last_input_ms = now_ms;
        if typed == Typed::Answer {
            self.enter_typed();
        }
        // By what the row shows, before the key answers anything there.
        let dismissed = typed == Typed::Esc && self.plan_dismissed();
        let answered = self.answered_by(typed, now_ms.unwrap_or(0)) | dismissed;
        // A step only moves in the harness's own prompt: dropped here, it would no longer keep StackADE from typing into it,
        // and the next status line would raise it anew.
        if typed == Typed::Step && self.agent_prompt {
            return answered;
        }
        self.drop_attention() | answered
    }

    /// Takes the row's attention, whoever raised it, and the claim an agent prompt had on it. True when there was some.
    /// A wait the harness reports itself stays: only its own word ends it (`show_status`).
    fn drop_attention(&mut self) -> bool {
        self.agent_prompt = false;
        self.call_dropped();
        self.info.attention.take_if(|a| a.asked_for.is_none()).is_some()
    }

    /// Sets attention, or keeps the one already set: a flood of bells is one attention, from its first
    /// signal. A later message fills in a missing one. True when the row changed: a later call alone is none, so a flood
    /// broadcasts nothing, and the notifier reads its time on its next tick (`called_ms`).
    ///
    /// Never on a row that runs a recognised harness: it gets no "needs you" (AGENTS.md, Working rules), and its row and
    /// the tray show none, so the notifier, which reads only this, must not raise one either. Every writer of
    /// attention comes through here, a terminal program's signal (`mark`) and an agent's own prompt (`agent_prompt`), but
    /// a supported harness's own report (`show_status`), beside which a bell says nothing, and a command's end
    /// (`tell_end`), whose place a call takes.
    fn note_attention(&mut self, message: Option<String>) -> bool {
        if self.runs_recognised() {
            return false;
        }
        let since_ms = now_ms();
        self.called_ms = Some(since_ms);
        let end_over = self.end_over();
        match &mut self.info.attention {
            Some(attention) => {
                if attention.message.is_none() && message.is_some() {
                    attention.message = message;
                    true
                } else {
                    end_over
                }
            }
            None => {
                self.info.attention = Some(Attention {
                    message,
                    since_ms,
                    limited: false,
                    asked_for: None,
                    ended: false,
                });
                true
            }
        }
    }

    /// `Registry::agent_prompt`, on this row. True when the row changed.
    fn take_prompt(&mut self, pending: bool) -> bool {
        if self.info.state != SessionState::Running {
            return false;
        }
        if !pending {
            return self.agent_prompt && self.drop_attention();
        }
        if self.agent_prompt {
            return false;
        }
        // One prompt, told twice: the row says it as the harness reports it, or that it is over (`registry::joined`). It
        // still keeps StackADE from typing until the status line says no more of it.
        if !self.runs_recognised() && (self.reports_a_wait() || self.prompt_told_late()) {
            self.agent_prompt = true;
            return false;
        }
        let needs_permission = self
            .hooked
            .as_ref()
            .is_some_and(|live| live.state == LiveState::NeedsPermission);
        if needs_permission
            || self.info.attention.is_some()
            || !self.note_attention(Some("Waiting for You in the Terminal".to_string()))
        {
            return false;
        }
        if let Some(attention) = &mut self.info.attention {
            attention.limited = true;
        }
        self.agent_prompt = true;
        true
    }

    /// Folds a harness's report into the row's live status (`Registry::update_live`). A change drops the attention, but
    /// for the harness's own prompt where the report says that it `still_asks`. True when the row changed.
    fn take_live(&mut self, f: impl FnOnce(&mut Entry) -> Option<Fold>, view: &ViewSource, still_asks: bool) -> bool {
        if self.info.state != SessionState::Running || self.runs_recognised() {
            return false;
        }
        let Some(Fold { live, failed_turn }) = f(self) else {
            // Its event may still say that a plan waits no more (`note_plan`).
            return self.show_status();
        };
        let changed = self.hooked.as_ref() != Some(&live);
        if changed {
            self.hooked = Some(live);
            self.info.activity = None;
            if !(still_asks && self.agent_prompt) {
                self.drop_attention();
            }
        }
        // Also with the hooks' status as it was: what is under an open question may have changed.
        self.show_and_count(failed_turn, view) | changed
    }

    /// `Registry::settle_done`, on this row: show and count it after. False where no Done was held, or it says nothing.
    fn settle_held(&mut self) -> bool {
        let Some(done) = self.pending_done.take() else {
            return false;
        };
        if self.info.state != SessionState::Running {
            return false;
        }
        if let Some(mut live) = self.hooked.clone() {
            live.state = done.state;
            live.phrase = done.phrase;
            live.detail = done.detail;
            live.since_ms = done.since_ms;
            live.woken = done.woken;
            if done.recap.is_some() {
                live.recap = done.recap;
            }
            self.note_under(&mut live);
            self.keep_asking(&mut live);
            self.hooked = Some(live);
        } else if self.info.status_note.is_none() {
            self.hooked = Some(done);
            self.info.activity = None;
        } else {
            return false;
        }
        true
    }

    fn clear_stuck_outside_working(&mut self) {
        match self.info.live.as_ref().map(|live| live.state) {
            None | Some(LiveState::Ended) => {
                self.info.stuck = None;
                self.stuck = StuckTracker::default();
            }
            Some(LiveState::Working) => {}
            _ => {
                self.info.stuck = None;
                self.stuck.clear_repeat();
            }
        }
    }
}

struct State {
    open: Vec<Entry>,
    /// The last prompt number handed out (`CommandState::Prompt`, #554). One for every tab and process, never reset: a
    /// new process's first prompt never repeats a number the window saw before a Restart, though the watch channel may
    /// skip the frame between them. Not saved.
    last_prompt: u32,
    /// Newest first.
    closed: VecDeque<Entry>,
    /// The tab the main area drew at the last view report (`UiView::main_tab`), for Mark unread's hold.
    main_tab: Option<String>,
    /// The selected tab, for a command's end (#800): as the window last said it (`UiView::selected_tab`), or by a window
    /// that doesn't say, the last tab the main area drew, which stays it while something covers that area.
    selected_tab: Option<String>,
    /// The shell panel's shell while it is not on the list (`open_panel`): its agent's reports fold here and its turns
    /// count, but it is no row. `adopt` moves it into `open`.
    panel: Option<Entry>,
    /// The harnesses whose live status is switched off (`Registry::live_status_off`).
    status_off: Vec<String>,
}

impl State {
    fn snapshot(&self) -> SessionsSnapshot {
        SessionsSnapshot {
            sessions: self.open.iter().map(|e| e.info.clone()).collect(),
            closed: self.closed.iter().map(|e| e.info.clone()).collect(),
            shell_panel: self.panel.as_ref().map(|e| ShellPanelTurns {
                tab_id: e.info.tab_id.clone(),
                turns: e.info.turns.clone(),
            }),
            conversations: self.conversations(),
        }
    }

    /// Where an agent's report for the tab folds: its open row, else the shell panel's entry while `tab_id` is the
    /// panel's shell. Only the live-status fold and the turns read the panel's entry; every other change is a row's, but
    /// for its conversations (`panel_reported`).
    fn reported_mut(&mut self, tab_id: &str) -> Option<&mut Entry> {
        self.open
            .iter_mut()
            .chain(self.panel.iter_mut())
            .find(|e| e.info.tab_id == tab_id)
    }

    /// `reported_mut`, for a report of `by`'s tab: only while the tab runs the process it came from.
    fn reported_by_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        self.reported_mut(by.tab_id).filter(|e| by.sent(e))
    }

    /// `reported_by_mut`, for a harness's report: only a row that takes one from `by`'s harness
    /// (`Entry::takes_reports_of`). The shell panel's shell is no row, and nothing names its harness (neither the watcher
    /// nor a hook reads it): it takes any report its row would, as before #478.
    fn folding_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        let on_list = self.open.iter().any(|e| e.info.tab_id == by.tab_id);
        let agent = by.agent.filter(|_| on_list);
        self.reported_by_mut(by)
            .filter(|e| e.takes_reports_of(agent, by.session))
    }

    /// The open row of `by`'s tab, while it runs the process the report came from.
    fn open_by_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        self.open
            .iter_mut()
            .find(|e| e.info.tab_id == by.tab_id)
            .filter(|e| by.sent(e))
    }

    /// `open_by_mut`, for a harness's report: only a row that takes one from `by`'s harness (`Entry::takes_reports_of`).
    fn open_folding_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        self.open_by_mut(by)
            .filter(|e| e.takes_reports_of(by.agent, by.session))
    }
}

/// What the person sees now, as the notifier reads it: the app's last view report with the window's hidden state
/// applied (`AppState::effective_view`).
pub type ViewSource = Arc<dyn Fn() -> UiView + Send + Sync>;

pub struct Registry {
    state: Mutex<State>,
    tx: watch::Sender<SessionsSnapshot>,
    /// Read when a turn finishes, to see it at once on a tab on screen. Called under the state lock: it must take no
    /// lock that a holder of a `watch::Ref` or of a view source waits on while it wants the state lock.
    view: RwLock<ViewSource>,
    /// A foreground watcher reads the rows for an `ssh`, so a directory report waits for its reading (`registry::ssh`).
    places_reports: std::sync::atomic::AtomicBool,
    /// Told each time a tab's process has started (`process_started_in`): a lookup that had to wait for a live process
    /// (a WSL tab's current project, #524) looks again.
    started: Arc<tokio::sync::Notify>,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    pub fn new() -> Self {
        let state = State {
            open: Vec::new(),
            last_prompt: 0,
            closed: VecDeque::new(),
            main_tab: None,
            selected_tab: None,
            panel: None,
            status_off: Vec::new(),
        };
        let (tx, _rx) = watch::channel(state.snapshot());
        let nothing_seen: ViewSource = Arc::new(|| UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        });
        Self {
            state: Mutex::new(state),
            tx,
            view: RwLock::new(nothing_seen),
            places_reports: Default::default(),
            started: Default::default(),
        }
    }

    /// Told each time a tab's process has started, whether or not its row changed. One waiter: a start told while
    /// nobody waits is kept for the next wait.
    pub(crate) fn process_starts(&self) -> Arc<tokio::sync::Notify> {
        self.started.clone()
    }

    /// Where a finished turn reads what the person sees. Until it is set, nothing is on screen.
    pub fn set_view_source(&self, view: ViewSource) {
        *self.view.write().unwrap() = view;
    }

    /// The view source, cloned before the state lock is taken so the two locks are never held together.
    fn view_source(&self) -> ViewSource {
        self.view.read().unwrap().clone()
    }

    /// Adds a Running row at the end and returns the generation of the process about to start. Two rows may have the
    /// same name; nothing is added to it. The name is kept as given (`Naming::Kept`).
    pub fn reserve(&self, tab_id: &str, relaunch: Relaunch) -> u64 {
        self.reserve_script(tab_id, relaunch, None, None, Naming::Kept, None)
    }

    /// `reserve`, for a tab that may run a repo script, named as `naming` says: the row carries `script` from the first
    /// snapshot. The `Relaunch` does not, so a Restart or reopen starts the plain shell. `own_hooks`: for a tab launched
    /// as an own agent, the supported harness its program is, as `set_own_hooks` sets it for each process the server
    /// starts.
    pub fn reserve_script(
        &self,
        tab_id: &str,
        relaunch: Relaunch,
        script: Option<ScriptKind>,
        setup: Option<SetupResult>,
        naming: Naming,
        own_hooks: Option<OwnHooks>,
    ) -> u64 {
        let project = crate::projects::project_of(&relaunch.cwd);
        // One critical section: the generation and the row.
        let mut state = self.state.lock().unwrap();
        let generation = next_generation();
        let mut entry = Entry::running(tab_id, relaunch, project, generation, script, setup, None, naming);
        entry.own_hooks = own_hooks;
        state.open.push(entry);
        self.tx.send_replace(state.snapshot());
        generation
    }

    /// Sets what the program the open tab's process `generation` starts with says of a launched own agent: the supported
    /// harness it is (a preset that runs `codex`), whose hooks speak for the own agent while it runs, and its file, or
    /// None. Set for every process the tab starts, from the program it really runs, never from another command
    /// `agents.json` lists: a wrapper listed before `codex` is no preset that runs Codex. Not in the snapshot, so nothing
    /// is broadcast.
    pub fn set_own_hooks(&self, tab_id: &str, generation: u64, own_hooks: Option<OwnHooks>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        {
            entry.own_hooks = own_hooks;
        }
    }

    /// Sets the harness, supported or recognised, the program the open tab's process `generation` starts with is, for a
    /// launched own agent (a preset that runs `grok`), or None. Set for every process the tab starts, from the program it
    /// really runs, as `set_own_hooks` is. Not in the snapshot, so nothing is broadcast.
    pub fn set_own_program(&self, tab_id: &str, generation: u64, harness: Option<String>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        {
            entry.own_program = harness;
        }
    }

    /// Whether the open tab was launched as a harness that still runs in front: it has not returned to its shell. False
    /// for a shell tab, the Sidebar Shell's (it has no open row) and an unknown tab.
    pub fn launched_in_front(&self, tab_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .is_some_and(Entry::launched_running)
    }

    /// The harness the program of the launched own agent the open tab runs in front is (`set_own_program`), or None: for
    /// any other tab, and for this one once its own agent returned to its shell or another agent took its place.
    pub fn own_program_in_front(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        let harness = entry.info.harness.as_deref();
        let own_runs = entry.launched_running() && harness.is_some() && harness == entry.info.agent.as_deref();
        entry.own_program.clone().filter(|_| own_runs)
    }

    /// Adds a Running row at the end for a process that is already running (the shell panel's), whose exit callback
    /// was built with `generation`. The row's id is `tab_id`, the one the process started with. Its current directory
    /// is where the shell last reported, not where it started, because an agent that took the shell over may never let
    /// it report again.
    ///
    /// When the shell was the panel's (`open_panel`), its entry leaves the panel in the same critical section, so a
    /// report can't fall between the two. The row keeps what the panel's entry followed: the current directory, and what
    /// its agent reported there: the turns and the seen ones, the live status, a held Done and a wait for subagents, so a
    /// turn that finishes across the move counts once, the question its harness queued (#797), and the conversations that
    /// run there, with which of them run behind the shell (#647). Without a panel entry, `reported` reads the directory the
    /// shell last reported; it is called under the registry's lock, so a report the shell sends meanwhile reaches the row.
    ///
    /// Nobody named the shell: the row's name follows what runs in it, and `relaunch`'s name, its profile's, is its
    /// shell's.
    ///
    /// `project`: the launch folder's, which the shell panel found when the shell started (`projects::project_of` may
    /// wait for WSL, #503, so it is never found under a lock).
    pub fn adopt(
        &self,
        tab_id: &str,
        relaunch: Relaunch,
        project: String,
        generation: u64,
        reported: impl FnOnce() -> Option<String>,
    ) {
        let mut state = self.state.lock().unwrap();
        let panel = state.panel.take_if(|p| p.info.tab_id == tab_id);
        let current = match &panel {
            Some(panel) => panel.info.current_dir.clone(),
            None => reported(),
        };
        let naming = Naming::Follows {
            shell: relaunch.name.clone(),
            own: None,
        };
        let mut entry = Entry::running(
            tab_id,
            relaunch,
            project,
            generation,
            None,
            None,
            current.as_deref(),
            naming,
        );
        // The process runs already, and is what put the tab where it is.
        entry.dir_generation = Some(generation);
        if let Some(mut panel) = panel {
            entry.conversations_carried(&mut panel);
            entry.dir_generation = panel.dir_generation;
            entry.info.turns = panel.info.turns;
            entry.turn_state = panel.turn_state;
            entry.hooked = panel.hooked;
            entry.joined = panel.joined;
            entry.asked = panel.asked.carried();
            entry.pending_done = panel.pending_done;
            entry.waiting = panel.waiting;
            entry.running = panel.running;
            // The command that runs in it ends in the tab, and one that ended was the panel's.
            entry.command_end = panel.command_end.carried();
            // The row shows it once the watcher names the harness (`follow_harness`).
            entry.unreadable = panel.unreadable;
            entry.reports = panel.reports;
            entry.reports.off = state.status_off.clone();
            entry.show_status();
        }
        state.open.push(entry);
        self.tx.send_replace(state.snapshot());
    }

    /// The shell panel started the shell `tab_id`, whose exit callback was built with `generation`: its agent's reports
    /// fold, its directory reports move its current directory and its turns count from now on, off the list. Replaces
    /// the entry of an earlier panel shell. Broadcasts. `reported` reads the directory the shell has reported already; it
    /// is called under the registry's lock, so a report the shell sends meanwhile reaches the entry. `project`: the
    /// launch folder's, found when the shell started, as `adopt` takes it.
    pub fn open_panel(
        &self,
        tab_id: &str,
        relaunch: Relaunch,
        project: String,
        generation: u64,
        reported: impl FnOnce() -> Option<String>,
    ) {
        let mut state = self.state.lock().unwrap();
        let current = reported();
        let naming = Naming::Follows {
            shell: relaunch.name.clone(),
            own: None,
        };
        let mut entry = Entry::running(
            tab_id,
            relaunch,
            project,
            generation,
            None,
            None,
            current.as_deref(),
            naming,
        );
        // As in `adopt`: nothing else tells the start of the panel's shell (`process_started`).
        entry.dir_generation = Some(generation);
        state.panel = Some(entry);
        self.tx.send_replace(state.snapshot());
    }

    /// What a Resume click found of `what`, a directory or a conversation file of the open tab `tab_id`, as recorded
    /// (`ClickFound`).
    pub(crate) fn click_found(&self, tab_id: &str, what: &str) -> Option<ClickFound> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        entry.click_found.get(what).cloned()
    }

    /// Keeps what a Resume click found of `what` for the open tab `tab_id`; None, that it holds as recorded.
    pub(crate) fn keep_click_found(&self, tab_id: &str, what: &str, found: Option<ClickFound>) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return;
        };
        match found {
            Some(found) => entry.click_found.insert(what.to_string(), found),
            None => entry.click_found.remove(what),
        };
    }

    /// Drops everything a Resume click found for the open tab `tab_id` (the owner's ruling 46 on #410: "Check again").
    pub(crate) fn forget_click_found(&self, tab_id: &str) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) {
            entry.click_found.clear();
        }
    }

    /// The tab's current directory: its row's, or the shell panel's entry's while `tab_id` is the panel's shell.
    pub fn current_dir(&self, tab_id: &str) -> Option<String> {
        let mut state = self.state.lock().unwrap();
        state.reported_mut(tab_id)?.info.current_dir.clone()
    }

    /// The process (generation) that put `current_dir` where it is (`Entry::dir_generation`). A Restart or Resume moves
    /// `generation` on before its process has started, while the tab is still in the old one's directory. None for a tab
    /// restored or made in it, but not for the Sidebar Shell or the tab it becomes, and None for one that isn't open.
    pub(crate) fn dir_generation(&self, tab_id: &str) -> Option<u64> {
        let mut state = self.state.lock().unwrap();
        state.reported_mut(tab_id)?.dir_generation
    }

    /// A directory the tab's process `generation` reported: the tab's current directory from now on (the shell panel's
    /// shell's too), unless an `ssh` runs in front of its shell, whose remote shell it then came from. Where the
    /// foreground watcher reads the row, the report waits for its next reading to say which (`registry::ssh`). A report
    /// from a process the tab no longer runs (one a Restart or Resume replaced) moves nothing. Broadcasts when a row
    /// changed.
    pub fn report_dir(&self, tab_id: &str, generation: u64, dir: &str) {
        let places = self.places_reports.load(std::sync::atomic::Ordering::Relaxed);
        let mut state = self.state.lock().unwrap();
        let on_list = state.open.iter().any(|e| e.info.tab_id == tab_id);
        let Some(entry) = state.reported_mut(tab_id) else {
            return;
        };
        if entry.generation != generation || entry.info.state != SessionState::Running {
            return;
        }
        let hold = places && on_list && entry.read_for_ssh();
        if entry.take_dir_report(dir, hold) && on_list {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// The tab's process `generation` has started: it is in the launch directory, unless it has reported another one
    /// already, and runs what it was launched as. Until now a Restart or Resume kept the old process's directory and
    /// harness, so a start that fails loses nothing. Broadcasts on a change.
    pub fn process_started(&self, tab_id: &str, generation: u64) {
        self.process_started_in(tab_id, generation, None);
    }

    /// `process_started`, for a process started in `dir` (as the row records it) rather than the launch directory: a
    /// Resume starts a harness in its conversation's own folder and a shell in its last current directory (#410). The
    /// launch directory stays.
    pub fn process_started_in(&self, tab_id: &str, generation: u64, dir: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return;
        };
        if entry.generation != generation {
            return;
        }
        // Where the old process's harness worked is not where the new one does.
        entry.harness_session = None;
        entry.displacing_session = None;
        // Nor does what a Resume click found before it started still hold (#410).
        entry.click_found.clear();
        // Even when the process has exited already: its exit can come before this call, and the row (and layout.json)
        // must not keep the old process's harness, which the next Resume would bring back (#410, stackade-reviewer's
        // Minor on `ab98c3ff`).
        let mut changed = entry.follow_harness_now();
        if entry.dir_generation != Some(generation) {
            entry.dir_generation = Some(generation);
            entry.shell_dir = dir.map_or_else(|| entry.spec.cwd.clone(), str::to_string);
        }
        changed |= entry.follow_dir();
        if changed {
            self.tx.send_replace(state.snapshot());
        }
        drop(state);
        // The process is live now: what waited for it looks again, though the row may not have changed (#524).
        self.started.notify_one();
    }

    /// Keeps the background the tab's process `generation` started with (#344), None for one that was told none: what
    /// `background_of` answers and layout.json saves. Call it once the process has started, so a start that fails leaves
    /// the tab's last. A tab closed meanwhile keeps it for its reopen.
    pub(crate) fn set_background(&self, tab_id: &str, generation: u64, background: Option<&str>) {
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let Some(entry) = state
            .open
            .iter_mut()
            .chain(state.closed.iter_mut())
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        else {
            return;
        };
        if entry.background.as_deref() == background {
            return;
        }
        entry.background = background.map(str::to_string);
        // No row shows it: the broadcast is what has layout.json saved.
        self.tx.send_replace(state.snapshot());
    }

    /// The background the last shell of the tab started with, whether the tab is open or among the recently closed.
    pub(crate) fn background_of(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .chain(state.closed.iter())
            .find(|e| e.info.tab_id == tab_id)
            .and_then(|e| e.background.clone())
    }

    /// The shell panel no longer holds the shell `tab_id` (it exited, or the panel let it go): its turns go with it.
    /// Broadcasts on a change.
    pub fn drop_panel(&self, tab_id: &str) {
        let mut state = self.state.lock().unwrap();
        if state.panel.take_if(|p| p.info.tab_id == tab_id).is_some() {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// True while an agent's report for the tab has somewhere to fold: an open row, or the shell panel's shell. Not a
    /// row whose launched harness returned to its shell while nothing runs in front, nor one whose foreground harness
    /// is not `by`'s (`Entry::takes_reports_of`). Each write of the fold checks again under the lock.
    pub fn folds_live<'a>(&self, by: impl Into<Reporter<'a>>) -> bool {
        self.state.lock().unwrap().folding_mut(by.into()).is_some()
    }

    /// Adds the saved tabs as Ended rows, in the given order, with their tab ids and their last current directories.
    /// Nothing is started.
    /// `relaunch_of` says how each tab would be started again. A recognised harness's tab keeps no mode (an older
    /// launcher saved one): StackADE starts one as its plain command.
    ///
    /// Each row shows the harness that ran in it when it was saved, the one it was launched as for a tab saved before
    /// that was kept. Its name follows its harness again once it runs, unless someone chose it; `shell_of` names the
    /// tab's shell, for the name it takes while only its shell runs. A tab saved before that was kept counts as named
    /// unless its name is the one StackADE gave it.
    pub fn seed_ended(
        &self,
        tabs: &[SavedTab],
        relaunch_of: impl Fn(&SavedTab) -> Relaunch,
        shell_of: impl Fn(&SavedTab) -> String,
    ) {
        drop(self.seed_ended_with_own(tabs, relaunch_of, shell_of, |_| None));
    }

    /// `seed_ended`, where `own_of` gives the `name` in `agents.json` of the own agent a tab was launched as, read before
    /// the registry's lock is taken: the name the row takes again once Resume starts that own agent
    /// (`Naming::Follows::own`). Whose hooks speak for it then is the program Resume starts (`set_own_hooks`).
    ///
    /// Restore never waits for WSL (#503): each tab's project is found with the distros WSL last gave
    /// (`projects::project_now`). Gives the tabs, as (tab id, launch directory), whose project needed a list WSL had not
    /// given yet: the caller finds them again once it has (`refind_projects`).
    pub fn seed_ended_with_own(
        &self,
        tabs: &[SavedTab],
        relaunch_of: impl Fn(&SavedTab) -> Relaunch,
        shell_of: impl Fn(&SavedTab) -> String,
        own_of: impl Fn(&str) -> Option<String>,
    ) -> Vec<(String, String)> {
        self.seed_rows(tabs, relaunch_of, shell_of, own_of, crate::projects::project_now)
    }

    /// `seed_ended_with_own`, where `project_now` finds each tab's project, and whether it is to be found again, before
    /// the registry's lock is taken.
    fn seed_rows(
        &self,
        tabs: &[SavedTab],
        relaunch_of: impl Fn(&SavedTab) -> Relaunch,
        shell_of: impl Fn(&SavedTab) -> String,
        own_of: impl Fn(&str) -> Option<String>,
        project_now: impl Fn(&str) -> (String, bool),
    ) -> Vec<(String, String)> {
        let owns: Vec<Option<String>> = tabs.iter().map(|tab| tab.agent.as_deref().and_then(&own_of)).collect();
        let found: Vec<(String, bool)> = tabs.iter().map(|tab| project_now(&tab.cwd)).collect();
        let again = tabs
            .iter()
            .zip(&found)
            .filter(|(_, (_, again))| *again)
            .map(|(tab, _)| (tab.tab_id.clone(), tab.cwd.clone()))
            .collect();
        let mut state = self.state.lock().unwrap();
        for ((tab, own), (project, _)) in tabs.iter().zip(owns).zip(found) {
            let shell = shell_of(tab);
            let given = || {
                let stackades = tab.agent.as_deref().and_then(harness_name).unwrap_or(&shell);
                tab.name != stackades
            };
            let naming = if tab.named.unwrap_or_else(given) {
                Naming::Kept
            } else {
                Naming::Follows { shell, own }
            };
            let harness = match &tab.harness {
                Some(saved) => saved.clone(),
                None => tab.agent.clone(),
            };
            let generation = next_generation();
            let recognised = tab
                .agent
                .as_deref()
                .is_some_and(|agent| crate::agents::recognised::get(agent).is_some());
            let mode = tab.mode.filter(|_| !recognised);
            let mut spec = relaunch_of(tab);
            spec.mode = spec.mode.filter(|_| !recognised);
            let mut entry = Entry {
                info: SessionInfo {
                    tab_id: tab.tab_id.clone(),
                    name: tab.name.clone(),
                    agent: tab.agent.clone(),
                    harness,
                    profile_id: tab.profile_id.clone(),
                    cwd: tab.cwd.clone(),
                    current_dir: None,
                    ssh: None,
                    subfolder: String::new(),
                    project,
                    current_project: None,
                    mode,
                    preset: tab.preset.clone(),
                    state: SessionState::Ended,
                    command: CommandState::Unknown,
                    paused: false,
                    foreground: None,
                    live: None,
                    activity: None,
                    status_note: None,
                    muted: tab.muted,
                    elevated: tab.elevated,
                    attention: None,
                    stuck: None,
                    ports: Vec::new(),
                    script: None,
                    setup: None,
                    references: None,
                    turns: Default::default(),
                    // No process of this core has run in it yet.
                    generation: None,
                },
                hooked: None,
                joined: Default::default(),
                spec,
                generation,
                running: Default::default(),
                waiting: false,
                pending_done: None,
                passed_done: None,
                passed_woken: false,
                session_started: false,
                stuck: StuckTracker::default(),
                last_input: None,
                last_input_ms: None,
                progress_hold: false,
                displaced_by: None,
                harness_exited: false,
                reopened: false,
                agent_prompt: false,
                called_ms: None,
                asked: Default::default(),
                reports: Default::default(),
                listen_pending: Vec::new(),
                foreground_from_hooks: false,
                hook_mark_watched: false,
                hook_mark_over: Started::Unread,
                started: Started::Unread,
                executed_seen: false,
                ended_session: None,
                behind_sessions: VecDeque::new(),
                conversations: Vec::new(),
                resuming: None,
                unreadable: None,
                turn_state: Default::default(),
                dir_generation: None,
                project_epoch: 0,
                naming,
                own_hooks: None,
                own_program: None,
                shell_dir: String::new(),
                harness_session: None,
                displacing_session: None,
                ssh: Default::default(),
                click_found: Default::default(),
                background: tab.terminal_background.clone(),
                command_end: Default::default(),
            };
            // The tab comes back where it was, not where it started.
            entry.follow_shell(tab.current_dir.as_deref().unwrap_or(&tab.cwd));
            state.open.push(entry);
        }
        self.tx.send_replace(state.snapshot());
        again
    }

    /// Finds again, with `project_of` (`projects::project_of`, which waits for WSL's list), the project of each restored
    /// tab `seed_ended_with_own` gave, and sets it (`found_project`). Each lookup runs before the registry's lock is
    /// taken. For a thread of its own.
    pub fn refind_projects(&self, tabs: Vec<(String, String)>, project_of: impl Fn(&str) -> String) {
        for (tab_id, cwd) in tabs {
            let project = project_of(&cwd);
            self.found_project(&tab_id, &cwd, project);
        }
    }

    /// The open tab `tab_id`, while it is still the one launched in `cwd`, belongs to `project`: its project, and the
    /// subfolder read against it, change, and the change is broadcast.
    pub fn found_project(&self, tab_id: &str, cwd: &str, project: String) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.info.cwd == cwd)
        else {
            return;
        };
        if entry.info.project == project {
            return;
        }
        entry.info.subfolder = entry
            .info
            .current_dir
            .as_deref()
            .map_or_else(String::new, |dir| crate::projects::reported_subfolder(dir, &project));
        entry.info.project = project;
        self.tx.send_replace(state.snapshot());
    }

    /// Whether nobody holds the registry's lock now, for the tests of work that must never run under it.
    #[cfg(test)]
    pub(crate) fn lock_is_free(&self) -> bool {
        self.state.try_lock().is_ok()
    }

    /// The open tab `tab_id`, while it is still in `dir` with no `ssh` in front, is in `project` (None: none StackADE
    /// opens there): its `current_project` (#524), found before the registry's lock is taken. `epoch` is what
    /// `begin_current_project_lookup` gave the lookup: a move, an `ssh` or a later lookup since then wins, even a move
    /// that came back to `dir`, and the latest lookup sets it. True when the lookup still held (the project is set, or
    /// was already); false when it was refused. Broadcasts on a change.
    pub fn found_current_project(&self, tab_id: &str, dir: &str, epoch: u64, project: Option<String>) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| {
            e.info.tab_id == tab_id
                && e.info.current_dir.as_deref() == Some(dir)
                && e.info.ssh.is_none()
                && e.project_epoch == epoch
        }) else {
            return false;
        };
        if entry.info.current_project != project {
            entry.info.current_project = project;
            self.tx.send_replace(state.snapshot());
        }
        true
    }

    /// A lookup of the open tab `tab_id`'s current project begins: what it hands back to `found_current_project`, which
    /// from now on refuses every lookup that began before it, so only the latest one sets the project (an earlier one
    /// can end later, as when the tab's program ended while it ran). None for a tab that is not open.
    pub fn begin_current_project_lookup(&self, tab_id: &str) -> Option<u64> {
        let mut state = self.state.lock().unwrap();
        let entry = state.open.iter_mut().find(|e| e.info.tab_id == tab_id)?;
        entry.project_epoch += 1;
        Some(entry.project_epoch)
    }

    /// The open rows in tab order, whatever their state: what layout.json keeps.
    pub fn saved_tabs(&self) -> Vec<SavedTab> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .map(|e| SavedTab {
                tab_id: e.info.tab_id.clone(),
                name: e.info.name.clone(),
                agent: e.info.agent.clone(),
                profile_id: e.info.profile_id.clone(),
                cwd: e.info.cwd.clone(),
                current_dir: e.info.current_dir.clone(),
                mode: e.info.mode,
                muted: e.info.muted,
                elevated: e.info.elevated,
                preset: e.spec.preset.clone(),
                harness: Some(e.info.harness.clone()),
                named: Some(e.naming == Naming::Kept),
                terminal_background: e.background.clone(),
            })
            .collect()
    }

    /// Starts a Resume: an Ended or Exited tab becomes Running, in the same row (same id,
    /// name and place). The check and the change happen under one lock, so of two calls at once
    /// only one succeeds. Returns how to start it, the state it had (for `set_state` if the start
    /// fails) and the generation of the process to start.
    pub fn begin_resume(&self, tab_id: &str) -> Result<(Relaunch, SessionState, u64), ResumeRefusal> {
        self.begin_resume_starting(tab_id, true, None)
    }

    /// `begin_resume`, where `launched` says whether the new process runs what the tab was launched as. A launched
    /// harness's tab whose harness had returned to its shell when it stopped starts its shell (#410): it is a shell row
    /// from the start, as it was when it stopped. `conversation` is the one it starts, by its harness and id: it runs in
    /// the tab from here on (#647).
    pub fn begin_resume_starting(
        &self,
        tab_id: &str,
        launched: bool,
        conversation: Option<(&str, &str)>,
    ) -> Result<(Relaunch, SessionState, u64), ResumeRefusal> {
        let mut state = self.state.lock().unwrap();
        let generation = next_generation();
        let entry = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id)
            .ok_or(ResumeRefusal::NotFound)?;
        if entry.info.state == SessionState::Running {
            return Err(ResumeRefusal::AlreadyRunning);
        }
        let previous = std::mem::replace(&mut entry.info.state, SessionState::Running);
        // The new process is the plain shell, never the script.
        entry.info.script = None;
        entry.info.setup = None;
        entry.info.references = None;
        entry.info.command = CommandState::Unknown;
        entry.info.paused = false;
        entry.info.foreground = None;
        entry.foreground_from_hooks = false;
        entry.started = Started::Unread;
        entry.drop_ssh();
        entry.executed_seen = false;
        entry.ended_session = None;
        entry.behind_sessions.clear();
        entry.conversations_left();
        entry.resuming = None;
        entry.clear_live();
        // The new shell starts in the launch directory, but the old current directory stays until it has started
        // (`process_started`): a start that fails leaves the tab, and layout.json, where it was. So does the harness
        // that ran in it, which Resume reads.
        entry.generation = generation;
        entry.info.generation = Some(generation);
        entry.session_started = false;
        // The new process starts its harness again, unless it starts the shell alone.
        entry.harness_exited = !launched;
        // A new process has no turns, and no Mark unread hold.
        entry.info.turns = Default::default();
        entry.turn_state = Default::default();
        let relaunch = entry.spec.clone();
        state.conversation_started(tab_id, conversation);
        self.tx.send_replace(state.snapshot());
        Ok((relaunch, previous, generation))
    }

    /// Starts a Restart: the tab, in any state, becomes Running in the same row with the new mode
    /// (kept for Resume and layout.json too; none for a recognised harness). The generation moves on, so the old
    /// process's exit no longer counts. Returns how to start it and the new generation. The caller has already
    /// checked that the restart can happen, and kills the old process after this.
    pub fn begin_restart(
        &self,
        tab_id: &str,
        mode: impl Into<Option<SessionMode>>,
    ) -> Result<(Relaunch, u64), ResumeRefusal> {
        self.begin_restart_starting(tab_id, mode.into(), None)
            .map(|(relaunch, _, generation)| (relaunch, generation))
    }

    /// `begin_restart`, where `conversation` is the one it starts, as `begin_resume_starting` takes it. Returns the mode
    /// the tab had too, for `restart_refused`.
    pub fn begin_restart_starting(
        &self,
        tab_id: &str,
        mode: Option<SessionMode>,
        conversation: Option<(&str, &str)>,
    ) -> Result<(Relaunch, Option<SessionMode>, u64), ResumeRefusal> {
        let mut state = self.state.lock().unwrap();
        let generation = next_generation();
        let entry = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id)
            .ok_or(ResumeRefusal::NotFound)?;
        let previous = std::mem::replace(&mut entry.info.mode, mode);
        entry.spec.mode = mode;
        entry.info.state = SessionState::Running;
        entry.info.script = None;
        entry.info.setup = None;
        entry.info.references = None;
        entry.info.command = CommandState::Unknown;
        entry.info.paused = false;
        entry.info.foreground = None;
        entry.foreground_from_hooks = false;
        entry.started = Started::Unread;
        entry.drop_ssh();
        entry.executed_seen = false;
        entry.ended_session = None;
        entry.behind_sessions.clear();
        entry.conversations_left();
        entry.resuming = None;
        entry.clear_live();
        // As in `begin_resume`: the current directory and the harness stay until the new process has started.
        entry.generation = generation;
        entry.info.generation = Some(generation);
        entry.session_started = false;
        // The new process starts its harness again.
        entry.harness_exited = false;
        // A new process has no turns, and no Mark unread hold.
        entry.info.turns = Default::default();
        entry.turn_state = Default::default();
        let relaunch = entry.spec.clone();
        state.conversation_started(tab_id, conversation);
        self.tx.send_replace(state.snapshot());
        Ok((relaunch, previous, generation))
    }

    /// The core closes and refused the Restart that made `generation`: the tab gets back the mode it had, in its row and in
    /// what layout.json keeps (#764). Ignored once a newer start has the tab, as in `mark_exited`.
    pub fn restart_refused(&self, tab_id: &str, generation: u64, previous: Option<SessionMode>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        {
            entry.info.mode = previous;
            entry.spec.mode = previous;
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Puts a tab's state back, when a Resume could not start its process.
    pub fn set_state(&self, tab_id: &str, new_state: SessionState) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) {
            entry.info.state = new_state;
            if entry.info.state != SessionState::Running {
                entry.info.stuck = None;
                entry.stuck = StuckTracker::default();
            }
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Sets a tab's mode, in its row and in what Resume, Reopen and layout.json keep.
    pub fn set_mode(&self, tab_id: &str, mode: Option<SessionMode>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) {
            entry.info.mode = mode;
            entry.spec.mode = mode;
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A spawn failed: drop the row. Not added to closed.
    pub fn release(&self, tab_id: &str) {
        let mut state = self.state.lock().unwrap();
        let before = state.open.len();
        state.open.retain(|e| e.info.tab_id != tab_id);
        if state.open.len() != before {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A process exited. Ignored when `generation` is not the entry's current one: that process
    /// was replaced by a Restart or Resume, and the row belongs to the new one. The shell panel's shell takes its turns
    /// with it.
    pub fn mark_exited(&self, tab_id: &str, generation: u64, code: i32) {
        let mut state = self.state.lock().unwrap();
        if state
            .panel
            .take_if(|p| p.info.tab_id == tab_id && p.generation == generation)
            .is_some()
        {
            self.tx.send_replace(state.snapshot());
            return;
        }
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        {
            entry.info.state = SessionState::Exited { code };
            entry.info.paused = false;
            entry.info.foreground = None;
            entry.foreground_from_hooks = false;
            entry.drop_ssh();
            entry.clear_live();
            self.tx.send_replace(state.snapshot());
        }
    }

    /// The open row for the tab, as the list shows it.
    pub fn row(&self, tab_id: &str) -> Option<SessionInfo> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .map(|e| e.info.clone())
    }

    /// Whether a `SessionStart` hook event has landed for the tab's current process.
    pub fn session_started(&self, tab_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .is_some_and(|e| e.session_started)
    }

    /// The generation of the tab's current process, if the tab is open.
    pub fn generation(&self, tab_id: &str) -> Option<u64> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .map(|e| e.generation)
    }

    /// Whether a report sent by the tab's process `generation` comes from the process the tab runs now: the open row's,
    /// or the shell panel's shell while the tab is the panel's (#423). True for a tab with neither, which takes no report.
    pub fn is_current(&self, tab_id: &str, generation: u64) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .chain(state.panel.iter())
            .find(|e| e.info.tab_id == tab_id)
            .is_none_or(|e| e.generation == generation)
    }

    /// The process was frozen or thawed. Ignored when `generation` is not the entry's current one:
    /// the row belongs to a newer process. A row that is not Running is never paused. Freezing
    /// drops the output activity, so a frozen row does not keep saying Working. Broadcasts only on
    /// a change.
    pub fn set_paused(&self, tab_id: &str, generation: u64, paused: bool) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
            && entry.info.paused != paused
            && (!paused || entry.info.state == SessionState::Running)
        {
            entry.info.paused = paused;
            if paused {
                entry.info.activity = None;
                entry.progress_hold = false;
            }
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Sets what a shell session is running, and with it the row's harness. Applied only to a Running shell row (not
    /// launched as an agent, or launched as one that has returned to its shell) that is not paused (a frozen session
    /// keeps what it showed) and whose `generation` is current: a result computed before a restart belongs to the old
    /// process.
    /// A program is refused while the row's shell is at its prompt: nothing runs in its foreground,
    /// and a reading that lost a race with the D mark, or a GUI child left behind, must not stick. The prompt says so only
    /// once this process has sent an Executed mark, as `hook_in_front` reads it: a shell that never does (one whose
    /// DEBUG trap is the person's) stays at its prompt while a harness runs, and only the watcher's reading names a
    /// harness there (#478, the owner's rule 2 of 2026-12-10).
    ///
    /// A foreground a hook named where the watcher can't see (`mark_hook_agent`, a WSL tab) is left alone, but for a
    /// reading that sees that same agent: then the watcher sees this tab's processes, so it takes the foreground over,
    /// and its next reading without the agent clears it. One a hook named where the watcher sees
    /// (`report_watched_harness`) stands in while the watcher reads the program it was given over (`hook_mark_over`:
    /// `wsl.exe`, or a `bun` its first reading found), which takes neither it nor
    /// what the harness reported. A reading of that agent takes it over; any other replaces it, so a harness that quit
    /// with no end report (a crash, then `python` in cmd) leaves no name behind. Hook and watcher may name the agent in either order and come to the same row. Broadcasts only on a
    /// change.
    pub fn set_foreground(&self, tab_id: &str, generation: u64, foreground: Option<Foreground>) {
        // A foreground given whole is the shell's own child: the program it shows is the one the shell started.
        let started = match &foreground {
            Some(f) => Started::Program(f.program.clone()),
            None => Started::Nothing,
        };
        self.set_read_foreground(tab_id, generation, foreground, started);
    }

    /// `set_foreground` for the foreground watcher's reading, with what the shell itself `started` (the chain's outermost
    /// program, `Started`). A hook's name given over a program stays while the shell's started program stays the same,
    /// whatever runs below it; a reading that couldn't read the chain (`Started::Unread`) takes nothing from it.
    pub fn set_read_foreground(&self, tab_id: &str, generation: u64, foreground: Option<Foreground>, started: Started) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        else {
            return;
        };
        if entry.info.state != SessionState::Running
            || entry.launched_running()
            || entry.info.paused
            || (foreground.is_some()
                && entry.executed_seen
                && matches!(entry.info.command, CommandState::Prompt { .. }))
        {
            return;
        }
        // A reading that couldn't read the chain says nothing of what the shell started: the last one that could stands.
        if started != Started::Unread {
            entry.started = started.clone();
        }
        // A session resumed before this command's first reading (`Entry::resumes`) runs in front once a reading names its
        // harness there; one that reads the chain and names no agent, or another, says it doesn't.
        if let Some((agent, id)) = entry.resuming.take() {
            let named = foreground.as_ref().and_then(|f| f.agent.as_deref());
            if named == Some(agent.as_str()) {
                entry.forget_behind(&id);
            } else if named.is_none() && started == Started::Unread {
                entry.resuming = Some((agent, id));
            }
        }
        // A name a hook gave says nothing of what the watcher sees go.
        let read_before = !entry.foreground_from_hooks;
        if entry.foreground_from_hooks {
            let named = |f: &Option<Foreground>| f.as_ref().and_then(|f| f.agent.clone());
            let same = named(&foreground).is_some() && named(&foreground) == named(&entry.info.foreground);
            // What the shell started is still what the hook's name was given over, and names no agent: the watcher
            // can't see the harness that runs in it (`hook_mark_over`), so the name and what it reported stay.
            let over = named(&foreground).is_none() && started.still_over(&entry.hook_mark_over);
            // A name given before any reading is given over what the first reading that keeps it finds: later readings
            // keep it only over that same program (`still_over`).
            if entry.hook_mark_watched && over && entry.hook_mark_over == Started::Unread {
                entry.hook_mark_over = started.clone();
            }
            if !same && (!entry.hook_mark_watched || over) {
                return;
            }
            entry.foreground_from_hooks = false;
        }
        // The chain was read, and the harness it was read in before isn't in it.
        if started != Started::Unread {
            let agent = |f: &Option<Foreground>| f.as_ref().and_then(|f| f.agent.clone());
            let before = agent(&entry.info.foreground);
            if before.is_some() {
                // Also a name a hook gave: only a reading of another program in its place gets here.
                entry.unreadable_unless(agent(&foreground).as_deref());
            }
            let before = before.filter(|_| read_before);
            if let Some(gone) = before.filter(|a| agent(&foreground).as_ref() != Some(a)) {
                entry.harness_left_front(&gone);
            }
            if started == Started::Nothing {
                entry.nothing_read_in_front();
            }
        }
        if entry.info.foreground != foreground {
            entry.info.foreground = foreground;
            // The harness, and with it the activity and the attention a recognised harness takes.
            entry.follow_harness();
            self.tx.send_replace(state.snapshot());
        } else {
            self.tell_conversations(&state);
        }
    }

    /// A hook of `agent` came from this tab, whose processes the watcher can't read (a WSL tab): the row's foreground
    /// names that agent, so everything that follows the foreground follows the agent. Applied only to a Running,
    /// unpaused shell row (`set_foreground`'s), whose shell is not at its prompt (a hook that arrives after the
    /// agent exited must not mark the row again) and whose foreground names no other agent. The watcher then leaves
    /// the foreground alone until the prompt mark, a restart, an exit or `clear_hook_agent` takes it. Broadcasts only
    /// on a change; returns whether the row changed.
    ///
    /// The prompt refusal holds only once this process has sent an Executed mark: a shell that never does stays at
    /// Prompt while the agent runs. Bash marks a command's start from PS0 (or a DEBUG trap on older bash), also in a
    /// shell with a DEBUG trap of its own. A hook of the session `session_id` names, when that
    /// session's SessionEnd was already seen (`clear_hook_agent`), is refused too: it is the agent's last word.
    pub fn mark_hook_agent(&self, tab_id: &str, agent: &str, session_id: Option<&str>) -> bool {
        self.report_harness(
            tab_id,
            HarnessReport::Running {
                agent,
                session_id,
                dir: None,
            },
        )
    }

    /// A main session of `agent` started in this tab (its session-start hook event), before any report of it folds:
    /// whatever session ended here before may run again (`claude --resume` keeps its id), so `mark_hook_agent` no longer
    /// refuses it, and a tab whose launched harness has returned to its shell takes this new harness's reports before
    /// the watcher names it (`Entry::session_starts`). Names no harness: the watcher, or `mark_hook_agent` where it
    /// can't see, does that. Changes nothing the row shows, so nothing is broadcast.
    pub fn session_started_in(&self, tab_id: &str, agent: &str, session_id: Option<&str>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) {
            entry.session_starts(agent, session_id, false);
        }
    }

    /// The agent's session ended: takes away the foreground a hook of `agent` set, with the status it reported. Does
    /// nothing for a foreground the watcher set or one a hook of another agent named. `session_id` is the ended
    /// session's: `mark_hook_agent` refuses it from then on, whether or not a mark was cleared. Broadcasts only on a
    /// change; returns whether a hook's mark was taken. The directory `agent` reported goes too (`report_harness`).
    pub fn clear_hook_agent(&self, tab_id: &str, agent: &str, session_id: Option<&str>) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return false;
        };
        let (cleared, changed) = entry.harness_ended(agent, session_id);
        if changed {
            self.tx.send_replace(state.snapshot());
        } else {
            self.tell_conversations(&state);
        }
        cleared
    }

    /// The one entry point for what a harness's own reports (its hooks) say about the tab they came from: that it
    /// started, runs or ended there, and where it works. On a shell row a running harness names the row's harness
    /// (`mark_hook_agent`); on a row whose launched harness runs, only that harness's reports count. While the reporting
    /// harness is the row's, the directory it reports is the tab's current directory, over the shell's; once it ends or
    /// leaves the front, the shell's applies again. Broadcasts only on a change; returns whether the row changed.
    ///
    /// A report is untrusted (ADR 0008): a directory that is empty or not clean text (`osc133::is_clean`, a shell's
    /// report's rule) is no directory, though the rest of the report stands. A report of a process the tab no longer runs
    /// changes nothing (`Reporter`).
    pub fn report_harness<'a>(&self, by: impl Into<Reporter<'a>>, report: HarnessReport<'_>) -> bool {
        self.report(by.into(), report, false)
    }

    /// `report_harness` for a tab whose processes the foreground watcher reads (any tab but a WSL one). The watcher, which
    /// sees what runs, names the tab's harness wherever it can; a report names it where the watcher can't, until the
    /// watcher reads that harness or another program in front (`set_foreground`). So before the watcher's first read the
    /// harness and the directory it reports show at once, and a name with no harness behind it goes with the next
    /// program, in a cmd shell or a launched tab's shell that sends no prompt mark too.
    pub fn report_watched_harness<'a>(&self, by: impl Into<Reporter<'a>>, report: HarnessReport<'_>) -> bool {
        self.report(by.into(), report, true)
    }

    /// `report_harness`, where `watched` says whether the watcher reads the tab's processes.
    fn report(&self, by: Reporter<'_>, report: HarnessReport<'_>, watched: bool) -> bool {
        fn clean(dir: Option<&str>) -> Option<&str> {
            dir.filter(|d| !d.is_empty() && crate::pty::osc133::is_clean(d))
        }
        let report = match report {
            HarnessReport::Started {
                agent,
                session_id,
                dir,
                start,
            } => HarnessReport::Started {
                agent,
                session_id,
                dir: clean(dir),
                start,
            },
            HarnessReport::Running { agent, session_id, dir } => HarnessReport::Running {
                agent,
                session_id,
                dir: clean(dir),
            },
            HarnessReport::Turn {
                agent,
                session_id,
                dir,
                starts,
            } => HarnessReport::Turn {
                agent,
                session_id,
                dir: clean(dir),
                starts,
            },
            HarnessReport::UnannouncedTurn { agent, session_id, dir } => HarnessReport::UnannouncedTurn {
                agent,
                session_id,
                dir: clean(dir),
            },
            ended @ HarnessReport::Ended { .. } => ended,
        };
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open_by_mut(by) else {
            // The shell panel's shell is no row, but its conversations go with it when it becomes one (`adopt`).
            state.panel_reported(by, report, watched);
            self.tell_conversations(&state);
            return false;
        };
        let mut changed = match report {
            HarnessReport::Started {
                agent,
                session_id,
                dir,
                start,
            } => {
                let unmarked = entry.starts_afresh(agent, session_id, start, watched) && entry.unreadable_left();
                if start == Start::Resumed {
                    entry.resumes(agent, session_id, watched);
                }
                entry.session_starts(agent, session_id, watched);
                // After `session_starts`, which forgets the last ended session: the one this start ends is refused from
                // here on.
                let ended = entry.conversation_starts(agent, session_id, start, watched);
                let ran = entry.harness_runs(agent, session_id, dir, watched) | ended | unmarked;
                // Where hooks alone name the harness, one that was killed keeps the name until this start: what was printed
                // since was not this one. Guard: not at a compaction, which comes by itself while a subagent's prompt is open.
                // The wait would be told again with its hook's later time, and its reported end would find no record.
                let another = start != Start::Compacted
                    && entry.foreground_from_hooks
                    && entry.reporting_harness() == Some(agent)
                    && !entry.runs_below(agent, session_id);
                ran | (another && entry.reported_before_a_hook())
            }
            HarnessReport::Running { agent, session_id, dir } => entry.harness_runs(agent, session_id, dir, watched),
            HarnessReport::Ended { agent, session_id } => entry.harness_ended(agent, session_id).1,
            HarnessReport::Turn {
                agent,
                session_id,
                dir,
                starts,
            } => {
                let changed = entry.harness_runs(agent, session_id, dir, watched);
                entry.turn(agent, session_id, starts);
                changed
            }
            HarnessReport::UnannouncedTurn { agent, session_id, dir } => {
                entry.unannounced_turn(agent, session_id, dir, watched)
            }
        };
        // After the fold: the end of the conversation a start takes the place of (`conversation_starts`) comes first.
        if let Some((agent, session_id, starts)) = report.ran() {
            entry.conversation_reported(agent, session_id, starts);
            // Also one that runs below the followed session, whose events fold into nothing.
            changed |= starts && entry.another_session(agent, session_id);
            if let Some(id) = session_id.filter(|_| starts) {
                state.conversation_moved_to(by.tab_id, agent, id);
            }
        }
        if changed {
            self.tx.send_replace(state.snapshot());
        } else {
            self.tell_conversations(&state);
        }
        changed
    }

    /// The rows the foreground watcher may look at: Running, not paused, and a shell row: not launched as an agent, or
    /// launched as one that has returned to its shell. Each is the tab id, its generation and whether it already shows a
    /// foreground program.
    pub fn foreground_candidates(&self) -> Vec<(String, u64, bool)> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .filter(|e| e.info.state == SessionState::Running && !e.info.paused && !e.launched_running())
            .map(|e| (e.info.tab_id.clone(), e.generation, e.info.foreground.is_some()))
            .collect()
    }

    /// The rows the port watcher may look at: Running and not paused. Each is the tab id and its generation.
    pub fn ports_candidates(&self) -> Vec<(String, u64)> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .filter(|e| e.info.state == SessionState::Running && !e.info.paused)
            .map(|e| (e.info.tab_id.clone(), e.generation))
            .collect()
    }

    /// Whether a harness runs in the row (`SessionInfo::harness`), launched as one or in front of its shell: its outermost
    /// process is the agent itself, so its own listeners get no chip. A launched harness that returned to its shell runs
    /// no more.
    pub fn runs_agent(&self, tab_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .is_some_and(|e| e.info.harness.is_some())
    }

    /// What the port watcher found: `ports` are the ports a process of the tab listens on (ascending). Applied to a
    /// Running, unpaused row of this `generation` only. The chip list is ordered by first sight, at most 8.
    ///
    /// - A listening port becomes a chip on its second poll in a row, and goes on the first poll that misses it.
    /// - A listening port that is already a chip adds nothing.
    ///
    /// Broadcasts only when the list changes.
    pub fn set_listening(&self, tab_id: &str, generation: u64, ports: &[u16]) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        else {
            return;
        };
        if entry.info.state != SessionState::Running || entry.info.paused {
            return;
        }
        let before = entry.info.ports.clone();
        let mut kept: Vec<PortChip> = before.iter().filter(|c| ports.contains(&c.port)).cloned().collect();
        let pending = std::mem::take(&mut entry.listen_pending);
        for &port in ports {
            if kept.iter().any(|c| c.port == port) || entry.listen_pending.contains(&port) {
                continue;
            }
            if pending.contains(&port) && kept.len() < MAX_PORTS {
                kept.push(PortChip {
                    port,
                    url: format!("http://localhost:{port}/"),
                });
            } else {
                // First sight, or no room yet: asked again next poll.
                entry.listen_pending.push(port);
            }
        }
        if kept != before {
            entry.info.ports = kept;
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Sets what an agent row is doing as far as its output shows, for a row without live status.
    /// Applied only to a Running, unpaused row with no `live` that was launched as an agent or shows
    /// an agent typed into its shell, whose `generation` is current. While the program holds
    /// progress (OSC 9;4), any activity the watcher sets reads Working. Broadcasts only on a change.
    pub fn set_activity(&self, tab_id: &str, generation: u64, activity: Option<Activity>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
            && entry.takes_activity()
        {
            let activity = if entry.progress_hold && activity.is_some() {
                Some(Activity::Working)
            } else {
                activity
            };
            if entry.info.activity != activity {
                entry.info.activity = activity;
                self.tx.send_replace(state.snapshot());
            }
        }
    }

    /// The rows the activity watcher may look at: Running, not paused, without live status, and
    /// launched as an agent or running an agent typed into the shell. Each is the tab id and its
    /// generation.
    pub fn activity_candidates(&self) -> Vec<(String, u64)> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .filter(|e| e.takes_activity())
            .map(|e| (e.info.tab_id.clone(), e.generation))
            .collect()
    }

    /// `note_typed`, for text that is no key of the person's (`/input`).
    pub fn note_input(&self, tab_id: &str) {
        self.note_typed(tab_id, Typed::Text);
    }

    /// The person typed `typed` into the session: a bell in the next second is its echo, they have seen whatever asked for
    /// their attention, and an answer key ends a permission request (`Entry::answered_by`). Broadcasts only on a change.
    pub fn note_typed(&self, tab_id: &str, typed: Typed) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            // The shell panel's shell is no row, so its keys answer nothing, but it takes a plan to the row it may become, and
            // who its next Done is of.
            if let Some(panel) = state.panel.as_mut().filter(|e| e.info.tab_id == tab_id) {
                match typed {
                    Typed::Esc => {
                        panel.plan_dismissed();
                    }
                    Typed::Answer => panel.enter_typed(),
                    _ => {}
                }
            }
            return;
        };
        if entry.typed(typed) {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Whether the agent shows its own prompt that only the person can answer in the terminal (Antigravity's status
    /// line reports it). `true` raises a limited "Waiting for You in the Terminal" on an open Running row. It does
    /// not cover a hook-raised Needs permission, and it never replaces attention that is already there. `false` takes
    /// only the attention this raised. A hook event that changes the status takes it too, and so does a key
    /// typed into the tab that may have answered the prompt (any but a `Typed::Step`).
    /// Broadcasts only on a change. A report of a process the tab no longer runs changes nothing (`Reporter`).
    pub fn agent_prompt<'a>(&self, by: impl Into<Reporter<'a>>, pending: bool) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open_status_mut(by.into())
            && entry.take_prompt(pending)
        {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Applies a view report, already counted unfocused and empty for a hidden window (`AppState::effective_view`), in
    /// one critical section: its main-area tab moves each Mark unread hold on, then each tab it shows
    /// (`turns::on_screen`) has its finished turns seen, unless still held, and its attention cleared. What a tab says of
    /// its command's end is over once it is the selected one, seen or not (`registry::command_end`). The shell panel's
    /// shell is seen as a row is, when the report lists it. Broadcasts once, only on a change.
    pub fn apply_view(&self, view: &UiView) {
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        state.main_tab = view.main_tab.clone();
        let selected = view.selected_tab.as_ref().or(view.main_tab.as_ref());
        if selected.is_some() {
            state.selected_tab = selected.cloned();
        }
        let mut changed = false;
        for entry in state.open.iter_mut().chain(state.panel.iter_mut()) {
            let on_main = view.main_tab.as_deref() == Some(entry.info.tab_id.as_str());
            entry.turn_state.follow_main(on_main);
            if selected == Some(&entry.info.tab_id) {
                changed |= entry.end_over();
            }
            if !turns::on_screen(view, &entry.info.tab_id) {
                continue;
            }
            changed |= entry.turn_state.see(&mut entry.info.turns);
            if !entry.agent_prompt {
                changed |= entry.call_seen();
            }
        }
        if changed {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Mark unread: the tab's last finished turn is unread again, and stays so until the main area has shown something
    /// else and then this tab again. Refused for an unknown tab and for one with no finished turn. Broadcasts on a
    /// change.
    pub fn mark_unread(&self, tab_id: &str) -> Result<(), MarkRefusal> {
        let mut state = self.state.lock().unwrap();
        let on_main = state.main_tab.as_deref() == Some(tab_id);
        let entry = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id)
            .ok_or(MarkRefusal::NotFound)?;
        let before = entry.info.turns.clone();
        if !entry.turn_state.mark_unread(&mut entry.info.turns, on_main) {
            return Err(MarkRefusal::NoTurn);
        }
        if entry.info.turns != before {
            self.tx.send_replace(state.snapshot());
        }
        Ok(())
    }

    /// Mark read: every finished turn of the tab is seen, and a Mark unread hold is over. False for an unknown tab.
    /// Broadcasts on a change.
    pub fn mark_read(&self, tab_id: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return false;
        };
        if entry.turn_state.mark_read(&mut entry.info.turns) {
            self.tx.send_replace(state.snapshot());
        }
        true
    }

    /// Mark all read: `mark_read` for every open tab, muted ones included, and for the shell panel's shell, on the list
    /// or not. Broadcasts once, on a change.
    pub fn mark_all_read(&self) {
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let mut changed = false;
        for entry in state.open.iter_mut().chain(state.panel.iter_mut()) {
            changed |= entry.turn_state.mark_read(&mut entry.info.turns);
        }
        if changed {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// The person is looking at these sessions: with the window focused, their attention is seen.
    /// Broadcasts only on a change.
    pub fn clear_attention_seen(&self, view: &UiView) {
        if !view.window_focused {
            return;
        }
        let mut state = self.state.lock().unwrap();
        let mut changed = false;
        for entry in state
            .open
            .iter_mut()
            .filter(|e| view.visible_tabs.contains(&e.info.tab_id) && !e.agent_prompt)
        {
            changed |= entry.call_seen();
        }
        if changed {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Folds a shell-integration mark into the tab's command state, and a terminal program's notification
    /// or bell into its attention, unless `view` already shows the tab in a focused window: attention the person
    /// can see is seen. Marks for an exited or unknown tab are ignored, and so is a prompt or command mark (C, D, A) of
    /// a process the tab no longer runs (`Reporter`). A command that ends in a tab that isn't the selected one is said on
    /// its row (`registry::command_end`). Broadcasts only on a change; each prompt the shell reaches is one (#554). A
    /// directory report is not folded here: it goes to `report_dir` with the generation of the process that sent it.
    pub fn mark<'a>(&self, by: impl Into<Reporter<'a>>, mark: Mark, view: &UiView) {
        let by = by.into();
        let tab_id = by.tab_id;
        let mut guard = self.state.lock().unwrap();
        let state = &mut *guard;
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            state.panel_marked(by, &mark);
            return;
        };
        if entry.info.state != SessionState::Running {
            return;
        }
        if let Mark::Progress(progress) = mark {
            // Progress only drives the output fallback: a row with hook status ignores it. 1 and 3
            // hold Working; 0, 2 and 4 release the hold and the ordinary fallback resumes.
            let hold = match progress {
                1 | 3 => true,
                0 | 2 | 4 => false,
                _ => return,
            };
            if entry.takes_activity() {
                entry.progress_hold = hold;
                if hold && entry.info.activity != Some(Activity::Working) {
                    entry.info.activity = Some(Activity::Working);
                    self.tx.send_replace(state.snapshot());
                }
            }
            return;
        }
        let signal = match &mark {
            Mark::Notify(message) => Some((message.clone(), false)),
            Mark::Bell => Some((None, true)),
            _ => None,
        };
        if let Some((message, bell)) = signal {
            let on_screen = view.window_focused && view.visible_tabs.iter().any(|t| t == tab_id);
            // A harness that reports its own waits rings for them too, and when its turn is done: that raises none.
            if !on_screen
                && !entry.hears_reports()
                && attention_allowed(&entry.info, bell, entry.last_input, Instant::now())
                && entry.note_attention(message)
            {
                self.tx.send_replace(state.snapshot());
            }
            return;
        }
        // Guard: a Restart kills the old process after the row moved on to the new one, so the old shell's last C, D or A
        // can come late, and would read as the new shell's prompt (#554). Compared under the lock, as `report_dir` does.
        if !by.sent(entry) {
            return;
        }
        let ends = entry.command_ends(&mark);
        let (last_exit, number) = match entry.info.command {
            CommandState::Prompt { last_exit, number } => (last_exit, number),
            _ => (None, None),
        };
        // The command is over or the prompt is back: whatever ran is gone.
        let command_ended = matches!(mark, Mark::Finished(_) | Mark::PromptStart);
        if command_ended && !entry.launched_running() {
            if let Some(agent) = entry.info.foreground.as_ref().and_then(|f| f.agent.clone()) {
                entry.harness_left_front(&agent);
            }
            entry.back_at_the_prompt();
            // Also where no hook named the harness yet, in a row that was the shell panel's; shown with the reports' end below.
            entry.asked.asker_gone();
            entry.joined.plan.forget();
            // Its row drops it with the harness's name below.
            entry.unreadable = None;
        }
        let hook_agent_cleared = command_ended && entry.drop_hook_agent();
        let mut cleared = (command_ended && entry.info.foreground.take().is_some()) | hook_agent_cleared;
        if cleared {
            entry.follow_harness();
            entry.drop_activity_without_agent();
        }
        // A harness that reopened the row (`Entry::session_starts`) ran in this command, and leaves with it, its reports
        // too: what it says later finds a row that takes none.
        if command_ended && entry.reopened && entry.info.harness.is_none() {
            let before = entry.info.clone();
            entry.drop_harness_status();
            cleared |= entry.info != before;
        }
        // Whatever reported before the prompt, or before a command that no harness runs in yet, is gone.
        if command_ended || (matches!(mark, Mark::Executed) && entry.info.harness.is_none()) {
            cleared |= entry.drop_reports();
        }
        if matches!(mark, Mark::Executed) {
            entry.executed_seen = true;
            entry.command_starts();
        }
        // A new command, or none: what the shell started before is not read in it, and a resume the watcher had still to
        // confirm (`Entry::resumes`) was not in it.
        if command_ended || matches!(mark, Mark::Executed) {
            entry.started = Started::Unread;
            entry.resuming = None;
        }
        if matches!(mark, Mark::Executed) {
            cleared |= entry.end_over();
        }
        // Whether the tab is the selected one is asked here and not of `view`, which was read before the lock: the tab may
        // have been selected since, and nothing would end what is told now.
        if ends && state.selected_tab.as_deref() != Some(tab_id) {
            entry.tell_end();
            cleared = true;
        }
        // #554: a shell's prompt hook sends D, then A, so D is where the prompt is reached and takes its number, and the A
        // after it is the same prompt. An A with no D is one drawn again (a PS1 that marks itself, PowerShell's Ctrl+L),
        // unless the row wasn't at a prompt yet.
        // cmd prints its prompt before each echoed batch line, so each counts as a prompt; kept, because the last one is
        // the real prompt and marks can't tell them apart (#554's review).
        let mut reached = || {
            state.last_prompt = state.last_prompt.wrapping_add(1);
            Some(state.last_prompt)
        };
        let next = match mark {
            Mark::Executed => CommandState::Running,
            Mark::Finished(code) => CommandState::Prompt {
                last_exit: code.or(last_exit),
                number: reached(),
            },
            Mark::PromptStart => CommandState::Prompt {
                last_exit,
                number: number.or_else(reached),
            },
            Mark::CommandStart
            | Mark::CommandLine(_)
            | Mark::Cwd(_)
            | Mark::Remote(_)
            | Mark::Notify(_)
            | Mark::Progress(_)
            | Mark::Bell
            | Mark::HarnessEnd(_)
            | Mark::Attested
            | Mark::Status(_)
            | Mark::StatusQuery
            | Mark::FullReset => return,
        };
        let changed = entry.info.command != next;
        if changed {
            entry.info.command = next;
        }
        if changed || cleared {
            self.tx.send_replace(state.snapshot());
        } else {
            self.tell_conversations(state);
        }
    }

    /// Folds a report from the agent into the tab's live status: `f` gets the current one and
    /// returns the next, or None to leave it. Applied only to an open Running row, or the shell panel's shell
    /// (`State::reported_mut`). Live status replaces any output activity. A change into Done or Error is a finished
    /// turn. Broadcasts only on a change. A report of a process the tab no longer runs changes nothing (`Reporter`).
    pub fn update_live<'a>(
        &self,
        by: impl Into<Reporter<'a>>,
        f: impl FnOnce(Option<&LiveStatus>) -> Option<LiveStatus>,
    ) {
        self.update_live_turn(by, |prev| f(prev).map(Fold::from));
    }

    /// `update_live`, for a fold that can also say its event ended a turn that failed while the row shows another
    /// state (Copilot CLI's unrecoverable `errorOccurred` leaves the row Idle with the error's words). Such a turn
    /// counts once: a repeat that keeps the status's state and time is the same turn.
    pub fn update_live_turn<'a>(
        &self,
        by: impl Into<Reporter<'a>>,
        f: impl FnOnce(Option<&LiveStatus>) -> Option<Fold>,
    ) {
        self.update_live_with(by, |entry| f(entry.hooked.as_ref()));
    }

    /// `update_live_turn`, where `f` sees the whole row, and may note on it what it folded, in the same step.
    fn update_live_with<'a>(&self, by: impl Into<Reporter<'a>>, f: impl FnOnce(&mut Entry) -> Option<Fold>) {
        let view = self.view_source();
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.status_mut(by.into())
            && entry.take_live(f, &view, false)
        {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// `update_live` and `agent_prompt` for one report that says both, a status line of Antigravity: one step with one
    /// broadcast. A change to the status drops the row's attention, so between two steps the prompt would be gone: a
    /// notifier that looks then tells it a second time, and StackADE would type into it. One that still shows keeps its
    /// attention and its time. `pending` as `agent_prompt` takes it; None: the report says nothing of a prompt.
    pub fn update_live_prompt<'a>(
        &self,
        by: impl Into<Reporter<'a>>,
        pending: Option<bool>,
        f: impl FnOnce(Option<&LiveStatus>) -> Option<LiveStatus>,
    ) {
        let by = by.into();
        let view = self.view_source();
        let mut state = self.state.lock().unwrap();
        // The shell panel's shell takes a status, but it is no row, so it shows no prompt (`State::reported_mut`).
        let pending = pending.filter(|_| state.open.iter().any(|e| e.info.tab_id == by.tab_id));
        let Some(entry) = state.status_mut(by) else {
            return;
        };
        let folded = entry.take_live(
            |entry| f(entry.hooked.as_ref()).map(Fold::from),
            &view,
            pending == Some(true),
        );
        let prompted = pending.is_some_and(|pending| entry.take_prompt(pending));
        if folded || prompted {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Feeds a hook event, never a status line, into the session's stuck tracker, while the tab runs the process it came
    /// from (`Reporter`).
    pub fn stuck_event<'a>(&self, by: impl Into<Reporter<'a>>, signal: StuckSignal, now_ms: u64) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open_status_mut(by.into())
            && entry.info.state == SessionState::Running
        {
            let previous = entry.info.stuck.clone();
            entry.info.stuck = entry.stuck.on_event(signal, now_ms);
            entry.clear_stuck_outside_working();
            if entry.info.stuck != previous {
                self.tx.send_replace(state.snapshot());
            }
        }
    }

    /// Checks hook silence while Working. A repeat verdict takes precedence over quiet.
    pub fn check_stuck(&self, now_ms: u64, quiet_ms: u64) {
        let mut state = self.state.lock().unwrap();
        let mut changed = false;
        for entry in &mut state.open {
            let previous = entry.info.stuck.clone();
            if entry.info.state == SessionState::Running {
                let working = entry
                    .info
                    .live
                    .as_ref()
                    .is_some_and(|live| live.state == LiveState::Working);
                entry.info.stuck = entry
                    .stuck
                    .repeat()
                    .or_else(|| entry.stuck.quiet(working, now_ms, quiet_ms));
                entry.clear_stuck_outside_working();
            } else {
                entry.info.stuck = None;
                entry.stuck = StuckTracker::default();
            }
            changed |= entry.info.stuck != previous;
        }
        if changed {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Follows the permission mode Claude Code reports: sets the row's mode and the mode Resume and
    /// the next launch use. Applied only to an open Running Claude row, and only on a change: the
    /// hooks reach any row whose process tree runs `claude`, and another agent's mode isn't theirs. Never from a process
    /// the tab no longer runs (`Reporter`): a Restart's new mode stays. Nor from a second session of the harness, which
    /// runs below the one the tab follows (`Entry::takes_reports_of`): the `claude -p` its Bash tool runs has a mode of
    /// its own (#478, the owner's ruling 6).
    pub fn set_live_mode<'a>(&self, by: impl Into<Reporter<'a>>, agent: &str, mode: SessionMode) {
        let mut state = self.state.lock().unwrap();
        // Claude Code's hooks carry the mode, and set only a Claude row's, while the launched Claude runs: once it has
        // returned to its shell, a Claude typed there is not what Restart starts. (Codex's `mode_of` is not applied yet.)
        if let Some(entry) = state.open_status_mut(by.into())
            && entry.info.state == SessionState::Running
            && agent == "claude"
            && entry.launched_running()
            && entry.info.harness.as_deref() == Some(agent)
            && entry.info.mode != Some(mode)
        {
            entry.info.mode = Some(mode);
            entry.spec.mode = Some(mode);
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Follows the subagents the agent reports: folds the hook body into the tab's running set and,
    /// when it changed, sets the live status's count to the set's size (and counts a SubagentStop that took
    /// an id out in `subagents_finished`, which the main Stop and SessionEnd never raise). Applied only to an open
    /// Running row whose harness (`harness`) is Claude, never another agent's, nor from a process the tab no longer runs
    /// (`Reporter`). A row with no harness takes it only from a write that names none, and the shell panel's shell, which
    /// nothing names a harness for: since #478 a Claude typed into a shell reaches its row only once a hook named it in
    /// front, or the watcher did (`Entry::takes_reports_of`). Of Claude's sessions only the one the tab follows counts:
    /// its own subagents report its session id, and a second session's (the `claude -p` its Bash tool runs) count
    /// nowhere (#478, the owner's ruling 6). Broadcasts once per change.
    pub fn update_subagents<'a>(&self, by: impl Into<Reporter<'a>>, body: &serde_json::Value) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.status_mut(by.into())
            && entry.info.state == SessionState::Running
            && matches!(entry.reporting_harness(), None | Some("claude"))
            && crate::agents::claude::status::fold_subagents(&mut entry.running, body)
        {
            let count = entry.running.len() as u32;
            let at_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64);
            let live = entry.hooked.get_or_insert_with(|| crate::agents::common::blank(at_ms));
            live.subagents = count;
            // Only a SubagentStop that took an id out is a subagent finishing; the main Stop and SessionEnd
            // clear the set too, and those are not.
            if body.get("hook_event_name").and_then(serde_json::Value::as_str) == Some("SubagentStop") {
                live.subagents_finished = live.subagents_finished.saturating_add(1);
            }
            entry.show_status();
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Follows the main turn's wait for subagents on an open Running Claude row (a plain-shell row only as
    /// `update_subagents` says).
    /// Keeps Working rows showing the wait while leaving permission and question prompts visible.
    /// Broadcasts only when the live status changes. A report of a process the tab no longer runs changes nothing
    /// (`Reporter`).
    pub fn follow_subagent_wait<'a>(&self, by: impl Into<Reporter<'a>>, body: &serde_json::Value) {
        use crate::agents::claude::status::running_subagents;
        use crate::agents::common::WAITING_PHRASE;

        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.status_mut(by.into())
            && entry.info.state == SessionState::Running
            && matches!(entry.reporting_harness(), None | Some("claude"))
        {
            // Every hook event is newer than a held Done; a Stop holds its own after this runs.
            if entry.pending_done.take().is_some_and(|done| !done.woken) {
                entry.joined.turns.done_dropped(body);
            }
            if body.get("agent_id").is_none() {
                let event = body.get("hook_event_name").and_then(serde_json::Value::as_str);
                // Every event but `SessionEnd` comes after the folder-trust dialog: one from a Claude that loaded the
                // hooks after it started, and so sent no `SessionStart`, counts too.
                if event.is_some_and(|e| e != "SessionEnd") {
                    entry.session_started = true;
                }
                match event {
                    Some("SessionStart") => entry.waiting = false,
                    Some("Stop") => entry.waiting = running_subagents(body).next().is_some(),
                    Some("UserPromptSubmit" | "SessionEnd" | "PreToolUse") => {
                        entry.waiting = false;
                    }
                    _ => {}
                }
            }
            if entry.waiting
                && let Some(live) = entry.hooked.as_mut()
                && live.state == LiveState::Working
                && live.phrase != WAITING_PHRASE
            {
                live.phrase = WAITING_PHRASE.to_string();
                live.detail = None;
                entry.show_status();
                self.tx.send_replace(state.snapshot());
            }
        }
    }

    /// Reports whether an open Running row, or the shell panel's shell, is still waiting for subagents with none left in
    /// its running set, while it runs the process `by` came from (`Reporter`). Reads under the state lock and changes
    /// nothing.
    pub fn awaits_subagents_end<'a>(&self, by: impl Into<Reporter<'a>>) -> bool {
        let mut state = self.state.lock().unwrap();
        state
            .reported_by_mut(by.into())
            .is_some_and(|entry| entry.awaits_subagents_end())
    }

    /// Ends the wait for subagents when none remain: sets Done and its time on an open Running
    /// row still Working and waiting. Broadcasts once and returns true on a change;
    /// otherwise changes nothing and returns false. Only while the tab runs the process whose wait it ends (`Reporter`):
    /// a timer the old process armed, firing after a Restart, leaves the new process's wait alone (#423).
    pub fn settle_subagent_wait<'a>(&self, by: impl Into<Reporter<'a>>) -> bool {
        let view = self.view_source();
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.reported_by_mut(by.into())
            && entry.awaits_subagents_end()
        {
            if entry.reports_its_ends() {
                entry.parent_isnt_woken();
            } else if let Some(live) = entry.hooked.as_mut() {
                live.state = LiveState::Done;
                live.phrase = "Done".to_string();
                live.detail = None;
                live.woken = entry.joined.turns.wait_ends();
                live.since_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis() as u64);
            }
            entry.show_and_count(false, &view);
            entry.waiting = false;
            entry.pending_done = None;
            self.tx.send_replace(state.snapshot());
            return true;
        }
        false
    }

    /// Holds a finished turn back: keeps `done` (state, phrase, time and recap) for `settle_done` and
    /// leaves the row as it is, without a broadcast, so a turn that resumes at once never reads Done.
    /// Applied only to an open Running Claude row (a plain-shell row only as `update_subagents` says), for a Stop of the
    /// session the tab follows; returns true when held. The next
    /// hook event for the tab (`follow_subagent_wait` sees them all), the end of a subagent wait or a
    /// process change drops it. A status line update does not. A Stop of a process the tab no longer runs holds nothing
    /// (`Reporter`). One held in place of a Done of the person's that was dropped so is the person's (#813).
    pub fn hold_done<'a>(&self, by: impl Into<Reporter<'a>>, mut done: LiveStatus) -> bool {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.status_mut(by.into())
            && entry.info.state == SessionState::Running
            && matches!(entry.reporting_harness(), None | Some("claude"))
        {
            done.woken = entry.joined.turns.done_comes(done.woken);
            entry.pending_done = Some(done);
            return true;
        }
        false
    }

    /// Shows a held Done if it is still held and the row is Running: the state, phrase, time and recap
    /// of the Stop, over whatever a status line said since (or as the whole status when the row had
    /// none). While a question is open the row keeps saying that one, and only the recap is new
    /// (`Entry::keep_asking`). Broadcasts once; otherwise changes nothing. Only while the tab runs the process that held it (`Reporter`):
    /// a timer the old process armed, firing after a Restart, leaves the new process's held Done alone (#423).
    pub fn settle_done<'a>(&self, by: impl Into<Reporter<'a>>) {
        self.settle_done_where(by.into(), |_| true);
    }

    /// `settle_done`, where the held Done `is` the one meant.
    fn settle_done_where(&self, by: Reporter<'_>, is: impl FnOnce(&LiveStatus) -> bool) {
        let view = self.view_source();
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.reported_by_mut(by)
            && entry.pending_done.as_ref().is_some_and(is)
            && entry.settle_held()
        {
            entry.show_and_count(false, &view);
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Sets the note the open row's latest prompt got (None: that prompt named no alias). The change is sent to
    /// subscribers only when it differs from what the row shows. Never for a prompt of a process the tab no longer runs
    /// (`Reporter`), nor for one of a second session of the row's harness, which runs below the one the tab follows
    /// (`Entry::takes_reports_of`; #478, the owner's ruling 6).
    pub fn set_references<'a>(&self, by: impl Into<Reporter<'a>>, references: Option<ReferenceNote>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.open_folding_mut(by.into())
            && entry.info.references != references
        {
            entry.info.references = references;
            self.tx.send_replace(state.snapshot());
        }
    }

    /// Sets why a Claude Code row has no live status (a gated version, or the switch is off), or
    /// takes the note away. A note also drops the live status, so a switch turned off mid-session
    /// leaves no stale status. Applied only to an open Running row, while it runs the process the report came from
    /// (`Reporter`), and never over the sentence of a process whose events StackADE can't read (`set_unreadable`), which
    /// it brings back where the switched-off one stood (`set_status_off`). Broadcasts only on a change.
    pub fn set_status_note<'a>(&self, by: impl Into<Reporter<'a>>, note: Option<String>) {
        self.write_status_note(by.into(), note, false);
    }

    /// Trims the name; an empty name or an unknown tab returns false.
    pub fn rename(&self, tab_id: &str, name: &str) -> bool {
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return false;
        };
        // Keep the relaunch name too, so a reopen keeps the renamed name. A name the person gave never follows the harness.
        entry.info.name = name.to_string();
        entry.spec.name = name.to_string();
        entry.naming = Naming::Kept;
        self.tx.send_replace(state.snapshot());
        true
    }

    /// Mutes or unmutes an open tab's notifications. Returns false for an unknown tab; subscribers
    /// hear of it only when the value changes.
    pub fn set_muted(&self, tab_id: &str, muted: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return false;
        };
        if entry.info.muted != muted {
            entry.info.muted = muted;
            self.tx.send_replace(state.snapshot());
        }
        true
    }

    /// `tab_ids` must hold every open id exactly once. Numbers do not change.
    pub fn reorder(&self, tab_ids: &[String]) -> bool {
        let mut state = self.state.lock().unwrap();
        // Same length, every id open, no repeats: that is a permutation.
        let is_permutation = tab_ids.len() == state.open.len()
            && tab_ids.iter().all(|id| state.open.iter().any(|e| &e.info.tab_id == id))
            && tab_ids.iter().enumerate().all(|(i, id)| !tab_ids[..i].contains(id));
        if !is_permutation {
            return false;
        }
        state
            .open
            .sort_by_key(|e| tab_ids.iter().position(|id| *id == e.info.tab_id));
        self.tx.send_replace(state.snapshot());
        true
    }

    /// Moves the session to the closed list (newest first, max 10).
    /// Unknown id returns None and changes nothing.
    pub fn close(&self, tab_id: &str) -> Option<Relaunch> {
        let mut state = self.state.lock().unwrap();
        let index = state.open.iter().position(|e| e.info.tab_id == tab_id)?;
        let mut entry = state.open.remove(index);
        // Closing kills the process, which thaws it first.
        entry.info.paused = false;
        entry.info.foreground = None;
        entry.foreground_from_hooks = false;
        entry.clear_live();
        // A reopened tab is a new process: nothing a Resume click found is kept for it (#410).
        entry.click_found.clear();
        let spec = entry.spec.clone();
        state.closed.push_front(entry);
        state.closed.truncate(MAX_CLOSED);
        self.tx.send_replace(state.snapshot());
        Some(spec)
    }

    /// The open rows (any state) that `in_folder` accepts.
    pub fn sessions_where(&self, in_folder: impl Fn(&SessionInfo) -> bool) -> Vec<SessionInfo> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .filter(|e| in_folder(&e.info))
            .map(|e| e.info.clone())
            .collect()
    }

    /// Drops every open row `in_folder` accepts, Ended and Exited ones too, and the closed entries whose launch
    /// directory `reopens_in` accepts (they could only reopen into a folder that is going away: Reopen starts there,
    /// wherever the tab was when it closed). Returns the tab ids of the open rows dropped. Not added to the closed list.
    pub fn drop_where(
        &self,
        in_folder: impl Fn(&SessionInfo) -> bool,
        reopens_in: impl Fn(&str) -> bool,
    ) -> Vec<String> {
        let mut state = self.state.lock().unwrap();
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut state.open)
            .into_iter()
            .partition(|e| in_folder(&e.info));
        state.open = kept;
        let closed_before = state.closed.len();
        state.closed.retain(|e| !reopens_in(&e.info.cwd));
        if !gone.is_empty() || state.closed.len() != closed_before {
            self.tx.send_replace(state.snapshot());
        }
        gone.into_iter().map(|e| e.info.tab_id).collect()
    }

    /// True while the tab is in the open list.
    pub fn is_open(&self, tab_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.open.iter().any(|e| e.info.tab_id == tab_id)
    }

    /// The agent the open row runs: its `harness` (the one it was launched as while that agent is still in front, else
    /// the other agent the watcher saw take its place, else the one in a shell's foreground). None once a launched
    /// harness has returned to its shell and nothing else runs in front. For a launched own agent whose program is a
    /// supported harness's, that harness, whose hooks speak for it (`Entry::reporting_harness`).
    pub fn effective_agent(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        entry.reporting_harness().map(str::to_string)
    }

    /// The harness whose permission request from the open tab folds into the row's status: the row's harness (for a
    /// launched own agent, the supported harness whose hooks speak for it: `Entry::reporting_harness`), unless only a
    /// hook's name stands for it on a tab whose processes the watcher reads and hasn't yet seen it in
    /// (`hook_mark_watched`). Any program with the tab's id can post a hook (an Antigravity IDE started from the tab's
    /// shell reads the same hooks), so only the watcher's, the launch's or, in a WSL tab, the hooks' own word counts.
    pub fn asking_agent(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        let stand_in = entry.foreground_from_hooks && entry.hook_mark_watched && !entry.launched_running();
        entry.reporting_harness().filter(|_| !stand_in).map(str::to_string)
    }

    /// The supported harness whose hooks speak for the launched own agent the open tab runs in front (a preset that runs
    /// `codex`), or None.
    pub fn own_agent_hooks(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        entry.own_hooks_in_front().map(str::to_string)
    }

    /// The file the open tab's launched own agent runs, while it runs in front and its hooks are `agent`'s (a preset that
    /// runs a Codex of its own): the program whose version gates that harness's status there, not the harness on PATH.
    pub fn own_agent_program(&self, tab_id: &str, agent: &str) -> Option<std::path::PathBuf> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        let own = entry.own_in_front().filter(|own| own.harness == agent)?;
        own.program.clone()
    }

    /// Whether `agent`'s session `session_id` runs below the session of that harness the open tab follows (Claude Code's
    /// Bash tool running `claude -p`), or in the background of the tab, as its hooks were refused at the shell's trusted
    /// prompt (#478): its reports move nothing, and its end ends only itself (`Entry::runs_below`).
    pub fn runs_below(&self, tab_id: &str, agent: &str, session_id: Option<&str>) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .is_some_and(|e| e.runs_below(agent, session_id))
    }

    /// The rows launched as an agent that the watcher reads the foreground of: Running, not paused, and the launched
    /// agent has not returned to its shell (after that the row is a shell row, in `foreground_candidates`). Each is the
    /// tab id, its generation and the agent it was launched as.
    pub fn launched_candidates(&self) -> Vec<(String, u64, String)> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .filter(|e| e.info.state == SessionState::Running && !e.info.paused && e.launched_running())
            .filter_map(|e| Some((e.info.tab_id.clone(), e.generation, e.info.agent.clone()?)))
            .collect()
    }

    /// Records that `agent` runs in front of a row launched as another agent, with the launched one gone from the
    /// foreground; `None` when it is not so: the row's harness follows. Ignored for an old `generation`, a row that is
    /// not Running, or one that was not launched as an agent or whose launched agent has returned to its shell.
    /// Broadcasts when the row changed.
    pub fn set_displacing_agent(&self, tab_id: &str, generation: u64, agent: Option<String>) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
            && entry.info.state == SessionState::Running
            && entry.launched_running()
        {
            entry.displaced_by = agent.filter(|a| entry.info.agent.as_deref() != Some(a.as_str()));
            if let Some(agent) = entry.displaced_by.clone() {
                entry.displaced_by_harness(&agent);
            }
            let changed = entry.follow_harness();
            // The harness that has the front now is another process than one marked before it took it, or lost it.
            let in_front = entry.reporting_harness().map(str::to_string);
            entry.unreadable_unless(in_front.as_deref());
            if changed {
                self.tx.send_replace(state.snapshot());
            } else {
                self.tell_conversations(&state);
            }
        }
    }

    /// Whether the harness the open tab was launched as (a supported or recognised harness, or an own agent) still runs:
    /// false once it has returned to its shell while the shell stays (the launch line's end mark), until a restart or
    /// resume starts it again, and false while the tab isn't Running. None for a tab that isn't open or wasn't launched
    /// as a harness. Internal: the row (`SessionInfo`) doesn't carry it, and a change to it is not broadcast, so a reader
    /// polls it (as the notifier's tick does).
    pub fn harness_running(&self, tab_id: &str) -> Option<bool> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        entry.info.agent.as_ref()?;
        Some(entry.info.state == SessionState::Running && !entry.harness_exited)
    }

    /// Records that the launched harness of the process of `generation` has returned to its shell: from now on the row is
    /// a shell row, whose harness is whatever its shell runs in front. A row that was not launched as a harness (a shell
    /// tab whose own Resume started one) only learns that its conversations left. Ignored for an old `generation` or a
    /// row that is not Running. Broadcasts when the row, or the conversations that run, changed.
    pub(crate) fn set_harness_exited(&self, tab_id: &str, generation: u64) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state
            .open
            .iter_mut()
            .find(|e| e.info.tab_id == tab_id && e.generation == generation)
            && entry.info.state == SessionState::Running
        {
            entry.conversations_left();
            let launched = entry.info.agent.is_some();
            if launched {
                // In a shell tab, whose own Resume started the harness, the row names it until the prompt: the mark stays
                // with the name, and the next start of the harness takes it (`Entry::starts_afresh`).
                entry.unreadable = None;
                entry.harness_exited = true;
                // What the watcher said took the launched one's place was read as a launched row's: the shell's own
                // readings start now.
                entry.displaced_by = None;
            }
            let ended = entry.drop_reports();
            if (launched && entry.follow_harness()) | ended {
                self.tx.send_replace(state.snapshot());
            } else {
                self.tell_conversations(&state);
            }
        }
    }

    /// The preset the tab started with, whether the tab is open or among the recently closed.
    pub fn preset_of_tab(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .chain(state.closed.iter())
            .find(|e| e.info.tab_id == tab_id)
            .and_then(|e| e.spec.preset.clone())
    }

    /// The profile the tab started with, whether the tab is open or among the recently closed.
    pub fn profile_of_tab(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .chain(state.closed.iter())
            .find(|e| e.info.tab_id == tab_id)
            .map(|e| e.spec.profile_id.clone())
    }

    /// The profile the shell panel's shell started with, while `tab_id` is its id. It is no tab (`profile_of_tab`).
    pub fn profile_of_panel(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        let panel = state.panel.as_ref().filter(|e| e.info.tab_id == tab_id)?;
        Some(panel.spec.profile_id.clone())
    }

    /// The folder the tab started in, whether the tab is open or among the recently closed.
    pub fn cwd_of_tab(&self, tab_id: &str) -> Option<String> {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .chain(state.closed.iter())
            .find(|e| e.info.tab_id == tab_id)
            .map(|e| e.spec.cwd.clone())
    }

    /// Whether someone chose the tab's name (`Naming::Kept`), whether the tab is open or among the recently closed. False
    /// for an unknown tab.
    pub fn name_kept(&self, tab_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .chain(state.closed.iter())
            .find(|e| e.info.tab_id == tab_id)
            .is_some_and(|e| e.naming == Naming::Kept)
    }

    /// Looks at a closed entry without removing it: its tab id and how to relaunch it.
    /// None means the most recent. Reopen peeks first, so a failed start loses nothing.
    pub fn peek_closed(&self, tab_id: Option<&str>) -> Option<(String, Relaunch)> {
        let state = self.state.lock().unwrap();
        let entry = match tab_id {
            Some(id) => state.closed.iter().find(|e| e.info.tab_id == id)?,
            None => state.closed.front()?,
        };
        Some((entry.info.tab_id.clone(), entry.spec.clone()))
    }

    /// Removes a closed entry for Reopen. None means the most recent.
    pub fn take_closed(&self, tab_id: Option<&str>) -> Option<Relaunch> {
        let mut state = self.state.lock().unwrap();
        let index = match tab_id {
            Some(id) => state.closed.iter().position(|e| e.info.tab_id == id)?,
            None if state.closed.is_empty() => return None,
            None => 0,
        };
        let entry = state.closed.remove(index)?;
        self.tx.send_replace(state.snapshot());
        Some(entry.spec)
    }

    pub fn snapshot(&self) -> SessionsSnapshot {
        self.state.lock().unwrap().snapshot()
    }

    pub fn subscribe(&self) -> watch::Receiver<SessionsSnapshot> {
        self.tx.subscribe()
    }

    /// Core shutdown: forget everything.
    pub fn clear(&self) {
        let mut state = self.state.lock().unwrap();
        state.open.clear();
        state.closed.clear();
        state.panel = None;
        self.tx.send_replace(state.snapshot());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use stackade_protocol::api::LiveState;

    fn relaunch(name: &str) -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: "pwsh".into(),
            agent: None,
            cwd: "C:/work".into(),
            mode: None,
            name: name.into(),
            preset: None,
        }
    }

    #[test]
    fn drop_where_removes_open_and_closed_rows_in_the_folder() {
        let reg = Registry::new();
        let at = |name: &str, cwd: &str| Relaunch {
            cwd: cwd.into(),
            ..relaunch(name)
        };
        reg.reserve("a", at("a", "/in"));
        reg.reserve("b", at("b", "/out"));
        reg.reserve("c", at("c", "/in"));
        reg.reserve("d", at("d", "/in"));
        reg.close("d");
        reg.mark_exited("c", generation_of(&reg, "c"), 0);

        assert_eq!(reg.sessions_where(|row| row.cwd == "/in").len(), 2);
        assert_eq!(
            reg.drop_where(|row| row.cwd == "/in", |cwd| cwd == "/in"),
            vec!["a".to_string(), "c".to_string()]
        );
        let snapshot = reg.snapshot();
        assert_eq!(snapshot.sessions.len(), 1);
        assert_eq!(snapshot.sessions[0].tab_id, "b");
        assert!(snapshot.closed.is_empty());
    }

    /// The generation the entry's current process was started with.
    fn generation_of(reg: &Registry, tab_id: &str) -> u64 {
        let state = reg.state.lock().unwrap();
        state.open.iter().find(|e| e.info.tab_id == tab_id).unwrap().generation
    }

    fn tab_ids(reg: &Registry) -> Vec<String> {
        reg.snapshot().sessions.iter().map(|s| s.tab_id.clone()).collect()
    }

    #[test]
    fn begin_resume_refuses_running() {
        let reg = Registry::new();
        reg.reserve("t1", relaunch("Shell"));
        assert_eq!(reg.begin_resume("t1").unwrap_err(), ResumeRefusal::AlreadyRunning);
        assert_eq!(reg.begin_resume("nope").unwrap_err(), ResumeRefusal::NotFound);

        reg.mark_exited("t1", generation_of(&reg, "t1"), 2);
        let (spec, previous, _) = reg.begin_resume("t1").unwrap();
        assert_eq!(spec.name, "Shell");
        assert_eq!(previous, SessionState::Exited { code: 2 });
        assert_eq!(reg.snapshot().sessions[0].state, SessionState::Running);
        // The second call finds it Running.
        assert_eq!(reg.begin_resume("t1").unwrap_err(), ResumeRefusal::AlreadyRunning);

        reg.set_state("t1", previous);
        assert_eq!(reg.snapshot().sessions[0].state, SessionState::Exited { code: 2 });
    }

    #[test]
    fn stale_exit_is_ignored() {
        let reg = Registry::new();
        let first = reg.reserve(
            "t1",
            Relaunch {
                agent: Some("claude".into()),
                mode: Some(SessionMode::Manual),
                ..relaunch("Claude")
            },
        );
        let (spec, second) = reg.begin_restart("t1", SessionMode::Plan).unwrap();
        assert_ne!(first, second);
        assert_eq!(spec.mode, Some(SessionMode::Plan));
        // The killed process reports its exit after the restart: the new run is not Exited.
        reg.mark_exited("t1", first, 0);
        let row = reg.snapshot().sessions.remove(0);
        assert_eq!(row.state, SessionState::Running);
        assert_eq!(row.mode, Some(SessionMode::Plan));
        reg.mark_exited("t1", second, 3);
        assert_eq!(reg.snapshot().sessions[0].state, SessionState::Exited { code: 3 });
    }

    #[test]
    fn live_mode_updates_the_row_and_the_relaunch_spec() {
        let reg = Registry::new();
        let claude = Relaunch {
            agent: Some("claude".into()),
            mode: Some(SessionMode::Manual),
            ..relaunch("Claude")
        };
        reg.reserve("c", claude);
        reg.reserve("s", relaunch("Shell"));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();

        reg.set_live_mode("c", "claude", SessionMode::Plan);
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        let mode_of = |tab: &str| {
            reg.snapshot()
                .sessions
                .into_iter()
                .find(|s| s.tab_id == tab)
                .unwrap()
                .mode
        };
        assert_eq!(mode_of("c"), Some(SessionMode::Plan));
        // The same mode again changes nothing and broadcasts nothing.
        reg.set_live_mode("c", "claude", SessionMode::Plan);
        assert!(!rx.has_changed().unwrap());
        // A plain shell row has no agent: nothing changes.
        reg.set_live_mode("s", "claude", SessionMode::Plan);
        assert_eq!(mode_of("s"), None);
        assert!(!rx.has_changed().unwrap());
        // Claude's hooks reach any row whose process tree runs `claude`; another agent's mode is not Claude's to set.
        let codex = Relaunch {
            agent: Some("codex".into()),
            mode: Some(SessionMode::Manual),
            ..relaunch("Codex")
        };
        reg.reserve("x", codex);
        rx.borrow_and_update();
        reg.set_live_mode("x", "claude", SessionMode::Bypass);
        assert_eq!(mode_of("x"), Some(SessionMode::Manual));
        assert!(!rx.has_changed().unwrap());
        reg.set_live_mode("nope", "claude", SessionMode::Plan);
        assert!(!rx.has_changed().unwrap());

        reg.mark_exited("c", generation_of(&reg, "c"), 0);
        rx.borrow_and_update();
        // A row that is not Running keeps its mode.
        reg.set_live_mode("c", "claude", SessionMode::Bypass);
        assert!(!rx.has_changed().unwrap());
        // Resume reads the spec: it reopens in the mode the agent was in.
        let (spec, _, _) = reg.begin_resume("c").unwrap();
        assert_eq!(spec.mode, Some(SessionMode::Plan));
    }

    /// A recognised harness's terminal shows no live status: no Working, Needs you or Done from its reports, no
    /// output activity, no turns and no mode. A shell running one in front is the same, and its hooks don't mark it.
    #[test]
    fn a_recognised_harness_row_gets_no_status_activity_turns_or_mode() {
        let reg = Registry::new();
        for (tab, agent) in [("q", "qwen"), ("p", "copilot"), ("u", "cursor")] {
            reg.reserve(
                tab,
                Relaunch {
                    agent: Some(agent.into()),
                    ..relaunch(tab)
                },
            );
        }
        reg.reserve("s", relaunch("Shell"));
        reg.set_foreground(
            "s",
            generation_of(&reg, "s"),
            Some(Foreground {
                program: "qwen".into(),
                command_line: None,
                agent: Some("qwen".into()),
            }),
        );
        reg.reserve("h", relaunch("Hooked"));
        for (tab, agent) in [("q", "qwen"), ("p", "copilot"), ("u", "cursor"), ("s", "qwen")] {
            for state in [LiveState::Working, LiveState::NeedsPermission, LiveState::Done] {
                reg.update_live(tab, |_| Some(live(state)));
            }
            reg.set_live_mode(tab, agent, SessionMode::AutoEdit);
            reg.set_activity(tab, generation_of(&reg, tab), Some(Activity::Working));
            assert!(!reg.activity_candidates().iter().any(|(t, _)| t == tab), "{tab}");
            let r = row(&reg, tab);
            assert_eq!((r.live, r.activity, r.mode), (None, None, None), "{tab}");
            assert_eq!(r.turns, Default::default(), "{tab}");
        }
        assert!(!reg.mark_hook_agent("h", "qwen", None));
        assert!(!reg.mark_hook_agent("h", "copilot", None));
        assert_eq!(row(&reg, "h").foreground, None);
    }

    #[test]
    fn set_paused_publishes() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_paused("a", generation, true);
        assert!(rx.has_changed().unwrap());
        assert!(reg.snapshot().sessions[0].paused);
        reg.set_paused("a", generation, false);
        assert!(!reg.snapshot().sessions[0].paused);
    }

    #[test]
    fn set_paused_ignores_a_stale_generation() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        reg.set_paused("a", generation + 1, true);
        assert!(!reg.snapshot().sessions[0].paused);
        reg.set_paused("nope", generation, true);
    }

    #[test]
    fn exit_clears_paused() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        reg.set_paused("a", generation, true);
        reg.mark_exited("a", generation, 1);
        let row = &reg.snapshot().sessions[0];
        assert_eq!(row.state, SessionState::Exited { code: 1 });
        assert!(!row.paused);
    }

    #[test]
    fn restart_clears_paused() {
        let reg = Registry::new();
        reg.reserve(
            "a",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch("A")
            },
        );
        reg.set_paused("a", generation_of(&reg, "a"), true);
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert!(!reg.snapshot().sessions[0].paused);
    }

    #[test]
    fn restart_clears_references() {
        let note = ReferenceNote {
            names: vec!["login button".into()],
            note: "References: 'login button' = C:/r/login.rs.".into(),
        };
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_references("a", Some(note.clone()));
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").references, Some(note.clone()));
        // The same note again changes nothing and sends nothing; a note for an unknown tab is dropped.
        rx.borrow_and_update();
        reg.set_references("a", Some(note.clone()));
        reg.set_references("nope", Some(note.clone()));
        assert!(!rx.has_changed().unwrap());
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert_eq!(row(&reg, "a").references, None);
        // A resume is a new process too.
        reg.set_references("b", Some(note));
        reg.mark_exited("b", generation_of(&reg, "b"), 0);
        reg.begin_resume("b").unwrap();
        assert_eq!(row(&reg, "b").references, None);
        // None clears a note.
        reg.set_references("a", None);
        assert_eq!(row(&reg, "a").references, None);
    }

    #[test]
    fn a_script_row_loses_its_marker_when_it_resumes_or_restarts() {
        let reg = Registry::new();
        reg.reserve_script("a", relaunch("Run"), Some(ScriptKind::Run), None, Naming::Kept, None);
        reg.reserve_script(
            "b",
            relaunch("Setup"),
            Some(ScriptKind::Setup),
            None,
            Naming::Kept,
            None,
        );
        let marked = |reg: &Registry, id: &str| reg.row(id).unwrap().script;
        assert_eq!(marked(&reg, "a"), Some(ScriptKind::Run));
        reg.mark_exited("a", generation_of(&reg, "a"), 0);
        reg.begin_resume("a").unwrap();
        assert_eq!(marked(&reg, "a"), None);
        reg.begin_restart("b", SessionMode::Plan).unwrap();
        assert_eq!(marked(&reg, "b"), None);
        // A reopened row is built from the relaunch, which never carries the marker.
        reg.close("a");
        let spec = reg.take_closed(Some("a")).unwrap();
        reg.reserve("a2", spec);
        assert_eq!(marked(&reg, "a2"), None);
    }

    #[test]
    fn begin_restart_unknown_tab_is_not_found() {
        let reg = Registry::new();
        assert_eq!(
            reg.begin_restart("nope", SessionMode::Plan).unwrap_err(),
            ResumeRefusal::NotFound
        );
    }

    #[test]
    fn begin_restart_keeps_the_row_and_saves_the_mode() {
        let reg = Registry::new();
        reg.reserve(
            "a",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch("A")
            },
        );
        reg.reserve("b", relaunch("B"));
        reg.mark("b", Mark::Executed, &away());
        let mut rx = reg.subscribe();
        reg.mark_exited("a", generation_of(&reg, "a"), 1);
        rx.borrow_and_update();
        let (spec, _) = reg.begin_restart("a", SessionMode::Bypass).unwrap();
        assert!(rx.has_changed().unwrap());
        assert_eq!(spec.mode, Some(SessionMode::Bypass));
        let snap = reg.snapshot();
        assert_eq!(snap.sessions[0].tab_id, "a");
        assert_eq!(snap.sessions[0].state, SessionState::Running);
        assert_eq!(snap.sessions[0].command, CommandState::Unknown);
        assert_eq!(snap.sessions[0].mode, Some(SessionMode::Bypass));
        // The saved layout and a later Resume see the new mode too.
        assert_eq!(reg.saved_tabs()[0].mode, Some(SessionMode::Bypass));
        assert_eq!(snap.sessions[1].command, CommandState::Running);
    }

    /// #764: a Restart that closing refused gives the tab the mode it had, unless a newer Restart has the tab.
    #[test]
    fn a_refused_restart_puts_the_mode_back_for_its_own_process_only() {
        let reg = Registry::new();
        let agent = Relaunch {
            agent: Some("claude".into()),
            mode: Some(SessionMode::Manual),
            ..relaunch("A")
        };
        reg.reserve("a", agent);
        let modes = || (reg.snapshot().sessions[0].mode, reg.saved_tabs()[0].mode);
        let restart = |mode| reg.begin_restart_starting("a", Some(mode), None).unwrap();

        let (_, had, refused) = restart(SessionMode::Bypass);
        assert_eq!(had, Some(SessionMode::Manual));
        reg.restart_refused("a", refused, had);
        assert_eq!(modes(), (Some(SessionMode::Manual), Some(SessionMode::Manual)));

        let (_, had, older) = restart(SessionMode::Bypass);
        restart(SessionMode::Plan);
        reg.restart_refused("a", older, had);
        assert_eq!(modes(), (Some(SessionMode::Plan), Some(SessionMode::Plan)));
    }

    #[test]
    fn adopt_adds_a_row_with_the_tab_id_it_is_given() {
        let reg = Registry::new();
        reg.adopt("p", relaunch("Shell"), "C:/work".into(), 0, || None);
        assert_eq!(reg.row("p").unwrap().tab_id, "p");
        assert_eq!(tab_ids(&reg), vec!["p"]);
    }

    #[test]
    fn reorder_keeps_the_rows() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        reg.reserve("c", relaunch("C"));
        assert!(reg.reorder(&["c".into(), "a".into(), "b".into()]));
        assert_eq!(tab_ids(&reg), vec!["c", "a", "b"]);
    }

    #[test]
    fn reorder_rejects_non_permutation() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        let before = tab_ids(&reg);
        assert!(!reg.reorder(&["a".into()]));
        assert!(!reg.reorder(&["a".into(), "b".into(), "c".into()]));
        assert!(!reg.reorder(&["a".into(), "a".into()]));
        assert_eq!(tab_ids(&reg), before);
    }

    #[test]
    fn registry_marks_exit_and_keeps_its_row() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        reg.mark_exited("b", generation_of(&reg, "b"), 3);
        let snap = reg.snapshot();
        assert_eq!(snap.sessions[1].state, SessionState::Exited { code: 3 });
        assert_eq!(snap.sessions[1].tab_id, "b");
    }

    #[test]
    fn release_drops_the_row_without_a_closed_entry() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.release("a");
        let snap = reg.snapshot();
        assert!(snap.sessions.is_empty() && snap.closed.is_empty());
    }

    #[test]
    fn closed_list_caps_at_ten_newest_first() {
        let reg = Registry::new();
        for i in 1..=12 {
            let id = format!("t{i}");
            reg.reserve(&id, relaunch(&format!("S{i}")));
            reg.close(&id);
        }
        let snap = reg.snapshot();
        assert_eq!(snap.closed.len(), 10);
        assert_eq!(snap.closed[0].tab_id, "t12");
        assert_eq!(snap.closed[9].tab_id, "t3");
    }

    #[test]
    fn rename_trims_and_rejects_empty() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        assert!(reg.rename("a", "  api  "));
        assert_eq!(reg.snapshot().sessions[0].name, "api");
        assert!(!reg.rename("a", "   "));
        assert!(!reg.rename("missing", "x"));
        assert_eq!(reg.snapshot().sessions[0].name, "api");
    }

    #[test]
    fn set_muted_broadcasts_only_a_change_and_is_saved() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        assert!(reg.set_muted("a", true));
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        assert!(reg.set_muted("a", true));
        assert!(!rx.has_changed().unwrap());
        assert!(!reg.set_muted("missing", true));
        let tabs = reg.saved_tabs();
        assert!(tabs[0].muted);
        let again = Registry::new();
        seed(&again, &tabs);
        assert!(again.snapshot().sessions[0].muted);
    }

    #[test]
    fn subscribe_sees_every_change() {
        let reg = Registry::new();
        let mut rx = reg.subscribe();
        assert!(!rx.has_changed().unwrap());
        reg.reserve("a", relaunch("A"));
        assert!(rx.has_changed().unwrap());
        assert_eq!(rx.borrow_and_update().sessions.len(), 1);
        reg.mark_exited("a", generation_of(&reg, "a"), 0);
        assert!(rx.has_changed().unwrap());
    }

    fn command(reg: &Registry) -> CommandState {
        reg.snapshot().sessions[0].command.clone()
    }

    /// A repeated name's folder follows the folder the shell reports, not the one it started in, and only a change
    /// broadcasts.
    #[test]
    fn a_reported_folder_moves_the_subfolder() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch("A"));
        let sub = |reg: &Registry| reg.snapshot().sessions[0].subfolder.clone();
        assert_eq!(sub(&reg), "");
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.report_dir("a", generation, "C:/work/src/api");
        assert_eq!(sub(&reg), "src/api");
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        reg.report_dir("a", generation, "C:/work/src/api");
        assert!(!rx.has_changed().unwrap());
        reg.report_dir("a", generation, "C:/work");
        assert_eq!(sub(&reg), "");
        // Git Bash reports `$PWD`: the same folders, written the POSIX way.
        reg.report_dir("a", generation, "/c/work/src/api");
        assert_eq!(sub(&reg), "src/api");
        reg.report_dir("a", generation, "/c/work");
        assert_eq!(sub(&reg), "");
    }

    /// #524: the current project found for a directory is the row's only while the row is still there. A move clears it
    /// at once, so the row never pairs the new directory with the old one's project, and a lookup that began before the
    /// move sets nothing. Only a change broadcasts.
    #[test]
    fn a_current_project_holds_only_for_the_directory_it_was_found_for() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch("A"));
        let current = |reg: &Registry| reg.snapshot().sessions[0].current_project.clone();
        reg.report_dir("a", generation, "C:/one/src");
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        let at_one = reg.begin_current_project_lookup("a").unwrap();
        assert!(reg.found_current_project("a", "C:/one/src", at_one, Some("C:/one".into())));
        assert_eq!(current(&reg).as_deref(), Some("C:/one"));
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        assert!(reg.found_current_project("a", "C:/one/src", at_one, Some("C:/one".into())));
        assert!(!rx.has_changed().unwrap());

        reg.report_dir("a", generation, "C:/two");
        assert_eq!(current(&reg), None);
        // The lookup for the old directory comes in late.
        assert!(!reg.found_current_project("a", "C:/one/src", at_one, Some("C:/one".into())));
        assert_eq!(current(&reg), None);
        let stale = reg.begin_current_project_lookup("a").unwrap();
        let at_two = reg.begin_current_project_lookup("a").unwrap();
        // A lookup a later one overtook sets nothing, though the tab never moved.
        assert!(!reg.found_current_project("a", "C:/two", stale, Some("C:/stale".into())));
        assert!(reg.found_current_project("a", "C:/two", at_two, Some("C:/two".into())));
        assert_eq!(current(&reg).as_deref(), Some("C:/two"));
        // Back where it was: a lookup that began before the moves sets nothing, though its directory is right again.
        reg.report_dir("a", generation, "C:/one/src");
        assert!(!reg.found_current_project("a", "C:/one/src", at_one, Some("C:/stale".into())));
        assert_eq!(current(&reg), None);
        // `project` stays the launch folder's.
        assert_eq!(reg.snapshot().sessions[0].project, "C:/work");
    }

    /// #410, stackade-reviewer's Minor on `9bc7a698`: what a Resume click found of a tab's directory holds only until the
    /// tab tells otherwise. A report of that directory drops its finding alone; a new process drops them all; a closed
    /// tab keeps none.
    #[test]
    fn what_a_click_found_is_dropped_when_the_tab_tells_otherwise() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch("A"));
        reg.keep_click_found("a", "C:/work/gone", Some(ClickFound::Gone));
        reg.keep_click_found("a", "C:/work/far", Some(ClickFound::Network));
        reg.report_dir("a", generation, "C:/work/gone");
        assert_eq!(reg.click_found("a", "C:/work/gone"), None);
        assert_eq!(reg.click_found("a", "C:/work/far"), Some(ClickFound::Network));
        reg.process_started_in("a", generation, None);
        assert_eq!(reg.click_found("a", "C:/work/far"), None);
        reg.keep_click_found("a", "C:/work/far", Some(ClickFound::NoForm));
        reg.close("a");
        assert!(reg.state.lock().unwrap().closed[0].click_found.is_empty());
    }

    /// #410, stackade-reviewer's Minor on `9bc7a698`, for the harness's own reports: the directory it says it works in is
    /// there, whatever a click found, and a session it reports has its conversation file again. What was found of any
    /// other directory stays.
    #[test]
    fn a_harnesss_report_drops_what_a_click_found_gone_of_its_directory_and_missing_of_its_file() {
        let reg = Registry::new();
        reg.reserve(
            "a",
            Relaunch {
                agent: Some("codex".into()),
                ..relaunch("A")
            },
        );
        let (tree, file, other) = ("/home/u/tree", "/home/u/rollout-410.jsonl", "/home/u/other");
        reg.keep_click_found("a", tree, Some(ClickFound::Gone));
        reg.keep_click_found("a", file, Some(ClickFound::Missing));
        reg.keep_click_found("a", other, Some(ClickFound::Gone));
        // It names its directory and no session: nothing is said of the file.
        assert!(reg.report_harness("a", running_report("codex", tree)));
        assert_eq!(reg.click_found("a", tree), None, "the directory it works in");
        assert_eq!(reg.click_found("a", file), Some(ClickFound::Missing));
        assert_eq!(reg.click_found("a", other), Some(ClickFound::Gone));
        let session = HarnessReport::Running {
            agent: "codex",
            session_id: Some("s1"),
            dir: None,
        };
        reg.report_harness("a", session);
        assert_eq!(reg.click_found("a", file), None, "the file of the session it runs");
        assert_eq!(reg.click_found("a", other), Some(ClickFound::Gone));
    }

    fn dir(reg: &Registry) -> String {
        reg.snapshot().sessions[0].current_dir.clone().unwrap_or_default()
    }

    /// A Resume or Restart keeps the tab's current directory until its new process has started, so a start that fails
    /// (a declined UAC prompt, a missing program) loses nothing. The new process starts in the launch directory.
    #[test]
    fn a_new_process_takes_the_tab_back_to_its_launch_directory_only_once_it_has_started() {
        let reg = Registry::new();
        let first = reg.reserve("a", relaunch("A"));
        reg.report_dir("a", first, "C:/work/src/api");
        reg.mark_exited("a", first, 0);
        // A Resume whose process never starts.
        let (_, previous, _) = reg.begin_resume("a").unwrap();
        assert_eq!(dir(&reg), "C:/work/src/api");
        reg.set_state("a", previous);
        assert_eq!(dir(&reg), "C:/work/src/api");
        // One that starts.
        let (_, _, resumed) = reg.begin_resume("a").unwrap();
        reg.process_started("a", resumed);
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(reg.snapshot().sessions[0].subfolder, "");
        reg.report_dir("a", resumed, "C:/work/src/api");
        // A Restart whose process never starts.
        let (_, restarted) = reg.begin_restart("a", SessionMode::Manual).unwrap();
        reg.mark_exited("a", restarted, -1);
        assert_eq!(dir(&reg), "C:/work/src/api");
    }

    /// Each process's reports count only while it is the tab's process: a report the replaced one sends late moves
    /// nothing. The new process's own report counts even when it lands before the start is noted.
    #[test]
    fn a_report_from_a_replaced_process_moves_nothing() {
        let reg = Registry::new();
        let old = reg.reserve("a", relaunch("A"));
        let (_, new) = reg.begin_restart("a", SessionMode::Manual).unwrap();
        reg.report_dir("a", new, "C:/work/early");
        reg.process_started("a", new);
        assert_eq!(dir(&reg), "C:/work/early");
        reg.report_dir("a", old, "C:/work/old");
        assert_eq!(dir(&reg), "C:/work/early");
    }

    /// The shell panel's shell follows its reports before it is a tab, and the row it is adopted as keeps them. A report
    /// sent before the registry knew the shell is read from the shell under the registry's lock, so none falls between.
    #[test]
    fn the_shell_panels_shell_follows_its_reports_and_its_row_keeps_them() {
        let reg = Registry::new();
        reg.open_panel("p", relaunch("Shell"), "C:/work".into(), 0, || {
            Some("C:/work/early".into())
        });
        assert_eq!(reg.current_dir("p").as_deref(), Some("C:/work/early"));
        reg.report_dir("p", 0, "C:/work/src");
        assert_eq!(reg.current_dir("p").as_deref(), Some("C:/work/src"));
        reg.adopt("p", relaunch("Shell"), "C:/work".into(), 0, || {
            Some("C:/work/stale".into())
        });
        assert_eq!(dir(&reg), "C:/work/src");
        assert_eq!(reg.snapshot().sessions[0].subfolder, "src");
        // A shell adopted with no panel entry starts where it last reported.
        reg.adopt("q", relaunch("Shell"), "C:/work".into(), 0, || Some("C:/work/q".into()));
        assert_eq!(reg.current_dir("q").as_deref(), Some("C:/work/q"));
    }

    #[test]
    fn mark_folds_into_command_state() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        assert_eq!(command(&reg), CommandState::Unknown);
        let at = |last_exit, number| CommandState::Prompt {
            last_exit,
            number: Some(number),
        };
        reg.mark("a", Mark::Finished(None), &away());
        assert_eq!(command(&reg), at(None, 1));
        reg.mark("a", Mark::PromptStart, &away());
        assert_eq!(command(&reg), at(None, 1));
        reg.mark("a", Mark::CommandStart, &away());
        assert_eq!(command(&reg), at(None, 1));
        reg.mark("a", Mark::Executed, &away());
        assert_eq!(command(&reg), CommandState::Running);
        reg.mark("a", Mark::Finished(Some(2)), &away());
        assert_eq!(command(&reg), at(Some(2), 2));
        reg.mark("a", Mark::PromptStart, &away());
        assert_eq!(command(&reg), at(Some(2), 2));
        // An empty Enter (D without a code) keeps the last code, at a new prompt.
        reg.mark("a", Mark::Finished(None), &away());
        assert_eq!(command(&reg), at(Some(2), 3));
        reg.mark("a", Mark::Executed, &away());
        reg.mark("a", Mark::Finished(Some(0)), &away());
        assert_eq!(command(&reg), at(Some(0), 4));
    }

    #[test]
    fn marks_after_exit_are_ignored() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Executed, &away());
        reg.mark_exited("a", generation_of(&reg, "a"), 1);
        reg.mark("a", Mark::Finished(Some(1)), &away());
        assert_eq!(command(&reg), CommandState::Running);
        reg.mark("missing", Mark::PromptStart, &away());
    }

    #[test]
    fn unchanged_state_does_not_broadcast() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut rx = reg.subscribe();
        reg.mark("a", Mark::PromptStart, &away());
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        // An A with no D is the prompt drawn again: a PS1 that marks itself, PowerShell's Ctrl+L.
        reg.mark("a", Mark::PromptStart, &away());
        reg.mark("a", Mark::CommandStart, &away());
        // What output brings besides, a folder report and progress, is no prompt.
        reg.mark("a", Mark::Cwd("/w".into()), &away());
        reg.mark("a", Mark::Progress(1), &away());
        assert!(!rx.has_changed().unwrap());
    }

    /// #554: an empty Enter and a Ctrl+C at the prompt each run the shell's prompt hook, which sends D without a code
    /// and then A. The state's value is the same, so the prompt's number is what tells the window: one frame each.
    #[test]
    fn a_repeated_prompt_reaches_the_window_once() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Finished(None), &away());
        reg.mark("a", Mark::PromptStart, &away());
        let mut rx = reg.subscribe();
        for _ in 0..2 {
            let before = command(&reg);
            rx.borrow_and_update();
            reg.mark("a", Mark::Finished(None), &away());
            assert!(rx.has_changed().unwrap(), "no frame for a repeated prompt");
            assert_ne!(rx.borrow_and_update().sessions[0].command, before);
            reg.mark("a", Mark::PromptStart, &away());
            assert!(!rx.has_changed().unwrap(), "a second frame for one prompt");
        }
    }

    /// #554: a command so quick that the window sees none of it running, with the code the last one had, still leaves
    /// the state changed.
    #[test]
    fn a_quick_commands_prompt_shows_in_the_state_alone() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let run = || {
            reg.mark("a", Mark::Executed, &away());
            reg.mark("a", Mark::Finished(Some(0)), &away());
            reg.mark("a", Mark::PromptStart, &away());
            command(&reg)
        };
        assert_ne!(run(), run());
    }

    /// #554: a Restart kills the old process after the row took its new generation, so the old shell's last marks can
    /// still come: they are no prompt of the new one. Its first prompt has a number no earlier one had.
    #[test]
    fn a_replaced_processs_marks_reach_no_prompt_of_the_new_one() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let old = generation_of(&reg, "a");
        let from = |generation| Reporter {
            generation: Some(generation),
            ..Reporter::from("a")
        };
        reg.mark(from(old), Mark::Finished(None), &away());
        reg.mark(from(old), Mark::PromptStart, &away());
        let before = command(&reg);
        assert!(matches!(before, CommandState::Prompt { .. }));
        let (_, new) = reg.begin_restart("a", None).unwrap();
        assert_eq!(command(&reg), CommandState::Unknown);
        let rx = reg.subscribe();
        for mark in [Mark::Executed, Mark::Finished(Some(1)), Mark::PromptStart] {
            reg.mark(from(old), mark.clone(), &away());
            assert!(!rx.has_changed().unwrap(), "a frame for the old process's {mark:?}");
            assert_eq!(command(&reg), CommandState::Unknown, "{mark:?}");
        }
        reg.mark(from(new), Mark::Finished(None), &away());
        reg.mark(from(new), Mark::PromptStart, &away());
        assert!(matches!(command(&reg), CommandState::Prompt { .. }));
        assert_ne!(command(&reg), before);
    }

    #[test]
    fn duplicate_names_stay_as_given() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("pwsh"));
        reg.reserve("b", relaunch("pwsh"));
        reg.reserve("c", relaunch("Codex"));
        let names: Vec<String> = reg.snapshot().sessions.into_iter().map(|s| s.name).collect();
        assert_eq!(names, vec!["pwsh", "pwsh", "Codex"]);
    }

    #[test]
    fn close_then_take_closed_reopens_with_stored_name() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("Claude Code"));
        reg.rename("a", "api");
        let spec = reg.close("a").unwrap();
        assert_eq!(spec.name, "api");
        assert!(reg.close("a").is_none());
        let again = reg.take_closed(None).unwrap();
        assert_eq!(again.name, "api");
        assert!(reg.snapshot().closed.is_empty());
        assert!(reg.take_closed(None).is_none());
    }

    #[test]
    fn peek_closed_leaves_the_entry_in_place() {
        let reg = Registry::new();
        for id in ["a", "b"] {
            reg.reserve(id, relaunch(id));
            reg.close(id);
        }
        let (id, spec) = reg.peek_closed(None).unwrap();
        assert_eq!((id.as_str(), spec.name.as_str()), ("b", "b"));
        let (id, _) = reg.peek_closed(Some("a")).unwrap();
        assert_eq!(id, "a");
        assert!(reg.peek_closed(Some("zzz")).is_none());
        assert_eq!(reg.snapshot().closed.len(), 2);
    }

    #[test]
    fn is_open_follows_reserve_close_and_release() {
        let reg = Registry::new();
        assert!(!reg.is_open("a"));
        reg.reserve("a", relaunch("a"));
        assert!(reg.is_open("a"));
        reg.close("a");
        assert!(!reg.is_open("a"));
        reg.reserve("b", relaunch("b"));
        reg.release("b");
        assert!(!reg.is_open("b"));
    }

    #[test]
    fn take_closed_by_id_and_clear() {
        let reg = Registry::new();
        for id in ["a", "b", "c"] {
            reg.reserve(id, relaunch(id));
            reg.close(id);
        }
        assert_eq!(reg.take_closed(Some("b")).unwrap().name, "b");
        assert!(reg.take_closed(Some("b")).is_none());
        let ids: Vec<String> = reg.snapshot().closed.into_iter().map(|s| s.tab_id).collect();
        assert_eq!(ids, vec!["c", "a"]);
        reg.reserve("d", relaunch("d"));
        reg.clear();
        let snap = reg.snapshot();
        assert!(snap.sessions.is_empty() && snap.closed.is_empty());
    }

    fn saved(id: &str, name: &str) -> SavedTab {
        SavedTab {
            tab_id: id.into(),
            name: name.into(),
            agent: Some("claude".into()),
            profile_id: "pwsh".into(),
            cwd: "C:/work".into(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: None,
            named: None,
            terminal_background: None,
        }
    }

    fn seed(reg: &Registry, tabs: &[SavedTab]) {
        reg.seed_ended(
            tabs,
            |t| Relaunch {
                elevated: false,
                profile_id: t.profile_id.clone(),
                agent: t.agent.clone(),
                cwd: t.cwd.clone(),
                mode: t.mode,
                name: t.name.clone(),
                preset: None,
            },
            |_| "PowerShell 7".into(),
        );
    }

    #[test]
    fn snapshot_carries_mode() {
        let reg = Registry::new();
        reg.reserve(
            "t1",
            Relaunch {
                agent: Some("claude".into()),
                mode: Some(SessionMode::Plan),
                ..relaunch("Claude")
            },
        );
        assert_eq!(reg.snapshot().sessions[0].mode, Some(SessionMode::Plan));
        assert_eq!(reg.saved_tabs()[0].mode, Some(SessionMode::Plan));
    }

    /// #503, stackade-reviewer's round 2: finding a restored tab's project may wait for WSL's list of distros (a
    /// worktree whose `gitdir:` names a distro, on a cold start), so it runs before the registry's lock is taken, and
    /// each row gets its own tab's project, with its subfolder read against it.
    #[test]
    fn a_restored_tabs_project_is_found_outside_the_lock() {
        let reg = Registry::new();
        let mut deep = saved("b", "Beta");
        deep.cwd = r"C:\repo\app".into();
        deep.current_dir = Some(r"C:\repo\app\src".into());
        let asked = std::cell::RefCell::new(Vec::new());
        let again = reg.seed_rows(
            &[saved("a", "Alpha"), deep],
            |t| Relaunch {
                elevated: false,
                profile_id: t.profile_id.clone(),
                agent: t.agent.clone(),
                cwd: t.cwd.clone(),
                mode: t.mode,
                name: t.name.clone(),
                preset: None,
            },
            |_| "PowerShell 7".into(),
            |_| None,
            |cwd| {
                assert!(
                    reg.state.try_lock().is_ok(),
                    "the lock is held while {cwd}'s project is found"
                );
                asked.borrow_mut().push(cwd.to_string());
                // `C:\repo\app`'s pointer needed a list WSL had not given yet.
                (cwd.into(), cwd == r"C:\repo\app")
            },
        );
        assert_eq!(*asked.borrow(), ["C:/work", r"C:\repo\app"]);
        assert_eq!(again, [("b".to_string(), r"C:\repo\app".to_string())]);
        let projects = |reg: &Registry| -> Vec<(String, String)> {
            let rows = reg.snapshot().sessions;
            rows.into_iter().map(|s| (s.project, s.subfolder)).collect()
        };
        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(projects(&reg), [pair("C:/work", ""), pair(r"C:\repo\app", "src")]);

        // Once WSL has answered, the tab's project is found again, outside the lock, and the change is broadcast.
        let mut events = reg.subscribe();
        events.mark_unchanged();
        reg.refind_projects(again, |cwd| {
            assert!(
                reg.state.try_lock().is_ok(),
                "the lock is held while {cwd}'s project is found again"
            );
            r"C:\repo".into()
        });
        assert!(events.has_changed().unwrap());
        assert_eq!(projects(&reg), [pair("C:/work", ""), pair(r"C:\repo", r"app\src")]);
        // A tab no longer launched there, or gone, is left alone.
        reg.found_project("b", r"C:\elsewhere", "C:/other".into());
        reg.found_project("gone", r"C:\repo\app", "C:/other".into());
        assert_eq!(projects(&reg), [pair("C:/work", ""), pair(r"C:\repo", r"app\src")]);
    }

    /// #503, stackade-reviewer's round 3: a new tab's project, which may wait for WSL's list of distros, is found
    /// before the registry's lock is taken. The fake WSL checks the lock while it is asked.
    #[test]
    fn a_new_tabs_project_is_found_outside_the_lock() {
        use std::sync::{Arc, Mutex};
        static UNDER_TEST: Mutex<Option<Arc<Registry>>> = Mutex::new(None);
        static ASKED_FROM: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
        fn fetch(_: std::time::Duration) -> crate::server::files::Listing {
            let reg = UNDER_TEST.lock().unwrap().clone().unwrap();
            assert!(reg.state.try_lock().is_ok(), "WSL was asked under the registry's lock");
            ASKED_FROM.lock().unwrap().push(std::thread::current().id());
            Some(Vec::new())
        }
        let dir = tempfile::tempdir().unwrap();
        let cwd = crate::projects::wsl_worktree_for_tests(dir.path())
            .to_string_lossy()
            .into_owned();
        let reg = Arc::new(Registry::new());
        *UNDER_TEST.lock().unwrap() = Some(reg.clone());
        crate::server::files::fake_wsl::with(fetch, || {
            reg.reserve(
                "t",
                Relaunch {
                    cwd: cwd.clone(),
                    ..relaunch("T")
                },
            )
        });
        let here = std::thread::current().id();
        assert_eq!(*ASKED_FROM.lock().unwrap(), [here], "a cold start waits for WSL once");
        assert_eq!(reg.snapshot().sessions[0].project, cwd);
    }

    /// #503, stackade-reviewer's round 3: restore never waits for WSL. A saved tab whose `gitdir:` names a distro, on a
    /// cold start, keeps its folder as its project for now and is given back to be found again; WSL is asked beside
    /// restore, never by it. The fake WSL answers with no distro, so no share is read.
    #[test]
    fn restore_never_waits_for_wsl() {
        use std::sync::Mutex;
        static ASKED_FROM: Mutex<Vec<std::thread::ThreadId>> = Mutex::new(Vec::new());
        fn fetch(_: std::time::Duration) -> crate::server::files::Listing {
            ASKED_FROM.lock().unwrap().push(std::thread::current().id());
            Some(Vec::new())
        }
        let dir = tempfile::tempdir().unwrap();
        let cwd = crate::projects::wsl_worktree_for_tests(dir.path())
            .to_string_lossy()
            .into_owned();
        let mut tab = saved("w", "Worktree");
        tab.cwd = cwd.clone();
        let reg = Registry::new();
        let again = crate::server::files::fake_wsl::with(fetch, || {
            reg.seed_ended_with_own(
                &[tab],
                |t| Relaunch {
                    cwd: t.cwd.clone(),
                    ..relaunch("Worktree")
                },
                |_| "PowerShell 7".into(),
                |_| None,
            )
        });
        let here = std::thread::current().id();
        assert!(!ASKED_FROM.lock().unwrap().contains(&here), "restore waited for WSL");
        assert_eq!(again, [("w".to_string(), cwd.clone())]);
        assert_eq!(reg.snapshot().sessions[0].project, cwd);
    }

    #[test]
    fn seed_ended_keeps_order_and_tab_ids() {
        let reg = Registry::new();
        seed(&reg, &[saved("b", "Beta"), saved("a", "Alpha")]);
        let snap = reg.snapshot();
        let rows: Vec<_> = snap
            .sessions
            .iter()
            .map(|s| (s.tab_id.as_str(), s.name.as_str()))
            .collect();
        assert_eq!(rows, vec![("b", "Beta"), ("a", "Alpha")]);
        for row in &snap.sessions {
            assert_eq!(row.state, SessionState::Ended);
            assert_eq!(row.command, CommandState::Unknown);
            assert_eq!(row.agent.as_deref(), Some("claude"));
            assert_eq!((row.profile_id.as_str(), row.cwd.as_str()), ("pwsh", "C:/work"));
        }
        reg.reserve("c", relaunch("C"));
        assert_eq!(
            reg.saved_tabs().iter().map(|t| t.tab_id.as_str()).collect::<Vec<_>>(),
            vec!["b", "a", "c"]
        );
    }

    /// A restored tab shows the harness saved with it (null: only its shell ran), or for a layout.json from before the
    /// harness was saved, the one it was launched as. Its name follows the harness unless someone chose it; an older
    /// layout's name counts as chosen unless it is the one StackADE gives.
    #[test]
    fn a_restored_tab_shows_its_saved_harness_and_knows_who_named_it() {
        let reg = Registry::new();
        let tab = |id: &str, name: &str, harness: Option<Option<&str>>, named: Option<bool>| SavedTab {
            harness: harness.map(|h| h.map(Into::into)),
            named,
            ..saved(id, name)
        };
        seed(
            &reg,
            &[
                tab("ran", "Codex", Some(Some("codex")), Some(false)),
                tab("shell", "PowerShell 7", Some(None), Some(false)),
                tab("old", "Claude Code", None, None),
                tab("old-named", "billing", None, None),
                tab("chosen", "Codex", Some(Some("codex")), Some(true)),
            ],
        );
        assert_eq!(harness(&reg, "ran"), (Some("codex".into()), "Codex".into()));
        assert_eq!(harness(&reg, "shell"), (None, "PowerShell 7".into()));
        assert_eq!(harness(&reg, "old"), (Some("claude".into()), "Claude Code".into()));
        assert!(!reg.name_kept("ran") && !reg.name_kept("shell") && !reg.name_kept("old"));
        assert!(reg.name_kept("old-named") && reg.name_kept("chosen"));
        let kept: Vec<_> = reg.saved_tabs().into_iter().map(|t| (t.harness, t.named)).collect();
        assert_eq!(
            kept,
            vec![
                (Some(Some("codex".into())), Some(false)),
                (Some(None), Some(false)),
                (Some(Some("claude".into())), Some(false)),
                (Some(Some("claude".into())), Some(true)),
                (Some(Some("codex".into())), Some(true)),
            ]
        );
        // Resumed, a tab StackADE named follows what runs in it: its launched harness, under its name.
        let (_, _, generation) = reg.begin_resume("shell").unwrap();
        assert_eq!(
            harness(&reg, "shell"),
            (None, "PowerShell 7".into()),
            "kept until it starts"
        );
        reg.process_started("shell", generation);
        assert_eq!(harness(&reg, "shell"), (Some("claude".into()), "Claude Code".into()));
        let (_, _, generation) = reg.begin_resume("old-named").unwrap();
        reg.process_started("old-named", generation);
        assert_eq!(row(&reg, "old-named").name, "billing");
    }

    #[test]
    fn saved_tabs_lists_open_entries_of_any_state_in_order() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        reg.reserve("c", relaunch("C"));
        reg.mark_exited("b", generation_of(&reg, "b"), 1);
        reg.close("c");
        reg.reorder(&["b".into(), "a".into()]);
        let tabs = reg.saved_tabs();
        assert_eq!(
            tabs.iter().map(|t| t.tab_id.as_str()).collect::<Vec<_>>(),
            vec!["b", "a"]
        );
        assert_eq!((tabs[0].name.as_str(), tabs[0].cwd.as_str()), ("B", "C:/work"));
    }

    fn running(program: &str) -> Option<Foreground> {
        Some(Foreground {
            program: program.into(),
            command_line: None,
            agent: None,
        })
    }

    fn foreground(reg: &Registry, tab_id: &str) -> Option<Foreground> {
        let snap = reg.snapshot();
        snap.sessions
            .iter()
            .find(|s| s.tab_id == tab_id)
            .unwrap()
            .foreground
            .clone()
    }

    #[test]
    fn set_foreground_applies_to_a_running_shell_row() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.set_foreground("a", generation_of(&reg, "a"), running("docker"));
        assert_eq!(foreground(&reg, "a"), running("docker"));
        reg.set_foreground("a", generation_of(&reg, "a"), None);
        assert_eq!(foreground(&reg, "a"), None);
    }

    #[test]
    fn set_foreground_is_ignored_for_an_agent_an_exited_row_a_paused_row_and_a_stale_generation() {
        let reg = Registry::new();
        reg.reserve(
            "agent",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch("Claude")
            },
        );
        reg.set_foreground("agent", generation_of(&reg, "agent"), running("docker"));
        assert_eq!(foreground(&reg, "agent"), None);

        reg.reserve("exited", relaunch("E"));
        let generation = generation_of(&reg, "exited");
        reg.mark_exited("exited", generation, 0);
        reg.set_foreground("exited", generation, running("docker"));
        assert_eq!(foreground(&reg, "exited"), None);

        reg.reserve("paused", relaunch("P"));
        let generation = generation_of(&reg, "paused");
        reg.set_foreground("paused", generation, running("docker"));
        reg.set_paused("paused", generation, true);
        reg.set_foreground("paused", generation, None);
        assert_eq!(foreground(&reg, "paused"), running("docker"));

        reg.reserve("stale", relaunch("S"));
        let generation = generation_of(&reg, "stale");
        reg.set_foreground("stale", generation + 1, running("docker"));
        assert_eq!(foreground(&reg, "stale"), None);
        reg.set_foreground("nope", generation, running("docker"));
    }

    #[test]
    fn a_row_at_its_prompt_refuses_a_foreground() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        reg.mark("a", Mark::Executed, &away());
        reg.set_foreground("a", generation, running("git"));
        assert_eq!(foreground(&reg, "a"), running("git"));
        // The command finished while the reading was on its way: it must not land after the D mark.
        reg.mark("a", Mark::Finished(Some(0)), &away());
        assert_eq!(foreground(&reg, "a"), None);
        reg.set_foreground("a", generation, running("notepad"));
        assert_eq!(foreground(&reg, "a"), None);
        // A new command shows its program again.
        reg.mark("a", Mark::Executed, &away());
        reg.set_foreground("a", generation, running("notepad"));
        assert_eq!(foreground(&reg, "a"), running("notepad"));
    }

    #[test]
    fn set_foreground_broadcasts_only_on_a_change() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_foreground("a", generation, None);
        assert!(!rx.has_changed().unwrap());
        reg.set_foreground("a", generation, running("docker"));
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        reg.set_foreground("a", generation, running("docker"));
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn the_end_of_a_command_or_the_prompt_clears_the_foreground() {
        for mark in [Mark::Finished(Some(0)), Mark::Finished(None), Mark::PromptStart] {
            let reg = Registry::new();
            reg.reserve("a", relaunch("A"));
            reg.mark("a", Mark::Executed, &away());
            reg.set_foreground("a", generation_of(&reg, "a"), running("docker"));
            // Marks that do not end the command leave it.
            reg.mark("a", Mark::CommandStart, &away());
            assert_eq!(foreground(&reg, "a"), running("docker"));
            let mut rx = reg.subscribe();
            rx.borrow_and_update();
            reg.mark("a", mark, &away());
            assert_eq!(foreground(&reg, "a"), None);
            assert!(rx.has_changed().unwrap());
        }
    }

    #[test]
    fn exit_restart_resume_and_close_clear_the_foreground() {
        let reg = Registry::new();
        for id in ["exit", "restart", "resume", "close"] {
            reg.reserve(id, relaunch(id));
            reg.set_foreground(id, generation_of(&reg, id), running("docker"));
        }
        reg.mark_exited("exit", generation_of(&reg, "exit"), 0);
        assert_eq!(foreground(&reg, "exit"), None);

        reg.begin_restart("restart", SessionMode::Plan).unwrap();
        assert_eq!(foreground(&reg, "restart"), None);

        // A shell that exited without clearing, as a race could leave it, still resumes clean.
        reg.mark_exited("resume", generation_of(&reg, "resume"), 0);
        reg.begin_resume("resume").unwrap();
        assert_eq!(foreground(&reg, "resume"), None);

        reg.close("close");
        assert_eq!(reg.snapshot().closed[0].foreground, None);
    }

    fn hook_agent(reg: &Registry, tab_id: &str) -> Option<String> {
        foreground(reg, tab_id).and_then(|f| f.agent)
    }

    /// The owner's ruling on #422 (2026-12-09): a name a hook gave a tab the watcher reads, before the watcher's first
    /// reading, holds when that reading finds the shell started `bun`, `bunx`, `deno` or `node` and names no agent, as it holds on
    /// any later reading of the same program. Another program the first reading finds still takes it: a crashed harness's
    /// place. Each shell reports its commands: where one doesn't, no hook names the harness (#478).
    #[test]
    fn a_hooks_name_holds_when_the_watchers_first_reading_finds_a_runtime() {
        let started = |program: &str| Started::Program(program.into());
        // `bunx` too, by the same ruling (#442): Windows shows it as its own process (`Links\bunx.exe`).
        for runtime in ["bun", "deno", "node", "bun.exe", "bunx", "bunx.exe"] {
            let reg = Registry::new();
            reg.reserve("a", relaunch("A"));
            reg.mark("a", Mark::Executed, &away());
            let generation = generation_of(&reg, "a");
            let report = HarnessReport::Running {
                agent: "claude",
                session_id: Some("s1"),
                dir: None,
            };
            assert!(reg.report_watched_harness("a", report));
            reg.set_read_foreground("a", generation, running(runtime), started(runtime));
            let first = hook_agent(&reg, "a");
            reg.set_read_foreground("a", generation, running("git"), started(runtime));
            let below = hook_agent(&reg, "a");
            reg.set_read_foreground("a", generation, running("python"), started("python"));
            let other = hook_agent(&reg, "a");
            assert_eq!(first.as_deref(), Some("claude"), "{runtime}");
            assert_eq!(below.as_deref(), Some("claude"), "{runtime}");
            assert_eq!(other, None, "{runtime}");
        }
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Executed, &away());
        let generation = generation_of(&reg, "a");
        let report = HarnessReport::Running {
            agent: "claude",
            session_id: Some("s1"),
            dir: None,
        };
        assert!(reg.report_watched_harness("a", report));
        reg.set_read_foreground("a", generation, running("python"), started("python"));
        assert_eq!(hook_agent(&reg, "a"), None);
        // Only the first reading: once it read nothing, or one runtime, another runtime is another program.
        for (first, then) in [
            (None, "bun"),
            (Some("bun"), "node"),
            (Some("bunx"), "bun"),
            (Some("bunx"), "node"),
            (Some("bun"), "bunx"),
        ] {
            let reg = Registry::new();
            reg.reserve("a", relaunch("A"));
            reg.mark("a", Mark::Executed, &away());
            let generation = generation_of(&reg, "a");
            let report = HarnessReport::Running {
                agent: "claude",
                session_id: Some("s1"),
                dir: None,
            };
            assert!(reg.report_watched_harness("a", report));
            let over = first.map_or(Started::Nothing, started);
            reg.set_read_foreground("a", generation, first.and_then(running), over);
            let kept = hook_agent(&reg, "a");
            reg.set_read_foreground("a", generation, running(then), started(then));
            assert_eq!(kept.as_deref(), Some("claude"), "{first:?}");
            assert_eq!(hook_agent(&reg, "a"), None, "{first:?} then {then}");
        }
    }

    /// #478, the owner's rule 2 of 2026-12-10: on a tab the watcher reads, a hook names its harness only where it can
    /// tell that harness is in front: not over another program the watcher read in front, even from the typed line, nor
    /// over nothing in front. A reading of the harness's own program from the typed line (the chain unread) is no other
    /// program, and `wsl.exe` hides its harness from the watcher, so a hook names it there.
    #[test]
    fn a_hook_names_its_harness_on_a_watched_tab_only_where_it_can_tell_it_is_in_front() {
        let typed = |program: &str| {
            Some(Foreground {
                program: program.into(),
                command_line: Some(format!("{program} x")),
                agent: None,
            })
        };
        let cases: [(&str, Option<Foreground>, Started, bool); 5] = [
            ("node read", running("node"), Started::Program("node".into()), false),
            ("nothing read", None, Started::Nothing, false),
            ("npm from the typed line", typed("npm"), Started::Unread, false),
            ("claude from the typed line", typed("claude"), Started::Unread, true),
            ("wsl read", running("wsl"), Started::Program("wsl.exe".into()), true),
        ];
        for (case, foreground, started, names) in cases {
            let reg = Registry::new();
            reg.reserve("a", relaunch("A"));
            reg.mark("a", Mark::Executed, &away());
            reg.set_read_foreground("a", generation_of(&reg, "a"), foreground, started);
            let report = HarnessReport::Running {
                agent: "claude",
                session_id: Some("s1"),
                dir: None,
            };
            reg.report_watched_harness("a", report);
            assert_eq!(hook_agent(&reg, "a").is_some(), names, "{case}");
            assert_eq!(reg.effective_agent("a").is_some(), names, "{case}");
        }
    }

    #[test]
    fn a_hook_marks_a_running_shell_row() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        assert!(reg.mark_hook_agent("a", "claude", None));
        assert!(rx.has_changed().unwrap());
        assert_eq!(
            foreground(&reg, "a"),
            Some(Foreground {
                program: "claude".into(),
                command_line: None,
                agent: Some("claude".into()),
            })
        );
        assert_eq!(reg.effective_agent("a").as_deref(), Some("claude"));
        assert!(reg.runs_agent("a"));
        // The same hook again changes nothing and broadcasts nothing.
        rx.borrow_and_update();
        assert!(!reg.mark_hook_agent("a", "claude", None));
        assert!(!rx.has_changed().unwrap());
        // A running command does not refuse it, and the other adapters get their program names.
        reg.mark("a", Mark::Executed, &away());
        reg.clear_hook_agent("a", "claude", None);
        assert!(reg.mark_hook_agent("a", "antigravity", None));
        assert_eq!(foreground(&reg, "a").unwrap().program, "agy");
        reg.clear_hook_agent("a", "antigravity", None);
        assert!(reg.mark_hook_agent("a", "codex", None));
        assert_eq!(foreground(&reg, "a").unwrap().program, "codex");
        // An agent the core has no hooks for is no mark.
        reg.clear_hook_agent("a", "codex", None);
        assert!(!reg.mark_hook_agent("a", "grok", None));
        assert!(!reg.mark_hook_agent("nope", "claude", None));
    }

    #[test]
    fn a_hook_mark_is_refused_at_the_prompt_for_a_launched_agent_and_for_a_paused_row() {
        let reg = Registry::new();
        // At the prompt: a hook that arrives after the agent exited must not mark the row again.
        // The shell reports its commands (it sent an Executed mark), so its prompt really means nothing runs.
        reg.reserve("prompt", relaunch("P"));
        reg.mark("prompt", Mark::Executed, &away());
        reg.mark("prompt", Mark::PromptStart, &away());
        assert!(!reg.mark_hook_agent("prompt", "claude", None));
        assert_eq!(foreground(&reg, "prompt"), None);
        // A command running again lifts the refusal.
        reg.mark("prompt", Mark::Executed, &away());
        assert!(reg.mark_hook_agent("prompt", "claude", None));
        // A row launched as an agent keeps what it was launched as.
        let mut launched = relaunch("L");
        launched.agent = Some("claude".into());
        reg.reserve("launched", launched);
        assert!(!reg.mark_hook_agent("launched", "codex", None));
        assert_eq!(foreground(&reg, "launched"), None);
        // A paused row keeps what it showed.
        reg.reserve("paused", relaunch("Z"));
        reg.set_paused("paused", generation_of(&reg, "paused"), true);
        assert!(!reg.mark_hook_agent("paused", "claude", None));
        // An exited row.
        reg.reserve("exited", relaunch("E"));
        reg.mark_exited("exited", generation_of(&reg, "exited"), 0);
        assert!(!reg.mark_hook_agent("exited", "claude", None));
    }

    #[test]
    fn a_hook_mark_is_taken_at_the_prompt_when_the_shell_never_reports_a_command() {
        // A shell that skips the DEBUG trap (starship, bash-preexec, atuin) sends no Executed mark: its state stays
        // Prompt while the agent runs, and that must not refuse every mark.
        let reg = Registry::new();
        reg.reserve("quiet", relaunch("Q"));
        reg.mark("quiet", Mark::PromptStart, &away());
        assert!(reg.mark_hook_agent("quiet", "claude", None));
        assert_eq!(hook_agent(&reg, "quiet").as_deref(), Some("claude"));
        // A new process starts blank, and an Executed seen by the old one counts for nothing.
        reg.mark("quiet", Mark::Executed, &away());
        reg.begin_restart("quiet", SessionMode::Plan).unwrap();
        reg.mark("quiet", Mark::PromptStart, &away());
        assert!(reg.mark_hook_agent("quiet", "claude", None));
        reg.clear_hook_agent("quiet", "claude", None);
        reg.mark("quiet", Mark::Executed, &away());
        reg.mark("quiet", Mark::PromptStart, &away());
        assert!(!reg.mark_hook_agent("quiet", "claude", None));
        // A Resume starts a new process too.
        reg.mark_exited("quiet", generation_of(&reg, "quiet"), 0);
        reg.begin_resume("quiet").unwrap();
        reg.mark("quiet", Mark::PromptStart, &away());
        assert!(reg.mark_hook_agent("quiet", "claude", None));
    }

    #[test]
    fn a_hook_mark_of_an_ended_session_is_refused() {
        // A tab with no prompt marks at all: after SessionEnd a status line can still post with the same session.
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        assert!(reg.mark_hook_agent("a", "claude", Some("s1")));
        assert!(reg.clear_hook_agent("a", "claude", Some("s1")));
        assert!(!reg.mark_hook_agent("a", "claude", Some("s1")));
        assert_eq!(foreground(&reg, "a"), None);
        // A new session marks the row, and a hook that names none is not the ended one.
        assert!(reg.mark_hook_agent("a", "claude", Some("s2")));
        reg.clear_hook_agent("a", "claude", Some("s2"));
        assert!(!reg.mark_hook_agent("a", "claude", Some("s2")));
        assert!(reg.mark_hook_agent("a", "claude", None));
        // A new process forgets it.
        reg.clear_hook_agent("a", "claude", Some("s3"));
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert!(reg.mark_hook_agent("a", "claude", Some("s3")));
    }

    /// #478: a session whose hook was refused at the shell's trusted prompt runs behind the shell: in a WSL tab too, its
    /// hooks name nothing in a later command, while a new session's do. A new process forgets it.
    #[test]
    fn a_session_refused_at_the_prompt_names_nothing_in_a_later_command() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Executed, &away());
        reg.mark("a", Mark::PromptStart, &away());
        assert!(!reg.mark_hook_agent("a", "claude", Some("bg")));
        reg.mark("a", Mark::Executed, &away());
        assert!(!reg.mark_hook_agent("a", "claude", Some("bg")));
        assert_eq!(foreground(&reg, "a"), None);
        assert!(reg.mark_hook_agent("a", "claude", Some("s2")));
        reg.clear_hook_agent("a", "claude", Some("s2"));
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        reg.mark("a", Mark::Executed, &away());
        assert!(reg.mark_hook_agent("a", "claude", Some("bg")));
    }

    #[test]
    fn a_hook_mark_does_not_replace_another_agent() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let grok = Some(Foreground {
            program: "grok".into(),
            command_line: None,
            agent: Some("grok".into()),
        });
        reg.set_foreground("a", generation_of(&reg, "a"), grok.clone());
        assert!(!reg.mark_hook_agent("a", "claude", None));
        assert_eq!(foreground(&reg, "a"), grok);
        // A hook-marked agent is not replaced by another agent's hook either.
        reg.reserve("b", relaunch("B"));
        assert!(reg.mark_hook_agent("b", "claude", None));
        assert!(!reg.mark_hook_agent("b", "codex", None));
        assert_eq!(hook_agent(&reg, "b").as_deref(), Some("claude"));
        // A program with no agent (a watcher reading) is replaced.
        reg.reserve("c", relaunch("C"));
        reg.set_foreground("c", generation_of(&reg, "c"), running("wsl"));
        assert!(reg.mark_hook_agent("c", "claude", None));
        assert_eq!(hook_agent(&reg, "c").as_deref(), Some("claude"));
    }

    #[test]
    fn the_watcher_leaves_a_hook_mark_alone() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark_hook_agent("a", "claude", None);
        let marked = foreground(&reg, "a");
        let generation = generation_of(&reg, "a");
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_foreground("a", generation, None);
        reg.set_foreground("a", generation, running("docker"));
        assert_eq!(foreground(&reg, "a"), marked);
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn the_prompt_mark_clears_a_hook_mark() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Executed, &away());
        reg.mark_hook_agent("a", "claude", None);
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        reg.mark("a", Mark::PromptStart, &away());
        assert_eq!(foreground(&reg, "a"), None);
        // The status the agent reported goes with it: a shell row is a plain shell again.
        assert_eq!(reg.row("a").unwrap().live, None);
        // The watcher has the say again.
        let generation = generation_of(&reg, "a");
        reg.mark("a", Mark::Executed, &away());
        reg.set_foreground("a", generation, running("docker"));
        assert_eq!(foreground(&reg, "a"), running("docker"));
        reg.set_foreground("a", generation, None);
        assert_eq!(foreground(&reg, "a"), None);
    }

    #[test]
    fn restart_clears_a_hook_mark() {
        let reg = Registry::new();
        for id in ["restart", "resume", "exit", "close"] {
            reg.reserve(id, relaunch(id));
            assert!(reg.mark_hook_agent(id, "claude", None));
        }
        reg.begin_restart("restart", SessionMode::Plan).unwrap();
        reg.mark_exited("resume", generation_of(&reg, "resume"), 0);
        reg.begin_resume("resume").unwrap();
        reg.mark_exited("exit", generation_of(&reg, "exit"), 0);
        reg.close("close");
        for id in ["restart", "resume", "exit"] {
            assert_eq!(foreground(&reg, id), None, "{id}");
        }
        assert_eq!(reg.snapshot().closed[0].foreground, None);
        // The flag went too: the watcher applies to the new process, and a hook marks it again.
        let generation = generation_of(&reg, "restart");
        reg.set_foreground("restart", generation, running("docker"));
        assert_eq!(foreground(&reg, "restart"), running("docker"));
        reg.set_foreground("restart", generation, None);
        assert!(reg.mark_hook_agent("restart", "claude", None));
    }

    #[test]
    fn clear_hook_agent_clears_only_its_own_agent() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark_hook_agent("a", "claude", None);
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        assert!(!reg.clear_hook_agent("a", "codex", None));
        assert_eq!(hook_agent(&reg, "a").as_deref(), Some("claude"));
        assert!(reg.clear_hook_agent("a", "claude", None));
        assert_eq!(foreground(&reg, "a"), None);
        assert_eq!(reg.row("a").unwrap().live, None);
        assert!(!reg.clear_hook_agent("a", "claude", None));
        // A foreground the watcher set is not the hooks' to clear.
        reg.reserve("w", relaunch("W"));
        let watched = Some(Foreground {
            program: "claude".into(),
            command_line: Some("claude".into()),
            agent: Some("claude".into()),
        });
        reg.set_foreground("w", generation_of(&reg, "w"), watched.clone());
        assert!(!reg.clear_hook_agent("w", "claude", None));
        assert_eq!(foreground(&reg, "w"), watched);
    }

    #[test]
    fn clearing_a_hook_mark_keeps_the_rows_ports() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        reg.set_listening("a", generation, &[3000]);
        reg.set_listening("a", generation, &[3000]);
        assert_eq!(reg.row("a").unwrap().ports.len(), 1);
        reg.mark_hook_agent("a", "claude", None);
        reg.clear_hook_agent("a", "claude", None);
        assert_eq!(reg.row("a").unwrap().ports.len(), 1);
    }

    #[test]
    fn foreground_candidates_are_running_unpaused_shell_rows() {
        let reg = Registry::new();
        reg.reserve("shell", relaunch("A"));
        reg.reserve(
            "agent",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch("B")
            },
        );
        reg.reserve("paused", relaunch("C"));
        reg.reserve("exited", relaunch("D"));
        reg.set_paused("paused", generation_of(&reg, "paused"), true);
        reg.mark_exited("exited", generation_of(&reg, "exited"), 0);
        reg.set_foreground("shell", generation_of(&reg, "shell"), running("docker"));
        let ids: Vec<_> = reg
            .foreground_candidates()
            .into_iter()
            .map(|(id, _, has)| (id, has))
            .collect();
        assert_eq!(ids, vec![("shell".to_string(), true)]);
    }

    #[test]
    fn a_launched_agent_gives_way_to_the_agent_that_took_its_place() {
        let reg = Registry::new();
        let launched = |agent: &str| Relaunch {
            agent: Some(agent.into()),
            ..relaunch("A")
        };
        reg.reserve("agent", launched("claude"));
        reg.reserve("shell", relaunch("B"));
        let generation = generation_of(&reg, "agent");
        // Only a Running row launched as an agent is read by the watcher for this.
        let candidates = reg.launched_candidates();
        assert_eq!(
            candidates,
            vec![("agent".to_string(), generation, "claude".to_string())]
        );

        assert_eq!(
            reg.effective_agent("agent").as_deref(),
            Some("claude"),
            "no sighting yet"
        );
        reg.set_displacing_agent("agent", generation, Some("grok".into()));
        assert_eq!(reg.effective_agent("agent").as_deref(), Some("grok"));
        // The row itself still says what it was launched as.
        assert_eq!(row(&reg, "agent").agent.as_deref(), Some("claude"));
        // An old process's reading, a plain shell row and the launched agent itself change nothing.
        reg.set_displacing_agent("agent", generation + 1, None);
        assert_eq!(reg.effective_agent("agent").as_deref(), Some("grok"));
        reg.set_displacing_agent("shell", generation_of(&reg, "shell"), Some("grok".into()));
        assert_eq!(reg.effective_agent("shell"), None);
        reg.set_displacing_agent("agent", generation, Some("claude".into()));
        assert_eq!(reg.effective_agent("agent").as_deref(), Some("claude"));
        // A tab that stops keeps what ran in it then; a restart forgets it once its process has started.
        reg.set_displacing_agent("agent", generation, Some("grok".into()));
        reg.mark_exited("agent", generation, 0);
        assert_eq!(reg.effective_agent("agent").as_deref(), Some("grok"));
        let (_, restarted) = reg.begin_restart("agent", SessionMode::Plan).unwrap();
        reg.process_started("agent", restarted);
        assert_eq!(reg.effective_agent("agent").as_deref(), Some("claude"));
    }

    #[test]
    fn a_launched_harness_that_left_its_shell_reads_as_exited_until_a_new_process() {
        let reg = Registry::new();
        reg.reserve(
            "agent",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch("A")
            },
        );
        reg.reserve("shell", relaunch("B"));
        let generation = generation_of(&reg, "agent");
        assert_eq!(reg.harness_running("agent"), Some(true), "just launched");
        assert_eq!(reg.harness_running("shell"), None, "a plain shell has no harness");
        assert_eq!(reg.harness_running("nope"), None);
        // An old process's mark changes nothing.
        reg.set_harness_exited("agent", generation - 1);
        assert_eq!(reg.harness_running("agent"), Some(true));
        reg.set_harness_exited("agent", generation);
        assert_eq!(reg.harness_running("agent"), Some(false));
        // The row runs no harness now (#406), and still says what it was launched as.
        assert_eq!(row(&reg, "agent").harness, None);
        assert_eq!(row(&reg, "agent").agent.as_deref(), Some("claude"));
        // A plain shell row has no harness to end.
        reg.set_harness_exited("shell", generation_of(&reg, "shell"));
        assert_eq!(reg.harness_running("shell"), None);

        // A restart (the mode bar's change too) starts the harness again, and the old process's mark is ignored.
        let (_, restarted) = reg.begin_restart("agent", SessionMode::Plan).unwrap();
        assert_eq!(reg.harness_running("agent"), Some(true));
        reg.set_harness_exited("agent", generation);
        assert_eq!(reg.harness_running("agent"), Some(true));
        // So does a Resume of the exited tab, and an exited tab's harness runs no more.
        reg.set_harness_exited("agent", restarted);
        reg.mark_exited("agent", restarted, 0);
        assert_eq!(reg.harness_running("agent"), Some(false));
        reg.begin_resume("agent").unwrap();
        assert_eq!(reg.harness_running("agent"), Some(true));
    }

    fn harness(reg: &Registry, tab_id: &str) -> (Option<String>, String) {
        let info = row(reg, tab_id);
        (info.harness, info.name)
    }

    fn follows(shell: &str) -> Naming {
        Naming::Follows {
            shell: shell.into(),
            own: None,
        }
    }

    fn agent_named(agent: &str) -> Option<Foreground> {
        Some(Foreground {
            program: agent.into(),
            command_line: None,
            agent: Some(agent.into()),
        })
    }

    fn running_report<'a>(agent: &'a str, dir: &'a str) -> HarnessReport<'a> {
        HarnessReport::Running {
            agent,
            session_id: None,
            dir: Some(dir),
        }
    }

    /// While a harness runs in the tab, the directory it reports wins over the shell's: a shell report meanwhile is kept
    /// for when it leaves. However it leaves (its end, the watcher no longer seeing it, the launched one returning to its
    /// shell, a new process), the shell's directory applies again.
    #[test]
    fn a_running_harnesss_directory_wins_over_the_shells_until_it_leaves() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch("A"));
        reg.report_dir("a", generation, "C:/work/shell");
        // Where the watcher sees nothing (a WSL tab), the report names the harness, and its directory is the tab's.
        assert!(reg.report_harness("a", running_report("claude", "C:/work/wsl")));
        assert_eq!(row(&reg, "a").harness.as_deref(), Some("claude"));
        assert_eq!(dir(&reg), "C:/work/wsl");
        assert!(reg.clear_hook_agent("a", "claude", None));
        assert_eq!(dir(&reg), "C:/work/shell");

        // Seen by the watcher, then reporting: its directory is the tab's.
        reg.set_foreground("a", generation, agent_named("codex"));
        assert!(reg.report_harness("a", running_report("codex", "C:/work/tree")));
        assert_eq!(dir(&reg), "C:/work/tree");
        assert_eq!(row(&reg, "a").subfolder, "tree");
        // Another agent's report (a tool the harness runs) moves nothing.
        assert!(!reg.report_harness("a", running_report("claude", "C:/other")));
        assert_eq!(dir(&reg), "C:/work/tree");
        // The shell's report while the harness runs is kept for later.
        reg.report_dir("a", generation, "C:/work/shell/sub");
        assert_eq!(dir(&reg), "C:/work/tree");
        // The watcher no longer sees it: the shell's directory again.
        reg.set_foreground("a", generation, None);
        assert_eq!(dir(&reg), "C:/work/shell/sub");
        // Seen again, the old report is not its directory: only a new one is.
        reg.set_foreground("a", generation, agent_named("codex"));
        assert_eq!(dir(&reg), "C:/work/shell/sub");
        reg.report_harness("a", running_report("codex", "C:/work/tree"));
        assert_eq!(dir(&reg), "C:/work/tree");
        // Its end.
        assert!(reg.report_harness(
            "a",
            HarnessReport::Ended {
                agent: "codex",
                session_id: Some("s1")
            }
        ));
        assert_eq!(dir(&reg), "C:/work/shell/sub");
        // A late report of the ended session moves nothing.
        assert!(!reg.report_harness(
            "a",
            HarnessReport::Running {
                agent: "codex",
                session_id: Some("s1"),
                dir: Some("C:/late")
            }
        ));
        assert_eq!(dir(&reg), "C:/work/shell/sub");

        // A launched harness's own reports count while it runs, and go when it returns to its shell.
        let launched = Relaunch {
            agent: Some("claude".into()),
            ..relaunch("L")
        };
        let first = reg.reserve("l", launched);
        let dir_of = |reg: &Registry| row(reg, "l").current_dir.unwrap_or_default();
        assert!(!reg.report_harness("l", running_report("codex", "C:/other")));
        assert!(reg.report_harness("l", running_report("claude", "C:/work/wt")));
        assert_eq!(dir_of(&reg), "C:/work/wt");
        reg.set_harness_exited("l", first);
        assert_eq!(dir_of(&reg), "C:/work");
        // A new process starts where it is launched, not where the old harness worked.
        let (_, second) = reg.begin_restart("l", SessionMode::Plan).unwrap();
        reg.process_started("l", second);
        reg.report_harness("l", running_report("claude", "C:/work/wt"));
        assert_eq!(dir_of(&reg), "C:/work/wt");
        let (_, third) = reg.begin_restart("l", SessionMode::Plan).unwrap();
        assert_eq!(dir_of(&reg), "C:/work/wt", "kept until the new process starts");
        reg.process_started("l", third);
        assert_eq!(dir_of(&reg), "C:/work");
    }

    /// #410: a Resume starts its process where the plan says (a harness in its conversation's folder, a shell in its last
    /// current directory), and the tab is there from the start; its launch directory never changes. A launched
    /// harness's tab whose harness had returned to its shell starts as a shell row.
    #[test]
    fn a_resume_starts_where_it_is_told_and_a_shell_start_names_no_harness() {
        let reg = Registry::new();
        let launched = Relaunch {
            agent: Some("claude".into()),
            ..relaunch("L")
        };
        let first = reg.reserve("l", launched);
        reg.set_harness_exited("l", first);
        reg.mark_exited("l", first, 0);
        let (_, second, generation) = reg.begin_resume_starting("l", false, None).unwrap();
        assert_ne!(second, SessionState::Running);
        reg.process_started_in("l", generation, Some("C:/work/sub"));
        let resumed = row(&reg, "l");
        assert_eq!(resumed.current_dir.as_deref(), Some("C:/work/sub"));
        assert_eq!(resumed.cwd, "C:/work");
        assert_eq!(resumed.harness, None, "{resumed:?}");
        assert_eq!(reg.harness_running("l"), Some(false));
    }

    /// #410, stackade-reviewer's Minor on `ab98c3ff`: a Resume that starts the shell alone, whose shell exits before the
    /// server records its start, leaves no old harness on the row (nor in layout.json): the exit wins the race here.
    #[test]
    fn a_resumed_shell_that_exits_before_its_start_is_recorded_names_no_harness() {
        let reg = Registry::new();
        let launched = Relaunch {
            agent: Some("claude".into()),
            ..relaunch("L")
        };
        let first = reg.reserve("l", launched);
        reg.process_started("l", first);
        assert_eq!(row(&reg, "l").harness.as_deref(), Some("claude"));
        reg.mark_exited("l", first, 0);
        let (_, _, generation) = reg.begin_resume_starting("l", false, None).unwrap();
        reg.mark_exited("l", generation, 0);
        reg.process_started_in("l", generation, Some("C:/work/sub"));
        let resumed = row(&reg, "l");
        assert_eq!(resumed.harness, None, "{resumed:?}");
        // What layout.json keeps.
        assert_eq!(reg.saved_tabs()[0].harness, Some(None));
    }

    /// A tab launched as a harness runs it, under its name, until it returns to its shell; then the tab is a shell tab like
    /// any other: the watcher's reading of what its shell runs names its harness, and the row's name follows.
    #[test]
    fn a_launched_harness_that_returned_to_its_shell_leaves_a_shell_row_the_watcher_follows() {
        let reg = Registry::new();
        let launched = Relaunch {
            agent: Some("claude".into()),
            ..relaunch("Claude Code")
        };
        let generation = reg.reserve_script("a", launched, None, None, follows("PowerShell 7"), None);
        assert_eq!(harness(&reg, "a"), (Some("claude".into()), "Claude Code".into()));
        assert!(
            reg.foreground_candidates().is_empty(),
            "a launched harness is not the shell's"
        );
        let mut rx = reg.subscribe();
        rx.borrow_and_update();

        reg.set_harness_exited("a", generation);
        assert!(rx.has_changed().unwrap(), "the row changed");
        assert_eq!(harness(&reg, "a"), (None, "PowerShell 7".into()));
        assert_eq!(
            row(&reg, "a").agent.as_deref(),
            Some("claude"),
            "Restart still reads it"
        );
        assert!(reg.launched_candidates().is_empty());
        assert_eq!(reg.foreground_candidates(), vec![("a".to_string(), generation, false)]);

        // Grok typed into the shell: a recognised harness gets its mark, colour and name, and nothing else.
        reg.set_foreground("a", generation, agent_named("grok"));
        assert_eq!(harness(&reg, "a"), (Some("grok".into()), "Grok Build".into()));
        assert_eq!(reg.effective_agent("a").as_deref(), Some("grok"));
        reg.mark("a", Mark::Notify(Some("hi".into())), &away());
        assert_eq!(row(&reg, "a").attention, None, "a recognised harness gets no needs-you");
        reg.set_foreground("a", generation, None);
        assert_eq!(harness(&reg, "a"), (None, "PowerShell 7".into()));
        assert_eq!(reg.effective_agent("a"), None);
        // A plain shell's notification is attention again.
        reg.mark("a", Mark::Notify(Some("hi".into())), &away());
        assert!(row(&reg, "a").attention.is_some());

        // A hook may name its agent in the shell too, as in any shell row.
        assert!(reg.mark_hook_agent("a", "codex", None));
        assert_eq!(harness(&reg, "a"), (Some("codex".into()), "Codex".into()));

        // A Restart starts the launched harness again, once its process has started.
        let (_, restarted) = reg.begin_restart("a", SessionMode::Plan).unwrap();
        reg.process_started("a", restarted);
        assert_eq!(harness(&reg, "a"), (Some("claude".into()), "Claude Code".into()));
    }

    /// What a harness reported goes with it, however it leaves the tab: its live status (an Ended one would offer Resume
    /// on a plain shell, a Working one would make the shell look stuck), its attention, its stuck verdict and its note.
    /// Its reports that come later (a SessionEnd after the end mark) find a shell row and fold nothing.
    #[test]
    fn a_harness_takes_its_status_with_it_when_it_leaves() {
        let reg = Registry::new();
        let launched = Relaunch {
            agent: Some("claude".into()),
            ..relaunch("Claude Code")
        };
        let generation = reg.reserve_script("a", launched, None, None, follows("PowerShell 7"), None);
        // A note says why a status is missing, so it goes before the status it would drop.
        let report = |reg: &Registry| {
            reg.set_status_note("a", Some("note".into()));
            reg.update_live("a", |_| Some(live(LiveState::Working)));
            reg.agent_prompt("a", true);
            reg.check_stuck(u64::MAX / 2, 1);
        };
        let blank = |reg: &Registry| {
            let info = row(reg, "a");
            (info.live, info.attention, info.stuck, info.status_note)
        };
        report(&reg);
        let shown = row(&reg, "a");
        assert!(shown.live.is_some() && shown.attention.is_some() && shown.status_note.is_some());

        // The launched harness returns to its shell.
        reg.set_harness_exited("a", generation);
        assert_eq!(blank(&reg), (None, None, None, None));
        // Its SessionEnd, after the end mark, and anything else it said late.
        let event = |name: &str| serde_json::json!({ "hook_event_name": name, "session_id": "s1" });
        report(&reg);
        reg.update_live("a", |_| Some(live(LiveState::Ended)));
        for late in ["Stop", "SessionEnd", "Notification"] {
            reg.follow_subagent_wait("a", &event(late));
        }
        report(&reg);
        assert_eq!(blank(&reg), (None, None, None, None));
        assert!(!reg.session_started("a"));

        // A Claude typed into the shell starts a session before the watcher names it: a SessionStart is never the late
        // word of the harness that left, so the row takes its reports from then on, and fill no longer waits for one.
        reg.session_started_in("a", "claude", Some("s2"));
        reg.follow_subagent_wait("a", &event("SessionStart"));
        assert!(reg.session_started("a"));
        report(&reg);
        assert!(row(&reg, "a").live.is_some());
        reg.set_foreground("a", generation, agent_named("claude"));
        assert!(
            row(&reg, "a").live.is_some(),
            "named by the watcher, it keeps what it reported"
        );
        reg.set_foreground("a", generation, None);
        assert_eq!(blank(&reg), (None, None, None, None));
        assert!(!reg.session_started("a"));

        // The watcher sees Codex in the shell: its reports fold, and go when the watcher no longer sees it.
        reg.set_foreground("a", generation, agent_named("codex"));
        report(&reg);
        assert!(row(&reg, "a").live.is_some());
        reg.set_foreground("a", generation, None);
        assert_eq!(blank(&reg), (None, None, None, None));
    }

    /// A tab launched as the own agent "stand-in", whose program is `hooks`'s (a preset that runs it), named by StackADE.
    fn own_agent_row(reg: &Registry, hooks: &str) -> u64 {
        let launched = Relaunch {
            agent: Some("stand-in".into()),
            ..relaunch("Stand in")
        };
        let naming = Naming::Follows {
            shell: "PowerShell 7".into(),
            own: Some("Stand in".into()),
        };
        reg.reserve_script("a", launched, None, None, naming, Some(hooks.into()))
    }

    /// #410, the owner's ruling of 2026-12-11: a tab launched as an own agent whose program is Codex's hears from Codex's
    /// hooks, and the tab is in the directory they report.
    #[test]
    fn an_own_agent_running_codex_moves_its_tab_to_the_directory_codex_reports() {
        let reg = Registry::new();
        own_agent_row(&reg, "codex");
        reg.report_harness("a", running_report("codex", "C:/work/own"));
        assert_eq!(row(&reg, "a").current_dir.as_deref(), Some("C:/work/own"));
    }

    /// A report of `agent`'s, from tab "a", naming no session.
    fn report_of(agent: &str) -> Reporter<'_> {
        Reporter {
            tab_id: "a",
            generation: None,
            agent: Some(agent),
            session: None,
        }
    }

    /// The owner's rulings of 2026-12-09 and 2026-12-11 on #420: an own agent whose program is Claude Code's gets what
    /// Claude Code's hooks give a row launched as Claude Code: its subagent count, its wait for them and its held Done,
    /// under the own agent's harness and name.
    #[test]
    fn an_own_agent_running_claude_codes_program_counts_and_waits_for_its_subagents_and_holds_its_done() {
        use crate::agents::common::WAITING_PHRASE;
        let reg = Registry::new();
        own_agent_row(&reg, "claude");
        let by = report_of("claude");
        reg.update_live(by, |_| Some(live(LiveState::Working)));

        reg.update_subagents(
            by,
            &serde_json::json!({ "hook_event_name": "SubagentStart", "agent_id": "x" }),
        );
        let counted = row(&reg, "a").live.map(|l| l.subagents);
        reg.follow_subagent_wait(
            by,
            &serde_json::json!({
                "hook_event_name": "Stop",
                "background_tasks": [{ "type": "subagent", "status": "running", "id": "x" }],
            }),
        );
        let waiting = row(&reg, "a").live.map(|l| l.phrase);
        let held = reg.hold_done(by, live(LiveState::Done));

        assert_eq!(harness(&reg, "a"), (Some("stand-in".into()), "Stand in".into()));
        assert_eq!(counted, Some(1), "update_subagents");
        assert_eq!(waiting.as_deref(), Some(WAITING_PHRASE), "follow_subagent_wait");
        assert!(held, "hold_done");
    }

    /// An own agent whose program is Antigravity's gets the prompt Antigravity's status line says it shows in its
    /// terminal, and a hook event that says it went on takes it away (the owner's ruling of 2026-12-11 on #420).
    #[test]
    fn an_own_agent_running_antigravitys_program_shows_and_drops_its_terminal_prompt() {
        let reg = Registry::new();
        own_agent_row(&reg, "antigravity");
        let by = report_of("antigravity");
        reg.update_live(by, |_| Some(live(LiveState::Working)));

        reg.agent_prompt(by, true);
        let shown = reg.awaits_answer("a");
        reg.agent_prompt(by, false);
        let dropped = !reg.awaits_answer("a");

        assert_eq!(harness(&reg, "a"), (Some("stand-in".into()), "Stand in".into()));
        assert!(shown, "agent_prompt");
        assert!(dropped, "agent_prompt(false)");
    }

    /// A harness's end takes the status it reported, whether its hooks or the watcher named it in the shell: a status
    /// left behind would still ask for permission after it left. The watcher then sees the process go.
    #[test]
    fn a_harnesss_end_takes_its_status_whoever_named_it() {
        for watcher_first in [true, false] {
            let reg = Registry::new();
            let generation = reg.reserve("a", relaunch("A"));
            if watcher_first {
                reg.set_foreground("a", generation, agent_named("claude"));
                reg.mark_hook_agent("a", "claude", Some("s1"));
            } else {
                reg.mark_hook_agent("a", "claude", Some("s1"));
                reg.set_foreground("a", generation, agent_named("claude"));
            }
            reg.update_live("a", |_| Some(live(LiveState::NeedsPermission)));
            assert!(row(&reg, "a").live.is_some(), "watcher first: {watcher_first}");

            reg.clear_hook_agent("a", "claude", Some("s1"));
            assert_eq!(row(&reg, "a").live, None, "watcher first: {watcher_first}");
            // Until the watcher sees it go, the harness is still in front.
            assert_eq!(harness(&reg, "a").0.as_deref(), Some("claude"));
            reg.set_foreground("a", generation, None);
            assert_eq!(harness(&reg, "a").0, None);
        }
    }

    /// A harness's report is untrusted (ADR 0008), as a shell's is: a directory with a control character, or longer than
    /// Windows' longest path, or empty, is no directory. The harness still counts as running.
    #[test]
    fn a_harness_reports_only_a_clean_directory() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch("A"));
        reg.report_dir("a", generation, "C:/work/shell");
        let longest = format!("C:/{}", "a".repeat(32_767 - 3));
        let too_long = format!("{longest}a");
        for dir in [
            "C:/work/\u{1b}]0;title\u{7}",
            "C:/work/\u{9b}x",
            "C:/work/\n",
            "",
            too_long.as_str(),
        ] {
            reg.report_harness("a", running_report("claude", dir));
            assert_eq!(harness(&reg, "a").0.as_deref(), Some("claude"));
            assert_eq!(dir_of(&reg, "a"), "C:/work/shell", "{:?}", dir.get(..20));
        }
        reg.report_harness("a", running_report("claude", &longest));
        assert_eq!(dir_of(&reg, "a"), longest);
    }

    fn dir_of(reg: &Registry, tab_id: &str) -> String {
        row(reg, tab_id).current_dir.unwrap_or_default()
    }

    fn live(state: LiveState) -> LiveStatus {
        LiveStatus {
            state,
            phrase: String::new(),
            detail: None,
            since_ms: 1,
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

    fn row(reg: &Registry, tab_id: &str) -> SessionInfo {
        reg.snapshot()
            .sessions
            .into_iter()
            .find(|s| s.tab_id == tab_id)
            .unwrap()
    }

    #[test]
    fn attention_allowed_follows_hooks_foreground_and_typing() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let shell = row(&reg, "a");
        let now = Instant::now();
        let ago = |ms: u64| now.checked_sub(Duration::from_millis(ms));
        // A notification counts at the prompt; a bell there is a failed Tab completion.
        assert!(attention_allowed(&shell, false, None, now));
        assert!(!attention_allowed(&shell, true, None, now));
        let running = SessionInfo {
            command: CommandState::Running,
            ..shell.clone()
        };
        assert!(attention_allowed(&running, true, None, now));
        let foreground = SessionInfo {
            foreground: Some(stackade_protocol::api::Foreground {
                program: "python".into(),
                command_line: None,
                agent: None,
            }),
            ..shell.clone()
        };
        assert!(attention_allowed(&foreground, true, None, now));
        // A harness running in the session is the program running; it has no prompt.
        let agent = SessionInfo {
            agent: Some("codex".into()),
            harness: Some("codex".into()),
            ..shell.clone()
        };
        assert!(attention_allowed(&agent, true, None, now));
        // Once the harness it was launched as returned to its shell, a bell at the prompt is a failed Tab completion.
        let returned = SessionInfo {
            agent: Some("codex".into()),
            ..shell.clone()
        };
        assert!(!attention_allowed(&returned, true, None, now));
        // The echo of the person's own typing is not a program asking.
        assert!(!attention_allowed(&running, true, ago(200), now));
        assert!(attention_allowed(&running, true, ago(2_000), now));
        assert!(attention_allowed(&running, false, ago(200), now));
        // Hooks already report these moments.
        let hooked = SessionInfo {
            live: Some(live(LiveState::Working)),
            ..running.clone()
        };
        assert!(!attention_allowed(&hooked, true, None, now));
        assert!(!attention_allowed(&hooked, false, None, now));
    }

    /// A window nobody is looking at.
    fn away() -> UiView {
        UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        }
    }

    #[test]
    fn attention_in_a_tab_on_screen_in_a_focused_window_is_not_raised() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Executed, &away());
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        let seen = UiView {
            window_focused: true,
            visible_tabs: vec!["a".into()],
            main_tab: None,
            selected_tab: None,
        };
        reg.mark("a", Mark::Notify(Some("Build done".into())), &seen);
        reg.mark("a", Mark::Bell, &seen);
        assert_eq!(row(&reg, "a").attention, None);
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn attention_in_a_hidden_or_unfocused_view_is_raised() {
        let views = [
            UiView {
                window_focused: false,
                visible_tabs: vec!["a".into()],
                main_tab: None,
                selected_tab: None,
            },
            UiView {
                window_focused: true,
                visible_tabs: vec!["b".into()],
                main_tab: None,
                selected_tab: None,
            },
            away(),
        ];
        for view in views {
            let reg = Registry::new();
            reg.reserve("a", relaunch("A"));
            let mut rx = reg.subscribe();
            rx.borrow_and_update();
            reg.mark("a", Mark::Notify(None), &view);
            assert!(row(&reg, "a").attention.is_some(), "{view:?}");
            assert!(rx.has_changed().unwrap(), "{view:?}");
        }
    }

    #[test]
    fn an_agent_prompt_is_a_limited_needs_you() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.agent_prompt("a", true);
        let attention = row(&reg, "a").attention.expect("attention");
        assert_eq!(attention.message.as_deref(), Some("Waiting for You in the Terminal"));
        assert!(attention.limited);
        assert!(rx.has_changed().unwrap());
        // The same status line again changes nothing, and keeps the time it first came.
        rx.borrow_and_update();
        reg.agent_prompt("a", true);
        assert!(!rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").attention.unwrap().since_ms, attention.since_ms);
        // Looking at the tab does not answer agy's prompt.
        reg.clear_attention_seen(&UiView {
            window_focused: true,
            visible_tabs: vec!["a".into()],
            main_tab: None,
            selected_tab: None,
        });
        assert!(row(&reg, "a").attention.is_some());
        // An unknown tab is ignored.
        reg.agent_prompt("nope", true);
    }

    /// A recognised harness gets no "needs you", from any writer: not from agy's prompt typed into the shell a launched
    /// Grok left behind, which still names Grok, and not from a bell or OSC 9/777.
    #[test]
    fn a_recognised_harness_row_gets_no_attention_from_any_writer() {
        let reg = Registry::new();
        reg.reserve(
            "g",
            Relaunch {
                agent: Some("grok".into()),
                ..relaunch("G")
            },
        );
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.agent_prompt("g", true);
        reg.mark("g", Mark::Bell, &away());
        reg.mark("g", Mark::Notify(Some("Done?".into())), &away());
        assert_eq!(row(&reg, "g").attention, None);
        assert!(!reg.awaits_answer("g"));
        assert!(!rx.has_changed().unwrap());
    }

    /// A bell's attention stays when a plain program or a supported harness comes to the front, and goes when a
    /// recognised harness does.
    #[test]
    fn attention_goes_only_when_a_recognised_harness_comes_to_the_front() {
        let reg = Registry::new();
        let in_front = |program: &str, agent: Option<&str>| {
            Some(Foreground {
                program: program.into(),
                command_line: None,
                agent: agent.map(String::from),
            })
        };
        for (tab, program, agent, kept) in [
            ("p", "python", None, true),
            ("c", "codex", Some("codex"), true),
            ("g", "grok", Some("grok"), false),
        ] {
            reg.reserve(tab, relaunch(tab));
            reg.mark(tab, Mark::Executed, &away());
            reg.mark(tab, Mark::Bell, &away());
            assert!(row(&reg, tab).attention.is_some(), "{tab}");
            reg.set_foreground(tab, generation_of(&reg, tab), in_front(program, agent));
            assert_eq!(row(&reg, tab).attention.is_some(), kept, "{tab}");
        }
    }

    #[test]
    fn an_agent_prompt_does_not_cover_a_held_request() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.update_live("a", |_| Some(live(LiveState::NeedsPermission)));
        reg.agent_prompt("a", true);
        assert_eq!(row(&reg, "a").attention, None);
        // Nor a bell or notification's attention that is already there.
        reg.reserve("b", relaunch("B"));
        reg.mark("b", Mark::Executed, &away());
        reg.mark("b", Mark::Bell, &away());
        let before = row(&reg, "b").attention.unwrap();
        reg.agent_prompt("b", true);
        assert_eq!(row(&reg, "b").attention, Some(before));
        // And false never takes what is not its own.
        reg.agent_prompt("b", false);
        assert!(row(&reg, "b").attention.is_some());
    }

    #[test]
    fn an_agent_prompt_clears_on_false_on_the_next_event_and_on_typing() {
        let reg = Registry::new();
        for tab in ["a", "b", "c"] {
            reg.reserve(tab, relaunch(tab));
            reg.update_live(tab, |_| Some(live(LiveState::Working)));
            reg.agent_prompt(tab, true);
            assert!(row(&reg, tab).attention.is_some(), "{tab}");
        }
        // The status line says the prompt is gone.
        reg.agent_prompt("a", false);
        assert_eq!(row(&reg, "a").attention, None);
        // The next hook event moves the status.
        reg.update_live("b", |_| Some(live(LiveState::Done)));
        assert_eq!(row(&reg, "b").attention, None);
        // Typing answers it.
        reg.note_input("c");
        assert_eq!(row(&reg, "c").attention, None);
        // A later false has nothing left to take.
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.agent_prompt("c", false);
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn an_agent_prompts_needs_you_is_marked_limited_and_a_bell_is_not() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        reg.reserve("c", relaunch("C"));
        for tab in ["a", "b", "c"] {
            reg.mark(tab, Mark::Executed, &away());
        }
        reg.agent_prompt("a", true);
        assert!(row(&reg, "a").attention.expect("attention").limited);
        reg.mark("b", Mark::Bell, &away());
        assert!(!row(&reg, "b").attention.expect("attention").limited);
        reg.mark("c", Mark::Notify(Some("Build done".into())), &away());
        assert!(!row(&reg, "c").attention.expect("attention").limited);
        // A prompt over a bell's attention leaves it the bell's.
        reg.agent_prompt("b", true);
        assert!(!row(&reg, "b").attention.expect("attention").limited);
    }

    fn chip_ports(reg: &Registry, tab: &str) -> Vec<u16> {
        row(reg, tab).ports.iter().map(|p| p.port).collect()
    }

    #[test]
    fn a_listener_chip_goes_with_the_poll_that_misses_it_and_with_the_exit() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        reg.set_listening("a", generation, &[3000]);
        assert_eq!(chip_ports(&reg, "a"), Vec::<u16>::new(), "a chip needs a second poll");
        reg.set_listening("a", generation, &[3000]);
        assert_eq!(row(&reg, "a").ports[0].url, "http://localhost:3000/");
        // The end of the command that started it does not drop it; the poll that misses it does.
        reg.mark("a", Mark::Executed, &away());
        reg.mark("a", Mark::Finished(Some(0)), &away());
        assert_eq!(chip_ports(&reg, "a"), [3000]);
        reg.set_listening("a", generation, &[]);
        assert_eq!(chip_ports(&reg, "a"), Vec::<u16>::new());
        // An exit clears the list, and the exited row takes none.
        reg.set_listening("a", generation, &[6000]);
        reg.set_listening("a", generation, &[6000]);
        assert_eq!(chip_ports(&reg, "a"), [6000]);
        reg.mark_exited("a", generation, 0);
        assert_eq!(chip_ports(&reg, "a"), Vec::<u16>::new());
        reg.set_listening("a", generation, &[6000]);
        reg.set_listening("a", generation, &[6000]);
        assert_eq!(chip_ports(&reg, "a"), Vec::<u16>::new());
    }

    #[test]
    fn the_chip_list_stops_at_eight() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let generation = generation_of(&reg, "a");
        let mut rx = reg.subscribe();
        let all: Vec<u16> = (3000..3012).collect();
        reg.set_listening("a", generation, &all);
        assert_eq!(chip_ports(&reg, "a"), Vec::<u16>::new());
        rx.borrow_and_update();
        reg.set_listening("a", generation, &all);
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        let expected: Vec<u16> = (3000..3008).collect();
        assert_eq!(chip_ports(&reg, "a"), expected);
        let first = row(&reg, "a").ports[0].clone();
        assert_eq!(first.url, "http://localhost:3000/");
        // The same reading again changes nothing; a stale generation is ignored.
        reg.set_listening("a", generation, &all);
        reg.set_listening("a", generation + 1, &[]);
        assert!(!rx.has_changed().unwrap());
        assert_eq!(chip_ports(&reg, "a"), expected);
        // A gone port frees a place for one that waited.
        reg.set_listening("a", generation, &[3001, 3008]);
        reg.set_listening("a", generation, &[3001, 3008]);
        assert_eq!(chip_ports(&reg, "a"), [3001, 3008]);
    }

    #[test]
    fn ports_candidates_are_running_unpaused_rows() {
        let reg = Registry::new();
        reg.reserve("shell", relaunch("A"));
        reg.reserve(
            "agent",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch("B")
            },
        );
        reg.reserve("paused", relaunch("C"));
        reg.reserve("exited", relaunch("D"));
        reg.set_paused("paused", generation_of(&reg, "paused"), true);
        reg.mark_exited("exited", generation_of(&reg, "exited"), 0);
        let ids: Vec<_> = reg.ports_candidates().into_iter().map(|(tab, _)| tab).collect();
        assert_eq!(ids, ["shell", "agent"]);
        assert!(!reg.runs_agent("shell"));
        assert!(reg.runs_agent("agent"));
        assert!(!reg.runs_agent("missing"));
        let codex = Foreground {
            agent: Some("codex".into()),
            ..running("node").unwrap()
        };
        reg.set_foreground("shell", generation_of(&reg, "shell"), Some(codex));
        assert!(reg.runs_agent("shell"));
    }

    #[test]
    fn notify_mark_sets_attention_once() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.mark("a", Mark::Notify(None), &away());
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        let first = row(&reg, "a").attention.expect("attention");
        assert_eq!(first.message, None);
        // A later message fills in the missing one, and the flood keeps the first time.
        reg.mark("a", Mark::Notify(Some("Build done".into())), &away());
        reg.mark("a", Mark::Notify(Some("Other".into())), &away());
        reg.mark("a", Mark::Notify(None), &away());
        let now = row(&reg, "a").attention.expect("attention");
        assert_eq!(now.message.as_deref(), Some("Build done"));
        assert_eq!(now.since_ms, first.since_ms);
        rx.borrow_and_update();
        reg.mark("a", Mark::Notify(Some("Again".into())), &away());
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn bell_counts_only_while_a_command_runs() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::PromptStart, &away());
        reg.mark("a", Mark::Bell, &away());
        assert_eq!(row(&reg, "a").attention, None);
        reg.mark("a", Mark::Executed, &away());
        reg.mark("a", Mark::Bell, &away());
        assert_eq!(row(&reg, "a").attention.expect("attention").message, None);
    }

    #[test]
    fn bell_right_after_typing_is_ignored() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Executed, &away());
        reg.note_input("a");
        reg.mark("a", Mark::Bell, &away());
        assert_eq!(row(&reg, "a").attention, None);
    }

    #[test]
    fn note_input_clears_attention() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Notify(Some("Build done".into())), &away());
        assert!(row(&reg, "a").attention.is_some());
        reg.note_input("a");
        assert_eq!(row(&reg, "a").attention, None);
        reg.note_input("missing");
    }

    #[test]
    fn focused_view_clears_visible_attention() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.reserve("b", relaunch("B"));
        reg.mark("a", Mark::Notify(None), &away());
        reg.mark("b", Mark::Notify(None), &away());
        reg.clear_attention_seen(&UiView {
            window_focused: true,
            visible_tabs: vec!["a".into()],
            main_tab: None,
            selected_tab: None,
        });
        assert_eq!(row(&reg, "a").attention, None);
        assert!(row(&reg, "b").attention.is_some());
    }

    #[test]
    fn unfocused_view_keeps_it() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Notify(None), &away());
        reg.clear_attention_seen(&UiView {
            window_focused: false,
            visible_tabs: vec!["a".into()],
            main_tab: None,
            selected_tab: None,
        });
        assert!(row(&reg, "a").attention.is_some());
    }

    #[test]
    fn hooked_row_ignores_signals_and_live_status_clears_attention() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.mark("a", Mark::Notify(Some("Build done".into())), &away());
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        assert_eq!(row(&reg, "a").attention, None);
        reg.mark("a", Mark::Notify(Some("Again".into())), &away());
        assert_eq!(row(&reg, "a").attention, None);
    }

    #[test]
    fn update_live_sets_the_status_and_hands_over_the_previous_one() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.update_live("a", |prev| {
            assert!(prev.is_none());
            Some(live(LiveState::Working))
        });
        assert_eq!(row(&reg, "a").live, Some(live(LiveState::Working)));
        reg.update_live("a", |prev| {
            assert_eq!(prev, Some(&live(LiveState::Working)));
            Some(live(LiveState::Done))
        });
        assert_eq!(row(&reg, "a").live, Some(live(LiveState::Done)));
        // A fold that has nothing to say leaves it.
        reg.update_live("a", |_| None);
        assert_eq!(row(&reg, "a").live, Some(live(LiveState::Done)));
    }

    fn fold_claude_event(reg: &Registry, body: serde_json::Value) {
        reg.update_live("a", |prev| {
            crate::agents::claude::status::fold_event(prev, &body, 1_000)
        });
        reg.update_subagents("a", &body);
        reg.follow_subagent_wait("a", &body);
    }

    #[test]
    fn session_started_is_per_process() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        assert!(!reg.session_started("a"));
        // A subagent's event or a SessionEnd says nothing about the dialog.
        fold_claude_event(
            &reg,
            serde_json::json!({ "hook_event_name": "PreToolUse", "agent_id": "s1" }),
        );
        fold_claude_event(&reg, serde_json::json!({ "hook_event_name": "SessionEnd" }));
        assert!(!reg.session_started("a"));
        // A Claude that loaded the hooks after it started sends no SessionStart: its next event counts.
        fold_claude_event(&reg, serde_json::json!({ "hook_event_name": "UserPromptSubmit" }));
        assert!(reg.session_started("a"));
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        fold_claude_event(&reg, serde_json::json!({ "hook_event_name": "SessionStart" }));
        assert!(reg.session_started("a"));
        // A restart is a new process: its SessionStart hasn't come yet.
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert!(!reg.session_started("a"));
        fold_claude_event(&reg, serde_json::json!({ "hook_event_name": "SessionStart" }));
        assert!(reg.session_started("a"));
        // So is a resume.
        reg.mark_exited("a", reg.generation("a").unwrap(), 0);
        reg.begin_resume("a").unwrap();
        assert!(!reg.session_started("a"));
        assert!(!reg.session_started("nope"));
    }

    fn stop_with_running_subagent(reg: &Registry) {
        fold_claude_event(
            reg,
            serde_json::json!({
                "hook_event_name": "Stop", "background_tasks": [
                    { "id": "x", "type": "subagent", "status": "running" }
                ]
            }),
        );
    }

    #[test]
    fn a_subagents_tool_events_keep_the_wait() {
        use crate::agents::common::WAITING_PHRASE;
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        stop_with_running_subagent(&reg);
        fold_claude_event(
            &reg,
            serde_json::json!({
                "hook_event_name": "PreToolUse", "agent_id": "x", "tool_name": "Glob"
            }),
        );
        let waiting = row(&reg, "a").live.unwrap();
        assert_eq!(waiting.state, LiveState::Working);
        assert_eq!(waiting.phrase, WAITING_PHRASE);

        fold_claude_event(
            &reg,
            serde_json::json!({
                "hook_event_name": "PermissionRequest", "agent_id": "x"
            }),
        );
        assert_eq!(row(&reg, "a").live.unwrap().state, LiveState::NeedsPermission);
        fold_claude_event(
            &reg,
            serde_json::json!({
                "hook_event_name": "PostToolUse", "agent_id": "x"
            }),
        );
        let waiting = row(&reg, "a").live.unwrap();
        assert_eq!(waiting.state, LiveState::Working);
        assert_eq!(waiting.phrase, WAITING_PHRASE);

        fold_claude_event(
            &reg,
            serde_json::json!({
                "hook_event_name": "SubagentStop", "agent_id": "x"
            }),
        );
        assert!(reg.awaits_subagents_end("a"));
        assert!(reg.settle_subagent_wait("a"));
        assert_eq!(row(&reg, "a").live.unwrap().state, LiveState::Done);
    }

    // The wait's phrase names no tool, so a subagent's command does not stay behind it as the row's detail.
    #[test]
    fn the_wait_and_its_end_carry_no_tools_detail() {
        use crate::agents::common::WAITING_PHRASE;
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        stop_with_running_subagent(&reg);
        fold_claude_event(
            &reg,
            serde_json::json!({
                "hook_event_name": "PreToolUse", "agent_id": "x", "tool_name": "Bash",
                "tool_input": { "command": "npm test" }
            }),
        );
        let waiting = row(&reg, "a").live.unwrap();
        assert_eq!((waiting.phrase.as_str(), waiting.detail), (WAITING_PHRASE, None));

        let mut running = live(LiveState::Working);
        running.phrase = WAITING_PHRASE.to_string();
        running.detail = Some("npm test".to_string());
        reg.update_live("a", |_| Some(running.clone()));
        fold_claude_event(
            &reg,
            serde_json::json!({ "hook_event_name": "SubagentStop", "agent_id": "x" }),
        );
        assert!(reg.settle_subagent_wait("a"));
        let done = row(&reg, "a").live.unwrap();
        assert_eq!((done.phrase.as_str(), done.detail), ("Done", None));
    }

    #[test]
    fn a_resumed_turn_ends_the_wait() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        stop_with_running_subagent(&reg);
        fold_claude_event(
            &reg,
            serde_json::json!({
                "hook_event_name": "SubagentStop", "agent_id": "x"
            }),
        );
        assert!(reg.awaits_subagents_end("a"));
        fold_claude_event(&reg, serde_json::json!({ "hook_event_name": "UserPromptSubmit" }));
        let thinking = row(&reg, "a").live.unwrap();
        assert_eq!(thinking.state, LiveState::Working);
        assert_eq!(thinking.phrase, "Thinking");
        assert!(!reg.awaits_subagents_end("a"));
        assert!(!reg.settle_subagent_wait("a"));
    }

    #[test]
    fn settling_the_wait_turns_done_only_with_no_subagents_left() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        stop_with_running_subagent(&reg);
        let mut rx = reg.subscribe();
        assert!(!reg.awaits_subagents_end("a"));
        assert!(!reg.settle_subagent_wait("a"));
        assert_eq!(row(&reg, "a").live.unwrap().state, LiveState::Working);
        assert!(!rx.has_changed().unwrap());

        fold_claude_event(
            &reg,
            serde_json::json!({ "hook_event_name": "SubagentStop", "agent_id": "x" }),
        );
        rx.borrow_and_update();
        assert!(reg.awaits_subagents_end("a"));
        assert!(!rx.has_changed().unwrap());
        let before = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        assert!(reg.settle_subagent_wait("a"));
        let done = row(&reg, "a").live.unwrap();
        assert_eq!(done.state, LiveState::Done);
        assert_eq!(done.phrase, "Done");
        assert!(done.since_ms >= before);
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        assert!(!reg.awaits_subagents_end("a"));
        assert!(!reg.settle_subagent_wait("a"));
        assert_eq!(row(&reg, "a").live, Some(done));
        assert!(!rx.has_changed().unwrap());

        let mut thinking = live(LiveState::Working);
        thinking.phrase = "Thinking".to_string();
        reg.update_live("a", |_| Some(thinking.clone()));
        rx.borrow_and_update();
        assert!(!reg.awaits_subagents_end("a"));
        assert!(!reg.settle_subagent_wait("a"));
        assert_eq!(row(&reg, "a").live, Some(thinking));
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn subagent_count_follows_the_running_set_and_clears_with_the_process() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut rx = reg.subscribe();
        let start = |id: &str| serde_json::json!({ "hook_event_name": "SubagentStart", "agent_id": id });
        let count = |reg: &Registry| row(reg, "a").live.map(|l| l.subagents);
        reg.update_subagents("a", &start("x"));
        assert_eq!(count(&reg), Some(1));
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        reg.update_subagents("a", &start("y"));
        assert_eq!(count(&reg), Some(2));
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        // A repeat of a known id, or an unknown tab, changes nothing and says nothing.
        reg.update_subagents("a", &start("y"));
        reg.update_subagents("nope", &start("z"));
        assert!(!rx.has_changed().unwrap());
        // A restart clears the set: the next Start counts 1.
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert_eq!(count(&reg), None);
        reg.update_subagents("a", &start("w"));
        assert_eq!(count(&reg), Some(1));
        // The process exiting clears it, and an exited row takes no more.
        let current = reg.state.lock().unwrap().open[0].generation;
        reg.mark_exited("a", current, 0);
        assert_eq!(count(&reg), None);
        assert!(reg.state.lock().unwrap().open[0].running.is_empty());
        reg.update_subagents("a", &start("v"));
        assert_eq!(count(&reg), None);
        // Another agent's row takes no count from Claude's hooks.
        reg.reserve(
            "x",
            Relaunch {
                agent: Some("codex".into()),
                ..relaunch("X")
            },
        );
        reg.update_subagents("x", &start("q"));
        assert_eq!(row(&reg, "x").live, None);
    }

    #[test]
    fn finished_subagents_are_counted_only_by_a_subagent_stop_that_removed_one() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let ev = |name: &str, id: Option<&str>| match id {
            Some(id) => serde_json::json!({ "hook_event_name": name, "agent_id": id }),
            None => serde_json::json!({ "hook_event_name": name }),
        };
        let finished = |reg: &Registry| row(reg, "a").live.map(|l| l.subagents_finished);
        reg.update_subagents("a", &ev("SubagentStart", Some("x")));
        reg.update_subagents("a", &ev("SubagentStart", Some("y")));
        assert_eq!(finished(&reg), Some(0));
        reg.update_subagents("a", &ev("SubagentStop", Some("x")));
        assert_eq!(finished(&reg), Some(1));
        // An id that was never running is no subagent finishing.
        reg.update_subagents("a", &ev("SubagentStop", Some("zzz")));
        assert_eq!(finished(&reg), Some(1));
        // The main Stop clears the set (y is not listed as running) and so does SessionEnd: neither counts.
        reg.update_subagents("a", &ev("Stop", None));
        assert_eq!(row(&reg, "a").live.map(|l| l.subagents), Some(0));
        assert_eq!(finished(&reg), Some(1));
        reg.update_subagents("a", &ev("SubagentStart", Some("w")));
        reg.update_subagents("a", &ev("SessionEnd", None));
        assert_eq!(finished(&reg), Some(1));
        // A restart gives the row a fresh status, so the count starts again.
        reg.update_subagents("a", &ev("SubagentStart", Some("v")));
        reg.update_subagents("a", &ev("SubagentStop", Some("v")));
        assert_eq!(finished(&reg), Some(2));
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert_eq!(finished(&reg), None);
        reg.update_subagents("a", &ev("SubagentStart", Some("u")));
        assert_eq!(finished(&reg), Some(0));
    }

    fn working_on(phrase: &str) -> LiveStatus {
        let mut working = live(LiveState::Working);
        working.phrase = phrase.to_string();
        working
    }

    fn done_with_recap(text: &str) -> LiveStatus {
        let mut done = live(LiveState::Done);
        done.phrase = "Done".to_string();
        done.since_ms = 5;
        done.recap = Some(stackade_protocol::api::Recap {
            text: text.to_string(),
            at_ms: 5,
        });
        done
    }

    fn reg_working_on_a() -> Registry {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.update_live("a", |_| Some(working_on("Editing File")));
        reg
    }

    fn stuck_repeat(reg: &Registry) {
        for ms in 1..=9 {
            reg.stuck_event("a", StuckSignal::Call("pwd".into()), ms);
        }
        assert_eq!(
            row(reg, "a").stuck.as_ref().unwrap().reason,
            stackade_protocol::api::StuckReason::Repeat
        );
    }

    #[test]
    fn stuck_clears_when_live_leaves_working() {
        for next in [
            LiveState::Done,
            LiveState::NeedsPermission,
            LiveState::NeedsQuestion,
            LiveState::Idle,
            LiveState::Error,
            LiveState::Ended,
        ] {
            let reg = reg_working_on_a();
            stuck_repeat(&reg);
            reg.update_live("a", |_| Some(live(next)));
            assert_eq!(row(&reg, "a").stuck, None);
            reg.stuck_event("a", StuckSignal::Progress, 10);
            reg.check_stuck(1_000_000, 600_000);
            assert_eq!(row(&reg, "a").stuck, None);
            reg.update_live("a", |_| Some(live(LiveState::Working)));
            reg.check_stuck(11, 600_000);
            assert_eq!(row(&reg, "a").stuck, None);
        }
        let reg = reg_working_on_a();
        stuck_repeat(&reg);
        reg.hold_done("a", done_with_recap("Done"));
        reg.settle_done("a");
        assert_eq!(row(&reg, "a").stuck, None);
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        reg.check_stuck(11, 600_000);
        assert_eq!(row(&reg, "a").stuck, None);

        let reg = reg_working_on_a();
        stop_with_running_subagent(&reg);
        stuck_repeat(&reg);
        fold_claude_event(
            &reg,
            serde_json::json!({"hook_event_name": "SubagentStop", "agent_id": "x"}),
        );
        assert!(reg.settle_subagent_wait("a"));
        assert_eq!(row(&reg, "a").stuck, None);
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        reg.check_stuck(11, 600_000);
        assert_eq!(row(&reg, "a").stuck, None);
    }

    #[test]
    fn check_stuck_broadcasts_only_on_change() {
        let reg = reg_working_on_a();
        let mut rx = reg.subscribe();
        reg.stuck_event("a", StuckSignal::Prompt, 100);
        assert!(!rx.has_changed().unwrap());
        reg.check_stuck(600_099, 600_000);
        assert!(!rx.has_changed().unwrap());
        reg.check_stuck(600_100, 600_000);
        assert!(rx.has_changed().unwrap());
        assert_eq!(
            row(&reg, "a").stuck,
            Some(stackade_protocol::api::Stuck {
                reason: stackade_protocol::api::StuckReason::Quiet,
                since_ms: 600_100
            })
        );
        rx.borrow_and_update();
        reg.check_stuck(900_000, 600_000);
        assert!(!rx.has_changed().unwrap());
        reg.stuck_event("a", StuckSignal::Progress, 900_001);
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").stuck, None);
        stuck_repeat(&reg);
        rx.borrow_and_update();
        reg.check_stuck(1_000_000, 600_000);
        assert!(!rx.has_changed().unwrap());
        reg.stuck_event("a", StuckSignal::Progress, 1_000_001);
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn stuck_tracker_resets_when_session_ends() {
        for end in 0..6 {
            let reg = reg_working_on_a();
            stuck_repeat(&reg);
            match end {
                0 => reg.mark_exited("a", generation_of(&reg, "a"), 0),
                1 => reg.set_state("a", SessionState::Ended),
                2 => reg.set_status_note("a", Some("Status off".into())),
                3 => {
                    reg.begin_restart("a", SessionMode::Manual).unwrap();
                }
                4 => {
                    reg.close("a");
                }
                _ => reg.update_live("a", |_| Some(live(LiveState::Ended))),
            }
            if end == 4 {
                let state = reg.state.lock().unwrap();
                assert_eq!(state.closed[0].info.stuck, None);
                assert_eq!(state.closed[0].stuck.quiet(true, 1_000_000, 600_000), None);
                continue;
            }
            assert_eq!(row(&reg, "a").stuck, None);
            reg.set_state("a", SessionState::Running);
            reg.update_live("a", |_| Some(live(LiveState::Working)));
            reg.check_stuck(1_000_000, 600_000);
            assert_eq!(row(&reg, "a").stuck, None);
            reg.stuck_event("a", StuckSignal::Call("pwd".into()), 10);
            assert_eq!(row(&reg, "a").stuck, None);
        }
    }

    #[test]
    fn held_done_keeps_working_until_settled() {
        let reg = reg_working_on_a();
        let mut rx = reg.subscribe();
        rx.borrow_and_update();

        assert!(reg.hold_done("a", done_with_recap("All done.")));
        let held = row(&reg, "a").live.unwrap();
        assert_eq!((held.state, held.phrase.as_str()), (LiveState::Working, "Editing File"));
        assert_eq!(held.recap, None);
        assert!(!rx.has_changed().unwrap());

        reg.settle_done("a");
        let done = row(&reg, "a").live.unwrap();
        assert_eq!((done.state, done.phrase.as_str()), (LiveState::Done, "Done"));
        assert_eq!(done.recap.unwrap().text, "All done.");
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();

        // Settling again changes nothing.
        reg.settle_done("a");
        assert!(!rx.has_changed().unwrap());
    }

    // A settled Done takes the Stop's detail (none) with its phrase, so the last tool's file does not stay behind.
    #[test]
    fn a_settled_done_drops_the_tools_detail() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut editing = working_on("Editing File");
        editing.detail = Some("a.rs".to_string());
        reg.update_live("a", |_| Some(editing.clone()));
        assert!(reg.hold_done("a", done_with_recap("All done.")));
        assert_eq!(row(&reg, "a").live.unwrap().detail.as_deref(), Some("a.rs"));
        reg.settle_done("a");
        let done = row(&reg, "a").live.unwrap();
        assert_eq!((done.phrase.as_str(), done.detail), ("Done", None));
    }

    #[test]
    fn a_held_done_is_only_for_an_open_running_claude_row() {
        let reg = Registry::new();
        assert!(!reg.hold_done("nope", done_with_recap("x")));
        reg.reserve(
            "x",
            Relaunch {
                agent: Some("codex".into()),
                ..relaunch("X")
            },
        );
        assert!(!reg.hold_done("x", done_with_recap("x")));
        reg.reserve("gone", relaunch("G"));
        reg.mark_exited("gone", generation_of(&reg, "gone"), 0);
        assert!(!reg.hold_done("gone", done_with_recap("x")));
    }

    #[test]
    fn newer_event_cancels_held_done() {
        let shown = |reg: &Registry| {
            let live = row(reg, "a").live.unwrap();
            (live.state, live.phrase)
        };
        for (event, state) in [
            (
                serde_json::json!({ "hook_event_name": "UserPromptSubmit" }),
                LiveState::Working,
            ),
            (
                serde_json::json!({ "hook_event_name": "PreToolUse", "tool_name": "Glob" }),
                LiveState::Working,
            ),
            (serde_json::json!({ "hook_event_name": "SessionEnd" }), LiveState::Ended),
        ] {
            let reg = reg_working_on_a();
            assert!(reg.hold_done("a", done_with_recap("All done.")));
            fold_claude_event(&reg, event.clone());
            let after = shown(&reg);
            assert_eq!(after.0, state, "{event}");
            if state == LiveState::Working && event["hook_event_name"] == "UserPromptSubmit" {
                assert_eq!(after.1, "Thinking");
            }
            let mut rx = reg.subscribe();
            rx.borrow_and_update();
            reg.settle_done("a");
            assert_eq!(shown(&reg), after, "{event}");
            assert!(!rx.has_changed().unwrap(), "{event}");
        }
    }

    #[test]
    fn a_status_line_update_does_not_cancel_a_held_done() {
        let reg = reg_working_on_a();
        assert!(reg.hold_done("a", done_with_recap("All done.")));
        let body = serde_json::json!({ "context_window": { "used_percentage": 42 } });
        reg.update_live("a", |prev| {
            Some(crate::agents::claude::status::fold_statusline(prev, &body, 2_000))
        });
        let held = row(&reg, "a").live.unwrap();
        assert_eq!((held.state, held.phrase.as_str()), (LiveState::Working, "Editing File"));
        assert_eq!(held.context_pct, Some(42));

        reg.settle_done("a");
        let done = row(&reg, "a").live.unwrap();
        assert_eq!((done.state, done.phrase.as_str()), (LiveState::Done, "Done"));
        assert_eq!(done.recap.unwrap().text, "All done.");
        // What the status line said meanwhile is kept.
        assert_eq!(done.context_pct, Some(42));
    }

    #[test]
    fn a_process_change_drops_a_held_done() {
        let reg = reg_working_on_a();
        assert!(reg.hold_done("a", done_with_recap("All done.")));
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert_eq!(row(&reg, "a").live, None);
        reg.update_live("a", |_| Some(working_on("Thinking")));
        reg.settle_done("a");
        assert_eq!(row(&reg, "a").live.unwrap().state, LiveState::Working);

        let reg = reg_working_on_a();
        assert!(reg.hold_done("a", done_with_recap("All done.")));
        reg.mark_exited("a", generation_of(&reg, "a"), 0);
        reg.settle_done("a");
        assert_eq!(row(&reg, "a").live, None);
    }

    /// A report of the tab "a" process `generation`.
    fn from_process(generation: u64) -> Reporter<'static> {
        Reporter {
            tab_id: "a",
            generation: Some(generation),
            agent: None,
            session: None,
        }
    }

    /// #423: a hook event of a process a Restart replaced, folded after the Restart, changes nothing on the new process's
    /// row: it holds no Done, feeds no stuck verdict, counts no subagent, and neither starts the session nor drops the
    /// new process's held Done. The same calls from the new process do.
    #[test]
    fn a_replaced_processs_hook_event_changes_nothing_on_the_new_ones_row() {
        let ev = |name: &str, id: Option<&str>| match id {
            Some(id) => serde_json::json!({ "hook_event_name": name, "agent_id": id }),
            None => serde_json::json!({ "hook_event_name": name }),
        };
        let reg = reg_working_on_a();
        let old = generation_of(&reg, "a");
        let (_, new) = reg.begin_restart("a", SessionMode::Plan).unwrap();
        reg.update_live("a", |_| Some(working_on("Editing File")));
        let (old, new) = (from_process(old), from_process(new));

        assert!(!reg.hold_done(old, done_with_recap("Old.")));
        for ms in 1..=9 {
            reg.stuck_event(old, StuckSignal::Call("pwd".into()), ms);
        }
        reg.update_subagents(old, &ev("SubagentStart", Some("x")));
        reg.follow_subagent_wait(old, &ev("UserPromptSubmit", None));
        let row_now = row(&reg, "a");
        assert_eq!(row_now.stuck, None, "the replaced process's calls");
        assert_eq!(row_now.live.as_ref().map(|l| l.subagents), Some(0));
        assert!(!reg.session_started("a"));
        reg.settle_done("a");
        assert_eq!(row(&reg, "a").live.unwrap().state, LiveState::Working, "no Done held");

        // The new process's own calls write.
        assert!(reg.hold_done(new, done_with_recap("New.")));
        reg.follow_subagent_wait(old, &ev("PreToolUse", None));
        reg.settle_done("a");
        assert_eq!(
            row(&reg, "a").live.unwrap().recap.map(|r| r.text).as_deref(),
            Some("New."),
            "the replaced process's event dropped no held Done"
        );
        reg.update_live("a", |_| Some(working_on("Editing File")));
        for ms in 1..=9 {
            reg.stuck_event(new, StuckSignal::Call("pwd".into()), ms);
        }
        reg.update_subagents(new, &ev("SubagentStart", Some("x")));
        reg.follow_subagent_wait(new, &ev("UserPromptSubmit", None));
        let row_now = row(&reg, "a");
        assert_eq!(
            row_now.stuck.map(|s| s.reason),
            Some(stackade_protocol::api::StuckReason::Repeat)
        );
        assert_eq!(row_now.live.map(|l| l.subagents), Some(1));
        assert!(reg.session_started("a"));
    }

    /// #423: the settle timers name the process whose wait they end. The old process's timer, firing after a Restart
    /// once the new process waits in its own turn, leaves the row as it is; the new process's timer settles it. For a held
    /// Done and for the wait for subagents.
    #[test]
    fn a_replaced_processs_settle_timer_leaves_the_new_ones_wait() {
        let reg = reg_working_on_a();
        let old = from_process(generation_of(&reg, "a"));
        assert!(reg.hold_done(old, done_with_recap("Old.")));
        let (_, new) = reg.begin_restart("a", SessionMode::Plan).unwrap();
        let new = from_process(new);
        reg.update_live("a", |_| Some(working_on("Editing File")));
        assert!(reg.hold_done(new, done_with_recap("New.")));
        let before = row(&reg, "a");
        reg.settle_done(old);
        assert_eq!(row(&reg, "a"), before, "the old process's Done timer");
        reg.settle_done(new);
        let done = row(&reg, "a").live.unwrap();
        assert_eq!(done.state, LiveState::Done);
        assert_eq!(done.recap.map(|r| r.text).as_deref(), Some("New."));

        let subagent_stop = serde_json::json!({ "hook_event_name": "SubagentStop", "agent_id": "x" });
        let reg = reg_working_on_a();
        let old = from_process(generation_of(&reg, "a"));
        stop_with_running_subagent(&reg);
        fold_claude_event(&reg, subagent_stop.clone());
        assert!(reg.awaits_subagents_end(old));
        let (_, new) = reg.begin_restart("a", SessionMode::Plan).unwrap();
        let new = from_process(new);
        reg.update_live("a", |_| Some(working_on("Editing File")));
        stop_with_running_subagent(&reg);
        fold_claude_event(&reg, subagent_stop);
        assert!(reg.awaits_subagents_end(new));
        let before = row(&reg, "a");
        assert!(!reg.settle_subagent_wait(old));
        assert_eq!(row(&reg, "a"), before, "the old process's wait timer");
        assert!(reg.settle_subagent_wait(new));
        assert_eq!(row(&reg, "a").live.unwrap().state, LiveState::Done);
    }

    #[test]
    fn update_live_on_an_unknown_or_exited_tab_does_nothing() {
        let reg = Registry::new();
        reg.reserve("gone", relaunch("G"));
        reg.mark_exited("gone", generation_of(&reg, "gone"), 0);
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.update_live("nope", |_| Some(live(LiveState::Working)));
        reg.update_live("gone", |_| Some(live(LiveState::Working)));
        assert!(!rx.has_changed().unwrap());
        assert_eq!(row(&reg, "gone").live, None);
    }

    #[test]
    fn update_live_broadcasts_only_on_a_change() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        assert!(!rx.has_changed().unwrap());
        reg.update_live("a", |_| Some(live(LiveState::Idle)));
        assert!(rx.has_changed().unwrap());
    }

    #[test]
    fn a_status_note_takes_the_live_status_away() {
        // Switching live status off mid-session must not leave the last status showing.
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        reg.update_live("a", |_| Some(live(LiveState::Working)));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_status_note("a", Some("off".into()));
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").live, None);
        // A row that already has the note and no status sends nothing new.
        rx.borrow_and_update();
        reg.set_status_note("a", Some("off".into()));
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn set_status_note_broadcasts_once_and_only_for_a_running_row() {
        let reg = Registry::new();
        reg.reserve("a", relaunch("A"));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_status_note("a", Some("why".into()));
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").status_note.as_deref(), Some("why"));
        rx.borrow_and_update();
        reg.set_status_note("a", Some("why".into()));
        assert!(!rx.has_changed().unwrap());
        reg.set_status_note("a", None);
        assert!(rx.has_changed().unwrap());
        rx.borrow_and_update();
        reg.set_status_note("a", None);
        reg.set_status_note("nope", Some("why".into()));
        assert!(!rx.has_changed().unwrap());
    }

    #[test]
    fn exit_restart_resume_and_close_clear_the_live_status() {
        let reg = Registry::new();
        for id in ["exit", "restart", "resume", "close"] {
            reg.reserve(id, relaunch(id));
            reg.update_live(id, |_| Some(live(LiveState::Working)));
            reg.set_status_note(id, Some("why".into()));
        }
        let blank = |info: SessionInfo| (info.live, info.activity, info.status_note);
        reg.mark_exited("exit", generation_of(&reg, "exit"), 0);
        assert_eq!(blank(row(&reg, "exit")), (None, None, None));

        reg.begin_restart("restart", SessionMode::Plan).unwrap();
        assert_eq!(blank(row(&reg, "restart")), (None, None, None));

        // A process that exited without clearing, as a race could leave it, still resumes clean.
        reg.mark_exited("resume", generation_of(&reg, "resume"), 0);
        reg.begin_resume("resume").unwrap();
        assert_eq!(blank(row(&reg, "resume")), (None, None, None));

        reg.close("close");
        assert_eq!(blank(reg.snapshot().closed[0].clone()), (None, None, None));
    }

    fn agent_relaunch(name: &str) -> Relaunch {
        Relaunch {
            agent: Some("claude".into()),
            ..relaunch(name)
        }
    }

    #[test]
    fn set_activity_is_refused_for_a_row_that_cannot_take_it() {
        let reg = Registry::new();
        reg.reserve("live", agent_relaunch("L"));
        reg.reserve("shell", relaunch("S"));
        reg.reserve("old", agent_relaunch("O"));
        reg.reserve("exited", agent_relaunch("E"));
        reg.reserve("paused", agent_relaunch("P"));
        reg.update_live("live", |_| Some(live(LiveState::Working)));
        reg.set_paused("paused", generation_of(&reg, "paused"), true);
        reg.mark_exited("exited", generation_of(&reg, "exited"), 0);
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        for (id, generation) in [
            ("live", generation_of(&reg, "live")),
            ("shell", generation_of(&reg, "shell")),
            ("old", generation_of(&reg, "old") + 1),
            ("exited", generation_of(&reg, "exited")),
            ("paused", generation_of(&reg, "paused")),
            ("nope", 1),
        ] {
            reg.set_activity(id, generation, Some(Activity::Working));
            assert!(!rx.has_changed().unwrap(), "{id} took an activity");
        }
        for id in ["live", "shell", "old", "exited", "paused"] {
            assert_eq!(row(&reg, id).activity, None, "{id}");
        }
    }

    #[test]
    fn set_activity_broadcasts_only_on_a_change() {
        let reg = Registry::new();
        reg.reserve("a", agent_relaunch("A"));
        let generation = generation_of(&reg, "a");
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        reg.set_activity("a", generation, Some(Activity::Working));
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").activity, Some(Activity::Working));
        rx.borrow_and_update();
        reg.set_activity("a", generation, Some(Activity::Working));
        assert!(!rx.has_changed().unwrap());
        reg.set_activity("a", generation, Some(Activity::Idle));
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").activity, Some(Activity::Idle));
        rx.borrow_and_update();
        reg.set_activity("a", generation, None);
        assert!(rx.has_changed().unwrap());
        assert_eq!(row(&reg, "a").activity, None);
    }

    #[test]
    fn exit_and_pause_leave_no_activity() {
        let reg = Registry::new();
        reg.reserve("exit", agent_relaunch("E"));
        reg.reserve("pause", agent_relaunch("P"));
        for id in ["exit", "pause"] {
            reg.set_activity(id, generation_of(&reg, id), Some(Activity::Working));
            assert_eq!(row(&reg, id).activity, Some(Activity::Working));
        }
        reg.mark_exited("exit", generation_of(&reg, "exit"), 0);
        assert_eq!(row(&reg, "exit").activity, None);
        reg.set_paused("pause", generation_of(&reg, "pause"), true);
        assert_eq!(row(&reg, "pause").activity, None);
    }

    #[test]
    fn activity_candidates_are_running_unpaused_agent_rows_without_live_status() {
        let reg = Registry::new();
        reg.reserve("agent", agent_relaunch("A"));
        reg.reserve("live", agent_relaunch("L"));
        reg.reserve("shell", relaunch("S"));
        reg.reserve("paused", agent_relaunch("P"));
        reg.reserve("exited", agent_relaunch("E"));
        reg.update_live("live", |_| Some(live(LiveState::Idle)));
        reg.set_paused("paused", generation_of(&reg, "paused"), true);
        reg.mark_exited("exited", generation_of(&reg, "exited"), 0);
        assert_eq!(
            reg.activity_candidates(),
            vec![("agent".to_string(), generation_of(&reg, "agent"))]
        );
    }

    fn typed(agent: Option<&str>) -> Foreground {
        Foreground {
            program: agent.unwrap_or("vim").into(),
            command_line: None,
            agent: agent.map(Into::into),
        }
    }

    /// An own agent: it has no hooks, so its row takes the output fallback.
    fn own_relaunch(name: &str) -> Relaunch {
        Relaunch {
            agent: Some("mine".into()),
            ..relaunch(name)
        }
    }

    #[test]
    fn progress_holds_working_until_cleared() {
        let reg = Registry::new();
        reg.reserve("g", own_relaunch("G"));
        let generation = generation_of(&reg, "g");
        reg.set_activity("g", generation, Some(Activity::Idle));
        assert_eq!(row(&reg, "g").activity, Some(Activity::Idle));
        // Working and indeterminate progress hold Working, and the quiet tick cannot set Idle.
        for state in [1, 3] {
            reg.mark("g", Mark::Progress(0), &away());
            reg.set_activity("g", generation, Some(Activity::Idle));
            reg.mark("g", Mark::Progress(state), &away());
            assert_eq!(row(&reg, "g").activity, Some(Activity::Working), "state {state}");
            reg.set_activity("g", generation, Some(Activity::Idle));
            assert_eq!(row(&reg, "g").activity, Some(Activity::Working), "state {state} tick");
            reg.set_activity("g", generation, Some(Activity::Working));
            assert_eq!(row(&reg, "g").activity, Some(Activity::Working));
        }
        // Clear, error and paused release the hold, and the ordinary fallback resumes.
        for state in [0, 2, 4] {
            reg.mark("g", Mark::Progress(1), &away());
            reg.mark("g", Mark::Progress(state), &away());
            reg.set_activity("g", generation, Some(Activity::Idle));
            assert_eq!(row(&reg, "g").activity, Some(Activity::Idle), "state {state}");
        }
        // The scanner never yields another state, but a stray one changes nothing.
        reg.mark("g", Mark::Progress(1), &away());
        reg.mark("g", Mark::Progress(9), &away());
        reg.set_activity("g", generation, Some(Activity::Idle));
        assert_eq!(row(&reg, "g").activity, Some(Activity::Working));
    }

    #[test]
    fn progress_is_ignored_by_hook_rows_plain_shells_and_ended_rows() {
        let reg = Registry::new();
        reg.reserve("hook", agent_relaunch("H"));
        reg.reserve("plain", relaunch("P"));
        reg.reserve("exited", own_relaunch("E"));
        reg.update_live("hook", |_| Some(live(LiveState::Idle)));
        reg.set_foreground("plain", generation_of(&reg, "plain"), Some(typed(None)));
        let before = reg.snapshot();
        for id in ["hook", "plain"] {
            reg.mark(id, Mark::Progress(1), &away());
        }
        assert_eq!(reg.snapshot(), before);
        assert_eq!(row(&reg, "hook").live, Some(live(LiveState::Idle)));
        assert_eq!(row(&reg, "hook").activity, None);
        assert_eq!(row(&reg, "plain").activity, None);
        // A hold from a row that later gets live status or ends is gone with it.
        reg.mark("exited", Mark::Progress(1), &away());
        reg.mark_exited("exited", generation_of(&reg, "exited"), 0);
        assert_eq!(row(&reg, "exited").activity, None);
        reg.begin_resume("exited").unwrap();
        reg.set_activity("exited", generation_of(&reg, "exited"), Some(Activity::Idle));
        assert_eq!(row(&reg, "exited").activity, Some(Activity::Idle));
    }

    #[test]
    fn an_agent_typed_in_a_shell_gets_the_fallback() {
        let reg = Registry::new();
        reg.reserve("typed", relaunch("T"));
        reg.reserve("vim", relaunch("V"));
        reg.reserve("idle", relaunch("I"));
        reg.reserve("paused", relaunch("P"));
        let generation = generation_of(&reg, "typed");
        reg.set_foreground("typed", generation, Some(typed(Some("mine"))));
        reg.set_foreground("vim", generation_of(&reg, "vim"), Some(typed(None)));
        reg.set_foreground("paused", generation_of(&reg, "paused"), Some(typed(Some("mine"))));
        reg.set_paused("paused", generation_of(&reg, "paused"), true);
        assert_eq!(reg.activity_candidates(), vec![("typed".to_string(), generation)]);

        reg.set_activity("typed", generation, Some(Activity::Working));
        assert_eq!(row(&reg, "typed").activity, Some(Activity::Working));
        reg.set_activity("vim", generation_of(&reg, "vim"), Some(Activity::Working));
        reg.set_activity("idle", generation_of(&reg, "idle"), Some(Activity::Working));
        assert_eq!(row(&reg, "vim").activity, None);
        assert_eq!(row(&reg, "idle").activity, None);

        // Progress holds it too, and the prompt coming back takes the activity and the hold away.
        reg.mark("typed", Mark::Progress(1), &away());
        reg.set_activity("typed", generation, Some(Activity::Idle));
        assert_eq!(row(&reg, "typed").activity, Some(Activity::Working));
        reg.mark("typed", Mark::Finished(Some(0)), &away());
        assert_eq!(row(&reg, "typed").foreground, None);
        assert_eq!(row(&reg, "typed").activity, None);
        assert!(reg.activity_candidates().is_empty());
        reg.set_activity("typed", generation, Some(Activity::Idle));
        assert_eq!(row(&reg, "typed").activity, None);
    }
}
