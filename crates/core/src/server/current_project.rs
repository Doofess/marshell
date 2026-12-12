//! A tab's current project (#524): the project its current directory is in, by the Files tree's rule (#407): the
//! root of the checkout that holds the directory, or the directory itself outside any checkout, and none where the
//! side pane can't open it (an `ssh` in front, a network location by ADR 0008, a path with no form on this PC).
//!
//! The registry clears it whenever the directory moves or an `ssh` comes in front (`Entry::follow_dir`,
//! `Entry::ssh_starts`). Finding it reads the disk, so it never runs under the registry's lock or on an async worker
//! (#503): this follower reads each change of the session list and finds the project of every tab whose place changed,
//! one lookup at a time per tab, each on a blocking thread of its own, and hands it to the registry, which keeps it
//! only while the tab has not moved since the lookup began (`Registry::found_current_project`).
//!
//! It is background work, so it never starts a WSL distro (#437's ruling 4): a tab with anything in a distro (a WSL
//! tab, or a directory on a distro's share) is looked up only while its program runs and the distros it names are
//! running, as `wsl.exe` says as the last step before the lookup reads anything, and WSL is never asked for its default
//! distro. A tab that may not be looked up yet is looked up again once a process starts.

use super::AppState;
use marshell_protocol::api::{SessionInfo, SessionState, ShellFamily};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// What a tab's current project is read from: its current directory, its launch directory (the fallback for a gone
/// directory), its profile (a WSL tab's distro), whether an `ssh` is in front and whether its program runs (which a
/// tab in a distro needs). A tab whose key is unchanged since its last lookup is looked up again only when its project
/// is no longer the one that lookup found (a move away and back cleared it), or when that lookup had to wait.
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

/// What a lookup of a tab's current project came to.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Looked {
    /// The project, or None: there is none Marshell opens there.
    Found(Option<String>),
    /// It may not look yet (the tab's program isn't live, or a distro it names isn't running, or `wsl.exe` didn't say),
    /// so it has no project for now, and it looks again once a process starts.
    NotYet,
}

/// What a lookup may read of a tab (`may_read`).
enum May {
    /// Its folders, and the shares of these distros.
    Read(Vec<String>),
    /// Nothing ever: the tab has no project Marshell opens.
    Never,
    /// Nothing for now.
    NotYet,
}

/// How long `wsl.exe` may take to say which distros run, before a lookup in one.
const RUNNING_WAIT: Duration = Duration::from_secs(8);

/// The project `row`'s current directory is in, as the Files tree roots it, or None where it has no folder to read.
/// Blocking: it reads the disk, the share only of a distro that runs, and never the launch folder's checkout.
fn current_project_of(st: &AppState, row: &SessionInfo) -> Looked {
    let readable = match may_read(st, row) {
        May::Read(readable) => readable,
        May::Never => return Looked::Found(None),
        May::NotYet => return Looked::NotYet,
    };
    let installed = || readable.clone();
    let place = super::place::quiet_place_of(st, row, &installed);
    let root = super::files::tree_root_with(&place, &installed);
    Looked::Found(root.and_then(|(root, _)| super::files::strip_verbatim(&root)))
}

/// What the lookup of `row` may read. A directory on a mapped network drive is a network location (the owner's ruling
/// 44 on #410), judged by its drive's type alone: never. A tab with nothing in a distro reads its folders. A WSL tab, or
/// one whose directory or launch directory is on a distro's share, may read only while its program runs and every
/// distro it names (its profile's, and each share's) is running, as `wsl.exe` says now, the last step before any
/// read: then the shares of the running ones. A WSL tab whose profile names no distro has its default one, which is
/// never asked, so a Linux path of it has no place (`place::quiet_place_of`).
fn may_read(st: &AppState, row: &SessionInfo) -> May {
    let dirs: Vec<&str> = [row.current_dir.as_deref(), Some(row.cwd.as_str())]
        .into_iter()
        .flatten()
        .filter(|dir| !dir.is_empty())
        .collect();
    if dirs.iter().any(|dir| super::place::on_network_drive(st, row, dir)) {
        return May::Never;
    }
    let profile = st
        .profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| p.id == row.profile_id && p.family == ShellFamily::Wsl);
    let mut named: Vec<String> = dirs
        .iter()
        .filter_map(|dir| super::files::wsl_distro(dir))
        .map(str::to_string)
        .collect();
    if profile.is_none() && named.is_empty() {
        return May::Read(Vec::new());
    }
    let runs = row.state == SessionState::Running && st.session(&row.tab_id).is_some_and(|s| !s.has_exited());
    if !runs {
        return May::NotYet;
    }
    named.extend(profile.and_then(|p| crate::wsl::distro_of_argv(&p.command)));
    if named.is_empty() {
        return May::Read(Vec::new());
    }
    let running = st.running_until(Instant::now() + RUNNING_WAIT);
    if named
        .iter()
        .all(|distro| running.iter().any(|r| r.eq_ignore_ascii_case(distro)))
    {
        May::Read(running)
    } else {
        May::NotYet
    }
}

