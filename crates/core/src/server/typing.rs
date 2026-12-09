//! "Allow Marshell to Input" (ADR 0007, #411): the one path on which Marshell types a line into a tab and presses Enter.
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
//! - the shell is at its own attested prompt (#434's nonce, the owner's ruling of 2026-12-09): the last change of what it
//!   does was an attested A; no process the shell started still runs but its own start (the owner's ruling 16: a lost
//!   C leaves a program run since at the prompt, and one left in the background, an `ssh.exe &` or a
//!   `Start-Process -NoNewWindow` REPL, reads the same console input); no process its tree lost (its parent exited)
//!   shares its console; and its processes can be read (never in a WSL tab);
//! - every line typed into the terminal with Enter has run (an attested C each), and nothing was typed after the last
//!   Enter, Marshell's own line included: it may still be on the line or in the console's input, and the Enter would
//!   run it. Only a reply to a query the shell or ConPTY sent isn't typing; a focus or mouse report is;
//! - the shell is neither PowerShell (pwsh, Windows PowerShell) nor cmd, by the tab's profile and by the shell's own
//!   program file, whatever the mode reading below says: neither reads a bracketed paste, so an `ESC[?2004h` after
//!   their attested A is someone else's (a prompt function or theme, a background job, a program that has since
//!   exited). A tab whose family can't be read (its profile gone, a WSL profile) is refused. The owner withdrew ruling
//!   14 on 2026-12-09: a shell without bracketed paste stays refused until #450;
//! - the shell asked for bracketed paste after its latest attested A, as readline does each time it reads a line. A
//!   shell that didn't is refused, and so is a mode left on from before the prompt (a harness that ended, a printed
//!   `ESC[?2004h`): plain typed keys can still be rewritten or read as commands at its prompt (a profile's
//!   printable-key handler, Vi command mode).
//!
//! The shell's checks and both writes run under one lock (`Session::write_at_prompt`). The text goes as a bracketed
//! paste and Enter as a write of its own. Each write logs a line and pushes `TypedNotice` for the tab's notice.

use super::AppState;
use crate::pty::{PromptReading, Session};
use marshell_protocol::api::{InputFeature, LiveState, SessionInfo, SessionState, ShellFamily, TypedNotice};
use std::time::{Duration, SystemTime};

/// The features that may type, each by name (ADR 0007): a new one needs its own entry and the owner's word.
/// The shell panel's `cd` was dropped by the owner on 2026-12-09.
pub(crate) const ALLOW_LIST: &[InputFeature] = &[InputFeature::ResumeHarness];

/// The longest line typed, in chars: a resume command or a `cd` with a long folder fits.
const MAX_CHARS: usize = 4000;

/// How far the system clock and the monotonic one may disagree on the time since the clocks were anchored (the shell's
/// latest attested A) before the clock counts as set since (`own_start`): the two are read a moment apart, and Windows
/// stamps the system clock at its timer's tick.
pub(crate) const CLOCK_MARGIN: Duration = Duration::from_secs(1);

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
    /// The shell isn't at its own attested prompt.
    NotAtPrompt,
    /// The shell is PowerShell or cmd, or didn't ask for bracketed paste since its latest attested prompt.
    NoPaste,
    /// Something was typed into the terminal since the shell last ran a command (its last attested C): it may still be
    /// on the line, and Marshell's Enter would run it.
    Typed,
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
            Refusal::NoPaste => "The shell doesn't take a bracketed paste.".into(),
            Refusal::Typed => "Text typed in the terminal hasn't run yet.".into(),
            Refusal::Unreadable => "Marshell can't tell what runs in the terminal.".into(),
            Refusal::Started => "A program runs in the terminal.".into(),
            Refusal::Ssh => "An ssh runs in the terminal.".into(),
            Refusal::Starting => "It is already starting.".into(),
            Refusal::NotLive => "Its harness still runs, or its shell has ended.".into(),
            Refusal::NoCommand(reason) | Refusal::Folder(reason) => reason.clone(),
        }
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
    /// Its program file's full path, read only for a direct child of the shell running a program of the shell's name
    /// (`own_start`); `None` otherwise or where it can't be read.
    pub image: Option<String>,
    pub started: Option<SystemTime>,
}

/// The shell's tree, as the check reads it (`Session::shell_tree`).
pub(crate) struct Tree {
    /// The shell's own process.
    pub root: u32,
    /// The shell's program, as `detect::program_name` names it.
    pub root_program: String,
    /// The shell's program file's full path, `None` where it can't be read.
    pub root_image: Option<String>,
    /// When the shell's own process started, `None` where that can't be read.
    pub root_started: Option<SystemTime>,
    /// Every process the shell started and those started.
    pub processes: Vec<Process>,
    /// How many other processes share the shell's console (`ShellTree::others_on_console`), `None` when that can't be
    /// told.
    pub others_on_console: Option<usize>,
}

