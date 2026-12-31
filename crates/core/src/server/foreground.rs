//! The foreground watcher: once a second it reads what each plain shell session is running and
//! puts it in the registry as `SessionInfo.foreground`. It also hands the shell panel's shell to
//! the session list when that shell runs a known agent.
//!
//! A session launched as an agent is read too, for one thing: whether another agent has taken the launched one's place in
//! front (see `displacing_agent`). That is not shown in the row; it decides whose hooks the tab takes.
//!
//! A shell session is looked at only if it was not launched as an agent, is running and not paused, and
//! either has a command running, has never sent a C mark (cmd, and shells without integration), still
//! shows a program (so a result that lost a race with the D mark is cleared next tick), shows an `ssh`,
//! or has an `ssh` to check for (`check_ssh`).

use super::AppState;
use super::shell_panel::take_and_adopt;
use crate::agents::manifest::Agents;
use crate::profiles::detect::{agent_in_files, agent_in_for_typing, agent_place, program_of};
use crate::pty::{
    Session, ShellState, image_path, on_git_runtime, own_start_len, own_tools_len, process_argv, process_gone,
};
use crate::registry::{SshWatch, Started};
use crate::ssh::{SshProcess, first_ssh};
use crate::watch::{Watch, watch_for, watch_for_argv};
use stackade_protocol::api::Foreground;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// How often a running command is looked at, at most. A command that starts wakes the watcher early.
const POLL: Duration = Duration::from_secs(1);

/// The shortest time between two passes, however often the watcher is woken.
const MIN_GAP: Duration = Duration::from_millis(50);

/// How long an agent in the shell panel must keep running before the panel hands it off. A bit
/// under `POLL`, so the next regular tick confirms it.
const CONFIRM: Duration = Duration::from_millis(900);

/// Which session a reading is for.
enum Target {
    /// A registry row, the generation of the process the reading was taken from, what the row has of an `ssh`, and
    /// whether it is to be read for one even at its prompt (`check_ssh`).
    Row {
        tab: String,
        generation: u64,
        ssh: SshWatch,
        check: bool,
    },
    /// The shell panel's shell, which has no row.
    Panel { tab: String },
}

/// The first `ssh` a reading found in front of a shell.
struct FoundSsh {
    process: SshProcess,
    /// When it started, on the monotonic clock (`start_instant`): a report that came before was not its remote shell's.
    started: Option<Instant>,
}

/// What a pass learned of an `ssh` in front of a shell.
enum SshReading {
    /// The processes weren't looked at: a shell at its prompt with nothing to check (`Look::Nothing`).
    NotRead,
    /// They were looked at but couldn't be read: gone, not to be opened (an elevated tab's), or no chain on this platform.
    Unreadable,
    /// No `ssh` in front, or a harness in front of it.
    Absent,
    /// The first `ssh` in front.
    Found(FoundSsh),
}

/// Starts the watcher on the current runtime. Does nothing outside one.
pub(super) fn spawn_watcher(state: &AppState) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    // The watcher places each row's directory reports from now on (`registry::ssh`).
    state.0.registry.place_reports_by_watcher();
    let wake = state.0.foreground_wake.clone();
    // A weak handle, so this task does not keep a dropped core alive.
    let inner = Arc::downgrade(&state.0);
    runtime.spawn(async move {
        // The panel's agent sighting that has not been confirmed yet. See `seen_twice`.
        let mut pending: Option<(String, u64, Instant)> = None;
        // Each row's command epoch at its last applied reading for an `ssh`. See `check_ssh`.
        let mut checked: HashMap<String, u64> = HashMap::new();
        let mut last = Instant::now();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(POLL) => {}
                _ = wake.notified() => {}
            }
            // A burst of wakes (a command that prints directory reports in a loop) runs one pass per `MIN_GAP` at most.
            if let Some(wait) = MIN_GAP.checked_sub(last.elapsed()) {
                tokio::time::sleep(wait).await;
            }
            last = Instant::now();
            let Some(inner) = inner.upgrade() else {
                return;
            };
            tick(&AppState(inner), &mut pending, &mut checked).await;
        }
    });
}

/// Whether a row is to be read for an `ssh` even at its prompt: a report waits for a reading to place it, or a C, D or
/// A mark came since the last reading (`checked`, the epoch it was taken at). A prompt mark may be a remote shell's,
/// sent through an `ssh` the watcher hasn't seen yet (its C mark woke the watcher before `ssh` started): such a mark
/// can only come once `ssh` runs, so one reading after it tells.
fn check_ssh(watch: SshWatch, checked: Option<u64>, epoch: u64) -> bool {
    watch.holds || checked != Some(epoch)
}

/// A process's start, `started` on the wall clock, on the monotonic clock: `now` and `at` are one moment on each. None
/// when it is after `now`: the clock was set back since, and how long ago it started can't be told.
fn start_instant(started: SystemTime, now: SystemTime, at: Instant) -> Option<Instant> {
    at.checked_sub(now.duration_since(started).ok()?)
}

/// How long after a harness's process started its first status report comes at the earliest. What a printed file reported
/// just before reaches the tab up to a moment after that start, since the console passes output on late. Of the 41
/// recorded starts that reported (`needs-you-791\{claude-probe,codex-probe}\runs`, 2026-12-31), the quickest took 168 ms:
/// Claude Code's folder-trust question in `trust2.jsonl`. The next took 389 ms, and Codex CLI's quickest 1.2 s.
const BEFORE_IT_REPORTS: Duration = Duration::from_millis(100);

/// A harness's process, and when it can report its status first (`Registry::reports_before`).
type ReportsFrom = (u32, Instant);

/// The `ReportsFrom` of the harness's process `pid`, which started at `started`. From now on when its start can't be told
/// (the clock was set back since, or a platform that keeps none): what came before may be a printed file's.
fn reports_from((pid, _, started): &(u32, String, Option<SystemTime>)) -> ReportsFrom {
    let now = Instant::now();
    let started = started.and_then(|started| start_instant(started, SystemTime::now(), now));
    let since = started.and_then(|started| started.checked_add(BEFORE_IT_REPORTS));
    (*pid, since.unwrap_or(now))
}

/// Whether a reading answers `check_ssh` for the epoch it was taken at: it looked at the processes, whether or not it
/// could read them. One that couldn't (an elevated tab's) placed the held reports (`Registry::ssh_unread`); reading it
/// again before another mark would tell nothing new.
fn settles_check(ssh: &SshReading) -> bool {
    !matches!(ssh, SshReading::NotRead)
}

/// What a pass reads of a session's processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    /// Nothing: a shell at its prompt runs nothing in front.
    Nothing,
    /// Only whether an `ssh` runs in front, for a shell at its prompt (`check_ssh`): what else runs stays unshown, as
    /// a GUI program it started is not its foreground.
    ForSsh,
    /// Everything: the program in front, its watch and its `ssh`.
    Whole,
}

/// Whether a shell that attests its marks is at a prompt the watcher may trust: an attested one, of a shell that marks its
/// commands (`ran`, `Session::marks_commands`): it has sent an attested C, or said at this prompt that it will, which is
/// believed until a command of its ends with no C. So what the prompt itself runs (Git Bash's own runs `git` after its A)
/// is never in front, before the first command either (#538). A shell that never sends a C (pwsh without PSReadLine, bash whose DEBUG trap is the person's) stays at its
/// attested prompt while a program runs, so that prompt says nothing; the old `at_prompt` asked for a C too (review
/// finding 2 of #434).
fn trusted_prompt(shell: ShellState, ran: bool) -> bool {
    shell == ShellState::Prompt && ran
}

/// The rule for a tab whose shell attests its own marks with a nonce (the owner's ruling of 2026-12-09, #434): an `ssh`
/// is in front when an interactive one (as `ssh::first_ssh` decides) is alive in the tab's chain and the shell is not at
/// a trusted prompt (`trusted_prompt`): running a command, not yet prompted, or never seen to run one. A remote shell
/// can't put it at its prompt, since it can't know the nonce. Held reports, `Look::ForSsh` and `check_ssh` are for the
/// other tabs (cmd, a shell whose integration didn't load, a profile whose command is `ssh`).
fn ssh_in_front(shell: ShellState, ran: bool, interactive_ssh_alive: bool) -> bool {
    interactive_ssh_alive && !trusted_prompt(shell, ran)
}

/// What to read of a tab whose shell attests its marks: its processes only where an `ssh` could be in front by the
/// rule. At a trusted prompt the shell runs nothing in front and no `ssh` is, so nothing is read (the `at_prompt`
/// shortcut, trusted again).
fn look_attested(shell: ShellState, ran: bool) -> Look {
    if ssh_in_front(shell, ran, true) {
        Look::Whole
    } else {
        Look::Nothing
    }
}

/// Whether the session's shell is at its prompt: by its attested marks where it has them (`Session::shell_state`, and
/// `Session::marks_commands`), else by any prompt marks (`at_prompt`).
fn shell_at_prompt(session: &Session) -> bool {
    match session.shell_state() {
        Some(shell) => trusted_prompt(shell, session.marks_commands()),
        None => at_prompt(session.ever_executed(), session.command_running()),
    }
}

/// Whether the shell's marks say a command runs: its attested ones where it has them (`Session::shell_state`), else any
/// (`plain`, `Session::command_running`). A shell that sends no C mark never says so, whatever it runs.
fn command_runs(shell: Option<ShellState>, plain: bool) -> bool {
    shell.map_or(plain, |shell| shell == ShellState::Run)
}

