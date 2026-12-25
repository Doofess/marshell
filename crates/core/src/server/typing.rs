//! "Allow Marshell to Input" (ADR 0007, #411, #450): the one path on which Marshell types a line into a tab and runs it.
//!
//! Only Marshell's own window reaches it, through `Typist`, which the supervisor hands to the app shell in process: no
//! route of the token-guarded API, nor the `marshell` CLI or the skill, which call those routes, comes here. The toggle
//! is off by default and `PUT /v1/settings` can't change it (`server::settings::put`); `Typist::set_allow_input` can.
//!
//! A write goes ahead only when every one of these holds, and is refused otherwise:
//! - the toggle is on and the feature is on the allow list (`ALLOW_LIST`);
//! - the text is one line of printable text;
//! - the terminal is a tab with a row (never the shell panel's), and isn't an administrator tab, paused, ended, held (a
//!   permission request, a question or a harness's own prompt), or running a harness;
//! - the shell is at its own attested prompt (#434's nonce): the last change of what it does was an attested A; no
//!   process the shell started still runs but its own start, which only Git Bash's launcher has, pinned by its pid and
//!   creation time, with the exact chain a launched harness's line leaves under it (`OwnStart`; the owner's
//!   ruling 16: a lost C leaves a program run since at the prompt, and one left in the background, an `ssh.exe &` or a
//!   `Start-Process -NoNewWindow` REPL, reads the same console input); no process its tree lost (its parent exited)
//!   shares its console; and its processes can be read. In a WSL tab Windows sees only `wsl.exe`, so in place of the
//!   tree the shell's own nonce-attested answer counts, with `wsl.exe` having no Windows child and nothing else on its
//!   console (the owner's ruling 2 of 2026-12-11);
//! - the shell's program file is one Marshell's integration loads into (`INTEGRATED_SHELLS`);
//! - nothing went into the tab since the shell's latest attested prompt but focus reports and replies to its queries
//!   (the owner's ruling 2 of 2026-12-12): a half-typed key no shell reports (a lone Esc, Ctrl+V, an open Ctrl+R
//!   search) refuses, in every shell, until Ctrl+C or Enter brings a fresh prompt;
//! - the shell's latest attested prompt offered Marshell's input keys, and the shell itself answers its query key
//!   `ready` (#450, `Session::type_at_prompt`): its line is empty with the cursor at 0, the prompt is the primary one, it
//!   is in no Vi command mode, pager, search or menu, and every key typed before the query was read first. cmd has no
//!   keys, so it is refused.
//!
//! The line then goes in through the shell's own editor from the one-shot file under `MARSHELL_HOME/run/` (PowerShell:
//! `PSConsoleReadLine::Insert`; bash: `READLINE_LINE`), and runs on Marshell's accept key, which runs only the line it
//! armed, unchanged.
//! The person's input is held for the whole write. Each write logs a line and pushes `TypedNotice` for the tab's notice.

use super::AppState;
use super::sessions::Ask;
use crate::pty::{InputRefusal, OwnStart, PromptReading, Session, Spent};
use marshell_protocol::api::{
    InputFeature, LiveState, ResumePlan, SessionInfo, SessionState, ShellFamily, TypedNotice, TypedRefusal,
    TypedRefusalKind,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// The features that may type, each by name (ADR 0007): a new one needs its own entry and the owner's word.
/// The shell panel's `cd` was dropped by the owner on 2026-12-09.
pub(crate) const ALLOW_LIST: &[InputFeature] = &[InputFeature::ResumeHarness];

/// The longest line typed, in chars: a resume command or a `cd` with a long folder fits.
const MAX_CHARS: usize = 4000;

/// How long the shell has to answer each input key. A shell at its prompt answers in milliseconds, but a busy PC (a full
/// test run measured it) or the first run of a PowerShell handler can take a second or more; one busy in a handler, or
/// gone, doesn't answer, and the write is refused. The person's keys wait meanwhile.
pub(crate) const ANSWER_TIMEOUT: Duration = Duration::from_secs(5);

/// Why Marshell didn't type. Each is a sentence the window can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// "Allow Marshell to Input" is off.
    Off,
    /// The feature isn't on the allow list.
    NotListed,
    /// The text is empty, holds a control character or is too long.
    Text,
    NoTerminal,
    Elevated,
    Paused,
    Ended,
    /// A permission request, a question or a harness's own prompt waits on the person.
    Held,
    /// A harness runs in the tab.
    Harness,
    /// The shell isn't at its own attested prompt, or it ran something while Marshell asked.
    NotAtPrompt,
    /// The shell doesn't offer Marshell's input keys (#450): cmd, a program Marshell has no script for, or a shell whose
    /// integration didn't load or lost its binding, with the reason it gave, if any.
    NoInput(Option<String>),
    /// Command Prompt has no input keys (the owner's ruling 4, 2026-12-10).
    CommandPrompt,
    /// zsh, fish and a WSL tab take no line yet: #450's later stages (the owner's ruling 3, 2026-12-10).
    NotYet,
    /// The tab started while "Allow Marshell to Input" was off, so its shell was given no file for Marshell's line.
    StartedOff,
    /// Text is on the shell's line.
    Typed,
    /// The person typed into the tab since its shell's last prompt (the owner's ruling 2 of 2026-12-12).
    TypedSince,
    /// Marshell's own line at this prompt hasn't finished: a second write would join it.
    Pending,
    /// The shell didn't answer an earlier write at this prompt, so its keys can't be trusted until its next prompt.
    Unanswered,
    /// Marshell's own line at this prompt didn't run (its insert or accept was refused, or its insert went unanswered),
    /// and its keys can't be trusted until the shell's next prompt, which doesn't come on its own.
    NotRun,
    /// The shell answered that its line isn't ready, for this reason (`no-vicmd`, `no-nested`).
    NotReady(String),
    /// The shell didn't answer Marshell's key.
    NoAnswer,
    /// The shell didn't answer Marshell's accept key: the line may have run (the owner's ruling 5, 2026-12-10). The
    /// write is still logged and its notice sent.
    MayHaveRun,
    /// The shell refused Marshell's accept key after its prompt was drawn again or a line ran since the insert, for a
    /// reason that can't say where Marshell's line went: it may have run (review round 3, Minor 1). Logged and noticed
    /// as `MayHaveRun` is.
    PromptMoved,
    /// Marshell couldn't write the file its line goes in.
    File,
    /// The shell's processes can't be read.
    Unreadable,
    /// A program the shell started since its prompt still runs.
    Started,
    /// An interactive `ssh` runs in the tab.
    Ssh,
    /// The tab is starting again.
    Starting,
    /// Resume (b) is for a live tab whose launched harness has exited.
    NotLive,
    /// Resume has no command for the tab: the core's own reason.
    NoCommand(String),
    /// Resume has no folder to type its line for (the owner's ruling 17): the harness never reported where it worked,
    /// or that folder can't be gone to. The reason.
    Folder(String),
    /// The line worked out at the click differs from the plan the Resume bar showed (#410, the owner's ruling 22).
    PlanChanged,
    /// Marshell's own write failed (a panic) before any key went to the shell, so nothing was typed (#443, review round
    /// 2). Never noticed: no line went in.
    Failed,
}

impl Refusal {
    /// The sentence the window shows.
    pub fn text(&self) -> String {
        match self {
            Refusal::Off => "Allow Marshell to Input is off.".into(),
            Refusal::NotListed => "Marshell doesn't type for this.".into(),
            Refusal::Text => "Marshell types only one line of text.".into(),
            Refusal::NoTerminal => "No such terminal.".into(),
            Refusal::Elevated => "Marshell doesn't type into an administrator terminal.".into(),
            Refusal::Paused => "The terminal is paused.".into(),
            Refusal::Ended => "The terminal has ended.".into(),
            Refusal::Held => "The terminal waits for your answer.".into(),
            Refusal::Harness => "A harness runs in the terminal.".into(),
            Refusal::NotAtPrompt => "The shell isn't at its prompt.".into(),
            Refusal::NoInput(None) => "This shell doesn't offer Marshell a way to type its line.".into(),
            Refusal::NoInput(Some(reason)) | Refusal::NotReady(reason) => reason_text(reason),
            Refusal::CommandPrompt => {
                "Command Prompt has no safe way to take Marshell's line, so Marshell doesn't type there.".into()
            }
            Refusal::NotYet => "Marshell can't type into zsh, fish or a WSL tab yet, only into PowerShell and bash.".into(),
            Refusal::StartedOff => {
                "This tab started before Allow Marshell to Input was on. Restart it to let Marshell type.".into()
            }
            Refusal::Typed => "Text typed in the terminal hasn't run yet.".into(),
            Refusal::TypedSince => {
                "You've typed in this tab since its prompt. Press Ctrl+C for a fresh prompt, then try again.".into()
            }
            Refusal::Pending => {
                "Marshell's line at this prompt hasn't finished. Wait for the shell's next prompt, then try again."
                    .into()
            }
            Refusal::Unanswered => {
                "The shell didn't answer Marshell at this prompt. Press Enter in the tab for a new prompt, then try again."
                    .into()
            }
            Refusal::NotRun => {
                "Marshell's line didn't run at this prompt. Press Enter in the tab for a new prompt, then try again."
                    .into()
            }
            Refusal::NoAnswer =>"The shell didn't answer.".into(),
            Refusal::MayHaveRun => "The shell didn't answer; the line may have run.".into(),
            Refusal::PromptMoved => "The shell's prompt changed before it answered; the line may have run.".into(),
            Refusal::File => "Marshell couldn't write its line for the shell.".into(),
            Refusal::Unreadable => "Marshell can't tell what runs in the terminal.".into(),
            Refusal::Started => "A program runs in the terminal.".into(),
            Refusal::Ssh => "An ssh runs in the terminal.".into(),
            Refusal::Starting => "It is already starting.".into(),
            Refusal::NotLive => "Its harness still runs, or its shell has ended.".into(),
            Refusal::NoCommand(reason) | Refusal::Folder(reason) => reason.clone(),
            Refusal::PlanChanged => super::sessions::PLAN_CHANGED.into(),
            Refusal::Failed => "Marshell failed before it typed anything, so nothing was typed.".into(),
        }
    }

    /// The refusal as the window's command hands it over: its kind, which the window branches on, and `text()` as it is.
    pub fn typed(&self) -> TypedRefusal {
        use TypedRefusalKind as K;
        // No wildcard: a new refusal must get its own kind before this compiles.
        let kind = match self {
            Refusal::Off => K::Off,
            Refusal::NotListed => K::NotListed,
            Refusal::Text => K::Text,
            Refusal::NoTerminal => K::NoTerminal,
            Refusal::Elevated => K::Elevated,
            Refusal::Paused => K::Paused,
            Refusal::Ended => K::Ended,
            Refusal::Held => K::Held,
            Refusal::Harness => K::Harness,
            Refusal::NotAtPrompt => K::NotAtPrompt,
            Refusal::NoInput(_) => K::NoInput,
            Refusal::CommandPrompt => K::CommandPrompt,
            Refusal::NotYet => K::NotYet,
            Refusal::StartedOff => K::StartedOff,
            Refusal::Typed => K::Typed,
            Refusal::TypedSince => K::TypedSince,
            Refusal::Pending => K::Pending,
            Refusal::Unanswered => K::Unanswered,
            Refusal::NotRun => K::NotRun,
            Refusal::NotReady(_) => K::NotReady,
            Refusal::NoAnswer => K::NoAnswer,
            Refusal::MayHaveRun => K::MayHaveRun,
            Refusal::PromptMoved => K::PromptMoved,
            Refusal::File => K::File,
            Refusal::Unreadable => K::Unreadable,
            Refusal::Started => K::Started,
            Refusal::Ssh => K::Ssh,
            Refusal::Starting => K::Starting,
            Refusal::NotLive => K::NotLive,
            Refusal::NoCommand(_) => K::NoCommand,
            Refusal::Folder(_) => K::Folder,
            Refusal::PlanChanged => K::Changed,
            Refusal::Failed => K::Failed,
        };
        TypedRefusal {
            kind,
            message: self.text(),
        }
    }

    /// Why Marshell can't type into the tab, where neither time nor what the person does in the tab clears the refusal:
    /// Resume then restarts the tab instead, and its bar says this, up to "so Resume restarts the tab" (#540, the
    /// owner's ruling of 2026-12-24). None where one of them can clear it: the bar keeps the refusal and "Check again".
    pub(crate) fn lasts(&self) -> Option<String> {
        // No wildcard: a new refusal must take its side before this compiles.
        match self {
            Refusal::CommandPrompt => Some("Command Prompt has no safe way to take Marshell's line".into()),
            Refusal::NotYet => Some("Marshell can't type into zsh, fish or a WSL tab yet".into()),
            // A line Resume built is never empty.
            Refusal::Text => Some("The line is too long for Marshell to type, or holds a control character".into()),
            Refusal::StartedOff => Some("This tab started before Allow Marshell to Input was on".into()),
            Refusal::NoInput(None) => Some("This shell doesn't offer Marshell a way to type its line".into()),
            Refusal::NoInput(Some(reason)) | Refusal::NotReady(reason) => reason_lasts(reason).map(Into::into),
            // These two carry a sentence alone: what refused says whether it lasts (`Untyped`).
            Refusal::NoCommand(_) | Refusal::Folder(_) => None,
            // Both have a Restart of their own (`typed_plan_as`).
            Refusal::Off | Refusal::Elevated => None,
            // The line, the prompt, the tab or a program in it, or the write itself: each can pass.
            Refusal::Paused
            | Refusal::NotListed
            | Refusal::NoTerminal
            | Refusal::Ended
            | Refusal::Held
            | Refusal::Harness
            | Refusal::NotAtPrompt
            | Refusal::Typed
            | Refusal::TypedSince
            | Refusal::Pending
            | Refusal::Unanswered
            | Refusal::NotRun
            | Refusal::NoAnswer
            | Refusal::MayHaveRun
            | Refusal::PromptMoved
            | Refusal::File
            | Refusal::Unreadable
            | Refusal::Started
            | Refusal::Ssh
            | Refusal::Starting
            | Refusal::NotLive
            | Refusal::PlanChanged
            | Refusal::Failed => None,
        }
    }

    /// The refusal for the shell's own answer, or its lack of one (`Session::type_at_prompt`).
    fn from_input(refusal: InputRefusal) -> Refusal {
        match refusal {
            InputRefusal::NotOffered(why) => Refusal::NoInput(why),
            InputRefusal::NoFile => Refusal::StartedOff,
            InputRefusal::Spent(Spent::Unanswered) => Refusal::Unanswered,
            InputRefusal::Spent(Spent::Used) => Refusal::Pending,
            InputRefusal::Spent(Spent::NotRun) => Refusal::NotRun,
            InputRefusal::Answer(state) if state == "no-buffer" => Refusal::Typed,
            InputRefusal::Answer(state) => Refusal::NotReady(state),
            InputRefusal::Timeout => Refusal::NoAnswer,
            InputRefusal::AcceptUnanswered | InputRefusal::Interrupted => Refusal::MayHaveRun,
            InputRefusal::AcceptMoved(_) => Refusal::PromptMoved,
            InputRefusal::Moved => Refusal::NotAtPrompt,
            InputRefusal::Write(_) => Refusal::File,
            InputRefusal::TypedSince => Refusal::TypedSince,
        }
    }
}

/// bash's `no-readline`, under a name of its own: its script says it where line editing is off, PowerShell's where
/// something replaced the line editor.
const NO_EDITING: &str = "no-editing";

/// `refusal` as the shell `program` meant it (`NO_EDITING`).
fn meant_by(program: &str, refusal: Refusal) -> Refusal {
    match refusal {
        Refusal::NoInput(Some(reason)) if program == "bash" && reason == "no-readline" => {
            Refusal::NoInput(Some(NO_EDITING.into()))
        }
        other => other,
    }
}

/// `Refusal::lasts` for a reason the shell gave (`reason_text`): one about the shell itself or its settings comes back at
/// every prompt, so trying again never types. None for one about the line, the prompt or Marshell's file, and for one
/// Marshell doesn't know.
fn reason_lasts(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "no-oldbash" => "This bash is older than 5.1, the oldest bash Marshell types into",
        "no-bash3" => "This bash is older than 4.0, which has no way to take Marshell's line",
        "no-zle" => "This zsh has no line editor running",
        "no-language" => "PowerShell runs in Constrained Language mode",
        "no-psreadline" => "PSReadLine isn't loaded in this PowerShell",
        "no-readline" => "Something replaced the shell's line editor",
        NO_EDITING => "Line editing is off in this bash",
        "no-bind" => "Marshell's keys couldn't be bound in this shell",
        "no-taken" => "Your shell binds one of the keys Marshell types with",
        "no-promptvars" => "This bash has promptvars off",
        "no-shadow" => "Your shell defines a function named builtin or cd",
        "no-cdspell" => "Your bash has cdspell on",
        "no-histchars" => "Your bash changed its history characters",
        "no-defaults" => "Your PowerShell sets default parameters for Set-Location",
        _ => return None,
    })
}

/// The sentence for a reason the shell gave, in its property (`MarshellInputWhy`) or its answer (`no-<reason>`).
fn reason_text(reason: &str) -> String {
    match reason {
        "no-buffer" => "Text typed in the terminal hasn't run yet.".into(),
        "no-cont" => "The shell waits for the rest of a command.".into(),
        "no-vicmd" => "The shell is in Vi command mode.".into(),
        "no-nested" => "The shell is at a nested prompt.".into(),
        "no-pushed" => "The shell is in a remote session.".into(),
        "no-defaults" => "Your PowerShell sets default parameters for Set-Location.".into(),
        "no-language" => "PowerShell runs in Constrained Language mode.".into(),
        "no-psreadline" => "PSReadLine isn't loaded in this PowerShell.".into(),
        "no-readline" => "Something replaced the shell's line editor.".into(),
        NO_EDITING => "Line editing is off in this bash.".into(),
        "no-bind" => "Marshell's keys couldn't be bound in this shell.".into(),
        "no-bash3" => "This bash is older than 4.0, which has no way to take Marshell's line.".into(),
        "no-oldbash" => "This bash is older than 5.1, the oldest bash Marshell types into.".into(),
        "no-promptvars" => "This bash has promptvars off, so Marshell can't tell a continuation line.".into(),
        "no-shadow" => "Your shell defines a function named builtin or cd.".into(),
        "no-cdspell" => "Your bash has cdspell on, which may change the folder Marshell goes to.".into(),
        "no-histchars" => "Your bash changed its history characters, so Marshell's quoting may not hold.".into(),
        "no-pending" => "Input is waiting in the tab.".into(),
        "no-zle" => "This zsh has no line editor running.".into(),
        "no-error" => "Marshell's key handler failed in the shell.".into(),
        "no-taken" => {
            "Your shell binds one of Ctrl+Shift+F9 to F12 (or a key Marshell uses with them) itself, and Marshell \
             needs those keys to type. Marshell leaves your keys as they are."
                .into()
        }
        "no-file" => "The shell couldn't read Marshell's line.".into(),
        "no-armed" => "The shell lost Marshell's line before it could run it.".into(),
        "no-changed" => {
            "Marshell's line changed in the shell before it ran, so Marshell took it out and didn't run it.".into()
        }
        "no-text" => "The shell refused Marshell's line: it isn't one line of text.".into(),
        other => format!("The shell can't take Marshell's line now ({other})."),
    }
}

/// The toggle, the allow list and the text: what no tab can change.
fn check_request(on: bool, feature: InputFeature, line: &str) -> Result<(), Refusal> {
    if !on {
        return Err(Refusal::Off);
    }
    if !ALLOW_LIST.contains(&feature) {
        return Err(Refusal::NotListed);
    }
    if line.trim().is_empty() || super::fill::has_control(line) || line.chars().count() > MAX_CHARS {
        return Err(Refusal::Text);
    }
    Ok(())
}

/// What Marshell knows of the tab: its row and whether something waits on the person (`held`). A terminal with no row
/// (the shell panel's) is refused: the panel's `cd`, its only user, was dropped by the owner on 2026-12-09, and every
/// check below needs the row.
fn check_tab(elevated: bool, row: Option<&SessionInfo>, harness_running: bool, held: bool) -> Result<(), Refusal> {
    let Some(row) = row else {
        return Err(Refusal::NoTerminal);
    };
    if elevated {
        return Err(Refusal::Elevated);
    }
    if row.state != SessionState::Running {
        return Err(Refusal::Ended);
    }
    if row.paused {
        return Err(Refusal::Paused);
    }
    if held {
        return Err(Refusal::Held);
    }
    if harness_running || row.harness.is_some() {
        return Err(Refusal::Harness);
    }
    Ok(())
}

