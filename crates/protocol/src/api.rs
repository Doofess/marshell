use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum Platform {
    Windows,
    Macos,
    Linux,
}

impl Platform {
    pub fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }
}

/// What the window needs to reach the core. Handed over by the Tauri command `core_endpoint`.
#[derive(Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
    pub platform: Platform,
}

/// Written by hand so the token never lands in a log or a panic message.
impl std::fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Endpoint")
            .field("port", &self.port)
            .field("token", &"<redacted>")
            .field("platform", &self.platform)
            .finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateSessionRequest {
    /// Full argv. Absent means the platform default shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shell: Option<Vec<String>>,
    /// Absent means the user's home directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cwd: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// True when the session runs as administrator through the elevated helper. Old JSON reads as false.
    #[serde(default)]
    pub elevated: bool,
    /// The profile this session was launched from. Absent means the default profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_id: Option<String>,
    /// "claude", "codex" or "antigravity". Absent means a plain shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub agent: Option<String>,
    /// Display name for the session. Absent means the core picks one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub name: Option<String>,
    /// Text typed into the agent once it starts. Absent means nothing is typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub prompt: Option<String>,
    /// The mode an agent session starts in. Absent starts it with no mode flags. A plain shell ignores it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mode: Option<SessionMode>,
    /// How the repo's `setup` ended, when the person started the agent after a setup that did not pass. Absent means none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub setup: Option<SetupResult>,
    /// A preset the agent starts with ("deepseek", on Claude Code only). Absent starts the agent as it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preset: Option<String>,
    /// The terminal's colour scheme right now. Absent means the core sets no `COLORFGBG`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub color_scheme: Option<ColorScheme>,
    /// The background the terminal draws right now, as `#rrggbb`, which its shell gets in `TERMINAL_BACKGROUND` (#344).
    /// Absent, or anything else, means the core sets none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_background: Option<String>,
    /// A sign-in or update tab for a company CLI. It takes no shell, agent, prompt, mode or preset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub cli_task: Option<CliTask>,
}

/// What a CLI-task tab runs. The core builds the command; the frontend never sends one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CliTaskKind {
    /// The CLI's own sign-in command.
    SignIn,
    /// The CLI's update command, by how it was installed.
    Update,
}

/// A sign-in or update tab for one company CLI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CliTask {
    /// "claude", "codex" or "antigravity".
    pub agent: String,
    pub kind: CliTaskKind,
}

/// How much an agent may do before it asks. The core turns it into the CLI's own flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum SessionMode {
    Manual,
    Plan,
    AutoEdit,
    FullAuto,
    Bypass,
    DontAsk,
}

/// Whether a terminal's background is dark or light.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum ColorScheme {
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreateSessionResponse {
    pub tab_id: String,
    /// What the person is told about what started, when it isn't what they asked for: History's Resume or Fork of an own
    /// agent's conversation that starts its harness instead, as the own agent no longer exists or no longer runs that
    /// harness's program (#526).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    /// The number of the process that started (`SessionInfo::generation`). Absent from an older core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub generation: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum SessionState {
    Running,
    Exited {
        /// The process exit code.
        code: i32,
    },
    /// A tab restored from layout.json whose process is not running: it ended in an earlier run of the app.
    Ended,
}

/// One session as the core lists it. The core owns the id, name and order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionInfo {
    pub tab_id: String,
    pub name: String,
    /// What the tab was launched as: "claude", "codex" or "antigravity", a recognised harness or an own agent. None means a
    /// plain shell. It never changes while the tab lives: Restart, Resume and the mode read it. What runs in the tab now
    /// is `harness`.
    pub agent: Option<String>,
    /// The harness running in the tab now, by the same ids as `agent`: the one the tab was launched as until it returns to
    /// its shell, else one the shell runs in front (the foreground watcher saw it, or its own reports said so). Absent while
    /// only the shell runs. The row's mark, colour, name, close prompt and Resume follow it; a recognised harness gets only
    /// its mark, colour and name. A tab that is not running keeps the harness that ran when it stopped, and a tab restored
    /// after a restart the one saved with it. Absent too from an app from before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub harness: Option<String>,
    pub profile_id: String,
    /// The launch directory: where the tab's process started. It never follows a `cd`; `current_dir` does.
    pub cwd: String,
    /// The current directory: where the tab is now, exactly as it was last reported (a WSL or Git Bash shell writes a
    /// POSIX path), and `cwd` while nothing has reported one. While a harness runs, the directory it reports wins over
    /// the shell's; once it exits, the shell's applies again. The core always sets it, and each change is pushed with
    /// the session list. A remote shell's report (over `ssh`) never moves it. A restart of the app lists a saved
    /// tab in its last current directory; a new process in the tab starts it again where that process starts. Absent
    /// only from an app from before it, which reads as `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current_dir: Option<String>,
    /// Set while the tab's shell runs an interactive `ssh` and no harness runs in front of it: the machine it is on and
    /// the remote shell's directory. A directory reported while it is set is the remote one, never `current_dir`.
    /// Never saved with the tab.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub ssh: Option<SshInfo>,
    /// The git repo root of `cwd` (the main checkout, for a task worktree), or `cwd` itself outside git.
    pub project: String,
    /// The project `current_dir` is in, by the Files tree's rule (#407): the root of the checkout that holds it (a
    /// linked worktree's own root, however deep in it the tab is), or the directory itself outside any checkout. Where
    /// `current_dir` is gone, the one the Files tree shows instead: the launch folder's. It follows `current_dir`, and
    /// each change is pushed with the session list. Absent while the core has yet to find it
    /// for the directory the tab is in now, while an `ssh` runs in front (`ssh`), and where the side pane can't open the
    /// directory (a network location, ADR 0008: a share or a mapped network drive, or a path with no form on this PC).
    /// A tab with anything in a WSL distro (a
    /// WSL tab, or a directory on a distro's share) has one only while its program runs and its distro is running:
    /// finding it never starts a distro. `project` stays the launch folder's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current_project: Option<String>,
    /// `current_dir` relative to `project`, for telling terminals of one name apart. Empty at the project's own folder
    /// (and with no project). Below the project it is the rest of the path, in `current_dir`'s own style of separators
    /// (`src\api`, or `src/api` for a WSL terminal), with no leading or trailing separator. Outside the project's
    /// folder (a terminal that left its repository, or a linked worktree elsewhere) it is `current_dir` in full. An app
    /// from before it sends none, which reads as empty.
    #[serde(default)]
    pub subfolder: String,
    /// The mode the process started in. None for a plain shell, or an agent started with no mode.
    pub mode: Option<SessionMode>,
    pub state: SessionState,
    /// What the shell is doing, from its prompt marks. Unknown without shell integration.
    pub command: CommandState,
    /// True while the core has frozen the process tree. Always false once the session has ended.
    #[serde(default)]
    pub paused: bool,
    /// The program a shell session is running in front of its shell, found by the core. None at the prompt, and None
    /// for a session launched as an agent until that agent has returned to its shell.
    #[serde(default)]
    pub foreground: Option<Foreground>,
    /// What an agent is doing, folded by the core from its hook events and status line. None for a
    /// plain shell, and for an agent whose live status is unavailable (see `status_note`).
    #[serde(default)]
    pub live: Option<LiveStatus>,
    /// Output activity of an agent row that has no `live`: the pty fallback. Never Needs you, Done or Error.
    #[serde(default)]
    pub activity: Option<Activity>,
    /// Why this agent row has no `live`: an unknown version, or the per-agent switch being off.
    #[serde(default)]
    pub status_note: Option<String>,
    /// True while the user has muted this session's notifications.
    #[serde(default)]
    pub muted: bool,
    /// True when the session runs as administrator through the elevated helper. Old JSON reads as false.
    #[serde(default)]
    pub elevated: bool,
    /// A terminal program asked for attention (OSC 9, OSC 777 or a bell) in a session without hook
    /// status. Cleared when the person types into the session or looks at it.
    #[serde(default)]
    pub attention: Option<Attention>,
    /// A hooked agent that repeats one tool call or goes quiet while Working. Never notifies.
    #[serde(default)]
    pub stuck: Option<Stuck>,
    /// The preset the agent was started with ("deepseek"), shown beside the agent. The row's `agent` stays "claude".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preset: Option<String>,
    /// The local ports the tab's own processes listen on, at most 8. A chip opens its loopback URL.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<PortChip>>")]
    pub ports: Vec<PortChip>,
    /// Set on a tab that runs a repo's `setup` or `run` script. Cleared when the tab restarts or reopens as a plain shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub script: Option<ScriptKind>,
    /// How the repo's `setup` ended, on the agent row started after it. Shown on the row only; a Restart or resume clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub setup: Option<SetupResult>,
    /// The note added to the agent's latest prompt, when it named an alias. Absent when that prompt named none. Only the
    /// aliases and their paths, never the prompt. A Restart or resume clears it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub references: Option<ReferenceNote>,
    /// The agent's finished turns in this terminal and how many the person has seen. Absent while no turn has finished.
    /// Kept for the life of the tab's process: a restart of the app, a Restart, a Resume and a Reopen start from none.
    #[serde(default, skip_serializing_if = "Turns::is_empty")]
    #[ts(optional, as = "Option<Turns>")]
    pub turns: Turns,
    /// The number of the tab's process, which its pty socket's PROCESS frame gives too (`frames::PROCESS`): of the one that
    /// starts from the moment a start begins, and of the last one once it has ended. No two processes share one, those of the
    /// core before a restart included, so a view that compares the two knows whether it reached the shell it was made for
    /// (#771). Absent for a tab restored from layout.json, until its Resume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub generation: Option<u64>,
}

/// A terminal's finished turns: an agent's turn counts when its row changes into Done or Error by the CLI's own report,
/// or when the CLI's status fold reports a failed turn. The terminal is unread while `seen` is below `finished`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Turns {
    pub finished: u32,
    /// Never above `finished`.
    pub seen: u32,
    /// When the oldest unread turn finished, in ms since the Unix epoch. None while nothing is unread. Mark unread sets
    /// it to the last turn's finish time.
    #[ts(type = "number | null")]
    pub oldest_unread_ms: Option<u64>,
}