/// What to read of a session at its prompt (`at_prompt`) or not, that shows an `ssh` (read whole until it goes, since a
/// remote shell's prompt marks reach the tab too) or is to be checked for one.
fn look(at_prompt: bool, shows_ssh: bool, check_ssh: bool) -> Look {
    if !at_prompt || shows_ssh {
        Look::Whole
    } else if check_ssh {
        Look::ForSsh
    } else {
        Look::Nothing
    }
}

/// Whether this session is worth looking at now.
fn polled(session: &Session, shows_foreground: bool) -> bool {
    !session.has_exited() && !session.is_frozen() && (!shell_at_prompt(session) || shows_foreground)
}

/// One pass. The registry and the sessions map are locked only while the work list is made and
/// while the results are applied, never across the blocking process reads or an `.await`.
async fn tick(st: &AppState, pending: &mut Option<(String, u64, Instant)>, checked: &mut HashMap<String, u64>) {
    let mut work: Vec<(Target, Arc<Session>, u64)> = Vec::new();
    let candidates = st.0.registry.foreground_candidates();
    checked.retain(|tab, _| candidates.iter().any(|(t, _, _)| t == tab));
    for (tab, generation, shows) in candidates {
        let ssh = st.0.registry.ssh_watch(&tab);
        if let Some(session) = st.session(&tab) {
            // The epoch comes before the reading, so a mark that lands during it is noticed.
            let epoch = session.command_epoch();
            // A shell that attests its marks needs no check: a prompt mark it attests is its own (`ssh_in_front`).
            let check = session.shell_state().is_none() && check_ssh(ssh, checked.get(&tab).copied(), epoch);
            if polled(&session, shows || ssh.shows || check) {
                let target = Target::Row {
                    tab,
                    generation,
                    ssh,
                    check,
                };
                work.push((target, session, epoch));
            }
        }
    }
    if let Some(tab) = st.panel_tab()
        && let Some(session) = st.session(&tab)
        && polled(&session, false)
    {
        let epoch = session.command_epoch();
        work.push((Target::Panel { tab }, session, epoch));
    }
    let mut launched: Vec<(String, u64, String, Arc<Session>)> = Vec::new();
    for (tab, generation, agent) in st.0.registry.launched_candidates() {
        if let Some(session) = st.session(&tab)
            && polled(&session, false)
        {
            launched.push((tab, generation, agent, session));
        }
    }
    if work.is_empty() && launched.is_empty() {
        *pending = None;
        return;
    }
    // One blocking task for the whole pass: reading a process list and a process's arguments is not async.
    let agents = st.agents();
    let ssh_program = st.0.ssh_program.clone();
    let readings = tokio::task::spawn_blocking(move || {
        let is_ssh = |name: &str| name == ssh_program;
        let shells = work
            .into_iter()
            .map(|(target, session, epoch)| {
                let (shows_ssh, check) = match &target {
                    Target::Row { ssh, check, .. } => (ssh.shows, *check),
                    Target::Panel { .. } => (false, false),
                };
                let shell = session.shell_state();
                let prompt = shell_at_prompt(&session);
                // What came before this moment, a reading that finds no `ssh` places as the shell's.
                let read_from = Instant::now();
                let looked = match shell {
                    Some(shell) => look_attested(shell, session.marks_commands()),
                    None => look(prompt, shows_ssh, check),
                };
                // At its prompt the shell runs nothing in front, by definition, and so has started nothing. At a trusted
                // prompt no `ssh` is in front either, so a row that shows one loses it.
                let read = match looked {
                    Look::Nothing => Read {
                        reading: Some(None),
                        watch: None,
                        ssh: match shell {
                            Some(_) => SshReading::Absent,
                            None => SshReading::NotRead,
                        },
                        started: Started::Nothing,
                        reports_from: None,
                    },
                    Look::Whole => read(&agents, &session, &is_ssh, prompt),
                    Look::ForSsh => match read(&agents, &session, &is_ssh, prompt) {
                        read @ Read {
                            ssh: SshReading::Found(_),
                            ..
                        } => read,
                        read => Read {
                            reading: Some(None),
                            watch: None,
                            ssh: read.ssh,
                            started: Started::Nothing,
                            reports_from: None,
                        },
                    },
                };
                // The session comes back for its epoch at apply time.
                (target, session, epoch, read, read_from)
            })
            .collect::<Vec<_>>();
        // `None` when the chain cannot be read: the row keeps what it had.
        let displacing = launched
            .into_iter()
            .map(|(tab, generation, agent, session)| {
                let pids = session.foreground_chain_started();
                let displacing = pids.map(|pids| {
                    let chain: Vec<String> = pids.iter().map(|(_, name, _)| name.clone()).collect();
                    let displacing = displacing_agent(&agents, &chain, &agent, |at| {
                        pids.get(at).and_then(|(pid, _, _)| image_path(*pid))
                    });
                    // It is the chain's outermost program.
                    let reports_from = displacing.as_ref().and_then(|_| pids.first()).map(reports_from);
                    (displacing, reports_from)
                });
                (tab, generation, displacing)
            })
            .collect::<Vec<_>>();
        (shells, displacing)
    })
    .await;
    let Ok((readings, displacing)) = readings else {
        *pending = None;
        return;
    };
    for (tab, generation, displacing) in displacing {
        if let Some((displacing, reports_from)) = displacing {
            // Before the row names the harness, so nothing from before it raises a wait.
            if let Some(from) = reports_from {
                st.0.registry.reports_before(&tab, generation, from);
            }
            st.0.registry.set_displacing_agent(&tab, generation, displacing);
        }
    }
    // The panel's agent in this pass, if any: the tab, the epoch it was read at, what it runs and when that can report.
    let mut panel_agent: Option<(String, u64, Foreground, Option<ReportsFrom>)> = None;
    for (target, session, epoch, read, read_from) in readings {
        let Read {
            reading,
            watch,
            ssh,
            started,
            reports_from,
        } = read;
        // A reading taken at another epoch says nothing of the `ssh` either.
        if let Target::Row { tab, generation, .. } = &target
            && epoch == session.command_epoch()
        {
            if settles_check(&ssh) {
                checked.insert(tab.clone(), epoch);
            }
            apply_ssh(st, tab, *generation, ssh, read_from);
        }
        // `None`: the program could not be named, or a C, D or A mark came while it was being
        // read. Either way leave the row as it is: the marks, and the next pass, have the say.
        let Some(foreground) = fresh(epoch, session.command_epoch(), reading) else {
            continue;
        };
        // What the command is, for the secret check and the port watcher. `set_watch` refuses a reading of an older epoch.
        if let Some(watch) = watch {
            session.set_watch(epoch, watch);
        }
        match target {
            Target::Row { tab, generation, .. } => {
                // As above, before the row names it.
                if let Some(from) = reports_from {
                    st.0.registry.reports_before(&tab, generation, from);
                }
                st.0.registry.set_read_foreground(&tab, generation, foreground, started)
            }
            Target::Panel { tab } => {
                if let Some(foreground) = foreground
                    && foreground.agent.is_some()
                {
                    panel_agent = Some((tab, epoch, foreground, reports_from));
                }
            }
        }
    }
    // An agent in the panel moves to the list, once it is confirmed on a second reading. Only if
    // the panel still holds this shell and nobody (the "Open in a pane" button) adopted it first.
    match panel_agent {
        Some((tab, epoch, foreground, reports_from)) => {
            if seen_twice(pending, &tab, epoch, Instant::now())
                && let Some((adopted, generation)) = take_and_adopt(st, Some(&tab))
            {
                if let Some(from) = reports_from {
                    st.0.registry.reports_before(&adopted, generation, from);
                }
                st.0.registry.set_foreground(&adopted, generation, Some(foreground));
            }
        }
        None => *pending = None,
    }
}

/// Puts what a reading of the tab's process `generation`, started at `read_from`, found of an `ssh` in the registry,
/// with the target its command line names.
fn apply_ssh(st: &AppState, tab: &str, generation: u64, ssh: SshReading, read_from: Instant) {
    let registry = &st.0.registry;
    match ssh {
        SshReading::Found(FoundSsh { process, started }) => {
            registry.ssh_seen(tab, generation, process.pid, &process.argv, process.target, started);
        }
        SshReading::Absent => registry.ssh_gone(tab, generation, read_from),
        SshReading::Unreadable => registry.ssh_unread(tab, generation, read_from),
        SshReading::NotRead => {}
    }
}

/// The other agent that runs in front of a row launched as `launched`, once the launched one has left the foreground: the
/// person quit it and typed `grok` into the tab's shell. While any process of the chain (outermost first) is the launched
/// agent, nothing displaces it, whatever it runs below itself: its Bash tool may start `qwen` and its hooks stay its own.
/// Only when the launched agent is gone, and the chain's outermost program (what the shell itself runs) is another agent,
/// does that agent take its place. An own agent's program is one of its commands too, which may be a supported harness's
/// program set up another way (a preset for another model provider): there it is still the own agent StackADE launched.
/// A process is named as `read` names one (`Agents::agent_of_process`, with `file` reading its program file), so Grok
/// Build's or Cursor CLI's `agent` is named by where it is installed.
fn displacing_agent(
    agents: &Agents,
    chain: &[String],
    launched: &str,
    mut file: impl FnMut(usize) -> Option<PathBuf>,
) -> Option<String> {
    let own_commands: Vec<String> = agents
        .manifest(launched)
        .map(|m| {
            m.commands
                .iter()
                .map(|c| crate::profiles::detect::program_name(c))
                .collect()
        })
        .unwrap_or_default();
    if chain.iter().enumerate().any(|(at, name)| {
        own_commands.contains(name) || agents.agent_of_process(name, || file(at)).as_deref() == Some(launched)
    }) {
        return None;
    }
    // Only the program the shell itself runs can take its place. An npm Claude runs as `node`, which names no agent, and
    // an agent deeper down is that program's child (its Bash tool's `qwen`), never what the person typed.
    agents.agent_of_process(chain.first()?, || file(0))
}

