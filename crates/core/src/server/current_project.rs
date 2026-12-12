//! A tab's current project (#524): the project its current directory is in, by the Files tree's rule (#407): the
//! root of the checkout that holds the directory, or the directory itself outside any checkout, and none where the
//! side pane can't open it (an `ssh` in front, a network share by ADR 0008, a path with no form on this PC).
//!
//! The registry clears it whenever the directory moves or an `ssh` comes in front (`Entry::follow_dir`,
//! `Entry::ssh_starts`). Finding it reads the disk, so it never runs under the registry's lock or on an async worker
//! (#503): this follower reads each change of the session list, finds the project of every tab whose place changed,
//! each tab on a blocking thread of its own, and hands it to the registry, which keeps it only while the tab is still
//! where it was looked up (`Registry::found_current_project`).
//!
//! It is background work, so it never starts a WSL distro (#437's ruling 4): a tab with anything in a distro (a WSL
//! tab, or a directory on a distro's share) is looked up only while its program runs and the distros it names are
//! running, as `wsl.exe` says right before the lookup, and WSL is never asked for its default distro.

use super::AppState;
use marshell_protocol::api::{SessionInfo, SessionState, ShellFamily};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// What a tab's current project is read from: its current directory, its launch directory (the fallback for a gone
/// directory), its profile (a WSL tab's distro), whether an `ssh` is in front and whether its program runs (which a
/// tab in a distro needs). A tab whose key is unchanged since its last lookup is looked up again only when its project
/// is no longer the one that lookup found (a move away and back cleared it).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Key {
    current_dir: Option<String>,
    cwd: String,
    profile_id: String,
    ssh: bool,
    running: bool,
}

impl Key {
    fn of(row: &SessionInfo) -> Self {
        Key {
            current_dir: row.current_dir.clone(),
            cwd: row.cwd.clone(),
            profile_id: row.profile_id.clone(),
            ssh: row.ssh.is_some(),
            running: row.state == SessionState::Running,
        }
    }
}

/// How long `wsl.exe` may take to say which distros run, before a lookup in one.
const RUNNING_WAIT: Duration = Duration::from_secs(8);

/// The project `row`'s current directory is in, as the Files tree roots it, or None where it has no folder to read or
/// may not look (`readable_distros`). Blocking: it reads the disk, and a share only of a distro that runs.
fn current_project_of(st: &AppState, row: &SessionInfo) -> Option<String> {
    let readable = readable_distros(st, row)?;
    let installed = || readable.clone();
    let place = super::place::quiet_place_of(st, row, &installed);
    let root = super::files::project_root_with(row, &place, &installed)?;
    super::files::strip_verbatim(root.path())
}

/// The distros whose shares the lookup of `row` may read, or None when it may not look at all. A tab with nothing in a
/// distro reads none. A WSL tab, or one whose directory or launch directory is on a distro's share, is looked up only
/// while its program runs and every distro it names (its profile's, and each share's) is running, as `wsl.exe` says
/// now: then those it may read are the running ones. A WSL tab whose profile names no distro has its default one, which
/// is never asked, so a Linux path of it has no place (`place::quiet_place_of`).
fn readable_distros(st: &AppState, row: &SessionInfo) -> Option<Vec<String>> {
    let profile = st
        .profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| p.id == row.profile_id && p.family == ShellFamily::Wsl);
    let mut named: Vec<String> = [row.current_dir.as_deref(), Some(row.cwd.as_str())]
        .into_iter()
        .flatten()
        .filter_map(super::files::wsl_distro)
        .map(str::to_string)
        .collect();
    if profile.is_none() && named.is_empty() {
        return Some(Vec::new());
    }
    let runs = row.state == SessionState::Running && st.session(&row.tab_id).is_some_and(|s| !s.has_exited());
    if !runs {
        return None;
    }
    named.extend(profile.and_then(|p| crate::wsl::distro_of_argv(&p.command)));
    if named.is_empty() {
        return Some(Vec::new());
    }
    let running = st.running_until(Instant::now() + RUNNING_WAIT);
    named
        .iter()
        .all(|distro| running.iter().any(|r| r.eq_ignore_ascii_case(distro)))
        .then_some(running)
}