/// Keeps each open tab's `current_project` in step with where it is. Without a running tokio runtime (some tests)
/// there is nothing to spawn on, and no tab names one.
pub(super) fn spawn_follower(state: &AppState) {
    spawn_follower_with(state, current_project_of)
}

/// How a row's current project is found: `current_project_of`, or a test's own.
type LookUp = fn(&AppState, &SessionInfo) -> Looked;

/// Where the follower is with a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    /// A lookup runs: the tab gets no other until it ends.
    InFlight,
    /// The lookup found this, and the registry took it.
    Found(Option<String>),
    /// The tab moved, or an `ssh` came, while the lookup ran: the registry refused it.
    Stale,
    /// The lookup had to wait, begun after this many process starts.
    NotYet(u64),
}

/// What the follower last asked of a tab: the key of its last lookup, and where that lookup is.
struct Seen {
    key: Key,
    status: Status,
}

/// `spawn_follower`, finding each row's project with `look_up`.
fn spawn_follower_with(state: &AppState, look_up: LookUp) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let mut changes = state.0.registry.subscribe();
    let started = state.0.registry.process_starts();
    // A weak handle, so this task does not keep a dropped core alive.
    let inner = std::sync::Arc::downgrade(&state.0);
    let (done_tx, mut done_rx) = tokio::sync::mpsc::unbounded_channel::<(String, Status)>();
    let spawner = runtime.clone();
    runtime.spawn(async move {
        let mut seen: HashMap<String, Seen> = HashMap::new();
        // How many processes have started since the follower began.
        let mut starts: u64 = 0;
        loop {
            // The list as it is now, restored tabs included: changes that came in during a lookup are covered here.
            let rows = changes.borrow_and_update().sessions.clone();
            seen.retain(|tab, _| rows.iter().any(|row| &row.tab_id == tab));
            for row in rows {
                let key = Key::of(&row);
                let due = match seen.get(&row.tab_id) {
                    None => true,
                    // One lookup per tab: once it ends, the next round looks at where the tab is then.
                    Some(Seen {
                        status: Status::InFlight,
                        ..
                    }) => false,
                    Some(Seen { key: last, .. }) if *last != key => true,
                    // Its project is no longer the one found: a move away and back, or an `ssh` that came and went.
                    Some(Seen {
                        status: Status::Found(found),
                        ..
                    }) => *found != row.current_project,
                    Some(Seen {
                        status: Status::Stale, ..
                    }) => true,
                    Some(Seen {
                        status: Status::NotYet(at),
                        ..
                    }) => starts > *at,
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
                        key,
                        status: Status::InFlight,
                    },
                );
                let state = AppState(inner);
                let done = done_tx.clone();
                let at = starts;
                // Each tab on a thread of its own, so a slow one (a share that takes its time) holds up no other.
                spawner.spawn(async move {
                    let tab_id = row.tab_id.clone();
                    let status = tokio::task::spawn_blocking(move || look_up_once(&state, &row, look_up, at))
                        .await
                        .unwrap_or_else(|err| {
                            tracing::warn!("finding a tab's current project failed: {err}");
                            Status::Stale
                        });
                    drop(done.send((tab_id, status)));
                });
            }
            tokio::select! {
                changed = changes.changed() => {
                    if changed.is_err() {
                        return;
                    }
                }
                () = started.notified() => starts += 1,
                Some(first) = done_rx.recv() => {
                    let mut next = Some(first);
                    while let Some((tab_id, status)) = next {
                        if let Some(seen) = seen.get_mut(&tab_id) {
                            seen.status = status;
                        }
                        next = done_rx.try_recv().ok();
                    }
                }
            }
        }
    });
}