impl Turns {
    /// No turn has finished.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

impl SessionInfo {
    /// True while the tab takes the person's text as a running session: its process runs and, on an agent row,
    /// the agent has not ended. An agent whose hooks reported SessionEnd counts as ended while its shell lives
    /// on; a later SessionStart (a `--resume` typed in the same tab) makes it running again. A plain shell, and an
    /// agent row with no `live`, follow the process. Whether the process itself runs (pausing, closing, the pty)
    /// is `state == SessionState::Running`, not this.
    pub fn running(&self) -> bool {
        self.state == SessionState::Running
            && !(self.agent.is_some() && self.live.as_ref().is_some_and(|l| l.state == LiveState::Ended))
    }
}

/// A terminal program's request for attention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Attention {
    /// The notification's text: trimmed, capped at 200 chars. None for a bare bell.
    pub message: Option<String>,
    /// When the first signal of this attention arrived. A flood keeps the first time.
    #[ts(type = "number")]
    pub since_ms: u64,
    /// True when the attention is an agent's own prompt that only the person can answer in the terminal: reported by
    /// the agent's status line, not by a hook's permission request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub limited: bool,
    /// Set when it is the harness's own wait, which it reports in its output (OSC 7501, #795): what it asks for.
    /// `message` then holds StackADE's words for that, never the harness's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub asked_for: Option<AskedFor>,
    /// True when no program called: a command ended in a shell tab that wasn't the selected one (#800). `message` then holds
    /// StackADE's words for that, and no banner or sound tells it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    #[ts(optional, as = "Option<bool>")]
    pub ended: bool,
}

/// What a harness that reports its own waits says it waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AskedFor {
    Permission,
    Question,
    SignIn,
    /// It didn't say, or said something StackADE doesn't know.
    Unsaid,
}

/// Why an agent looks stuck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum StuckReason {
    /// The same tool call with identical input, 9 times in 4 minutes.
    Repeat,
    /// Working with no hook event for 10 minutes.
    Quiet,
}

/// An agent that looks stuck, and since when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Stuck {
    pub reason: StuckReason,
    #[ts(type = "number")]
    pub since_ms: u64,
}

/// What an agent session is doing, as its hooks report it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum LiveState {
    Idle,
    Working,
    NeedsPermission,
    NeedsQuestion,
    Done,
    Error,
    Ended,
}

/// The last thing an agent said when it finished a turn, and when.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Recap {
    pub text: String,
    #[ts(type = "number")]
    pub at_ms: u64,
}

/// An agent session's live status. Percentages are whole numbers, 0 to 100; unknown is None.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LiveStatus {
    pub state: LiveState,
    /// Line 2 of the row, in Title Case, e.g. "Running Bash" or "Editing File". It names the tool, never the command
    /// or the file. Empty when there is nothing to say.
    pub phrase: String,
    /// What the tool in `phrase` works on, which the row leaves out: a command's first line, or the file being edited
    /// or read, cut at 200 characters. For the permission lane, which shows the command. Absent when `phrase` names no
    /// tool or the harness sent no such input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub detail: Option<String>,
    /// When `state` last changed.
    #[ts(type = "number")]
    pub since_ms: u64,
    pub recap: Option<Recap>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub context_pct: Option<u8>,
    pub five_hour_pct: Option<u8>,
    /// When the 5-hour window resets, in Unix seconds as Claude Code sends it.
    #[ts(type = "number | null")]
    pub five_hour_resets_at: Option<u64>,
    pub seven_day_pct: Option<u8>,
    pub subagents: u32,
    /// How many subagents have stopped since this status began (a new process starts it again at 0). The core
    /// only: the notifier tells a finished subagent from the main turn's Stop clearing the set. Never sent.
    #[serde(skip)]
    #[ts(skip)]
    pub subagents_finished: u32,
    /// The Done that `state` says came from background work (a subagent, a command, a scheduled prompt), not from a turn
    /// the person started. Only ever true of a Done. The core only, for the notifier, and never sent.
    #[serde(skip)]
    #[ts(skip)]
    pub woken: bool,
}

/// A row's output activity when its hooks say nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Activity {
    Working,
    Idle,
}

/// A local port a process in a tab listens on, as the tab shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PortChip {
    pub port: u16,
    /// `scheme://host:port/path` with a loopback host: `localhost`, `127.0.0.1` or `[::1]`.
    pub url: String,
}

/// What a shell session is running right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Foreground {
    /// The program's name, lowercase and without `.exe`, as the agent table knows it.
    pub program: String,
    /// The command line the shell reported: its first line, trimmed and capped at 200 chars.
    pub command_line: Option<String>,
    /// "claude", "codex" or "antigravity" when the program is a known agent CLI.
    pub agent: Option<String>,
}

/// A tab whose shell runs an interactive `ssh` (Windows OpenSSH, Git Bash's, or one `wsl … ssh` starts): the first one
/// in front of the shell, whatever it runs below it. Gone once that `ssh` leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SshInfo {
    /// The machine it connects to, as its command line names it. Absent when the command line names none that can be
    /// shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub target: Option<SshTarget>,
    /// Where the remote shell last said it is (OSC 3008, an OSC 7 or an OSC 9;9 while `ssh` runs), exactly as it said
    /// it. Absent while it has said nothing: StackADE never guesses a remote path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub directory: Option<String>,
}

/// Who and where an `ssh` connects to, as its command line says: the destination's host as typed (a host alias shows as
/// the alias), with the user and port ssh takes from that line (`user@`, `-l`, `-p`, `ssh://user@host:port`,
/// `-o User=`, `-o Port=`, the first of each). StackADE never runs `ssh -G` and never reads an SSH config file. The jump
/// host of `-J` is never the target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SshTarget {
    /// Absent when the command line names no user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub user: Option<String>,
    pub host: String,
    /// Absent when the command line names no port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub port: Option<u16>,
}

/// A shell session's command state, folded from OSC 133 marks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum CommandState {
    /// No prompt mark seen: no integration, or the shell hasn't drawn its first prompt.
    Unknown,
    /// At the prompt. `last_exit` is the most recent finished command's code, if the shell reports one.
    Prompt {
        last_exit: Option<i32>,
        /// Which prompt this is (#554): each prompt a shell reaches takes the app's next number, whatever its tab or
        /// process, so an empty Enter or a Ctrl+C that leaves `last_exit` as it was still changes it. Only whether it
        /// changed means anything. A prompt drawn again keeps its number. Absent only from an app from before it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        number: Option<u32>,
    },
    /// A command is running (an OSC 133 C mark arrived).
    Running,
}

/// GET /v1/sessions body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionsSnapshot {
    /// Open sessions in tab order.
    pub sessions: Vec<SessionInfo>,
    /// Recently closed sessions, newest first.
    pub closed: Vec<SessionInfo>,
    /// The sidebar's shell panel while it holds a shell that is not on the list: its terminal has no row until it is
    /// adopted, so its turns are told here ("Mark all terminals read" covers it). None while the panel has no shell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shell_panel: Option<ShellPanelTurns>,
    /// The conversations that still run in an open tab, as far as the core can tell (#647). History offers "Go to
    /// terminal" for one of them, and the core refuses to resume it. Beside the rows, since it says more than a row: a
    /// tab can run several, and one that runs behind the shell changes nothing on the row. Absent when none runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[ts(optional, as = "Option<Vec<TabConversation>>")]
    pub conversations: Vec<TabConversation>,
}

/// A conversation of a supported harness that runs in a tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TabConversation {
    /// The harness's id, as History names it: "claude", never an own agent's.
    pub agent: String,
    pub session_id: String,
    pub tab_id: String,
}

/// The shell panel's terminal and its turns, counted and seen as a row's are. Adopting it as a tab carries them over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShellPanelTurns {
    pub tab_id: String,
    pub turns: Turns,
}

/// One tab as layout.json remembers it. Enough to list it as Ended and to start it again with Resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SavedTab {
    pub tab_id: String,
    pub name: String,
    /// "claude", "codex" or "antigravity". None means a plain shell.
    pub agent: Option<String>,
    pub profile_id: String,
    /// The launch directory.
    pub cwd: String,
    /// The tab's current directory when it was saved (`SessionInfo::current_dir`): a restart lists the tab there. A
    /// layout.json from before this field existed has none, which reads as `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub current_dir: Option<String>,
    /// The mode it started in. A layout.json from before this field existed reads as None.
    #[serde(default)]
    pub mode: Option<SessionMode>,
    /// Whether the user muted this session's notifications. A layout.json from before this field existed reads as false.
    #[serde(default)]
    pub muted: bool,
    /// True when the session runs as administrator through the elevated helper. Old JSON reads as false.
    #[serde(default)]
    pub elevated: bool,
    /// The preset it started with. A layout.json from before this field existed reads as None. Never a key:
    /// a restart reads the key again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preset: Option<String>,
    /// The harness running in the tab when it was saved (`SessionInfo::harness`), for Resume: null when only its shell
    /// ran. A layout.json from before this field existed has none, which reads as the harness the tab was launched as
    /// (`agent`).
    #[serde(default, with = "present", skip_serializing_if = "Option::is_none")]
    #[ts(optional, as = "Option<Option<String>>")]
    pub harness: Option<Option<String>>,
    /// Whether someone chose the tab's name (typed in the launcher, a rename, or a name the start asked for): it then
    /// never follows the harness running in the tab. A layout.json from before this field existed has none: its tab
    /// counts as named unless its name is the one StackADE would have given it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub named: Option<bool>,
    /// The background its last shell started with (`TERMINAL_BACKGROUND`, #344), for a next start that is told none.
    /// Absent when that shell had none, and in a layout.json from before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_background: Option<String>,
}

/// A field that is there, null included: `Some(None)` for null, so a missing field (`None`, serde's default) stays
/// apart from one saved as null.
mod present {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(value: &Option<Option<String>>, serializer: S) -> Result<S::Ok, S::Error> {
        value.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Option<String>>, D::Error> {
        Option::<String>::deserialize(deserializer).map(Some)
    }
}

/// One place a file tab has shown: the path, where in it, and how.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaneEntry {
    pub path: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub col: Option<u32>,
    /// A PDF's page, from 1. An older layout.json reads as None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub page: Option<u32>,
    /// How far down that page the view starts, in ten-thousandths of its height (0 to 10000).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub top: Option<u32>,
    /// "rendered" or "source".
    pub view: String,
}