/// Whether something in the tab waits on the person, where typing would answer it: a permission request Marshell
/// holds, a harness's own prompt its status line reported (`Registry::agent_prompt_showing`), or a pending permission
/// or question on the row's live status.
fn held(st: &AppState, tab: &str, row: Option<&SessionInfo>) -> bool {
    st.holds().has_tab(tab)
        || st.registry().agent_prompt_showing(tab)
        || row
            .and_then(|row| row.live.as_ref())
            .is_some_and(|live| matches!(live.state, LiveState::NeedsPermission | LiveState::NeedsQuestion))
}

/// One process of the shell's tree, as the check reads it.
#[derive(Clone)]
pub(crate) struct Process {
    pub pid: u32,
    /// The process that started it.
    pub parent: u32,
    /// Its program, as `detect::program_name` names it.
    pub program: String,
    pub started: Option<SystemTime>,
}

/// The shell's tree, as the check reads it (`Session::shell_tree`).
pub(crate) struct Tree {
    /// The shell's own process.
    pub root: u32,
    /// The shell's program, as `detect::program_name` names it.
    pub root_program: String,
    /// Every process the shell started and those started.
    pub processes: Vec<Process>,
    /// How many other processes share the shell's console (`ShellTree::others_on_console`), `None` when that can't be
    /// told.
    pub others_on_console: Option<usize>,
}

/// Whether `process` is the shell's own start (`OwnStart`): a direct child of the shell with the pid and the creation
/// time the core pinned at the shell's first attested mark, or a step of the chain a launched harness's line left
/// under it (`OwnStart::leftover`, the owner's ruling 1 of 2026-12-11), each under the step before. A pid reused since,
/// or a process whose creation time can't be read, is not it; nor is anything where nothing was pinned.
fn is_own_start(process: &Process, tree: &Tree, own: Option<OwnStart>) -> bool {
    let Some(own) = own else {
        return false;
    };
    let mut chain = vec![(tree.root, own.pid, own.started)];
    if let Some([(launcher, launcher_started), (shell, shell_started)]) = own.leftover {
        chain.push((own.pid, launcher, launcher_started));
        chain.push((launcher, shell, shell_started));
    }
    chain.iter().any(|&(parent, pid, started)| {
        process.pid == pid && process.parent == parent && process.started == Some(started)
    })
}

/// The shells whose program file may run a tab Marshell types into, by the name `detect::program_name` gives it: the
/// ones Marshell's integration loads into (`shell::kind`), Git Bash's and MSYS2's `bash.exe` among them. An allow-list:
/// any other program is refused. cmd is not here: it has no input keys (#450). `sh` has no script of Marshell's, so it
/// never reaches an attested prompt.
pub(crate) const INTEGRATED_SHELLS: &[&str] = &["pwsh", "powershell", "bash", "zsh", "fish"];

/// The shell's own checks, on what `Session::type_at_prompt` read under its lock, before it sends any key. `shells`:
/// the program names a shell may run as (`INTEGRATED_SHELLS`). `tree`: the shell's tree, `None` when it can't be read
/// whole. `interactive_ssh(process)`: whether it is an `ssh` that opens a remote shell, `None` when that can't be told.
fn check_shell(
    reading: &PromptReading,
    shells: &[&str],
    tree: Option<&Tree>,
    interactive_ssh: &dyn Fn(&Process) -> Option<bool>,
) -> Result<(), Refusal> {
    if reading.exited {
        return Err(Refusal::Ended);
    }
    if reading.frozen {
        return Err(Refusal::Paused);
    }
    if !reading.at_prompt {
        return Err(Refusal::NotAtPrompt);
    }
    let Some(tree) = tree else {
        return Err(Refusal::Unreadable);
    };
    // Windows sees a WSL tab's `wsl.exe`, never the Linux programs behind it. The owner's ruling 2 of 2026-12-11: in
    // place of the tree's check, the shell's own nonce-attested answer at its prompt, which only Marshell's script there
    // gives (`Session::type_at_prompt`), and `wsl.exe` with no Windows child (a program the distro started through
    // interop) and nothing else on its console.
    if reading.wsl {
        if tree.root_program != "wsl" || tree.others_on_console != Some(0) {
            return Err(Refusal::Unreadable);
        }
        if !tree.processes.is_empty() {
            return Err(Refusal::Started);
        }
        return Ok(());
    }
    // The shell's own program file: only a shell of the integration's passes.
    if tree.root_program.is_empty() {
        return Err(Refusal::Unreadable);
    }
    if tree.root_program == "cmd" {
        return Err(Refusal::CommandPrompt);
    }
    if !shells.contains(&tree.root_program.as_str()) {
        return Err(Refusal::NoInput(None));
    }
    check_programs(tree, &|p| is_own_start(p, tree, reading.own_start), interactive_ssh)
}

/// Refuses while anything but the shell's own start (`own`) runs in `tree`.
fn check_programs(
    tree: &Tree,
    own: &dyn Fn(&Process) -> bool,
    interactive_ssh: &dyn Fn(&Process) -> Option<bool>,
) -> Result<(), Refusal> {
    // A process on the shell's console that the tree lost (its parent exited) reads the same input, and what it is
    // and when it started can't be placed: any refuses, and so does a console that can't be told.
    if tree.others_on_console != Some(0) {
        return Err(Refusal::Unreadable);
    }
    // An ssh first, for the sentence: it is the case a person most likely meets.
    if tree.processes.iter().any(|p| interactive_ssh(p) != Some(false)) {
        return Err(Refusal::Ssh);
    }
    // The owner's ruling 16 (2026-12-09): any program the shell started that still runs refuses, however long before the
    // prompt it started, but the shell's own start.
    if tree.processes.iter().any(|p| !own(p)) {
        return Err(Refusal::Started);
    }
    Ok(())
}

/// What a tab's marks say to `check_restart`.
struct Marks {
    reading: PromptReading,
    /// Whether the shell attests its marks: `reading.at_prompt` is false for any other shell, whatever it does.
    attests: bool,
    /// Whether the row shows a command, for a shell that attests no mark.
    runs: bool,
    /// What the write would refuse of the prompt itself (`Session::prompt_reading`).
    refused: Option<Refusal>,
}

/// What `check_restart` asks of a process.
struct Asks<'a> {
    /// Its program file.
    image: &'a dyn Fn(u32) -> Option<PathBuf>,
    /// The words of its command line.
    argv: &'a dyn Fn(u32) -> Option<Vec<String>>,
    /// As `check_shell` asks it.
    interactive_ssh: &'a dyn Fn(&Process) -> Option<bool>,
}

/// Refuses the Restart a lasting refusal offers while Marshell can see anything run in front of the tab's shell (#540),
/// which that Restart would kill: the person can end it, so it wins over what lasts. It refuses on every sign that the
/// person can clear which `check_shell` and the session's own checks (`Session::type_at_prompt`) read before they send a
/// key, but WSL's own start and the shells the launched harness's line left (`left_by_line`). Command Prompt and a shell
/// without Marshell's script are told by the row and `tree`. Not `trusted_prompt`: the shells it distrusts mark no
/// command start, ever, so their Restart would never come back; the typing since the prompt tells there. Known limit: a
/// line typed ahead before such a prompt shows in neither.
fn check_restart(marks: &Marks, tree: Option<&Tree>, asks: &Asks) -> Result<(), Refusal> {
    let reading = &marks.reading;
    if reading.exited {
        return Err(Refusal::Ended);
    }
    if reading.frozen {
        return Err(Refusal::Paused);
    }
    let away = if marks.attests { !reading.at_prompt } else { marks.runs };
    if away {
        return Err(Refusal::NotAtPrompt);
    }
    let Some(tree) = tree else {
        return Err(Refusal::Unreadable);
    };
    // Without Marshell's script nothing marks the session as a WSL one, but its program is `wsl.exe` all the same.
    if reading.wsl || tree.root_program == "wsl" {
        // Windows sees none of the distro's programs, but those the distro started here (`interop`). WSL's own start is
        // let pass: counted, it would leave an idle WSL tab with neither a line nor a Restart.
        check_programs(tree, &|p| is_wsl_start(p, tree, asks.image), &|_| Some(false))?;
    } else {
        // More than the write exempts (`is_own_start` alone), as with WSL's own start: a tab whose shells aren't pinned
        // takes no line, and without this it would get no Restart either.
        let left = left_by_line(tree, asks);
        let own = |p: &Process| is_own_start(p, tree, reading.own_start) || left.contains(&p.pid);
        check_programs(tree, &own, asks.interactive_ssh)?;
    }
    // Last, as in the write. A shell that marks no command start (PowerShell without PSReadLine) stays at its attested
    // prompt while a command runs, and one that starts no process (`Copy-Item`) shows only as typing since that prompt.
    marks.refused.clone().map_or(Ok(()), Err)
}

/// The program file of process `pid`, for comparing: with backslashes and in lower case.
fn file_of(pid: u32, image: &dyn Fn(u32) -> Option<PathBuf>) -> Option<String> {
    Some(image(pid)?.to_string_lossy().replace('/', "\\").to_lowercase())
}

/// Whether `process` is WSL's own start in a WSL tab's tree, by its program file and its place: the installed `wsl.exe`
/// that Windows's own starts, the `wslhost.exe` beside it that it starts for the Windows programs its shell runs, or the
/// console host of one of those. A `wsl.exe` run from the distro's prompt is never the tab's direct child, so it isn't.
fn is_wsl_start(process: &Process, tree: &Tree, image: &dyn Fn(u32) -> Option<PathBuf>) -> bool {
    let windows_own = |file: &str| file.ends_with(r"\system32\wsl.exe");
    let Some(root) = file_of(tree.root, image) else {
        return false;
    };
    // The one that runs the shell: the installed one, or the tab's own where that is all there is.
    let installed = tree
        .processes
        .iter()
        .filter(|p| windows_own(&root) && p.parent == tree.root && p.program == "wsl")
        .find_map(|p| Some((p.pid, file_of(p.pid, image).filter(|file| !windows_own(file))?)));
    let (shell, file) = installed.unwrap_or((tree.root, root));
    let Some(folder) = file.strip_suffix("wsl.exe") else {
        return false;
    };
    // The WSL that comes with Windows keeps its host in a folder of its own.
    let host = format!("{folder}{}wslhost.exe", if windows_own(&file) { r"lxss\" } else { "" });
    let is_host = |p: &Process| p.parent == shell && file_of(p.pid, image).as_ref() == Some(&host);
    let hosts_console = || {
        let parent = process.parent;
        let of_wsl =
            parent == tree.root || parent == shell || tree.processes.iter().any(|p| p.pid == parent && is_host(p));
        of_wsl && file_of(process.pid, image).is_some_and(|file| file.ends_with(r"\system32\conhost.exe"))
    };
    process.pid == shell || is_host(process) || hosts_console()
}

/// The tab's own shells in a POSIX shell's tab whose launched harness ended, by pid, or none where anything isn't as
/// expected: what runs below the tab's shell is then a program. The harness's line ends in `exec` (`detect::line_argv`,
/// `shell::integrate_after`), and Cygwin's `exec` keeps the shell that ran the line waiting above the one it left at the
/// prompt. Read on Windows 11 with Git for Windows's bash, sh and dash (#540, review round 3), each step the only child
/// of the one before:
/// - the shell that runs Marshell's own line: the tab's, or the one its launcher (`launches`) starts;
/// - the shell that line left, told by its place and by the words the line gives it. Its program is the person's
///   `$SHELL`, which may be any, so its name says nothing;
/// - the shell that one starts, where it is a launcher again.
///
/// A subshell or a script at the prompt is one step deeper, with the same program and words, since a Cygwin fork copies
/// its parent's: only the place tells it.
fn left_by_line(tree: &Tree, asks: &Asks) -> Vec<u32> {
    let words = |pid: u32| Some((asks.argv)(pid)?.into_iter().skip(1).collect::<Vec<_>>());
    let only_child = |parent: u32| {
        let mut children = tree.processes.iter().filter(|p| p.parent == parent);
        children.next().filter(|_| children.next().is_none()).map(|p| p.pid)
    };
    let with_launched = |pid: u32| {
        let launched = only_child(pid).filter(|child| {
            let files = file_of(pid, asks.image).zip(file_of(*child, asks.image));
            files.is_some_and(|(launcher, shell)| launches(&launcher, &shell)) && words(pid) == words(*child)
        });
        (pid, launched)
    };
    let (root, launched) = with_launched(tree.root);
    let line = launched.unwrap_or(root);
    if !words(line).is_some_and(|words| is_harness_line(&words)) {
        return Vec::new();
    }
    let left = only_child(line)
        .filter(|left| file_of(*left, asks.image).is_some() && words(*left).is_some_and(|words| is_left_shell(&words)));
    let Some((left, left_launched)) = left.map(with_launched) else {
        return Vec::new();
    };
    [launched, Some(left), left_launched].into_iter().flatten().collect()
}

/// Whether the program file `launcher` is one of Git for Windows's launchers, `<install>\bin\bash.exe` or
/// `<install>\bin\sh.exe`, and `shell` is what either starts: the same install's `usr\bin\bash.exe`. Both as `file_of`
/// gives them.
fn launches(launcher: &str, shell: &str) -> bool {
    [r"\bin\bash.exe", r"\bin\sh.exe"]
        .iter()
        .filter_map(|name| launcher.strip_suffix(name))
        .any(|install| shell == format!(r"{install}\usr\bin\bash.exe"))
}

/// Whether a shell started with `words` runs a launched harness's line: `-c` and the line, last, with Marshell's end mark
/// in it. The mark keeps out Command Prompt, whose line is many words, a harness's own `-c` among them, and which leaves
/// no shell: a `bash -l` below it is the person's.
fn is_harness_line(words: &[String]) -> bool {
    matches!(words, [.., flag, line] if flag == "-c" && line.contains(crate::pty::osc133::HARNESS_END_PREFIX))
}

/// Whether `words` are the ones a launched harness's line starts the shell it leaves with: a login shell, or bash with
/// Marshell's script.
fn is_left_shell(words: &[String]) -> bool {
    match words {
        [login] => login == "-l",
        [init, script, interactive] => {
            init == "--init-file" && script.ends_with("/marshell.bash") && interactive == "-i"
        }
        _ => false,
    }
}

/// Whether `process` is an `ssh` (`is_ssh` names its program), or a `wsl.exe` that runs one, that opens a remote shell
/// (`ssh::first_ssh`), read from its command line (`argv`). `None` for one whose command line can't be read, and for a
/// `wsl.exe` whose own command line isn't one: what it runs in the distro (`bash -c 'ssh box'`) Windows can't see.
fn interactive_ssh(
    process: &Process,
    is_ssh: &dyn Fn(&str) -> bool,
    argv: &dyn Fn(u32) -> Option<Vec<String>>,
) -> Option<bool> {
    let wsl = process.program == "wsl";
    if !is_ssh(&process.program) && !wsl {
        return Some(false);
    }
    let words = argv(process.pid)?;
    let chain = [(process.pid, process.program.clone())];
    // Any console: one in another window reads input of its own, but the check needs no exception to fail closed.
    let ssh = crate::ssh::first_ssh(&chain, is_ssh, &|_| true, |_| Some(words.clone())).is_some();
    match (ssh, wsl) {
        (false, true) => None,
        _ => Some(ssh),
    }
}

/// Types `line` into `tab` and runs it for `feature`, if every check holds (the module's list). Blocking: it reads the
/// process list and command lines, and waits for the shell's answers. Resume (b) comes here (`Typist::resume_live`); the
/// window reaches it only through `Typist`.
pub(crate) fn type_line(st: &AppState, tab: &str, feature: InputFeature, line: &str) -> Result<(), Refusal> {
    // A panic that reaches here came before any key went (#443, review round 2): from the query key on,
    // `Session::type_at_prompt` catches its own and answers that the line may have run. So nothing was typed, and the
    // tab gets no notice.
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| checked_write(st, tab, feature, line)))
        .unwrap_or_else(|_| {
            tracing::error!(
                tab,
                ?feature,
                "Marshell's write failed before any key went, so nothing was typed (Allow Marshell to Input)"
            );
            Err(Refusal::Failed)
        });
    if !matches!(result, Ok(()) | Err(Refusal::MayHaveRun | Refusal::PromptMoved)) {
        return result;
    }
    // The notice before the log line, so nothing after the write can leave a line that ran unnoticed (ADR 0007, "Always
    // visible"). No window listening is no error: the write is done and logged.
    let _ = st.0.typed.send(TypedNotice {
        tab_id: tab.to_string(),
        feature,
        line: line.to_string(),
    });
    match &result {
        Ok(()) => tracing::info!(
            tab,
            ?feature,
            "Marshell typed a line and ran it (Allow Marshell to Input)"
        ),
        // The owner's ruling 5 (2026-12-10): the accept key went and got no answer, so the line may have run. It is
        // logged and its notice sent all the same, so a line that ran is never invisible (ADR 0007, "Always visible").
        Err(Refusal::MayHaveRun) => tracing::info!(
            tab,
            ?feature,
            "Marshell typed a line; the shell didn't answer its accept key, so the line may have run (Allow Marshell to \
             Input)"
        ),
        // Review round 3, Minor 1: the same for an accept refused after the prompt moved.
        Err(Refusal::PromptMoved) => tracing::info!(
            tab,
            ?feature,
            "Marshell typed a line; the shell's prompt changed before it answered its accept key, so the line may have \
             run (Allow Marshell to Input)"
        ),
        Err(_) => {}
    }
    result
}

/// `type_line`'s checks and its write: the toggle, the allow list and the text, then the tab, then the shell's own
/// (`write`).
fn checked_write(st: &AppState, tab: &str, feature: InputFeature, line: &str) -> Result<(), Refusal> {
    let on = crate::settings::allows_input(&st.0.settings.lock().unwrap());
    check_request(on, feature, line)?;
    let session = st.session(tab).ok_or(Refusal::NoTerminal)?;
    let registry = st.registry();
    let row = registry.row(tab);
    check_tab(
        session.is_elevated(),
        row.as_ref(),
        registry.harness_running(tab) == Some(true),
        held(st, tab, row.as_ref()),
    )?;
    write(st, &session, line)
}

/// The session's shell and what runs below it, or `None` when that can't be read whole. Blocking.
fn tree_of(session: &Session) -> Option<Tree> {
    let program = crate::profiles::detect::program_name;
    session.pid().zip(session.shell_tree()).map(|(root, tree)| Tree {
        root,
        root_program: program(&tree.root_exe),
        processes: tree
            .processes
            .into_iter()
            .map(|p| Process {
                pid: p.pid,
                parent: p.parent,
                program: program(&p.exe),
                started: p.started,
            })
            .collect(),
        others_on_console: tree.others_on_console,
    })
}

/// `check_shell` with what `st` says of the shells and of `ssh`. Takes no lock (`Session::type_at_prompt`).
fn check_read(st: &AppState, reading: &PromptReading, tree: Option<&Tree>) -> Result<(), Refusal> {
    let is_ssh = |name: &str| name == st.0.ssh_program;
    // A test's stand-in shell joins the list by its own name, never a real shell's (`AppState::with_test_shell`).
    let mut shells = INTEGRATED_SHELLS.to_vec();
    shells.extend(st.0.test_shell.as_deref());
    check_shell(reading, &shells, tree, &|p| {
        interactive_ssh(p, &is_ssh, &crate::pty::process_argv)
    })
}

/// What `write` would find now before it sends any key: whether the shell of `tab` is at its attested prompt with
/// nothing of the person's or the prompt's own running. For tests alone (`AppState::shell_check_for_tests`): it types
/// nothing, and a write reads all of this again for itself. Blocking: it reads the process list.
pub(super) fn shell_check(st: &AppState, tab: &str) -> Result<(), Refusal> {
    let session = st.session(tab).ok_or(Refusal::NoTerminal)?;
    let (reading, _) = session.prompt_reading();
    check_read(st, &reading, tree_of(&session).as_ref())
}

/// The shell's checks and the write, through the shell's input keys (`Session::type_at_prompt`).
fn write(st: &AppState, session: &Session, line: &str) -> Result<(), Refusal> {
    let shell = std::cell::OnceCell::new();
    session
        .type_at_prompt(
            |reading| {
                let tree = tree_of(session);
                if let Some(tree) = &tree {
                    let _ = shell.set(tree.root_program.clone());
                }
                check_read(st, reading, tree.as_ref())
            },
            Refusal::from_input,
            line,
            st.0.answer_timeout,
        )
        .map_err(|refusal| meant_by(shell.get().map_or("", String::as_str), refusal))
}

