//! Decides when StackADE tells the user something: an OS banner, a sound, a taskbar flash. The core decides
//! (`engine`) and words the banners (`copy`); the app shell shows and plays what it is handed.

pub mod clock;
pub mod copy;
pub mod engine;

use crate::registry::now_ms;
use serde::Serialize;
use std::sync::Arc;

/// Which sound the app plays. Each is distinct, so the sound alone says what happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SoundKind {
    NeedsYou,
    Escalation,
    Done,
    SubagentDone,
    Error,
}

/// What clicking a banner does: open the session, or open it at the request to look at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BannerAction {
    Open,
    Review,
}

/// An OS banner. The text never shows a command that a person must look at in the window.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Banner {
    pub title: String,
    pub body: String,
    pub meta: String,
    pub action: BannerAction,
    /// The session a click opens. None for a batch: a click opens the window only.
    pub tab_id: Option<String>,
}

/// One thing to tell the user. Any part may be absent: a muted sound with a banner, a flash alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotifyRequest {
    pub banner: Option<Banner>,
    pub sound: Option<SoundKind>,
    pub flash: bool,
}

/// Where the core hands what it decided. Called from the notifier's task: it must not block.
pub type NotifySink = Arc<dyn Fn(NotifyRequest) + Send + Sync>;

/// How often the notifier looks even when nothing changed: batch windows, held permissions and
/// reminders end by time, not by an event.
const TICK: std::time::Duration = std::time::Duration::from_millis(250);

/// Starts the notifier on the current runtime: it watches the sessions, the UI's view and the clock,
/// and calls `sink` for each thing the engine decides. The settings come from the core's memory, never
/// the disk. Ended by aborting the returned handle.
pub fn spawn(state: crate::server::AppState, sink: NotifySink) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut registry = state.registry().subscribe();
        let mut view = state.view();
        let mut engine = engine::Engine::new();
        engine.set_view(state.effective_view(), std::time::Instant::now());
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                changed = registry.changed() => if changed.is_err() { return },
                changed = view.changed() => if changed.is_err() { return },
                _ = tick.tick() => {}
            }
            let now = std::time::Instant::now();
            view.borrow_and_update();
            registry.borrow_and_update();
            let (snapshot, waits) = state.registry().snapshot_to_tell();
            let minute = clock::local_minute_of_day();
            let wall_ms = now_ms();
            for request in poll(&state, &mut engine, &snapshot, &waits, minute, now, wall_ms) {
                sink(request);
            }
        }
    })
}