/// One tab of the side pane.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaneTab {
    /// Unique in its session: a-z, 0-9 and "-", 1 to 64 long.
    pub id: String,
    /// "file" or "browser".
    pub kind: String,
    pub history: Vec<PaneEntry>,
    pub index: u32,
    /// A browser tab's last title, for the strip before its page loads.
    #[serde(default)]
    pub title: Option<String>,
    /// Who opened it with `stade open`: an agent's id, or `shell`. None when the person opened it in the app.
    #[serde(default)]
    pub opened_by: Option<String>,
    /// True until the tab is first selected after `stade open` added or marked it.
    #[serde(default)]
    pub unseen: bool,
    /// A browser tab's chosen viewport: "phone", "tablet", "laptop" or "desktop". None is Responsive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub viewport: Option<String>,
    /// Some(true) for a preview tab, which the next file opened from the tree replaces. The app never writes false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preview: Option<bool>,
}

/// The body of a `stade open` request: one address or file for a session's side pane.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenRequest {
    /// A web address (http or https) or an absolute path.
    pub target: String,
    /// The caller's own `tab_id`, when it runs inside a session.
    #[serde(default)]
    pub from: Option<String>,
}

/// One queued open request, as the app sees it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaneOpen {
    #[ts(type = "number")]
    pub id: u64,
    /// The session whose side pane gets the tab.
    pub tab_id: String,
    /// "file" or "browser".
    pub kind: String,
    /// An address or an absolute path.
    pub target: String,
    /// Who asked: an agent's id, or `shell`.
    pub by: String,
    /// True for an open the core queued from an agent's hook.
    #[serde(default)]
    pub auto: bool,
}

/// The app's answer for one queued open request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaneOpenDone {
    #[ts(type = "number")]
    pub id: u64,
    /// None when the tab was opened. When the app refused it: "limit" (the session has its 32 tabs), "address"
    /// (the page would not open it) or "session" (the app has no such session).
    #[serde(default)]
    pub refused: Option<String>,
}

/// The app's answers to a batch of queued open requests.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaneOpensDone {
    pub done: Vec<PaneOpenDone>,
}

/// One session's tabs in the side pane.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SessionTabs {
    pub tabs: Vec<PaneTab>,
    pub active: Option<String>,
    /// The Browser panel's selected tab. A layout.json from before the panels reads as None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub active_browser: Option<String>,
    /// The file tree's saved state for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tree: Option<TreeState>,
    /// The Changes panel's comments and folds for this session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub changes: Option<ChangesDrafts>,
    /// The panel expanded over the pane and the terminal for this session: one of the shown panels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expanded_panel: Option<String>,
}

/// A session's file tree: its root and the open folders.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeState {
    pub root: String,
    /// Open folders relative to `root`, with "/" separators.
    pub expanded: Vec<String>,
}

/// The file tree's size and visibility, per window.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeView {
    pub hidden: bool,
    pub width: Option<u32>,
}

/// A file opened lately in a project.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RecentFile {
    pub project: String,
    pub path: String,
}

/// The side pane's stack of panels.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Panels {
    /// The panels shown while the pane is open: "browser" and "files", in that order, at least one.
    pub shown: Vec<String>,
    /// Each panel's weight in the stack's height: 1 to 100000; a panel with none has 10000.
    #[serde(default)]
    pub weights: BTreeMap<String, u32>,
}

/// The side pane: whether it shows, how wide, each session's tabs and the recent files.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PaneView {
    pub open: bool,
    pub width: Option<u32>,
    /// Keyed by the session's tab_id.
    pub sessions: BTreeMap<String, SessionTabs>,
    /// Newest first.
    pub recent: Vec<RecentFile>,
    /// The stack of panels. A layout.json from before the panels reads as None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub panels: Option<Panels>,
    /// The file tree's visibility and width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tree: Option<TreeView>,
}

/// How the window was laid out: the selected tab, the sidebar and the side pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ViewLayout {
    /// Always one entry: the selected tab, or None. A file from before slice 6q-1 can hold up to four; the core keeps only the focused one.
    pub panes: Vec<Option<String>>,
    /// Index into `panes` of the terminal on screen: always 0 while `panes` holds one entry.
    pub active: u32,
    /// "expanded", "rail" or "focus".
    pub sidebar: String,
    pub sidebar_width: u32,
    pub shell_hidden: bool,
    pub grouped: bool,
    /// The palette's recent commands, newest first: at most 5 command ids.
    #[serde(default)]
    pub recent_commands: Vec<String>,
    /// The side pane. A layout.json from before slice 6q-2 reads as an empty, closed pane.
    #[serde(default)]
    pub pane: PaneView,
}

impl Default for ViewLayout {
    fn default() -> Self {
        Self {
            panes: vec![None],
            active: 0,
            sidebar: "expanded".into(),
            sidebar_width: 288,
            shell_hidden: false,
            grouped: false,
            recent_commands: Vec::new(),
            pane: PaneView::default(),
        }
    }
}

/// The last profile and agent picked for a folder in the launcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LauncherChoice {
    pub profile_id: String,
    pub agent: Option<String>,
    /// A counter that says which folder was used last: the newest choice has the highest number.
    /// A layout.json from before this field existed reads as 0.
    #[serde(default)]
    pub seq: u32,
    /// The mode last used here. Never Full auto or Bypass. A layout.json from before this field reads as None.
    #[serde(default)]
    pub mode: Option<SessionMode>,
    /// The preset last used here. A layout.json from before this field reads as None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub preset: Option<String>,
}

/// The whole of layout.json.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct LayoutDoc {
    pub tabs: Vec<SavedTab>,
    pub view: ViewLayout,
    /// Keyed by folder path.
    pub launcher: BTreeMap<String, LauncherChoice>,
}

/// The 409 body when Resume cannot start a tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ResumeError {
    pub reason: String,
}

/// Which conversation a copied resume command continues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ResumeForm {
    /// One conversation, by the CLI's session id.
    ById,
    /// The CLI's own "last conversation in this folder": no id is known.
    ContinueLast,
    /// A new conversation: the session never wrote one, so there is nothing to continue.
    Fresh,
}

/// GET /v1/sessions/{tab}/resume-command and GET /v1/history/{agent}/{session_id}/resume-command reply: one line
/// that changes to the session's folder and starts its CLI again, for the person to paste into a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ResumeCommand {
    pub command: String,
    pub form: ResumeForm,
    /// What the person is told about the command, when it doesn't start what the conversation ran as: History's copy of
    /// an own agent's conversation that starts its harness instead (#526).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// POST /v1/history/{agent}/{session_id}/open-outside reply, when the console doesn't start what the conversation ran
/// as: an own agent's conversation that opens in its harness instead (#526). Otherwise the route answers 204 with no body,
/// as before.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OpenedOutside {
    pub note: String,
}

/// GET /v1/sessions/{tab}/resume-plan reply: what Resume on the tab will run, exactly, for the bar to show before the
/// click (#410). Every stopped tab has one, a shell tab's included. The core decides it; the bar shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ResumePlan {
    pub start: ResumeStart,
    /// The directory it starts in, as it was recorded (a WSL or Git Bash path as its shell wrote it). Absent when the tab
    /// has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub directory: Option<String>,
    /// The directory Resume would have started in, which no longer exists. The shell then starts in the launch directory
    /// (`directory`), and a harness never starts anywhere else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub gone: Option<String>,
    /// What the bar says before the plan, in whole sentences, when Resume starts something else than what ran, or
    /// somewhere else than where it was (#410's rulings 18 and 20): the harness's conversation is gone or the harness
    /// isn't installed, so the shell starts; the recorded directory is gone or a network location, so the shell starts
    /// in the launch directory. Absent when Resume brings back what ran where it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// What a Resume starts (`ResumePlan`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum ResumeStart {
    /// The supported harness that ran in the tab when it stopped, or the own agent the tab was launched as: `command`
    /// is the line the tab's shell runs as its launch command, as a person would type it. Nothing is typed.
    Harness {
        harness: String,
        command: String,
        form: ResumeForm,
        /// The mode it starts in, absent when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[ts(optional)]
        mode: Option<SessionMode>,
    },
    /// The tab's shell, started again: no harness ran when it stopped, or a recognised one, whose conversations StackADE
    /// doesn't keep. `profile` is the shell profile's name.
    Shell { profile: String },
}

/// POST /v1/sessions/{tab}/restart body: start an agent session again in another mode.
///
/// An unknown field is refused, because a click that still sends the plan a live tab's Resume bar once showed (`shown`,
/// gone with #607) asked for that plan: read as a plain Restart, it would end the tab's shell unasked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
#[ts(export)]
pub struct RestartRequest {
    /// The mode it starts again in. Absent: none, as for a tab launched with none; an administrator agent then starts in
    /// Manual (slice 6j2 decision 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub mode: Option<SessionMode>,
    pub cols: u16,
    pub rows: u16,
    /// The background the terminal draws right now (`CreateSessionRequest::terminal_background`). Absent: the one the
    /// tab's last shell started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_background: Option<String>,
}

/// One task: a git worktree on its own branch, made by StackADE.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Task {
    pub id: String,
    pub name: String,
    pub branch: String,
    pub base_branch: String,
    /// The main checkout the worktree belongs to.
    pub repo_root: String,
    /// The worktree folder.
    pub path: String,
    /// Milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub created_ms: u64,
    /// The worktree folder is gone (deleted by hand). Set by GET /v1/tasks when it answers; such a
    /// task can only be removed. Stored as false, and a file without it reads as false.
    #[serde(default)]
    pub folder_missing: bool,
}

/// POST /v1/tasks/plan body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaskPlanRequest {
    /// A folder inside the repository.
    pub cwd: String,
    /// Raw text or a prompt; the core makes the task name from it.
    pub name: String,
}

/// POST /v1/tasks body: the plan request plus the commands the user was shown. The core plans again and refuses
/// when its commands differ, so only what was shown runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaskCreateRequest {
    /// A folder inside the repository.
    pub cwd: String,
    /// Raw text or a prompt; the core makes the task name from it.
    pub name: String,
    /// The commands from the plan the user confirmed.
    pub commands: Vec<String>,
}