/// Whether nothing Marshell can see runs in front of the shell of the live tab `info`, and nothing in it waits on the
/// person, so a Restart kills nothing of theirs (`check_tab`, `check_restart`). Blocking: it reads the process list.
fn nothing_in_front(st: &AppState, info: &SessionInfo) -> Result<(), Refusal> {
    let registry = st.registry();
    let row = registry.row(&info.tab_id);
    check_tab(
        false,
        row.as_ref(),
        registry.harness_running(&info.tab_id) == Some(true),
        held(st, &info.tab_id, row.as_ref()),
    )?;
    // No process of the tab's is there to kill.
    let Some(session) = st.session(&info.tab_id) else {
        return Ok(());
    };
    let runs = row.is_some_and(|row| row.command == marshell_protocol::api::CommandState::Running);
    let is_ssh = |name: &str| name == st.0.ssh_program;
    // The marks after the processes: a line typed as those are read shows in the marks.
    let tree = tree_of(&session);
    let attests = session.shell_state().is_some();
    let (reading, refused) = session.prompt_reading();
    let marks = Marks {
        reading,
        attests,
        runs,
        refused: refused.map(Refusal::from_input),
    };
    let asks = Asks {
        image: &crate::pty::image_path,
        argv: &crate::pty::process_argv,
        interactive_ssh: &|p| interactive_ssh(p, &is_ssh, &crate::pty::process_argv),
    };
    check_restart(&marks, tree.as_ref(), &asks)
}

/// What a Resume click keeps of `refusal` for the tab's next bar (#540), with `program` the shell's own program file.
fn kept(refusal: &Refusal, program: impl FnOnce() -> Option<String>) -> Option<String> {
    // A shell of the integration's that gives no reason may have started a command meanwhile: the session reads its C
    // before the tab's state follows it. Kept, that would hide a line that types at the next prompt.
    if matches!(refusal, Refusal::NoInput(None))
        && !program().is_some_and(|name| !name.is_empty() && !INTEGRATED_SHELLS.contains(&name.as_str()))
    {
        return None;
    }
    refusal.lasts()
}

/// Marshell's own window's door to typing (ADR 0007). The supervisor hands it to the app shell, which reaches it in
/// process; no route of the token-guarded API does.
pub struct Typist(AppState);

impl Typist {
    pub(crate) fn new(state: AppState) -> Self {
        Self(state)
    }

    /// Turns "Allow Marshell to Input" on or off, and saves it with the settings. Blocking: it writes the file.
    pub fn set_allow_input(&self, on: bool) -> Result<(), String> {
        let st = &self.0;
        // Held from before the file is written until the copy in memory is replaced, as `PUT /v1/settings` holds it.
        let mut current = st.0.settings.lock().unwrap();
        let mut next = current.clone();
        next.allow_input = on.then_some(true);
        crate::settings::save(&st.0.home, &next).map_err(|e| format!("{e:#}"))?;
        *current = next;
        tracing::info!(on, "Allow Marshell to Input changed in Marshell's window");
        Ok(())
    }

    /// Resume (b) on a live tab whose launched harness has exited: types the command "Copy resume command" builds at
    /// the shell's prompt. `Refusal::Off` when the toggle is off, and `Refusal::Elevated` for an administrator tab, which
    /// Marshell never types into (the owner's ruling 42): in both the window restarts the tab instead, as its bar shows
    /// (`typed_plan`'s Restart, sent to `POST .../restart` with that plan as `shown`). `shown` is
    /// what the tab's Resume bar showed (`GET .../resume-plan`): the line is worked out again, and a plan that differs
    /// is refused, nothing typed (#410, the owner's rulings 17 and 22). Without it the line is typed as it is now.
    /// A refusal that lasts (`Refusal::lasts`) is kept, so the tab's next bar shows the Restart (#540); this click
    /// restarts nothing, since its bar showed a line.
    pub async fn resume_live(&self, tab: &str, shown: Option<ResumePlan>) -> Result<(), Refusal> {
        let st = self.0.clone();
        if !crate::settings::allows_input(&st.0.settings.lock().unwrap()) {
            return Err(Refusal::Off);
        }
        let info = st.registry().row(tab).ok_or(Refusal::NoTerminal)?;
        // Nothing is typed into an administrator tab: the window restarts it, as its bar shows (the owner's ruling 42).
        if info.elevated {
            return Err(Refusal::Elevated);
        }
        if info.state != SessionState::Running || st.registry().harness_running(tab) != Some(false) {
            return Err(Refusal::NotLive);
        }
        // A Restart or a Resume that starts the tab meanwhile would put a new process under the line.
        let _claim = st.claim_start(tab).ok_or(Refusal::Starting)?;
        let line = resume_line(&st, &info, Ask::Distro).await?;
        // The line typed is only the one the bar showed (the owner's ruling 22).
        if shown.is_some_and(|shown| shown != typed(&info, line.clone())) {
            return Err(Refusal::PlanChanged);
        }
        // Unchanged until the claim above goes: no other process starts in the tab meanwhile.
        let generation = st.registry().generation(tab);
        // Read before the shell is asked: a prompt it comes to meanwhile is asked again.
        let epoch = st.session(tab).map(|session| session.command_epoch());
        let tab = tab.to_string();
        let typing = tokio::task::spawn_blocking(move || {
            let answer = type_line(&st, &tab, InputFeature::ResumeHarness, &line);
            // What only the shell could say, kept for the tab's next bar, which then offers the Restart (#540).
            let program = || {
                let tree = st.session(&tab)?.shell_tree()?;
                Some(crate::profiles::detect::program_name(&tree.root_exe))
            };
            if let Err(refusal) = &answer
                && let (Some(why), Some(generation), Some(epoch)) = (kept(refusal, program), generation, epoch)
            {
                st.registry().keep_line_refused(&tab, generation, epoch, why);
            }
            answer
        });
        joined(typing.await)
    }

    /// `resume_live` for the window (#443): `shown` is required, so a caller can't leave out the plan check.
    pub async fn resume_live_shown(&self, tab: &str, shown: ResumePlan) -> Result<(), Refusal> {
        self.resume_live(tab, Some(shown)).await
    }
}

/// What `type_line` answered on its blocking thread. `type_line` answers every panic of its checks and its write itself
/// (#443, review round 2), so a thread that ended without answering panicked in what follows the write, its log lines,
/// once a line that may have run was noticed: the answer is `MayHaveRun` with its own sentence, never the panic's text.
fn joined(result: Result<Result<(), Refusal>, tokio::task::JoinError>) -> Result<(), Refusal> {
    match result {
        Ok(answer) => answer,
        Err(e) => {
            tracing::error!("the typing thread ended without an answer (Allow Marshell to Input): {e}");
            Err(Refusal::MayHaveRun)
        }
    }
}

/// The plan the Resume bar shows for the live tab `info` (`resume_plan::resume_plan`, #410): while the tab's launched
/// harness has returned to its shell, the line Resume (b) types, with "Allow Marshell to Input" on, or with it off the
/// Restart the window makes instead (the owner's ruling 36). Where Marshell can't type the line and trying again won't
/// change that, it is the Restart too, with why (#540), unless something runs in front of the shell
/// (`nothing_in_front`); else why Resume has nothing to start. The line is built as `resume_live` builds it, so the bar
/// shows what is typed, but it never reads a WSL distro's share (ruling 38).
#[cfg(test)]
pub(super) async fn typed_plan(st: &AppState, info: &SessionInfo) -> Result<ResumePlan, String> {
    typed_plan_as(st, info, Ask::IfRunning).await
}

/// `typed_plan`, checked as `ask` may: the bar's (`Ask::IfRunning`), or a "Check again" that reads and asks what a click
/// does and keeps what it finds (`Ask::Distro`, the owner's ruling 46).
pub(super) async fn typed_plan_as(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<ResumePlan, String> {
    if st.registry().harness_running(&info.tab_id) != Some(false) {
        return Err("It is already running.".into());
    }
    use super::resume_plan::{RESTARTS, RESTARTS_ELEVATED};
    // Marshell never types into an administrator tab (`check_tab`), so its Resume is the Restart whatever the toggle
    // says (the owner's ruling 42).
    if info.elevated {
        return restart_plan(st, info, ask, RESTARTS_ELEVATED.into(), Program::AtTheClick).await;
    }
    if !crate::settings::allows_input(&st.0.settings.lock().unwrap()) {
        return restart_plan(st, info, ask, RESTARTS.into(), Program::AtTheClick).await;
    }
    // The shell comes first: where Marshell can't type into it, no folder is read and no distro asked for a line that is
    // never typed.
    let shell = {
        let (st, info) = (st.clone(), info.clone());
        tokio::task::spawn_blocking(move || shell_refuses(&st, &info).or_else(|| shell_unpinned(&st, &info)))
            .await
            .unwrap_or_default()
    };
    let why = match shell {
        Some(why) => why,
        None => match line_to_type(st, info, ask).await {
            Ok(line) => return Ok(typed(info, line)),
            Err(Untyped { lasts: Some(why), .. }) => why,
            Err(untyped) => return Err(untyped.refusal.text()),
        },
    };
    let restart = restart_plan(st, info, ask, restarts_since(&why), Program::Checked).await;
    // A program in front is the person's to end, so it wins over what lasts, and this Restart never kills it. Read last:
    // the click asks for this plan again right before it stops the shell (`sessions::restart_as`).
    let (st, info) = (st.clone(), info.clone());
    tokio::task::spawn_blocking(move || nothing_in_front(&st, &info))
        .await
        .unwrap_or(Err(Refusal::Unreadable))
        .map_err(|refusal| refusal.text())?;
    restart
}

/// Why the shell of the live tab `info` never takes Marshell's line (`Refusal::lasts`), as far as the core knows without
/// asking it: its profile's shell, what its process started with, what its prompt says now, and what it told a Resume
/// click at this prompt. None where it may take one.
fn shell_refuses(st: &AppState, info: &SessionInfo) -> Option<String> {
    use crate::registry::LineFile;
    let shell = match line_shell_of(st, info) {
        Ok(shell) => shell,
        Err(refusal) => return refusal.lasts(),
    };
    match st.registry().line_file(&info.tab_id) {
        Some(LineFile::SwitchOff) => return Refusal::StartedOff.lasts(),
        Some(LineFile::NoScript) => return Refusal::NoInput(None).lasts(),
        // None: a start that didn't say. The shell does.
        Some(LineFile::Handed) | None => {}
    }
    let session = st.session(&info.tab_id)?;
    let program = if shell == LineShell::Bash { "bash" } else { "" };
    let said = session
        .input_refused()
        .and_then(|reason| meant_by(program, Refusal::NoInput(Some(reason))).lasts());
    said.or_else(|| st.registry().line_refused(&info.tab_id, session.command_epoch()))
}

/// Why a bash tab whose shell offers Marshell's keys never takes its line all the same (`Refusal::lasts`): the write
/// passes only the shells pinned at the shell's first attested prompt (`is_own_start`), which are Git Bash's own
/// profile's, so any other shell the harness's line left refuses at every prompt as a program would. None before that
/// prompt, when a stock Git Bash may be halfway through the `exec`s that lead to it. Blocking: it reads the process list.
fn shell_unpinned(st: &AppState, info: &SessionInfo) -> Option<String> {
    if line_shell_of(st, info) != Ok(LineShell::Bash) {
        return None;
    }
    let session = st
        .session(&info.tab_id)
        .filter(|session| session.shell_state().is_some())?;
    let tree = tree_of(&session)?;
    let (reading, _) = session.prompt_reading();
    let left = left_by_line(
        &tree,
        &Asks {
            image: &crate::pty::image_path,
            argv: &crate::pty::process_argv,
            interactive_ssh: &|_| None,
        },
    );
    let unpinned = |p: &Process| left.contains(&p.pid) && !is_own_start(p, &tree, reading.own_start);
    tree.processes
        .iter()
        .any(unpinned)
        .then(|| Refusal::NoInput(None).lasts())?
}

/// Why Resume has no line to type for a tab.
struct Untyped {
    refusal: Refusal,
    /// `Refusal::lasts`, or what refused the line's folder or command says of it, which their refusals carry only as a
    /// sentence.
    lasts: Option<String>,
}

impl From<Refusal> for Untyped {
    fn from(refusal: Refusal) -> Self {
        Self {
            lasts: refusal.lasts(),
            refusal,
        }
    }
}

impl Untyped {
    /// The line's folder `dir` is refused for what a check, or a click before it, found of it.
    fn folder(found: &crate::registry::ClickFound, dir: &str) -> Self {
        use crate::registry::ClickFound;
        let lasts = match found {
            ClickFound::Gone | ClickFound::Missing => Some(format!("Its folder {dir} no longer exists")),
            ClickFound::Network => Some(format!("{dir} is a network location, which Marshell won't open")),
            // `Refused` is a Git Bash or Linux spelling that opens as another path here (`history::folder_check`).
            ClickFound::NoForm | ClickFound::Refused(_) => {
                Some(format!("Marshell can't tell where {dir} is on this PC"))
            }
            ClickFound::NotInstalled => Some(format!("{dir} is in a WSL distro that isn't installed")),
            // WSL may answer the next check.
            ClickFound::WslSilent => None,
        };
        Self {
            refusal: Refusal::Folder(super::history::folder_sentence(found, dir, "Resume")),
            lasts,
        }
    }

    /// The tab `info` has no command to type, for `reason` (`outside::tab_resume_words`). What it says of the
    /// conversation's file is no reason that lasts here: the Restart opens the same file and refuses it itself, but for
    /// a distro that answered late, which may answer the next check.
    fn no_words(st: &AppState, info: &SessionInfo, reason: String) -> Self {
        let no_resume_command = || {
            let agents = st.agents();
            let manifest = agents.manifest(info.agent.as_deref()?)?;
            manifest
                .continue_args
                .is_none()
                .then(|| format!("{} has no resume command", manifest.name))
        };
        let lasts = match info.preset.as_deref() {
            Some(crate::agents::presets::DEEPSEEK) => Some("A DeepSeek terminal needs Marshell to start it".into()),
            Some(preset) => Some(format!("A {preset} terminal needs Marshell to start it")),
            None => no_resume_command(),
        };
        Self {
            refusal: Refusal::NoCommand(reason),
            lasts,
        }
    }
}

/// What the bar says first when Resume restarts a live tab Marshell can't type into, for `why` (`Refusal::lasts`).
fn restarts_since(why: &str) -> String {
    format!("{why}, so Resume restarts the tab with this command.")
}

/// The line Resume (b) types for the plan of the live tab `info`: `resume_line`'s, where `type_line` would type it.
async fn line_to_type(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<String, Untyped> {
    let line = line_of(st, info, ask).await?;
    check_request(true, InputFeature::ResumeHarness, &line)?;
    Ok(line)
}

/// The Restart the window makes for Resume on the live tab `info` where Marshell doesn't type its line, with `note`,
/// which says why ("Allow Marshell to Input" is off, an administrator tab, or a refusal that lasts, `Refusal::lasts`):
/// the tab's harness again in its mode, by the command `POST .../restart` runs and
/// `GET .../resume-command?for=restart` shows, in the launch directory, where a Restart starts. Its conversation is read
/// as a shown command reads it (`Ask::IfRunning`), so no distro's share is read (ruling 38). The Restart's own refusals
/// of the tab's profile and launch directory (`sessions::restart_as`) are the bar's too, so it never shows a Restart the
/// click refuses; a launch directory the bar doesn't read (on a share, or a WSL tab's: `resume_plan::quiet`) is taken
/// as there unless a click found it gone (ruling 33). A "Check again" (`Ask::Distro`, ruling 46) reads it as the click
/// does, and keeps what it finds. `program` says whether a supported harness that isn't installed refuses here too.
async fn restart_plan(
    st: &AppState,
    info: &SessionInfo,
    ask: Ask,
    note: String,
    program: Program,
) -> Result<ResumePlan, String> {
    use super::sessions::{folder_gone, profile_removed, resolve_with, resume_restart_mode, resume_session_blocking};
    let Some(agent) = info.agent.clone() else {
        return Err("It is already running.".into());
    };
    if let Some(reason) = profile_removed(st, info) {
        return Err(reason);
    }
    let gone = {
        let (st, info) = (st.clone(), info.clone());
        tokio::task::spawn_blocking(move || super::resume_plan::launch_gone_as(&st, &info, ask))
            .await
            .map_err(|e| e.to_string())?
    };
    if gone {
        return Err(folder_gone(&info.cwd));
    }
    let session = resume_session_blocking(st, ask, &info.tab_id, Some(&agent)).await?;
    // The tab's own mode, but Manual for an administrator agent, as `sessions::restart_as` takes the one the window sends
    // from this plan (slice 6j2 decision 10).
    let mode = resume_restart_mode(info, info.mode);
    let run = resolve_with(
        st,
        Some(&info.profile_id),
        Some(&agent),
        None,
        session.target(),
        mode,
        info.preset.as_deref(),
        true,
        info.elevated,
    )
    .await
    .map_err(|(_, message)| message)?;
    if program == Program::Checked {
        super::sessions::check_agent_installed(st, &run, Some(&agent)).map_err(|(_, message)| message)?;
    }
    super::resume_plan::restarted(info, &agent, &session, mode, &run, Some(note))
}

/// Where a Restart whose harness isn't installed is refused.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Program {
    /// On the bar already, for a Restart that a lasting refusal offers (#540).
    Checked,
    /// By the click alone, as ever with "Allow Marshell to Input" off and in an administrator tab. In Command Prompt the
    /// bar refuses all the same: its command names the harness's file (#543).
    AtTheClick,
}

/// The plan of Resume (b) typing `line` into the live tab `info`: what the bar shows (`typed_plan`), and what a click's
/// `shown` is held to (`Typist::resume_live`).
fn typed(info: &SessionInfo, line: String) -> ResumePlan {
    ResumePlan {
        start: marshell_protocol::api::ResumeStart::Types {
            harness: info.agent.clone().unwrap_or_default(),
            line,
        },
        directory: None,
        gone: None,
        note: None,
    }
}

/// Why Resume (b) has no folder when the harness never reported one.
const NO_HARNESS_DIR: &str = "Its harness never said which folder it worked in, so Marshell can't tell where its \
                              conversation is.";

/// The line Resume (b) types for the tab's conversation (`resume_live`): in the folder the tab's harness last reported,
/// where its conversation lives (the owner's ruling 17), never the launch folder. Refused when the harness never reported
/// one, or when that folder is gone or can't be gone to (the side pane's guard, `folder_refusal`): never another folder.
/// `ask`: the click asks a WSL distro about the conversation's path (`Ask::Distro`); the bar's plan never reads a
/// distro's share (`Ask::IfRunning`, the owner's ruling 38), neither for the conversation nor for a folder on a share or
/// of a WSL tab, which the click checks before anything is typed, and remembers when gone (ruling 33).
pub(super) async fn resume_line(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<String, Refusal> {
    line_of(st, info, ask).await.map_err(|untyped| untyped.refusal)
}

/// `resume_line`, and whether what refuses it lasts, for the bar's plan (`typed_plan_as`).
async fn line_of(st: &AppState, info: &SessionInfo, ask: Ask) -> Result<String, Untyped> {
    // The conversation's own folder, as the history recorder keeps it (#410, the owner's ruling 48), for a harness whose
    // conversations it keeps, an own agent's by its program's (the owner's ruling of 2026-12-11); else the folder the
    // harness last reported, kept under the row's harness.
    let recorded = {
        let (st, info) = (st.clone(), info.clone());
        tokio::task::spawn_blocking(move || {
            info.agent
                .as_deref()
                .and_then(|agent| super::resume_plan::conversation_folder(&st, &info, agent))
        })
        .await
        .ok()
        .flatten()
    };
    let dir = recorded
        .or_else(|| {
            info.agent
                .as_deref()
                .and_then(|agent| st.registry().harness_dir(&info.tab_id, agent))
        })
        .ok_or_else(|| Untyped {
            refusal: Refusal::Folder(NO_HARNESS_DIR.into()),
            lasts: Some("Its harness never said which folder it worked in".into()),
        })?;
    // The folder came from a hook: it goes through the side pane's guard before a line goes to it. One the bar doesn't
    // read (on a share, or any folder of a WSL tab: `resume_plan::quiet`) is checked only by the click, which types
    // nothing until it has, and which keeps what it found for the tab's next bar (the owner's ruling 33): a folder it
    // found gone, or refused for any other reason, is the bar's refusal too, still unread (ruling 41).
    use super::resume_plan::{found_by_a_click, found_by_click, on_network_drive, quiet};
    if ask == Ask::IfRunning
        && let Some(found) = found_by_a_click(st, info, &dir)
    {
        return Err(Untyped::folder(&found, &dir));
    }
    // A folder on a mapped network drive is a network location, by its drive alone, for the bar and the click (the
    // owner's ruling 44): nothing reads it. The drive is the one `folder_check` would open, whatever the spelling (a
    // Git Bash or WSL one: ruling 48).
    if on_network_drive(st, info, &dir) {
        return Err(Untyped::folder(&crate::registry::ClickFound::Network, &dir));
    }
    if !quiet(st, info, &dir, ask) {
        let refused = super::history::folder_check(st, Some(&info.profile_id), &dir, "Resume").await;
        found_by_click(st, info, &dir, refused.as_ref().map(|(found, _)| found.clone()));
        if let Some((found, _)) = refused {
            return Err(Untyped::folder(&found, &dir));
        }
    }
    // Review Minor 2: a shell Marshell can't type into says so (rulings 3 and 4) before the harness's program is looked
    // up, so its refusal is never "isn't on PATH", which would say a PATH fix lets Marshell type.
    let shell = line_shell_of(st, info)?;
    let (st, info) = (st.clone(), info.clone());
    tokio::task::spawn_blocking(move || {
        let (word, words) = super::outside::tab_resume_words(&st, &info, ask)
            .map_err(|reason| Untyped::no_words(&st, &info, reason))?;
        let program = absolute_program(&word).map_err(|refusal| Untyped {
            refusal,
            lasts: Some(format!("{word} isn't on PATH")),
        })?;
        Ok(typed_line(shell, &dir, &program, &words))
    })
    .await
    .map_err(|e| Refusal::NoCommand(e.to_string()))?
}

/// The harness's program by its absolute path (#450): a word that is a path already, or the file the word runs from on
/// the PATH a tab's program is looked up on (`detect::tab_path`), so no function or alias of that name runs instead.
fn absolute_program(word: &str) -> Result<PathBuf, Refusal> {
    let path = Path::new(word);
    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }
    let search = crate::profiles::detect::tab_path().or_else(|| std::env::var_os("PATH"));
    search
        .and_then(|search| crate::profiles::detect::command_path_in(&search, word))
        .filter(|found| found.is_absolute())
        .ok_or_else(|| Refusal::NoCommand(format!("{word} isn't on PATH.")))
}

/// The shells Resume (b) has a line for (#450), each quoted its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineShell {
    PowerShell,
    /// bash on this PC: Git Bash's, or MSYS2's.
    Bash,
}

