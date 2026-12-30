//! The one door every terminal's process comes in by (`sessions::spawn_into_map`), which the core's shutdown closes (#764).

use super::AppState;
use crate::lock::Mutex;
use crate::pty::Session;
use std::sync::{Arc, Condvar};
use std::time::Duration;

/// The refusal of a terminal asked for once the core closes.
#[derive(Debug)]
pub(super) struct Closing;

impl std::error::Error for Closing {}

impl std::fmt::Display for Closing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("StackADE is closing, so it starts no new terminal.")
    }
}

#[derive(Default)]
struct Door {
    closed: bool,
    under_way: usize,
}

#[derive(Default)]
pub(super) struct Starts {
    door: Mutex<Door>,
    /// Told when a start is no longer under way.
    over: Condvar,
    /// Hears each step on the thread that takes it, so a test can hold it there.
    #[cfg(test)]
    watcher: Mutex<Option<Watcher>>,
}

#[cfg(test)]
type Watcher = Arc<dyn Fn(Step) + Send + Sync>;

/// What a test hears of.
#[cfg(test)]
pub(super) enum Step {
    /// The process runs, and its session isn't stored yet.
    Started(Arc<Session>),
    /// The shutdown has ended this one, and goes on to the next.
    Ended(Arc<Session>),
    /// The shutdown waits for the starts that were under way when it began.
    Waiting,
}

impl Starts {
    /// From here on this core starts no terminal. Another core has a door of its own.
    pub(super) fn close(&self) {
        self.door.lock().unwrap().closed = true;
    }

    /// Waits until no start is under way, for `at_most`: one can wait for the person's answer to Windows' administrator prompt.
    pub(super) fn wait(&self, at_most: Duration) {
        #[cfg(test)]
        if self.door.lock().unwrap().under_way > 0 {
            self.tell(Step::Waiting);
        }
        let door = self.door.lock().unwrap();
        let (door, _) = self
            .over
            .wait_timeout_while(door, at_most, |door| door.under_way > 0)
            .unwrap_or_else(|e| e.into_inner());
        let left = door.under_way;
        drop(door);
        if left > 0 {
            tracing::warn!("{left} terminal(s) were still starting after {at_most:?}; each is ended if it starts");
        }
    }

    #[cfg(test)]
    pub(super) fn tell(&self, step: Step) {
        let watcher = self.watcher.lock().unwrap().clone();
        if let Some(watcher) = watcher {
            watcher(step);
        }
    }
}

impl AppState {
    /// Right before a terminal's process starts, on the thread that starts it.
    pub(super) fn begin_start(&self) -> Result<UnderWay, Closing> {
        let mut door = self.0.starts.door.lock().unwrap();
        // A process that starts while the app goes away dies under it, and Windows shows "Application Error (0xc0000142)" (#764).
        if door.closed {
            return Err(Closing);
        }
        door.under_way += 1;
        Ok(UnderWay(self.clone()))
    }
}

/// A start the door let in, which `Starts::wait` waits for until this is dropped. It stays on the one blocking thread: the shutdown
/// may be holding up the async ones.
pub(super) struct UnderWay(AppState);

impl UnderWay {
    /// Stores the session of the process that started, or ends it when the core closed meanwhile.
    pub(super) fn store(self, session: Arc<Session>) -> Result<Arc<Session>, Closing> {
        let starts = &self.0.0.starts;
        #[cfg(test)]
        starts.tell(Step::Started(session.clone()));
        // Stored under the door's lock: `close` comes after it, and the shutdown finds the session in the map, or came before, and
        // the session is ended here. The door's lock is taken before the map's, never the other way round.
        let closed = {
            let door = starts.door.lock().unwrap();
            if !door.closed {
                self.0.insert_session(session.clone());
            }
            door.closed
        };
        if !closed {
            return Ok(session);
        }
        session.force_kill();
        tracing::info!(tab_id = session.id(), "ended a terminal as it started: closing");
        Err(Closing)
    }
}