/// What creating a task would do, shown before it runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaskPlan {
    pub name: String,
    pub branch: String,
    pub base_branch: String,
    pub repo_root: String,
    pub path: String,
    /// The git commands, as the user reads them.
    pub commands: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangedFile {
    pub path: String,
    /// "added", "modified", "deleted", "renamed" or "untracked".
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TaskChanges {
    pub files: Vec<ChangedFile>,
    pub diff: String,
    pub truncated: bool,
    pub ahead: u32,
    pub uncommitted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MergeRequest {
    pub message: String,
    pub remove: bool,
    /// The commands the user was shown. A merge refuses to run when planning again gives others.
    /// Ignored when only planning.
    pub commands: Vec<String>,
    /// The warnings the user was shown, under the same rule (the sessions a removal closes).
    /// Ignored when only planning.
    pub warnings: Vec<String>,
    /// The teardown script the user was shown (only a merge that also removes has one), under the same rule.
    /// Ignored when only planning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub teardown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct MergePlan {
    pub commands: Vec<String>,
    /// What the merge would close or lose, shown with the commands: the sessions a removal closes.
    pub warnings: Vec<String>,
    pub blocker: Option<String>,
    /// The repo's trusted `teardown` script, run in the worktree before a removal that follows the merge.
    /// None when the merge keeps the worktree, there is none, or the repo's scripts aren't allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub teardown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum MergeOutcome {
    /// `removal_note`: why the worktree was kept when a removal was asked for, in one sentence.
    /// `notes`: what went wrong with the teardown, if anything; the worktree was removed anyway.
    Merged {
        removed: bool,
        removal_note: Option<String>,
        #[serde(default)]
        notes: Vec<String>,
    },
    Conflict {
        files: Vec<String>,
    },
    Failed {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RemovePlan {
    pub commands: Vec<String>,
    pub warnings: Vec<String>,
    pub sessions: u32,
    /// The repo's trusted `teardown` script, run in the worktree before the git commands. None when
    /// there is none or the repo's scripts aren't allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub teardown: Option<String>,
}

/// POST /v1/tasks/{id}/remove body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RemoveRequest {
    /// The commands the user was shown. Removing refuses to run when planning again gives others.
    pub commands: Vec<String>,
    /// The warnings the user was shown, under the same rule: what would be lost is part of what
    /// they agreed to.
    pub warnings: Vec<String>,
    /// The teardown script the user was shown, under the same rule.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub teardown: Option<String>,
}

/// POST /v1/tasks/{id}/remove success body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RemoveResult {
    /// What went wrong with the teardown, if anything, in sentences. The worktree was removed anyway.
    pub notes: Vec<String>,
}

/// POST /v1/sessions/{tab}/input body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InputRequest {
    pub text: String,
}

/// POST /v1/sessions/{tab}/fill and /send body: text for the session's prompt line. Like `InputRequest`, it never
/// presses Enter, and it refuses every control character, so the text can't submit itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FillRequest {
    pub text: String,
    /// Hold the text back until the agent is ready for it (for a session that has only just started). It is
    /// refused with `ResumeError { reason: "not_ready" }` when that takes more than 30 s.
    pub wait: bool,
}

/// POST /v1/sessions/{tab}/send's answer (200) when nothing was typed and the caller copies the text instead: the
/// harness in front may take typed text as the answer to a card StackADE can't see (#464). The body is a
/// `FillRequest`; the text typed is answered 204, and a refusal 409 as for `fill`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SendCopy {
    /// The program to paste the text into, by its own name ("Grok Build").
    pub paste_into: String,
}

/// POST /v1/sessions/{tab}/resolve body: text that may name files, such as paths from terminal output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ResolveRequest {
    /// At most 64, each at most 1024 characters.
    pub candidates: Vec<String>,
}

/// POST /v1/sessions/{tab}/resolve reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ResolveResponse {
    /// One entry per candidate, in order: the absolute path of an existing regular file, or null.
    pub paths: Vec<Option<String>>,
}

/// GET /v1/files/stat reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileStat {
    #[ts(type = "number")]
    pub size: u64,
    /// Last modification, in milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub modified_ms: u64,
    /// Why a save would be refused: `own`, `managed` or `attribute`. None when the file can be saved.
    #[serde(default)]
    pub read_only: Option<String>,
}

/// GET /v1/files/stat's 404 body: there is no file to open at the path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileMissing {
    /// The file is known to be gone. False when it may be there and only couldn't be opened: locked, not permitted, or
    /// on a drive or share that isn't there.
    pub gone: bool,
}

/// PUT /v1/files/content and POST /v1/files/unsave reply: the file as the write left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileSaved {
    #[ts(type = "number")]
    pub size: u64,
    /// Last modification, in milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub modified_ms: u64,
    /// The SHA-256 of the bytes now on disk, in lowercase hex.
    pub hash: String,
    /// The snapshot of the bytes the write replaced. None when the save created the file, or wrote nothing.
    #[serde(default)]
    pub snapshot: Option<String>,
}

/// The 409 body of a save or an unsave: what the disk holds now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileConflict {
    /// The SHA-256 of the file on disk, or None when there is no file.
    #[serde(default)]
    pub hash: Option<String>,
}

/// POST /v1/files/unsave body: put back what the save named by `snapshot` replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileUnsave {
    pub path: String,
    pub snapshot: String,
}

/// POST /v1/files/merge body: three texts of one file, each with `\n` line endings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileMerge {
    /// The text the person's edits started from.
    pub base: String,
    /// The person's text.
    pub mine: String,
    /// The text the file holds on disk now.
    pub disk: String,
}

/// POST /v1/files/merge reply: the disk's changes folded into the person's text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileMerged {
    /// Lines changed on both sides sit between `<<<<<<< mine`, `=======` and `>>>>>>> disk`.
    pub text: String,
    /// How many conflicts this merge wrote into the text.
    pub conflicts: u32,
}

/// The unsaved edits to one file, kept in StackADE's home.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Draft {
    pub path: String,
    /// The editor's text.
    pub text: String,
    /// The text the edits started from: the file as last loaded or saved.
    pub base_text: String,
    /// The SHA-256 of the file's bytes the edits started from. None when they started from no file.
    #[serde(default)]
    pub base_hash: Option<String>,
    /// `utf-8`, `utf-8-bom`, `utf-16le` or `utf-16be`.
    pub encoding: String,
    /// `lf` or `crlf`.
    pub eol: String,
    /// The last edit, in milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub edited_ms: u64,
}

/// One row of GET /v1/drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftInfo {
    pub path: String,
    #[ts(type = "number")]
    pub edited_ms: u64,
}

/// GET /v1/drafts reply, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftList {
    pub drafts: Vec<DraftInfo>,
}

/// POST /v1/sessions/{tab}/attachments reply: where the image was saved and how to name it to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AttachmentSaved {
    /// The file name, `<unix ms>.png`, or `<unix ms>-2.png` and up when that name was taken.
    pub name: String,
    /// The absolute path of the saved file.
    pub path: String,
    /// The text to put in the agent's prompt so it reads the image.
    pub reference: String,
}

/// POST /v1/screenshots reply: the name the picture was saved under in the Downloads folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ScreenshotSaved {
    /// The file name the core made, `<host> <YYYY-MM-DD HHMMSS>.png`, with ` (2)` and up when that name was taken.
    pub name: String,
}

/// POST /v1/sessions/{tab}/paste body: paste a saved attachment's reference and a comment into the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PasteRequest {
    /// The `name` from `AttachmentSaved`.
    pub attachment: String,
    /// The comment to follow the reference; may be empty. No control characters, at most 2000 characters.
    pub text: String,
}

/// POST /v1/sessions/{tab}/paste-paths body: paste dropped files and folders into the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PastePathsRequest {
    /// 1 to 32 absolute paths that exist, each a file or a folder. No control characters and no `"`.
    pub paths: Vec<String>,
}

/// POST /v1/sessions/{tab}/paste-paths reply (200) when some of the paths were left out and the others were typed. The
/// reply is 204 when every path was typed. A WSL tab can't open a file on a network share or in another distro, so those
/// are never typed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PastePathsSkipped {
    /// The paths that were not typed, in the order they came, each with the reason.
    pub skipped: Vec<SkippedPath>,
}

/// One path a paste left out, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SkippedPath {
    /// The path as it was sent.
    pub path: String,
    /// One plain sentence: why the terminal can't open it.
    pub reason: String,
}

/// GET /v1/sessions/{tab}/files reply: the files of the session's project, for quick open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FileList {
    /// The folder the paths are relative to.
    pub root: String,
    /// Relative paths with `/` separators.
    pub files: Vec<String>,
    /// True when the list was cut short at the file cap or the time limit.
    pub truncated: bool,
    /// The tab's directory as its shell reported it, however the core opened it (a WSL shell's `/home/me` is read
    /// through its share, and `/mnt/d/x` through `D:\x`). The launch folder's text when the reported one is gone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shown: Option<String>,
    /// One plain sentence when the tab's directory is gone and the root is the folder it started in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// POST /v1/sessions/{tab}/tree body: the folders of the session's project to list, one level each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeRequest {
    /// 1 to 64 folders.
    pub dirs: Vec<TreeAsk>,
}

/// One folder asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeAsk {
    /// Relative to the project root, with `/` separators. "" is the root.
    pub dir: String,
    /// The stamp of the last reply for this folder. An equal stamp answers `same`.
    #[ts(type = "number | null")]
    pub stamp: Option<u64>,
}

/// POST /v1/sessions/{tab}/tree reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeReply {
    /// The project root the folders are relative to.
    pub root: String,
    /// One per ask, in order.
    pub dirs: Vec<TreeDir>,
    /// The files the checkout has changed, for the tree's marks.
    #[serde(default)]
    pub changes: Vec<ChangeMark>,
    /// As `FileList::shown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shown: Option<String>,
    /// As `FileList::note`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// How a file differs from the base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DiffStatus {
    Modified,
    Added,
    Deleted,
    Renamed,
    Untracked,
}

/// Why a file's diff isn't shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum DiffNote {
    Binary,
    Large,
}

/// One changed file in the Changes panel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DiffFile {
    pub path: String,
    pub old_path: Option<String>,
    pub status: DiffStatus,
    pub note: Option<DiffNote>,
}

/// What a Changes reply holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ChangesKind {
    Same,
    Listed,
    NoRepo,
    Refused,
    Failed,
}

/// POST /v1/sessions/{tab}/changes body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangesRequest {
    /// The stamp of the last reply. An equal stamp answers `same`.
    pub stamp: Option<String>,
    pub hide_whitespace: bool,
}