/// One lookup of `row` with `look_up`, begun after `at` process starts, handed to the registry. Blocking.
fn look_up_once(st: &AppState, row: &SessionInfo, look_up: LookUp, at: u64) -> Status {
    let registry = &st.0.registry;
    // Read before the lookup: a move or an `ssh` from now on refuses what it finds.
    let Some(epoch) = registry.current_project_epoch(&row.tab_id) else {
        return Status::Stale;
    };
    // The registry clears it under an `ssh` itself, and refuses it for a tab that has one now.
    let (Some(dir), false) = (row.current_dir.as_deref(), row.ssh.is_some()) else {
        return Status::Found(None);
    };
    match look_up(st, row) {
        Looked::Found(project) => {
            if registry.found_current_project(&row.tab_id, dir, epoch, project.clone()) {
                Status::Found(project)
            } else {
                Status::Stale
            }
        }
        Looked::NotYet => {
            registry.found_current_project(&row.tab_id, dir, epoch, None);
            Status::NotYet(at)
        }
    }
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
    fn named_by_text(_: &AppState, row: &SessionInfo) -> Looked {
        Looked::Found(row.current_dir.as_ref().map(|dir| format!("project of {dir}")))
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

    /// The first lookup of the tab `t` waits for this, and finds what the disk said then.
    static FIRST_HELD: AtomicBool = AtomicBool::new(true);
    static LOOKUPS: AtomicUsize = AtomicUsize::new(0);

    fn first_is_old(_: &AppState, row: &SessionInfo) -> Looked {
        if LOOKUPS.fetch_add(1, Ordering::SeqCst) == 0 {
            let start = Instant::now();
            while FIRST_HELD.load(Ordering::SeqCst) && start.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(10));
            }
            return Looked::Found(Some("old".into()));
        }
        Looked::Found(row.current_dir.as_ref().map(|dir| format!("new {dir}")))
    }

    /// Fix round 2, Minor 4: a tab gets one lookup at a time, and a move since it began, even one back to the same
    /// directory, supersedes it: what the earlier lookup found never sticks, and the tab is looked up again where it is.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_lookup_a_move_away_and_back_overtook_never_sticks() {
        let home = tempfile::tempdir().unwrap();
        let st = state_in(home.path(), Vec::new());
        let generation = st.registry().reserve("t", relaunch("C:/nowhere-marshell-test"));
        st.registry().report_dir("t", generation, "C:/a");
        FIRST_HELD.store(true, Ordering::SeqCst);
        spawn_follower_with(&st, first_is_old);
        let start = Instant::now();
        while LOOKUPS.load(Ordering::SeqCst) == 0 {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "the first lookup never began"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        st.registry().report_dir("t", generation, "C:/b");
        tokio::time::sleep(Duration::from_millis(100)).await;
        st.registry().report_dir("t", generation, "C:/a");
        tokio::time::sleep(Duration::from_millis(100)).await;
        FIRST_HELD.store(false, Ordering::SeqCst);

        let start = Instant::now();
        while current(&st, "t").as_deref() != Some("new C:/a") {
            assert_ne!(current(&st, "t").as_deref(), Some("old"), "the overtaken lookup stuck");
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "never: {:?}",
                current(&st, "t")
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(current(&st, "t").as_deref(), Some("new C:/a"));
    }

    /// The lookup of the tab `slow` waits for this, so a test can hold it.
    static SLOW_HELD: AtomicBool = AtomicBool::new(true);

    fn held_for_slow(st: &AppState, row: &SessionInfo) -> Looked {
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

    /// What the lookup below saw of where it ran: whether the registry's lock was free, and whether it was on an async
    /// worker. Set once it has looked.
    static CHECKED: AtomicBool = AtomicBool::new(false);
    static LOCK_FREE: AtomicBool = AtomicBool::new(false);
    static ON_ASYNC: AtomicBool = AtomicBool::new(true);

    fn checks_where_it_runs(st: &AppState, row: &SessionInfo) -> Looked {
        LOCK_FREE.store(st.registry().lock_is_free(), Ordering::SeqCst);
        // `block_on` panics on an async worker and runs on a blocking thread.
        let on_async = std::panic::catch_unwind(|| tokio::runtime::Handle::current().block_on(async {})).is_err();
        ON_ASYNC.store(on_async, Ordering::SeqCst);
        CHECKED.store(true, Ordering::SeqCst);
        named_by_text(st, row)
    }

    /// Fix round 1, Minor 4 (#503's rule): a lookup reads the disk and may wait for WSL, so it never runs under the
    /// registry's lock nor on an async worker. Nothing else takes the lock meanwhile (round 2, Minor 6): the test waits
    /// on the lookup's own flag, never reading the registry, so a free lock is the lookup's own doing.
    #[tokio::test]
    async fn a_lookup_runs_off_the_async_threads_and_outside_the_registrys_lock() {
        let home = tempfile::tempdir().unwrap();
        let st = state_in(home.path(), Vec::new());
        let generation = st.registry().reserve("t", relaunch("C:/nowhere-marshell-test"));
        st.registry().report_dir("t", generation, "C:/one");
        spawn_follower_with(&st, checks_where_it_runs);
        let start = Instant::now();
        while !CHECKED.load(Ordering::SeqCst) {
            assert!(start.elapsed() < Duration::from_secs(10), "the lookup never ran");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            LOCK_FREE.load(Ordering::SeqCst),
            "the lookup ran under the registry's lock"
        );
        assert!(!ON_ASYNC.load(Ordering::SeqCst), "the lookup ran on an async worker");
    }

    static LAUNCH_WSL_ASKED: AtomicUsize = AtomicUsize::new(0);

    fn no_distro(_: Duration) -> crate::server::files::Listing {
        Some(Vec::new())
    }

    fn counted_launch_wsl(_: Duration) -> crate::server::files::Listing {
        LAUNCH_WSL_ASKED.fetch_add(1, Ordering::SeqCst);
        Some(Vec::new())
    }

    /// Fix round 2, Minor 3: the running check is the last step before the lookup reads anything. A tab launched on a
    /// distro's share, its program live and its distro running, that moved into a checkout of this PC is named by that
    /// checkout with only the running list asked: the launch folder's checkout is never read, so WSL's installed list,
    /// which can take seconds, is never asked between the running check and the read.
    #[cfg(windows)]
    #[test]
    fn a_lookup_reads_nothing_of_the_launch_folder() {
        let home = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let repo = scratch.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        let share = r"\\wsl.localhost\MarshellNoSuchDistro\home\me";
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let st = state_in(home.path(), Vec::new()).with_running_distros(|| vec!["MarshellNoSuchDistro".into()]);
        // The row's own lookup of its launch folder's project, before the follower, asks a WSL that lists none.
        let generation =
            crate::server::files::fake_wsl::with(no_distro, || st.registry().reserve("t", relaunch(share)));
        // The tab's live program: a stand-in that waits, started in a folder of this PC.
        let spec = crate::pty::SpawnSpec {
            argv: ["ping.exe", "-n", "60", "127.0.0.1"].map(String::from).to_vec(),
            cwd: Some(scratch.path().to_path_buf()),
            env: vec![],
            env_remove: vec![],
            env_strip: None,
            cols: 80,
            rows: 24,
            on_exit: None,
            on_mark: None,
            record: None,
            classify: None,
            initial_command: None,
            nonce: None,
        };
        st.insert_session(crate::pty::Session::spawn("t".into(), spec).unwrap());
        let real = crate::projects::canonical(&repo);
        let want = crate::server::files::strip_verbatim(&real).unwrap();
        crate::server::files::fake_wsl::with(counted_launch_wsl, || {
            runtime.block_on(async {
                spawn_follower(&st);
                st.registry()
                    .report_dir("t", generation, &repo.join("src").to_string_lossy());
                until_named(&st, "t", &want, "the tab in a checkout").await;
            })
        });
        if let Some(session) = st.remove_session("t") {
            session.force_kill();
        }
        assert_eq!(
            LAUNCH_WSL_ASKED.load(Ordering::SeqCst),
            0,
            "WSL's installed list was asked"
        );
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
    /// a distro's share name none, and neither WSL nor the distro is asked anything. The fake WSL counts each ask; a
    /// third tab in a checkout shows the lookups have run.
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