/// `line_shell` for the tab `info`'s profile. A tab whose profile is gone has no shell Marshell can name.
fn line_shell_of(st: &AppState, info: &SessionInfo) -> Result<LineShell, Refusal> {
    let (family, command) = {
        let doc = st.0.profiles.lock().unwrap();
        doc.profiles
            .iter()
            .find(|p| p.id == info.profile_id)
            .map(|p| (p.family, p.command.first().cloned()))
    }
    .ok_or(Refusal::NoInput(None))?;
    line_shell(family, command.as_deref())
}

/// The shell a profile of `family` that runs `command` takes Marshell's line in, or why it takes none, in its own words:
/// Command Prompt never gets one (the owner's ruling 4), and zsh, fish and a WSL tab not until #450's later stages
/// (ruling 3), whose bash is behind `wsl.exe`, where Windows can't read what it runs.
pub(crate) fn line_shell(family: ShellFamily, command: Option<&str>) -> Result<LineShell, Refusal> {
    match family {
        ShellFamily::PowerShell => Ok(LineShell::PowerShell),
        ShellFamily::Cmd => Err(Refusal::CommandPrompt),
        ShellFamily::Wsl => Err(Refusal::NotYet),
        ShellFamily::Posix => match command.map(crate::profiles::detect::program_name).as_deref() {
            Some("bash") => Ok(LineShell::Bash),
            _ => Err(Refusal::NotYet),
        },
    }
}