/// POST /v1/sessions/{tab}/changes reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangesReply {
    pub kind: ChangesKind,
    pub stamp: String,
    /// The checkout (Listed, Same, Failed) or the plain folder (NoRepo, Refused), as the core spells it.
    pub folder: String,
    /// The checkout is not the launch folder's: the shell moved.
    pub moved: bool,
    /// None when detached or unborn.
    pub branch: Option<String>,
    /// The 7-character id when detached.
    pub detached: Option<String>,
    /// "origin/main", "main" or a task's base. None: no base found.
    pub base: Option<String>,
    /// The base shares no history with HEAD.
    pub unrelated: bool,
    pub ahead: u32,
    pub uncommitted: bool,
    pub files: Vec<DiffFile>,
    pub diff: String,
    pub truncated: bool,
    /// Untracked files past the cap.
    pub more_new: u32,
    /// The look for untracked files took too long and was cut: some may be missing.
    pub new_cut: bool,
    /// Refused and Failed: the sentence.
    pub reason: Option<String>,
    /// The full commit id of `HEAD`.
    pub head: Option<String>,
    /// The pull request's base branch, when GitHub has it and this checkout does not.
    pub pr_base_unfetched: Option<String>,
    /// The tab's directory as its shell reported it (`FileList::shown`). On Refused, `folder` is this text too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shown: Option<String>,
    /// One plain sentence when the tab's directory is gone and the checkout is the folder it started in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// A changed file, marked in the file tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangeMark {
    /// Relative to `TreeReply.root`, with `/` separators.
    pub path: String,
    pub status: DiffStatus,
}

/// POST /v1/sessions/{tab}/review body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewRequest {
    pub base: Option<String>,
}

/// The text that asks an agent to review the changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewReply {
    pub typed: String,
}

/// POST /v1/sessions/{tab}/comments body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommentsRequest {
    pub text: String,
}

/// How the comments reach the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CommentsForm {
    Paste,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CommentsReply {
    pub form: CommentsForm,
    pub path: Option<String>,
}

/// POST /v1/sessions/{tab}/github body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GithubRequest {
    pub fresh: bool,
}

/// What the pull request bar shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum GithubKind {
    Off,
    None,
    NoGh,
    SignedOut,
    Unreachable,
    NotFound,
    RateLimited,
    DefaultBranch,
    Ready,
}

/// How a pull request can be merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PullState {
    Open,
    Draft,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum Readiness {
    Ready,
    Checking,
    Conflicts,
    Blocked,
    Behind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ReviewNeed {
    None,
    Required,
    ChangesRequested,
    Approved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CheckKind {
    Run,
    Status,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CheckState {
    Failed,
    Cancelled,
    Running,
    Waiting,
    Passed,
    Neutral,
    Skipped,
}

/// One CI check of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CiCheck {
    pub kind: CheckKind,
    pub state: CheckState,
    pub name: String,
    pub workflow: Option<String>,
    pub url: Option<String>,
    #[ts(type = "number | null")]
    pub run_id: Option<u64>,
    #[ts(type = "number | null")]
    pub started_ms: Option<u64>,
    #[ts(type = "number | null")]
    pub completed_ms: Option<u64>,
}

/// A pull request as the bar shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PullStatus {
    pub id: String,
    pub number: u32,
    pub title: String,
    pub url: String,
    pub state: PullState,
    pub base: String,
    pub head: String,
    pub readiness: Readiness,
    pub review: ReviewNeed,
    pub checks: Vec<CiCheck>,
    pub more_checks: u32,
    pub auto_merge: Option<MergeMethod>,
    pub can_auto_merge: bool,
}

/// POST /v1/sessions/{tab}/github reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct GithubReply {
    pub kind: GithubKind,
    pub checkout: String,
    pub host: String,
    /// "owner/name".
    pub repo: String,
    pub branch: Option<String>,
    pub default_branch: Option<String>,
    pub fork_of: Option<String>,
    pub compare_url: Option<String>,
    pub pull: Option<PullStatus>,
    /// The newest pull request, when it was closed unmerged.
    pub closed: Option<u32>,
    pub on_github: bool,
    pub to_push: u32,
    pub github_ahead: bool,
    pub can_write: bool,
    pub merge_methods: Vec<MergeMethod>,
    pub auto_merge_allowed: bool,
    /// The id of a push of this checkout that is running.
    pub push: Option<String>,
    /// Why StackADE won't push here (origin pushes elsewhere).
    pub push_blocked: Option<String>,
    pub reason: Option<String>,
    #[ts(type = "number")]
    pub next_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PushPlanRequest {
    pub create: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct OutgoingCommit {
    pub id: String,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PushPlan {
    pub checkout: String,
    pub branch: String,
    pub head: String,
    pub moved: bool,
    pub on_github: bool,
    pub to_push: u32,
    pub commits: Vec<OutgoingCommit>,
    pub more: u32,
    pub uncommitted: u32,
    pub base: String,
    pub title: String,
    pub body: String,
    pub refusal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PushRequest {
    pub checkout: String,
    pub branch: String,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PushStarted {
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PushState {
    Running,
    Pushed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PushProgress {
    pub state: PushState,
    #[ts(type = "number")]
    pub start: u64,
    pub lines: Vec<String>,
    #[ts(type = "number")]
    pub total: u64,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatePull {
    pub checkout: String,
    pub title: String,
    pub body: String,
    pub base: String,
    pub draft: bool,
    pub branch: String,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct CreatedPull {
    pub number: u32,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PullMergeRequest {
    pub checkout: String,
    pub number: u32,
    pub method: MergeMethod,
    pub head: String,
    pub id: String,
    pub auto: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum PullActionKind {
    Ready,
    Draft,
    CancelAutoMerge,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PullAction {
    pub checkout: String,
    pub id: String,
    pub number: u32,
    pub action: PullActionKind,
}

/// A typed request to an agent about the pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum AskRequest {
    FixCheck {
        copy: bool,
        number: u32,
        name: String,
        workflow: Option<String>,
        url: Option<String>,
        #[ts(type = "number | null")]
        run_id: Option<u64>,
    },
    OpenPull {
        copy: bool,
    },
    SwitchAndPull {
        copy: bool,
        number: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum AskForm {
    Typed,
    Copy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AskReply {
    pub form: AskForm,
    pub text: String,
}

/// Which side of the diff a comment sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum CommentSide {
    New,
    Old,
}

/// A review comment saved with the session's Changes drafts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DraftComment {
    pub id: String,
    pub path: String,
    pub side: CommentSide,
    pub start: u32,
    pub end: u32,
    pub rows: u32,
    pub first: String,
    pub hash: String,
    pub quote: Vec<String>,
    pub text: String,
}

/// A session's Changes panel state kept between runs: the comments, the base they were made against and the folded files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ChangesDrafts {
    pub checkout: String,
    pub base: Option<String>,
    pub comments: Vec<DraftComment>,
    pub folds: BTreeMap<String, bool>,
    /// GitHub threads and notes waiting in the send.
    #[serde(default)]
    pub picked: Vec<PickedComment>,
    /// The threads and notes that already went to the agent.
    #[serde(default)]
    pub sent: Vec<SentComment>,
}

/// A GitHub thread or note (`id`, its node id) of pull request `number`, waiting in the send with the user's note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PickedComment {
    pub id: String,
    pub number: u32,
    pub note: String,
}

/// A thread or note that went to the agent when it held `count` comments.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SentComment {
    pub id: String,
    pub number: u32,
    pub count: u32,
}

/// What a commented diff row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum HunkRowKind {
    Add,
    Del,
    Context,
}

/// One row of the diff a review thread was written on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct HunkRow {
    pub kind: HunkRowKind,
    pub text: String,
}

/// One comment of a review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ThreadComment {
    #[ts(type = "number")]
    pub id: u64,
    pub author: String,
    pub bot: bool,
    /// Cleaned Markdown.
    pub body: String,
    pub hidden_removed: bool,
    pub cut: bool,
    #[ts(type = "number | null")]
    pub created_ms: Option<u64>,
    pub url: Option<String>,
}

/// A review thread of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReviewThread {
    pub id: String,
    pub path: String,
    pub side: CommentSide,
    /// A comment on the whole file: no rows and no lines.
    pub file: bool,
    /// The lines at the pull request's head commit. None for a file comment and an outdated thread.
    pub start: Option<u32>,
    pub end: Option<u32>,
    /// The lines in the diff the first comment was written on.
    pub original_start: Option<u32>,
    pub original_end: Option<u32>,
    pub resolved: bool,
    pub outdated: bool,
    pub can_resolve: bool,
    pub can_unresolve: bool,
    pub can_reply: bool,
    /// The commented rows of that diff, first to last.
    pub rows: Vec<HunkRow>,
    pub comments: Vec<ThreadComment>,
    pub more_comments: u32,
    /// Comments GitHub hides (minimized), left out of `comments`.
    pub minimized: u32,
}

/// What a pull request note is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum NoteKind {
    Review,
    Comment,
}

/// What a review decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ReviewVerdict {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

/// A review or a conversation comment of a pull request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PullNote {
    pub id: String,
    pub kind: NoteKind,
    pub verdict: Option<ReviewVerdict>,
    pub author: String,
    pub bot: bool,
    pub body: String,
    pub hidden_removed: bool,
    pub cut: bool,
    #[ts(type = "number | null")]
    pub created_ms: Option<u64>,
    pub url: Option<String>,
}

/// POST /v1/sessions/{tab}/github/threads reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct PullThreads {
    pub number: u32,
    /// The signed-in user's login.
    pub viewer: String,
    pub threads: Vec<ReviewThread>,
    pub more_threads: u32,
    pub notes: Vec<PullNote>,
    pub more_notes: bool,
}

/// POST /v1/sessions/{tab}/github/threads request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ThreadsRequest {
    pub checkout: String,
    pub id: String,
    pub number: u32,
}

/// What a thread action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ThreadActionKind {
    Resolve,
    Unresolve,
    Reply,
}

/// A write to one review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ThreadAction {
    pub checkout: String,
    pub id: String,
    pub number: u32,
    pub thread: String,
    pub action: ThreadActionKind,
    /// The reply's text; None for the other two.
    pub body: Option<String>,
}

/// The answer for one asked folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeDir {
    pub dir: String,
    pub state: TreeDirState,
    /// The folder's modification time in milliseconds. 0 when it was not listed.
    #[ts(type = "number")]
    pub stamp: u64,
    /// Folders and links first, then files. Empty unless `state` is `listed`.
    pub entries: Vec<TreeEntry>,
    /// How many entries the 5,000 cap left out.
    pub more: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum TreeDirState {
    Listed,
    Same,
    Gone,
    Refused,
}

/// One entry of a listed folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct TreeEntry {
    pub name: String,
    pub kind: TreeEntryKind,
    /// True when git ignores it, or its folder is ignored.
    pub ignored: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum TreeEntryKind {
    File,
    Folder,
    Link,
}

/// POST /v1/sessions/{tab}/search body: plain text to find in the session's project files. A body, so
/// the text stays out of URLs and logs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchRequest {
    /// 2 to 200 characters on one line.
    pub q: String,
}