impl Drop for UnderWay {
    fn drop(&mut self) {
        self.0.0.starts.door.lock().unwrap().under_way -= 1;
        self.0.0.starts.over.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{CoreConfig, RunningCore, router, start};
    use crate::supervisor::Supervisor;
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use serde_json::{Value, json};
    use stackade_protocol::api::{Profile, ShellFamily};
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;
    use tower::ServiceExt;

    const REFUSED: &str = "StackADE is closing, so it starts no new terminal.";

    fn config(home: &Path) -> CoreConfig {
        CoreConfig {
            home: home.to_path_buf(),
            allowed_origins: vec![],
            programs_dir: None,
            notify: None,
            focus: None,
            notify_paused: Default::default(),
            window_hidden: Default::default(),
            in_front: None,
            import: None,
            default_folder: None,
            dev_build: false,
            dev_scratch_home: false,
        }
    }

    async fn core_in(home: &Path) -> RunningCore {
        start(config(home)).await.unwrap()
    }

    async fn post(st: &AppState, path: &str, body: Value) -> (StatusCode, String) {
        let request = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, st.host())
            .header(header::AUTHORIZATION, format!("Bearer {}", st.token()))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let answer = router(st.clone()).oneshot(request).await.unwrap();
        let status = answer.status();
        let text = axum::body::to_bytes(answer.into_body(), 64 * 1024).await.unwrap();
        (status, String::from_utf8_lossy(&text).into_owned())
    }