/// Keeps each open tab's `current_project` in step with where it is. Without a running tokio runtime (some tests)
/// there is nothing to spawn on, and no tab names one.
pub(super) fn spawn_follower(state: &AppState) {
    spawn_follower_with(state, current_project_of)
}

/// How a row's current project is found: `current_project_of`, or a test's own.
type LookUp = fn(&AppState, &SessionInfo) -> Option<String>;

/// `spawn_follower`, finding each row's project with `look_up`.
fn spawn_follower_with(state: &AppState, look_up: LookUp) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let mut changes = state.0.registry.subscribe();
    // A weak handle, so this task does not keep a dropped core alive.
    let inner = std::sync::Arc::downgrade(&state.0);
    let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel::<Done>();
    let spawner = runtime.clone();
    runtime.spawn(async move {
        let mut seen: HashMap<String, Seen> = HashMap::new();
        loop {
            // The list as it is now, restored tabs included: changes that came in during a lookup are covered here.
            let rows = changes.borrow_and_update().sessions.clone();
            seen.retain(|tab, _| rows.iter().any(|row| &row.tab_id == tab));
            for row in rows {
                let key = Key::of(&row);
                let due = match seen.get(&row.tab_id) {
                    // Looked up for this key already: again only once its project is no longer the one found (a move
                    // away and back, or an `ssh` that came and went, cleared it).
                    Some(Seen { key: k, found }) if *k == key => {
                        matches!(found, Some(found) if *found != row.current_project)
                    }
                    _ => true,
                };
                if !due {
                    continue;
                }
                let Some(inner) = inner.upgrade() else {
                    return;
                };
                seen.insert(
                    row.tab_id.clone(),
                    Seen {
                        key: key.clone(),
                        found: None,
                    },
                );
                let state = AppState(inner);
                let done = done_tx.clone();
                // Each tab on a thread of its own, so a slow one (a share that takes its time) holds up no other.
                spawner.spawn(async move {
                    let tab_id = row.tab_id.clone();
                    let found = tokio::task::spawn_blocking(move || {
                        // The registry clears it under an `ssh` itself, and refuses it for a tab that has one now.
                        let (Some(dir), false) = (row.current_dir.as_deref(), row.ssh.is_some()) else {
                            return None;
                        };
                        let project = look_up(&state, &row);
                        state
                            .0
                            .registry
                            .found_current_project(&row.tab_id, dir, project.clone());
                        project
                    })
                    .await
                    .unwrap_or_else(|err| {
                        tracing::warn!("finding a tab's current project failed: {err}");
                        None
                    });
                    drop(done.send(Done { tab_id, key, found }));
                });
            }
            tokio::select! {
                changed = changes.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                Some(first) = done_rx.recv() => {
                    let mut next = Some(first);
                    while let Some(Done { tab_id, key, found }) = next {
                        if let Some(seen) = seen.get_mut(&tab_id)
                            && seen.key == key
                        {
                            seen.found = Some(found);
                        }
                        next = done_rx.try_recv().ok();
                    }
                }
            }
        }
    });
}

/// What the follower last asked of a tab: the key it looked the tab up for, and what that lookup found (None while it
/// runs).
struct Seen {
    key: Key,
    found: Option<Option<String>>,
}