/// The pid of the shell's own start, the one process of its tree that may run, if it has one: Git Bash's `bin\bash.exe`
/// starts the real shell, `usr\bin\bash.exe`, a moment before its first prompt, whose D, P and A come in one write
/// (`marshell.bash`), so its first attested mark is read with that A. It is the shell's only direct child that runs
/// another program file of the shell's own name (a launcher's), started before the core read the shell's first attested
/// mark: never a program run from one of its prompts, which starts after that mark, nor one its child started, nor a
/// second copy of the shell's own file (a profile's `Start-Process -NoNewWindow pwsh`).
///
/// That start time is on the system clock, which can be set. The clocks are anchored at the shell's latest attested A
/// (fix round 3, finding 2): if the clock moved since (the wall clock and the monotonic one disagree by more than
/// `CLOCK_MARGIN`), a program run since could carry a start from before the mark, so nothing is the shell's own start
/// and its launcher's child refuses as any program does, until the shell's next prompt anchors them anew. The mark a
/// start is compared with stays the first one, never the latest A, which would take in programs run from earlier
/// prompts; it is read as first read, on the clock as set at the anchor and at its earliest on the clock as set at any
/// attested A since (`PromptReading::first_earliest`, so a clock set back that an A saw still counts once set right),
/// and a start must come before all three. A start must also come no earlier than the shell's own (fix round 3,
/// review): no child starts before its parent, so an earlier one was stamped on a clock set back since, whether or not an
/// A saw it. A clock set forward since the mark then restores the exemption at the next prompt. One set back by more
/// than the own start led the mark refuses for the tab's life: a program started after it carries as early a start,
/// and time alone can't tell the two apart. Left open: a clock set back that no attested A saw, by less than the
/// shell's start led its first mark, and set right again. It is the only time the check compares since the owner's
/// ruling 16.
fn own_start(reading: &PromptReading, tree: &Tree) -> Option<u32> {
    let anchored = reading.anchored_at?;
    let since_anchored = reading.since_anchored?;
    let wall = reading.read_at.duration_since(anchored).ok()?;
    if wall.abs_diff(since_anchored) > CLOCK_MARGIN {
        return None;
    }
    // The first mark on the clock as it was set at the anchor: a clock set since the mark moves it by as much.
    let first_read = reading.attested_at?;
    let first_now = anchored.checked_sub(reading.since_attested?.checked_sub(since_anchored)?)?;
    let earliest = reading.first_earliest?.min(first_now);
    // Within the margin the readings are one time read a moment apart: the first reading, which no tick trims.
    let first = if earliest + CLOCK_MARGIN < first_read {
        earliest
    } else {
        first_read
    };
    let root_started = tree.root_started?;
    let root_image = tree.root_image.as_deref()?;
    let mut own = tree.processes.iter().filter(|p| {
        p.parent == tree.root
            && p.program == tree.root_program
            && p.image
                .as_deref()
                .is_some_and(|image| !image.eq_ignore_ascii_case(root_image))
            && p.started
                .is_some_and(|started| started < first && started >= root_started)
    });
    let pid = own.next()?.pid;
    own.next().is_none().then_some(pid)
}

/// The shells whose program file may run a tab Marshell types into, by the name `detect::program_name` gives it: the
/// POSIX shells Marshell's integration loads into (`shell::kind`), Git Bash's and MSYS2's `bash.exe` among them. An
/// allow-list (fix round 3, review): any other program, PowerShell and cmd included, is refused. `sh` has no script of
/// Marshell's, so it never reaches an attested prompt.
pub(crate) const POSIX_SHELLS: &[&str] = &["bash", "zsh", "fish"];

/// The tab's shell family, from its profile (`profile_id`, the row's), as the profiles are now. `None` when no profile
/// has that id (removed since the tab started): the family can't be read.
fn profile_family(st: &AppState, profile_id: &str) -> Option<ShellFamily> {
    let doc = st.0.profiles.lock().unwrap();
    doc.profiles.iter().find(|p| p.id == profile_id).map(|p| p.family)
}

