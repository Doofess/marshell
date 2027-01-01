//! Keeps the core running. When its server stops, the supervisor ends the old core's sessions and
//! starts a new core on a new port and token. After three restarts within a minute it gives up and
//! reports `Failed`.

use crate::notify::NotifyRequest;
use crate::server::{self, CoreConfig, RunningCore};
use stackade_protocol::api::Endpoint;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

const MAX_RESTARTS: usize = 3;
const RESTART_WINDOW: Duration = Duration::from_secs(60);

/// Serialised as the window's event payload: `{"generation": n}` for a restart, `null` for `Failed`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(untagged)]
pub enum CoreEvent {
    /// A new core is running; `generation` counts restarts since launch.
    Restarted { generation: u32 },
    /// Too many restarts in a minute, so the supervisor stopped trying.
    Failed,
    /// The notifier wants a banner, a sound or a flash. Not a core lifecycle event: the app shell shows it.
    Notify(NotifyRequest),
    /// A local API caller wants the window brought to this session's tab. The app shell does it.
    Focus { tab_id: String },
}

pub struct Supervisor {
    cfg: CoreConfig,
    current: Mutex<Option<RunningCore>>,
    generation: AtomicU32,
    /// When each recent restart was attempted, for the three-per-minute limit.
    restarts: Mutex<Vec<Instant>>,
    /// Set by `Failed` or `shutdown`; nothing restarts after that.
    stopped: AtomicBool,
    on_event: Arc<dyn Fn(CoreEvent) + Send + Sync>,
}