/// A lookup that has ended: the tab, the key it was for, and the project it found.
struct Done {
    tab_id: String,
    key: Key,
    found: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::Relaunch;
    use marshell_protocol::api::{Profile, ShellFamily};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn state_in(home: &std::path::Path, profiles: Vec<Profile>) -> AppState {
        AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), profiles)
    }

    fn relaunch(cwd: &str) -> Relaunch {
        Relaunch {
            profile_id: "pwsh".into(),
            agent: None,
            cwd: cwd.into(),
            mode: None,
            name: "Shell".into(),
            preset: None,
            elevated: false,
        }
    }

    fn current(st: &AppState, tab: &str) -> Option<String> {
        st.registry().row(tab).and_then(|row| row.current_project)
    }

    /// Waits until the tab `tab` names `want` as its current project, or fails with `what`.
    async fn until_named(st: &AppState, tab: &str, want: &str, what: &str) {
        let start = Instant::now();
        while current(st, tab).as_deref() != Some(want) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "never: {what}: {:?}",
                current(st, tab)
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// A lookup that names the directory itself, read from nothing but the row.
    fn named_by_text(_: &AppState, row: &SessionInfo) -> Option<String> {
        row.current_dir.as_ref().map(|dir| format!("project of {dir}"))
    }

    /// Fix round 1, Important 2: a tab that moves away and back while the follower doesn't look (here, between two of
    /// its readings) comes back to the directory it was looked up in, with its project cleared by the move. It is named
    /// again: a cleared project is looked up whatever was looked up before.
    #[tokio::test]
    async fn a_tab_that_moves_away_and_back_is_named_again() {
        let home = tempfile::tempdir().unwrap();
        let st = state_in(home.path(), Vec::new());
        let generation = st.registry().reserve("t", relaunch("C:/nowhere-marshell-test"));
        st.registry().report_dir("t", generation, "C:/one");
        spawn_follower_with(&st, named_by_text);
        until_named(&st, "t", "project of C:/one", "the first lookup").await;

        // Both moves before the follower runs again: it sees only the tab back in C:/one, its project cleared.
        st.registry().report_dir("t", generation, "C:/two");
        st.registry().report_dir("t", generation, "C:/one");
        assert_eq!(current(&st, "t"), None);
        until_named(&st, "t", "project of C:/one", "the lookup after coming back").await;
    }

    /// The lookup of the tab `slow` waits for this, so a test can hold it.
    static SLOW_HELD: AtomicBool = AtomicBool::new(true);

    fn held_for_slow(st: &AppState, row: &SessionInfo) -> Option<String> {
        if row.tab_id == "slow" {
            let start = Instant::now();
            while SLOW_HELD.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        named_by_text(st, row)
    }

    /// Fix round 1, Minor 3: one tab whose lookup is slow (a share that takes its time) holds up no other tab's.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_slow_lookup_holds_up_no_other_tab() {
        let home = tempfile::tempdir().unwrap();
        let st = state_in(home.path(), Vec::new());
        let slow = st.registry().reserve("slow", relaunch("C:/nowhere-marshell-test"));
        let fast = st.registry().reserve("fast", relaunch("C:/nowhere-marshell-test"));
        st.registry().report_dir("slow", slow, "C:/slow");
        st.registry().report_dir("fast", fast, "C:/fast");
        SLOW_HELD.store(true, Ordering::SeqCst);
        spawn_follower_with(&st, held_for_slow);

        until_named(
            &st,
            "fast",
            "project of C:/fast",
            "the fast tab, while the slow one is held",
        )
        .await;
        assert_eq!(current(&st, "slow"), None);
        SLOW_HELD.store(false, Ordering::SeqCst);
        until_named(&st, "slow", "project of C:/slow", "the slow tab, once let go").await;
    }

    /// How many lookups ran under the registry's lock, or on an async worker.
    static UNDER_LOCK: AtomicUsize = AtomicUsize::new(0);
    static ON_ASYNC: AtomicUsize = AtomicUsize::new(0);
    static CHECKED: AtomicUsize = AtomicUsize::new(0);

    fn checks_where_it_runs(st: &AppState, row: &SessionInfo) -> Option<String> {
        CHECKED.fetch_add(1, Ordering::SeqCst);
        if !st.registry().lock_is_free() {
            UNDER_LOCK.fetch_add(1, Ordering::SeqCst);
        }
        // `block_on` panics on an async worker and runs on a blocking thread.
        let on_async = std::panic::catch_unwind(|| tokio::runtime::Handle::current().block_on(async {})).is_err();
        if on_async {
            ON_ASYNC.fetch_add(1, Ordering::SeqCst);
        }
        named_by_text(st, row)
    }

    /// Fix round 1, Minor 4 (#503's rule): a lookup reads the disk and may wait for WSL, so it never runs under the
    /// registry's lock nor on an async worker.
    #[tokio::test]
    async fn a_lookup_runs_off_the_async_threads_and_outside_the_registrys_lock() {
        let home = tempfile::tempdir().unwrap();
        let st = state_in(home.path(), Vec::new());
        let generation = st.registry().reserve("t", relaunch("C:/nowhere-marshell-test"));
        spawn_follower_with(&st, checks_where_it_runs);
        st.registry().report_dir("t", generation, "C:/one");
        until_named(&st, "t", "project of C:/one", "the lookup").await;
        assert!(CHECKED.load(Ordering::SeqCst) >= 1);
        assert_eq!(UNDER_LOCK.load(Ordering::SeqCst), 0);
        assert_eq!(ON_ASYNC.load(Ordering::SeqCst), 0);
    }

    static WSL_ASKED: AtomicUsize = AtomicUsize::new(0);
    static RUNNING_ASKED: AtomicUsize = AtomicUsize::new(0);
    static DEFAULT_ASKED: AtomicUsize = AtomicUsize::new(0);

    fn counted_wsl(_: Duration) -> crate::server::files::Listing {
        WSL_ASKED.fetch_add(1, Ordering::SeqCst);
        Some(Vec::new())
    }

    /// Fix round 1, Important 1 (#437's ruling 4: background work never starts a distro): a restored tab, whose program
    /// isn't running, is looked up only where nothing about it is in a WSL distro. A WSL tab's directory and a folder on
    /// a distro's share name none, and neither WSL nor the distro is asked anything, not even its default distro. The
    /// fake WSL counts each ask; a third tab in a checkout shows the lookups have run.
    #[test]
    fn a_restored_tab_in_a_distro_is_never_looked_up() {
        let home = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let launch = scratch.path().join("launch");
        std::fs::create_dir_all(&launch).unwrap();
        let repo = scratch.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let text = |p: &std::path::Path| p.to_string_lossy().into_owned();
        let saved = |id: &str, profile: &str, current: &str| marshell_protocol::api::SavedTab {
            tab_id: id.into(),
            name: id.into(),
            agent: None,
            profile_id: profile.into(),
            cwd: text(&launch),
            current_dir: Some(current.into()),
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: None,
            named: None,
        };
        let doc = marshell_protocol::api::LayoutDoc {
            tabs: vec![
                saved("linux", "wsl", "/home/me/proj"),
                saved("share", "pwsh", r"\\wsl.localhost\MarshellNoSuchDistro\home\me\proj"),
                saved("local", "pwsh", &text(&repo.join("src"))),
            ],
            ..Default::default()
        };
        crate::layout::save(home.path(), &doc).unwrap();
        let profile = |id: &str, command: &[&str], family: ShellFamily| Profile {
            id: id.into(),
            name: id.into(),
            command: command.iter().map(|c| c.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: false,
            terminal_theme: None,
            detected: true,
        };
        let profiles = vec![
            profile("wsl", &["wsl.exe", "-d", "MarshellNoSuchDistro"], ShellFamily::Wsl),
            profile("pwsh", &["pwsh.exe"], ShellFamily::PowerShell),
        ];
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        crate::server::files::fake_wsl::with(counted_wsl, || {
            runtime.block_on(async {
                let st = state_in(home.path(), profiles)
                    .with_running_distros(|| {
                        RUNNING_ASKED.fetch_add(1, Ordering::SeqCst);
                        Vec::new()
                    })
                    .with_default_distro(|| {
                        DEFAULT_ASKED.fetch_add(1, Ordering::SeqCst);
                        None
                    });
                spawn_follower(&st);
                let real = crate::projects::canonical(&repo);
                let want = crate::server::files::strip_verbatim(&real).unwrap();
                until_named(&st, "local", &want, "the tab in a checkout").await;
                // Every lookup of that round has ended.
                tokio::time::sleep(Duration::from_millis(300)).await;
                assert_eq!(current(&st, "linux"), None);
                assert_eq!(current(&st, "share"), None);
            })
        });
        assert_eq!(WSL_ASKED.load(Ordering::SeqCst), 0, "WSL was asked");
        assert_eq!(
            RUNNING_ASKED.load(Ordering::SeqCst),
            0,
            "a stopped tab's distro was asked"
        );
        assert_eq!(DEFAULT_ASKED.load(Ordering::SeqCst), 0, "the default distro was asked");
    }
}