/// POST /v1/sessions/{tab}/search reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchReply {
    /// The project root the paths are relative to.
    pub root: String,
    /// Files with a match, sorted by path.
    pub files: Vec<SearchFile>,
    /// Why the search stopped before it had read everything. Null when it finished.
    pub cut: Option<SearchCut>,
    /// As `FileList::shown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub shown: Option<String>,
    /// As `FileList::note`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// What stopped a search early.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum SearchCut {
    /// It stopped at 1,000 matching lines.
    Lines,
    /// It stopped after 3,000 ms.
    Time,
}

/// A file with matching lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchFile {
    /// Relative to the root, with `/` separators.
    pub path: String,
    pub lines: Vec<SearchLine>,
}

/// A matching line, cut to a readable length.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchLine {
    /// The line's number, from 1.
    pub line: u32,
    /// The line's text in order, split at every match.
    pub parts: Vec<SearchPart>,
}

/// A piece of a matching line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SearchPart {
    pub text: String,
    /// True for the text that matched.
    pub hit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RenameRequest {
    pub name: String,
}

/// POST /v1/sessions/reopen body. The whole body is optional.
#[derive(Debug, Clone, Default, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReopenRequest {
    /// The closed session to reopen. Absent means the most recently closed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tab_id: Option<String>,
    /// The background the terminal draws right now (`CreateSessionRequest::terminal_background`). Absent: the one the
    /// tab's last shell started with.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_background: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReorderRequest {
    /// Every open tab id, in the new order.
    pub tab_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ShellFamily {
    PowerShell,
    Cmd,
    Posix,
    Wsl,
}

/// A shell the user can launch sessions in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Full argv.
    pub command: Vec<String>,
    pub family: ShellFamily,
    /// Folder the shell starts in. None means the default folder.
    pub cwd: Option<String>,
    /// Extra environment variables as (name, value) pairs.
    pub env: Vec<(String, String)>,
    /// Start plain shell sessions through StackADE's init script (prompt marks, command status).
    #[serde(default = "default_true")]
    pub shell_integration: bool,
    /// This profile's terminal theme: "dark", "light" or an imported theme's id.
    /// Absent means the app's terminal theme setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_theme: Option<String>,
    /// True for profiles found on this machine and not edited by the user.
    pub detected: bool,
}

fn default_true() -> bool {
    true
}

/// POST /v1/profiles/integration body: what integration would do for this profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct IntegrationInfo {
    pub applies: bool,
    /// Why it doesn't apply; None when it does.
    pub reason: Option<String>,
    /// Where the script lives, for the read-only view.
    pub script_path: Option<String>,
    /// The script text (for cmd, the PROMPT value; for WSL, the dispatcher).
    pub script: Option<String>,
}

/// Why a shell can't start an agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ShellAgentProblem {
    /// The agent isn't installed in that shell (not on its PATH).
    NotInstalled,
    /// StackADE doesn't drive the agent in that shell.
    NotDrivenHere,
    /// Command Prompt can't start a program whose path has a space.
    PathHasSpace,
}

/// One catalog agent as a shell sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShellAgent {
    pub id: String,
    /// None when the shell can start the agent.
    pub problem: Option<ShellAgentProblem>,
    /// More about `problem`, as a sentence to show, when StackADE has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
}

/// GET /v1/profiles/{id}/agents body: the agents a shell profile can start.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShellAgents {
    pub profile_id: String,
    /// False when the shell couldn't be asked (a WSL distro that didn't answer); `agents` is empty then.
    pub reached: bool,
    /// One entry per catalog agent, in catalog order, presets excluded.
    pub agents: Vec<ShellAgent>,
}

/// GET/PUT /v1/profiles body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProfilesDoc {
    pub profiles: Vec<Profile>,
    pub default_id: String,
}

/// The app's light or dark look. Follow system tracks the operating system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum AppTheme {
    #[default]
    FollowSystem,
    Dark,
    Light,
}

/// High contrast: follow the system setting, or force it on or off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum ContrastMode {
    #[default]
    FollowSystem,
    On,
    Off,
}

/// The size of the app's own text (the terminal font size is separate).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum TextSize {
    #[default]
    Default,
    Large,
    Larger,
}

/// The terminal's font. `family: None` means the bundled font.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct TerminalFont {
    pub family: Option<String>,
    pub size: u16,
}

impl Default for TerminalFont {
    fn default() -> Self {
        Self { family: None, size: 13 }
    }
}

/// One font family installed on this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InstalledFont {
    /// The name people know it by ("JetBrainsMono Nerd Font").
    pub name: String,
    /// Every other name it answers to ("JetBrainsMono NF").
    pub other_names: Vec<String>,
    /// True when its plain letters, digits and signs are all as wide as one another.
    pub fixed_width: bool,
}

/// GET /v1/fonts body.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct InstalledFonts {
    /// False when the fonts can't be listed here (another system, or the listing failed); `families` is empty then.
    pub listed: bool,
    /// Each family once, by name.
    pub families: Vec<InstalledFont>,
}

/// A terminal colour scheme. Every colour is `#rrggbb`, lower case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct TerminalColors {
    pub foreground: String,
    pub background: String,
    pub cursor: String,
    pub selection: String,
    /// The 16 ANSI colours, black first.
    pub ansi: Vec<String>,
}

/// A colour scheme the user imported from another terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct ImportedTheme {
    pub id: String,
    pub name: String,
    /// "windows-terminal", "iterm2" or "vscode".
    pub source: String,
    pub colors: TerminalColors,
}

/// How the app and its terminals look.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Appearance {
    pub theme: AppTheme,
    pub contrast: ContrastMode,
    pub text_size: TextSize,
    /// "follow-app", "dark", "light" or the id of an imported theme.
    pub terminal_theme: String,
    pub terminal_font: TerminalFont,
    pub imported_themes: Vec<ImportedTheme>,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            theme: AppTheme::default(),
            contrast: ContrastMode::default(),
            text_size: TextSize::default(),
            terminal_theme: "follow-app".into(),
            terminal_font: TerminalFont::default(),
            imported_themes: Vec::new(),
        }
    }
}

/// GET/PUT /v1/settings body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct Settings {
    pub appearance: Appearance,
    /// True once the user has seen the network warning that comes with the first Pause.
    pub pause_warned: bool,
    /// True once the user has been through (or dismissed) the first-run onboarding.
    pub onboarded: bool,
    /// Whether closing hides the window to the tray. None until the user chooses.
    pub close_to_tray: Option<bool>,
    /// Agent ids whose live status is switched off; their rows use the pty fallback.
    pub status_off: Vec<String>,
    /// Which events notify, and how.
    pub notifications: NotifySettings,
    /// Whether StackADE keeps its own copy of the conversations Claude Code and Codex ran outside it.
    pub history_import: bool,
    /// Images are kept up to this many GB (1024-based). None is no size limit.
    pub history_limit_gb: Option<u32>,
    /// Images older than this many days are removed. None keeps them forever.
    pub history_limit_days: Option<u32>,
    /// A folder that holds an exact copy of the history, in a "StackADE history" folder of its own. None is no backup.
    pub history_backup_dir: Option<String>,
    /// Where the shell panel and new sessions start when nothing else names a folder. None is StackADE's own folder.
    pub default_folder: Option<String>,
    /// Whether the one-time question about the default folder was answered (a folder chosen, or Not now). Asked only
    /// when StackADE's own folder can't be made or written, and never again once this is true.
    pub default_folder_asked: bool,
    /// The Browser panel's settings.
    pub browser: BrowserSettings,
    /// The Files panel's settings.
    pub files: FilesSettings,
    /// The Changes panel's settings.
    pub changes: ChangesSettings,
    /// Whether a right-click in a terminal pastes the clipboard's text. Absent is off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub right_click_pastes: Option<bool>,
}

/// The Changes panel's settings, in `settings.json` under `changes`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct ChangesSettings {
    pub hide_whitespace: bool,
    pub wrap: bool,
    /// Show the pull request bar, which asks GitHub. On unless turned off.
    pub pull_requests: bool,
    /// Show a pull request's resolved and outdated review comments in the diff.
    pub resolved_comments: bool,
}

impl Default for ChangesSettings {
    fn default() -> Self {
        Self {
            hide_whitespace: false,
            wrap: false,
            pull_requests: true,
            resolved_comments: false,
        }
    }
}

/// How long a page keeps its cookies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum CookieRule {
    /// Kept between runs.
    #[default]
    Always,
    /// Kept until StackADE quits.
    UntilQuit,
    /// Never kept: private pages.
    Never,
}

/// The Browser panel's settings, in `settings.json` under `browser`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct BrowserSettings {
    /// A Ctrl+click on a link in a terminal opens it in the Browser panel.
    pub terminal_links: bool,
    /// An HTML file an agent writes opens in the Browser panel.
    pub open_agent_html: bool,
    pub cookies: CookieRule,
}

impl Default for BrowserSettings {
    fn default() -> Self {
        Self {
            terminal_links: true,
            open_agent_html: true,
            cookies: CookieRule::default(),
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            pause_warned: false,
            onboarded: false,
            close_to_tray: None,
            status_off: Vec::new(),
            notifications: NotifySettings::default(),
            history_import: true,
            history_limit_gb: None,
            history_limit_days: None,
            history_backup_dir: None,
            default_folder: None,
            default_folder_asked: false,
            browser: BrowserSettings::default(),
            files: FilesSettings::default(),
            changes: ChangesSettings::default(),
            right_click_pastes: None,
        }
    }
}

/// GET /v1/default-folder: the default folder as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct DefaultFolder {
    /// The folder's full path. None when this core has none (then starts use the home folder).
    pub path: Option<String>,
    /// Whether a folder is there now.
    pub exists: bool,
    /// Whether the person chose it in Settings. False for StackADE's own folder.
    pub chosen: bool,
    /// Whether the window should ask for a folder now: StackADE's own folder couldn't be made or written at start,
    /// Settings names none and the question wasn't answered before. Until it is, starts use the home folder.
    pub needs_choice: bool,
    /// StackADE's own folder, the one in use, is there but can't be written to, so the question and Settings say that
    /// rather than that the folder couldn't be made or isn't there. Set whether or not the question was answered.
    pub unwritable: bool,
}