/// The line Resume (b) types (#450's quoting): it goes to `dir`, stopping there if it can't, then runs `program` by its
/// absolute path with `words`, every one single-quoted, so no function or alias of a word's name runs instead.
/// - PowerShell: `Set-Location` is module-qualified, `-ErrorAction Stop` ends the line when the folder is gone, and `&`
///   runs the path.
/// - bash: `\builtin cd --` (no alias expands after a backslash, and `builtin` skips a `cd` function), `&&`, then
///   `\builtin command` with the path, which skips a function named like it. `'\''` quotes a `'`, and single quotes keep
///   `!` from history expansion (the shell refuses where `histchars` changed). On Windows the paths take forward
///   slashes: Git Bash reads `C:/x` as the Windows path it is, and a name with a `/` runs as a path, never from PATH.
pub(crate) fn typed_line(shell: LineShell, dir: &str, program: &Path, words: &[String]) -> String {
    use crate::profiles::detect::{posix_quote, powershell_quote};
    let program = program.to_string_lossy();
    let (mut line, quote): (String, fn(&str) -> String) = match shell {
        LineShell::PowerShell => (
            format!(
                "Microsoft.PowerShell.Management\\Set-Location -LiteralPath {} -ErrorAction Stop; & {}",
                powershell_quote(dir),
                powershell_quote(&program)
            ),
            powershell_quote,
        ),
        LineShell::Bash => {
            let path = |p: &str| {
                if cfg!(windows) {
                    p.replace('\\', "/")
                } else {
                    p.to_string()
                }
            };
            (
                format!(
                    "\\builtin cd -- {} && \\builtin command {}",
                    posix_quote(&path(dir)),
                    posix_quote(&path(&program))
                ),
                posix_quote,
            )
        }
    };
    for word in words {
        line.push(' ');
        line.push_str(&quote(word));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "claude --resume 0123";

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
    }

    fn reading(at_prompt: bool) -> PromptReading {
        PromptReading {
            at_prompt,
            own_start: None,
            exited: false,
            frozen: false,
            wsl: false,
        }
    }

    /// The shell's own process in these tests.
    const ROOT: u32 = 1;

    /// A child of the shell (`ROOT`).
    fn process(pid: u32, program: &str, started: Option<SystemTime>) -> Process {
        Process {
            pid,
            parent: ROOT,
            program: program.into(),
            started,
        }
    }

    /// A pwsh shell whose tree is `processes`.
    fn shell_of(processes: &[Process]) -> Tree {
        Tree {
            root: ROOT,
            root_program: "pwsh".into(),
            processes: processes.to_vec(),
            others_on_console: Some(0),
        }
    }

    fn check_shell(
        reading: &PromptReading,
        tree: Option<&Tree>,
        interactive_ssh: &dyn Fn(&Process) -> Option<bool>,
    ) -> Result<(), Refusal> {
        super::check_shell(reading, INTEGRATED_SHELLS, tree, interactive_ssh)
    }

    fn no_ssh(_: &Process) -> Option<bool> {
        Some(false)
    }

    fn row(state: SessionState) -> SessionInfo {
        SessionInfo {
            tab_id: "t".into(),
            name: "pwsh".into(),
            agent: None,
            harness: None,
            profile_id: "p".into(),
            cwd: "C:/x".into(),
            current_dir: None,
            ssh: None,
            project: "C:/x".into(),
            current_project: None,
            subfolder: String::new(),
            mode: None,
            state,
            command: marshell_protocol::api::CommandState::Unknown,
            paused: false,
            foreground: None,
            live: None,
            activity: None,
            status_note: None,
            muted: false,
            elevated: false,
            attention: None,
            stuck: None,
            preset: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
        }
    }

    /// The owner dropped the shell panel's `cd` on 2026-12-09: Resume alone types.
    #[test]
    fn the_allow_list_holds_resume_alone() {
        assert_eq!(ALLOW_LIST, [InputFeature::ResumeHarness]);
        for feature in ALLOW_LIST {
            assert_eq!(check_request(true, *feature, LINE), Ok(()));
        }
    }

    #[test]
    fn nothing_is_typed_with_the_toggle_off() {
        for feature in ALLOW_LIST {
            assert_eq!(check_request(false, *feature, LINE), Err(Refusal::Off));
        }
    }

    /// The text can't press a key of its own: no line break, no Escape, no C1.
    #[test]
    fn only_one_line_of_printable_text_is_typed() {
        for text in [
            "",
            "  ",
            "a\rb",
            "a\nb",
            "a\x1b[201~b",
            "a\u{9b}b",
            "a\tb",
            &"x".repeat(MAX_CHARS + 1),
        ] {
            assert_eq!(
                check_request(true, InputFeature::ResumeHarness, text),
                Err(Refusal::Text),
                "{text:?}"
            );
        }
        assert_eq!(check_request(true, InputFeature::ResumeHarness, "cd 'C:\\a b'"), Ok(()));
    }

    /// Fix round 2, finding 5 of #411: a terminal off the list (the shell panel's) was typed into only for the panel's
    /// `cd`, which the owner dropped. Resume types into a tab, so one with no row is no terminal to type into.
    #[test]
    fn a_tab_with_no_row_is_refused() {
        for (elevated, harness, held) in [(false, false, false), (true, true, true)] {
            assert_eq!(
                check_tab(elevated, None, harness, held),
                Err(Refusal::NoTerminal),
                "{elevated} {harness} {held}"
            );
        }
    }

    #[test]
    fn an_administrator_tab_is_refused() {
        assert_eq!(
            check_tab(true, Some(&row(SessionState::Running)), false, false),
            Err(Refusal::Elevated)
        );
    }

    #[test]
    fn a_held_tab_is_refused() {
        assert_eq!(
            check_tab(false, Some(&row(SessionState::Running)), false, true),
            Err(Refusal::Held)
        );
    }

    #[test]
    fn a_tab_running_a_harness_is_refused() {
        assert_eq!(
            check_tab(false, Some(&row(SessionState::Running)), true, false),
            Err(Refusal::Harness)
        );
        let mut typed = row(SessionState::Running);
        typed.harness = Some("claude".into());
        assert_eq!(check_tab(false, Some(&typed), false, false), Err(Refusal::Harness));
    }

    #[test]
    fn a_paused_or_ended_tab_is_refused() {
        let mut paused = row(SessionState::Running);
        paused.paused = true;
        assert_eq!(check_tab(false, Some(&paused), false, false), Err(Refusal::Paused));
        assert_eq!(
            check_tab(false, Some(&row(SessionState::Ended)), false, false),
            Err(Refusal::Ended)
        );
        let frozen = PromptReading {
            frozen: true,
            ..reading(true)
        };
        assert_eq!(
            check_shell(&frozen, Some(&shell_of(&[])), &no_ssh),
            Err(Refusal::Paused)
        );
        let exited = PromptReading {
            exited: true,
            ..reading(true)
        };
        assert_eq!(check_shell(&exited, Some(&shell_of(&[])), &no_ssh), Err(Refusal::Ended));
    }

    #[test]
    fn a_plain_shell_at_its_attested_prompt_passes_the_checks() {
        assert_eq!(
            check_tab(false, Some(&row(SessionState::Running)), false, false),
            Ok(())
        );
        assert_eq!(check_shell(&reading(true), Some(&shell_of(&[])), &no_ssh), Ok(()));
    }

    /// The owner's ruling 16 (2026-12-09): any program the shell started that still runs refuses, however long before
    /// the prompt: a GUI app, a REPL or a harness left in the background, and one whose start can't be read.
    #[test]
    fn any_program_the_shell_started_that_still_runs_is_refused() {
        for (program, started) in [
            ("notepad", Some(at(1))),
            ("python", Some(at(1))),
            ("claude", Some(at(1))),
            ("python", None),
        ] {
            let tree = [process(7, program, started)];
            assert_eq!(
                check_shell(&reading(true), Some(&shell_of(&tree)), &no_ssh),
                Err(Refusal::Started),
                "{program}"
            );
        }
    }

    /// The reading has a prompt only when the last state change was an attested A.
    #[test]
    fn a_shell_that_isnt_at_its_attested_prompt_is_refused() {
        assert_eq!(
            check_shell(&reading(false), Some(&shell_of(&[])), &no_ssh),
            Err(Refusal::NotAtPrompt)
        );
    }

    /// The shell's program file must be one Marshell's integration loads into; any other is refused (cmd, which has no
    /// input keys, a shell with no script of Marshell's, a link whose target reports another name). PowerShell passes now
    /// (#450): its readiness comes from its own answer, never from a bracketed paste.
    #[test]
    fn a_program_file_that_isnt_an_integrated_shell_is_refused() {
        let prompt = reading(true);
        // cmd is refused as itself (`a_command_prompt_tab_is_refused_as_command_prompt`).
        for program in ["nu", "elvish", "xonsh", "pwsh-preview", "fake-agent"] {
            let tree = Tree {
                root_program: program.into(),
                ..shell_of(&[])
            };
            assert_eq!(
                check_shell(&prompt, Some(&tree), &no_ssh),
                Err(Refusal::NoInput(None)),
                "{program}"
            );
        }
        for program in ["pwsh", "powershell", "bash", "zsh", "fish"] {
            let tree = Tree {
                root_program: program.into(),
                ..shell_of(&[])
            };
            assert_eq!(check_shell(&prompt, Some(&tree), &no_ssh), Ok(()), "{program}");
        }
        let unnamed = Tree {
            root_program: String::new(),
            ..shell_of(&[])
        };
        assert_eq!(check_shell(&prompt, Some(&unnamed), &no_ssh), Err(Refusal::Unreadable));
    }

    /// #450, the lead's note on #411's final review: the shell's own start (Git Bash's real `usr\bin\bash.exe`, started by
    /// its launcher) is the process the core pinned at the shell's first attested mark, by its pid and creation time
    /// together. Nothing else passes for it, whatever its name or its start time: a reused pid with another creation time,
    /// a process with the pinned creation time and another pid, the pinned pair under another parent, and anything where
    /// nothing was pinned. No clock is compared, so a clock set since changes nothing.
    #[test]
    fn only_the_pinned_pid_and_creation_time_is_the_shells_own_start() {
        let own = OwnStart {
            pid: 8,
            started: at(10),
            leftover: None,
        };
        let pinned = PromptReading {
            own_start: Some(own),
            ..reading(true)
        };
        let bash = |processes: &[Process]| Tree {
            root_program: "bash".into(),
            ..shell_of(processes)
        };
        let real = process(8, "bash", Some(at(10)));
        assert_eq!(
            check_shell(&pinned, Some(&bash(std::slice::from_ref(&real))), &no_ssh),
            Ok(())
        );
        let refused = [
            // The pid reused by a program started since.
            process(8, "bash", Some(at(11))),
            process(8, "bash", Some(at(9))),
            process(8, "bash", None),
            // Another process carrying the same creation time.
            process(9, "bash", Some(at(10))),
            // The pinned pair, but not the shell's own child.
            Process {
                parent: 5,
                ..real.clone()
            },
        ];
        for p in refused {
            let (pid, started, parent) = (p.pid, p.started, p.parent);
            assert_eq!(
                check_shell(&pinned, Some(&bash(&[p])), &no_ssh),
                Err(Refusal::Started),
                "{pid} {started:?} {parent}"
            );
        }
        // The own start and a second program: the second refuses.
        assert_eq!(
            check_shell(
                &pinned,
                Some(&bash(&[real.clone(), process(9, "python", Some(at(12)))])),
                &no_ssh
            ),
            Err(Refusal::Started)
        );
        // Nothing pinned: nothing is exempt.
        assert_eq!(
            check_shell(&reading(true), Some(&bash(&[real])), &no_ssh),
            Err(Refusal::Started)
        );
    }

    /// The owner's ruling 1 of 2026-12-11: the Git Bash a launched harness left passes as the chain pinned below its own
    /// start (`OwnStart::leftover`), each step by pid, creation time and the parent before it, and nothing else does: a
    /// program the shell at the prompt started, a step whose pid was reused, or a step under another parent.
    #[test]
    fn git_bashs_leftover_chain_passes_only_as_pinned() {
        let pinned = PromptReading {
            own_start: Some(OwnStart {
                pid: 8,
                started: at(10),
                leftover: Some([(9, at(11)), (10, at(12))]),
            }),
            ..reading(true)
        };
        let step = |pid, parent, started| Process {
            parent,
            ..process(pid, "bash", Some(at(started)))
        };
        let chain = [step(8, 1, 10), step(9, 8, 11), step(10, 9, 12)];
        let tree = |processes: &[Process]| Tree {
            root_program: "bash".into(),
            ..shell_of(processes)
        };
        assert_eq!(check_shell(&pinned, Some(&tree(&chain)), &no_ssh), Ok(()));
        let mut started = chain.to_vec();
        started.push(Process {
            parent: 10,
            ..process(11, "python", Some(at(13)))
        });
        let mut reused = chain.to_vec();
        reused[2].started = Some(at(14));
        let mut moved = chain.to_vec();
        moved[2].parent = 8;
        for (what, processes) in [("started", started), ("reused", reused), ("moved", moved)] {
            assert_eq!(
                check_shell(&pinned, Some(&tree(&processes)), &no_ssh),
                Err(Refusal::Started),
                "{what}"
            );
        }
    }

    /// Review finding 2 of #411: a WSL tab's tree is only `wsl.exe` to Windows, however empty it looks.
    #[test]
    fn a_wsl_tab_passes_only_while_wsl_exe_has_no_windows_child() {
        // The owner's ruling 2 of 2026-12-11: Windows sees `wsl.exe` alone, so in place of the tree's check Marshell
        // relies on the shell's nonce-attested answer at its prompt, and on `wsl.exe` having no Windows child.
        let wsl = PromptReading {
            wsl: true,
            ..reading(true)
        };
        let tree = |processes: &[Process], others: Option<usize>| Tree {
            root_program: "wsl".into(),
            others_on_console: others,
            ..shell_of(processes)
        };
        assert_eq!(check_shell(&wsl, Some(&tree(&[], Some(0))), &no_ssh), Ok(()));
        // A Windows program the distro started through interop runs under `wsl.exe`.
        assert_eq!(
            check_shell(
                &wsl,
                Some(&tree(&[process(9, "notepad", Some(at(3)))], Some(0))),
                &no_ssh
            ),
            Err(Refusal::Started)
        );
        assert_eq!(
            check_shell(&wsl, Some(&tree(&[], Some(1))), &no_ssh),
            Err(Refusal::Unreadable)
        );
        assert_eq!(check_shell(&wsl, None, &no_ssh), Err(Refusal::Unreadable));
        assert_eq!(
            check_shell(
                &PromptReading {
                    at_prompt: false,
                    ..wsl
                },
                Some(&tree(&[], Some(0))),
                &no_ssh
            ),
            Err(Refusal::NotAtPrompt)
        );
        // A WSL tab's root that isn't `wsl.exe` is nothing the ruling covers.
        let other = Tree {
            root_program: "pwsh".into(),
            ..tree(&[], Some(0))
        };
        assert_eq!(check_shell(&wsl, Some(&other), &no_ssh), Err(Refusal::Unreadable));
    }

    /// Review finding 4 of #411: what a `wsl.exe` runs inside the distro can't be seen from Windows, so unless its own
    /// command line is an interactive ssh it is unknown, never "no ssh".
    #[test]
    fn a_wsl_descendant_is_an_ssh_or_unknown() {
        let wsl = process(9, "wsl", Some(at(3)));
        let is_ssh = |name: &str| name == "ssh";
        let words = |line: &'static str| move |_: u32| Some(line.split(' ').map(str::to_string).collect());
        assert_eq!(interactive_ssh(&wsl, &is_ssh, &words("wsl.exe -e ssh box")), Some(true));
        for line in ["wsl.exe -e bash -c ssh_box", "wsl.exe", "wsl.exe -e sleep 100"] {
            assert_eq!(interactive_ssh(&wsl, &is_ssh, &words(line)), None, "{line}");
        }
        assert_eq!(
            check_shell(&reading(true), Some(&shell_of(&[wsl])), &|p: &Process| {
                interactive_ssh(p, &is_ssh, &words("wsl.exe -e bash -c ssh_box"))
            }),
            Err(Refusal::Ssh)
        );
    }

    /// Review finding 5 of #411: a process on the shell's console that its tree lost refuses, and so does a console that
    /// can't be told.
    #[test]
    fn a_process_on_the_console_outside_the_tree_is_refused() {
        for others in [Some(1), None] {
            let tree = Tree {
                others_on_console: others,
                ..shell_of(&[])
            };
            assert_eq!(
                check_shell(&reading(true), Some(&tree), &no_ssh),
                Err(Refusal::Unreadable),
                "{others:?}"
            );
        }
    }

    #[test]
    fn a_tree_that_cant_be_read_is_refused() {
        assert_eq!(check_shell(&reading(true), None, &no_ssh), Err(Refusal::Unreadable));
    }

    /// Anywhere in the tree, and started long before the prompt: an `ssh` in the background reads the same console
    /// input. One whose command line can't be read refuses too.
    #[test]
    fn an_interactive_ssh_anywhere_in_the_tree_is_refused() {
        let tree = [
            process(7, "ssh", Some(at(1))),
            process(8, "notepad", Some(at(2))),
            process(9, "wsl", Some(at(3))),
        ];
        let argv = |pid: u32| -> Option<Vec<String>> {
            match pid {
                7 => Some(vec!["ssh".into(), "box".into()]),
                9 => Some(vec!["wsl.exe".into(), "-e".into(), "ssh".into(), "box".into()]),
                _ => None,
            }
        };
        let is_ssh = |name: &str| name == "ssh";
        let ssh = |p: &Process| interactive_ssh(p, &is_ssh, &argv);
        assert_eq!(
            check_shell(&reading(true), Some(&shell_of(&tree)), &ssh),
            Err(Refusal::Ssh)
        );
        assert_eq!(
            check_shell(&reading(true), Some(&shell_of(&tree[1..])), &ssh),
            Err(Refusal::Ssh)
        );
        assert_eq!(
            check_shell(&reading(true), Some(&shell_of(&tree[1..2])), &ssh),
            Err(Refusal::Started)
        );
        let git = |_: u32| Some(vec!["ssh".to_string(), "git@host".into(), "git-receive-pack".into()]);
        assert_eq!(interactive_ssh(&tree[0], &is_ssh, &git), Some(false));
        let unread = |_: u32| None;
        assert_eq!(interactive_ssh(&tree[0], &is_ssh, &unread), None);
        assert_eq!(interactive_ssh(&tree[2], &is_ssh, &unread), None);
        assert_eq!(
            check_shell(&reading(true), Some(&shell_of(&tree[..1])), &|p: &Process| {
                interactive_ssh(p, &is_ssh, &unread)
            }),
            Err(Refusal::Ssh)
        );
    }

    /// #450's quoting for PowerShell: the module-qualified `Set-Location -LiteralPath`, the harness by its absolute path
    /// after `&`, and every word single-quoted with `'` and its four look-alikes doubled.
    #[test]
    fn resumes_powershell_line_quotes_every_word_and_names_set_location_by_its_module() {
        let words = ["--resume".to_string(), "abc-1".into(), "it's ‘x’ ‚y‛".into()];
        let line = typed_line(
            LineShell::PowerShell,
            "C:\\a b's",
            Path::new("C:\\Program Files\\h\\h.exe"),
            &words,
        );
        assert_eq!(
            line,
            "Microsoft.PowerShell.Management\\Set-Location -LiteralPath 'C:\\a b''s' -ErrorAction Stop; \
             & 'C:\\Program Files\\h\\h.exe' '--resume' 'abc-1' 'it''s ‘‘x’’ ‚‚y‛‛'"
        );
        assert!(!super::super::fill::has_control(&line));
    }

    /// #450 stage 2: bash's line goes to the folder with `\builtin cd --`, past any `cd` alias or function, stopping
    /// there if it can't, then runs the harness by its absolute path through `\builtin command`, past a function of that
    /// name; every word is single-quoted with `'\''`, so `!!`, `$` and a backtick stay literal. On Windows the paths take
    /// forward slashes, which Git Bash reads as the Windows paths they are and runs as paths, never a PATH lookup.
    #[test]
    fn resumes_bash_line_quotes_every_word_and_goes_past_functions() {
        let words = ["--resume".to_string(), "abc-1".into(), "it's !! $x `y`".into()];
        let (dir, program) = if cfg!(windows) {
            ("C:\\a b's", "C:\\Program Files\\h\\h.exe")
        } else {
            ("/a b's", "/opt/h/h")
        };
        let line = typed_line(LineShell::Bash, dir, Path::new(program), &words);
        let want = if cfg!(windows) {
            r"\builtin cd -- 'C:/a b'\''s' && \builtin command 'C:/Program Files/h/h.exe' '--resume' 'abc-1' 'it'\''s !! $x `y`'"
        } else {
            r"\builtin cd -- '/a b'\''s' && \builtin command '/opt/h/h' '--resume' 'abc-1' 'it'\''s !! $x `y`'"
        };
        assert_eq!(line, want);
        assert!(!super::super::fill::has_control(&line));
    }

    /// PowerShell and bash get a line (#450 stages 1 and 2); Command Prompt never does (the owner's ruling 4 of
    /// 2026-12-10), and zsh, fish and a WSL tab not yet. Each says why in its own words: Git Bash is never called Command
    /// Prompt, nor a shell without Marshell's integration (ruling 3).
    #[test]
    fn powershell_and_bash_get_a_resume_line_and_the_rest_say_why() {
        let shell = |family, command: &str| line_shell(family, Some(command));
        assert_eq!(shell(ShellFamily::PowerShell, "pwsh.exe"), Ok(LineShell::PowerShell));
        for bash in [
            r"C:\Program Files\Git\bin\bash.exe",
            "C:/msys64/usr/bin/bash.exe",
            "/bin/bash",
        ] {
            assert_eq!(shell(ShellFamily::Posix, bash), Ok(LineShell::Bash), "{bash}");
        }
        assert_eq!(shell(ShellFamily::Cmd, "cmd.exe"), Err(Refusal::CommandPrompt));
        for (family, command) in [
            (ShellFamily::Posix, "/bin/zsh"),
            (ShellFamily::Posix, "/usr/bin/fish"),
            (ShellFamily::Wsl, "wsl.exe"),
        ] {
            assert_eq!(shell(family, command), Err(Refusal::NotYet), "{command}");
        }
        assert_eq!(line_shell(ShellFamily::Posix, None), Err(Refusal::NotYet));
        assert!(Refusal::CommandPrompt.text().contains("Command Prompt"));
        for refusal in [Refusal::NotYet, Refusal::NoInput(None)] {
            let text = refusal.text();
            assert!(
                !text.contains("Command Prompt") && !text.contains("integration"),
                "{text}"
            );
        }
        let not_yet = Refusal::NotYet.text();
        assert!(not_yet.contains("zsh") && not_yet.contains("WSL"), "{not_yet}");
    }

    /// Ruling 4: a Command Prompt tab is refused as Command Prompt, by its program, whatever its profile says.
    #[test]
    fn a_command_prompt_tab_is_refused_as_command_prompt() {
        let tree = Tree {
            root_program: "cmd".into(),
            ..shell_of(&[])
        };
        assert_eq!(
            check_shell(&reading(true), Some(&tree), &no_ssh),
            Err(Refusal::CommandPrompt)
        );
    }

    /// Every `no-<code>` word of a shell's script: PowerShell quotes each, bash mostly doesn't, so a code is read up to the
    /// first byte that can't be in one. Comments name codes too, which only adds codes to check.
    fn reason_codes(script: &str) -> Vec<&str> {
        let mut codes: Vec<&str> = script
            .match_indices("no-")
            .filter(|(at, _)| !script[..*at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '-'))
            .filter_map(|(at, _)| {
                let word = &script[at..];
                let end = word[3..]
                    .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
                    .map_or(word.len(), |n| n + 3);
                let word = word[..end].trim_end_matches('-');
                (word.len() > 3).then_some(word)
            })
            .collect();
        codes.sort();
        codes.dedup();
        codes
    }

    /// Review Minor 7: every answer and reason Marshell's PowerShell and bash scripts can give has a sentence of its own,
    /// so no raw `no-<code>` reaches the window (#415, #416).
    #[test]
    fn every_reason_marshells_powershell_and_bash_scripts_give_has_its_own_sentence() {
        let ps1 = reason_codes(include_str!("../../shell/marshell.ps1"));
        for code in ["no-buffer", "no-file", "no-armed", "no-changed", "no-text", "no-taken"] {
            assert!(ps1.contains(&code), "{code} in {ps1:?}");
        }
        let bash = reason_codes(include_str!("../../shell/marshell.bash"));
        for code in [
            "no-buffer",
            "no-cont",
            "no-shadow",
            "no-cdspell",
            "no-histchars",
            "no-pending",
            "no-file",
            "no-text",
            "no-armed",
            "no-changed",
            "no-vicmd",
            "no-taken",
            "no-oldbash",
            "no-readline",
            "no-promptvars",
        ] {
            assert!(bash.contains(&code), "{code} in {bash:?}");
        }
        for code in ps1.into_iter().chain(bash) {
            let text = reason_text(code);
            assert!(!text.contains(code), "{code}: {text}");
        }
        // Neither shell's name where both give it.
        assert!(!reason_text("no-taken").contains("PowerShell"));
        // The owner's ruling 1 of 2026-12-12: the oldest bash Marshell types into is 5.1.
        assert_eq!(
            reason_text("no-oldbash"),
            "This bash is older than 5.1, the oldest bash Marshell types into."
        );
    }

    /// A word that is a path stays; a name is looked up, and one on no PATH is refused, never typed bare.
    #[test]
    fn the_harness_runs_by_its_absolute_path() {
        let exe = std::env::current_exe().unwrap();
        assert_eq!(absolute_program(&exe.to_string_lossy()), Ok(exe));
        assert!(matches!(
            absolute_program("no-such-program-marshell-test"),
            Err(Refusal::NoCommand(_))
        ));
    }

    /// #450: each answer of the shell's, or the lack of one, has its refusal and a sentence for the window (#415, #416).
    /// Text on the line, and Marshell's own line not yet run, read as typed text; a reason the shell gave keeps its own.
    #[test]
    fn each_input_refusal_has_its_sentence() {
        let cases = [
            (InputRefusal::NotOffered(None), Refusal::NoInput(None)),
            (InputRefusal::Spent(Spent::Unanswered), Refusal::Unanswered),
            (InputRefusal::Spent(Spent::Used), Refusal::Pending),
            (InputRefusal::Spent(Spent::NotRun), Refusal::NotRun),
            (InputRefusal::Answer("no-buffer".into()), Refusal::Typed),
            (
                InputRefusal::Answer("no-vicmd".into()),
                Refusal::NotReady("no-vicmd".into()),
            ),
            (InputRefusal::Timeout, Refusal::NoAnswer),
            (InputRefusal::AcceptUnanswered, Refusal::MayHaveRun),
            (InputRefusal::AcceptMoved("no-armed".into()), Refusal::PromptMoved),
            (InputRefusal::Moved, Refusal::NotAtPrompt),
            (InputRefusal::NoFile, Refusal::StartedOff),
            (InputRefusal::Write("x".into()), Refusal::File),
            (InputRefusal::TypedSince, Refusal::TypedSince),
            // #443, review round 2: a write that panicked after its first key may have run the line.
            (InputRefusal::Interrupted, Refusal::MayHaveRun),
        ];
        // The owner's ruling 2 of 2026-12-12, word for word.
        assert_eq!(
            Refusal::TypedSince.text(),
            "You've typed in this tab since its prompt. Press Ctrl+C for a fresh prompt, then try again."
        );
        for (input, refusal) in cases {
            assert_eq!(Refusal::from_input(input), refusal);
        }
        assert!(Refusal::NotReady("no-vicmd".into()).text().contains("Vi command mode"));
        assert!(
            Refusal::NoInput(Some("no-psreadline".into()))
                .text()
                .contains("PSReadLine")
        );
        assert!(Refusal::NotReady("no-other".into()).text().contains("no-other"));
        // Review Minor 6: a prompt whose offer a query with no answer spent says nothing was typed, and how to get a new
        // prompt; one whose offer Marshell's own line spent says that line hasn't finished.
        let unanswered = Refusal::Unanswered.text();
        assert!(
            unanswered.contains("didn't answer") && unanswered.contains("new prompt"),
            "{unanswered}"
        );
        assert!(!unanswered.contains("typed"), "{unanswered}");
        assert!(Refusal::Pending.text().contains("Marshell's line"));
        // Review round 2, Minor 2: a prompt whose offer Marshell's refused or unanswered insert, or refused accept,
        // spent says the line didn't run, and how to get a new prompt; never to wait for one, which won't come.
        assert_eq!(
            Refusal::NotRun.text(),
            "Marshell's line didn't run at this prompt. Press Enter in the tab for a new prompt, then try again."
        );
        // Stage 1's review, Minor 3: GLOSSARY.md's word is tab.
        for refusal in [Refusal::StartedOff, Refusal::Unanswered, Refusal::NotRun] {
            let text = refusal.text();
            assert!(text.contains("tab") && !text.contains("terminal"), "{text}");
        }
        // Ruling 5: an accept with no answer may have run the line.
        assert_eq!(
            Refusal::MayHaveRun.text(),
            "The shell didn't answer; the line may have run."
        );
        // Review round 3, Minor 1: an accept refused after the prompt moved may have run the line too.
        assert_eq!(
            Refusal::PromptMoved.text(),
            "The shell's prompt changed before it answered; the line may have run."
        );
    }

    /// A Codex tab `t1` of a WSL profile launched in `cwd`, as a saved layout brings it back: every directory of a WSL
    /// tab is one the bar doesn't read (`resume_plan::quiet`, the owner's ruling 38). Its shell is a name no program
    /// has, and nothing here starts it.
    fn wsl_tab(home: &Path, cwd: &str) -> AppState {
        codex_tab(
            home,
            cwd,
            marshell_protocol::api::ShellFamily::Wsl,
            false,
            marshell_protocol::api::SessionMode::Manual,
        )
    }

    /// A Codex tab `t1` launched in `cwd` in `mode`, in a profile of `family` (`wsl`, its id, whatever the family),
    /// as administrator when `elevated`, as a saved layout brings it back. Its shell is a name no program has, and an
    /// administrator start goes to a helper that starts nothing.
    fn codex_tab(
        home: &Path,
        cwd: &str,
        family: marshell_protocol::api::ShellFamily,
        elevated: bool,
        mode: marshell_protocol::api::SessionMode,
    ) -> AppState {
        agent_tab(home, "codex", cwd, family, elevated, mode)
    }

    /// `codex_tab` for the agent `agent`, which may be an own one (`agents.json` in `home`).
    fn agent_tab(
        home: &Path,
        agent: &str,
        cwd: &str,
        family: marshell_protocol::api::ShellFamily,
        elevated: bool,
        mode: marshell_protocol::api::SessionMode,
    ) -> AppState {
        use marshell_protocol::api::{LayoutDoc, Profile, SavedTab};
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "Codex".into(),
            agent: Some(agent.into()),
            profile_id: "wsl".into(),
            cwd: cwd.into(),
            current_dir: None,
            mode: Some(mode),
            muted: false,
            elevated,
            preset: None,
            harness: Some(Some(agent.into())),
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        crate::layout::save(home, &layout).unwrap();
        let wsl = Profile {
            id: "wsl".into(),
            name: "WSL".into(),
            command: vec!["marshell-no-such-shell-410.exe".into()],
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let no_helper: crate::server::ElevatedSpawner =
            std::sync::Arc::new(|_, _| Err(anyhow::anyhow!("this test starts no process")));
        AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), vec![wsl])
            .with_agent_check(|_| true)
            .with_codex_version(Some("0.163.0".into()))
            .with_elevated_spawner(no_helper)
    }

    use super::super::resume_plan::temp_drive_is_remote;

    /// The owner's ruling 44 on #410: a folder on a mapped network drive is a network location for the typed line's
    /// click as well as its bar, by the drive's type alone, never read: both refuse it with one sentence. The temp
    /// folder's drive stands for the mapped one.
    #[tokio::test]
    async fn a_typed_lines_folder_on_a_mapped_network_drive_is_a_network_location() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        const ID: &str = "019b0000-0000-7000-8000-000000000444";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let project = work.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let dir = project.to_string_lossy().into_owned();
        let st = codex_tab(
            home.path(),
            &work.path().to_string_lossy(),
            ShellFamily::PowerShell,
            false,
            SessionMode::Manual,
        )
        .with_drive_is_remote(temp_drive_is_remote);
        // The harness reports its folder from its hook and no conversation file, which would be on the same drive.
        st.registry().set_state("t1", SessionState::Running);
        let report = crate::registry::HarnessReport::Running {
            agent: "codex",
            session_id: Some(ID),
            dir: Some(&dir),
        };
        st.registry().report_harness("t1", report);
        let info = live(&st);
        let bar = resume_line(&st, &info, Ask::IfRunning).await;
        let click = resume_line(&st, &info, Ask::Distro).await;
        let network = Refusal::Folder(format!("{dir} is on a network share, so Resume doesn't read it."));
        assert_eq!(bar, Err(network.clone()));
        assert_eq!(click, Err(network));
    }

    /// marshell-reviewer's Important 1 on `b97c8398` (#410, the owner's rulings 44 and 48): the typed line's folder is
    /// judged by the drive it opens through, so a WSL tab's `/mnt/<drive>/…` on a mapped network drive is a network
    /// location for the bar and the click, never read (the folder is there, so a read would have found it).
    #[tokio::test]
    async fn a_typed_lines_wsl_folder_on_a_mapped_network_drive_is_a_network_location() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        const ID: &str = "019b0000-0000-7000-8000-000000000448";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let project = work.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let text = project.to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(":/").unwrap();
        let linux = format!("/mnt/{}/{rest}", drive.to_ascii_lowercase());
        let st = codex_tab(
            home.path(),
            &work.path().to_string_lossy(),
            ShellFamily::Wsl,
            false,
            SessionMode::Manual,
        )
        .with_drive_is_remote(temp_drive_is_remote);
        st.registry().set_state("t1", SessionState::Running);
        let report = crate::registry::HarnessReport::Running {
            agent: "codex",
            session_id: Some(ID),
            dir: Some(&linux),
        };
        st.registry().report_harness("t1", report);
        let info = live(&st);
        let bar = resume_line(&st, &info, Ask::IfRunning).await;
        let click = resume_line(&st, &info, Ask::Distro).await;
        let network = Refusal::Folder(format!("{linux} is on a network share, so Resume doesn't read it."));
        assert_eq!(bar, Err(network.clone()), "the bar");
        assert_eq!(click, Err(network), "the click");
    }

    /// `POST /v1/sessions/t1/resume-plan/recheck` on `st`: its status and its body.
    async fn recheck_of(st: &AppState) -> (axum::http::StatusCode, serde_json::Value) {
        let res =
            super::super::resume_plan::recheck(axum::extract::State(st.clone()), axum::extract::Path("t1".into()))
                .await;
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or_default())
    }

    /// marshell-reviewer's Minor 2 on `b97c8398` (#410): the recheck sits behind the token, which never starts an
    /// administrator tab (`sessions::start_door`, as the token's Restart), so it refuses a live administrator tab before
    /// it reads anything of it: here its launch directory is gone, and the answer is the door's, not that.
    #[tokio::test]
    async fn a_recheck_of_an_administrator_tab_is_refused_before_it_reads_its_launch_directory() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().join("launch");
        std::fs::create_dir(&launch).unwrap();
        let st = codex_tab(
            home.path(),
            &launch.to_string_lossy(),
            ShellFamily::PowerShell,
            true,
            SessionMode::Manual,
        );
        std::fs::remove_dir(&launch).unwrap();
        live(&st);
        let (status, body) = recheck_of(&st).await;
        assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
        assert_eq!(body["reason"], crate::pty::elevated::API_START_COPY, "{body}");
    }

    /// #443 (the coordinator's change before review): the window branches on a refusal's kind, never on its sentence, so
    /// each `Refusal` has a kind of its own, written out here by name (`TypedRefusalKind`), and its sentence goes with
    /// it as `text()` makes it. A reason a refusal carries changes its sentence, never its kind.
    #[test]
    fn each_refusal_is_handed_to_the_window_as_its_own_kind_with_its_sentence() {
        use TypedRefusalKind as K;
        let all = [
            (Refusal::Off, K::Off),
            (Refusal::NotListed, K::NotListed),
            (Refusal::Text, K::Text),
            (Refusal::NoTerminal, K::NoTerminal),
            (Refusal::Elevated, K::Elevated),
            (Refusal::Paused, K::Paused),
            (Refusal::Ended, K::Ended),
            (Refusal::Held, K::Held),
            (Refusal::Harness, K::Harness),
            (Refusal::NotAtPrompt, K::NotAtPrompt),
            (Refusal::NoInput(None), K::NoInput),
            (Refusal::NoInput(Some("no-psreadline".into())), K::NoInput),
            (Refusal::CommandPrompt, K::CommandPrompt),
            (Refusal::NotYet, K::NotYet),
            (Refusal::StartedOff, K::StartedOff),
            (Refusal::Typed, K::Typed),
            (Refusal::TypedSince, K::TypedSince),
            (Refusal::Pending, K::Pending),
            (Refusal::Unanswered, K::Unanswered),
            (Refusal::NotRun, K::NotRun),
            (Refusal::NotReady("no-vicmd".into()), K::NotReady),
            (Refusal::NoAnswer, K::NoAnswer),
            (Refusal::MayHaveRun, K::MayHaveRun),
            (Refusal::PromptMoved, K::PromptMoved),
            (Refusal::File, K::File),
            (Refusal::Unreadable, K::Unreadable),
            (Refusal::Started, K::Started),
            (Refusal::Ssh, K::Ssh),
            (Refusal::Starting, K::Starting),
            (Refusal::NotLive, K::NotLive),
            (Refusal::NoCommand("codex isn't on PATH.".into()), K::NoCommand),
            (Refusal::Folder("Its folder no longer exists: C:/x".into()), K::Folder),
            (Refusal::PlanChanged, K::Changed),
            (Refusal::Failed, K::Failed),
        ];
        for (refusal, kind) in all {
            let typed = refusal.typed();
            assert_eq!(typed.kind, kind, "{refusal:?}");
            assert_eq!(typed.message, refusal.text(), "{refusal:?}");
        }
        // The window branches on these three: spelled out beside the sentences the old string errors carried.
        assert_eq!(
            Refusal::Off.typed().message,
            "Allow Marshell to Input is off.".to_string()
        );
        let json = serde_json::to_value(Refusal::Elevated.typed()).unwrap();
        assert_eq!(json["kind"], "elevated");
        assert_eq!(
            serde_json::to_value(Refusal::PlanChanged.typed()).unwrap()["kind"],
            "changed"
        );
    }

    /// #443 (review of `9bbfc012`): the window's typed Resume always holds the click to the plan its bar showed
    /// (`Typist::resume_live_shown` takes the plan, never an `Option`). A live tab of an own agent, whose program is a
    /// file by its absolute path, with Input on: the plan the bar shows now passes the comparison and goes on to the
    /// write (this test's tab has no terminal, so that is `NoTerminal`), and a plan that is stale is `PlanChanged`, which
    /// the window gets as the kind `changed`, nothing typed.
    #[tokio::test]
    async fn the_windows_typed_resume_refuses_a_plan_the_bar_didnt_show() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let project = work.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let program = work.path().join("my-codex-443.exe");
        std::fs::write(&program, "").unwrap();
        let own = serde_json::json!({
            "id": "my-codex", "name": "My Codex", "cli": "My Codex", "mark": "generic",
            "commands": [program.to_string_lossy()], "prompt": {"style": "none"}, "continue": ["resume", "--last"],
            "modes": {"manual": []},
        });
        std::fs::write(
            home.path().join("agents.json"),
            serde_json::json!({"version": 1, "agents": [own]}).to_string(),
        )
        .unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let st = agent_tab(
            home.path(),
            "my-codex",
            &cwd,
            ShellFamily::PowerShell,
            false,
            SessionMode::Manual,
        );
        st.0.settings.lock().unwrap().allow_input = Some(true);
        st.registry().set_state("t1", SessionState::Running);
        let dir = project.to_string_lossy().into_owned();
        let report = crate::registry::HarnessReport::Running {
            agent: "my-codex",
            session_id: None,
            dir: Some(&dir),
        };
        st.registry().report_harness("t1", report);
        let info = live(&st);
        let line = resume_line(&st, &info, Ask::Distro).await.expect("the line");
        let typist = st.typist_for_tests();
        let stale = typed(&info, format!("{line} --old"));
        let refused = typist.resume_live_shown("t1", stale).await;
        assert_eq!(refused, Err(Refusal::PlanChanged));
        assert_eq!(refused.unwrap_err().typed().kind, TypedRefusalKind::Changed);
        let shown = typed(&info, line);
        assert_eq!(typist.resume_live_shown("t1", shown).await, Err(Refusal::NoTerminal));
    }

    /// #540, the owner's ruling of 2026-12-24: which refusals restart the tab, with what the bar says of each, and which
    /// keep "Check again", because time or what the person does in the tab clears them. `Folder` and `NoCommand` are told
    /// apart where they are made (the tests below). Every reason a shell's script gives is on one side by name.
    #[test]
    fn each_refusal_restarts_the_tab_or_keeps_check_again() {
        let shell = |reason: &str| Refusal::NoInput(Some(reason.into()));
        let answer = |reason: &str| Refusal::NotReady(reason.into());
        let restarts = [
            (
                Refusal::CommandPrompt,
                "Command Prompt has no safe way to take Marshell's line",
            ),
            (Refusal::NotYet, "Marshell can't type into zsh, fish or a WSL tab yet"),
            (
                Refusal::StartedOff,
                "This tab started before Allow Marshell to Input was on",
            ),
            (
                Refusal::NoInput(None),
                "This shell doesn't offer Marshell a way to type its line",
            ),
            (
                Refusal::Text,
                "The line is too long for Marshell to type, or holds a control character",
            ),
            (
                shell("no-oldbash"),
                "This bash is older than 5.1, the oldest bash Marshell types into",
            ),
            (shell("no-language"), "PowerShell runs in Constrained Language mode"),
            (shell("no-psreadline"), "PSReadLine isn't loaded in this PowerShell"),
            (shell("no-readline"), "Something replaced the shell's line editor"),
            (shell(NO_EDITING), "Line editing is off in this bash"),
            (shell("no-bind"), "Marshell's keys couldn't be bound in this shell"),
            (
                shell("no-taken"),
                "Your shell binds one of the keys Marshell types with",
            ),
            (shell("no-promptvars"), "This bash has promptvars off"),
            (answer("no-shadow"), "Your shell defines a function named builtin or cd"),
            (answer("no-cdspell"), "Your bash has cdspell on"),
            (answer("no-histchars"), "Your bash changed its history characters"),
            (
                answer("no-defaults"),
                "Your PowerShell sets default parameters for Set-Location",
            ),
        ];
        for (refusal, why) in &restarts {
            assert_eq!(refusal.lasts().as_deref(), Some(*why), "{refusal:?}");
        }
        let clears = [
            Refusal::Paused,
            Refusal::Ended,
            Refusal::Held,
            Refusal::Harness,
            Refusal::NotAtPrompt,
            Refusal::Typed,
            Refusal::TypedSince,
            Refusal::Pending,
            Refusal::Unanswered,
            Refusal::NotRun,
            Refusal::NoAnswer,
            Refusal::MayHaveRun,
            Refusal::PromptMoved,
            Refusal::File,
            Refusal::Unreadable,
            Refusal::Started,
            Refusal::Ssh,
            Refusal::Starting,
            Refusal::NotLive,
            Refusal::PlanChanged,
            Refusal::Failed,
            Refusal::NoTerminal,
            Refusal::NotListed,
            shell("no-pushed"),
            answer("no-pushed"),
            answer("no-nested"),
            answer("no-vicmd"),
            answer("no-cont"),
            answer("no-buffer"),
            answer("no-pending"),
            answer("no-error"),
            answer("no-file"),
            answer("no-text"),
            answer("no-armed"),
            answer("no-changed"),
        ];
        for refusal in &clears {
            assert_eq!(refusal.lasts(), None, "{refusal:?}");
        }
        // Every reason the scripts name is above.
        let listed: Vec<&str> = restarts
            .iter()
            .map(|(refusal, _)| refusal)
            .chain(&clears)
            .filter_map(|refusal| match refusal {
                Refusal::NoInput(Some(reason)) | Refusal::NotReady(reason) => Some(reason.as_str()),
                _ => None,
            })
            .collect();
        for script in [
            include_str!("../../shell/marshell.ps1"),
            include_str!("../../shell/marshell.bash"),
        ] {
            for code in reason_codes(script) {
                assert!(listed.contains(&code), "{code} takes no side");
            }
        }
    }

    /// A live tab `t1` of an own agent, whose program is a file by its absolute path, in a profile of `family`, its
    /// harness returned to its shell, Allow Marshell to Input on. The harness reported `dir`, if any; `change` changes
    /// the agent before it is saved.
    fn own_tab(
        home: &Path,
        work: &Path,
        family: ShellFamily,
        dir: Option<&str>,
        change: impl FnOnce(&mut serde_json::Value),
    ) -> (AppState, SessionInfo) {
        let program = work.join("my-codex-540.exe");
        std::fs::write(&program, "").unwrap();
        let mut own = serde_json::json!({
            "id": "my-codex", "name": "My Codex", "cli": "My Codex", "mark": "generic",
            "commands": [program.to_string_lossy()], "prompt": {"style": "none"}, "continue": ["resume", "--last"],
            "modes": {"manual": []},
        });
        change(&mut own);
        std::fs::write(
            home.join("agents.json"),
            serde_json::json!({"version": 1, "agents": [own]}).to_string(),
        )
        .unwrap();
        let mode = marshell_protocol::api::SessionMode::Manual;
        let st = agent_tab(home, "my-codex", &work.to_string_lossy(), family, false, mode);
        st.0.settings.lock().unwrap().allow_input = Some(true);
        st.registry().set_state("t1", SessionState::Running);
        let report = crate::registry::HarnessReport::Running {
            agent: "my-codex",
            session_id: None,
            dir,
        };
        st.registry().report_harness("t1", report);
        let info = live(&st);
        (st, info)
    }

    /// The bar's plan of `info` with Input on is the Restart it shows with Input off, but for its note: `why`, and that
    /// Resume restarts the tab. So the switch never makes Resume worse (#540).
    async fn assert_restarts(st: &AppState, info: &SessionInfo, why: &str) {
        let on = typed_plan(st, info).await;
        st.0.settings.lock().unwrap().allow_input = None;
        let off = typed_plan(st, info).await.expect("the Restart with Input off");
        st.0.settings.lock().unwrap().allow_input = Some(true);
        assert!(matches!(off.start, ResumeStart::Harness { .. }), "{off:?}");
        let want = ResumePlan {
            note: Some(format!("{why}, so Resume restarts the tab with this command.")),
            ..off
        };
        assert_eq!(on, Ok(want));
    }

    /// The control for the tests below: where nothing refuses, the bar still shows the line Marshell types.
    #[tokio::test]
    async fn a_tab_marshell_can_type_into_keeps_its_typed_plan() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let dir = work.path().to_string_lossy().into_owned();
        let (st, info) = own_tab(home.path(), work.path(), ShellFamily::PowerShell, Some(&dir), |_| {});
        let plan = typed_plan(&st, &info).await.unwrap();
        assert!(matches!(plan.start, ResumeStart::Types { .. }), "{plan:?}");
        assert_eq!(plan.note, None);
    }

    /// #540: a shell of the integration's that gives no reason may have started a command as the click asked (its C is
    /// read before the tab's state follows it), so the click keeps nothing and the bar keeps its line. A program Marshell
    /// has no script for, and a reason the shell gave, last.
    #[test]
    fn a_click_keeps_no_refusal_a_command_started_meanwhile_can_cause() {
        let none = Refusal::from_input(InputRefusal::NotOffered(None));
        for program in [Some("pwsh"), Some("bash"), Some(""), None] {
            assert_eq!(kept(&none, || program.map(Into::into)), None, "{program:?}");
        }
        assert_eq!(kept(&none, || Some("pwsh-preview".into())), none.lasts());
        let old = Refusal::from_input(InputRefusal::NotOffered(Some("no-oldbash".into())));
        assert_eq!(kept(&old, || Some("bash".into())), old.lasts());
        assert_eq!(kept(&Refusal::NotAtPrompt, || Some("pwsh-preview".into())), None);
    }

    /// What `check_restart` reads of a shell that attests its marks, and of one that attests none.
    const ATTESTS: bool = true;
    const PLAIN: bool = false;

    /// #540, review round 1: a Restart a lasting refusal offers waits for whatever Marshell can see in front of the
    /// shell. A shell that attests its marks is told by them; Command Prompt, a WSL tab and a shell without Marshell's
    /// script by what the row shows and the process list.
    #[test]
    fn a_restart_waits_for_whatever_runs_in_front_of_the_shell() {
        let of = |root: &str, processes: &[Process]| Tree {
            root_program: root.into(),
            ..shell_of(processes)
        };
        let node = below(20, ROOT, "node");
        for (reading, attests, runs, tree, want) in [
            // At its prompt, or never saying where it is, with nothing running.
            (reading(true), ATTESTS, false, of("pwsh", &[]), Ok(())),
            (reading(false), PLAIN, false, of("cmd", &[]), Ok(())),
            (reading(false), PLAIN, false, of("nu", &[]), Ok(())),
            // Its marks say something runs, with no process to see.
            (
                reading(false),
                ATTESTS,
                false,
                of("pwsh", &[]),
                Err(Refusal::NotAtPrompt),
            ),
            (reading(false), PLAIN, true, of("pwsh", &[]), Err(Refusal::NotAtPrompt)),
            // The process list says it.
            (
                reading(true),
                ATTESTS,
                false,
                of("pwsh", std::slice::from_ref(&node)),
                Err(Refusal::Started),
            ),
            (
                reading(false),
                PLAIN,
                false,
                of("cmd", std::slice::from_ref(&node)),
                Err(Refusal::Started),
            ),
            // A `cmd` typed into Command Prompt is the person's.
            (
                reading(false),
                PLAIN,
                false,
                of("cmd", &[below(20, ROOT, "cmd")]),
                Err(Refusal::Started),
            ),
        ] {
            let case = format!(
                "{} attests {attests} runs {runs} {:?}",
                tree.root_program,
                tree.processes.iter().map(|p| p.program.clone()).collect::<Vec<_>>()
            );
            let marks = marks(reading, attests, runs);
            assert_eq!(check_restart(&marks, Some(&tree), &ASKS_NOTHING), want, "{case}");
        }
        let idle = marks(reading(true), ATTESTS, false);
        assert_eq!(check_restart(&idle, None, &ASKS_NOTHING), Err(Refusal::Unreadable));
        let lost = Tree {
            others_on_console: Some(1),
            ..shell_of(&[])
        };
        assert_eq!(
            check_restart(&idle, Some(&lost), &ASKS_NOTHING),
            Err(Refusal::Unreadable)
        );
        let ssh = Asks {
            interactive_ssh: &|_| Some(true),
            ..ASKS_NOTHING
        };
        let tree = shell_of(&[below(20, ROOT, "ssh")]);
        assert_eq!(check_restart(&idle, Some(&tree), &ssh), Err(Refusal::Ssh));
    }

    fn below(pid: u32, parent: u32, program: &str) -> Process {
        Process {
            pid,
            parent,
            program: program.into(),
            started: Some(SystemTime::UNIX_EPOCH),
        }
    }

    fn marks(reading: PromptReading, attests: bool, runs: bool) -> Marks {
        Marks {
            reading,
            attests,
            runs,
            refused: None,
        }
    }

    /// Nothing can be read of a process but its name, and none is an `ssh`.
    const ASKS_NOTHING: Asks = Asks {
        image: &|_| None,
        argv: &|_| None,
        interactive_ssh: &|_| Some(false),
    };

    /// The words a launched harness's line gives the shell it leaves: without Marshell's script, and with it.
    const LOGIN: &[&str] = &["-l"];
    const SCRIPT: &[&str] = &["--init-file", "C:/Users/x/.marshell/shell/marshell.bash", "-i"];
    /// The words of the shell that runs that line, which goes after the profile's own (`detect::line_argv`).
    const RUNS: &[&str] = &[
        "--noprofile",
        "-l",
        "-c",
        "claude; printf '\\033]633;P;MarshellEnd=0f3a\\007'; exec \"$SHELL\" -l",
    ];

    /// `check_restart` of a tree whose processes, the shell (`ROOT`) first, are each its pid, its parent and its program
    /// file, where the process `line`, and its launcher, run a launched harness's line and every other is a login shell.
    fn restart_of(
        reading: PromptReading,
        attests: bool,
        line: u32,
        others: usize,
        files: &[(u32, u32, &str)],
    ) -> Result<(), Refusal> {
        let runs = |pid: u32| pid == line || files.iter().any(|f| f.0 == line && f.1 == pid);
        let started: Vec<Started> = files
            .iter()
            .map(|(pid, parent, file)| (*pid, *parent, *file, if runs(*pid) { RUNS } else { LOGIN }))
            .collect();
        restart_after(reading, attests, others, &started)
    }

    /// A process of `restart_after`'s: its pid, its parent, its program file and the words it was started with.
    type Started<'a> = (u32, u32, &'a str, &'a [&'a str]);

    /// `restart_of`, with each process's words.
    fn restart_after(reading: PromptReading, attests: bool, others: usize, files: &[Started]) -> Result<(), Refusal> {
        let name = crate::profiles::detect::program_name;
        let tree = Tree {
            root: files[0].0,
            root_program: name(files[0].2),
            processes: files[1..]
                .iter()
                .map(|(pid, parent, file, _)| below(*pid, *parent, &name(file)))
                .collect(),
            others_on_console: Some(others),
        };
        let image = |pid: u32| files.iter().find(|f| f.0 == pid).map(|f| PathBuf::from(f.2));
        let argv = |pid: u32| {
            let (_, _, file, words) = files.iter().find(|f| f.0 == pid)?;
            Some([&[*file], *words].concat().iter().map(|w| w.to_string()).collect())
        };
        let asks = Asks {
            image: &image,
            argv: &argv,
            interactive_ssh: &no_ssh,
        };
        check_restart(&marks(reading, attests, false), Some(&tree), &asks)
    }

    /// #540, review round 2: a prompt that says nothing runs may be wrong, since a shell that marks no command start stays
    /// at it while one runs. So the Restart waits for what the write waits for at the prompt itself: typing since, and a
    /// line of Marshell's own.
    #[test]
    fn a_restart_waits_for_what_the_write_refuses_of_the_prompt_itself() {
        for refusal in [
            InputRefusal::TypedSince,
            InputRefusal::Spent(Spent::Used),
            InputRefusal::Spent(Spent::Unanswered),
            InputRefusal::Spent(Spent::NotRun),
        ] {
            let refusal = Refusal::from_input(refusal);
            assert_eq!(refusal.lasts(), None, "{refusal:?}");
            let marks = Marks {
                refused: Some(refusal.clone()),
                ..marks(reading(true), ATTESTS, false)
            };
            assert_eq!(check_restart(&marks, Some(&shell_of(&[])), &ASKS_NOTHING), Err(refusal));
        }
    }

    /// #540, review round 2: in a WSL tab only WSL's own start is no program of the person's, told by its program files
    /// and places: Windows's `wsl.exe`, the installed one it starts, and that one's `wslhost.exe`, with their console
    /// hosts. The same names elsewhere are the person's, and so is whatever else is on the tab's console.
    #[test]
    fn a_wsl_tabs_restart_waits_for_all_but_wsls_own_start() {
        const WINDOWS: &str = r"C:\Windows\System32\wsl.exe";
        const INSTALLED: &str = r"C:\Program Files\WSL\wsl.exe";
        const HOST: &str = r"C:\Program Files\WSL\wslhost.exe";
        const CONSOLE: &str = r"C:\Windows\System32\conhost.exe";
        let wsl = |at_prompt: bool| PromptReading {
            wsl: true,
            ..reading(at_prompt)
        };
        let idle = [(ROOT, 0, WINDOWS), (20, ROOT, INSTALLED), (21, 20, HOST)];
        let with = |more: &[(u32, u32, &'static str)]| [&idle[..], more].concat();
        for (files, want) in [
            (vec![(ROOT, 0, WINDOWS)], Ok(())),
            (idle.to_vec(), Ok(())),
            (with(&[(22, 21, CONSOLE)]), Ok(())),
            // A profile that names the installed one.
            (vec![(ROOT, 0, INSTALLED), (21, ROOT, HOST)], Ok(())),
            // The WSL that comes with Windows.
            (
                vec![(ROOT, 0, WINDOWS), (21, ROOT, r"C:\Windows\System32\lxss\wslhost.exe")],
                Ok(()),
            ),
            // `wsl.exe --export` left running from the distro's prompt, and the installed one it starts.
            (with(&[(23, 20, WINDOWS), (24, 23, INSTALLED)]), Err(Refusal::Started)),
            (with(&[(23, 21, WINDOWS)]), Err(Refusal::Started)),
            (with(&[(23, 20, INSTALLED)]), Err(Refusal::Started)),
            // Any other program, and one with WSL's own name from elsewhere.
            (
                with(&[(23, 20, r"C:\Windows\System32\notepad.exe")]),
                Err(Refusal::Started),
            ),
            (
                vec![(ROOT, 0, WINDOWS), (20, ROOT, INSTALLED), (21, 20, r"C:\x\wslhost.exe")],
                Err(Refusal::Started),
            ),
        ] {
            assert_eq!(restart_of(wsl(true), ATTESTS, 0, 0, &files), want, "{files:?}");
            // Without Marshell's script nothing marks the session as a WSL one: its program does.
            assert_eq!(restart_of(reading(false), PLAIN, 0, 0, &files), want, "{files:?}");
        }
        // A distro's own launcher shows no program where nothing is below it.
        let launcher = [(ROOT, 0, r"C:\Users\x\AppData\Local\Microsoft\WindowsApps\ubuntu.exe")];
        assert_eq!(restart_of(wsl(true), ATTESTS, 0, 0, &launcher), Ok(()));
        // An interop program whose parent has ended is still on the tab's console.
        assert_eq!(restart_of(wsl(true), ATTESTS, 0, 1, &idle), Err(Refusal::Unreadable));
        assert_eq!(restart_of(wsl(false), ATTESTS, 0, 0, &idle), Err(Refusal::NotAtPrompt));
    }

    /// #540, review round 2: without Marshell's script nothing pins a bash tab's own shells, so their program files and
    /// places tell them: the shell Git Bash's launcher starts, and the one the launched harness's line then `exec`s. The
    /// trees are as read of Git for Windows on Windows 11. A script or a subshell of the person's is one step deeper.
    #[test]
    fn a_bash_tabs_restart_waits_for_all_but_the_shells_its_line_left() {
        const LAUNCHER: &str = r"C:\Program Files\Git\bin\bash.exe";
        const REAL: &str = r"C:\Program Files\Git\usr\bin\bash.exe";
        let launched = PromptReading {
            own_start: Some(OwnStart {
                pid: 20,
                started: SystemTime::UNIX_EPOCH,
                leftover: None,
            }),
            ..reading(false)
        };
        let stock = [
            (ROOT, 0, LAUNCHER),
            (20, ROOT, REAL),
            (21, 20, LAUNCHER),
            (22, 21, REAL),
        ];
        let by_shell_variable = [(ROOT, 0, LAUNCHER), (20, ROOT, REAL), (21, 20, REAL)];
        let own = [(ROOT, 0, REAL), (20, ROOT, REAL)];
        for (reading, line, files) in [
            (launched, 20, &stock[..]),
            (launched, 20, &by_shell_variable[..]),
            (reading(false), ROOT, &own[..]),
        ] {
            assert_eq!(restart_of(reading, PLAIN, line, 0, files), Ok(()), "{files:?}");
            let deepest = files[files.len() - 1].0;
            for program in [REAL, LAUNCHER, r"C:\Windows\System32\PING.EXE"] {
                let busy = [files, &[(30, deepest, program)]].concat();
                assert_eq!(
                    restart_of(reading, PLAIN, line, 0, &busy),
                    Err(Refusal::Started),
                    "{busy:?}"
                );
            }
            // Beside the shell the line left, so neither can be told.
            let beside = [files, &[(30, line, REAL)]].concat();
            assert_eq!(
                restart_of(reading, PLAIN, line, 0, &beside),
                Err(Refusal::Started),
                "{beside:?}"
            );
        }
        // No line of Marshell's: the child is the person's.
        assert_eq!(restart_of(reading(false), PLAIN, 0, 0, &own), Err(Refusal::Started));
    }

    /// #540, review round 3: the line leaves the person's `$SHELL`, whatever it is, in a tab of any POSIX shell of theirs,
    /// and with Marshell's script the shell left attests its prompt. Neither makes an idle tab's own shells a program in
    /// front. The bash and sh trees are as read of Git for Windows on Windows 11; zsh's and fish's are taken to be the
    /// same, unread.
    #[test]
    fn a_posix_tabs_restart_passes_the_shell_its_line_left_by_its_place_and_words() {
        const GIT_SH: &str = r"C:\Program Files\Git\bin\sh.exe";
        const SH: &str = r"C:\Program Files\Git\usr\bin\sh.exe";
        const DASH: &str = r"C:\Program Files\Git\usr\bin\dash.exe";
        const LAUNCHER: &str = r"C:\Program Files\Git\bin\bash.exe";
        const BASH: &str = r"C:\Program Files\Git\usr\bin\bash.exe";
        const ZSH: &str = r"C:\msys64\usr\bin\zsh.exe";
        const FISH: &str = r"C:\msys64\usr\bin\fish.exe";
        const PING: &str = r"C:\Windows\System32\PING.EXE";
        const PINGS: &[&str] = &["-n", "60", "127.0.0.1"];
        let idle: Vec<(bool, Vec<Started>)> = vec![
            (ATTESTS, vec![(ROOT, 0, BASH, RUNS), (20, ROOT, BASH, SCRIPT)]),
            (
                ATTESTS,
                vec![
                    (ROOT, 0, LAUNCHER, RUNS),
                    (20, ROOT, BASH, RUNS),
                    (21, 20, BASH, SCRIPT),
                ],
            ),
            (
                PLAIN,
                vec![(ROOT, 0, GIT_SH, RUNS), (20, ROOT, BASH, RUNS), (21, 20, BASH, LOGIN)],
            ),
            (PLAIN, vec![(ROOT, 0, SH, RUNS), (20, ROOT, BASH, LOGIN)]),
            (PLAIN, vec![(ROOT, 0, DASH, RUNS), (20, ROOT, BASH, LOGIN)]),
            (PLAIN, vec![(ROOT, 0, BASH, RUNS), (20, ROOT, ZSH, LOGIN)]),
            (PLAIN, vec![(ROOT, 0, ZSH, RUNS), (20, ROOT, ZSH, LOGIN)]),
            (PLAIN, vec![(ROOT, 0, FISH, RUNS), (20, ROOT, FISH, LOGIN)]),
            // `$SHELL` is Git Bash's launcher.
            (
                PLAIN,
                vec![(ROOT, 0, ZSH, RUNS), (20, ROOT, LAUNCHER, LOGIN), (21, 20, BASH, LOGIN)],
            ),
        ];
        for (attests, files) in &idle {
            let of = |files: &[Started]| restart_after(reading(*attests), *attests, 0, files);
            assert_eq!(of(files), Ok(()), "{files:?}");
            let (left, _, file, words) = files[files.len() - 1];
            for (program, started) in [
                (PING, PINGS),
                // A subshell of the person's: a Cygwin fork has its parent's program and words.
                (file, words),
                (LAUNCHER, LOGIN),
            ] {
                let busy = [&files[..], &[(30, left, program, started)]].concat();
                assert_eq!(of(&busy), Err(Refusal::Started), "{busy:?}");
            }
            // Beside the shell left, as a program the login profile leaves running is.
            let line = files[files.iter().rposition(|f| f.3 == RUNS).unwrap()].0;
            let beside = [&files[..], &[(30, line, PING, PINGS)]].concat();
            assert_eq!(of(&beside), Err(Refusal::Started), "{beside:?}");
        }
        let plain = |files: &[Started]| restart_after(reading(false), PLAIN, 0, files);
        for (why, files) in [
            // Before the line's `exec`: a program its login profile runs.
            (
                "other words",
                vec![(ROOT, 0, BASH, RUNS), (20, ROOT, BASH, &["-c", "sleep 60"][..])],
            ),
            ("no words", vec![(ROOT, 0, BASH, RUNS), (20, ROOT, BASH, &[][..])]),
            (
                "another script",
                vec![
                    (ROOT, 0, BASH, RUNS),
                    (20, ROOT, BASH, &["--init-file", "C:/x/my.bash", "-i"][..]),
                ],
            ),
            // Not Marshell's own line.
            (
                "a line of the person's",
                vec![
                    (ROOT, 0, BASH, &["-c", "claude; exec bash -l"][..]),
                    (20, ROOT, BASH, LOGIN),
                ],
            ),
            // Command Prompt's line is many words, the harness's `-c` among them, and it stays: the bash is the person's.
            (
                "Command Prompt",
                vec![
                    (
                        ROOT,
                        0,
                        r"C:\Windows\System32\cmd.exe",
                        &[
                            "/k",
                            "claude",
                            "-c",
                            "&",
                            "cmd",
                            "/k",
                            "prompt",
                            "$E]633;P;MarshellEnd=0f3a$E\\",
                        ][..],
                    ),
                    (20, ROOT, BASH, LOGIN),
                ],
            ),
            // Only a launcher's own child is the shell it starts.
            (
                "another install",
                vec![
                    (ROOT, 0, ZSH, RUNS),
                    (20, ROOT, LAUNCHER, LOGIN),
                    (21, 20, r"C:\msys64\usr\bin\bash.exe", LOGIN),
                ],
            ),
        ] {
            assert_eq!(plain(&files), Err(Refusal::Started), "{why}: {files:?}");
        }
        // Where the program or the words can't be read, nothing tells the shell left from a program.
        let tree = Tree {
            root_program: "bash".into(),
            ..shell_of(&[below(20, ROOT, "bash")])
        };
        let words = |pid: u32| {
            let words = if pid == ROOT { RUNS } else { LOGIN };
            Some([&["bash"], words].concat().iter().map(|w| w.to_string()).collect())
        };
        let idle = marks(reading(false), PLAIN, false);
        let file = |_: u32| Some(PathBuf::from(BASH));
        for (image, argv, want) in [
            (&file as &dyn Fn(u32) -> _, &words as &dyn Fn(u32) -> _, Ok(())),
            (&|_| None, &words, Err(Refusal::Started)),
            (&file, &|pid| words(pid).filter(|_| pid == ROOT), Err(Refusal::Started)),
            (&file, &|pid| words(pid).filter(|_| pid != ROOT), Err(Refusal::Started)),
        ] {
            let asks = Asks {
                image,
                argv,
                interactive_ssh: &no_ssh,
            };
            assert_eq!(check_restart(&idle, Some(&tree), &asks), want);
        }
    }

    /// #540, review round 1: `no-readline` is bash's word for line editing turned off and PowerShell's for a line editor
    /// something replaced, so each says its own.
    #[test]
    fn a_shell_without_a_line_editor_says_what_its_own_reason_means() {
        let said = |program: &str| meant_by(program, Refusal::NoInput(Some("no-readline".into())));
        assert_eq!(said("bash").text(), "Line editing is off in this bash.");
        assert_eq!(
            said("bash").lasts().as_deref(),
            Some("Line editing is off in this bash")
        );
        assert_eq!(said("pwsh").text(), "Something replaced the shell's line editor.");
        assert_eq!(meant_by("bash", Refusal::Typed), Refusal::Typed);
    }

    /// #540, review round 1: a Restart whose harness isn't installed is refused by every click, so a lasting refusal
    /// offers none: the bar says the click's own refusal. With the switch off the bar is as it was: only Command Prompt,
    /// whose line names the harness's file (#543), refuses there too.
    #[tokio::test]
    async fn a_harness_that_isnt_installed_is_the_bars_refusal_and_no_restart() {
        for family in [ShellFamily::Cmd, ShellFamily::Posix] {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let dir = work.path().to_string_lossy().into_owned();
            let mode = marshell_protocol::api::SessionMode::Manual;
            let st = codex_tab(home.path(), &dir, family, false, mode)
                .with_agent_check(|_| false)
                .with_agent_path(|_| None);
            st.0.settings.lock().unwrap().allow_input = Some(true);
            st.registry().set_state("t1", SessionState::Running);
            let report = crate::registry::HarnessReport::Running {
                agent: "codex",
                session_id: None,
                dir: Some(&dir),
            };
            st.registry().report_harness("t1", report);
            let info = live(&st);
            let missing = Err("Codex isn't installed or isn't on PATH.".to_string());
            assert_eq!(typed_plan(&st, &info).await, missing, "{family:?}");
            st.0.settings.lock().unwrap().allow_input = None;
            let off = typed_plan(&st, &info).await;
            if family == ShellFamily::Cmd {
                assert_eq!(off, missing);
            } else {
                assert!(off.is_ok(), "{off:?}");
            }
        }
    }

    /// #540: a tab whose process was handed no file to type from offers the Restart from its first bar. What the shell
    /// says itself needs a real one (`tests/launched_harness.rs`).
    #[tokio::test]
    async fn a_tab_handed_no_file_offers_a_restart_that_says_so() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let dir = work.path().to_string_lossy().into_owned();
        let (st, info) = own_tab(home.path(), work.path(), ShellFamily::PowerShell, Some(&dir), |_| {});
        let generation = st.registry().generation("t1").unwrap();
        use crate::registry::LineFile;
        for (file, why) in [
            (
                LineFile::SwitchOff,
                "This tab started before Allow Marshell to Input was on",
            ),
            (
                LineFile::NoScript,
                "This shell doesn't offer Marshell a way to type its line",
            ),
        ] {
            st.registry().set_line_file("t1", generation, file);
            assert_restarts(&st, &info, why).await;
        }
        st.registry().set_line_file("t1", generation, LineFile::Handed);
        let plan = typed_plan(&st, &info).await.unwrap();
        assert!(matches!(plan.start, ResumeStart::Types { .. }), "{plan:?}");
    }

    /// #540: a shell Marshell can't type into never becomes one, so Resume restarts the tab, whatever its folder.
    #[tokio::test]
    async fn a_tab_whose_shell_takes_no_line_offers_a_restart_that_says_so() {
        for (family, why) in [
            (
                ShellFamily::Cmd,
                "Command Prompt has no safe way to take Marshell's line",
            ),
            (ShellFamily::Wsl, "Marshell can't type into zsh, fish or a WSL tab yet"),
            // The fixture's shell isn't bash, as zsh and fish aren't.
            (
                ShellFamily::Posix,
                "Marshell can't type into zsh, fish or a WSL tab yet",
            ),
        ] {
            for reported in [true, false] {
                let home = tempfile::tempdir().unwrap();
                let work = tempfile::tempdir().unwrap();
                let dir = work.path().to_string_lossy().into_owned();
                let mode = marshell_protocol::api::SessionMode::Manual;
                // Command Prompt's Restart names Codex's file, so one is found whatever this PC has on its PATH.
                let st = codex_tab(home.path(), &dir, family, false, mode)
                    .with_agent_path(|command| Some(PathBuf::from(format!(r"C:\tools\{command}.exe"))));
                st.0.settings.lock().unwrap().allow_input = Some(true);
                st.registry().set_state("t1", SessionState::Running);
                let report = crate::registry::HarnessReport::Running {
                    agent: "codex",
                    session_id: None,
                    dir: reported.then_some(dir.as_str()),
                };
                st.registry().report_harness("t1", report);
                let info = live(&st);
                assert_restarts(&st, &info, why).await;
            }
        }
    }

    /// #540: a tab whose line has no folder to go to: none was reported, or the one that was is gone, a network
    /// location or a path this PC can't open.
    #[tokio::test]
    async fn a_tab_with_no_folder_to_type_its_line_for_offers_a_restart_that_says_so() {
        let share = r"\\server.invalid\share\work";
        for dir in [None, Some("gone"), Some(share), Some("/usr/bin")] {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let dir = dir.map(|dir| match dir {
                "gone" => work.path().join("gone").to_string_lossy().into_owned(),
                other => other.to_string(),
            });
            let why = match dir.as_deref() {
                None => "Its harness never said which folder it worked in".to_string(),
                Some(dir) if dir == share => format!("{dir} is a network location, which Marshell won't open"),
                Some("/usr/bin") => "Marshell can't tell where /usr/bin is on this PC".to_string(),
                Some(dir) => format!("Its folder {dir} no longer exists"),
            };
            let (st, info) = own_tab(
                home.path(),
                work.path(),
                ShellFamily::PowerShell,
                dir.as_deref(),
                |_| {},
            );
            assert_restarts(&st, &info, &why).await;
        }
    }

    /// #540, with the owner's ruling 44 on #410: a folder on a mapped network drive is a network location by its drive
    /// alone, so the tab restarts. The temp folder's drive stands for the mapped one.
    #[tokio::test]
    async fn a_tab_whose_folder_is_on_a_mapped_network_drive_offers_a_restart_that_says_so() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let dir = work.path().to_string_lossy().into_owned();
        let (st, info) = own_tab(home.path(), work.path(), ShellFamily::PowerShell, Some(&dir), |_| {});
        let st = st.with_drive_is_remote(temp_drive_is_remote);
        assert_restarts(
            &st,
            &info,
            &format!("{dir} is a network location, which Marshell won't open"),
        )
        .await;
    }

    /// #540: a folder on a distro's share, which only a click or "Check again" checks. A distro WSL doesn't list is a
    /// refusal that lasts, so the bar offers the Restart, then and at its next look, which reads nothing. WSL that
    /// didn't answer may answer the next time, so the bar keeps the refusal and "Check again".
    #[test]
    fn a_folder_in_a_distro_wsl_doesnt_list_restarts_and_a_silent_wsl_keeps_check_again() {
        const DIR: &str = r"\\wsl.localhost\marshell-no-distro-540\home\me";
        let run = |fetch: super::super::files::fake_wsl::Fetch, check: fn(&AppState, &SessionInfo)| {
            super::super::files::fake_wsl::with(fetch, || {
                let home = tempfile::tempdir().unwrap();
                let work = tempfile::tempdir().unwrap();
                let (st, info) = own_tab(home.path(), work.path(), ShellFamily::PowerShell, Some(DIR), |_| {});
                check(&st, &info)
            })
        };
        fn block<T>(answer: impl Future<Output = T>) -> T {
            tokio::runtime::Runtime::new().unwrap().block_on(answer)
        }
        run(
            |_| Some(vec!["Another".into()]),
            |st, info| {
                let checked = block(typed_plan_as(st, info, Ask::Distro)).unwrap();
                let why = format!("{DIR} is in a WSL distro that isn't installed");
                assert_eq!(checked.note, Some(restarts_since(&why)));
                block(assert_restarts(st, info, &why));
            },
        );
        run(
            |_| None,
            |st, info| {
                let refusal = Err(format!("WSL didn't answer, so Resume can't read {DIR}."));
                assert_eq!(block(typed_plan_as(st, info, Ask::Distro)), refusal, "the check");
                assert_eq!(block(typed_plan(st, info)), refusal, "the bar after it");
            },
        );
    }

    /// #540: a tab with no command Marshell can type: its harness needs Marshell to start it, has no resume command, or
    /// isn't on the PATH a tab's program is looked up on; or the line is longer than Marshell types.
    #[tokio::test]
    async fn a_tab_with_no_command_to_type_offers_a_restart_that_says_so() {
        type Change = fn(&mut serde_json::Value);
        let cases: [(&str, Change, &str); 3] = [
            (
                "no resume command",
                |own| own["continue"] = serde_json::Value::Null,
                "My Codex has no resume command",
            ),
            (
                "not on PATH",
                |own| own["commands"] = serde_json::json!(["marshell-no-such-harness-540"]),
                "marshell-no-such-harness-540 isn't on PATH",
            ),
            (
                "too long",
                |own| own["continue"] = serde_json::json!(["x".repeat(MAX_CHARS + 1)]),
                "The line is too long for Marshell to type, or holds a control character",
            ),
        ];
        for (case, change, why) in cases {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let dir = work.path().to_string_lossy().into_owned();
            let (st, info) = own_tab(home.path(), work.path(), ShellFamily::PowerShell, Some(&dir), change);
            // The Restart finds its own program: only the typed line's lookup fails.
            let st = st.with_agent_path(|command| Some(PathBuf::from(command)));
            println!("{case}");
            assert_restarts(&st, &info, why).await;
        }
    }

    /// #540: a DeepSeek terminal's environment never leaves Marshell, so nothing is typed for it, and Resume restarts it.
    #[tokio::test]
    async fn a_deepseek_tab_offers_a_restart_that_says_so() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let dir = work.path().to_string_lossy().into_owned();
        let mode = marshell_protocol::api::SessionMode::Manual;
        let st = agent_tab(home.path(), "claude", &dir, ShellFamily::PowerShell, false, mode)
            .with_deepseek_key(|| Some("not-a-key".into()));
        st.0.settings.lock().unwrap().allow_input = Some(true);
        st.registry().set_state("t1", SessionState::Running);
        let report = crate::registry::HarnessReport::Running {
            agent: "claude",
            session_id: None,
            dir: Some(&dir),
        };
        st.registry().report_harness("t1", report);
        let mut info = live(&st);
        info.preset = Some("deepseek".into());
        assert_restarts(&st, &info, "A DeepSeek terminal needs Marshell to start it").await;
    }

    /// #443 (review of `9bbfc012`, and review round 2): a typing thread that ended without an answer panicked after
    /// `type_line` had answered and noticed a line that may have run (its checks' and its write's panics it answers
    /// itself), so the window gets that refusal and its sentence, never the panic's text.
    #[tokio::test]
    async fn a_typing_thread_that_panicked_may_have_run_the_line() {
        let ended = tokio::task::spawn_blocking(|| -> Result<(), Refusal> { panic!("boom in type_line") }).await;
        let answer = joined(ended);
        assert_eq!(answer, Err(Refusal::MayHaveRun));
        assert_eq!(
            answer.unwrap_err().typed().message,
            "The shell didn't answer; the line may have run."
        );
        let said = joined(Ok(Err(Refusal::Typed)));
        assert_eq!(said, Err(Refusal::Typed), "an answer goes through as it is");
        assert_eq!(joined(Ok(Ok(()))), Ok(()));
    }

    /// #443: the window's "Check again" on an administrator tab (`Trusted::recheck`), which the token's route refuses
    /// above. It refuses nothing the plan itself doesn't: here the launch directory is gone, and the answer is the
    /// plan's own sentence, not the token door's.
    #[tokio::test]
    async fn the_windows_recheck_of_an_administrator_tab_answers_the_plans_own_refusal() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().join("launch");
        std::fs::create_dir(&launch).unwrap();
        let cwd = launch.to_string_lossy().into_owned();
        let st = codex_tab(home.path(), &cwd, ShellFamily::PowerShell, true, SessionMode::Manual);
        std::fs::remove_dir(&launch).unwrap();
        live(&st);
        let answer = st.trusted_for_tests().recheck("t1").await;
        assert_eq!(answer, Err(format!("Its folder no longer exists: {cwd}")));
    }

    /// #443: with its launch directory there, an administrator tab's recheck answers the plan the bar shows: its
    /// Restart, in Manual (PLAN 6j2 decision 10).
    #[tokio::test]
    async fn the_windows_recheck_of_an_administrator_tab_answers_the_bars_plan() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let st = codex_tab(home.path(), &cwd, ShellFamily::PowerShell, true, SessionMode::Bypass);
        let info = live(&st);
        let bar = typed_plan(&st, &info).await.unwrap();
        let answer = st.trusted_for_tests().recheck("t1").await.unwrap();
        assert_eq!(answer, bar);
        assert_eq!(mode_in(&answer), Some(SessionMode::Manual), "{answer:?}");
    }

    /// #443: the window's door starts and rechecks administrator tabs alone, as `Trusted`'s other calls do: an ordinary
    /// tab keeps its one path, the token's route, and a tab that isn't there is the route's "No such terminal."
    #[tokio::test]
    async fn the_windows_recheck_leaves_an_ordinary_tab_and_a_missing_one_to_the_routes_answers() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let st = codex_tab(home.path(), &cwd, ShellFamily::PowerShell, false, SessionMode::Manual);
        live(&st);
        let trusted = st.trusted_for_tests();
        assert_eq!(
            trusted.recheck("t1").await,
            Err(crate::pty::elevated::NOT_ELEVATED_COPY.to_string())
        );
        assert_eq!(trusted.recheck("nope").await, Err("No such terminal.".to_string()));
    }

    /// #443: like the token's recheck, the window's drops every finding the tab's clicks kept (ruling 46), not only the
    /// ones its own check reads again: here a finding about a conversation file, which an administrator tab's Restart
    /// check never reads, and one about its launch directory, which it reads again and finds there.
    #[tokio::test]
    async fn the_windows_recheck_drops_every_finding_of_an_administrator_tab() {
        use crate::registry::ClickFound;
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let st = codex_tab(home.path(), &cwd, ShellFamily::Wsl, true, SessionMode::Manual);
        let info = live(&st);
        let before = typed_plan(&st, &info).await;
        assert!(before.is_ok(), "{before:?}");
        let file = "/mnt/c/work/rollout-410.jsonl";
        st.registry().keep_click_found("t1", file, Some(ClickFound::Missing));
        st.registry().keep_click_found("t1", &cwd, Some(ClickFound::Gone));
        assert_eq!(
            typed_plan(&st, &info).await,
            Err(format!("Its folder no longer exists: {cwd}")),
            "the click's finding shows on the bar"
        );
        let answer = st.trusted_for_tests().recheck("t1").await;
        assert_eq!(answer, before);
        assert_eq!(
            st.registry().click_found("t1", file),
            None,
            "the file's finding is dropped"
        );
        assert_eq!(
            st.registry().click_found("t1", &cwd),
            None,
            "the directory's finding is dropped"
        );
    }

    /// marshell-reviewer's Important 2 on `b97c8398` (#410, the owner's ruling 46): the recheck drops every finding the
    /// tab's clicks kept, not only the ones its own check reads again. A live WSL tab's typed line: a click finds its
    /// folder gone, and the folder is made again. With Input off the recheck checks the Restart, which reads only the
    /// launch directory, and drops the old "gone" all the same. The bar of a WSL tab shows its Restart throughout (#540),
    /// so the finding is read where it is kept.
    #[tokio::test]
    async fn a_recheck_drops_a_finding_its_own_check_does_not_read_again() {
        const ID: &str = "019b0000-0000-7000-8000-000000000446";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let project = work.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let text = project.to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(":/").unwrap();
        let linux = format!("/mnt/{}/{rest}", drive.to_ascii_lowercase());
        let st = wsl_tab(home.path(), &work.path().to_string_lossy());
        let rollout = work.path().join(format!("rollout-2026-12-12T10-00-00-{ID}.jsonl"));
        std::fs::write(&rollout, "{}\n").unwrap();
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": ID,
            "transcript_path": rollout.to_string_lossy(),
            "cwd": linux,
        });
        st.history().note_event("codex", "t1", None, &body, 1, None);
        let info = live(&st);
        let input = |on: bool| st.0.settings.lock().unwrap().allow_input = Some(on);
        input(true);
        let before = typed_plan(&st, &info).await;
        std::fs::remove_dir(&project).unwrap();
        let click = resume_line(&st, &info, Ask::Distro).await;
        std::fs::create_dir(&project).unwrap();
        let found = st.registry().click_found("t1", &linux);
        input(false);
        let (status, rechecked) = recheck_of(&st).await;
        input(true);
        let after = typed_plan(&st, &info).await;
        let gone = format!("Its folder no longer exists: {linux}");
        assert_eq!(click, Err(Refusal::Folder(gone)));
        assert_eq!(found, Some(crate::registry::ClickFound::Gone), "the click's finding");
        assert_eq!(status, axum::http::StatusCode::OK, "{rechecked}");
        assert_eq!(
            st.registry().click_found("t1", &linux),
            None,
            "dropped, though not read"
        );
        assert!(before.is_ok(), "{before:?}");
        assert_eq!(after, before);
    }

    /// The Restart plan of a live Codex tab launched in `cwd`, whose harness returned to its shell, Input off.
    async fn restart_plan_launched_in(cwd: &str) -> Result<ResumePlan, String> {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let st = codex_tab(home.path(), cwd, ShellFamily::PowerShell, false, SessionMode::Manual);
        let info = live(&st);
        typed_plan(&st, &info).await
    }

    /// marshell-reviewer's Important 1 on `10f87257` (#410, the owner's ruling 43, ADR 0008): the bar never reads a
    /// launch directory on a network share. A live tab launched in one shows its Restart there, never "no longer
    /// exists" from a read of the share (`server.invalid` names no machine, so a read would find nothing).
    #[tokio::test]
    async fn a_restart_plan_never_reads_a_launch_directory_on_a_share() {
        let cwd = r"\\server.invalid\share\work";
        let plan = restart_plan_launched_in(cwd).await.unwrap();
        assert!(matches!(plan.start, ResumeStart::Harness { .. }), "{plan:?}");
        assert_eq!(plan.directory.as_deref(), Some(cwd), "{plan:?}");
    }

    /// Important 1's other spellings: a share written with mixed separators is a share too (`files::refused`).
    #[tokio::test]
    async fn a_restart_plan_never_reads_a_share_spelled_with_mixed_separators() {
        let cwd = r"\/server.invalid/share/work";
        let plan = restart_plan_launched_in(cwd).await.unwrap();
        assert_eq!(plan.directory.as_deref(), Some(cwd), "{plan:?}");
    }

    use marshell_protocol::api::ResumeStart;

    /// The tab `t1` of `st` as a live one whose launched harness returned to its shell: Running, its harness exited.
    fn live(st: &AppState) -> SessionInfo {
        st.registry().set_state("t1", SessionState::Running);
        let generation = st.registry().generation("t1").unwrap();
        st.registry().set_harness_exited("t1", generation);
        st.registry().row("t1").unwrap()
    }

    /// The mode a plan's harness start carries.
    fn mode_in(plan: &ResumePlan) -> Option<marshell_protocol::api::SessionMode> {
        match &plan.start {
            marshell_protocol::api::ResumeStart::Harness { mode, .. } => *mode,
            _ => None,
        }
    }

    /// PLAN 6j2 decision 10 (marshell-reviewer's Important 1 on `9bc7a698`, #410): Resume always starts an administrator
    /// agent in Manual. Its Restart of a live tab (ruling 36) does too, never in the tab's own mode, Bypass included:
    /// the plan carries Manual, and a click sent with it, or with any other mode, starts Manual, never refused as
    /// changed. The administrator helper here starts nothing, so the click ends in its error.
    #[tokio::test]
    async fn an_administrator_tabs_restart_plan_and_click_start_in_manual() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let st = codex_tab(home.path(), &cwd, ShellFamily::PowerShell, true, SessionMode::Bypass);
        let info = live(&st);
        let plan = typed_plan(&st, &info).await.unwrap();
        let req = marshell_protocol::api::RestartRequest {
            mode: Some(SessionMode::Bypass),
            cols: 80,
            rows: 24,
            shown: Some(plan.clone()),
            terminal_background: None,
        };
        let click = super::super::sessions::restart_as(&st, "t1".into(), req, true)
            .await
            .map(|_| ())
            .map_err(super::super::sessions::Refusal::into_text);
        assert_eq!(mode_in(&plan), Some(SessionMode::Manual), "{plan:?}");
        let ResumeStart::Harness { command, .. } = &plan.start else {
            panic!("{plan:?}");
        };
        assert!(!command.contains("dangerously"), "{command}");
        assert_ne!(click, Err(super::super::sessions::PLAN_CHANGED.to_string()));
        assert!(click.is_err(), "the helper starts nothing");
    }

    /// #533, the owner's rulings 37 and 45 on #410: at the window's door, a Restart with neither a plan nor a mode can
    /// only be Resume's (the mode bar always names a mode), so it is refused before anything starts and the row stays as
    /// it was. Resume's, sent with its bar's plan, starts in Manual, and the mode bar's, with a mode and no plan, starts
    /// in the mode it asks for. The administrator helper counts its starts and starts nothing.
    #[tokio::test]
    async fn the_windows_restart_needs_the_plan_the_bar_showed_unless_the_mode_bar_asks() {
        use marshell_protocol::api::{RestartRequest, SessionMode, ShellFamily};
        use std::sync::atomic::{AtomicUsize, Ordering};
        for (from, mode, with_plan) in [
            ("Resume without its plan", None, false),
            ("Resume", Some(SessionMode::Manual), true),
            ("Resume, its mode left out", None, true),
            ("the mode bar", Some(SessionMode::Bypass), false),
        ] {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let cwd = work.path().to_string_lossy().into_owned();
            let starts = std::sync::Arc::new(AtomicUsize::new(0));
            let counted = starts.clone();
            let st = codex_tab(home.path(), &cwd, ShellFamily::PowerShell, true, SessionMode::Plan)
                .with_elevated_spawner(std::sync::Arc::new(move |_, _| {
                    counted.fetch_add(1, Ordering::SeqCst);
                    Err(anyhow::anyhow!("this test starts no process"))
                }));
            let info = live(&st);
            let plan = typed_plan(&st, &info).await.unwrap();
            let req = RestartRequest {
                mode,
                cols: 80,
                rows: 24,
                shown: with_plan.then_some(plan),
                terminal_background: None,
            };
            let answer = st.trusted_for_tests().restart("t1", req).await.map(|_| ());
            let row = st.registry().row("t1").unwrap();
            let started = starts.load(Ordering::SeqCst);
            if mode.is_none() && !with_plan {
                assert_eq!(
                    answer,
                    Err(super::super::sessions::NO_PLAN.to_string()),
                    "{from}: {started} started"
                );
                assert_eq!(started, 0, "{from}");
                assert_eq!((row.state, row.mode), (info.state, info.mode), "{from}");
                continue;
            }
            let expected = if with_plan {
                SessionMode::Manual
            } else {
                SessionMode::Bypass
            };
            assert!(answer.is_err(), "{from}: the helper starts nothing");
            assert_eq!(started, 1, "{from}: {answer:?}");
            assert_eq!(row.mode, Some(expected), "{from}");
        }
    }

    /// The owner's ruling 42 on #410: Marshell never types into an administrator tab, so with Allow Marshell to Input
    /// on, an administrator tab's plan is a Restart in Manual, as with it off, never a typed line every click refuses.
    #[tokio::test]
    async fn an_administrator_tabs_plan_with_input_on_is_a_restart_in_manual() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let cwd = work.path().to_string_lossy().into_owned();
        let st = codex_tab(home.path(), &cwd, ShellFamily::PowerShell, true, SessionMode::Manual);
        st.0.settings.lock().unwrap().allow_input = Some(true);
        let info = live(&st);
        let plan = typed_plan(&st, &info).await;
        let typed = st.typist_for_tests().resume_live("t1", plan.clone().ok()).await;
        let plan = plan.unwrap();
        assert!(matches!(plan.start, ResumeStart::Harness { .. }), "{plan:?}");
        assert_eq!(mode_in(&plan), Some(SessionMode::Manual), "{plan:?}");
        assert_eq!(
            plan.note.as_deref(),
            Some("Marshell never types into an administrator tab, so Resume restarts it with this command.")
        );
        assert_eq!(typed, Err(Refusal::Elevated));
    }

    /// The owner's ruling 43 on #410: the bar never reads a launch directory that is a network location, a mapped
    /// network drive's included (ADR 0008): it takes it as there. The Restart click reads it, finds it gone and
    /// refuses, and the next bar shows that refusal, still unread. The temp folder's drive stands for the mapped one.
    #[tokio::test]
    async fn a_launch_directory_on_a_mapped_network_drive_is_never_read_by_the_bar() {
        use marshell_protocol::api::{SessionMode, ShellFamily};
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().join("launch");
        std::fs::create_dir(&launch).unwrap();
        let cwd = launch.to_string_lossy().into_owned();
        let cwd = cwd.as_str();
        let st = codex_tab(home.path(), cwd, ShellFamily::PowerShell, false, SessionMode::Manual)
            .with_drive_is_remote(temp_drive_is_remote);
        std::fs::remove_dir(&launch).unwrap();
        let info = live(&st);
        let before = typed_plan(&st, &info).await;
        let req = marshell_protocol::api::RestartRequest {
            mode: Some(SessionMode::Manual),
            cols: 80,
            rows: 24,
            shown: before.clone().ok(),
            terminal_background: None,
        };
        let click = super::super::sessions::restart_as(&st, "t1".into(), req, false)
            .await
            .map(|_| ())
            .map_err(super::super::sessions::Refusal::into_text);
        let after = typed_plan(&st, &info).await;
        let gone = format!("Its folder no longer exists: {cwd}");
        assert!(before.is_ok(), "the bar read the network drive: {before:?}");
        assert_eq!(click, Err(gone.clone()));
        assert_eq!(after, Err(gone));
    }

    /// #410, the owner's ruling 33 for Resume's Restart (ruling 36): the bar never reads a WSL tab's launch directory,
    /// so it shows the Restart; the click reads it, finds it gone and refuses, and the tab's next bar shows that refusal,
    /// still unread, never a Restart every click refuses.
    #[tokio::test]
    async fn a_launch_directory_a_restart_click_found_gone_is_the_next_bars_refusal() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let launch = work.path().join("launch");
        std::fs::create_dir(&launch).unwrap();
        let launch_text = launch.to_string_lossy().into_owned();
        let st = wsl_tab(home.path(), &launch_text);
        std::fs::remove_dir(&launch).unwrap();
        let info = st.registry().row("t1").unwrap();
        let note = super::super::resume_plan::RESTARTS;
        let before = restart_plan(&st, &info, Ask::IfRunning, note.into(), Program::AtTheClick).await;
        let req = marshell_protocol::api::RestartRequest {
            mode: Some(marshell_protocol::api::SessionMode::Manual),
            cols: 80,
            rows: 24,
            shown: None,
            terminal_background: None,
        };
        let click = super::super::sessions::restart_as(&st, "t1".into(), req, false)
            .await
            .map(|_| ())
            .map_err(super::super::sessions::Refusal::into_text);
        let after = restart_plan(&st, &info, Ask::IfRunning, note.into(), Program::AtTheClick).await;
        let gone = format!("Its folder no longer exists: {launch_text}");
        assert!(before.is_ok(), "the bar reads no WSL tab's directory: {before:?}");
        assert_eq!(click, Err(gone.clone()));
        assert_eq!(after, Err(gone));
    }

    /// #410, the owner's rulings 33 and 38 on the typed line: the bar's line never reads a folder of a WSL tab (nor one
    /// on a distro's share), so it doesn't know the conversation's folder is gone; the click reads it, finds it gone and
    /// refuses, and the core remembers that for the tab, so the next bar's line is that refusal, still unread. The
    /// folder is a Windows drive's, as `/mnt/<drive>/...` names it, which needs no distro to read.
    #[tokio::test]
    async fn a_typed_lines_folder_a_click_found_gone_is_the_next_bars_refusal() {
        const ID: &str = "019b0000-0000-7000-8000-000000000412";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let project = work.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let text = project.to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(":/").unwrap();
        let linux = format!("/mnt/{}/{rest}", drive.to_ascii_lowercase());
        let st = wsl_tab(home.path(), &work.path().to_string_lossy());
        let rollout = work.path().join(format!("rollout-2026-12-12T10-00-00-{ID}.jsonl"));
        std::fs::write(&rollout, "{}\n").unwrap();
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": ID,
            "transcript_path": rollout.to_string_lossy(),
            "cwd": linux,
        });
        st.history().note_event("codex", "t1", None, &body, 1, None);
        let info = st.registry().row("t1").unwrap();
        let recorded = super::super::resume_plan::conversation_folder(&st, &info, "codex");
        std::fs::remove_dir(&project).unwrap();
        let before = resume_line(&st, &info, Ask::IfRunning).await;
        let click = resume_line(&st, &info, Ask::Distro).await;
        let after = resume_line(&st, &info, Ask::IfRunning).await;
        let gone = || Refusal::Folder(format!("Its folder no longer exists: {linux}"));
        assert_eq!(recorded.as_deref(), Some(linux.as_str()));
        assert_eq!(before, Err(Refusal::NotYet), "the bar reads no WSL tab's folder");
        assert_eq!(click, Err(gone()));
        assert_eq!(after, Err(gone()));
    }

    /// #410, marshell-reviewer's Minor on `9bc7a698`, on a live tab with no new process: a click finds the WSL tab's
    /// folder D gone; D is made again, the harness runs in it (its hook reports D) and returns to its shell. The bar
    /// shows what it showed before the click, never "gone" from the old finding.
    #[tokio::test]
    async fn a_folder_found_gone_that_the_harness_then_works_in_is_not_gone() {
        use crate::registry::HarnessReport;
        const ID: &str = "019b0000-0000-7000-8000-000000000413";
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let project = work.path().join("project");
        std::fs::create_dir(&project).unwrap();
        let text = project.to_string_lossy().replace('\\', "/");
        let (drive, rest) = text.split_once(":/").unwrap();
        let linux = format!("/mnt/{}/{rest}", drive.to_ascii_lowercase());
        let st = wsl_tab(home.path(), &work.path().to_string_lossy());
        let rollout = work.path().join(format!("rollout-2026-12-12T10-00-00-{ID}.jsonl"));
        std::fs::write(&rollout, "{}\n").unwrap();
        let body = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": ID,
            "transcript_path": rollout.to_string_lossy(),
            "cwd": linux,
        });
        st.history().note_event("codex", "t1", None, &body, 1, None);
        st.registry().set_state("t1", SessionState::Running);
        let info = st.registry().row("t1").unwrap();
        let before = resume_line(&st, &info, Ask::IfRunning).await;
        std::fs::remove_dir(&project).unwrap();
        let click = resume_line(&st, &info, Ask::Distro).await;
        std::fs::create_dir(&project).unwrap();
        let report = HarnessReport::Running {
            agent: "codex",
            session_id: Some(ID),
            dir: Some(&linux),
        };
        st.registry().report_harness("t1", report);
        let worked_in = st.registry().harness_dir("t1", "codex");
        let generation = st.registry().generation("t1").unwrap();
        st.registry().set_harness_exited("t1", generation);
        let info = st.registry().row("t1").unwrap();
        let after = resume_line(&st, &info, Ask::IfRunning).await;
        let gone = Refusal::Folder(format!("Its folder no longer exists: {linux}"));
        assert_eq!(click, Err(gone));
        assert_eq!(
            worked_in.as_deref(),
            Some(linux.as_str()),
            "the harness's report counted"
        );
        assert_eq!(after, before);
    }
}