/// What a pass learned about one session: `Some(None)` nothing runs, `Some(Some(_))` a program,
/// `None` something runs that cannot be named.
type Reading = Option<Option<Foreground>>;

/// A shell with integration (it has sent a C mark) that is not running a command is at its prompt.
/// By definition it runs nothing in the foreground: a GUI program it started, like notepad, is
/// not its foreground, but is still a live child that a chain read would find.
fn at_prompt(ever_executed: bool, command_running: bool) -> bool {
    ever_executed && !command_running
}

/// The reading to apply, or `None` to apply nothing: a reading taken at one command epoch is stale
/// at another, because a C, D or A mark came while it was being made.
fn fresh(taken_at: u64, now: u64, reading: Reading) -> Reading {
    if taken_at == now { reading } else { None }
}

/// The panel hand-off gate. A command line alone must not move focus: `claude --version` names an
/// agent and ends a second later. The hand-off waits for the same panel tab, at the same command
/// epoch, on two readings at least `CONFIRM` apart, so the command was still running a tick later
/// (another session's C mark can wake the watcher twice within that).
/// `pending` is the first sighting. The agent need not be named by its program: an npm-installed
/// claude runs as node, whose own script names it.
fn seen_twice(pending: &mut Option<(String, u64, Instant)>, tab: &str, epoch: u64, now: Instant) -> bool {
    match pending {
        Some((t, e, first)) if t == tab && *e == epoch => {
            if now.duration_since(*first) < CONFIRM {
                return false;
            }
            *pending = None;
            true
        }
        _ => {
            *pending = Some((tab.to_string(), epoch, now));
            false
        }
    }
}

/// What the shell itself started, by the process chain (outermost first) alone: its first program, nothing when the chain
/// is empty, and unread when it couldn't be read. Whatever the typed line says, it is never taken for what runs.
fn started_of(chain: Option<&[String]>) -> Started {
    match chain {
        None => Started::Unread,
        Some(chain) => chain
            .first()
            .map_or(Started::Nothing, |first| Started::Program(first.clone())),
    }
}

/// What one read of a session's processes says.
struct Read {
    reading: Reading,
    /// What the processes say the command is; `None` when they could not be read, so the watch stays as it was.
    watch: Option<Watch>,
    ssh: SshReading,
    /// What the shell itself started (`started_of`).
    started: Started,
    /// The process of the harness in front, if one is, and when it can have reported its status first (`reports_from`).
    reports_from: Option<ReportsFrom>,
}

/// Reads the session's process chain, the deepest process's arguments, a runtime's where it may run the agent, an `ssh`'s
/// (`is_ssh` names its program) or a `wsl`'s where it may run one, and the reported command line. `at_prompt`: the
/// shell's marks put it at its prompt. Blocking.
fn read(agents: &Agents, session: &Session, is_ssh: &dyn Fn(&str) -> bool, at_prompt: bool) -> Read {
    // Each process's start is read with the chain, once: a second read could meet a reused pid.
    let timed = session.foreground_chain_started();
    let pids: Option<Vec<(u32, String)>> = timed
        .as_ref()
        .map(|c| c.iter().map(|(pid, name, _)| (*pid, name.clone())).collect());
    let chain: Option<Vec<String>> = pids.as_ref().map(|c| c.iter().map(|(_, name)| name.clone()).collect());
    let deepest = pids.as_ref().and_then(|c| c.len().checked_sub(1));
    let argv = pids
        .as_ref()
        .and_then(|c| c.last())
        .and_then(|(pid, _)| process_argv(*pid));
    // A process's own words, read once whoever asks: the deepest process's are read already, for the watch.
    let mut words: std::collections::HashMap<usize, Option<Vec<String>>> = std::collections::HashMap::new();
    let mut argv_at = |at: usize| {
        if Some(at) == deepest {
            return argv.clone();
        }
        words
            .entry(at)
            .or_insert_with(|| pids.as_ref()?.get(at).and_then(|(pid, _)| process_argv(*pid)))
            .clone()
    };
    // A standalone or npm Qwen Code, an npm Claude Code or another npm agent runs as `node`, `bun` or `deno`, which name no
    // agent: the script or package it runs, in that process's own words, does.
    // A program's file, read only for a name an install folder tells apart (`agent`), and past Git Bash's own start.
    let file_at = |at: usize| pids.as_ref()?.get(at).and_then(|(pid, _)| image_path(*pid));
    let gone_at = |at: usize| {
        pids.as_ref()
            .and_then(|c| c.get(at))
            .is_some_and(|(pid, _)| process_gone(*pid))
    };
    let root = session.pid();
    // The shell's own start is no program in front of it, at its prompt (#538) or while a command runs (#542), when Git
    // Bash's own tools are none either: a WSL tab's Linux program is not in the chain, one of those tools is there for a
    // moment, or as long as it runs where the shell `exec`s it, and is left out, and bash reports no command line. So
    // nothing names that command. Its marks still say it runs.
    let runs = command_runs(session.shell_state(), session.command_running());
    let shell = root.and_then(image_path);
    let reading = foreground_past_own_start(
        agents,
        shell.as_deref(),
        runs,
        chain.as_deref(),
        session.command_line(),
        &mut argv_at,
        Files {
            at: &file_at,
            gone: &gone_at,
            on_git_runtime: &on_git_runtime,
        },
    );
    // The tab's own program is on its console by definition; any other is asked.
    let on_tabs = |pid: u32| match root {
        Some(root) if root != pid => on_tabs_console(crate::pty::same_console(root, pid), at_prompt),
        _ => true,
    };
    // A harness in front is the tab's, whatever it runs: its `ssh` is not the tab's.
    let ssh = match (&pids, &reading) {
        (None, _) => SshReading::Unreadable,
        (Some(_), Some(Some(Foreground { agent: Some(_), .. }))) => SshReading::Absent,
        (Some(pids), _) => first_ssh(&with_root(root, pids), is_ssh, &on_tabs, |at| match root {
            Some(root) if at == 0 => process_argv(root),
            Some(_) => argv_at(at - 1),
            None => argv_at(at),
        })
        .map_or(SshReading::Absent, |process| {
            // The tab's own program (a profile's `ssh`) isn't in the chain: its pid stays its own while the tab runs.
            let started = match timed.iter().flatten().find(|(pid, _, _)| *pid == process.pid) {
                Some((_, _, started)) => *started,
                None if Some(process.pid) == root => crate::pty::started_at(process.pid),
                None => None,
            };
            let (now, at) = (SystemTime::now(), Instant::now());
            let started = started.and_then(|started| start_instant(started, now, at));
            SshReading::Found(FoundSsh { process, started })
        }),
    };
    let watch = watch_in_front(&reading, runs, argv.as_deref(), chain.as_deref());
    // From the whole chain, the shell's own start included, on purpose: which hooks may name the row's harness is judged
    // by it (`Started`), and a WSL shell's `wsl` is what lets a hook name one there.
    let started = started_of(chain.as_deref());
    // The process that names the harness: what it or a program below it reports comes after its own start, not only after
    // the shell in between's (`cmd`, in which the person printed a file and then typed `codex`).
    let reports_from = match (&reading, &timed) {
        (Some(Some(Foreground { agent: Some(_), .. })), Some(timed)) => {
            agent_place(agents, chain.as_deref().unwrap_or(&[]), &mut argv_at, file_at)
                .and_then(|(at, _)| timed.get(at))
                .map(reports_from)
        }
        _ => None,
    };
    Read {
        reading,
        watch,
        ssh,
        started,
        reports_from,
    }
}

/// The harness in front of the session's shell now, named from one read of its process chain for the typing check
/// (`in_front_for_typing`): `Some(None)` none, `None` the chain couldn't be read. The default `ForegroundReader`, which
/// a write to a shell tab is judged by right before it is made (#464). Unlike a pass, it reads at the shell's prompt
/// too: a prompt mark may lag the program the person just started, and a harness found there only costs a refusal.
/// Blocking.
pub(super) fn harness_in_front_now(agents: &Agents, session: &Session) -> Option<Option<String>> {
    let pids = session.foreground_chain_pids()?;
    let chain: Vec<String> = pids.iter().map(|(_, name)| name.clone()).collect();
    Some(in_front_for_typing(
        agents,
        &chain,
        |at| pids.get(at).and_then(|(pid, _)| process_argv(*pid)),
        |at| pids.get(at).and_then(|(pid, _)| image_path(*pid)),
    ))
}