/// POST /v1/shell-panel body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShellPanelRequest {
    /// The focused session's folder. None with no session: the profile's folder, else the default folder.
    #[serde(default)]
    pub cwd: Option<String>,
    /// The focused tab. A panel that starts fresh opens in this tab's current directory, when the core may open it, and
    /// else in `cwd`. A panel already running stays where it is. None, or a tab the core doesn't list: `cwd` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tab_id: Option<String>,
    pub cols: u16,
    pub rows: u16,
    /// The background the Sidebar Shell's terminal draws right now (`CreateSessionRequest::terminal_background`), for a
    /// shell that starts. Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_background: Option<String>,
}

/// POST /v1/shell-panel answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ShellPanelResponse {
    pub tab_id: String,
    /// The folder the panel's shell started in.
    pub cwd: String,
    /// The profile the panel's shell runs, the same on a reattach to a running shell. Absent from an older core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_id: Option<String>,
    /// That profile's display name, such as "PowerShell 7".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub profile_name: Option<String>,
    /// The number of the panel's shell (`SessionInfo::generation`), the same on a reattach and as the tab it is opened as.
    /// Absent from an older core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional, type = "number")]
    pub generation: Option<u64>,
}

/// Where the file tree sits beside the open file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "kebab-case")]
#[ts(export)]
pub enum TreePosition {
    #[default]
    Automatic,
    Left,
    Right,
}

/// The Files panel's settings, in `settings.json` under `files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct FilesSettings {
    pub preview_tabs: bool,
    pub auto_save: bool,
    pub tab_indents: bool,
    /// On by default: every file wraps. When off, Markdown and plain text still wrap and code does not.
    pub word_wrap: bool,
    pub indent_guides: bool,
    pub whitespace: bool,
    pub scroll_past_end: bool,
    /// 2, 4 or 8.
    pub tab_size: u8,
    pub tree_position: TreePosition,
}

impl Default for FilesSettings {
    fn default() -> Self {
        Self {
            preview_tabs: true,
            auto_save: false,
            tab_indents: true,
            word_wrap: true,
            indent_guides: true,
            whitespace: false,
            scroll_past_end: false,
            tab_size: 4,
            tree_position: TreePosition::default(),
        }
    }
}

/// How one kind of event notifies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct NotifyChannel {
    pub banner: bool,
    pub sound: bool,
}

impl Default for NotifyChannel {
    fn default() -> Self {
        Self {
            banner: true,
            sound: true,
        }
    }
}

/// Hours in which notifications are held back, as "HH:MM" 24-hour strings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct QuietHours {
    pub enabled: bool,
    pub start: String,
    pub end: String,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start: "22:00".into(),
            end: "08:00".into(),
        }
    }
}

/// The notification settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
#[ts(export)]
pub struct NotifySettings {
    pub needs_you: NotifyChannel,
    pub done: NotifyChannel,
    pub error: NotifyChannel,
    /// True when a subagent finishing plays a sound.
    pub subagent_sound: bool,
    pub quiet_hours: QuietHours,
    /// True when OSC 9, OSC 777 and bells from sessions without hooks raise a banner and sound.
    pub terminal_alerts: bool,
}

impl Default for NotifySettings {
    fn default() -> Self {
        let on = NotifyChannel::default();
        Self {
            needs_you: on,
            done: on,
            error: on,
            subagent_sound: false,
            quiet_hours: QuietHours::default(),
            terminal_alerts: true,
        }
    }
}

/// What the user is looking at, as the UI reports it to the core.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct UiView {
    pub window_focused: bool,
    /// The terminals drawn at their last line with no hiding view over them: the main area's and the shell panel's.
    pub visible_tabs: Vec<String>,
    /// The terminal the main area draws, whatever its scroll and whether the window has focus. None while a hiding view
    /// covers the main area. An app from before it sends none.
    #[serde(default)]
    pub main_tab: Option<String>,
    /// The selected terminal, also while a hiding view covers the main area, where `main_tab` is None (#800): what a
    /// command's end goes by, and nothing else. An app that doesn't say sends none, and `main_tab` then stands for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub selected_tab: Option<String>,
}

/// A file the core found for the user to import from (the core only reads it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FoundFile {
    pub path: String,
    pub text: String,
}

/// A project folder offered by the launcher.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProjectInfo {
    pub path: String,
    pub name: String,
    pub branch: Option<String>,
    /// Milliseconds since the Unix epoch.
    #[ts(type = "number")]
    pub last_used_ms: u64,
}

/// How a `setup` tab ended, and which tab it was.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct SetupResult {
    pub tab_id: String,
    pub outcome: SetupOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[ts(export)]
pub enum SetupOutcome {
    Passed,
    Failed {
        code: i32,
    },
    /// The tab was closed before it finished.
    Closed,
}

/// Which of a repo's `stackade.json` scripts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum ScriptKind {
    Setup,
    Run,
    Teardown,
}

/// A checkout's `stackade.json`, read and resolved for this OS.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RepoScripts {
    /// The checkout's own root (a linked worktree's, not the main repo's).
    pub root: String,
    /// `<root>/stackade.json`.
    pub file: String,
    /// SHA-256 of the file's bytes. None when there is no file or it is too large to read.
    pub hash: Option<String>,
    pub setup: Option<String>,
    pub run: Option<String>,
    pub teardown: Option<String>,
    /// Whether the person allowed exactly this file for this repo.
    pub trusted: bool,
    /// Why the file can't be used. None when there is no file or it is fine.
    pub problem: Option<String>,
}

/// `POST /v1/scripts/allow`: allow the repo's scripts exactly as the person was shown them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AllowScriptsRequest {
    /// Any folder inside the checkout.
    pub cwd: String,
    /// The file's hash, as `RepoScripts.hash` showed it.
    pub hash: String,
}

/// `POST /v1/scripts/run`: start `setup` or `run` as a session, only for a file the person allowed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct RunScriptRequest {
    /// Any folder inside the checkout.
    pub cwd: String,
    pub script: ScriptKind,
    /// The file's hash, as `RepoScripts.hash` showed it.
    pub hash: String,
    /// The terminal's size. 80 by 24 when missing.
    #[serde(default)]
    #[ts(optional)]
    pub cols: Option<u16>,
    #[serde(default)]
    #[ts(optional)]
    pub rows: Option<u16>,
    /// The background the terminal draws right now (`CreateSessionRequest::terminal_background`). Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub terminal_background: Option<String>,
}

/// A folder the launcher was given as text, as the core found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct FolderInfo {
    /// The folder's canonical path.
    pub path: String,
    pub name: String,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Resize {
    pub cols: u16,
    pub rows: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Health {
    pub app: String,
    pub version: String,
}

/// One alias of a project: a name the person types in a prompt, and the file or folder it means.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct Alias {
    pub name: String,
    /// Relative to the project root, `/`-separated.
    pub path: String,
}

/// An alias as the Projects section shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct AliasInfo {
    pub name: String,
    pub path: String,
    /// Whether the path is found inside the project. A path that isn't is shown as broken and never sent.
    pub exists: bool,
}

/// A project's references: the toggle and its aliases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ProjectReferences {
    pub root: String,
    pub enabled: bool,
    pub aliases: Vec<AliasInfo>,
}

/// `PUT /v1/references`: replaces a project's toggle and aliases.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReferencesUpdate {
    pub root: String,
    pub enabled: bool,
    pub aliases: Vec<Alias>,
}

/// The note added to a prompt that named aliases, and the names it covers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[ts(export)]
pub struct ReferenceNote {
    pub names: Vec<String>,
    pub note: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_has_no_default_folder() {
        assert_eq!(Settings::default().default_folder, None);
    }