    /// A program that runs for longer than any test here.
    fn long_running() -> Vec<&'static str> {
        if cfg!(windows) {
            vec!["ping", "-n", "300", "127.0.0.1"]
        } else {
            vec!["sleep", "300"]
        }
    }

    /// A profile that runs it.
    fn runs() -> Profile {
        Profile {
            id: "runs".into(),
            name: "Runs".into(),
            command: long_running().into_iter().map(String::from).collect(),
            family: ShellFamily::Posix,
            cwd: None,
            env: Vec::new(),
            shell_integration: false,
            terminal_theme: None,
            detected: true,
        }
    }

    async fn ask_for_tab(st: &AppState) -> (StatusCode, String) {
        post(
            st,
            "/v1/sessions",
            json!({ "cols": 80, "rows": 24, "shell": long_running() }),
        )
        .await
    }

    async fn open_tab(st: &AppState) -> Arc<Session> {
        let (status, text) = ask_for_tab(st).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let created: Value = serde_json::from_str(&text).unwrap();
        st.session(created["tab_id"].as_str().unwrap()).unwrap()
    }

    /// A killed process is told of a moment after the kill.
    fn exits(session: &Session) -> bool {
        let asked = Instant::now();
        while !session.has_exited() {
            if asked.elapsed() > Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        true
    }

    fn end_all<'a>(sessions: impl IntoIterator<Item = &'a Arc<Session>>) {
        sessions.into_iter().for_each(|s| s.force_kill());
    }

    /// The owner's case: closing with shells open. The window asks for a new Sidebar Shell as soon as its own has ended, while the
    /// others are still being ended.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_shell_asked_for_once_the_first_open_one_has_ended_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let open = [open_tab(&st).await, open_tab(&st).await, open_tab(&st).await];
        let (one_ended, first) = mpsc::channel();
        let (go_on, told) = mpsc::channel::<()>();
        let told = Mutex::new(told);
        let ended = AtomicUsize::new(0);
        let late: Arc<Mutex<Vec<Arc<Session>>>> = Arc::default();
        let started = late.clone();
        *st.0.starts.watcher.lock().unwrap() = Some(Arc::new(move |step| match step {
            Step::Started(session) => started.lock().unwrap().push(session),
            Step::Ended(session) => {
                if ended.fetch_add(1, Ordering::SeqCst) == 0 {
                    one_ended.send(exits(&session)).unwrap();
                    let _ = told.lock().unwrap().recv();
                }
            }
            Step::Waiting => {}
        }));

        let closing = std::thread::spawn(move || core.shutdown());
        let first_exited = tokio::task::block_in_place(|| first.recv()).unwrap();
        let others = open.iter().filter(|s| !s.has_exited()).count();
        let sidebar_shell = post(&st, "/v1/shell-panel", json!({ "cols": 80, "rows": 24 })).await;
        let tab = ask_for_tab(&st).await;
        go_on.send(()).unwrap();
        tokio::task::block_in_place(|| closing.join()).unwrap();

        let all_ended = open.iter().all(|s| exits(s));
        let late = late.lock().unwrap().clone();
        // Before the checks: a run that fails leaves nothing behind either.
        end_all(open.iter().chain(&late));
        assert!(first_exited, "the first terminal had not ended");
        assert_eq!(others, 2, "the others were not running any more");
        let refused = (StatusCode::SERVICE_UNAVAILABLE, REFUSED.to_string());
        assert_eq!(sidebar_shell, refused);
        assert_eq!(tab, refused);
        assert!(late.is_empty(), "a process was started");
        assert!(all_ended, "an open terminal was not ended");
    }

    /// The process runs already, and its session is stored only once the shutdown has ended every terminal it knew of.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_start_under_way_when_closing_begins_leaves_no_process() {
        let home = tempfile::tempdir().unwrap();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let (running, started) = mpsc::channel();
        let (go_on, told) = mpsc::channel::<()>();
        let (told, waited) = (Mutex::new(told), go_on.clone());
        let (endpoint_file, history) = (core.endpoint_file.clone(), st.history());
        assert!(endpoint_file.exists());
        let before_the_wait: Arc<Mutex<Option<(bool, bool)>>> = Arc::default();
        let seen = before_the_wait.clone();
        *st.0.starts.watcher.lock().unwrap() = Some(Arc::new(move |step| match step {
            Step::Started(session) => {
                running.send(session).unwrap();
                let _ = told.lock().unwrap().recv();
            }
            Step::Waiting => {
                *seen.lock().unwrap() = Some((history.is_hurrying(), !endpoint_file.exists()));
                waited.send(()).unwrap();
            }
            Step::Ended(_) => {}
        }));

        let asker = st.clone();
        let asked = tokio::spawn(async move { ask_for_tab(&asker).await });
        let session = tokio::task::block_in_place(|| started.recv()).unwrap();
        tokio::task::block_in_place(|| std::thread::spawn(move || core.shutdown()).join()).unwrap();

        // Read at once: the app exits right after the shutdown. A start is over only once its process was killed.
        let under_way = st.0.starts.door.lock().unwrap().under_way;
        let ended = tokio::task::block_in_place(|| exits(&session));
        // Before the checks: a run that fails leaves no process and no thread that waits behind either.
        end_all([&session]);
        let _ = go_on.send(());
        let answer = asked.await.unwrap();
        // Windows may end the app during the wait.
        let before_the_wait = *before_the_wait.lock().unwrap();
        assert_eq!(
            before_the_wait,
            Some((true, true)),
            "(the history's flush, the endpoint file's removal)"
        );
        assert_eq!(under_way, 0, "the shutdown returned while a start was under way");
        assert!(ended, "the process outlived the shutdown");
        assert_eq!(answer, (StatusCode::SERVICE_UNAVAILABLE, REFUSED.to_string()));
        assert_eq!(st.live_session_count(), 0);
        assert!(st.registry().saved_tabs().is_empty());
    }

    /// What a refused start had changed is put back: the tabs that come back next time, the one to reopen, the recent projects and
    /// what the launcher remembers.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_changes_nothing_that_is_saved() {
        let home = tempfile::tempdir().unwrap();
        let (work, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let st = AppState::new("t".into(), 1, vec![], home.path().to_path_buf(), vec![runs()])
            .with_agent_check(|_| true)
            .with_agent_path(|command| Some(command.into()));
        let tab_in = |folder: &Path, agent: Option<&str>| json!({ "cols": 80, "rows": 24, "profile_id": "runs", "cwd": folder.to_string_lossy(), "agent": agent });
        let mut tabs = Vec::new();
        for agent in [None, None, Some("claude")] {
            let (status, text) = post(&st, "/v1/sessions", tab_in(work.path(), agent)).await;
            assert_eq!(status, StatusCode::OK, "{text}");
            let created: Value = serde_json::from_str(&text).unwrap();
            let tab = created["tab_id"].as_str().unwrap().to_string();
            let session = st.session(&tab).unwrap();
            session.force_kill();
            assert!(tokio::task::block_in_place(|| exits(&session)));
            tabs.push(tab);
        }
        let [closed, shell, agent] = &tabs[..] else {
            unreachable!()
        };
        st.registry().close(closed);
        let saved = st.registry().saved_tabs();
        let layout = || st.0.layout.lock().unwrap().clone();
        let begun = Instant::now();
        while layout().tabs != saved {
            assert!(begun.elapsed() < Duration::from_secs(10), "the tabs were never saved");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let recent = || serde_json::to_value(crate::projects::list(home.path())).unwrap();
        let (layout_before, projects) = (layout(), recent());
        assert_eq!(projects.as_array().unwrap().len(), 1, "{projects}");

        st.0.starts.close();
        let size = json!({ "cols": 80, "rows": 24 });
        // Not the tab's own mode, which is none: the one it asks for must not stay.
        let in_bypass = json!({ "cols": 80, "rows": 24, "mode": "bypass" });
        assert_eq!(st.registry().row(agent).unwrap().mode, None);
        for (path, body) in [
            ("/v1/sessions".to_string(), tab_in(other.path(), Some("claude"))),
            (
                "/v1/shell-panel".to_string(),
                json!({ "cols": 80, "rows": 24, "cwd": other.path().to_string_lossy() }),
            ),
            ("/v1/sessions/reopen".to_string(), json!({ "tab_id": closed })),
            (format!("/v1/sessions/{shell}/resume"), size),
            (format!("/v1/sessions/{agent}/restart"), in_bypass),
        ] {
            let answer = post(&st, &path, body).await;
            assert_eq!(answer, (StatusCode::SERVICE_UNAVAILABLE, REFUSED.to_string()), "{path}");
            assert_eq!(st.registry().saved_tabs(), saved, "{path}");
        }
        assert!(st.registry().peek_closed(Some(closed)).is_some());
        assert_eq!(recent(), projects);
        // The saver may have seen the new tab's row for the moment it was there, and saves once more then.
        let begun = Instant::now();
        while layout() != layout_before {
            assert!(begun.elapsed() < Duration::from_secs(10), "{:?}", layout());
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    /// Only closing's refusal puts the old mode back. The spawner fails, so no process starts.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_restart_that_fails_otherwise_keeps_the_mode_it_asked_for() {
        use stackade_protocol::api::{RestartRequest, SessionMode};
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, vec![], home.path().to_path_buf(), vec![runs()])
            .with_agent_check(|_| true)
            .with_agent_path(|command| Some(command.into()))
            .with_elevated_spawner(Arc::new(|_, _| Err(anyhow::anyhow!("this test starts no process"))));
        st.registry().reserve(
            "t1",
            crate::registry::Relaunch {
                profile_id: "runs".into(),
                agent: Some("claude".into()),
                cwd: String::new(),
                mode: Some(SessionMode::Manual),
                name: "t1".into(),
                preset: None,
                elevated: true,
            },
        );
        let restart = async || {
            let bypass = RestartRequest {
                mode: Some(SessionMode::Bypass),
                cols: 80,
                rows: 24,
                terminal_background: None,
            };
            let answer = st.trusted_for_tests().restart("t1", bypass).await;
            let mode = st.registry().row("t1").unwrap().mode;
            (answer.map(|started| started.tab_id).unwrap_err(), mode)
        };
        let (why, mode) = restart().await;
        assert!(why.contains("this test starts no process"), "{why}");
        assert_eq!(mode, Some(SessionMode::Bypass));

        st.registry().set_mode("t1", Some(SessionMode::Manual));
        st.0.starts.close();
        assert_eq!(restart().await, (REFUSED.to_string(), Some(SessionMode::Manual)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_core_started_after_one_that_closed_takes_terminals() {
        let home = tempfile::tempdir().unwrap();
        let sup = Supervisor::start(config(home.path()), |_| {}).await.unwrap();
        let old = sup.trusted().unwrap().0;
        sup.current_for_test().as_ref().unwrap().stop_server_for_test();
        let begun = Instant::now();
        while !sup.check_and_restart().await {
            assert!(begun.elapsed() < Duration::from_secs(10), "no new core started");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let refused = ask_for_tab(&old).await;
        let new = sup.trusted().unwrap().0;
        let session = open_tab(&new).await;
        let ran = !session.has_exited();
        sup.shutdown();
        let ended = tokio::task::block_in_place(|| exits(&session));
        // Out of the map first: its lock is not held while each is ended.
        let left: Vec<_> = old.0.sessions.lock().unwrap().values().cloned().collect();
        end_all(&left);
        assert_eq!(refused, (StatusCode::SERVICE_UNAVAILABLE, REFUSED.to_string()));
        assert!(ran);
        assert!(ended);
    }
}
