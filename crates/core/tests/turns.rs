//! A terminal's turns through the local API: hook events count finished turns, the view report marks them seen, and
//! the Mark actions turn them unread or read. Read back from `GET /v1/sessions`, as every client reads them.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{LiveState, Turns};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;

/// A Claude Code version Marshell has recorded; pinned so no test runs a real `claude`.
const KNOWN: &str = "2.1.302";

fn sleeper_profile() -> marshell_protocol::api::Profile {
    marshell_protocol::api::Profile {
        id: "sleeper".into(),
        name: "Sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: marshell_protocol::api::ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

/// The versions of the other four CLIs' fixtures, pinned so no test runs a real one and each one's live status folds.
const CODEX: &str = "0.163.0";
const QWEN: &str = "0.26.5";
const AGY: &str = "1.4.7";
const COPILOT: &str = "1.0.106";

/// Where a Copilot CLI is "found": a name no real program has, so a Copilot session starts without one installed and
/// never looks in this machine's `%LOCALAPPDATA%\GitHubCopilotCLI`. Nothing runs it: the session's program is the
/// sleeper. Every other command finds nothing, as the empty tab PATH already gives.
fn copilot_stand_in(command: &str) -> Option<std::path::PathBuf> {
    (command == "copilot").then(|| std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("copilot-marshell-test.exe"))
}

fn state() -> AppState {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap().keep();
    let user_home = home.join("user");
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        vec![sleeper_profile()],
    )
    .with_agent_check(|_| true)
    .with_context_budget(Duration::from_secs(30))
    .with_tab_path(|| None)
    .with_claude_version(Some(KNOWN.into()))
    .with_claude_compact_paths(user_home.clone(), Vec::new())
    .with_codex_version(Some(CODEX.into()))
    .with_qwen_home(user_home.clone())
    .with_qwen_version(Some(QWEN.into()))
    .with_agy_home(user_home.clone())
    .with_agy_version(Some(AGY.into()))
    .with_copilot_home(user_home)
    .with_copilot_version(Some(COPILOT.into()))
    .with_agent_path(copilot_stand_in)
    .with_done_settle(SETTLE)
    .with_subagent_wait(Duration::from_millis(200));
    st.history().set_settle(Duration::from_millis(10));
    st
}

/// Claude Code's Done hold in these tests: long enough that a slow runner does not pass it between a Stop and the
/// next read.
const SETTLE: Duration = Duration::from_millis(600);

fn base(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// Starts the sleeper as `agent` (None: a plain shell) and returns its tab.
async fn start(app: &axum::Router, agent: Option<&str>) -> String {
    let body = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "sleeper", "agent": agent });
    let (status, text) = send(
        app,
        base("POST", "/v1/sessions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Sends one Claude Code hook event for `tab`.
async fn claude(app: &axum::Router, tab: &str, body: serde_json::Value) {
    hook(app, "claude", tab, body).await;
}

/// Sends one hook event of `agent` for `tab`, as its bridge does. Only Claude Code holds a Stop: every other CLI's
/// event has folded when the route answers.
async fn hook(app: &axum::Router, agent: &str, tab: &str, body: serde_json::Value) {
    let req = base("POST", "/v1/hook")
        .header("x-marshell-role", "event")
        .header("x-marshell-agent", agent)
        .header("x-marshell-tab", tab)
        .header("x-marshell-version", "0.0.0")
        .body(Body::from(body.to_string()))
        .unwrap();
    assert_eq!(send(app, req).await.0, StatusCode::NO_CONTENT);
}

/// A Copilot CLI body: Copilot's bodies carry no event name, and its bridge adds it from its `--event` flag.
fn copilot(name: &str, mut body: serde_json::Value) -> serde_json::Value {
    body["hook_event_name"] = name.into();
    body
}

/// Copilot CLI's `errorOccurred`, in the shape its research note records (`error{message,name}`, `recoverable`).
fn copilot_error(message: &str, recoverable: bool) -> serde_json::Value {
    copilot(
        "errorOccurred",
        serde_json::json!({
            "error": { "message": message, "name": "Error" },
            "errorContext": "model_call",
            "recoverable": recoverable,
        }),
    )
}

/// The row's state and phrase.
async fn live_of(app: &axum::Router, tab: &str) -> (LiveState, String) {
    let live = row(app, tab).await["live"].clone();
    (
        serde_json::from_value(live["state"].clone()).unwrap(),
        live["phrase"].as_str().unwrap_or_default().to_string(),
    )
}

fn event(name: &str) -> serde_json::Value {
    serde_json::json!({ "hook_event_name": name })
}

/// The tab's row as `GET /v1/sessions` shows it.
async fn row(app: &axum::Router, tab: &str) -> serde_json::Value {
    let (status, text) = send(app, base("GET", "/v1/sessions").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    let snapshot: serde_json::Value = serde_json::from_str(&text).unwrap();
    snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap()
}

/// The tab's turns as a client reads them: an absent field is no turn yet.
async fn turns(app: &axum::Router, tab: &str) -> Turns {
    match row(app, tab).await.get("turns") {
        Some(turns) => serde_json::from_value(turns.clone()).unwrap(),
        None => Turns::default(),
    }
}

async fn live_state(app: &axum::Router, tab: &str) -> LiveState {
    serde_json::from_value(row(app, tab).await["live"]["state"].clone()).unwrap()
}

/// Waits for the tab's finished count to reach `finished`, or five seconds.
async fn finished(app: &axum::Router, tab: &str, finished: u32) -> Turns {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let turns = turns(app, tab).await;
        if turns.finished >= finished || Instant::now() > deadline {
            return turns;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Reports the view as the app does: window focus, the tabs drawn at their last line, and the main area's tab.
async fn view(app: &axum::Router, focused: bool, visible: &[&str], main: Option<&str>) {
    let body = serde_json::json!({ "window_focused": focused, "visible_tabs": visible, "main_tab": main });
    let req = base("PUT", "/v1/ui/view")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    assert_eq!(send(app, req).await.0, StatusCode::NO_CONTENT);
}

/// One finished turn on `tab`: a prompt, a Stop, and the hold settled.
async fn finish_a_turn(app: &axum::Router, tab: &str) -> Turns {
    let before = turns(app, tab).await.finished;
    claude(app, tab, event("UserPromptSubmit")).await;
    claude(app, tab, event("Stop")).await;
    let after = finished(app, tab, before + 1).await;
    assert_eq!(after.finished, before + 1, "the Stop never settled");
    after
}

/// Posts one of the Mark actions: `path` under `/v1/sessions`. Returns the status and the body.
async fn mark(app: &axum::Router, path: &str) -> (StatusCode, String) {
    send(
        app,
        base("POST", &format!("/v1/sessions/{path}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await
}

fn all_read(finished: u32) -> Turns {
    Turns {
        finished,
        seen: finished,
        oldest_unread_ms: None,
    }
}

/// Ends the sleeper so the test leaves no process behind.
fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

#[tokio::test]
async fn a_stop_counts_once_it_shows_after_its_hold() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    claude(&app, &tab, event("UserPromptSubmit")).await;
    claude(&app, &tab, event("Stop")).await;
    // Held: the row still reads Working, and nothing has finished.
    assert_eq!(turns(&app, &tab).await, Turns::default());
    let after = finished(&app, &tab, 1).await;
    let state = live_state(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(state, LiveState::Done);
    assert_eq!((after.finished, after.seen), (1, 0));
    assert!(after.oldest_unread_ms.is_some());
}

#[tokio::test]
async fn a_stop_cut_short_by_newer_work_does_not_count() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    claude(&app, &tab, event("UserPromptSubmit")).await;
    claude(&app, &tab, event("Stop")).await;
    claude(&app, &tab, event("UserPromptSubmit")).await;
    tokio::time::sleep(SETTLE * 2).await;
    let after = turns(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(after, Turns::default());
}

#[tokio::test]
async fn a_stop_that_waited_for_subagents_counts_when_the_wait_settles() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    claude(&app, &tab, event("UserPromptSubmit")).await;
    claude(
        &app,
        &tab,
        serde_json::json!({ "hook_event_name": "SubagentStart", "agent_id": "a" }),
    )
    .await;
    claude(
        &app,
        &tab,
        serde_json::json!({ "hook_event_name": "Stop", "background_tasks": [
            { "id": "a", "type": "subagent", "status": "running" }
        ] }),
    )
    .await;
    claude(
        &app,
        &tab,
        serde_json::json!({ "hook_event_name": "SubagentStop", "agent_id": "a" }),
    )
    .await;
    // Still waiting: no turn has finished.
    assert_eq!(turns(&app, &tab).await, Turns::default());
    let after = finished(&app, &tab, 1).await;
    let state = live_state(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(state, LiveState::Done);
    assert_eq!((after.finished, after.seen), (1, 0));
}

#[tokio::test]
async fn a_view_report_sees_a_tab_only_in_a_focused_shown_window_that_lists_it() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    let first = finish_a_turn(&app, &tab).await;
    assert_eq!((first.finished, first.seen), (1, 0));

    // The window has no focus.
    view(&app, false, &[&tab], Some(&tab)).await;
    let unfocused = turns(&app, &tab).await;
    // The main area draws it, but scrolled up or covered: it isn't in `visible_tabs`.
    view(&app, true, &[], Some(&tab)).await;
    let not_listed = turns(&app, &tab).await;
    // The window is hidden to the tray: the shell's word wins over the webview's last report.
    st.set_window_hidden(true);
    view(&app, true, &[&tab], Some(&tab)).await;
    let hidden = turns(&app, &tab).await;
    st.set_window_hidden(false);
    view(&app, true, &[&tab], Some(&tab)).await;
    let seen = turns(&app, &tab).await;
    stop(&st, &tab);

    for kept in [unfocused, not_listed, hidden] {
        assert_eq!(kept, first);
    }
    assert_eq!(
        seen,
        Turns {
            finished: 1,
            seen: 1,
            oldest_unread_ms: None
        }
    );
}

#[tokio::test]
async fn a_turn_that_finishes_on_screen_is_seen_at_once() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    // The app reports a view only when it changes: this one holds through the turn.
    view(&app, true, &[&tab], Some(&tab)).await;
    let on_screen = finish_a_turn(&app, &tab).await;
    view(&app, false, &[&tab], Some(&tab)).await;
    let away = finish_a_turn(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(
        (on_screen.finished, on_screen.seen, on_screen.oldest_unread_ms),
        (1, 1, None)
    );
    assert_eq!((away.finished, away.seen), (2, 1));
    assert!(away.oldest_unread_ms.is_some());
}

#[tokio::test]
async fn a_turn_that_finishes_after_the_window_is_hidden_or_blurred_stays_unread() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    // The last report listed the tab in a focused window; the shell then hides the window, with no new report.
    view(&app, true, &[&tab], Some(&tab)).await;
    st.set_window_hidden(true);
    let hidden = finish_a_turn(&app, &tab).await;
    st.set_window_hidden(false);
    view(&app, true, &[&tab], Some(&tab)).await;
    // The shell sees the window lose focus, with no new report either.
    st.window_blurred();
    let blurred = finish_a_turn(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!((hidden.finished, hidden.seen), (1, 0));
    assert_eq!((blurred.finished, blurred.seen), (2, 1));
}

/// The state with the shell's word on whether the window is in front, which the test moves through the flag.
fn state_in_front() -> (AppState, Arc<AtomicBool>) {
    let front = Arc::new(AtomicBool::new(true));
    let probe = front.clone();
    let st = state().with_window_in_front(Arc::new(move || probe.load(Ordering::SeqCst)));
    (st, front)
}

#[tokio::test]
async fn a_focused_report_the_shells_blur_overtook_does_not_see_a_turn_that_finishes_after_it() {
    let (st, front) = state_in_front();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    view(&app, true, &[&tab], Some(&tab)).await;
    // The person alt-tabs away just as the webview sends a focused report: the shell's blur lands first.
    front.store(false, Ordering::SeqCst);
    st.window_blurred();
    view(&app, true, &[&tab], Some(&tab)).await;
    let away = finish_a_turn(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!((away.finished, away.seen), (1, 0));
    assert!(away.oldest_unread_ms.is_some());
}

#[tokio::test]
async fn a_focused_report_that_lands_while_the_window_is_behind_does_not_see_a_turn_that_finished_before_it() {
    let (st, front) = state_in_front();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    view(&app, true, &[&tab], Some(&tab)).await;
    front.store(false, Ordering::SeqCst);
    st.window_blurred();
    let away = finish_a_turn(&app, &tab).await;
    // The webview's focused report, built before the person left, lands only now.
    view(&app, true, &[&tab], Some(&tab)).await;
    let after = turns(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!((away.finished, away.seen), (1, 0));
    assert_eq!(after, away);
}

#[tokio::test]
async fn a_window_back_in_front_sees_a_turn_whether_its_report_lands_before_or_after() {
    let (st, front) = state_in_front();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    view(&app, true, &[&tab], Some(&tab)).await;
    front.store(false, Ordering::SeqCst);
    st.window_blurred();
    view(&app, false, &[&tab], Some(&tab)).await;
    // Back in front, then the webview's focused report.
    front.store(true, Ordering::SeqCst);
    view(&app, true, &[&tab], Some(&tab)).await;
    let report_after = finish_a_turn(&app, &tab).await;
    front.store(false, Ordering::SeqCst);
    st.window_blurred();
    // The focused report lands while another window is still in front, and the window comes back with no new one.
    view(&app, true, &[&tab], Some(&tab)).await;
    front.store(true, Ordering::SeqCst);
    let report_before = finish_a_turn(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(report_after, all_read(1));
    assert_eq!(report_before, all_read(2));
}

#[tokio::test]
async fn a_stop_failure_counts_and_an_interrupt_does_not() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("claude")).await;
    claude(&app, &tab, event("UserPromptSubmit")).await;
    // Esc: Claude Code sends no Stop, and its idle prompt finds the turn still busy.
    claude(
        &app,
        &tab,
        serde_json::json!({ "hook_event_name": "Notification", "notification_type": "idle_prompt" }),
    )
    .await;
    let interrupted = (live_state(&app, &tab).await, turns(&app, &tab).await);
    claude(&app, &tab, event("UserPromptSubmit")).await;
    claude(
        &app,
        &tab,
        serde_json::json!({ "hook_event_name": "StopFailure", "error": "rate_limit" }),
    )
    .await;
    let failed = (live_state(&app, &tab).await, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(interrupted, (LiveState::Idle, Turns::default()));
    assert_eq!(failed.0, LiveState::Error);
    assert_eq!((failed.1.finished, failed.1.seen), (1, 0));
}

#[tokio::test]
async fn mark_unread_holds_until_the_main_area_shows_something_else_and_comes_back() {
    let st = state();
    let app = router(st.clone());
    let a = start(&app, Some("claude")).await;
    let b = start(&app, Some("claude")).await;
    view(&app, true, &[&a], Some(&a)).await;
    finish_a_turn(&app, &a).await;
    assert_eq!(turns(&app, &a).await, all_read(1));
    let finished_at = {
        // The finish time Mark unread puts back is the last turn's.
        view(&app, false, &[&a], Some(&a)).await;
        let unread = finish_a_turn(&app, &a).await;
        view(&app, true, &[&a], Some(&a)).await;
        assert_eq!(turns(&app, &a).await, all_read(2));
        unread.oldest_unread_ms
    };

    assert_eq!(mark(&app, &format!("{a}/unread")).await.0, StatusCode::NO_CONTENT);
    let marked = turns(&app, &a).await;
    // On screen all along, through focus loss, the tray, scrolling up and back, and repeated reports.
    view(&app, true, &[&a], Some(&a)).await;
    view(&app, false, &[&a], Some(&a)).await;
    st.set_window_hidden(true);
    view(&app, true, &[&a], Some(&a)).await;
    st.set_window_hidden(false);
    view(&app, true, &[], Some(&a)).await;
    view(&app, true, &[&a], Some(&a)).await;
    let held = turns(&app, &a).await;
    // Another terminal in the main area, then this one again: the hold is over and the turn is seen.
    view(&app, true, &[&b], Some(&b)).await;
    let away = turns(&app, &a).await;
    view(&app, true, &[&a], Some(&a)).await;
    let back = turns(&app, &a).await;
    stop(&st, &a);
    stop(&st, &b);

    let unread = Turns {
        finished: 2,
        seen: 1,
        oldest_unread_ms: finished_at,
    };
    assert_eq!(marked, unread);
    assert_eq!(held, unread);
    assert_eq!(away, unread);
    assert_eq!(back, all_read(2));
}

#[tokio::test]
async fn a_hiding_view_over_the_main_area_releases_the_hold_and_a_turn_while_held_stays_unread() {
    let st = state();
    let app = router(st.clone());
    let a = start(&app, Some("claude")).await;
    view(&app, true, &[&a], Some(&a)).await;
    finish_a_turn(&app, &a).await;
    assert_eq!(mark(&app, &format!("{a}/unread")).await.0, StatusCode::NO_CONTENT);
    // A turn that finishes on screen while the hold lasts is not seen either.
    let during = finish_a_turn(&app, &a).await;
    // Settings covers the main area: it names nothing. Then the terminal is back.
    view(&app, true, &[], None).await;
    let covered = turns(&app, &a).await;
    view(&app, true, &[&a], Some(&a)).await;
    let back = turns(&app, &a).await;
    stop(&st, &a);
    assert_eq!((during.finished, during.seen), (2, 0));
    assert_eq!((covered.finished, covered.seen), (2, 0));
    assert_eq!(back, all_read(2));
}

#[tokio::test]
async fn mark_unread_of_a_terminal_off_screen_is_read_when_it_is_shown() {
    let st = state();
    let app = router(st.clone());
    let a = start(&app, Some("claude")).await;
    let b = start(&app, Some("claude")).await;
    view(&app, true, &[&a], Some(&a)).await;
    finish_a_turn(&app, &a).await;
    view(&app, true, &[&b], Some(&b)).await;
    // From the row menu, while another terminal is on screen.
    assert_eq!(mark(&app, &format!("{a}/unread")).await.0, StatusCode::NO_CONTENT);
    let marked = turns(&app, &a).await;
    view(&app, true, &[&a], Some(&a)).await;
    let shown = turns(&app, &a).await;
    stop(&st, &a);
    stop(&st, &b);
    assert_eq!((marked.finished, marked.seen), (1, 0));
    assert_eq!(shown, all_read(1));
}

#[tokio::test]
async fn mark_unread_is_refused_for_a_terminal_with_no_finished_turn() {
    let st = state();
    let app = router(st.clone());
    let shell = start(&app, None).await;
    let working = start(&app, Some("claude")).await;
    claude(&app, &working, event("UserPromptSubmit")).await;
    let plain = mark(&app, &format!("{shell}/unread")).await;
    let busy = mark(&app, &format!("{working}/unread")).await;
    let unknown = mark(&app, "t-none/unread").await;
    let unknown_read = mark(&app, "t-none/read").await;
    let after = (turns(&app, &shell).await, turns(&app, &working).await);
    stop(&st, &shell);
    stop(&st, &working);
    assert_eq!(
        plain,
        (StatusCode::CONFLICT, "This terminal has no finished turn.".into())
    );
    assert_eq!(busy.0, StatusCode::CONFLICT);
    assert_eq!(unknown.0, StatusCode::NOT_FOUND);
    assert_eq!(unknown_read.0, StatusCode::NOT_FOUND);
    assert_eq!(after, (Turns::default(), Turns::default()));
}

/// Opens the shell panel's shell and returns its tab. It stays in the panel, off the terminal list.
async fn open_panel(app: &axum::Router) -> String {
    let body = serde_json::json!({ "cols": 80, "rows": 24 });
    let (status, text) = send(
        app,
        base("POST", "/v1/shell-panel")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Adopts the panel's shell as a tab, as "Open in a pane" or an agent started in it does, and returns its tab.
async fn adopt_panel(app: &axum::Router) -> String {
    let (status, text) = send(app, base("POST", "/v1/shell-panel/adopt").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// `GET /v1/sessions` whole.
async fn snapshot(app: &axum::Router) -> serde_json::Value {
    let (status, text) = send(app, base("GET", "/v1/sessions").body(Body::empty()).unwrap()).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_str(&text).unwrap()
}

/// The shell panel's turns as a client reads them from `GET /v1/sessions`: None while the panel has no shell, or while
/// its shell is not `tab`.
async fn panel_turns(app: &axum::Router, tab: &str) -> Option<Turns> {
    let panel = snapshot(app).await.get("shell_panel").cloned()?;
    (panel["tab_id"] == tab).then(|| serde_json::from_value(panel["turns"].clone()).unwrap())
}

/// One finished turn in the panel's shell, not yet adopted: a prompt, a Stop, and the hold settled.
async fn finish_a_panel_turn(app: &axum::Router, tab: &str) -> Option<Turns> {
    let before = panel_turns(app, tab).await.map_or(0, |t| t.finished);
    claude(app, tab, event("UserPromptSubmit")).await;
    claude(app, tab, event("Stop")).await;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let turns = panel_turns(app, tab).await;
        if turns.as_ref().is_some_and(|t| t.finished > before) || Instant::now() > deadline {
            return turns;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// The finished and seen counts, None while there is no panel shell to read.
fn counts(turns: &Option<Turns>) -> Option<(u32, u32)> {
    turns.as_ref().map(|t| (t.finished, t.seen))
}

#[tokio::test]
async fn the_shell_panels_turns_count_are_seen_on_screen_cleared_by_mark_all_and_carried_into_its_row() {
    let st = state();
    let app = router(st.clone());
    let panel = open_panel(&app).await;
    let listed = snapshot(&app).await["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|s| s["tab_id"] == panel.as_str());
    // Off screen: the window is focused, but only the main area's terminal is drawn.
    view(&app, true, &[], None).await;
    let off_screen = finish_a_panel_turn(&app, &panel).await;
    // The panel open and drawn at its last line.
    view(&app, true, &[&panel], None).await;
    let shown = panel_turns(&app, &panel).await;
    view(&app, true, &[], None).await;
    let again = finish_a_panel_turn(&app, &panel).await;
    assert_eq!(mark(&app, "read").await.0, StatusCode::NO_CONTENT);
    let all_read_now = panel_turns(&app, &panel).await;
    let last = finish_a_panel_turn(&app, &panel).await;
    let adopted = adopt_panel(&app).await;
    let row = turns(&app, &adopted).await;
    let after = snapshot(&app).await.get("shell_panel").cloned();
    stop(&st, &panel);

    assert!(!listed, "the panel's shell is on the terminal list");
    assert_eq!(counts(&off_screen), Some((1, 0)));
    assert!(off_screen.unwrap().oldest_unread_ms.is_some());
    assert_eq!(shown, Some(all_read(1)));
    assert_eq!(counts(&again), Some((2, 1)));
    assert_eq!(all_read_now, Some(all_read(2)));
    assert_eq!(counts(&last), Some((3, 2)));
    // Adopting carries the turns over: the row's dot is only for the turn nobody saw.
    assert_eq!(adopted, panel);
    assert_eq!((row.finished, row.seen), (3, 2));
    assert_eq!(after, None);
}

#[tokio::test]
async fn a_stop_held_in_the_panel_when_it_is_adopted_counts_in_its_row() {
    let st = state();
    let app = router(st.clone());
    let panel = open_panel(&app).await;
    claude(&app, &panel, event("UserPromptSubmit")).await;
    claude(&app, &panel, event("Stop")).await;
    // Adopted while the Stop is still held (`SETTLE`): the hold settles in the row.
    let adopted = adopt_panel(&app).await;
    let after = finished(&app, &adopted, 1).await;
    let state = live_state(&app, &adopted).await;
    stop(&st, &adopted);

    assert_eq!((after.finished, after.seen), (1, 0));
    assert_eq!(state, LiveState::Done);
}

#[tokio::test]
async fn a_subagent_wait_in_the_panel_when_it_is_adopted_counts_in_its_row() {
    let st = state();
    let app = router(st.clone());
    let panel = open_panel(&app).await;
    let subagent = |event: &str, id: &str| serde_json::json!({ "hook_event_name": event, "agent_id": id });
    claude(&app, &panel, event("UserPromptSubmit")).await;
    claude(&app, &panel, subagent("SubagentStart", "a")).await;
    claude(&app, &panel, subagent("SubagentStart", "b")).await;
    claude(
        &app,
        &panel,
        serde_json::json!({ "hook_event_name": "Stop", "background_tasks": [
            { "id": "a", "type": "subagent", "status": "running" },
            { "id": "b", "type": "subagent", "status": "running" }
        ] }),
    )
    .await;
    // Adopted while the main turn waits for two subagents: the row goes on waiting for both.
    let adopted = adopt_panel(&app).await;
    claude(&app, &adopted, subagent("SubagentStop", "a")).await;
    // Well past the 200 ms wait: with `b` still running, nothing has finished.
    tokio::time::sleep(Duration::from_millis(600)).await;
    let one_left = turns(&app, &adopted).await;
    claude(&app, &adopted, subagent("SubagentStop", "b")).await;
    let after = finished(&app, &adopted, 1).await;
    let state = live_state(&app, &adopted).await;
    stop(&st, &adopted);

    assert_eq!(one_left, Turns::default());
    assert_eq!((after.finished, after.seen), (1, 0));
    assert_eq!(state, LiveState::Done);
}

#[tokio::test]
async fn the_shell_panels_turns_go_with_its_shell_when_it_exits() {
    let st = state();
    let app = router(st.clone());
    let panel = open_panel(&app).await;
    let unread = finish_a_panel_turn(&app, &panel).await;
    stop(&st, &panel);
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut after = snapshot(&app).await.get("shell_panel").cloned();
    while after.is_some() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
        after = snapshot(&app).await.get("shell_panel").cloned();
    }

    assert_eq!(counts(&unread), Some((1, 0)));
    assert_eq!(after, None);
}

#[tokio::test]
async fn mark_read_and_mark_all_read_clear_unread_on_muted_terminals() {
    let st = state();
    let app = router(st.clone());
    let a = start(&app, Some("claude")).await;
    let muted = start(&app, Some("claude")).await;
    let req = base("PUT", &format!("/v1/sessions/{muted}/muted"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(r#"{"muted":true}"#))
        .unwrap();
    assert_eq!(send(&app, req).await.0, StatusCode::NO_CONTENT);
    for tab in [&a, &muted] {
        finish_a_turn(&app, tab).await;
    }
    let before = [turns(&app, &a).await, turns(&app, &muted).await];

    assert_eq!(mark(&app, &format!("{muted}/read")).await.0, StatusCode::NO_CONTENT);
    let one = [turns(&app, &muted).await, turns(&app, &a).await];
    assert_eq!(mark(&app, "read").await.0, StatusCode::NO_CONTENT);
    let all = [turns(&app, &a).await, turns(&app, &muted).await];
    for tab in [&a, &muted] {
        stop(&st, tab);
    }

    assert!(before.iter().all(|t| (t.finished, t.seen) == (1, 0)), "{before:?}");
    assert_eq!(one[0], all_read(1));
    assert_eq!((one[1].finished, one[1].seen), (1, 0));
    assert_eq!(all, [all_read(1), all_read(1)]);
}

#[tokio::test]
async fn mark_read_ends_a_mark_unread_hold() {
    let st = state();
    let app = router(st.clone());
    let a = start(&app, Some("claude")).await;
    view(&app, true, &[&a], Some(&a)).await;
    finish_a_turn(&app, &a).await;
    assert_eq!(mark(&app, &format!("{a}/unread")).await.0, StatusCode::NO_CONTENT);
    assert_eq!(mark(&app, &format!("{a}/read")).await.0, StatusCode::NO_CONTENT);
    // No hold is left: the next turn on screen is seen at once.
    let next = finish_a_turn(&app, &a).await;
    stop(&st, &a);
    assert_eq!(next, all_read(2));
}

#[tokio::test]
async fn copilots_unrecoverable_error_counts_as_a_failed_turn_and_its_row_stays_idle_with_the_words() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("copilot")).await;
    hook(&app, "copilot", &tab, copilot_prompt()).await;
    // A recoverable error is Copilot retrying: the turn goes on.
    hook(&app, "copilot", &tab, copilot_error("Rate limited, retrying", true)).await;
    let recoverable = (live_of(&app, &tab).await.0, turns(&app, &tab).await);
    hook(&app, "copilot", &tab, copilot_error("Model unavailable", false)).await;
    let failed = (live_of(&app, &tab).await, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(recoverable, (LiveState::Working, Turns::default()));
    assert_eq!(failed.0, (LiveState::Idle, "Model unavailable".to_string()));
    assert_eq!((failed.1.finished, failed.1.seen), (1, 0));
}

#[tokio::test]
async fn copilots_unrecoverable_error_with_no_turn_running_finishes_no_turn() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("copilot")).await;
    // At startup, before any event, then between prompts after sessionStart.
    hook(&app, "copilot", &tab, copilot_error("Model unavailable", false)).await;
    let startup = (live_of(&app, &tab).await, turns(&app, &tab).await);
    hook(&app, "copilot", &tab, copilot("sessionStart", serde_json::json!({}))).await;
    hook(&app, "copilot", &tab, copilot_error("Model unavailable", false)).await;
    let idle = (live_of(&app, &tab).await, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(
        startup,
        ((LiveState::Idle, "Model unavailable".to_string()), Turns::default())
    );
    assert_eq!(
        idle,
        ((LiveState::Idle, "Model unavailable".to_string()), Turns::default())
    );
}

/// Sends `agent`'s prompt then `end` to a fresh tab, and answers the row's state and its turns after the end.
async fn one_turn(agent: &str, prompt: serde_json::Value, end: serde_json::Value) -> (LiveState, Turns) {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some(agent)).await;
    hook(&app, agent, &tab, prompt).await;
    let working = turns(&app, &tab).await;
    hook(&app, agent, &tab, end).await;
    let after = (live_of(&app, &tab).await.0, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(working, Turns::default(), "{agent}: a prompt finished a turn");
    after
}

fn one_unread(after: &(LiveState, Turns)) -> (u32, u32, bool) {
    (after.1.finished, after.1.seen, after.1.oldest_unread_ms.is_some())
}

#[tokio::test]
async fn codexs_stop_counts_and_its_interrupt_does_not() {
    let done = one_turn("codex", event("UserPromptSubmit"), event("Stop")).await;
    let interrupted = one_turn("codex", event("UserPromptSubmit"), event("Interrupt")).await;
    assert_eq!(done.0, LiveState::Done);
    assert_eq!(one_unread(&done), (1, 0, true));
    assert_eq!(interrupted, (LiveState::Idle, Turns::default()));
}

#[tokio::test]
async fn qwens_stop_and_stop_failure_each_count() {
    let done = one_turn("qwen", event("UserPromptSubmit"), event("Stop")).await;
    let failed = one_turn(
        "qwen",
        event("UserPromptSubmit"),
        serde_json::json!({ "hook_event_name": "StopFailure", "error": "rate_limit" }),
    )
    .await;
    assert_eq!(done.0, LiveState::Done);
    assert_eq!(one_unread(&done), (1, 0, true));
    assert_eq!(failed.0, LiveState::Error);
    assert_eq!(one_unread(&failed), (1, 0, true));
}

#[tokio::test]
async fn antigravitys_stop_and_its_stop_with_an_error_each_count() {
    let prompt = || serde_json::json!({ "hook_event_name": "PreInvocation", "invocationNum": 0 });
    // agy's own Stop carries `"error": ""` when the turn went well.
    let done = one_turn(
        "antigravity",
        prompt(),
        serde_json::json!({ "hook_event_name": "Stop", "error": "" }),
    )
    .await;
    let failed = one_turn(
        "antigravity",
        prompt(),
        serde_json::json!({ "hook_event_name": "Stop", "error": "Model quota exceeded" }),
    )
    .await;
    assert_eq!(done.0, LiveState::Done);
    assert_eq!(one_unread(&done), (1, 0, true));
    assert_eq!(failed.0, LiveState::Error);
    assert_eq!(one_unread(&failed), (1, 0, true));
}

#[tokio::test]
async fn copilots_agent_stop_counts() {
    let done = one_turn("copilot", copilot_prompt(), copilot_stop()).await;
    assert_eq!(done.0, LiveState::Done);
    assert_eq!(one_unread(&done), (1, 0, true));
}

#[tokio::test]
async fn a_shell_tab_where_an_agent_was_typed_counts_its_turns() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, None).await;
    // What the foreground watcher records when `codex` is typed at the shell's prompt.
    let generation = st.registry().generation(&tab).unwrap();
    st.registry().set_foreground(
        &tab,
        generation,
        Some(marshell_protocol::api::Foreground {
            program: "codex".into(),
            command_line: None,
            agent: Some("codex".into()),
        }),
    );
    hook(&app, "codex", &tab, event("UserPromptSubmit")).await;
    hook(&app, "codex", &tab, event("Stop")).await;
    let after = (live_of(&app, &tab).await.0, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(after.0, LiveState::Done);
    assert_eq!(one_unread(&after), (1, 0, true));
}

/// Copilot's prompt event.
fn copilot_prompt() -> serde_json::Value {
    copilot("userPromptSubmitted", serde_json::json!({}))
}

/// Copilot's per-turn Done.
fn copilot_stop() -> serde_json::Value {
    copilot("agentStop", serde_json::json!({ "stopReason": "end_turn" }))
}

// Copilot 1.0.106 sends no `agentStop` after a failed turn (`docs/research/2026-12-04-copilot-error-order.md`), and no
// version seen sends `recoverable: false`; both orders are still held to one turn.

#[tokio::test]
async fn copilots_agent_stop_after_an_unrecoverable_error_is_the_same_turn() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("copilot")).await;
    hook(&app, "copilot", &tab, copilot_prompt()).await;
    hook(&app, "copilot", &tab, copilot_error("Model unavailable", false)).await;
    hook(&app, "copilot", &tab, copilot_stop()).await;
    let after = (live_of(&app, &tab).await, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(after.0, (LiveState::Idle, "Model unavailable".to_string()));
    assert_eq!((after.1.finished, after.1.seen), (1, 0));
}

#[tokio::test]
async fn copilots_unrecoverable_error_after_agent_stop_is_the_same_turn_and_the_next_turn_counts() {
    let st = state();
    let app = router(st.clone());
    let tab = start(&app, Some("copilot")).await;
    hook(&app, "copilot", &tab, copilot_prompt()).await;
    hook(&app, "copilot", &tab, copilot_stop()).await;
    hook(&app, "copilot", &tab, copilot_error("Model unavailable", false)).await;
    let after = (live_of(&app, &tab).await, turns(&app, &tab).await);
    // A new prompt and its agentStop are the next turn.
    hook(&app, "copilot", &tab, copilot_prompt()).await;
    hook(&app, "copilot", &tab, copilot_stop()).await;
    let next = (live_of(&app, &tab).await.0, turns(&app, &tab).await);
    stop(&st, &tab);
    assert_eq!(after.0, (LiveState::Idle, "Model unavailable".to_string()));
    assert_eq!((after.1.finished, after.1.seen), (1, 0));
    assert_eq!(next.0, LiveState::Done);
    assert_eq!((next.1.finished, next.1.seen), (2, 0));
}

#[tokio::test]
async fn the_mark_actions_are_refused_without_the_bearer() {
    let app = router(state());
    for path in ["/v1/sessions/t1/unread", "/v1/sessions/t1/read", "/v1/sessions/read"] {
        let req = Request::builder()
            .method("POST")
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(send(&app, req).await.0, StatusCode::UNAUTHORIZED, "{path}");
    }
}