/// The shell's own checks, on what `Session::write_at_prompt` read under its lock. `family`: the tab's profile's shell
/// family (`profile_family`). `shells`: the program names a shell may run as (`POSIX_SHELLS`). `tree`: the shell's
/// tree, `None` when it can't be read whole. `interactive_ssh(process)`: whether it is an `ssh` that opens a remote
/// shell, `None` when that can't be told.
fn check_shell(
    reading: &PromptReading,
    family: Option<ShellFamily>,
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
    // Fix round 3, finding 1: PowerShell and cmd never read a bracketed paste, and a `ESC[?2004h` after their attested A
    // is someone else's (a prompt function or theme, a background job, a program that has since exited). They are
    // refused by family, read from the profile here and from the shell's program file below, never from output.
    // Matched whole, so a new family has to be placed before it can type.
    let posix = match family {
        Some(ShellFamily::PowerShell | ShellFamily::Cmd) => return Err(Refusal::NoPaste),
        Some(ShellFamily::Posix) => true,
        Some(ShellFamily::Wsl) | None => false,
    };
    if !reading.bracketed {
        return Err(Refusal::NoPaste);
    }
    // Windows sees a WSL tab's `wsl.exe`, never the Linux programs behind it: what was started since the prompt and
    // whether an ssh runs can't be told. A tab whose profile is gone can't be placed in a family.
    if reading.wsl || !posix {
        return Err(Refusal::Unreadable);
    }
    let Some(tree) = tree else {
        return Err(Refusal::Unreadable);
    };
    // The shell's own program file: a profile edited since the tab started may name another family. Only a POSIX shell
    // of the integration's passes; PowerShell, cmd and any other program are refused.
    if tree.root_program.is_empty() {
        return Err(Refusal::Unreadable);
    }
    if !shells.contains(&tree.root_program.as_str()) {
        return Err(Refusal::NoPaste);
    }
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
    // prompt it started. One started since covers a lost C (no PSReadLine, a replaced `PSConsoleHostReadLine`, a reset
    // DEBUG trap); one left in the background (`&`, `Start-Process -NoNewWindow`) competes for the console's input.
    let own = own_start(reading, tree);
    if tree.processes.iter().any(|p| Some(p.pid) != own) {
        return Err(Refusal::Started);
    }
    Ok(())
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

/// Types `line` into `tab` and presses Enter for `feature`, if every check holds (the module's list). Blocking: it
/// reads the process list and command lines. Resume (b) comes here (`Typist::resume_live`); the window reaches it only
/// through `Typist`.
pub(crate) fn type_line(st: &AppState, tab: &str, feature: InputFeature, line: &str) -> Result<(), Refusal> {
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
    // Read here, not under the session's lock: `write_at_prompt`'s check may take no other lock.
    let family = row.as_ref().and_then(|row| profile_family(st, &row.profile_id));
    write(st, &session, family, line)?;
    tracing::info!(
        tab,
        ?feature,
        "Marshell typed a line and pressed Enter (Allow Marshell to Input)"
    );
    // No window listening is no error: the write is done and logged.
    let _ = st.0.typed.send(TypedNotice {
        tab_id: tab.to_string(),
        feature,
        line: line.to_string(),
    });
    Ok(())
}

/// The shell's checks and the write, under the session's lock. `family`: the tab's profile's (`profile_family`).
fn write(st: &AppState, session: &Session, family: Option<ShellFamily>, line: &str) -> Result<(), Refusal> {
    let ssh_program = st.0.ssh_program.clone();
    let is_ssh = move |name: &str| name == ssh_program;
    // A test's stand-in shell joins the list by its own name, never a real shell's (`AppState::with_test_shell`).
    let mut shells = POSIX_SHELLS.to_vec();
    shells.extend(st.0.test_shell.as_deref());
    session.write_at_prompt(
        |reading| {
            let program = crate::profiles::detect::program_name;
            let image = |pid: u32| crate::pty::image_path(pid).map(|path| path.to_string_lossy().into_owned());
            let tree = session.pid().zip(session.shell_tree()).map(|(root, tree)| {
                let root_program = program(&tree.root_exe);
                Tree {
                    root,
                    root_image: image(root),
                    root_started: tree.root_started,
                    processes: tree
                        .processes
                        .into_iter()
                        .map(|p| {
                            let name = program(&p.exe);
                            Process {
                                pid: p.pid,
                                parent: p.parent,
                                // Only a launcher's child can be the shell's own start (`own_start`).
                                image: (p.parent == root && name == root_program)
                                    .then(|| image(p.pid))
                                    .flatten(),
                                program: name,
                                started: p.started,
                            }
                        })
                        .collect(),
                    root_program,
                    others_on_console: tree.others_on_console,
                }
            });
            check_shell(reading, family, &shells, tree.as_ref(), &|p| {
                interactive_ssh(p, &is_ssh, &crate::pty::process_argv)
            })
        },
        || Refusal::Typed,
        line,
    )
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
    /// the shell's prompt. `Refusal::Off` when the toggle is off: the window then restarts the tab as before.
    pub async fn resume_live(&self, tab: &str) -> Result<(), Refusal> {
        let st = self.0.clone();
        if !crate::settings::allows_input(&st.0.settings.lock().unwrap()) {
            return Err(Refusal::Off);
        }
        let info = st.registry().row(tab).ok_or(Refusal::NoTerminal)?;
        if info.state != SessionState::Running || st.registry().harness_running(tab) != Some(false) {
            return Err(Refusal::NotLive);
        }
        // A Restart or a Resume that starts the tab meanwhile would put a new process under the line.
        let _claim = st.claim_start(tab).ok_or(Refusal::Starting)?;
        let line = resume_line(&st, &info).await?;
        let tab = tab.to_string();
        tokio::task::spawn_blocking(move || type_line(&st, &tab, InputFeature::ResumeHarness, &line))
            .await
            .map_err(|e| Refusal::NoCommand(e.to_string()))?
    }
}

/// Why Resume (b) has no folder when the harness never reported one.
const NO_HARNESS_DIR: &str = "Its harness never said which folder it worked in, so Marshell can't tell where its \
                              conversation is.";

/// The line Resume (b) types for the tab's conversation (`resume_live`): in the folder the tab's harness last reported,
/// where its conversation lives (the owner's ruling 17), never the launch folder. Refused when the harness never reported
/// one, or when that folder is gone or can't be gone to (the side pane's guard, `folder_refusal`): never another folder.
pub(super) async fn resume_line(st: &AppState, info: &SessionInfo) -> Result<String, Refusal> {
    let dir = info
        .agent
        .as_deref()
        .and_then(|agent| st.registry().harness_dir(&info.tab_id, agent))
        .ok_or_else(|| Refusal::Folder(NO_HARNESS_DIR.into()))?;
    // The folder came from a hook: it goes through the side pane's guard before a line goes to it.
    if let Some(reason) = super::history::folder_refusal(st, Some(&info.profile_id), &dir, "Resume").await {
        return Err(Refusal::Folder(reason));
    }
    let (st, info) = (st.clone(), info.clone());
    tokio::task::spawn_blocking(move || super::outside::tab_resume_line(&st, &info, &dir).map_err(Refusal::NoCommand))
        .await
        .map_err(|e| Refusal::NoCommand(e.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = "claude --resume 0123";

    fn at(secs: u64) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000 + secs)
    }

    /// Read at `at(20)`, the shell's first attested mark at `at(0)` and no attested A since (the clocks anchored there),
    /// both clocks in step.
    fn reading(at_prompt: bool) -> PromptReading {
        PromptReading {
            at_prompt,
            attested_at: Some(at(0)),
            anchored_at: Some(at(0)),
            read_at: at(20),
            since_attested: Some(Duration::from_secs(20)),
            since_anchored: Some(Duration::from_secs(20)),
            first_earliest: Some(at(0)),
            bracketed: true,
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
            image: Some(format!("C:/x/{program}.exe")),
            started,
        }
    }

    /// A zsh shell whose tree is `processes`: a POSIX shell, as PowerShell and cmd are refused by family.
    fn shell_of(processes: &[Process]) -> Tree {
        Tree {
            root: ROOT,
            root_program: "zsh".into(),
            root_image: Some("C:/x/zsh.exe".into()),
            root_started: Some(at(0) - Duration::from_secs(1)),
            processes: processes.to_vec(),
            others_on_console: Some(0),
        }
    }

    /// The shell's checks for a tab whose profile is a POSIX shell's.
    fn check_shell(
        reading: &PromptReading,
        tree: Option<&Tree>,
        interactive_ssh: &dyn Fn(&Process) -> Option<bool>,
    ) -> Result<(), Refusal> {
        super::check_shell(reading, Some(ShellFamily::Posix), POSIX_SHELLS, tree, interactive_ssh)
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

    /// The text can't press a key of its own: no line break, no Escape that would end the paste early, no C1.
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

    /// Fix round 2, finding 5: a terminal off the list (the shell panel's) was typed into only for the panel's `cd`,
    /// which the owner dropped. Resume types into a tab, so one with no row is no terminal to type into.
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
    fn a_plain_shell_at_its_attested_prompt_is_typed_into() {
        assert_eq!(
            check_tab(false, Some(&row(SessionState::Running)), false, false),
            Ok(())
        );
        assert_eq!(check_shell(&reading(true), Some(&shell_of(&[])), &no_ssh), Ok(()));
    }

    /// The owner's ruling 16 (2026-12-09): any program the shell started that still runs refuses, however long before
    /// the prompt: a GUI app, a REPL or a harness left in the background. Only the shell's own start doesn't
    /// (`only_the_shells_own_start_is_exempt_at_its_first_prompt`).
    #[test]
    fn any_program_the_shell_started_that_still_runs_is_refused() {
        for program in ["notepad", "python", "claude"] {
            let tree = [process(7, program, Some(at(1)))];
            assert_eq!(
                check_shell(&reading(true), Some(&shell_of(&tree)), &no_ssh),
                Err(Refusal::Started),
                "{program}"
            );
        }
    }

    /// The reading has a prompt only when the last state change was an attested A (`Session::write_at_prompt`): a tab
    /// under the old rules, one running a command and one not yet prompted are all refused.
    #[test]
    fn a_shell_that_isnt_at_its_attested_prompt_is_refused() {
        assert_eq!(
            check_shell(&reading(false), Some(&shell_of(&[])), &no_ssh),
            Err(Refusal::NotAtPrompt)
        );
    }

    #[test]
    fn a_shell_that_didnt_ask_for_bracketed_paste_is_refused() {
        let plain = PromptReading {
            bracketed: false,
            ..reading(true)
        };
        assert_eq!(
            check_shell(&plain, Some(&shell_of(&[])), &no_ssh),
            Err(Refusal::NoPaste)
        );
    }

    /// Fix round 3, finding 1: PowerShell and cmd are refused by family whatever the mode reading says, from the tab's
    /// profile or from the shell's own program file (a profile edited since the tab started may name another family).
    /// A family that can't be read is refused.
    #[test]
    fn a_powershell_or_cmd_shell_is_refused_by_its_family_whatever_its_mode() {
        let prompt = reading(true);
        assert!(prompt.bracketed);
        let tree = shell_of(&[]);
        for family in [ShellFamily::PowerShell, ShellFamily::Cmd] {
            assert_eq!(
                super::check_shell(&prompt, Some(family), POSIX_SHELLS, Some(&tree), &no_ssh),
                Err(Refusal::NoPaste),
                "{family:?}"
            );
        }
        for family in [Some(ShellFamily::Wsl), None] {
            assert_eq!(
                super::check_shell(&prompt, family, POSIX_SHELLS, Some(&tree), &no_ssh),
                Err(Refusal::Unreadable),
                "{family:?}"
            );
        }
        // A POSIX profile, but the shell's program file is PowerShell's or cmd's.
        for program in ["pwsh", "pwsh-preview", "powershell", "cmd"] {
            let tree = Tree {
                root_program: program.into(),
                root_image: Some(format!("C:/x/{program}.exe")),
                ..shell_of(&[])
            };
            assert_eq!(
                check_shell(&prompt, Some(&tree), &no_ssh),
                Err(Refusal::NoPaste),
                "{program}"
            );
        }
        let unnamed = Tree {
            root_program: String::new(),
            ..shell_of(&[])
        };
        assert_eq!(check_shell(&prompt, Some(&unnamed), &no_ssh), Err(Refusal::Unreadable));
    }

    /// Fix round 3, review: the shell's program file is checked against the POSIX shells Marshell's integration loads
    /// into, never a list of shells to refuse: any other name (a shell with no script of Marshell's, or a link named one
    /// thing whose target reports another) is refused, whatever the profile says.
    #[test]
    fn a_program_file_that_isnt_a_posix_shell_of_the_integration_is_refused() {
        let prompt = reading(true);
        for program in ["nu", "elvish", "xonsh", "fake-agent"] {
            let tree = Tree {
                root_program: program.into(),
                root_image: Some(format!("C:/x/{program}.exe")),
                ..shell_of(&[])
            };
            assert_eq!(
                check_shell(&prompt, Some(&tree), &no_ssh),
                Err(Refusal::NoPaste),
                "{program}"
            );
        }
        for program in ["bash", "zsh", "fish"] {
            let tree = Tree {
                root_program: program.into(),
                root_image: Some(format!("C:/x/{program}.exe")),
                ..shell_of(&[])
            };
            assert_eq!(check_shell(&prompt, Some(&tree), &no_ssh), Ok(()), "{program}");
        }
    }

    /// A lost C leaves the attested prompt while a program runs: a process started after the A (within the margin
    /// before it too) refuses, and so does one whose start can't be read.
    #[test]
    fn a_program_started_since_the_prompt_is_refused() {
        let prompt = reading(true);
        for started in [Some(at(11)), Some(at(10)), Some(at(10) - CLOCK_MARGIN / 2), None] {
            let tree = [process(7, "python", Some(at(1))), process(8, "python", started)];
            assert_eq!(
                check_shell(&prompt, Some(&shell_of(&tree)), &no_ssh),
                Err(Refusal::Started),
                "{started:?}"
            );
        }
    }

    /// Git Bash's `bin\bash.exe` starts the real shell (`usr\bin\bash.exe`) as its child, a moment before that shell's
    /// first prompt, and the shell prints its first D, P and A in one write (`marshell.bash`), so its first attested mark
    /// is read with the prompt's A. That child alone is the shell's own start: the shell's direct child, the shell's
    /// own program, started before the first attested mark. Review finding 3: everything else keeps the full margin.
    #[test]
    fn only_the_shells_own_start_is_exempt_at_its_first_prompt() {
        let first = first_prompt();
        // Git Bash: the launcher `bin\bash.exe`, its child the real shell `usr\bin\bash.exe`.
        let bash = |processes: &[Process]| Tree {
            root: ROOT,
            root_program: "bash".into(),
            root_image: Some(r"C:\Git\bin\bash.exe".into()),
            root_started: Some(at(9)),
            processes: processes.to_vec(),
            others_on_console: Some(0),
        };
        let own = Process {
            image: Some(r"C:\Git\usr\bin\bash.exe".into()),
            ..process(8, "bash", Some(at(10) - CLOCK_MARGIN / 2))
        };
        assert_eq!(
            check_shell(&first, Some(&bash(std::slice::from_ref(&own))), &no_ssh),
            Ok(())
        );
        // A second copy of the shell's own file (a profile's `Start-Process -NoNewWindow pwsh`) is no launcher's child.
        let copy = Process {
            image: Some(r"c:\git\BIN\bash.exe".into()),
            ..own.clone()
        };
        assert_eq!(
            check_shell(&first, Some(&bash(&[copy])), &no_ssh),
            Err(Refusal::Started)
        );
        // Where the program files can't be read, nothing is the shell's own start.
        let unread = Tree {
            root_image: None,
            ..bash(std::slice::from_ref(&own))
        };
        assert_eq!(check_shell(&first, Some(&unread), &no_ssh), Err(Refusal::Started));
        let refused = [
            // A second launcher's child: which is the shell can't be told.
            Process { pid: 9, ..own.clone() },
            // Another program, in the second before the first prompt or just after its A.
            process(9, "python", Some(at(10) - CLOCK_MARGIN / 8)),
            process(9, "python", Some(at(10) + Duration::from_millis(1))),
            // The shell's program, but started by the shell's child, not by the shell.
            Process {
                parent: 8,
                ..process(9, "bash", Some(at(10) - CLOCK_MARGIN / 8))
            },
            // The shell's own program and child, but started after the first attested mark.
            process(9, "bash", Some(at(10) + Duration::from_millis(1))),
        ];
        for p in refused {
            let started = p.started;
            assert_eq!(
                check_shell(&first, Some(&bash(&[own.clone(), p])), &no_ssh),
                Err(Refusal::Started),
                "{started:?}"
            );
        }
        // A zsh tab has no such child: a bash it starts keeps the margin.
        assert_eq!(
            check_shell(&first, Some(&shell_of(&[own])), &no_ssh),
            Err(Refusal::Started)
        );
    }

    /// Review finding 2: a WSL tab's tree is only `wsl.exe` to Windows, however empty it looks.
    #[test]
    fn a_wsl_tab_is_refused() {
        let wsl = PromptReading {
            wsl: true,
            ..reading(true)
        };
        assert_eq!(
            check_shell(&wsl, Some(&shell_of(&[])), &no_ssh),
            Err(Refusal::Unreadable)
        );
    }

    /// Review finding 4: what a `wsl.exe` runs inside the distro can't be seen from Windows, so unless its own command
    /// line is an interactive ssh it is unknown, never "no ssh": Git Bash's `wsl.exe -e bash -c 'ssh box' &`.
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

    /// Review finding 5: a process on the shell's console that its tree lost (its parent exited) refuses, and so does a
    /// console that can't be told.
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

    /// Fix round 2, finding 4: since the owner's ruling 16 refuses every program the shell started, whenever it started,
    /// no start time is compared with the prompt, so a clock set since refuses nothing. One step used to refuse a tab
    /// for its whole life.
    #[test]
    fn a_clock_set_since_the_prompt_refuses_nothing() {
        let prompt = reading(true);
        // A zsh tab, with no launcher's child whose start would be compared.
        let set = [
            // Set back: 20 s by the wall clock, 80 really.
            PromptReading {
                since_attested: Some(Duration::from_secs(80)),
                ..prompt
            },
            // Set forward.
            PromptReading {
                since_attested: Some(Duration::from_secs(2)),
                ..prompt
            },
            // Set back past the first attested mark itself.
            PromptReading {
                read_at: at(0) - Duration::from_secs(5),
                ..prompt
            },
            PromptReading {
                since_attested: None,
                ..prompt
            },
        ];
        for r in set {
            assert_eq!(check_shell(&r, Some(&shell_of(&[])), &no_ssh), Ok(()), "{r:?}");
        }
    }

    /// The shell's first prompt: its first attested mark and the A read together at `at(10)`, and read at `at(20)`.
    fn first_prompt() -> PromptReading {
        PromptReading {
            attested_at: Some(at(10)),
            anchored_at: Some(at(10)),
            since_attested: Some(Duration::from_secs(10)),
            since_anchored: Some(Duration::from_secs(10)),
            first_earliest: Some(at(10)),
            ..reading(true)
        }
    }

    /// Git Bash: the launcher `bin\bash.exe`, started at 9, and `processes` its children.
    fn git_bash(processes: &[Process]) -> Tree {
        Tree {
            root: ROOT,
            root_program: "bash".into(),
            root_image: Some(r"C:\Git\bin\bash.exe".into()),
            root_started: Some(at(9)),
            processes: processes.to_vec(),
            others_on_console: Some(0),
        }
    }

    /// Git Bash's own start: the launcher's child the real shell `usr\bin\bash.exe`, started just before the first
    /// attested mark.
    fn own() -> Process {
        Process {
            image: Some(r"C:\Git\usr\bin\bash.exe".into()),
            ..process(8, "bash", Some(at(10) - CLOCK_MARGIN / 2))
        }
    }

    /// The shell's own start (`own_start`) is the one comparison left: a launcher's child counts as the shell's only if
    /// it started before the first attested mark. If the clock moved since the latest attested A (the wall clock and
    /// the monotonic one disagree by more than the margin), a program run since could carry a start from before the
    /// mark, so nothing is the shell's own start and the child refuses as any program does.
    #[test]
    fn a_clock_set_since_the_latest_attested_prompt_voids_the_shells_own_start() {
        let first = first_prompt();
        let tree = git_bash(&[own()]);
        let check = |r: &PromptReading| check_shell(r, Some(&tree), &no_ssh);
        assert_eq!(check(&first), Ok(()));
        // Within the margin: the two clocks read a moment apart.
        let near = PromptReading {
            since_attested: Some(Duration::from_secs(10) + CLOCK_MARGIN / 2),
            since_anchored: Some(Duration::from_secs(10) + CLOCK_MARGIN / 2),
            ..first
        };
        assert_eq!(check(&near), Ok(()));
        let set = [
            // Set back: 10 s by the wall clock, 80 really.
            PromptReading {
                since_attested: Some(Duration::from_secs(80)),
                since_anchored: Some(Duration::from_secs(80)),
                ..first
            },
            // Set forward.
            PromptReading {
                since_attested: Some(Duration::from_secs(2)),
                since_anchored: Some(Duration::from_secs(2)),
                ..first
            },
            // Set back past the mark itself.
            PromptReading {
                read_at: at(5),
                ..first
            },
            // A monotonic time missing.
            PromptReading {
                since_anchored: None,
                ..first
            },
            PromptReading {
                since_attested: None,
                ..first
            },
        ];
        for r in set {
            assert_eq!(check(&r), Err(Refusal::Started), "{r:?}");
        }
    }

    /// Fix round 3, finding 2: a clock set forward voids the shell's own start only until its next attested A. The
    /// clocks are anchored anew at each one, and the first mark's time is read on the clock as it was set then.
    #[test]
    fn the_next_attested_prompt_after_a_clock_set_forward_restores_the_shells_own_start() {
        let tree = git_bash(&[own()]);
        let check = |r: &PromptReading| check_shell(r, Some(&tree), &no_ssh);
        // Really: the first mark at 10, the clock set 100 s forward at 15, read at 16.
        let stepped = PromptReading {
            read_at: at(116),
            since_attested: Some(Duration::from_secs(6)),
            since_anchored: Some(Duration::from_secs(6)),
            ..first_prompt()
        };
        assert_eq!(check(&stepped), Err(Refusal::Started));
        // The shell's next attested A at 18, read at 20.
        let next = PromptReading {
            anchored_at: Some(at(118)),
            read_at: at(120),
            since_attested: Some(Duration::from_secs(10)),
            since_anchored: Some(Duration::from_secs(2)),
            ..first_prompt()
        };
        assert_eq!(check(&next), Ok(()));
    }

    /// A clock set back by more than the shell's own start led its first mark: on the clock as set at the next A, the
    /// first mark comes before that start. A program started after the clock was set back also carries a start from
    /// before the mark as first read, so the two can't be told apart by time: both refuse, for the tab's life.
    #[test]
    fn a_clock_set_back_past_the_shells_own_start_still_refuses_after_the_next_prompt() {
        let back = Duration::from_secs(100);
        // Really: the first mark at 10, the clock set 100 s back at 15, the next attested A at 18, read at 20.
        let next = PromptReading {
            anchored_at: Some(at(18) - back),
            read_at: at(20) - back,
            since_attested: Some(Duration::from_secs(10)),
            since_anchored: Some(Duration::from_secs(2)),
            ..first_prompt()
        };
        assert_eq!(
            check_shell(&next, Some(&git_bash(&[own()])), &no_ssh),
            Err(Refusal::Started)
        );
        // A launcher's child of the shell's name, started at 16 on the clock set back: before the first mark as first
        // read, after it as read now.
        let since = Process {
            started: Some(at(16) - back),
            ..own()
        };
        assert_eq!(
            check_shell(&next, Some(&git_bash(&[since])), &no_ssh),
            Err(Refusal::Started)
        );
    }

    /// Fix round 3, review item 1: a clock set back, then set forward past where it was before the shell's next attested
    /// A, leaves the first mark read at that A later than first read. A second bash from another file, started by a
    /// plain MSYS2 bash while the clock was set back, carries a start from before the first mark, and before the shell's
    /// own start too, which no child of it can: it is no own start.
    #[test]
    fn a_start_from_before_the_shell_itself_is_never_its_own_start() {
        let back = Duration::from_secs(100);
        // Really: the shell started at 9, its first attested mark at 10, the clock set 100 s back at 12, the second
        // bash started at 13, the clock set 200 s forward at 15, the next attested A at 18, read at 20.
        let next = PromptReading {
            anchored_at: Some(at(118)),
            read_at: at(120),
            since_attested: Some(Duration::from_secs(10)),
            since_anchored: Some(Duration::from_secs(2)),
            ..first_prompt()
        };
        let msys = Tree {
            root_image: Some(r"C:\msys64\usr\bin\bash.exe".into()),
            root_started: Some(at(9)),
            ..git_bash(&[Process {
                image: Some(r"C:\Git\bin\bash.exe".into()),
                ..process(9, "bash", Some(at(13) - back))
            }])
        };
        assert_eq!(check_shell(&next, Some(&msys), &no_ssh), Err(Refusal::Started));
        // A start that can't be placed after the shell's is no own start either.
        let unknown = Tree {
            root_started: None,
            ..git_bash(&[own()])
        };
        assert_eq!(
            check_shell(&first_prompt(), Some(&unknown), &no_ssh),
            Err(Refusal::Started)
        );
    }

    /// Fix round 3, review item 1: the first mark as read at each attested A is kept at its earliest. A clock set back,
    /// seen at an A, then set right again before the next one, still makes a start from while it was back early.
    #[test]
    fn a_clock_set_back_and_right_again_still_voids_a_start_made_while_it_was_back() {
        // Really: the first mark at 10, the clock set 3 s back at 12, an attested A at 12.5 (the first mark read there
        // at 7), a second bash from another file started at 12.8 (its start 9.8), the clock set right at 15, the next
        // attested A at 18, read at 20.
        let next = PromptReading {
            anchored_at: Some(at(18)),
            read_at: at(20),
            since_attested: Some(Duration::from_secs(10)),
            since_anchored: Some(Duration::from_secs(2)),
            first_earliest: Some(at(7)),
            ..first_prompt()
        };
        let msys = Tree {
            root_image: Some(r"C:\msys64\usr\bin\bash.exe".into()),
            root_started: Some(at(9)),
            ..git_bash(&[Process {
                image: Some(r"C:\Git\bin\bash.exe".into()),
                ..process(9, "bash", Some(at(9) + Duration::from_millis(800)))
            }])
        };
        assert_eq!(check_shell(&next, Some(&msys), &no_ssh), Err(Refusal::Started));
    }

    /// Anchoring the clocks at each attested A never moves the mark a start is compared with: a direct child of the
    /// shell's own name from another file, run from an earlier prompt (MSYS2's bash running Git's `bin\bash.exe &`),
    /// started after the first attested mark, so it is no own start at a later prompt.
    #[test]
    fn a_program_run_from_an_earlier_prompt_is_never_the_shells_own_start() {
        let later = PromptReading {
            anchored_at: Some(at(30)),
            read_at: at(32),
            since_attested: Some(Duration::from_secs(22)),
            since_anchored: Some(Duration::from_secs(2)),
            ..first_prompt()
        };
        let msys = Tree {
            root_image: Some(r"C:\msys64\usr\bin\bash.exe".into()),
            ..git_bash(&[Process {
                image: Some(r"C:\Git\bin\bash.exe".into()),
                ..process(9, "bash", Some(at(15)))
            }])
        };
        assert_eq!(check_shell(&later, Some(&msys), &no_ssh), Err(Refusal::Started));
    }

    #[test]
    fn a_tree_that_cant_be_read_is_refused() {
        assert_eq!(check_shell(&reading(true), None, &no_ssh), Err(Refusal::Unreadable));
    }

    /// Anywhere in the tree, not only the newest chain, and started long before the prompt: an `ssh` in the background
    /// reads the same console input. One whose command line can't be read refuses too.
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
        // No ssh: the program still running refuses all the same (ruling 16).
        assert_eq!(
            check_shell(&reading(true), Some(&shell_of(&tree[1..2])), &ssh),
            Err(Refusal::Started)
        );
        // `git push`'s ssh runs a command: no remote shell.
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
}