/// The supervisor's own locks are never held across a panic, but a poisoned one should not stop it either.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Supervisor {
    /// Starts the first core. `on_event` is called on every restart, on `Failed` and for each notification
    /// the core decides on (`Notify`) and each request to focus a session (`Focus`), also from the cores that replace this one.
    pub async fn start(
        mut cfg: CoreConfig,
        on_event: impl Fn(CoreEvent) + Send + Sync + 'static,
    ) -> anyhow::Result<Arc<Supervisor>> {
        let on_event: Arc<dyn Fn(CoreEvent) + Send + Sync> = Arc::new(on_event);
        let notifier = on_event.clone();
        // The config is cloned for every restart, so each new core notifies through the same sink.
        cfg.notify = Some(Arc::new(move |request| notifier(CoreEvent::Notify(request))));
        let focuser = on_event.clone();
        cfg.focus = Some(Arc::new(move |tab_id| focuser(CoreEvent::Focus { tab_id })));
        let core = server::start(cfg.clone()).await?;
        // Only the first core counts: a restart leaves the startup time where it was.
        crate::diagnostics::perf::mark_ready();
        Ok(Arc::new(Supervisor {
            cfg,
            current: Mutex::new(Some(core)),
            generation: AtomicU32::new(0),
            restarts: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            on_event,
        }))
    }

    /// The running core's endpoint; `None` after `Failed` or `shutdown`, or while a restart is pending.
    pub fn endpoint(&self) -> Option<Endpoint> {
        lock(&self.current).as_ref().map(|c| c.endpoint.clone())
    }

    /// The window's own door to administrator sessions, on the running core. `None` after `Failed` or `shutdown`,
    /// or while a restart is pending. Take it for each call: a restarted core is a new one.
    pub fn trusted(&self) -> Option<server::Trusted> {
        lock(&self.current)
            .as_ref()
            .map(|c| server::Trusted::new(c.state.clone()))
    }

    /// How many `git push` jobs the running core has going; 0 while no core runs. The shell asks before it quits.
    pub fn pushes_running(&self) -> u32 {
        // The supervisor's lock is let go before the count is read.
        let github = lock(&self.current).as_ref().map(|c| c.state.github_arc());
        github.map_or(0, |g| g.pushes_running())
    }

    /// The app window lost focus: the running core stops counting it as focused, whatever the UI last said.
    pub fn window_blurred(&self) {
        if let Some(core) = lock(&self.current).as_ref() {
            core.state.window_blurred();
        }
    }

    /// Kept even while a replacement core is starting.
    pub fn set_window_hidden(&self, hidden: bool) {
        self.cfg.window_hidden.store(hidden, Ordering::SeqCst);
    }

    /// 0 at launch, +1 per restart.
    pub fn generation(&self) -> u32 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Restarts the core if it is unhealthy. Returns true when a new core was started.
    /// A start that fails still counts toward the limit, and the next check tries again.
    pub async fn check_and_restart(&self) -> bool {
        if self.stopped.load(Ordering::SeqCst) {
            return false;
        }
        let old = {
            let mut current = lock(&self.current);
            if current.as_ref().is_some_and(|c| c.is_healthy()) {
                return false;
            }
            current.take()
        };
        if let Some(old) = old {
            tracing::error!("the core stopped working; ending its sessions and starting a new one");
            old.shutdown();
        }
        {
            let mut restarts = lock(&self.restarts);
            restarts.retain(|at| at.elapsed() < RESTART_WINDOW);
            if restarts.len() >= MAX_RESTARTS {
                tracing::error!("the core restarted {MAX_RESTARTS} times within a minute; giving up");
                self.stopped.store(true, Ordering::SeqCst);
                (self.on_event)(CoreEvent::Failed);
                return false;
            }
            restarts.push(Instant::now());
        }
        let core = match server::start(self.cfg.clone()).await {
            Ok(core) => core,
            Err(e) => {
                tracing::error!("the core could not restart: {e:#}");
                return false;
            }
        };
        if self.stopped.load(Ordering::SeqCst) {
            // `shutdown` was called while the new core was starting.
            core.shutdown();
            return false;
        }
        *lock(&self.current) = Some(core);
        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        (self.on_event)(CoreEvent::Restarted { generation });
        true
    }

    /// Checks the core every `every` in a background task, until `Failed` or `shutdown`.
    /// Call it inside the tokio runtime.
    pub fn watch(self: &Arc<Self>, every: Duration) {
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            while !me.stopped.load(Ordering::SeqCst) {
                tick.tick().await;
                me.check_and_restart().await;
            }
        });
    }

    /// Ends the current core's sessions and stops it. Nothing restarts after this.
    pub fn shutdown(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(core) = lock(&self.current).take() {
            core.shutdown();
        }
    }

    #[cfg(test)]
    pub(crate) fn current_for_test(&self) -> MutexGuard<'_, Option<RunningCore>> {
        lock(&self.current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty::{Pull, Session, SpawnSpec};

    type Events = Arc<Mutex<Vec<CoreEvent>>>;

    async fn started() -> (tempfile::TempDir, Arc<Supervisor>, Events) {
        started_with(None).await
    }

    async fn started_with(in_front: Option<server::InFront>) -> (tempfile::TempDir, Arc<Supervisor>, Events) {
        let home = tempfile::tempdir().unwrap();
        let cfg = CoreConfig {
            home: home.path().to_path_buf(),
            allowed_origins: vec![],
            programs_dir: None,
            notify: None,
            focus: None,
            notify_paused: Default::default(),
            window_hidden: Default::default(),
            in_front,
            import: None,
            default_folder: None,
            dev_build: false,
            dev_scratch_home: false,
        };
        let events: Events = Arc::default();
        let sink = events.clone();
        let sup = Supervisor::start(cfg, move |e| sink.lock().unwrap().push(e))
            .await
            .unwrap();
        (home, sup, events)
    }

    async fn stop_server(sup: &Supervisor) {
        sup.current_for_test().as_ref().unwrap().stop_server_for_test();
        let deadline = Instant::now() + Duration::from_secs(2);
        while sup.current_for_test().as_ref().unwrap().is_healthy() {
            assert!(Instant::now() < deadline, "the server did not stop");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    fn long_running() -> SpawnSpec {
        let argv: &[&str] = if cfg!(windows) {
            &["cmd", "/c", "ping -n 30 127.0.0.1 > nul"]
        } else {
            &["sh", "-c", "sleep 30"]
        };
        SpawnSpec {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            cwd: None,
            env: vec![],
            env_remove: vec![],
            env_strip: None,
            cols: 80,
            rows: 24,
            on_exit: None,
            on_mark: None,
            classify: None,
            initial_command: None,
            nonce: None,
            wslenv: vec![],
        }
    }

    async fn exits_within(session: &Session, timeout: Duration) -> bool {
        let (generation, _) = session.attach();
        session.resume(0);
        let deadline = Instant::now() + timeout;
        let mut cursor = 0;
        let exited = loop {
            match session.pull(cursor, 64 * 1024) {
                Pull::Data { seq, bytes } => cursor = seq + bytes.len() as u64,
                Pull::Reset { seq, .. } => cursor = seq,
                Pull::Exit(_) => break true,
                Pull::Idle if Instant::now() > deadline => break false,
                Pull::Idle => tokio::time::sleep(Duration::from_millis(10)).await,
            }
            session.ack(cursor);
        };
        session.detach(generation);
        exited
    }

    #[test]
    fn event_payloads_match_the_window_events() {
        let restarted = serde_json::to_value(CoreEvent::Restarted { generation: 2 }).unwrap();
        assert_eq!(restarted, serde_json::json!({ "generation": 2 }));
        assert_eq!(
            serde_json::to_value(CoreEvent::Failed).unwrap(),
            serde_json::Value::Null
        );
    }

    #[tokio::test]
    async fn healthy_core_is_left_alone() {
        let (_home, sup, events) = started().await;
        assert!(!sup.check_and_restart().await);
        assert_eq!(sup.generation(), 0);
        assert!(events.lock().unwrap().is_empty());
        sup.shutdown();
    }

    #[tokio::test]
    async fn trusted_is_there_while_a_core_runs_and_gone_after_shutdown() {
        let (_home, sup, _events) = started().await;
        let trusted = sup.trusted().expect("a running core has a trusted door");
        // No such session: the door refuses without panicking.
        assert!(trusted.input("none", b"x".to_vec()).is_err());
        sup.shutdown();
        assert!(sup.trusted().is_none());
    }

    #[tokio::test]
    async fn pushes_running_is_zero_with_no_core() {
        let (_home, sup, _events) = started().await;
        sup.shutdown();
        assert_eq!(sup.pushes_running(), 0);
    }

    #[tokio::test]
    async fn pushes_running_is_zero_while_nothing_pushes() {
        let (_home, sup, _events) = started().await;
        assert_eq!(sup.pushes_running(), 0);
        sup.shutdown();
    }

    #[tokio::test]
    async fn restarts_after_server_stops() {
        let (home, sup, events) = started().await;
        let old = sup.endpoint().unwrap();
        stop_server(&sup).await;
        assert!(sup.check_and_restart().await);
        assert_eq!(sup.generation(), 1);
        let new = sup.endpoint().unwrap();
        assert_ne!(new.port, old.port);
        assert_ne!(new.token, old.token);
        let on_disk: serde_json::Value =
            serde_json::from_slice(&std::fs::read(crate::paths::endpoint_file(home.path())).unwrap()).unwrap();
        assert_eq!(on_disk["token"], new.token);
        assert_eq!(*events.lock().unwrap(), [CoreEvent::Restarted { generation: 1 }]);
        sup.shutdown();
    }

    #[tokio::test]
    async fn the_paused_flag_survives_a_core_restart() {
        let (_home, sup, _events) = started().await;
        assert!(!sup.current_for_test().as_ref().unwrap().state.notify_paused());
        sup.cfg.notify_paused.store(true, Ordering::SeqCst);
        assert!(sup.current_for_test().as_ref().unwrap().state.notify_paused());
        stop_server(&sup).await;
        assert!(sup.check_and_restart().await);
        assert!(sup.current_for_test().as_ref().unwrap().state.notify_paused());
        sup.cfg.notify_paused.store(false, Ordering::SeqCst);
        assert!(!sup.current_for_test().as_ref().unwrap().state.notify_paused());
        sup.shutdown();
    }

    #[tokio::test]
    async fn the_hidden_flag_survives_a_core_restart() {
        let (_home, sup, _events) = started().await;
        sup.set_window_hidden(true);
        stop_server(&sup).await;
        assert!(sup.check_and_restart().await);
        let state = sup.current_for_test().as_ref().unwrap().state.clone();
        let view = stackade_protocol::api::UiView {
            window_focused: true,
            visible_tabs: vec!["t1".into()],
            main_tab: None,
            selected_tab: None,
        };
        state.report_view(view.clone());
        assert!(!state.effective_view().window_focused);
        assert!(state.effective_view().visible_tabs.is_empty());
        sup.set_window_hidden(false);
        assert_eq!(state.effective_view(), view);
        sup.shutdown();
    }

    #[tokio::test]
    async fn the_shells_word_on_the_window_in_front_reaches_a_restarted_core() {
        let front = Arc::new(AtomicBool::new(false));
        let probe = front.clone();
        let (_home, sup, _events) = started_with(Some(Arc::new(move || probe.load(Ordering::SeqCst)))).await;
        stop_server(&sup).await;
        assert!(sup.check_and_restart().await);
        let state = sup.current_for_test().as_ref().unwrap().state.clone();
        let view = stackade_protocol::api::UiView {
            window_focused: true,
            visible_tabs: vec!["t1".into()],
            main_tab: None,
            selected_tab: None,
        };
        state.report_view(view.clone());
        let behind = state.effective_view();
        // What a session's bells and notifications read.
        let behind_for_marks = state.view_reader()();
        front.store(true, Ordering::SeqCst);
        let in_front = state.effective_view();
        sup.shutdown();
        assert!(!behind.window_focused);
        assert_eq!(behind.visible_tabs, ["t1"]);
        assert_eq!(behind_for_marks, behind);
        assert_eq!(in_front, view);
    }

    #[tokio::test]
    async fn a_turn_that_finishes_in_a_window_hidden_through_the_shared_flag_stays_unread() {
        use stackade_protocol::api::{LiveState, LiveStatus};
        let (_home, sup, _events) = started().await;
        let state = sup.current_for_test().as_ref().unwrap().state.clone();
        state.registry().reserve(
            "t1",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "pwsh".into(),
                agent: Some("claude".into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        state.report_view(stackade_protocol::api::UiView {
            window_focused: true,
            visible_tabs: vec!["t1".into()],
            main_tab: Some("t1".into()),
            selected_tab: None,
        });
        let finish = |since_ms: u64| {
            let live = |state, since_ms| LiveStatus {
                state,
                phrase: String::new(),
                detail: None,
                since_ms,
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
            };
            state
                .registry()
                .update_live("t1", |_| Some(live(LiveState::Working, since_ms)));
            state
                .registry()
                .update_live("t1", |_| Some(live(LiveState::Done, since_ms + 1)));
            let turns = state.registry().row("t1").unwrap().turns;
            (turns.finished, turns.seen)
        };
        // On screen: seen as it finishes. Hidden by the shell, which sets the supervisor's flag: unread.
        let shown = finish(1);
        sup.set_window_hidden(true);
        let hidden = finish(10);
        sup.set_window_hidden(false);
        sup.shutdown();
        assert_eq!(shown, (1, 1));
        assert_eq!(hidden, (2, 1));
    }

    /// #748: a new core ends every terminal, so a panic under a lock of them all is no reason for one.
    #[tokio::test]
    async fn a_panic_under_the_sessions_lock_ends_no_terminal() {
        let (_home, sup, events) = started().await;
        let session = Session::spawn("tpanic".into(), long_running()).unwrap();
        let state = sup.current_for_test().as_ref().unwrap().state.clone();
        state.insert_session(session.clone());
        sup.current_for_test()
            .as_ref()
            .unwrap()
            .panic_under_the_sessions_lock_for_test();
        assert!(!sup.check_and_restart().await);
        assert!(events.lock().unwrap().is_empty());
        assert!(!session.has_exited());
        assert_eq!(state.session("tpanic").unwrap().id(), "tpanic");
        sup.shutdown();
        assert!(
            exits_within(&session, Duration::from_secs(2)).await,
            "the session was not ended"
        );
    }

    #[tokio::test]
    async fn a_restart_ends_the_old_cores_sessions() {
        let (_home, sup, _events) = started().await;
        let session = Session::spawn("told".into(), long_running()).unwrap();
        sup.current_for_test()
            .as_ref()
            .unwrap()
            .state
            .insert_session(session.clone());
        stop_server(&sup).await;
        assert!(sup.check_and_restart().await);
        assert!(
            exits_within(&session, Duration::from_secs(2)).await,
            "the session was not ended"
        );
        sup.shutdown();
    }

    #[tokio::test]
    async fn a_window_blur_clears_the_focus_the_ui_reported() {
        let (_home, sup, _events) = started().await;
        let view = {
            let current = sup.current_for_test();
            let state = &current.as_ref().unwrap().state;
            state.report_view(stackade_protocol::api::UiView {
                window_focused: true,
                visible_tabs: vec!["t1".into()],
                main_tab: None,
                selected_tab: None,
            });
            state.view()
        };
        sup.window_blurred();
        assert!(!view.borrow().window_focused);
        assert_eq!(view.borrow().visible_tabs, ["t1"]);
        sup.shutdown();
    }

    #[tokio::test]
    async fn stops_after_three_restarts_in_a_minute() {
        let (_home, sup, events) = started().await;
        for _ in 0..3 {
            stop_server(&sup).await;
            assert!(sup.check_and_restart().await);
        }
        stop_server(&sup).await;
        assert!(!sup.check_and_restart().await);
        assert!(sup.endpoint().is_none());
        assert_eq!(events.lock().unwrap().last(), Some(&CoreEvent::Failed));
        assert!(!sup.check_and_restart().await, "a failed supervisor stays stopped");
    }
}
