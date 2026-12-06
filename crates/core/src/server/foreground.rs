//! The foreground watcher: once a second it reads what each plain shell session is running and
//! puts it in the registry as `SessionInfo.foreground`. It also hands the shell panel's shell to
//! the session list when that shell runs a known agent.
//!
//! A session launched as an agent is read too, for two things, neither shown in the row: whether another agent has taken
//! the launched one's place in front (see `displacing_agent`), which decides whose hooks the tab takes, and whether the
//! launched harness has exited while its shell stays (see `follow_harness`, read through `Registry::harness_running`).
//!
//! A shell session is looked at only if it was not launched as an agent, is running and not paused, and
//! either has a command running, has never sent a C mark (cmd, and shells without integration), or
//! still shows a program (so a result that lost a race with the D mark is cleared next tick).

use super::AppState;
use super::shell_panel::{PANEL_GENERATION, take_and_adopt};
use crate::agents::manifest::Agents;
use crate::profiles::detect::{agent_in, agent_of_node_argv, program_of};
use crate::pty::Session;
use crate::registry::HarnessTrack;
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
    /// A registry row, and the generation of the process the reading was taken from.
    Row { tab: String, generation: u64 },
    /// The shell panel's shell, which has no row.
    Panel { tab: String },
}

/// A row launched as a harness, as one pass reads it.
struct Launched {
    tab: String,
    generation: u64,
    /// The harness it was launched as.
    agent: String,
    session: Arc<Session>,
    /// Where its harness was followed to, read for `generation`.
    track: Option<HarnessTrack>,
}

fn names_of(chain: &[(u32, String)]) -> Vec<String> {
    chain.iter().map(|(_, name)| name.clone()).collect()
}