fn poll(
    state: &crate::server::AppState,
    engine: &mut engine::Engine,
    snapshot: &stackade_protocol::api::SessionsSnapshot,
    waits: &crate::registry::ReportedWaits,
    minute: u16,
    now: std::time::Instant,
    wall_ms: u64,
) -> Vec<NotifyRequest> {
    // Check the shell's flag on every tick, even when the webview reports nothing new.
    // Recorded for the view that held until now too: a look that finds the window left says it was in front until now.
    engine.note_front(wall_ms, now);
    engine.set_view(state.effective_view(), now);
    engine.note_front(wall_ms, now);
    let holds = state.holds().views();
    let settings = state.notify_settings();
    // A harness launched from the launcher runs in a shell that stays when it exits: only the registry's end mark
    // knows, and a change to it is not broadcast, so it is read on every tick.
    let launched_exited: std::collections::HashSet<String> = snapshot
        .sessions
        .iter()
        .filter(|s| state.registry().harness_running(&s.tab_id) == Some(false))
        .map(|s| s.tab_id.clone())
        .collect();
    // A launched own agent whose program is a supported harness's shows that harness's status (#420); the rows carry
    // only the own agent, and a change to it is not broadcast either.
    let own_hooks: std::collections::HashMap<String, String> = snapshot
        .sessions
        .iter()
        .filter_map(|s| Some((s.tab_id.clone(), state.registry().own_agent_hooks(&s.tab_id)?)))
        .collect();
    let mut requests = engine.observe(
        snapshot,
        waits,
        &holds,
        &launched_exited,
        &own_hooks,
        &settings,
        minute,
        now,
    );
    requests.extend(engine.tick(&settings, minute, now));
    if state.notify_paused() {
        engine.discard_pending();
        requests.clear();
    }
    requests
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::AppState;
    use stackade_protocol::api::{
        CommandState, LiveState, LiveStatus, SessionInfo, SessionState, SessionsSnapshot, UiView,
    };
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// The notifier's look at rows whose waits all have their words.
    fn poll(
        state: &AppState,
        engine: &mut engine::Engine,
        snapshot: &SessionsSnapshot,
        minute: u16,
        now: Instant,
    ) -> Vec<NotifyRequest> {
        // These rows' times are small numbers, so the window was in front before any of them.
        super::poll(state, engine, snapshot, &Default::default(), minute, now, 0)
    }

    fn snapshot(state: LiveState, since_ms: u64) -> SessionsSnapshot {
        SessionsSnapshot {
            sessions: vec![SessionInfo {
                tab_id: "t1".into(),
                name: "s1".into(),
                agent: Some("claude".into()),
                harness: Some("claude".into()),
                profile_id: "p".into(),
                cwd: String::new(),
                current_dir: None,
                ssh: None,
                project: String::new(),
                current_project: None,
                subfolder: String::new(),
                mode: None,
                state: SessionState::Running,
                command: CommandState::Unknown,
                paused: false,
                foreground: None,
                activity: None,
                status_note: None,
                muted: false,
                elevated: false,
                attention: None,
                stuck: None,
                live: Some(LiveStatus {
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
                }),
                preset: None,
                ports: Vec::new(),
                script: None,
                setup: None,
                references: None,
                turns: Default::default(),
                generation: None,
            }],
            closed: Vec::new(),
            shell_panel: None,
            conversations: Vec::new(),
        }
    }

    #[test]
    fn nothing_is_delivered_while_paused_and_nothing_replays_after_resume() {
        let home = tempfile::tempdir().unwrap();
        let paused = Arc::new(AtomicBool::new(true));
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![])
            .with_notification_flags(paused.clone(), Default::default());
        let start = Instant::now();
        let mut engine = engine::Engine::starting_at(start);
        let at = |secs| start + Duration::from_secs(secs);
        assert!(poll(&state, &mut engine, &snapshot(LiveState::Working, 1), 720, at(0)).is_empty());
        let wait = snapshot(LiveState::NeedsPermission, 2);
        assert!(poll(&state, &mut engine, &wait, 720, at(1)).is_empty());
        // The batch window expires during the pause.
        assert!(poll(&state, &mut engine, &wait, 720, at(2)).is_empty());
        assert!(poll(&state, &mut engine, &wait, 720, at(6)).is_empty());
        paused.store(false, Ordering::SeqCst);
        assert!(poll(&state, &mut engine, &wait, 720, at(7)).is_empty());
        // State kept advancing: the still-open wait can get its one-minute reminder.
        let reminder = poll(&state, &mut engine, &wait, 720, at(63));
        assert_eq!(reminder.len(), 1);
        assert_eq!(reminder[0].sound, Some(SoundKind::Escalation));
        poll(&state, &mut engine, &snapshot(LiveState::Working, 3), 720, at(64));
        let fresh = poll(&state, &mut engine, &snapshot(LiveState::NeedsQuestion, 4), 720, at(67));
        assert_eq!(fresh.len(), 1);
        assert!(fresh[0].banner.is_some());
        assert_eq!(fresh[0].sound, Some(SoundKind::NeedsYou));
        assert!(fresh[0].flash);
    }

    #[test]
    fn resuming_right_after_a_permission_does_not_replay_it() {
        let home = tempfile::tempdir().unwrap();
        let paused = Arc::new(AtomicBool::new(true));
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![])
            .with_notification_flags(paused.clone(), Default::default());
        let start = Instant::now();
        let mut engine = engine::Engine::starting_at(start);
        poll(&state, &mut engine, &snapshot(LiveState::Working, 1), 720, start);
        let wait = snapshot(LiveState::NeedsPermission, 2);
        assert!(poll(&state, &mut engine, &wait, 720, start + Duration::from_secs(1)).is_empty());
        paused.store(false, Ordering::SeqCst);
        assert!(poll(&state, &mut engine, &wait, 720, start + Duration::from_secs(2)).is_empty());
        let reminder = poll(&state, &mut engine, &wait, 720, start + Duration::from_secs(63));
        assert_eq!(reminder.len(), 1);
        assert_eq!(reminder[0].sound, Some(SoundKind::Escalation));
    }

    #[test]
    fn resuming_before_a_batch_deadline_does_not_replay_it() {
        let home = tempfile::tempdir().unwrap();
        let paused = Arc::new(AtomicBool::new(true));
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![])
            .with_notification_flags(paused.clone(), Default::default());
        let start = Instant::now();
        let mut engine = engine::Engine::starting_at(start);
        let mut snap = snapshot(LiveState::Working, 1);
        let mut second = snap.sessions[0].clone();
        second.tab_id = "t2".into();
        snap.sessions.push(second);
        poll(&state, &mut engine, &snap, 720, start);
        for row in &mut snap.sessions {
            let live = row.live.as_mut().unwrap();
            live.state = LiveState::NeedsQuestion;
            live.since_ms = 2;
        }
        assert!(poll(&state, &mut engine, &snap, 720, start + Duration::from_secs(1)).is_empty());
        paused.store(false, Ordering::SeqCst);
        assert!(poll(&state, &mut engine, &snap, 720, start + Duration::from_secs(5)).is_empty());
    }

    /// #810: the notifier records when the window was in front by the clock that dates the rows, also on the look that
    /// finds it left. A Stop the registry held back then says nothing when its row reads Done.
    #[test]
    fn a_done_dated_while_the_window_was_in_front_says_nothing_after_it_is_left() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        let view = |window_focused| UiView {
            window_focused,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        };
        let start = Instant::now();
        let mut engine = engine::Engine::starting_at(start);
        let mut look = |state_of: LiveState, since_ms: u64, secs: u64| {
            let rows = snapshot(state_of, since_ms);
            let now = start + Duration::from_secs(secs);
            super::poll(&state, &mut engine, &rows, &Default::default(), 720, now, secs * 1_000)
        };
        state.report_view(view(true));
        assert!(look(LiveState::Working, 1, 40).is_empty());
        state.report_view(view(false));
        assert!(look(LiveState::Done, 40_500, 42).is_empty());
        assert!(look(LiveState::Working, 50_000, 50).is_empty());
        let told = look(LiveState::Done, 80_000, 80);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].sound, Some(SoundKind::Done));
    }

    /// Looks at a tab whose window was in front until 41 s, when the PC's clock said 1,001,000 ms: what it read at `secs`, the
    /// state the row has then and since when, and the sounds that makes.
    fn sounds_after_leaving(looks: &[(u64, u64, LiveState, u64, &[SoundKind])], why: &str) {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        let start = Instant::now();
        let mut engine = engine::Engine::starting_at(start);
        let mut look = |secs: u64, wall_ms: u64, rows: &SessionsSnapshot| {
            let now = start + Duration::from_secs(secs);
            super::poll(&state, &mut engine, rows, &Default::default(), 720, now, wall_ms)
        };
        let mut row = snapshot(LiveState::Working, 1);
        for (secs, window_focused) in [(1, true), (40, true), (41, false)] {
            state.report_view(UiView {
                window_focused,
                visible_tabs: Vec::new(),
                main_tab: None,
                selected_tab: None,
            });
            assert!(look(secs, 960_000 + secs * 1_000, &row).is_empty(), "{why}");
        }
        for (secs, wall_ms, state_of, since_ms, sounds) in looks {
            row = snapshot(*state_of, *since_ms);
            let told = look(*secs, *wall_ms, &row);
            let heard: Vec<_> = told.iter().filter_map(|t| t.sound).collect();
            assert_eq!(&heard, sounds, "{why}, at {secs} s");
            assert!(told.iter().all(|t| t.banner.is_some()), "{why}, at {secs} s");
        }
    }

    /// The PC's clock set back after the window was left: what comes then is dated before the window was last in front, and
    /// is told as ever, with its reminder. So is a wait that the clock's first look finds already.
    #[test]
    fn a_clock_set_back_after_the_window_was_left_hides_nothing() {
        use LiveState::{Done, NeedsPermission, Working};
        sounds_after_leaving(
            &[
                (50, 410_000, NeedsPermission, 410_000, &[SoundKind::NeedsYou]),
                (51, 411_000, NeedsPermission, 410_000, &[]),
                (111, 471_000, NeedsPermission, 410_000, &[SoundKind::Escalation]),
                (120, 480_000, Working, 480_000, &[]),
                (200, 560_000, Done, 559_900, &[SoundKind::Done]),
                // Set back once more.
                (210, 100_000, NeedsPermission, 99_900, &[SoundKind::NeedsYou]),
            ],
            "ten minutes back",
        );
        // A small step back still tells what came long enough before the window was left from what comes now (#810).
        sounds_after_leaving(&[(43, 1_000_000, Done, 996_000, &[])], "three seconds back");
    }

    /// Set forward it hides nothing and tells nothing again.
    #[test]
    fn a_clock_set_forward_after_the_window_was_left_tells_each_thing_once() {
        use LiveState::{Done, NeedsPermission, Working};
        sounds_after_leaving(
            &[
                (50, 1_010_000, NeedsPermission, 1_010_000, &[SoundKind::NeedsYou]),
                (51, 1_611_000, NeedsPermission, 1_010_000, &[]),
                (111, 1_671_000, NeedsPermission, 1_010_000, &[SoundKind::Escalation]),
                (180, 1_740_000, NeedsPermission, 1_010_000, &[]),
                (190, 1_750_000, Working, 1_750_000, &[]),
                (200, 1_760_000, Done, 1_759_900, &[SoundKind::Done]),
            ],
            "ten minutes forward",
        );
        let came_before_it = &[SoundKind::NeedsYou];
        sounds_after_leaving(
            &[(43, 1_603_000, NeedsPermission, 1_002_900, came_before_it)],
            "after the window was left",
        );
        sounds_after_leaving(&[(43, 1_603_000, Done, 1_000_900, &[])], "in front");
    }

    /// #810: a command that called while the window was in front, and calls again once it is left, is told then: once, with
    /// its one reminder. Its row keeps the first call's time, also where "Command Finished" took its place in between.
    #[test]
    fn a_call_that_comes_again_after_the_window_is_left_is_told_once() {
        use crate::pty::Mark;
        for (why, between) in [("it runs on", vec![]), ("it ended", vec![Mark::Finished(Some(0))])] {
            let home = tempfile::tempdir().unwrap();
            let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
            let reg = state.registry();
            reg.reserve("sh", launched("sh", None));
            let mark = |mark: Mark| {
                // Later than the last look by the clock that dates the calls.
                std::thread::sleep(Duration::from_millis(5));
                reg.mark("sh", mark, &state.effective_view());
            };
            let view = |window_focused| UiView {
                window_focused,
                visible_tabs: vec!["other".into()],
                main_tab: Some("other".into()),
                selected_tab: None,
            };
            let start = Instant::now();
            let mut engine = engine::Engine::starting_at(start);
            let mut look = |secs| {
                let (rows, waits) = reg.snapshot_to_tell();
                let now = start + Duration::from_secs(secs);
                super::poll(&state, &mut engine, &rows, &waits, 720, now, now_ms())
            };
            let since = || reg.row("sh").unwrap().attention.map(|a| a.since_ms);
            state.report_view(view(true));
            mark(Mark::Executed);
            assert!(look(0).is_empty());
            mark(Mark::Bell);
            let first = since();
            assert!(first.is_some());
            assert!(look(1).is_empty(), "{why}: in front");
            for other in between {
                mark(other);
            }
            state.report_view(view(false));
            assert!(look(2).is_empty(), "{why}: leaving");
            mark(Mark::Notify(Some("Approve?".into())));
            let told = look(3);
            assert_eq!(told.len(), 1, "{why}: {told:?}");
            assert_eq!(told[0].sound, Some(SoundKind::NeedsYou));
            assert_eq!(told[0].banner.as_ref().unwrap().body, "Approve?");
            assert_eq!(since(), first, "{why}: the row's time");
            for secs in [4, 10, 40] {
                mark(Mark::Notify(None));
                assert!(look(secs).is_empty(), "{why}: rings at {secs}");
            }
            let reminder = look(63);
            assert_eq!(reminder.len(), 1, "{why}");
            assert_eq!(reminder[0].sound, Some(SoundKind::Escalation));
            mark(Mark::Notify(None));
            assert!(look(64).is_empty());
            assert!(look(200).is_empty(), "{why}: one reminder");
        }
    }

    #[test]
    fn a_view_report_clears_seen_attention_unless_the_window_is_hidden() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        state.registry().reserve(
            "t1",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "pwsh".into(),
                agent: None,
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        let view = UiView {
            window_focused: true,
            visible_tabs: vec!["t1".into()],
            main_tab: None,
            selected_tab: None,
        };
        let attention = || state.registry().snapshot().sessions[0].attention.clone();
        state
            .registry()
            .mark("t1", crate::pty::Mark::Notify(None), &state.effective_view());
        state.set_window_hidden(true);
        state.report_view(view.clone());
        assert!(attention().is_some());
        state.set_window_hidden(false);
        state.report_view(view);
        assert_eq!(attention(), None);
    }

    #[test]
    fn a_bells_attention_on_a_covered_or_scrolled_up_tab_stays_until_it_is_seen() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        state.registry().reserve(
            "t1",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "pwsh".into(),
                agent: Some("codex".into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        // The main area draws t1 in a focused window, but scrolled up or covered: not in `visible_tabs`.
        let covered = UiView {
            window_focused: true,
            visible_tabs: Vec::new(),
            main_tab: Some("t1".into()),
            selected_tab: None,
        };
        let attention = || state.registry().snapshot().sessions[0].attention.clone();
        state.report_view(covered.clone());
        state
            .registry()
            .mark("t1", crate::pty::Mark::Bell, &state.effective_view());
        assert!(attention().is_some());
        state.report_view(UiView {
            window_focused: false,
            ..covered.clone()
        });
        state.report_view(covered.clone());
        assert!(attention().is_some());
        state.report_view(UiView {
            visible_tabs: vec!["t1".into()],
            ..covered
        });
        assert_eq!(attention(), None);
    }

    #[test]
    fn a_hidden_window_has_no_tab_in_view() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        let view = UiView {
            window_focused: true,
            visible_tabs: vec!["t1".into()],
            main_tab: None,
            selected_tab: None,
        };
        state.report_view(view.clone());
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut engine = engine::Engine::starting_at(start);
        let working = snapshot(LiveState::Working, 1);
        assert!(poll(&state, &mut engine, &working, 720, at(0)).is_empty());
        state.set_window_hidden(true);
        assert!(poll(&state, &mut engine, &working, 720, at(1)).is_empty());
        state.report_view(view.clone());
        assert!(!state.effective_view().window_focused);
        assert!(state.effective_view().visible_tabs.is_empty());
        assert!(poll(&state, &mut engine, &working, 720, at(20)).is_empty());
        let done = poll(&state, &mut engine, &snapshot(LiveState::Done, 2), 720, at(32));
        assert_eq!(done.len(), 1);
        assert!(done[0].banner.is_some());
        assert_eq!(done[0].sound, Some(SoundKind::Done));
        state.set_window_hidden(false);
        assert_eq!(state.effective_view(), view);
        assert!(poll(&state, &mut engine, &snapshot(LiveState::Working, 3), 720, at(33)).is_empty());
        assert!(poll(&state, &mut engine, &snapshot(LiveState::Done, 4), 720, at(64)).is_empty());
    }

    fn launched(tab: &str, agent: Option<&str>) -> crate::registry::Relaunch {
        crate::registry::Relaunch {
            elevated: false,
            profile_id: "pwsh".into(),
            agent: agent.map(String::from),
            cwd: "C:/work".into(),
            mode: None,
            name: tab.into(),
            preset: None,
        }
    }

    /// A recognised harness gets no "needs you": its row and the tray show no attention, so its bell or OSC 9/777 raises
    /// none, launched as one or typed into a shell, and no banner, sound or flash. A supported harness's bell and a plain
    /// program's still do.
    #[test]
    fn a_recognised_harnesss_bell_or_notification_raises_no_attention_or_notification() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        let reg = state.registry();
        reg.reserve("grok", launched("grok", Some("grok")));
        reg.reserve("typed", launched("typed", None));
        let generation = reg.generation("typed").unwrap();
        reg.mark("typed", crate::pty::Mark::Executed, &state.effective_view());
        reg.set_foreground(
            "typed",
            generation,
            Some(stackade_protocol::api::Foreground {
                program: "grok".into(),
                command_line: None,
                agent: Some("grok".into()),
            }),
        );
        reg.reserve("codex", launched("codex", Some("codex")));
        reg.reserve("plain", launched("plain", None));
        reg.mark("plain", crate::pty::Mark::Executed, &state.effective_view());
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut engine = engine::Engine::starting_at(start);
        // The first look only records.
        assert!(poll(&state, &mut engine, &reg.snapshot(), 720, at(0)).is_empty());
        let attention = |tab: &str| {
            let rows = reg.snapshot().sessions;
            rows.into_iter().find(|s| s.tab_id == tab).unwrap().attention
        };
        for tab in ["grok", "typed"] {
            reg.mark(tab, crate::pty::Mark::Bell, &state.effective_view());
            reg.mark(
                tab,
                crate::pty::Mark::Notify(Some("Done?".into())),
                &state.effective_view(),
            );
            assert_eq!(attention(tab), None, "{tab}");
        }
        for secs in [1, 5, 70, 130] {
            assert!(
                poll(&state, &mut engine, &reg.snapshot(), 720, at(secs)).is_empty(),
                "{secs}"
            );
        }
        // A supported harness's bell and a plain program's are still "needs you". (The one earlier may also be
        // reminded of by then: only the tab's own banner is looked for.)
        for (tab, secs) in [("codex", 200), ("plain", 400)] {
            reg.mark(tab, crate::pty::Mark::Bell, &state.effective_view());
            assert!(attention(tab).is_some(), "{tab}");
            let told = poll(&state, &mut engine, &reg.snapshot(), 720, at(secs));
            let own = told
                .iter()
                .find(|r| r.banner.as_ref().and_then(|b| b.tab_id.as_deref()) == Some(tab));
            assert_eq!(own.and_then(|r| r.sound), Some(SoundKind::NeedsYou), "{tab}: {told:?}");
        }
    }

    /// A bell's attention from before a recognised harness came to the front goes with it: the row and the tray show
    /// none, so no reminder sound is left to come for it.
    #[test]
    fn attention_from_before_a_recognised_harness_came_to_the_front_leaves_no_reminder() {
        let home = tempfile::tempdir().unwrap();
        let state = AppState::new("t".into(), 1, vec![], home.path().into(), vec![]);
        let reg = state.registry();
        reg.reserve("shell", launched("shell", None));
        let generation = reg.generation("shell").unwrap();
        reg.mark("shell", crate::pty::Mark::Executed, &state.effective_view());
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut engine = engine::Engine::starting_at(start);
        // The first look only records.
        assert!(poll(&state, &mut engine, &reg.snapshot(), 720, at(0)).is_empty());
        reg.mark("shell", crate::pty::Mark::Bell, &state.effective_view());
        let told = poll(&state, &mut engine, &reg.snapshot(), 720, at(1));
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].sound, Some(SoundKind::NeedsYou));
        // A script starts Grok: nobody typed, so nothing else took the attention.
        reg.set_foreground(
            "shell",
            generation,
            Some(stackade_protocol::api::Foreground {
                program: "grok".into(),
                command_line: None,
                agent: Some("grok".into()),
            }),
        );
        for secs in [5, 70, 130, 400] {
            let told = poll(&state, &mut engine, &reg.snapshot(), 720, at(secs));
            assert!(told.is_empty(), "{secs}: {told:?}");
        }
        assert_eq!(reg.snapshot().sessions[0].attention, None);
    }
}