/// The harness the chain (outermost first) runs, as the typing check judges it (`agent_in_for_typing`): as `read` names
/// one, but an `agent` no install folder placed is `recognised::unplaced`'s id, which the delivery seam copies to (#509).
fn in_front_for_typing(
    agents: &Agents,
    chain: &[String],
    argv: impl FnMut(usize) -> Option<Vec<String>>,
    file: impl FnMut(usize) -> Option<PathBuf>,
) -> Option<String> {
    agent_in_for_typing(agents, chain, argv, file)
}

/// Whether a process the reading found runs on the tab's own console: `same`, whether it shares the tab's shell's
/// console (`pty::same_console`). Where that can't be told, only while a command runs (`at_prompt` false): at the
/// prompt a child is not the foreground, and one in another window would take the tab over.
fn on_tabs_console(same: Option<bool>, at_prompt: bool) -> bool {
    same.unwrap_or(!at_prompt)
}

/// The chain `first_ssh` reads: the tab's own program (`root`, named by its program file) first, then the chain in front
/// of it. A profile whose command is `ssh me@box` runs `ssh` as the tab's own program, and that tab is an SSH tab like
/// one whose shell runs it. Only the `ssh` check reads the root: the foreground and its harness are what runs in front.
fn with_root(root: Option<u32>, chain: &[(u32, String)]) -> Vec<(u32, String)> {
    let root = root.map(|pid| {
        let name = image_path(pid).map(|path| crate::profiles::detect::program_name(&path.to_string_lossy()));
        (pid, name.unwrap_or_default())
    });
    root.into_iter().chain(chain.iter().cloned()).collect()
}

/// The watch for what the foreground processes run: the deepest process's words when they could be read, else the
/// chain's names as a command line. `None` when nothing was read.
fn watch_of_reading(argv: Option<&[String]>, chain: Option<&[String]>) -> Option<Watch> {
    match argv {
        Some(argv) if !argv.is_empty() => Some(watch_for_argv(argv)),
        _ => {
            let chain = chain.filter(|c| !c.is_empty())?;
            Some(watch_for(&chain.join(" ")))
        }
    }
}

/// The watch a reading of `chain` gives, whose deepest process has the words `argv`. Nothing in front of the shell takes
/// a watch set by an earlier reading. While a command `runs`, that is an empty chain alone: a tool of the shell's own
/// that the row leaves unnamed (`own_tools_len`) may still print secrets, so its words count here (#542).
fn watch_in_front(reading: &Reading, runs: bool, argv: Option<&[String]>, chain: Option<&[String]>) -> Option<Watch> {
    match (reading, chain) {
        (Some(None), Some(chain)) if !runs || chain.is_empty() => Some(Watch::default()),
        _ => watch_of_reading(argv, chain),
    }
}

/// How `foreground_past_own_start` reads the program files of a chain, each process by its place.
struct Files<'a> {
    /// The program file, `None` where it can't be read.
    at: &'a dyn Fn(usize) -> Option<PathBuf>,
    /// Whether the process has ended, asked where its file couldn't be read.
    gone: &'a dyn Fn(usize) -> bool,
    /// `pty::on_git_runtime`.
    on_git_runtime: &'a dyn Fn(&Path) -> bool,
}

/// `foreground_of`, past the shell's own start (`own_start_len`), where the shell runs the program file `shell`, and,
/// while a command `runs`, past what Git Bash starts of its own under it (`own_tools_len`). Where nothing else is in
/// front, the shell's reported line names the program, if it reports one (bash doesn't): `Some(None)` where nothing
/// does, though a command runs. Its marks say so, and the row reads them (#542).
fn foreground_past_own_start(
    agents: &Agents,
    shell: Option<&Path>,
    runs: bool,
    chain: Option<&[String]>,
    command_line: Option<String>,
    mut argv: impl FnMut(usize) -> Option<Vec<String>>,
    files: Files,
) -> Reading {
    let own = match (shell, chain) {
        (Some(shell), Some(chain)) => {
            let start = own_start_len(shell, chain, files.at, &mut argv);
            let tools = if runs {
                own_tools_len(shell, start, chain.len(), files.at, files.gone, files.on_git_runtime)
            } else {
                0
            };
            start + tools
        }
        _ => 0,
    };
    let reading = foreground_of(
        agents,
        chain.map(|chain| &chain[own..]),
        command_line,
        |at| argv(at + own),
        |at| (files.at)(at + own),
    );
    // In a command the chain was read, so a line that names nothing leaves the row unnamed, not unread: what the shell
    // started, which the hooks are judged by, is applied with the reading.
    let only_own = runs && own > 0 && chain.is_some_and(|chain| own == chain.len());
    if only_own { reading.or(Some(None)) } else { reading }
}