/// The words of the chain's deepest process. Blocking.
fn deepest_argv(chain: &[(u32, String)]) -> Option<Vec<String>> {
    let (pid, _) = chain.last()?;
    let argv = crate::pty::split_args(&crate::pty::command_line(*pid)?);
    (!argv.is_empty()).then_some(argv)
}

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
        if let Some(session) = st.session(&tab)
            && polled(&session, shows)
        {
            // The epoch comes before the reading, so a mark that lands during it is noticed.
            let epoch = session.command_epoch();
            work.push((Target::Row { tab, generation }, session, epoch));
        }
    }
    if let Some(tab) = st.panel_tab()
        && let Some(session) = st.session(&tab)
        && polled(&session, false)
    {
        let epoch = session.command_epoch();
        work.push((Target::Panel { tab }, session, epoch));
    }
    let mut launched: Vec<Launched> = Vec::new();
    for (tab, generation, agent) in st.0.registry.launched_candidates() {
        if let Some(session) = st.session(&tab)
            && polled(&session, false)
        {
            // None when the row moved on to another generation since: its harness is not followed in this pass.
            let track = st.0.registry.harness_track(&tab, generation);
            launched.push(Launched {
                tab,
                generation,
                agent,
                session,
                track,
            });
        }
    }
    if work.is_empty() && launched.is_empty() {
        *pending = None;
        return;
    }
    // One blocking task for the whole pass: reading a process list and a process's arguments is not async.
    let agents = st.agents();
    let readings = tokio::task::spawn_blocking(move || {
        let shells = work
            .into_iter()
            .map(|(target, session, epoch)| {
                let prompt = at_prompt(session.ever_executed(), session.command_running());
                let mut watch = None;
                let reading = reading_for(prompt, || {
                    let (reading, read_watch) = read(&agents, &session);
                    watch = read_watch;
                    reading
                });
                // The session comes back for its epoch at apply time.
                (target, session, epoch, reading, watch)
            })
            .collect::<Vec<_>>();
        // One read of the chain for both. `None` when it cannot be read: the row keeps what it had.
        let displacing = launched
            .into_iter()
            .map(|l| {
                let chain = l.session.foreground_chain_pids();
                let names = chain.as_deref().map(names_of);
                let displacing = names.map(|c| displacing_agent(&agents, &c, &l.agent));
                let harness = match (l.track, l.session.pid(), chain.as_deref()) {
                    (Some(track), Some(shell), Some(chain)) => {
                        // The deepest process's words name a harness running as node; needed only until it is seen.
                        let argv = matches!(track, HarnessTrack::Unseen)
                            .then(|| deepest_argv(chain))
                            .flatten();
                        let next = follow_harness(&agents, &l.agent, track, shell, chain, argv.as_deref());
                        (next != track).then_some(next)
                    }
                    _ => None,
                };
                (l.tab, l.generation, l.session, displacing, harness)
            })
            .collect::<Vec<_>>();
        (shells, displacing)
    })
    .await;
    let Ok((readings, displacing)) = readings else {
        *pending = None;
        return;
    };
    for (tab, generation, session, displacing, harness) in displacing {
        if let Some(displacing) = displacing {
            st.0.registry.set_displacing_agent(&tab, generation, displacing);
        }
        // Only while the tab still has the shell that was read: a restart moves the row to its new generation before it
        // takes the old shell out of the map and kills it, so a reading of the old shell dying must not count.
        if let Some(harness) = harness
            && st.session(&tab).is_some_and(|now| Arc::ptr_eq(&now, &session))
        {
            st.0.registry.set_harness(&tab, generation, harness);
        }
    }
    // The panel's agent in this pass, if any: the tab, the epoch it was read at and what it runs.
    let mut panel_agent: Option<(String, u64, Foreground)> = None;
    for (target, session, epoch, reading, watch) in readings {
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
            Target::Row { tab, generation } => st.0.registry.set_foreground(&tab, generation, foreground),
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

/// The next step of following the harness a row was launched as (`launched`), from one readable chain of the shell
/// `shell` (`(pid, name)`, outermost first) and its deepest process's words. The harness is first named, by an
/// executable in the chain or a node script in the deepest words, and is then the program the shell itself runs
/// (`chain[0]`): a profile's helper that ran before it is never taken for it. From then on its pid is followed, so a
/// harness running as `node`, or running a tool below itself, stays there; once the chain no longer holds that pid it
/// is gone for good. A reading of another shell starts over: the old shell of a restart says nothing about the new.
fn follow_harness(
    agents: &Agents,
    launched: &str,
    track: HarnessTrack,
    shell: u32,
    chain: &[(u32, String)],
    argv: Option<&[String]>,
) -> HarnessTrack {
    let track = match track {
        HarnessTrack::Seen { shell: s, .. } | HarnessTrack::Gone { shell: s } if s != shell => HarnessTrack::Unseen,
        track => track,
    };
    match track {
        HarnessTrack::Unseen => {
            let named = chain
                .iter()
                .any(|(_, name)| agents.agent_of_exe(name).as_deref() == Some(launched))
                || argv.and_then(agent_of_node_argv) == Some(launched);
            match chain.first() {
                Some((harness, _)) if named => HarnessTrack::Seen {
                    shell,
                    harness: *harness,
                },
                _ => HarnessTrack::Unseen,
            }
        }
        HarnessTrack::Seen { harness, .. } if !chain.iter().any(|(pid, _)| *pid == harness) => {
            HarnessTrack::Gone { shell }
        }
        track => track,
    }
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
/// `pending` is the first sighting. The agent need not be in the process chain: an npm-installed
/// claude runs as node, so the command line or node's script names it.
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

/// Reads the session's process chain, the deepest process's arguments and the reported command line. Blocking.
/// The watch is what the processes say the command is; `None` when they could not be read, so the watch stays as it was.
fn read(agents: &Agents, session: &Session) -> (Reading, Option<Watch>) {
    let (chain, argv) = session.foreground_reading();
    let mut reading = foreground_of(agents, chain.as_deref(), session.command_line());
    // A standalone or npm Qwen Code, or an npm Claude Code, runs as `node`, which names no agent: its script, in the
    // deepest process's words, does.
    if let Some(Some(fg)) = &mut reading
        && fg.agent.is_none()
    {
        fg.agent = argv.as_deref().and_then(agent_of_node_argv).map(String::from);
    }
    let watch = match &reading {
        // Nothing runs in front of the shell: a watch set by an earlier reading goes.
        Some(None) if chain.is_some() => Some(Watch::default()),
        _ => watch_of_reading(argv.as_deref(), chain.as_deref()),
    };
    (reading, watch)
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

/// What the chain (outermost first) and the reported command line say the shell is running.
/// `Some(None)`: nothing. `None`: something runs but it cannot be named.
fn foreground_of(
    agents: &Agents,
    chain: Option<&[String]>,
    command_line: Option<String>,
) -> Option<Option<Foreground>> {
    let chain = chain.unwrap_or(&[]);
    if chain.is_empty() && command_line.is_none() {
        return Some(None);
    }
    let program = match chain.last() {
        Some(last) => last.clone(),
        None => program_of(command_line.as_deref()?)?,
    };
    let agent = agent_in(agents, chain, command_line.as_deref());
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

    #[test]
    fn nothing_running_is_no_foreground() {
        assert_eq!(foreground_of(&Agents::shipped(), None, None), Some(None));
        assert_eq!(foreground_of(&Agents::shipped(), Some(&[][..]), None), Some(None));
    }

    #[test]
    fn the_deepest_process_is_the_program() {
        let chain = names(&["pnpm", "node"]);
        let fg = foreground_of(&Agents::shipped(), Some(chain.as_slice()), Some("pnpm dev".into()))
            .unwrap()
            .unwrap();
        assert_eq!(fg.program, "node");
        assert_eq!(fg.command_line.as_deref(), Some("pnpm dev"));
        assert_eq!(fg.agent, None);
    }

    #[test]
    fn the_command_line_names_the_program_when_the_chain_is_empty() {
        let fg = foreground_of(&Agents::shipped(), None, Some("npx @openai/codex".into()))
            .unwrap()
            .unwrap();
        assert_eq!(fg.program, "@openai/codex");
        assert_eq!(fg.agent.as_deref(), Some("codex"));
    }

    #[test]
    fn an_agent_anywhere_in_the_chain_names_it() {
        let chain = names(&["node", "codex-win32-x64"]);
        let fg = foreground_of(&Agents::shipped(), Some(chain.as_slice()), None)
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

    fn chain(items: &[(u32, &str)]) -> Vec<(u32, String)> {
        items.iter().map(|(pid, name)| (*pid, name.to_string())).collect()
    }

    #[test]
    fn a_launched_harness_is_followed_from_its_first_sighting_to_its_exit() {
        let agents = Agents::shipped();
        let follow = |track, shell, c: &[(u32, &str)]| follow_harness(&agents, "claude", track, shell, &chain(c), None);
        // Before the harness is seen, nothing reads as gone: a shell that has not started it yet runs nothing either.
        assert_eq!(follow(HarnessTrack::Unseen, 10, &[]), HarnessTrack::Unseen);
        // A profile's helper that runs before the harness is not the harness.
        assert_eq!(
            follow(HarnessTrack::Unseen, 10, &[(20, "oh-my-posh")]),
            HarnessTrack::Unseen
        );
        // The harness is the program the shell itself runs, wherever its name shows in the chain.
        let seen = HarnessTrack::Seen { shell: 10, harness: 30 };
        assert_eq!(follow(HarnessTrack::Unseen, 10, &[(30, "claude")]), seen);
        assert_eq!(follow(HarnessTrack::Unseen, 10, &[(30, "cmd"), (31, "claude")]), seen);
        // While it runs, whatever runs below it, it is there.
        assert_eq!(follow(seen, 10, &[(30, "claude"), (40, "git")]), seen);
        // Gone from the chain, the shell's prompt back or another program typed in its place.
        let gone = HarnessTrack::Gone { shell: 10 };
        assert_eq!(follow(seen, 10, &[]), gone);
        assert_eq!(follow(seen, 10, &[(50, "claude")]), gone);
        assert_eq!(follow(seen, 10, &[(50, "git")]), gone);
        // Once gone, it stays gone for this process: typing `claude` again is not the launched harness.
        assert_eq!(follow(gone, 10, &[(60, "claude")]), gone);
    }

    #[test]
    fn an_npm_harness_running_as_node_is_named_by_its_script() {
        let agents = Agents::shipped();
        let script = names(&["node", "C:/npm/node_modules/@anthropic-ai/claude-code/cli.js"]);
        let read = |c: &[(u32, &str)], argv: Option<&[String]>| {
            follow_harness(&agents, "claude", HarnessTrack::Unseen, 10, &chain(c), argv)
        };
        assert_eq!(
            read(&[(30, "cmd"), (31, "node")], Some(&script)),
            HarnessTrack::Seen { shell: 10, harness: 30 }
        );
        // A node that runs something else is not the harness.
        let other = names(&["node", "C:/work/server.js"]);
        assert_eq!(read(&[(30, "node")], Some(&other)), HarnessTrack::Unseen);
    }

    #[test]
    fn a_reading_of_another_shell_starts_the_following_over() {
        // A restart moves the row on before the old shell leaves the map: a reading of the old shell, or one of the new
        // shell after a reading of the old, must not leave the new process gone.
        let agents = Agents::shipped();
        let follow = |track, shell, c: &[(u32, &str)]| follow_harness(&agents, "claude", track, shell, &chain(c), None);
        let old_seen = HarnessTrack::Seen { shell: 10, harness: 30 };
        assert_eq!(follow(old_seen, 11, &[]), HarnessTrack::Unseen);
        assert_eq!(
            follow(HarnessTrack::Gone { shell: 10 }, 11, &[(70, "claude")]),
            HarnessTrack::Seen { shell: 11, harness: 70 }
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

    #[test]
    fn a_command_line_that_names_nothing_is_skipped() {
        assert_eq!(foreground_of(&Agents::shipped(), None, Some("&".into())), None);
    }
}
