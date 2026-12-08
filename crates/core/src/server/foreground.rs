//! The foreground watcher: once a second it reads what each plain shell session is running and
//! puts it in the registry as `SessionInfo.foreground`. It also hands the shell panel's shell to
//! the session list when that shell runs a known agent.
//!
//! A session launched as an agent is read too, for one thing: whether another agent has taken the launched one's place in
//! front (see `displacing_agent`). That is not shown in the row; it decides whose hooks the tab takes.
//!
//! A shell session is looked at only if it was not launched as an agent, is running and not paused, and
//! either has a command running, has never sent a C mark (cmd, and shells without integration), or
//! still shows a program (so a result that lost a race with the D mark is cleared next tick).

use super::AppState;
use super::shell_panel::{PANEL_GENERATION, take_and_adopt};
use crate::agents::manifest::Agents;
use crate::profiles::detect::{agent_in, program_of};
use crate::pty::{Session, image_path, process_argv};
use crate::ssh::{SshProcess, first_ssh};
use crate::watch::{Watch, watch_for, watch_for_argv};
use marshell_protocol::api::Foreground;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// How often a running command is looked at, at most. A command that starts wakes the watcher early.
const POLL: Duration = Duration::from_secs(1);

/// How long an agent in the shell panel must keep running before the panel hands it off. A bit
/// under `POLL`, so the next regular tick confirms it.
const CONFIRM: Duration = Duration::from_millis(900);

/// Which session a reading is for.
enum Target {
    /// A registry row, the generation of the process the reading was taken from, and, while the row shows an `ssh`, the
    /// number of its last directory report before the reading (`Registry::ssh_watch`).
    Row {
        tab: String,
        generation: u64,
        ssh: Option<u64>,
    },
    /// The shell panel's shell, which has no row.
    Panel { tab: String },
}

/// What a reading found of an `ssh` in front of the shell: `Some(None)` none (or a harness in front of it),
/// `Some(Some(_))` the first one with its program file, `None` nothing was read.
type SshReading = Option<Option<(SshProcess, Option<std::path::PathBuf>)>>;

/// Starts the watcher on the current runtime. Does nothing outside one.
pub(super) fn spawn_watcher(state: &AppState) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let wake = state.0.foreground_wake.clone();
    // A weak handle, so this task does not keep a dropped core alive.
    let inner = Arc::downgrade(&state.0);
    runtime.spawn(async move {
        // The panel's agent sighting that has not been confirmed yet. See `seen_twice`.
        let mut pending: Option<(String, u64, Instant)> = None;
        loop {
            tokio::select! {
                _ = tokio::time::sleep(POLL) => {}
                _ = wake.notified() => {}
            }
            let Some(inner) = inner.upgrade() else {
                return;
            };
            tick(&AppState(inner), &mut pending).await;
        }
    });
}

/// Whether this session is worth looking at now.
fn polled(session: &Session, shows_foreground: bool) -> bool {
    !session.has_exited()
        && !session.is_frozen()
        && (session.command_running() || !session.ever_executed() || shows_foreground)
}