/// What the chain (outermost first) and the reported command line say the shell is running. Only the chain's processes
/// name an agent (`agent_in_files`, with `argv` reading a process's own words and `file` its program file, which names
/// Grok Build's or Cursor CLI's `agent` by where it is installed); the command line only names the program
/// while no process could be read, and it is shown with it. `Some(None)`: nothing. `None`: something runs but it cannot
/// be named.
fn foreground_of(
    agents: &Agents,
    chain: Option<&[String]>,
    command_line: Option<String>,
    argv: impl FnMut(usize) -> Option<Vec<String>>,
    file: impl FnMut(usize) -> Option<PathBuf>,
) -> Option<Option<Foreground>> {
    let chain = chain.unwrap_or(&[]);
    if chain.is_empty() && command_line.is_none() {
        return Some(None);
    }
    let program = match chain.last() {
        Some(last) => last.clone(),
        None => program_of(command_line.as_deref()?)?,
    };
    let agent = agent_in_files(agents, chain, argv, file);
    Some(Some(Foreground {
        program,
        command_line,
        agent,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(program: &str) -> Foreground {
        Foreground {
            program: program.into(),
            command_line: None,
            agent: None,
        }
    }

    #[test]
    fn a_shell_at_its_prompt_has_no_foreground_and_is_not_read() {
        assert!(at_prompt(true, false));
        assert!(!at_prompt(true, true));
        // No integration: no C mark yet, so the chain is the only source.
        assert!(!at_prompt(false, false));
        assert_eq!(look(true, false, false), Look::Nothing);
        assert_eq!(look(false, false, false), Look::Whole);
    }

    /// A process's start (a wall-clock time, as Windows keeps it) is placed on the monotonic clock once, at the reading,
    /// by how long ago it was: the reports it is compared with carry the monotonic clock, so a clock change between a
    /// report and the reading doesn't reorder them. A start after the reading's own wall-clock time (the clock was set
    /// back since) can't be placed.
    #[test]
    fn a_process_start_is_placed_on_the_monotonic_clock_at_the_reading() {
        let (now, at) = (SystemTime::now(), Instant::now());
        let two = Duration::from_secs(2);
        assert_eq!(start_instant(now - two, now, at), at.checked_sub(two));
        assert_eq!(start_instant(now, now, at), Some(at));
        assert_eq!(start_instant(now + two, now, at), None);
    }

    /// A harness whose start can't be told (the clock was set back since, or the platform keeps none) can't have what came
    /// before the reading taken for its own.
    #[test]
    fn a_harness_with_no_known_start_reports_from_the_reading_on() {
        let before = Instant::now();
        for started in [None, Some(SystemTime::now() + Duration::from_secs(60))] {
            let (pid, since) = reports_from(&(7, "codex".into(), started));
            assert_eq!(pid, 7);
            assert!(since >= before && since <= Instant::now());
        }
        let (_, since) = reports_from(&(7, "codex".into(), Some(SystemTime::now() - Duration::from_secs(2))));
        assert!(since < before);
    }

    /// A reading that looked at the processes settles the check for its epoch, one that couldn't read them too (an
    /// elevated tab's): the held reports are placed by it, so the row isn't read again every second until a mark comes.
    #[test]
    fn a_reading_that_could_not_read_the_processes_settles_the_check() {
        assert!(settles_check(&SshReading::Unreadable));
        assert!(settles_check(&SshReading::Absent));
        assert!(!settles_check(&SshReading::NotRead));
    }

    /// An `ssh` whose console can't be told counts as the tab's only while a command runs: at the prompt a child is not
    /// the foreground, so one that may be in another window is not taken.
    #[test]
    fn an_ssh_whose_console_cannot_be_told_is_not_the_tabs_at_the_prompt() {
        assert!(on_tabs_console(Some(true), true));
        assert!(!on_tabs_console(Some(false), false));
        assert!(on_tabs_console(None, false));
        assert!(!on_tabs_console(None, true));
    }

    /// The rule's truth table (#434; the Windows rows of the second review's section 6.2). Each case gives the marks the
    /// tab's output carries, which the tab's own scanner folds into the shell's state, and whether an interactive `ssh` is
    /// alive in the tab's chain (`first_ssh`: the newest child at each level, a remote shell only).
    #[test]
    fn the_rule_follows_the_attested_state_and_a_live_interactive_ssh() {
        const N: &str = "0123456789abcdef0123456789abcdef";
        let a = format!("\x1b]633;A;{N}\x07");
        let c = format!("\x1b]633;C;{N}\x07");
        let d = format!("\x1b]633;D;0;{N}\x07");
        // What a remote shell, a server or a nested shell prints: plain marks, VS Code's, a guessed nonce.
        let remote = "\x1b]133;D;0\x07\x1b]133;A\x07\x1b]633;A\x07\x1b]633;A;deadbeef\x07\x1b]633;D;0;deadbeef\x07";
        let first = format!("{d}{a}");
        let cases: [(&str, String, bool, bool); 21] = [
            // Review finding 2: a shell that never sends an attested C (pwsh without PSReadLine, bash whose DEBUG trap is
            // someone else's) stays at its attested prompt while a program runs, so that prompt is never trusted.
            (
                "Prompt, no C ever, ssh alive",
                format!("{first}{d}{a}{remote}"),
                true,
                true,
            ),
            ("Prompt, no C ever, nothing alive", first.clone(), false, false),
            ("ssh box", format!("{first}{c}"), true, true),
            (
                "a remote prompt, MOTD or theme marks",
                format!("{first}{c}{remote}"),
                true,
                true,
            ),
            (
                "ssh localhost, or into WSL from pwsh",
                format!("{first}{c}{remote}"),
                true,
                true,
            ),
            (
                "ssh box & (MSYS ssh in Git Bash)",
                format!("{first}{c}{d}{a}"),
                true,
                false,
            ),
            (
                "System32 ssh.exe & in Git Bash",
                format!("{first}{c}{d}{a}{remote}"),
                true,
                false,
            ),
            (
                "Start-Process -NoNewWindow ssh",
                format!("{first}{c}{d}{a}"),
                true,
                false,
            ),
            (
                "ssh box & in PowerShell 7 (a job)",
                format!("{first}{c}{d}{a}"),
                true,
                false,
            ),
            ("~^Z then bg", format!("{first}{c}{d}{a}{c}{d}{a}"), true, false),
            ("fg", format!("{first}{c}{d}{a}{c}"), true, true),
            (
                "ssh box &, then a builtin loop, wait, read or fg %1 (known limit)",
                format!("{first}{c}{d}{a}{c}"),
                true,
                true,
            ),
            (
                "ssh box &, then vim (the newest child)",
                format!("{first}{c}{d}{a}{c}"),
                false,
                false,
            ),
            (
                "ssh -f box -N -L (not a remote shell)",
                format!("{first}{c}"),
                false,
                false,
            ),
            (
                "git pull, scp, sftp (not a remote shell)",
                format!("{first}{c}"),
                false,
                false,
            ),
            (
                "Enter-PSSession -HostName (ssh -s powershell)",
                format!("{first}{c}"),
                false,
                false,
            ),
            (
                "a nested bash, docker exec, wsl typed in pwsh",
                format!("{first}{c}{remote}"),
                false,
                false,
            ),
            (
                "a nested shell with export PS1, then ssh in it",
                format!("{first}{c}{remote}"),
                true,
                true,
            ),
            ("the rc execs another shell", c.clone(), false, false),
            ("before the first prompt, an ssh", String::new(), true, true),
            ("before the first prompt, nothing", String::new(), false, false),
        ];
        for (case, marks, alive, in_front) in cases {
            let mut scanner = crate::pty::osc133::Osc133Scanner::with_nonce(Some(N.into()));
            scanner.scan(marks.as_bytes());
            let (shell, ran) = (scanner.state(), scanner.ran());
            assert_eq!(
                ssh_in_front(shell, ran, alive),
                in_front,
                "{case}: {shell:?}, ran {ran}"
            );
            // At a trusted prompt nothing is read, so nothing can be found; elsewhere the chain is read whole.
            let read = look_attested(shell, ran) == Look::Whole;
            assert_eq!(read, !(shell == ShellState::Prompt && ran), "{case}");
            assert!(read || !in_front, "{case}");
        }
        for ran in [false, true] {
            assert_eq!(look_attested(ShellState::Unknown, ran), Look::Whole);
            assert_eq!(look_attested(ShellState::Run, ran), Look::Whole);
        }
        assert_eq!(look_attested(ShellState::Prompt, false), Look::Whole);
        assert_eq!(look_attested(ShellState::Prompt, true), Look::Nothing);
    }

    /// A row showing an `ssh` is read whole at its prompt: the remote shell's prompt marks put it there.
    #[test]
    fn a_row_showing_an_ssh_is_read_whole_at_its_prompt() {
        assert_eq!(look(true, true, false), Look::Whole);
        assert_eq!(look(true, true, true), Look::Whole);
    }

    /// A PowerShell tab runs `ssh box`: its C mark wakes the watcher before `ssh.exe` exists, and the remote shell's own
    /// prompt marks then put the row at its prompt. Those marks moved the epoch, so the row is read once more, for an
    /// `ssh` only, and found; a local command's end is read once and then left alone. A held report keeps it read.
    #[test]
    fn a_prompt_mark_after_the_last_reading_has_the_row_read_for_an_ssh() {
        let none = SshWatch::default();
        // C mark (epoch 1): read whole, no `ssh` yet.
        assert_eq!(look(false, false, check_ssh(none, None, 1)), Look::Whole);
        // The remote shell's D and A marks (epoch 3) come before the next reading.
        let check = check_ssh(none, Some(1), 3);
        assert!(check);
        assert_eq!(look(true, false, check), Look::ForSsh);
        // Read at epoch 3: nothing more until another mark.
        assert!(!check_ssh(none, Some(3), 3));
        assert_eq!(look(true, false, false), Look::Nothing);
        // A report waiting for a reading.
        let holds = SshWatch { holds: true, ..none };
        assert!(check_ssh(holds, Some(3), 3));
    }

    #[test]
    fn the_panel_hand_off_needs_the_same_tab_and_epoch_twice_in_a_row() {
        let t0 = Instant::now();
        let later = |n: u64| t0 + Duration::from_secs(n);
        let mut pending = None;
        assert!(
            !seen_twice(&mut pending, "t1", 3, later(0)),
            "the first sighting must not hand off"
        );
        assert!(seen_twice(&mut pending, "t1", 3, later(1)));
        // A changed epoch (a new command) starts over, and so does another tab.
        let mut pending = None;
        assert!(!seen_twice(&mut pending, "t1", 3, later(0)));
        assert!(!seen_twice(&mut pending, "t1", 4, later(1)));
        assert!(seen_twice(&mut pending, "t1", 4, later(2)));
        let mut pending = None;
        assert!(!seen_twice(&mut pending, "t1", 4, later(0)));
        assert!(!seen_twice(&mut pending, "t2", 4, later(1)));
        assert!(seen_twice(&mut pending, "t2", 4, later(2)));
    }

    #[test]
    fn a_second_sighting_soon_after_the_first_does_not_hand_off() {
        // Another session's C mark can wake the watcher twice within a second.
        let t0 = Instant::now();
        let mut pending = None;
        assert!(!seen_twice(&mut pending, "t1", 3, t0));
        assert!(!seen_twice(&mut pending, "t1", 3, t0 + Duration::from_millis(100)));
        assert!(seen_twice(&mut pending, "t1", 3, t0 + Duration::from_millis(1000)));
    }

    #[test]
    fn a_reading_that_lost_a_race_with_a_mark_is_dropped() {
        let late = Some(Some(shown("git")));
        assert_eq!(fresh(4, 5, late.clone()), None);
        assert_eq!(fresh(4, 5, Some(None)), None);
        assert_eq!(fresh(4, 4, late.clone()), late);
    }

    fn names(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    /// No process's own words were read.
    fn unread(_: usize) -> Option<Vec<String>> {
        None
    }

    /// No process's program file was read.
    fn no_file(_: usize) -> Option<PathBuf> {
        None
    }

    #[test]
    fn nothing_running_is_no_foreground() {
        assert_eq!(
            foreground_of(&Agents::shipped(), None, None, unread, no_file),
            Some(None)
        );
        assert_eq!(
            foreground_of(&Agents::shipped(), Some(&[][..]), None, unread, no_file),
            Some(None)
        );
    }

    /// An empty stand-in named `agent.exe`, never run (SCOPE.md), at `relative` under `root`.
    fn stand_in(root: &std::path::Path, relative: &str) -> PathBuf {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        path
    }

    /// #509: Grok Build's or Cursor CLI's `agent.exe` in front of a shell is named by where it is installed, from the
    /// program file read for that process alone. An `agent.exe` anywhere else, or one whose file can't be read, is no
    /// harness's; and a program named by its name alone (`grok`) has no file read.
    #[test]
    fn an_agent_program_in_front_is_named_by_its_install_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let grok = stand_in(tmp.path(), r"Users\u\.grok\bin\agent.exe");
        let cursor = stand_in(tmp.path(), r"Users\u\AppData\Local\cursor-agent\agent.exe");
        let other = stand_in(tmp.path(), r"tools\agent.exe");
        let cases: [(&[&str], Option<&PathBuf>, Option<&str>); 6] = [
            (&["agent"], Some(&grok), Some("grok")),
            (&["cmd", "agent"], Some(&cursor), Some("cursor")),
            (&["agent", "node"], Some(&cursor), Some("cursor")),
            (&["agent"], Some(&other), None),
            (&["agent"], None, None),
            (&["grok"], Some(&cursor), Some("grok")),
        ];
        for (chain, file, agent) in cases {
            let mut read = Vec::new();
            let image = |at: usize| {
                read.push(at);
                file.cloned()
            };
            let fg = foreground_of(&Agents::shipped(), Some(&names(chain)), None, unread, image)
                .unwrap()
                .unwrap();
            assert_eq!(fg.agent.as_deref(), agent, "{chain:?} {file:?}");
            let agents_at: Vec<usize> = (0..chain.len()).filter(|at| chain[*at] == "agent").collect();
            assert!(read.iter().all(|at| agents_at.contains(at)), "{chain:?} read {read:?}");
        }
    }

    /// #509, the lead's ruling: the typing check refuses every `agent` no install folder placed, since it may be Grok
    /// Build's or Cursor CLI's: one whose file can't be read, one from an unknown folder, one under a short (8.3) name or
    /// nested in `.grok\bin`, and one an own agent's `exe_names` claim. The outermost process decides, as for naming: an
    /// `agent` below Claude Code is its tool's child. The row's naming stays as it was (the test above).
    #[test]
    fn the_typing_check_refuses_every_agent_no_install_folder_placed() {
        let tmp = tempfile::tempdir().unwrap();
        let grok = stand_in(tmp.path(), r"Users\u\.grok\bin\agent.exe");
        let cursor = stand_in(tmp.path(), r"Users\u\AppData\Local\cursor-agent\agent.exe");
        let other = stand_in(tmp.path(), r"tools\agent.exe");
        let short = stand_in(tmp.path(), r"Users\u\GROK~1\bin\agent.exe");
        let nested = stand_in(tmp.path(), r"Users\u\.grok\bin\x\agent.exe");
        let unplaced = crate::agents::recognised::unplaced("agent");
        let mut mine = Agents::shipped().manifest("aider").unwrap().clone();
        (mine.id, mine.name, mine.mark) = ("mine".into(), "Mine".into(), "generic".into());
        (mine.commands, mine.exe_names) = (vec!["agent".into()], vec!["agent".into()]);
        let with_mine = Agents::with_own(vec![mine]);
        /// The agents, the chain, the program file each process reads as, and the harness the typing check finds.
        type Case<'a> = (&'a Agents, &'a [&'a str], Option<&'a PathBuf>, Option<&'a str>);
        let cases: [Case; 12] = [
            (&with_mine, &["agent"], None, Some(&unplaced)),
            (&with_mine, &["agent"], Some(&other), Some(&unplaced)),
            (&with_mine, &["agent"], Some(&short), Some(&unplaced)),
            (&with_mine, &["agent"], Some(&nested), Some(&unplaced)),
            (&with_mine, &["cmd", "agent", "node"], None, Some(&unplaced)),
            (&with_mine, &["agent"], Some(&grok), Some("grok")),
            (&with_mine, &["agent"], Some(&cursor), Some("cursor")),
            (&with_mine, &["claude", "agent"], Some(&other), Some("claude")),
            (&with_mine, &["grok"], None, Some("grok")),
            (&with_mine, &["pwsh", "git"], None, None),
            (&with_mine, &[], None, None),
            (&with_mine, &["mine-tool"], None, None),
        ];
        for (agents, chain, file, harness) in cases {
            let found = in_front_for_typing(agents, &names(chain), unread, |_| file.cloned());
            assert_eq!(found.as_deref(), harness, "{chain:?} {file:?}");
        }
    }

    /// An own agent whose `exe_names` hold `agent` keeps an `agent` found anywhere but an install folder, as before; Grok
    /// Build's and Cursor CLI's are theirs, whatever an own agent claims.
    #[test]
    fn an_install_folder_names_an_agent_program_before_an_own_agent_does() {
        let tmp = tempfile::tempdir().unwrap();
        let grok = stand_in(tmp.path(), r"Users\u\.grok\bin\agent.exe");
        let other = stand_in(tmp.path(), r"tools\agent.exe");
        let mut mine = Agents::shipped().manifest("aider").unwrap().clone();
        (mine.id, mine.name, mine.mark) = ("mine".into(), "Mine".into(), "generic".into());
        (mine.commands, mine.exe_names) = (vec!["agent".into()], vec!["agent".into()]);
        let agents = Agents::with_own(vec![mine]);
        for (file, agent) in [(&grok, "grok"), (&other, "mine")] {
            let fg = foreground_of(&agents, Some(&names(&["agent"])), None, unread, |_| Some(file.clone()))
                .unwrap()
                .unwrap();
            assert_eq!(fg.agent.as_deref(), Some(agent), "{file:?}");
        }
    }

    #[test]
    fn the_deepest_process_is_the_program() {
        let chain = names(&["pnpm", "node"]);
        let fg = foreground_of(
            &Agents::shipped(),
            Some(chain.as_slice()),
            Some("pnpm dev".into()),
            unread,
            no_file,
        )
        .unwrap()
        .unwrap();
        assert_eq!(fg.program, "node");
        assert_eq!(fg.command_line.as_deref(), Some("pnpm dev"));
        assert_eq!(fg.agent, None);
    }

    /// A harness bun or deno runs is named by the script or package in that runtime's own words, wherever in the chain the
    /// runtime is: what the shell started, or below a shim or a script runner. Bun running anything else names nothing.
    #[test]
    fn a_harness_run_by_bun_or_deno_is_named_at_any_depth() {
        let copilot = r"C:\w\node_modules\@github\copilot\index.js";
        let cases: [(&[&str], Vec<String>, Option<&str>); 6] = [
            (&["bunx"], vec!["bunx --bun @openai/codex@latest".into()], Some("codex")),
            (
                &["harness-shim", "bun"],
                vec!["harness-shim".into(), format!(r#"bun "{copilot}""#)],
                Some("copilot"),
            ),
            (
                &["cmd", "deno"],
                vec!["cmd /c harness.cmd".into(), "deno run -A npm:@openai/codex".into()],
                Some("codex"),
            ),
            (
                &["bun", "harness-bin", "node"],
                vec![
                    "bun run serve".into(),
                    "harness-bin".into(),
                    format!(r#"node "{copilot}""#),
                ],
                Some("copilot"),
            ),
            (&["bun"], vec!["bun run dev".into()], None),
            (&["deno"], vec!["deno task dev".into()], None),
        ];
        for (chain, lines, agent) in cases {
            let argv = |at: usize| {
                lines
                    .get(at)
                    .map(|l| l.split(' ').map(|w| w.trim_matches('"').to_string()).collect())
            };
            let fg = foreground_of(
                &Agents::shipped(),
                Some(&names(chain)),
                Some("typed".into()),
                argv,
                no_file,
            )
            .unwrap()
            .unwrap();
            assert_eq!(fg.agent.as_deref(), agent, "{chain:?}");
            assert_eq!(fg.program, *chain.last().unwrap(), "{chain:?}");
        }
    }

    /// The reported command line is text any program can print: with no process read it names the program shown, never
    /// an agent.
    #[test]
    fn the_command_line_names_the_program_but_no_agent_when_the_chain_is_empty() {
        for (line, program) in [("npx @openai/codex", "@openai/codex"), ("claude", "claude")] {
            for chain in [None, Some(&[][..])] {
                let fg = foreground_of(&Agents::shipped(), chain, Some(line.into()), unread, no_file)
                    .unwrap()
                    .unwrap();
                assert_eq!(fg.program, program);
                assert_eq!(fg.agent, None, "{line}");
            }
        }
    }

    /// What `foreground_past_own_start` names for a chain of program files, outermost first, in a shell that runs `shell`,
    /// with each process's words, `runs` a command or not, whose reported line is `line`. A file that starts with `GONE` is
    /// that of a process that ended before it could be read, and one that starts with `UNREAD` that of one that runs and
    /// can't be opened. On Git's own runtime are `bash.exe` and `sleep.exe`, and no other.
    fn in_front_with(shell: &str, runs: bool, files: &[&str], words: &[&str], line: Option<&str>) -> Reading {
        let chain: Vec<String> = files.iter().map(|f| crate::profiles::detect::program_name(f)).collect();
        let unread = |f: &str| f.starts_with(GONE) || f.starts_with(UNREAD);
        foreground_past_own_start(
            &Agents::shipped(),
            Some(Path::new(shell)),
            runs,
            Some(chain.as_slice()),
            line.map(String::from),
            |at| words.get(at).map(|w| w.split(' ').map(String::from).collect()),
            Files {
                at: &|at| files.get(at).filter(|f| !unread(f)).map(PathBuf::from),
                gone: &|at| files.get(at).is_some_and(|f| f.starts_with(GONE)),
                on_git_runtime: &|file| file.ends_with("bash.exe") || file.ends_with("sleep.exe"),
            },
        )
    }

    /// `in_front_with`, in a shell that reports no line.
    fn in_front(shell: &str, runs: bool, files: &[&str], words: &[&str]) -> Option<Foreground> {
        in_front_with(shell, runs, files, words, None).unwrap()
    }

    /// The program `in_front` names, given the words of the first process alone.
    fn front(shell: &str, runs: bool, files: &[&str], first: &str) -> Option<String> {
        in_front(shell, runs, files, &[first]).map(|f| f.program)
    }

    const GONE: &str = r"gone\";
    const UNREAD: &str = r"unread\";
    const GIT_BASH: &str = r"C:\Program Files\Git\bin\bash.exe";
    const GIT_BASHS_OWN: &str = r"C:\Program Files\Git\usr\bin\bash.exe";
    const WINDOWS_WSL: &str = r"C:\Windows\System32\wsl.exe";
    const INSTALLED_WSL: &str = r"C:\Program Files\WSL\wsl.exe";
    const WSL_HOST: &str = r"C:\Program Files\WSL\wslhost.exe";

    /// #542, the owner's ruling of 2026-12-24: while a command runs, a WSL tab names no program for a Linux one, whose
    /// Windows processes are the shell's own start alone (read on WSL 3.0.5), and names a Windows program or harness.
    #[test]
    fn a_wsl_shell_that_runs_a_linux_command_names_no_program() {
        const CODEX: &str = r"node C:\npm\node_modules\@openai\codex\bin\codex.js";
        for files in [
            &[INSTALLED_WSL, WSL_HOST][..],
            &[INSTALLED_WSL],
            &[r"C:\Windows\System32\lxss\wslhost.exe"],
        ] {
            assert_eq!(front(WINDOWS_WSL, true, files, "wsl.exe"), None, "{files:?}");
        }
        let program = &[INSTALLED_WSL, r"C:\Windows\notepad.exe"];
        assert_eq!(front(WINDOWS_WSL, true, program, "wsl.exe").as_deref(), Some("notepad"));
        let harness = in_front(
            WINDOWS_WSL,
            true,
            &[INSTALLED_WSL, r"C:\tools\node.exe"],
            &["wsl.exe", CODEX],
        );
        assert_eq!(harness.and_then(|f| f.agent).as_deref(), Some("codex"));
    }

    /// #542: while a command runs in Git Bash, its own start is no program, nor is what it starts of its own install
    /// under it: the copy of itself each command begins as, which stays while a subshell or a Windows program runs, and
    /// a tool of its own (`sleep`), which leaves the shell's tree a moment later unless the shell `exec`s it. A Windows
    /// program or a harness past them is named by its own words. So is a Git Bash the person started by its launcher.
    #[test]
    fn a_git_bash_that_runs_its_own_tool_names_no_program() {
        const OWN: &str = GIT_BASHS_OWN;
        const SLEEP: &str = r"C:\Program Files\Git\usr\bin\sleep.exe";
        const CODEX: &str = r"node C:\npm\node_modules\@openai\codex\bin\codex.js";
        const NODE: &str = r"C:\tools\node.exe";
        let (plain, line) = ("bash --init-file stackade.bash -i", "bash -l -c claude;exec");
        for (files, first, program) in [
            (vec![OWN], plain, None),
            (vec![OWN, OWN], plain, None),
            (vec![OWN, OWN, OWN], plain, None),
            (vec![OWN, OWN, SLEEP], plain, None),
            (vec![OWN, SLEEP], plain, None),
            (vec![OWN, GIT_BASH, OWN], line, None),
            (vec![OWN, GIT_BASH, OWN, OWN, SLEEP], line, None),
            (vec![OWN, OWN, r"C:\Windows\notepad.exe"], plain, Some("notepad")),
            (
                vec![OWN, OWN, r"C:\Program Files\Git\mingw64\bin\git.exe"],
                plain,
                Some("git"),
            ),
            // One of the tools under a program that is not the shell's.
            (
                vec![OWN, OWN, r"C:\Program Files\Git\mingw64\bin\git.exe", SLEEP],
                plain,
                Some("sleep"),
            ),
            (vec![OWN, OWN, r"D:\other\usr\bin\sleep.exe"], plain, Some("sleep")),
            (vec![OWN, OWN, GIT_BASH, OWN], plain, Some("bash")),
        ] {
            assert_eq!(
                front(GIT_BASH, true, &files, first).as_deref(),
                program,
                "{files:?}, {first}"
            );
        }
        let harness = in_front(GIT_BASH, true, &[OWN, OWN, NODE], &[plain, plain, CODEX]);
        assert_eq!(harness.and_then(|f| f.agent).as_deref(), Some("codex"));
        // Another shell's own start is not told apart.
        assert_eq!(front(OWN, true, &[OWN], plain).as_deref(), Some("bash"));
        // At the prompt of a shell that sends no Executed mark, only its own start is left out, as before.
        assert_eq!(front(GIT_BASH, false, &[OWN, OWN], plain).as_deref(), Some("bash"));
    }

    /// #542, review round 1: a native Windows program that lies in Git's own `usr\bin` (one the person put there, such as
    /// `make`) keeps its name while it runs, and a harness there its status: only a program on Git's own runtime is left
    /// out, and one whose process can't be read isn't known to be one.
    #[test]
    fn a_native_program_in_git_bashs_own_folder_is_named() {
        const OWN: &str = GIT_BASHS_OWN;
        const NATIVE: &str = r"C:\Program Files\Git\usr\bin\make.exe";
        const SLEEP: &str = r"C:\Program Files\Git\usr\bin\sleep.exe";
        let plain = "bash --init-file stackade.bash -i";
        for (files, program) in [
            (vec![OWN, OWN, NATIVE], "make"),
            (vec![OWN, NATIVE], "make"),
            // What it runs itself is not the shell's, a tool of Git's included.
            (vec![OWN, OWN, NATIVE, SLEEP], "sleep"),
            (vec![OWN, OWN, r"unread\sleep.exe"], "sleep"),
            (vec![OWN, OWN, r"unread\make.exe", SLEEP], "sleep"),
        ] {
            assert_eq!(
                front(GIT_BASH, true, &files, plain).as_deref(),
                Some(program),
                "{files:?}"
            );
        }
        let codex = r"node C:\npm\node_modules\@openai\codex\bin\codex.js";
        let node = r"C:\Program Files\Git\usr\bin\node.exe";
        let harness = in_front(GIT_BASH, true, &[OWN, OWN, node], &[plain, plain, codex]);
        assert_eq!(harness.and_then(|f| f.agent).as_deref(), Some("codex"));
    }

    /// #542, review round 1: a process that ended before its program file could be read, as the shell's copy often does
    /// between the two readings, says nothing and hides nothing: what is past it is judged by itself.
    #[test]
    fn a_process_gone_before_its_file_was_read_is_passed_over() {
        const OWN: &str = GIT_BASHS_OWN;
        const SLEEP: &str = r"C:\Program Files\Git\usr\bin\sleep.exe";
        const GONE_BASH: &str = r"gone\bash.exe";
        let plain = "bash --init-file stackade.bash -i";
        for (files, program) in [
            (vec![OWN, GONE_BASH], None),
            (vec![OWN, GONE_BASH, SLEEP], None),
            (vec![OWN, OWN, GONE_BASH, GONE_BASH, SLEEP], None),
            (vec![OWN, GONE_BASH, r"C:\Windows\notepad.exe"], Some("notepad")),
            (vec![OWN, GONE_BASH, r"unread\node.exe"], Some("node")),
        ] {
            assert_eq!(front(GIT_BASH, true, &files, plain).as_deref(), program, "{files:?}");
        }
    }

    /// #542: a shell that reports its command line still has it shown, with the program it names, where only the shell's
    /// own start is in front. A line that names none says nothing runs that can be named, not that nothing was read.
    #[test]
    fn a_reported_line_names_the_program_past_the_shells_own_start() {
        let read = |line| in_front_with(WINDOWS_WSL, true, &[INSTALLED_WSL, WSL_HOST], &["wsl.exe"], Some(line));
        let shown = read("make all").flatten().unwrap();
        assert_eq!(
            (shown.program.as_str(), shown.command_line.as_deref(), shown.agent),
            ("make", Some("make all"), None)
        );
        assert_eq!(read("&"), Some(None));
    }

    /// #538: a harness is named past the shell's own start by its own words and its own program file, never by those of
    /// the process as many places before it: an npm-installed one runs as `node`, and Grok Build's as `agent`.
    #[test]
    fn a_harness_past_the_shells_own_start_is_named() {
        const BIN: &str = r"C:\Program Files\Git\bin\bash.exe";
        const USR: &str = r"C:\Program Files\Git\usr\bin\bash.exe";
        const NODE: &str = r"C:\tools\node.exe";
        const CODEX: &str = r"node C:\npm\node_modules\@openai\codex\bin\codex.js";
        let (plain, line) = ("bash --init-file stackade.bash -i", "bash -l -c claude;exec");
        for (files, words) in [
            (vec![USR, NODE], vec![plain, CODEX]),
            (vec![USR, BIN, USR, NODE], vec![line, "bash", plain, CODEX]),
        ] {
            let shown = in_front(BIN, false, &files, &words).unwrap();
            assert_eq!(
                (shown.program.as_str(), shown.agent.as_deref()),
                ("node", Some("codex")),
                "{files:?}"
            );
        }
        let tmp = tempfile::tempdir().unwrap();
        let grok = stand_in(tmp.path(), r"Users\u\.grok\bin\agent.exe");
        let shown = in_front(BIN, false, &[USR, grok.to_str().unwrap()], &[plain, "agent"]).unwrap();
        assert_eq!(shown.agent.as_deref(), Some("grok"));
    }

    /// #538: a WSL tab's Windows processes. `C:\Windows\System32\wsl.exe` only starts the installed `wsl.exe` (read on
    /// WSL 3.0.5), which starts a `wslhost.exe` for the shell's Windows programs with every tab. Neither is a program the
    /// shell runs. A Windows program it does run is a later child of the installed `wsl.exe`, and is named. A `wsl.exe`
    /// the person runs from inside, always Windows's own, is one too.
    #[test]
    fn a_wsl_shell_at_its_prompt_has_no_foreground() {
        const WINDOWS: &str = r"C:\Windows\System32\wsl.exe";
        const INSTALLED: &str = r"C:\Program Files\WSL\wsl.exe";
        const HOST: &str = r"C:\Program Files\WSL\wslhost.exe";
        const INBOX_HOST: &str = r"C:\Windows\System32\lxss\wslhost.exe";
        const PROGRAM: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
        for (shell, files, program) in [
            (WINDOWS, vec![INSTALLED, HOST], None),
            (WINDOWS, vec![INSTALLED], None),
            (r"c:\windows\system32\WSL.EXE", vec![INSTALLED, HOST], None),
            (INSTALLED, vec![HOST], None),
            (WINDOWS, vec![INBOX_HOST], None),
            (WINDOWS, vec![INSTALLED, PROGRAM], Some("powershell")),
            (INSTALLED, vec![PROGRAM], Some("powershell")),
            (INSTALLED, vec![WINDOWS], Some("wsl")),
            (WINDOWS, vec![INSTALLED, WINDOWS], Some("wsl")),
            // Another shell that runs `wsl`: what it started, shown as before.
            (PROGRAM, vec![WINDOWS, INSTALLED, HOST], Some("wslhost")),
        ] {
            assert_eq!(
                front(shell, false, &files, "wsl.exe").as_deref(),
                program,
                "{shell}: {files:?}"
            );
        }
    }

    /// #538: which of the `bash`s under Git Bash's launcher are its own start, by place, folder and words, never by name.
    /// Every other one, and every program, is named.
    #[test]
    fn git_bashs_own_start_is_no_foreground_and_another_bash_is() {
        const BIN: &str = r"C:\Program Files\Git\bin\bash.exe";
        const USR: &str = r"C:\Program Files\Git\usr\bin\bash.exe";
        const OTHER: &str = r"D:\other\Git\usr\bin\bash.exe";
        const PROGRAM: &str = r"C:\tools\vim.exe";
        let (plain, line) = ("bash --init-file stackade.bash -i", "bash -l -c claude;exec");
        for (shell, files, first, program) in [
            (BIN, vec![USR], plain, None),
            (BIN, vec![USR, PROGRAM], plain, Some("vim")),
            // A Git Bash the person started in a plain tab, and one started in the shell a harness left.
            (BIN, vec![USR, BIN, USR], plain, Some("bash")),
            (BIN, vec![USR, BIN, USR], line, None),
            (BIN, vec![USR, BIN], line, None),
            (BIN, vec![USR, BIN, USR, PROGRAM], line, Some("vim")),
            (BIN, vec![USR, BIN, USR, BIN, USR], line, Some("bash")),
            (BIN, vec![USR, PROGRAM], line, Some("vim")),
            // Another install's, and a bash that isn't Git Bash's launcher.
            (BIN, vec![OTHER], plain, Some("bash")),
            (BIN, vec![USR, OTHER], line, Some("bash")),
            (USR, vec![USR], plain, Some("bash")),
        ] {
            assert_eq!(
                front(shell, false, &files, first).as_deref(),
                program,
                "{files:?}, {first}"
            );
        }
    }

    /// #538: a shell that sends no Executed mark never counts as running a command, so its own start is left out while a
    /// program runs in it too (#478's shell). Plain marks count only where the shell attests none.
    #[test]
    fn only_a_shells_own_marks_say_a_command_runs() {
        assert!(command_runs(Some(ShellState::Run), false));
        assert!(!command_runs(Some(ShellState::Prompt), true));
        assert!(!command_runs(Some(ShellState::Unknown), true));
        assert!(command_runs(None, true));
        assert!(!command_runs(None, false));
    }

    /// What the shell started is the chain's first program, whatever runs below it; a chain that couldn't be read is
    /// unread, though the typed line still names the program the row shows.
    #[test]
    fn what_the_shell_started_comes_from_the_chain_alone() {
        let chain = names(&["wsl.exe", "wslhost.exe"]);
        assert_eq!(started_of(Some(chain.as_slice())), Started::Program("wsl.exe".into()));
        assert_eq!(started_of(Some(&[][..])), Started::Nothing);
        assert_eq!(started_of(None), Started::Unread);
        let typed = foreground_of(&Agents::shipped(), None, Some("bun run x".into()), unread, no_file);
        assert_eq!(typed.flatten().map(|f| f.program).as_deref(), Some("bun"));
    }

    #[test]
    fn an_agent_anywhere_in_the_chain_names_it() {
        let chain = names(&["node", "codex-win32-x64"]);
        let fg = foreground_of(&Agents::shipped(), Some(chain.as_slice()), None, unread, no_file)
            .unwrap()
            .unwrap();
        assert_eq!(fg.agent.as_deref(), Some("codex"));
        assert_eq!(fg.command_line, None);
    }

    #[test]
    fn another_agent_takes_the_place_of_a_launched_one_that_left_the_foreground() {
        let agents = Agents::shipped();
        // Claude quit in its tab and `grok` was typed: the shell's child is Grok.
        // The chain starts at the shell's child, so `grok` typed after Claude quit is its first program.
        for chain in [names(&["grok"]), names(&["grok", "node"])] {
            assert_eq!(
                displacing_agent(&agents, &chain, "claude", no_file).as_deref(),
                Some("grok"),
                "{chain:?}"
            );
        }
        // Nothing in front, or nothing that is an agent: nobody takes its place.
        assert_eq!(displacing_agent(&agents, &[], "claude", no_file), None);
        assert_eq!(
            displacing_agent(&agents, &names(&["pwsh", "git"]), "claude", no_file),
            None
        );
    }

    /// #509: Grok Build's `agent.exe` typed after Claude Code quit takes its place, and keeps a launched Grok Build's;
    /// an `agent.exe` anywhere else takes nobody's place.
    #[test]
    fn an_agent_program_displaces_by_its_install_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let grok = stand_in(tmp.path(), r"Users\u\.grok\bin\agent.exe");
        let cursor = stand_in(tmp.path(), r"Users\u\AppData\Local\cursor-agent\agent.exe");
        let other = stand_in(tmp.path(), r"tools\agent.exe");
        let agents = Agents::shipped();
        let chain = names(&["agent"]);
        for (launched, file, displacing) in [
            ("claude", &grok, Some("grok")),
            ("claude", &cursor, Some("cursor")),
            ("claude", &other, None),
            ("grok", &grok, None),
            ("grok", &cursor, Some("cursor")),
        ] {
            assert_eq!(
                displacing_agent(&agents, &chain, launched, |_| Some(file.clone())).as_deref(),
                displacing,
                "{launched} {file:?}"
            );
        }
    }

    #[test]
    fn a_launched_agent_in_the_chain_keeps_its_place_whatever_runs_below_it() {
        let agents = Agents::shipped();
        // Claude's Bash tool runs another agent: the deepest agent of the chain is Qwen, but Claude is still there.
        for chain in [
            names(&["claude", "qwen"]),
            names(&["pwsh", "claude", "qwen"]),
            // An npm-installed Claude runs as `node`, which is no agent by name: its Bash tool's `qwen` must not displace it.
            names(&["node", "qwen"]),
            names(&["cmd", "node", "qwen"]),
            names(&["claude", "bash", "grok"]),
            names(&["claude"]),
        ] {
            assert_eq!(displacing_agent(&agents, &chain, "claude", no_file), None, "{chain:?}");
        }
        // The same holds for another launched agent.
        assert_eq!(
            displacing_agent(&agents, &names(&["grok", "claude"]), "grok", no_file),
            None
        );
    }

    #[test]
    fn a_reading_sets_the_secret_and_quiet_watch() {
        // A login is quiet, from the process's arguments.
        let argv = names(&["C:\\Program Files\\Vercel\\vercel.exe", "login"]);
        let watch = watch_of_reading(Some(&argv), Some(&names(&["vercel"]))).unwrap();
        assert!(!watch.secret);
        assert!(watch.quiet_ports, "vercel login is a quiet command");
        // The same reading, but taken before a mark moved the epoch, is dropped whole.
        assert!(fresh(4, 5, Some(Some(shown("vercel")))).is_none());
        // A process whose arguments cannot be read falls back to the chain's names.
        let chain = names(&["vercel", "dev"]);
        let watch = watch_of_reading(None, Some(&chain)).unwrap();
        assert!(!watch.secret && !watch.quiet_ports);
        // A secret command is seen from its arguments.
        let argv = names(&["C:\\Program Files\\GitHub CLI\\gh.exe", "auth", "token"]);
        assert!(watch_of_reading(Some(&argv), None).unwrap().secret);
        // Nothing read, nothing to set.
        assert!(watch_of_reading(None, None).is_none());
        assert!(watch_of_reading(None, Some(&[])).is_none());
    }

    /// #542: a process in front of the shell that the row leaves unnamed while a command runs still says whether that
    /// command prints secrets. With nothing in front, or at the prompt, an earlier reading's watch goes.
    #[test]
    fn an_unnamed_process_of_a_running_command_still_sets_the_watch() {
        let chain = names(&["bash", "bash", "op"]);
        let argv = names(&["op", "read", "op://v/i/f"]);
        let watch = |runs, chain: &[String]| {
            watch_in_front(&Some(None), runs, Some(&argv), Some(chain))
                .unwrap()
                .secret
        };
        assert!(watch(true, &chain));
        assert!(!watch(false, &chain));
        assert!(!watch(true, &[]));
        assert!(watch_in_front(&Some(None), true, None, None).is_none());
    }

    #[test]
    fn a_command_line_that_names_nothing_is_skipped() {
        assert_eq!(
            foreground_of(&Agents::shipped(), None, Some("&".into()), unread, no_file),
            None
        );
    }
}