    #[test]
    fn a_shell_panel_request_without_a_folder_reads() {
        let none: ShellPanelRequest = serde_json::from_str(r#"{"cols":80,"rows":24}"#).unwrap();
        assert_eq!(none.cwd, None);
        let some: ShellPanelRequest = serde_json::from_str(r#"{"cwd":"C:/x","cols":80,"rows":24}"#).unwrap();
        assert_eq!(some.cwd.as_deref(), Some("C:/x"));
        assert_eq!(some.tab_id, None);
        let tab: ShellPanelRequest = serde_json::from_str(r#"{"tab_id":"t1","cols":80,"rows":24}"#).unwrap();
        assert_eq!(tab.tab_id.as_deref(), Some("t1"));
    }

    #[test]
    fn ask_request_reads_its_kind_tag() {
        let json =
            r#"{"kind":"fix_check","copy":false,"number":182,"name":"build","workflow":null,"url":null,"run_id":null}"#;
        let ask: AskRequest = serde_json::from_str(json).unwrap();
        assert!(matches!(
            ask,
            AskRequest::FixCheck {
                number: 182,
                copy: false,
                run_id: None,
                ..
            }
        ));
        let open: AskRequest = serde_json::from_str(r#"{"kind":"open_pull","copy":true}"#).unwrap();
        assert_eq!(open, AskRequest::OpenPull { copy: true });
    }

    #[test]
    fn github_kind_is_snake_case() {
        assert_eq!(serde_json::to_string(&GithubKind::NoGh).unwrap(), "\"no_gh\"");
        assert_eq!(
            serde_json::to_string(&GithubKind::DefaultBranch).unwrap(),
            "\"default_branch\""
        );
    }

    #[test]
    fn endpoint_debug_redacts_the_token() {
        let ep = Endpoint {
            port: 1234,
            token: "secret-token".into(),
            platform: Platform::Linux,
        };
        let s = format!("{ep:?}");
        assert!(!s.contains("secret-token"), "{s}");
        assert!(s.contains("token: \"<redacted>\""), "{s}");
        assert!(s.contains("port: 1234"), "{s}");
    }

    #[test]
    fn session_state_serializes_tagged() {
        let json = serde_json::to_string(&SessionState::Exited { code: 2 }).unwrap();
        assert_eq!(json, r#"{"kind":"exited","code":2}"#);
        let json = serde_json::to_string(&SessionState::Running).unwrap();
        assert_eq!(json, r#"{"kind":"running"}"#);
    }

    #[test]
    fn notify_settings_and_ui_view_round_trip() {
        let mut n = NotifySettings::default();
        n.done.sound = false;
        n.subagent_sound = true;
        n.quiet_hours.enabled = true;
        let json = serde_json::to_string(&n).unwrap();
        assert_eq!(serde_json::from_str::<NotifySettings>(&json).unwrap(), n);
        assert_eq!(
            serde_json::from_str::<NotifySettings>("{}").unwrap(),
            NotifySettings::default()
        );
        let view = UiView {
            window_focused: true,
            visible_tabs: vec!["a".into(), "b".into()],
            main_tab: None,
            selected_tab: None,
        };
        let json = serde_json::to_string(&view).unwrap();
        assert_eq!(
            json,
            r#"{"window_focused":true,"visible_tabs":["a","b"],"main_tab":null}"#
        );
        assert_eq!(serde_json::from_str::<UiView>(&json).unwrap(), view);
    }

    #[test]
    fn session_info_without_attention_or_stuck_deserializes() {
        let json = r#"{"tab_id":"a","name":"A","agent":null,"profile_id":"cmd","cwd":"C:/w","project":"C:/w","subfolder":"","mode":null,"state":{"kind":"running"},"command":{"kind":"unknown"}}"#;
        let info = serde_json::from_str::<SessionInfo>(json).unwrap();
        assert_eq!(info.attention, None);
        assert_eq!(info.stuck, None);
    }

    /// #800: the field that tells a command's end from a call only adds. A call's JSON is what it was.
    #[test]
    fn only_a_commands_end_says_ended() {
        let call = r#"{"message":"Build done","since_ms":5,"limited":false}"#;
        let mut attention = serde_json::from_str::<Attention>(call).unwrap();
        assert!(!attention.ended);
        assert_eq!(
            serde_json::to_string(&attention).unwrap(),
            r#"{"message":"Build done","since_ms":5}"#
        );
        attention.ended = true;
        let json = serde_json::to_string(&attention).unwrap();
        assert_eq!(json, r#"{"message":"Build done","since_ms":5,"ended":true}"#);
        assert_eq!(serde_json::from_str::<Attention>(&json).unwrap(), attention);
    }

    /// A newer `stade` CLI reads the snapshot of an app started before `subfolder` existed.
    #[test]
    fn session_info_without_subfolder_deserializes() {
        let json = r#"{"tab_id":"a","name":"A","agent":null,"profile_id":"cmd","cwd":"C:/w","project":"C:/w","mode":null,"state":{"kind":"running"},"command":{"kind":"unknown"}}"#;
        assert_eq!(serde_json::from_str::<SessionInfo>(json).unwrap().subfolder, "");
    }

    #[test]
    fn stuck_reason_serializes_snake_case() {
        let s = Stuck {
            reason: StuckReason::Repeat,
            since_ms: 5,
        };
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"reason":"repeat","since_ms":5}"#
        );
    }

    #[test]
    fn elevated_defaults_to_false_in_old_json() {
        let tab = r#"{"tab_id":"a","name":"A","agent":null,"profile_id":"cmd","cwd":"C:/w"}"#;
        assert!(!serde_json::from_str::<SavedTab>(tab).unwrap().elevated);
        let req = r#"{"cols":80,"rows":24}"#;
        assert!(!serde_json::from_str::<CreateSessionRequest>(req).unwrap().elevated);
    }

    #[test]
    fn saved_tab_without_muted_deserializes_false() {
        let json = r#"{"tab_id":"a","name":"A","agent":null,"profile_id":"cmd","cwd":"C:/w"}"#;
        assert!(!serde_json::from_str::<SavedTab>(json).unwrap().muted);
    }

    /// A saved tab's harness tells three cases apart: a harness ran, only the shell ran (null), and a layout.json from
    /// before the field (absent), which Resume reads as what the tab was launched as.
    #[test]
    fn a_saved_tabs_harness_keeps_null_apart_from_absent() {
        let read = |extra: &str| {
            let json =
                format!(r#"{{"tab_id":"a","name":"A","agent":"claude","profile_id":"cmd","cwd":"C:/w"{extra}}}"#);
            serde_json::from_str::<SavedTab>(&json).unwrap()
        };
        assert_eq!(read("").harness, None);
        assert_eq!(read(r#","harness":null"#).harness, Some(None));
        assert_eq!(read(r#","harness":"codex""#).harness, Some(Some("codex".into())));
        for tab in [read(""), read(r#","harness":null"#), read(r#","harness":"codex""#)] {
            let back: SavedTab = serde_json::from_str(&serde_json::to_string(&tab).unwrap()).unwrap();
            assert_eq!(back, tab);
        }
        assert_eq!(read("").named, None);
        assert_eq!(read(r#","named":false"#).named, Some(false));
    }

    #[test]
    fn session_info_without_muted_deserializes_false() {
        let info = SessionInfo {
            tab_id: "a".into(),
            name: "n".into(),
            agent: None,
            harness: None,
            profile_id: "p".into(),
            cwd: "c".into(),
            current_dir: None,
            ssh: None,
            project: "c".into(),
            current_project: None,
            subfolder: String::new(),
            mode: None,
            state: SessionState::Running,
            command: CommandState::Unknown,
            paused: false,
            foreground: None,
            live: None,
            activity: None,
            status_note: None,
            muted: true,
            elevated: false,
            attention: None,
            stuck: None,
            preset: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
            generation: None,
        };
        let mut value = serde_json::to_value(&info).unwrap();
        value.as_object_mut().unwrap().remove("muted");
        let back: SessionInfo = serde_json::from_value(value).unwrap();
        assert!(!back.muted);
    }

    #[test]
    fn running_follows_the_process_and_an_ended_agent() {
        let row = |state, agent: Option<&str>, live: Option<LiveState>| {
            let mut v = serde_json::json!({
                "tab_id": "a", "name": "n", "agent": agent, "profile_id": "p", "cwd": "c",
                "project": "c", "subfolder": "", "mode": null, "state": { "kind": "running" }, "command": { "kind": "unknown" },
            });
            if let Some(l) = live {
                v["live"] = serde_json::json!({
                    "state": l, "phrase": "", "since_ms": 0, "recap": null, "model": null, "effort": null,
                    "context_pct": null, "five_hour_pct": null, "five_hour_resets_at": null,
                    "seven_day_pct": null, "subagents": 0, "subagents_finished": 0,
                });
            }
            let mut info: SessionInfo = serde_json::from_value(v).unwrap();
            info.state = state;
            info
        };
        assert!(row(SessionState::Running, Some("claude"), None).running());
        assert!(!row(SessionState::Running, Some("claude"), Some(LiveState::Ended)).running());
        assert!(row(SessionState::Running, Some("claude"), Some(LiveState::Idle)).running());
        assert!(row(SessionState::Running, None, None).running());
        assert!(!row(SessionState::Exited { code: 0 }, Some("claude"), Some(LiveState::Idle)).running());
        assert!(!row(SessionState::Ended, None, None).running());
    }

    #[test]
    fn ended_state_serializes_as_kind_ended() {
        assert_eq!(
            serde_json::to_string(&SessionState::Ended).unwrap(),
            r#"{"kind":"ended"}"#
        );
    }

    #[test]
    fn view_layout_default_matches_plan() {
        let view = ViewLayout::default();
        assert_eq!(view.sidebar_width, 288);
        assert_eq!(view.panes, vec![None::<String>]);
        assert!(!view.grouped);
    }

    #[test]
    fn profile_without_shell_integration_loads_as_on() {
        let p: Profile = serde_json::from_str(
            r#"{"id":"pwsh","name":"PowerShell","command":["pwsh.exe"],"family":"power_shell","cwd":null,"env":[],"detected":true}"#,
        )
        .unwrap();
        assert!(p.shell_integration);
    }

    #[test]
    fn command_state_serializes_tagged() {
        let at = |number| CommandState::Prompt {
            last_exit: Some(1),
            number,
        };
        let json = serde_json::to_string(&at(Some(7))).unwrap();
        assert_eq!(json, r#"{"kind":"prompt","last_exit":1,"number":7}"#);
        // An app from before the number (#554) sends none, and one that has none sends what it did.
        let old = r#"{"kind":"prompt","last_exit":1}"#;
        assert_eq!(serde_json::from_str::<CommandState>(old).unwrap(), at(None));
        assert_eq!(serde_json::to_string(&at(None)).unwrap(), old);
        let json = serde_json::to_string(&CommandState::Running).unwrap();
        assert_eq!(json, r#"{"kind":"running"}"#);
    }

    #[test]
    fn create_request_old_shape_still_parses() {
        let req: CreateSessionRequest = serde_json::from_str(r#"{"cols":80,"rows":24}"#).unwrap();
        assert_eq!((req.cols, req.rows), (80, 24));
        assert!(req.shell.is_none() && req.cwd.is_none());
        assert!(req.profile_id.is_none() && req.agent.is_none());
        assert!(req.name.is_none() && req.prompt.is_none());
        assert!(req.mode.is_none());
        assert!(req.cli_task.is_none());
    }

    #[test]
    fn cli_task_is_snake_case() {
        let req: CreateSessionRequest =
            serde_json::from_str(r#"{"cols":80,"rows":24,"cli_task":{"agent":"claude","kind":"sign_in"}}"#).unwrap();
        assert_eq!(
            req.cli_task,
            Some(CliTask {
                agent: "claude".into(),
                kind: CliTaskKind::SignIn
            })
        );
        assert_eq!(serde_json::to_string(&CliTaskKind::Update).unwrap(), r#""update""#);
    }

    #[test]
    fn session_mode_is_kebab_case() {
        let req: CreateSessionRequest = serde_json::from_str(r#"{"cols":80,"rows":24,"mode":"auto-edit"}"#).unwrap();
        assert_eq!(req.mode, Some(SessionMode::AutoEdit));
        assert_eq!(serde_json::to_string(&SessionMode::FullAuto).unwrap(), r#""full-auto""#);
        assert_eq!(serde_json::to_string(&SessionMode::DontAsk).unwrap(), r#""dont-ask""#);
        assert_eq!(
            serde_json::from_str::<SessionMode>(r#""dont-ask""#).unwrap(),
            SessionMode::DontAsk
        );
    }

    #[test]
    fn create_request_color_scheme_is_kebab_case() {
        let req: CreateSessionRequest =
            serde_json::from_str(r#"{"cols":80,"rows":24,"color_scheme":"light"}"#).unwrap();
        assert_eq!(req.color_scheme, Some(ColorScheme::Light));
        let req: CreateSessionRequest = serde_json::from_str(r#"{"cols":80,"rows":24}"#).unwrap();
        assert_eq!(req.color_scheme, None);
    }

    #[test]
    fn profile_terminal_theme_is_optional() {
        let p: Profile = serde_json::from_str(
            r#"{"id":"pwsh","name":"PowerShell","command":["pwsh.exe"],"family":"power_shell","cwd":null,"env":[],"detected":true}"#,
        )
        .unwrap();
        assert_eq!(p.terminal_theme, None);
        // Absent stays absent when written back.
        assert!(!serde_json::to_string(&p).unwrap().contains("terminal_theme"));
    }
}