/// One pass. The registry and the sessions map are locked only while the work list is made and
/// while the results are applied, never across the blocking process reads or an `.await`.
async fn tick(st: &AppState, pending: &mut Option<(String, u64, Instant)>) {
    let mut work: Vec<(Target, Arc<Session>, u64)> = Vec::new();
    for (tab, generation, shows) in st.0.registry.foreground_candidates() {
        // A row showing an `ssh` is read until the `ssh` is gone, whatever its prompt marks say: a remote shell's own
        // reach the tab too.
        let ssh = st.0.registry.ssh_watch(&tab);
        if let Some(session) = st.session(&tab)
            && polled(&session, shows || ssh.is_some())
        {
            // The epoch comes before the reading, so a mark that lands during it is noticed.
            let epoch = session.command_epoch();
            work.push((Target::Row { tab, generation, ssh }, session, epoch));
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
                let shows_ssh = matches!(target, Target::Row { ssh: Some(_), .. });
                let prompt = at_prompt(session.ever_executed(), session.command_running()) && !shows_ssh;
                let mut watch = None;
                let mut ssh = None;
                let reading = reading_for(prompt, || {
                    let read = read(&agents, &session, &is_ssh);
                    (watch, ssh) = (read.watch, read.ssh);
                    read.reading
                });
                // The session comes back for its epoch at apply time.
                (target, session, epoch, reading, watch, ssh)
            })
            .collect::<Vec<_>>();
        // `None` when the chain cannot be read: the row keeps what it had.
        let displacing = launched
            .into_iter()
            .map(|(tab, generation, agent, session)| {
                let chain = session.foreground_chain();
                (tab, generation, chain.map(|c| displacing_agent(&agents, &c, &agent)))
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
        if let Some(displacing) = displacing {
            st.0.registry.set_displacing_agent(&tab, generation, displacing);
        }
    }
    // The panel's agent in this pass, if any: the tab, the epoch it was read at and what it runs.
    let mut panel_agent: Option<(String, u64, Foreground)> = None;
    for (target, session, epoch, reading, watch, ssh) in readings {
        // A reading taken at another epoch says nothing of the `ssh` either.
        if let Target::Row {
            tab,
            generation,
            ssh: read_after,
        } = &target
            && epoch == session.command_epoch()
        {
            apply_ssh(st, tab, *generation, read_after.unwrap_or(0), ssh);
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
            Target::Row { tab, generation, .. } => st.0.registry.set_foreground(&tab, generation, foreground),
            Target::Panel { tab } => {
                if let Some(foreground) = foreground
                    && foreground.agent.is_some()
                {
                    panel_agent = Some((tab, epoch, foreground));
                }
            }
        }
    }
    // An agent in the panel moves to the list, once it is confirmed on a second reading. Only if
    // the panel still holds this shell and nobody (the "Open in a pane" button) adopted it first.
    match panel_agent {
        Some((tab, epoch, foreground)) => {
            if seen_twice(pending, &tab, epoch, Instant::now())
                && let Some(adopted) = take_and_adopt(st, Some(&tab))
            {
                st.0.registry
                    .set_foreground(&adopted, PANEL_GENERATION, Some(foreground));
            }
        }
        None => *pending = None,
    }
}

/// Puts what a reading of the tab's process `generation` found of an `ssh` in the registry, after report number
/// `read_after`. A new `ssh` has its target resolved once, on its own blocking task, so a slow `ssh -G` holds up no
/// other tab; the answer counts only while that `ssh` is still the row's.
fn apply_ssh(st: &AppState, tab: &str, generation: u64, read_after: u64, ssh: SshReading) {
    let registry = &st.0.registry;
    match ssh {
        Some(Some((found, image))) => {
            if !registry.ssh_seen(tab, generation, found.pid, &found.argv, read_after) {
                return;
            }
            let (registry, home, tab) = (registry.clone(), st.0.ssh_home.clone(), tab.to_string());
            tokio::task::spawn_blocking(move || {
                let target = crate::ssh::resolve(&found, image.as_deref(), home.as_deref());
                registry.ssh_resolved(&tab, generation, found.pid, target);
            });
        }
        Some(None) => registry.ssh_gone(tab, generation),
        None => {}
    }
}

/// The other agent that runs in front of a row launched as `launched`, once the launched one has left the foreground: the
/// person quit it and typed `grok` into the tab's shell. While any process of the chain (outermost first) is the launched
/// agent, nothing displaces it, whatever it runs below itself: its Bash tool may start `qwen` and its hooks stay its own.
/// Only when the launched agent is gone, and the chain's outermost program (what the shell itself runs) is another agent,
/// does that agent take its place.
fn displacing_agent(agents: &Agents, chain: &[String], launched: &str) -> Option<String> {
    if chain
        .iter()
        .any(|name| agents.agent_of_exe(name).as_deref() == Some(launched))
    {
        return None;
    }
    // Only the program the shell itself runs can take its place. An npm Claude runs as `node`, which names no agent, and
    // an agent deeper down is that program's child (its Bash tool's `qwen`), never what the person typed.
    agents.agent_of_exe(chain.first()?)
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

/// The reading for a session: nothing at its prompt, without looking at the chain, else `read()`.
fn reading_for(at_prompt: bool, read: impl FnOnce() -> Reading) -> Reading {
    if at_prompt { Some(None) } else { read() }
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

/// What one read of a session's processes says.
struct Read {
    reading: Reading,
    /// What the processes say the command is; `None` when they could not be read, so the watch stays as it was.
    watch: Option<Watch>,
    ssh: SshReading,
}

/// Reads the session's process chain, the deepest process's arguments, a `node`'s where it may be the agent, an `ssh`'s
/// (`is_ssh` names its program) or a `wsl`'s where it may run one, and the reported command line. Blocking.
fn read(agents: &Agents, session: &Session, is_ssh: &dyn Fn(&str) -> bool) -> Read {
    let pids = session.foreground_chain_pids();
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
    // A standalone or npm Qwen Code, an npm Claude Code or another npm agent runs as `node`, which names no agent: its
    // script, in that process's own words, does.
    let reading = foreground_of(agents, chain.as_deref(), session.command_line(), &mut argv_at);
    // A harness in front is the tab's, whatever it runs: its `ssh` is not the tab's.
    let ssh = pids.as_ref().map(|pids| match &reading {
        Some(Some(Foreground { agent: Some(_), .. })) => None,
        _ => first_ssh(pids, is_ssh, &mut argv_at).map(|found| {
            // The program `ssh -G` will run, read now and only from an `ssh` by its name: a pid can be reused.
            let image = (!found.wsl)
                .then(|| image_path(found.pid))
                .flatten()
                .filter(|path| is_ssh(&crate::profiles::detect::program_name(&path.to_string_lossy())));
            (found, image)
        }),
    });
    let watch = match &reading {
        // Nothing runs in front of the shell: a watch set by an earlier reading goes.
        Some(None) if chain.is_some() => Some(Watch::default()),
        _ => watch_of_reading(argv.as_deref(), chain.as_deref()),
    };
    Read { reading, watch, ssh }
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

/// What the chain (outermost first) and the reported command line say the shell is running. Only the chain's processes
/// name an agent (`agent_in`, with `argv` reading a process's own words); the command line only names the program
/// while no process could be read, and it is shown with it. `Some(None)`: nothing. `None`: something runs but it cannot
/// be named.
fn foreground_of(
    agents: &Agents,
    chain: Option<&[String]>,
    command_line: Option<String>,
    argv: impl FnMut(usize) -> Option<Vec<String>>,
) -> Option<Option<Foreground>> {
    let chain = chain.unwrap_or(&[]);
    if chain.is_empty() && command_line.is_none() {
        return Some(None);
    }
    let program = match chain.last() {
        Some(last) => last.clone(),
        None => program_of(command_line.as_deref()?)?,
    };
    let agent = agent_in(agents, chain, argv);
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
        let reading = reading_for(true, || panic!("the chain was read at the prompt"));
        assert_eq!(reading, Some(None));
        let reading = reading_for(false, || Some(Some(shown("notepad"))));
        assert_eq!(reading, Some(Some(shown("notepad"))));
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

    #[test]
    fn nothing_running_is_no_foreground() {
        assert_eq!(foreground_of(&Agents::shipped(), None, None, unread), Some(None));
        assert_eq!(
            foreground_of(&Agents::shipped(), Some(&[][..]), None, unread),
            Some(None)
        );
    }

    #[test]
    fn the_deepest_process_is_the_program() {
        let chain = names(&["pnpm", "node"]);
        let fg = foreground_of(
            &Agents::shipped(),
            Some(chain.as_slice()),
            Some("pnpm dev".into()),
            unread,
        )
        .unwrap()
        .unwrap();
        assert_eq!(fg.program, "node");
        assert_eq!(fg.command_line.as_deref(), Some("pnpm dev"));
        assert_eq!(fg.agent, None);
    }

    /// The reported command line is text any program can print: with no process read it names the program shown, never
    /// an agent.
    #[test]
    fn the_command_line_names_the_program_but_no_agent_when_the_chain_is_empty() {
        for (line, program) in [("npx @openai/codex", "@openai/codex"), ("claude", "claude")] {
            for chain in [None, Some(&[][..])] {
                let fg = foreground_of(&Agents::shipped(), chain, Some(line.into()), unread)
                    .unwrap()
                    .unwrap();
                assert_eq!(fg.program, program);
                assert_eq!(fg.agent, None, "{line}");
            }
        }
    }

    #[test]
    fn an_agent_anywhere_in_the_chain_names_it() {
        let chain = names(&["node", "codex-win32-x64"]);
        let fg = foreground_of(&Agents::shipped(), Some(chain.as_slice()), None, unread)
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
                displacing_agent(&agents, &chain, "claude").as_deref(),
                Some("grok"),
                "{chain:?}"
            );
        }
        // Nothing in front, or nothing that is an agent: nobody takes its place.
        assert_eq!(displacing_agent(&agents, &[], "claude"), None);
        assert_eq!(displacing_agent(&agents, &names(&["pwsh", "git"]), "claude"), None);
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
            assert_eq!(displacing_agent(&agents, &chain, "claude"), None, "{chain:?}");
        }
        // The same holds for another launched agent.
        assert_eq!(displacing_agent(&agents, &names(&["grok", "claude"]), "grok"), None);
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

    #[test]
    fn a_command_line_that_names_nothing_is_skipped() {
        assert_eq!(foreground_of(&Agents::shipped(), None, Some("&".into()), unread), None);
    }
}
