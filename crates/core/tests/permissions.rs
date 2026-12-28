//! A harness's permission request is passed on at once (#715): it asks in its own terminal, and the row says that it needs
//! the person. The routes that answer a held one stay until the window's card goes (#238); `hold` opens one for them.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use stackade_core::hooks::holds::{Hold, Outcome};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{LiveState, SessionMode};
use std::time::Duration;
use tokio::sync::oneshot::Receiver;
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;

fn app() -> (axum::Router, AppState) {
    app_on(PORT)
}

/// An app whose tabs `t0` to `t2` are plain shell tabs that run Claude Code in the foreground.
fn app_on(port: u16) -> (axum::Router, AppState) {
    app_running(port, "0.163.0", "claude")
}

/// An app whose tabs run Codex, and whose Codex version is pinned, so no test runs the `codex --version` on this machine.
fn app_with_codex(codex_version: &str) -> (axum::Router, AppState) {
    app_running(PORT, codex_version, "codex")
}

/// An app whose tabs `t0` to `t2` are plain shell tabs with `agent` in the foreground.
fn app_running(port: u16, codex_version: &str, agent: &str) -> (axum::Router, AppState) {
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(
        TOKEN.into(),
        port,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_codex_version(Some(codex_version.into()))
    .with_agent_path(|_| None);
    // A row with no process: enough for a request to name an open tab.
    for tab in ["t0", "t1", "t2"] {
        st.registry().reserve(
            tab,
            stackade_core::registry::Relaunch {
                elevated: false,
                profile_id: "none".into(),
                agent: None,
                cwd: String::new(),
                mode: None,
                name: tab.into(),
                preset: None,
            },
        );
        assert!(st.registry().mark_hook_agent(tab, agent, None));
    }
    (router(st.clone()), st)
}

fn base(method: &str, path: &str) -> axum::http::request::Builder {
    base_on(PORT, method, path)
}

fn base_on(port: u16, method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{port}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

fn hook_request(port: u16, role: &str, agent: &str, tab: Option<&str>, body: &serde_json::Value) -> Request<Body> {
    let mut b = base_on(port, "POST", "/v1/hook")
        .header("x-stackade-role", role)
        .header("x-stackade-agent", agent)
        .header("x-stackade-version", "0.0.0");
    if let Some(t) = tab {
        b = b.header("x-stackade-tab", t);
    }
    b.body(Body::from(body.to_string())).unwrap()
}

/// Posts `agent`'s permission request `body` from `tab`, and checks that it is answered at once with nothing (204, so the
/// bridge prints nothing and the harness asks in its own terminal) and that none is held.
async fn passes_on(port: u16, app: &axum::Router, agent: &str, tab: Option<&str>, body: &serde_json::Value) {
    let request = app.clone().oneshot(hook_request(port, "permission", agent, tab, body));
    let answer = tokio::time::timeout(Duration::from_secs(5), request)
        .await
        .unwrap_or_else(|_| panic!("{agent} in {tab:?}: the request was held"))
        .unwrap();
    assert_eq!(answer.status(), StatusCode::NO_CONTENT, "{agent} in {tab:?}");
    let bytes = axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap();
    assert!(
        bytes.is_empty(),
        "{agent} in {tab:?}: {}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(pending_on(port, app).await.is_empty(), "{agent} in {tab:?}");
}

async fn passes(app: &axum::Router, agent: &str, tab: Option<&str>, body: &serde_json::Value) {
    passes_on(PORT, app, agent, tab, body).await;
}

/// Posts `agent`'s hook event `body` from `tab`.
async fn event(app: &axum::Router, agent: &str, tab: &str, body: serde_json::Value) {
    let request = hook_request(PORT, "event", agent, Some(tab), &body);
    let answer = app.clone().oneshot(request).await.unwrap();
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
}

/// Holds a request for `tab`, which no harness's request is any more, for the routes that answer one: they go with the
/// window's card (#238). It is held while the `Hold` lives.
fn hold(st: &AppState, agent: &str, tab: &str, request: serde_json::Value) -> (Hold, Receiver<Outcome>) {
    st.holds().open(Some(tab.into()), agent.into(), request)
}

async fn json_of(res: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn pending(app: &axum::Router) -> Vec<serde_json::Value> {
    pending_on(PORT, app).await
}

async fn pending_on(port: u16, app: &axum::Router) -> Vec<serde_json::Value> {
    let res = app
        .clone()
        .oneshot(base_on(port, "GET", "/v1/permissions").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    match json_of(res).await {
        serde_json::Value::Array(a) => a,
        other => panic!("not an array: {other}"),
    }
}

/// The id of the one request held.
async fn the_rid(app: &axum::Router) -> String {
    let held = pending(app).await;
    assert_eq!(held.len(), 1, "{held:?}");
    rid_of(&held[0])
}

fn rid_of(entry: &serde_json::Value) -> String {
    entry["rid"].as_str().unwrap().to_string()
}

async fn post_to(app: &axum::Router, path: &str, body: &str) -> (StatusCode, String) {
    let res = app
        .clone()
        .oneshot(base("POST", path).body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn bash_request() -> serde_json::Value {
    serde_json::json!({"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"npm test"}})
}

fn codex_request(command: &str) -> serde_json::Value {
    serde_json::json!({"hook_event_name":"PermissionRequest","tool_name":"Bash",
        "tool_input":{"command":command,"description":"Allow running the requested command?"}})
}

fn row_of(st: &AppState, tab: &str) -> stackade_protocol::api::SessionInfo {
    st.registry().row(tab).unwrap()
}

fn live_of(st: &AppState, tab: &str) -> stackade_protocol::api::LiveStatus {
    row_of(st, tab).live.unwrap()
}

/// Whether the row says that it needs the person, with what the harness wants to run.
fn assert_needs_you(st: &AppState, tab: &str, command: &str) {
    let live = live_of(st, tab);
    assert_eq!(live.state, LiveState::NeedsPermission, "{tab}");
    assert!(live.phrase.starts_with("Wants to Run"), "{tab}: {}", live.phrase);
    assert_eq!(live.detail.as_deref(), Some(command), "{tab}");
}

// ---- What a request does now (#715) ----

/// Claude Code's and Codex's request is answered at once with nothing, whatever mode the tab was launched in, and the
/// row says that it needs the person, with what the harness wants to do.
#[tokio::test]
async fn a_request_is_passed_on_at_once_in_every_mode_and_the_row_needs_you() {
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(TOKEN.into(), PORT, Vec::new(), home, Vec::new())
        .with_claude_version(Some("2.1.302".into()))
        .with_codex_version(Some("0.163.0".into()))
        .with_agent_path(|_| None);
    let app = router(st.clone());
    for (agent, request) in asking_harnesses() {
        for mode in [
            SessionMode::Manual,
            SessionMode::Plan,
            SessionMode::AutoEdit,
            SessionMode::FullAuto,
            SessionMode::DontAsk,
            SessionMode::Bypass,
        ] {
            let tab = format!("{agent}-{mode:?}");
            st.registry().reserve(
                &tab,
                stackade_core::registry::Relaunch {
                    elevated: false,
                    profile_id: "none".into(),
                    agent: Some(agent.into()),
                    cwd: String::new(),
                    mode: Some(mode),
                    name: tab.clone(),
                    preset: None,
                },
            );
            passes(&app, agent, Some(&tab), &request).await;
            assert_needs_you(&st, &tab, "npm test");
        }
    }
    assert!(st.permission_views().is_empty());
}

/// Codex's request on a version StackADE has no status for is passed on too; the row keeps its note and guesses nothing.
#[tokio::test]
async fn a_codex_request_of_an_unrecorded_version_is_passed_on() {
    let (app, st) = app_with_codex("0.170.0-alpha.1");
    passes(&app, "codex", Some("t1"), &codex_request("npm test")).await;
    let row = row_of(&st, "t1");
    assert!(row.live.is_none(), "{:?}", row.live);
    assert!(row.status_note.is_some());
}

/// A second request, once the person answered the first with a key, is a new wait with its own time: nothing told
/// StackADE of the answer, so the row said "needs you" all along.
#[tokio::test]
async fn a_request_after_an_answer_is_a_new_wait() {
    for (agent, request) in asking_harnesses() {
        let (app, st) = app_running(PORT, "0.163.0", agent);
        passes(&app, agent, Some("t1"), &request).await;
        let first = live_of(&st, "t1").since_ms;
        assert!(st.registry().awaits_answer("t1"), "{agent}");
        tokio::time::sleep(Duration::from_millis(20)).await;
        st.registry().note_input("t1");
        assert!(!st.registry().awaits_answer("t1"), "{agent}: answered");
        assert_needs_you(&st, "t1", "npm test");
        tokio::time::sleep(Duration::from_millis(20)).await;
        passes(&app, agent, Some("t1"), &request).await;
        assert!(live_of(&st, "t1").since_ms > first, "{agent}: a new wait");
        assert!(st.registry().awaits_answer("t1"), "{agent}: the second question");
    }
}

fn ran(command: &str) -> serde_json::Value {
    serde_json::json!({"hook_event_name":"PostToolUse","tool_name":"Bash","tool_input":{"command":command}})
}

/// Whether the row says plain Working, with nothing of what was asked.
fn assert_plain_working(st: &AppState, tab: &str, case: &str) {
    let live = live_of(st, tab);
    assert_eq!(
        (live.state, live.phrase.as_str(), live.detail),
        (LiveState::Working, "Working", None),
        "{case}"
    );
    assert!(!st.registry().awaits_answer(tab), "{case}");
}

/// #719: neither harness reports the person's answer, so the key that gives one is what turns the row: to plain Working,
/// with no word of the command, or of a yes or a no.
#[tokio::test]
async fn an_answer_key_turns_a_permission_request_to_plain_working() {
    for (agent, request) in asking_harnesses() {
        for key in [&b"\r"[..], b"\x1b", b"1", b"2", b"9", b"0"] {
            let (app, st) = app_running(PORT, "0.163.0", agent);
            passes(&app, agent, Some("t1"), &request).await;
            let asked = live_of(&st, "t1").since_ms;
            tokio::time::sleep(Duration::from_millis(5)).await;
            st.typed_in_terminal("t1", key);
            assert_plain_working(&st, "t1", &format!("{agent}: {key:?}"));
            assert!(live_of(&st, "t1").since_ms > asked, "{agent}: {key:?}");
        }
    }
}

/// The harness's next event sets the row as it does with no answer between: the answered call's result reads Thinking, not
/// the word the answer left.
#[tokio::test]
async fn the_next_event_after_an_answer_sets_the_row_as_before() {
    for (agent, request) in asking_harnesses() {
        for (next, state, phrase) in [
            (ran("npm test"), LiveState::Working, "Thinking"),
            (
                serde_json::json!({"hook_event_name":"UserPromptSubmit"}),
                LiveState::Working,
                "Thinking",
            ),
            (
                serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Edit","tool_input":{"file_path":"a.rs"}}),
                LiveState::Working,
                if agent == "claude" { "Editing File" } else { "Working" },
            ),
        ] {
            let (app, st) = app_running(PORT, "0.163.0", agent);
            passes(&app, agent, Some("t1"), &request).await;
            st.typed_in_terminal("t1", b"\r");
            event(&app, agent, "t1", next.clone()).await;
            let live = live_of(&st, "t1");
            assert_eq!((live.state, live.phrase.as_str()), (state, phrase), "{agent}: {next}");
        }
    }
}

/// A key that answers nothing, a paste, and what the terminal sends by itself leave the row as it is.
#[tokio::test]
async fn a_key_that_is_no_answer_leaves_the_request_on_the_row() {
    let inputs = [
        &b"\x1b[A"[..],
        b"\x1b[B",
        b"\x1bOB",
        b"\x1b[1;2C",
        b"\t",
        b"\x1b[Z",
        b"y",
        b" ",
        b"\x1b\r",
        b"\x1b1",
        b"\x1b[I",
        b"\x1b[O",
        b"\x1b[<35;10;5M",
        b"\x1b[<0;10;5M",
        b"\x1b[12;40R",
        b"\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\",
        b"\x1b[200~1\x1b[201~",
        b"\x1b[200~yes\r\x1b[201~",
        b"12",
    ];
    for (agent, request) in asking_harnesses() {
        for input in inputs {
            let (app, st) = app_running(PORT, "0.163.0", agent);
            passes(&app, agent, Some("t1"), &request).await;
            let asked = live_of(&st, "t1");
            tokio::time::sleep(Duration::from_millis(5)).await;
            st.typed_in_terminal("t1", input);
            assert_eq!(live_of(&st, "t1"), asked, "{agent}: {input:?}");
            // The answer after it ends the request all the same.
            st.typed_in_terminal("t1", b"\r");
            assert_plain_working(&st, "t1", &format!("{agent}: {input:?}, then Enter"));
        }
    }
}

/// An arrow and Tab only move in the prompt, so the question they moved in stays open: what runs beside it leaves the row
/// as it is, as before the key.
#[tokio::test]
async fn a_request_stays_open_while_the_person_moves_in_its_prompt() {
    for (agent, request) in asking_harnesses() {
        for step in [&b"\x1b[A"[..], b"\x1b[B", b"\x1bOA", b"\x1bOD", b"\x1b[1;5C", b"\t"] {
            let (app, st) = app_running(PORT, "0.163.0", agent);
            passes(&app, agent, Some("t1"), &request).await;
            let asked = live_of(&st, "t1");
            st.typed_in_terminal("t1", step);
            event(&app, agent, "t1", ran("cargo check")).await;
            assert_eq!(live_of(&st, "t1"), asked, "{agent}: {step:?}");
            assert!(st.registry().awaits_answer("t1"), "{agent}: {step:?}");
        }
    }
}

/// With several requests open an answer key ends them all: which one it answered can't be known. The harness's next word
/// sets the row, its next request included.
#[tokio::test]
async fn an_answer_key_ends_every_open_request() {
    for (agent, request) in asking_harnesses() {
        for key in [&b"\r"[..], b"\x1b", b"1"] {
            let (app, st) = app_running(PORT, "0.163.0", agent);
            for command in ["npm test", "cargo check", "ls"] {
                let mut request = request.clone();
                request["tool_input"]["command"] = command.into();
                passes(&app, agent, Some("t1"), &request).await;
            }
            st.typed_in_terminal("t1", key);
            assert_plain_working(&st, "t1", &format!("{agent}: {key:?}"));
            event(&app, agent, "t1", ran("cargo check")).await;
            assert_eq!(live_of(&st, "t1").phrase, "Thinking", "{agent}: {key:?}");
            passes(&app, agent, Some("t1"), &request).await;
            assert_needs_you(&st, "t1", "npm test");
            assert!(st.registry().awaits_answer("t1"), "{agent}: {key:?}");
        }
    }
}

/// Text may have answered any of several requests, and says no more of the rest: the harness's next event sets the row,
/// as before.
#[tokio::test]
async fn the_next_event_sets_the_row_once_text_was_typed() {
    for (agent, request) in asking_harnesses() {
        let (app, st) = app_running(PORT, "0.163.0", agent);
        passes(&app, agent, Some("t1"), &request).await;
        passes(&app, agent, Some("t1"), &request).await;
        st.typed_in_terminal("t1", b"y");
        assert_needs_you(&st, "t1", "npm test");
        assert!(!st.registry().awaits_answer("t1"), "{agent}: StackADE types again");
        event(&app, agent, "t1", ran("cargo check")).await;
        assert_eq!(live_of(&st, "t1").phrase, "Thinking", "{agent}");
    }
}

/// Claude Code's `permission_prompt` notification comes seconds after its request, and may come after the answer: it asks
/// nothing new, whatever ran since. The next request does.
#[tokio::test]
async fn a_late_permission_prompt_does_not_ask_again() {
    let late = || serde_json::json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
    let (app, st) = app();
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    st.typed_in_terminal("t1", b"\r");
    event(&app, "claude", "t1", late()).await;
    assert_plain_working(&st, "t1", "right after the answer");
    let read = serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"a.rs"}});
    event(&app, "claude", "t1", read).await;
    event(&app, "claude", "t1", late()).await;
    let live = live_of(&st, "t1");
    assert_eq!((live.state, live.phrase.as_str()), (LiveState::Working, "Reading File"));
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    assert_needs_you(&st, "t1", "npm test");
    assert!(st.registry().awaits_answer("t1"));
    // The answered call may have run before it comes.
    st.typed_in_terminal("t1", b"1");
    event(&app, "claude", "t1", ran("npm test")).await;
    event(&app, "claude", "t1", late()).await;
    let live = live_of(&st, "t1");
    assert_eq!((live.state, live.phrase.as_str()), (LiveState::Working, "Thinking"));
}

/// Where more than one request was open at the answer, the notification may be of the next one's prompt, so it asks.
#[tokio::test]
async fn the_notification_asks_again_where_several_requests_were_open() {
    let (app, st) = app();
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    st.typed_in_terminal("t1", b"\r");
    assert_plain_working(&st, "t1", "both");
    // The guard compares the key's time with the wait's, in milliseconds.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let notice = serde_json::json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
    event(&app, "claude", "t1", notice).await;
    assert_eq!(live_of(&st, "t1").state, LiveState::NeedsPermission);
    assert!(st.registry().awaits_answer("t1"));
}

/// An answered request takes no later one's notification with it: a wait that only the notification tells is told.
#[tokio::test]
async fn the_notification_of_a_request_after_an_answered_one_asks() {
    let (app, st) = app();
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    st.typed_in_terminal("t1", b"\r");
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    // Text gives the row to the next event, though the prompt is still open.
    st.typed_in_terminal("t1", b"j");
    let read = serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"a.rs"}});
    event(&app, "claude", "t1", read).await;
    assert_eq!(live_of(&st, "t1").state, LiveState::Working);
    // The guard compares the key's time with the wait's, in milliseconds.
    tokio::time::sleep(Duration::from_millis(5)).await;
    let notice = serde_json::json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
    event(&app, "claude", "t1", notice).await;
    assert_eq!(live_of(&st, "t1").state, LiveState::NeedsPermission);
    assert!(st.registry().awaits_answer("t1"));
}

/// Claude Code's own question, as its two hooks tell it: the call, and the permission request it sends for it too
/// (`docs/research/2026-10-28-marshell-cli-live-check.md`, 9).
async fn ask_a_question(app: &axum::Router) {
    let mut question =
        serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[]}});
    event(app, "claude", "t1", question.clone()).await;
    question["hook_event_name"] = "PermissionRequest".into();
    passes(app, "claude", Some("t1"), &question).await;
}

/// A question of the harness's own can have several steps, so no answer to one ends it, nor a request open beside it: the
/// row says it until its call ran, whose result carries the answers beside what was asked.
#[tokio::test]
async fn an_answer_key_leaves_a_question_that_is_no_permission_request() {
    for beside in [false, true] {
        let (app, st) = app();
        if beside {
            passes(&app, "claude", Some("t1"), &bash_request()).await;
        }
        ask_a_question(&app).await;
        let asked = live_of(&st, "t1");
        assert_eq!(
            (asked.state, asked.phrase.as_str()),
            (LiveState::NeedsQuestion, "Has a Question")
        );
        for key in [&b"1"[..], b"\r", b"use port 3"] {
            tokio::time::sleep(Duration::from_millis(5)).await;
            st.typed_in_terminal("t1", key);
            let notice = serde_json::json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
            event(&app, "claude", "t1", notice).await;
            event(&app, "claude", "t1", ran("ls")).await;
            assert_eq!(live_of(&st, "t1"), asked, "{key:?}");
            assert!(st.registry().awaits_answer("t1"), "{key:?}: a step may be left");
        }
        let answered = serde_json::json!({"hook_event_name":"PostToolUse","tool_name":"AskUserQuestion",
            "tool_input":{"questions":[],"answers":{"Which one?":"The first"}}});
        event(&app, "claude", "t1", answered).await;
        if beside {
            assert_needs_you(&st, "t1", "npm test");
        } else {
            let live = live_of(&st, "t1");
            assert_eq!((live.state, live.phrase.as_str()), (LiveState::Working, "Thinking"));
        }
        assert_eq!(st.registry().awaits_answer("t1"), beside);
    }
}

/// Without a status (live status off, or a version whose events StackADE can't read) the kept request alone says that it
/// is a question: a key that answers one step leaves it open, and it ends as it does with a status.
#[tokio::test]
async fn an_answer_key_leaves_a_question_open_on_a_row_with_no_status() {
    let result = serde_json::json!({"hook_event_name":"PostToolUse","tool_name":"AskUserQuestion",
        "tool_input":{"questions":[],"answers":{"Which one?":"The first"}}});
    let ends = [
        Some(result),
        Some(serde_json::json!({"hook_event_name":"UserPromptSubmit"})),
        Some(serde_json::json!({"hook_event_name":"Stop","background_tasks":[]})),
        None,
    ];
    for unreadable in [false, true] {
        for end in &ends {
            let case = format!("unreadable: {unreadable}, {end:?}");
            let (app, st) = app();
            if unreadable {
                assert!(st.registry().set_unreadable("t1", "Can't read it"), "{case}");
            } else {
                let off = serde_json::json!({ "appearance": {}, "status_off": ["claude"] });
                let put = base("PUT", "/v1/settings")
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(off.to_string()))
                    .unwrap();
                assert_eq!(app.clone().oneshot(put).await.unwrap().status(), StatusCode::OK);
            }
            ask_a_question(&app).await;
            assert_eq!(row_of(&st, "t1").live, None, "{case}");
            // Nothing of the turn ends it before a key was typed.
            event(&app, "claude", "t1", serde_json::json!({"hook_event_name":"Stop"})).await;
            for key in [&b"1"[..], b"\r", b"use port 3"] {
                tokio::time::sleep(Duration::from_millis(5)).await;
                st.typed_in_terminal("t1", key);
                assert!(st.registry().awaits_answer("t1"), "{case}, {key:?}: a step may be left");
            }
            match end {
                Some(body) => event(&app, "claude", "t1", body.clone()).await,
                None => st.typed_in_terminal("t1", b"\x1b"),
            }
            assert!(!st.registry().awaits_answer("t1"), "{case}: it is over");
        }
    }
}

/// Esc dismisses a question with no event, and any request open beside it: StackADE types there again at once, and the row
/// keeps the question's words until the next event.
#[tokio::test]
async fn esc_gives_a_question_to_the_next_event() {
    for beside in [false, true] {
        let (app, st) = app();
        if beside {
            passes(&app, "claude", Some("t1"), &bash_request()).await;
        }
        ask_a_question(&app).await;
        let asked = live_of(&st, "t1");
        assert_eq!(asked.phrase, "Has a Question");
        assert!(st.registry().awaits_answer("t1"));
        tokio::time::sleep(Duration::from_millis(5)).await;
        st.typed_in_terminal("t1", b"\x1b");
        assert_eq!(live_of(&st, "t1"), asked, "beside a request: {beside}");
        assert!(!st.registry().awaits_answer("t1"), "beside a request: {beside}");
        let prompt = serde_json::json!({"hook_event_name":"UserPromptSubmit"});
        event(&app, "claude", "t1", prompt).await;
        assert_eq!(live_of(&st, "t1").phrase, "Thinking", "beside a request: {beside}");
    }
}

/// A question that ended with neither a result nor Esc is over with the session's own next prompt or the end of its turn.
/// Neither ends it before a key was typed, nor ends a permission request.
#[tokio::test]
async fn a_question_with_no_result_is_over_with_its_turn() {
    for next in ["UserPromptSubmit", "Stop"] {
        let next = serde_json::json!({"hook_event_name": next});
        let (app, st) = app();
        ask_a_question(&app).await;
        let asked = live_of(&st, "t1");
        event(&app, "claude", "t1", next.clone()).await;
        assert_eq!(live_of(&st, "t1").state, asked.state, "{next}: no key yet");
        tokio::time::sleep(Duration::from_millis(5)).await;
        st.typed_in_terminal("t1", b"\r");
        let mut subagents = next.clone();
        subagents["agent_id"] = "x".into();
        event(&app, "claude", "t1", subagents).await;
        assert_eq!(live_of(&st, "t1").state, asked.state, "{next}: a subagent's");
        event(&app, "claude", "t1", next.clone()).await;
        assert!(!st.registry().awaits_answer("t1"), "{next}");
        // Claude Code's Done shows once its `Stop` settled.
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while live_of(&st, "t1").state == LiveState::NeedsQuestion && std::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_ne!(live_of(&st, "t1").state, LiveState::NeedsQuestion, "{next}");
    }
}

/// Digits within text are text: "use port 3000", typed into a prompt's own field, answers with its Enter. A request that
/// comes later takes a digit as its answer again.
#[tokio::test]
async fn a_digit_within_typed_text_is_no_answer() {
    for (agent, request) in asking_harnesses() {
        let (app, st) = app_running(PORT, "0.163.0", agent);
        passes(&app, agent, Some("t1"), &request).await;
        let asked = live_of(&st, "t1");
        for key in b"use port 30" {
            st.typed_in_terminal("t1", &[*key]);
            assert_eq!(live_of(&st, "t1"), asked, "{agent}");
        }
        if agent == "claude" {
            // Its notification comes while the person types.
            let notice = serde_json::json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
            event(&app, agent, "t1", notice).await;
        }
        for key in b"00" {
            st.typed_in_terminal("t1", &[*key]);
            assert_eq!(live_of(&st, "t1"), asked, "{agent}");
        }
        st.typed_in_terminal("t1", b"\r");
        assert_plain_working(&st, "t1", agent);
        st.typed_in_terminal("t1", b"a");
        passes(&app, agent, Some("t1"), &request).await;
        // A click that brings the focus to the terminal, or a page up, is no text.
        for no_text in [&b"\x1b[<0;10;5M"[..], b"\x1b[M *%", b"\x1b[5~", b"\x1b[6~"] {
            st.typed_in_terminal("t1", no_text);
            assert_needs_you(&st, "t1", "npm test");
        }
        st.typed_in_terminal("t1", b"1");
        assert_plain_working(&st, "t1", agent);
    }
}

/// While a question is open, nothing that runs beside it takes "needs you" off the row, or starts its wait again: not
/// another tool, a subagent, the prompt Claude Code sends itself when one finishes, nor the turn's end. It goes with
/// what ends the question, here its own call.
#[tokio::test]
async fn the_row_needs_you_until_its_question_is_over() {
    for (agent, request) in asking_harnesses() {
        let (app, st) = app_running(PORT, "0.163.0", agent);
        passes(&app, agent, Some("t1"), &request).await;
        let asked = live_of(&st, "t1");
        let beside = [
            serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"file_path":"a.rs"}}),
            ran("cargo check"),
            serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"},"agent_id":"b"}),
            serde_json::json!({"hook_event_name":"UserPromptSubmit"}),
            serde_json::json!({"hook_event_name":"Stop","last_assistant_message":"Waiting.","background_tasks":[]}),
        ];
        for body in beside {
            tokio::time::sleep(Duration::from_millis(5)).await;
            event(&app, agent, "t1", body.clone()).await;
            assert_needs_you(&st, "t1", "npm test");
            assert_eq!(live_of(&st, "t1").since_ms, asked.since_ms, "{agent}: {body}");
            assert!(st.registry().awaits_answer("t1"), "{agent}: {body}");
        }
        event(&app, agent, "t1", ran("npm test")).await;
        let live = live_of(&st, "t1");
        assert_eq!(
            (live.state, live.phrase.as_str()),
            (LiveState::Working, "Thinking"),
            "{agent}"
        );
        assert!(!st.registry().awaits_answer("t1"), "{agent}: its call ran");
        // Nothing is left of it for the events after.
        event(&app, agent, "t1", ran("cargo check")).await;
        assert_eq!(live_of(&st, "t1").state, LiveState::Working, "{agent}");
    }
}

/// A subagent that finished asks nothing any more, though its call never ran: the row follows the next event again. The
/// end of another one, and a compaction, leave its question on the row.
#[tokio::test]
async fn the_row_follows_the_events_again_once_the_subagent_that_asked_is_over() {
    let (app, st) = app();
    let mut request = bash_request();
    request["agent_id"] = "x".into();
    passes(&app, "claude", Some("t1"), &request).await;
    let prompt = serde_json::json!({"hook_event_name":"UserPromptSubmit"});
    for beside in [
        serde_json::json!({"hook_event_name":"SubagentStop","agent_id":"y"}),
        serde_json::json!({"hook_event_name":"SessionStart","source":"compact"}),
        prompt.clone(),
    ] {
        event(&app, "claude", "t1", beside.clone()).await;
        assert_needs_you(&st, "t1", "npm test");
        assert!(st.registry().awaits_answer("t1"), "{beside}");
    }
    let over = serde_json::json!({"hook_event_name":"SubagentStop","agent_id":"x"});
    event(&app, "claude", "t1", over).await;
    // The prompt Claude Code sends itself when a background subagent finishes.
    event(&app, "claude", "t1", prompt).await;
    let live = live_of(&st, "t1");
    assert_eq!((live.state, live.phrase.as_str()), (LiveState::Working, "Thinking"));
    assert!(!st.registry().awaits_answer("t1"));
}

/// Claude Code's `Stop` shows Done a moment late (`done_settle`): it doesn't take an open question off the row then
/// either, and the turn's last words are kept.
#[tokio::test]
async fn a_stop_that_settles_late_leaves_an_open_question_on_the_row() {
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(TOKEN.into(), PORT, Vec::new(), home, Vec::new())
        .with_claude_version(Some("2.1.302".into()))
        .with_done_settle(Duration::from_millis(20));
    st.registry().reserve(
        "t1",
        stackade_core::registry::Relaunch {
            elevated: false,
            profile_id: "none".into(),
            agent: Some("claude".into()),
            cwd: String::new(),
            mode: None,
            name: "t1".into(),
            preset: None,
        },
    );
    let app = router(st.clone());
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    let stop = serde_json::json!({"hook_event_name":"Stop","last_assistant_message":"Reported.","background_tasks":[]});
    event(&app, "claude", "t1", stop.clone()).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_needs_you(&st, "t1", "npm test");
    assert_eq!(live_of(&st, "t1").recap.map(|r| r.text).as_deref(), Some("Reported."));
    // Once a key answered it, the next one shows Done.
    st.registry().note_input("t1");
    event(&app, "claude", "t1", stop).await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(live_of(&st, "t1").state, LiveState::Done);
}

/// Two questions at once: the row says the later one, and the first again once the later one's call ran, as one wait.
#[tokio::test]
async fn the_row_says_the_question_that_is_left() {
    for (agent, request) in asking_harnesses() {
        let (app, st) = app_running(PORT, "0.163.0", agent);
        let mut second = request.clone();
        second["tool_input"]["command"] = "cargo check".into();
        passes(&app, agent, Some("t1"), &request).await;
        tokio::time::sleep(Duration::from_millis(5)).await;
        passes(&app, agent, Some("t1"), &second).await;
        assert_needs_you(&st, "t1", "cargo check");
        let since = live_of(&st, "t1").since_ms;
        event(&app, agent, "t1", ran("cargo check")).await;
        assert_needs_you(&st, "t1", "npm test");
        assert_eq!(live_of(&st, "t1").since_ms, since, "{agent}: told already");
        event(&app, agent, "t1", ran("npm test")).await;
        assert_eq!(live_of(&st, "t1").state, LiveState::Working, "{agent}");
    }
}

#[tokio::test]
async fn permission_without_a_view_is_answered_at_once() {
    let (app, _) = app();
    passes(&app, "antigravity", Some("t0"), &bash_request()).await;
}

#[tokio::test]
async fn no_tab_permission_is_answered_at_once() {
    let (app, _) = app();
    passes(&app, "claude", None, &bash_request()).await;
}

#[tokio::test]
async fn closed_tab_permission_is_answered_at_once() {
    let (app, _) = app();
    passes(&app, "claude", Some("no-such-tab"), &bash_request()).await;
}

#[tokio::test]
async fn a_permission_request_is_also_logged() {
    let (app, _) = app();
    passes(&app, "claude", Some("t0"), &bash_request()).await;
    let res = app
        .clone()
        .oneshot(base("GET", "/v1/hook/events").body(Body::empty()).unwrap())
        .await
        .unwrap();
    let events = json_of(res).await;
    assert_eq!(events.as_array().unwrap().len(), 1);
    assert_eq!(events[0]["role"], "permission");
}

#[tokio::test]
async fn permissions_require_the_token() {
    let (app, _) = app();
    let req = Request::builder()
        .uri("/v1/permissions")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .body(Body::empty())
        .unwrap();
    assert_eq!(app.oneshot(req).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

// ---- What StackADE types while a question waits ----

/// A router whose one profile runs the fake agent asleep, and a session started in it that runs Claude Code in front.
async fn app_with_session() -> (axum::Router, AppState, String, tempfile::TempDir) {
    common::tie_children_to_test();
    use stackade_protocol::api::{Profile, ShellFamily};
    let dir = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap().keep();
    let sleeper = Profile {
        id: "sleeper".into(),
        name: "sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    };
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        vec![sleeper],
    )
    .with_claude_version(Some("2.1.302".into()));
    let app = router(st.clone());
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "sleeper", "cwd": dir.path().to_string_lossy(), "agent": null,
    });
    let (status, text) = post_json(&app, "/v1/sessions", &body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let json: serde_json::Value = serde_json::from_str(&text).unwrap();
    let tab = json["tab_id"].as_str().unwrap().to_string();
    assert!(st.registry().mark_hook_agent(&tab, "claude", None));
    (app, st, tab, dir)
}

async fn post_json(app: &axum::Router, path: &str, body: &serde_json::Value) -> (StatusCode, String) {
    let req = base("POST", path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// `body` sent to `path` is refused while a passed request waits for the person, and typed once they answered it.
async fn assert_waits(app: &axum::Router, st: &AppState, tab: &str, path: &str, body: serde_json::Value) {
    passes(app, "claude", Some(tab), &bash_request()).await;
    let (status, text) = post_json(app, path, &body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{path}: {text}");
    assert_eq!(
        text, r#"{"reason":"It is waiting for your answer in the terminal, so nothing was typed."}"#,
        "{path}"
    );
    assert!(
        st.registry().awaits_answer(tab),
        "{path}: a refused paste answers nothing"
    );
    st.registry().note_input(tab);
    let (status, text) = post_json(app, path, &body).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{path}: {text}");
}

#[tokio::test]
async fn dropped_paths_wait_while_the_harness_asks() {
    let (app, st, tab, dir) = app_with_session().await;
    let file = dir.path().join("dropped.txt");
    std::fs::write(&file, b"x").unwrap();
    let path = format!("/v1/sessions/{tab}/paste-paths");
    let body = serde_json::json!({ "paths": [file.to_string_lossy()] });
    assert_waits(&app, &st, &tab, &path, body).await;
}

#[tokio::test]
async fn an_attachment_waits_while_the_harness_asks() {
    let (app, st, tab, _dir) = app_with_session().await;
    let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, b'r', b'e', b's', b't'];
    let req = base("POST", &format!("/v1/sessions/{tab}/attachments"))
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(png.to_vec()))
        .unwrap();
    let saved = json_of(app.clone().oneshot(req).await.unwrap()).await;
    let name = saved["name"].as_str().unwrap();
    let path = format!("/v1/sessions/{tab}/paste");
    assert_waits(
        &app,
        &st,
        &tab,
        &path,
        serde_json::json!({ "attachment": name, "text": "" }),
    )
    .await;
}

/// A digit answers the question only as the person's own key (`typed_in_terminal`), never as StackADE's text through
/// `/input` (#717), which is typed once they answered.
#[tokio::test]
async fn a_digit_answers_the_question_only_as_the_persons_key() {
    let (app, st, tab, _dir) = app_with_session().await;
    passes(&app, "claude", Some(&tab), &bash_request()).await;
    let path = format!("/v1/sessions/{tab}/input");
    let (status, text) = post_json(&app, &path, &serde_json::json!({ "text": "4" })).await;
    assert_eq!(
        (status, text.as_str()),
        (StatusCode::CONFLICT, r#"{"reason":"waiting"}"#)
    );
    assert!(st.registry().awaits_answer(&tab), "a refused text answers nothing");
    st.typed_in_terminal(&tab, b"4");
    assert!(!st.registry().awaits_answer(&tab), "the person's key");
    let (status, text) = post_json(&app, &path, &serde_json::json!({ "text": "4" })).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{text}");
}

// ---- The routes that answer a held request, until the card goes ----

#[tokio::test]
async fn a_codex_permission_shows_a_card_with_no_always_rule() {
    let (_, st) = app_with_codex("0.163.0");
    let _held = hold(&st, "codex", "t1", codex_request("Set-Content out.txt hi"));
    let views = st.permission_views();
    assert_eq!(views.len(), 1);
    assert_eq!((views[0].agent.as_str(), views[0].tab.as_str()), ("codex", "t1"));
    assert_eq!(views[0].always_rule, None);
    assert_eq!(
        views[0].detail,
        stackade_protocol::hook::PermissionDetail::Bash {
            command: "Set-Content out.txt hi".into(),
            cwd: None
        }
    );
}

/// A decision that can't be given is refused, and leaves the request held and unanswered.
async fn assert_refused(app: &axum::Router, answer: &mut Receiver<Outcome>, body: &str, line: &str) {
    let rid = the_rid(app).await;
    let (status, text) = post_to(app, &format!("/v1/permissions/{rid}/decision"), body).await;
    assert_eq!((status, text.as_str()), (StatusCode::CONFLICT, line));
    assert_eq!(pending(app).await.len(), 1);
    assert!(answer.try_recv().is_err(), "it was answered");
}

#[tokio::test]
async fn a_codex_project_decision_is_409() {
    let (app, st) = app_with_codex("0.163.0");
    let (_held, mut answer) = hold(&st, "codex", "t0", codex_request("npm test"));
    assert_refused(
        &app,
        &mut answer,
        r#"{"behavior":"allow","scope":"project"}"#,
        "Codex can't keep an always-allow rule from StackADE. Allow once, or answer in the terminal.",
    )
    .await;
}

#[tokio::test]
async fn an_antigravity_project_decision_is_409() {
    let (app, st) = agy_app("1.4.7");
    let (_held, mut answer) = hold(&st, "antigravity", "a1", agy_request(RISKY));
    assert_refused(
        &app,
        &mut answer,
        r#"{"behavior":"allow","scope":"project"}"#,
        "Antigravity can't keep an always-allow rule from StackADE. Allow this once instead.",
    )
    .await;
}

#[tokio::test]
async fn scoped_allow_without_a_rule_is_409() {
    let (app, st) = app();
    let (_held, mut answer) = hold(&st, "claude", "t0", bash_request());
    assert_refused(
        &app,
        &mut answer,
        r#"{"behavior":"allow","scope":"session"}"#,
        "This request has no rule to add.",
    )
    .await;
}

#[tokio::test]
async fn unsupported_agent_decision_is_409_and_stays_pending() {
    let (app, st) = app();
    let (_held, mut answer) = hold(&st, "grok", "t0", bash_request());
    assert_refused(
        &app,
        &mut answer,
        r#"{"behavior":"allow"}"#,
        "This agent can't take a decision yet.",
    )
    .await;
}

#[tokio::test]
async fn second_decision_gets_404() {
    let (app, st) = app();
    let (_held, answer) = hold(&st, "claude", "t0", bash_request());
    let rid = the_rid(&app).await;
    let path = format!("/v1/permissions/{rid}/decision");
    assert_eq!(
        post_to(&app, &path, r#"{"behavior":"deny"}"#).await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post_to(&app, &path, r#"{"behavior":"allow"}"#).await.0,
        StatusCode::NOT_FOUND
    );
    // The first decision is the one given.
    let Outcome::Decided(decision) = answer.await.unwrap() else {
        panic!("released");
    };
    assert_eq!(decision.behavior, stackade_protocol::hook::PermissionBehavior::Deny);

    let (_held, answer) = hold(&st, "claude", "t0", bash_request());
    let rid = the_rid(&app).await;
    assert_eq!(
        post_to(&app, &format!("/v1/permissions/{rid}/release"), "").await.0,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        post_to(
            &app,
            &format!("/v1/permissions/{rid}/decision"),
            r#"{"behavior":"allow"}"#
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(answer.await.unwrap(), Outcome::Released);
}

#[tokio::test]
async fn racing_decisions_have_exactly_one_winner() {
    let (app, st) = app();
    let (_held, answer) = hold(&st, "claude", "t0", bash_request());
    let path = format!("/v1/permissions/{}/decision", the_rid(&app).await);
    let (a, b) = tokio::join!(
        post_to(&app, &path, r#"{"behavior":"allow"}"#),
        post_to(&app, &path, r#"{"behavior":"deny"}"#),
    );
    let mut codes = [a.0, b.0];
    codes.sort();
    assert_eq!(codes, [StatusCode::NO_CONTENT, StatusCode::NOT_FOUND]);
    assert!(matches!(answer.await.unwrap(), Outcome::Decided(_)));
}

#[tokio::test]
async fn unknown_rid_is_404_and_bad_body_is_400() {
    let (app, st) = app();
    assert_eq!(
        post_to(&app, "/v1/permissions/nope/decision", r#"{"behavior":"allow"}"#)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post_to(&app, "/v1/permissions/nope/release", "").await.0,
        StatusCode::NOT_FOUND
    );
    let _held = hold(&st, "claude", "t0", bash_request());
    let path = format!("/v1/permissions/{}/decision", the_rid(&app).await);
    assert_eq!(post_to(&app, &path, "not json").await.0, StatusCode::BAD_REQUEST);
    assert_eq!(
        post_to(&app, &path, r#"{"behavior":"maybe"}"#).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(pending(&app).await.len(), 1);
}

#[tokio::test]
async fn decision_sets_working_thinking() {
    for behavior in ["allow", "deny"] {
        let (app, st) = app();
        passes(&app, "claude", Some("t1"), &bash_request()).await;
        let _held = hold(&st, "claude", "t1", bash_request());
        let rid = the_rid(&app).await;
        let asking = live_of(&st, "t1");
        assert_eq!(asking.state, LiveState::NeedsPermission, "{behavior}");
        assert!(asking.detail.is_some(), "{behavior}: the request's command");
        let body = format!(r#"{{"behavior":"{behavior}"}}"#);
        let (status, _) = post_to(&app, &format!("/v1/permissions/{rid}/decision"), &body).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let after = live_of(&st, "t1");
        assert_eq!(
            (after.state, after.phrase.as_str(), after.detail),
            (LiveState::Working, "Thinking", None),
            "{behavior}"
        );
    }
}

#[tokio::test]
async fn deciding_one_request_keeps_the_tab_waiting_for_the_other() {
    let (app, st) = app();
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    let _first = hold(&st, "claude", "t1", bash_request());
    let first_rid = the_rid(&app).await;
    let _second = hold(&st, "claude", "t1", bash_request());
    let entries = pending(&app).await;
    let second_rid = entries.iter().map(rid_of).find(|rid| rid != &first_rid).unwrap();
    for (rid, expected) in [
        (first_rid, LiveState::NeedsPermission),
        (second_rid, LiveState::Working),
    ] {
        let (status, _) = post_to(
            &app,
            &format!("/v1/permissions/{rid}/decision"),
            r#"{"behavior":"allow"}"#,
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert_eq!(live_of(&st, "t1").state, expected);
    }
}

#[tokio::test]
async fn release_leaves_the_status_alone() {
    let (app, st) = app();
    passes(&app, "claude", Some("t1"), &bash_request()).await;
    let (_held, answer) = hold(&st, "claude", "t1", bash_request());
    let rid = the_rid(&app).await;
    let (status, _) = post_to(&app, &format!("/v1/permissions/{rid}/release"), "").await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(answer.await.unwrap(), Outcome::Released);
    assert_eq!(live_of(&st, "t1").state, LiveState::NeedsPermission);
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// Serves an app on a port of its own, and opens its `/v1/events`.
async fn events_app() -> (u16, axum::Router, AppState, Ws) {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let (app, st) = app_on(port);
    tokio::spawn(axum::serve(listener, app.clone()).into_future());
    let mut req = format!("ws://127.0.0.1:{port}/v1/events")
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{TOKEN}").parse().unwrap(),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    (port, app, st, ws)
}

/// The next text frame of `/v1/events`, parsed.
async fn next_frame(ws: &mut Ws) -> serde_json::Value {
    use futures_util::StreamExt;
    let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
        .await
        .expect("no frame within 10 s")
        .expect("socket ended")
        .expect("socket error");
    match msg {
        tokio_tungstenite::tungstenite::Message::Text(t) => serde_json::from_str(t.as_str()).unwrap(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}

/// The data of the next `permissions` frame, skipping the other kinds.
async fn next_permissions(ws: &mut Ws) -> Vec<serde_json::Value> {
    loop {
        let frame = next_frame(ws).await;
        if frame["type"] == "permissions" {
            return frame["data"].as_array().unwrap().clone();
        }
        let kind = frame["type"].as_str().unwrap_or_default();
        assert!(["sessions", "opens"].contains(&kind), "{frame}");
    }
}

async fn allow_on(port: u16, app: &axum::Router, rid: &str) {
    let decide = base_on(port, "POST", &format!("/v1/permissions/{rid}/decision"))
        .body(Body::from(r#"{"behavior":"allow"}"#))
        .unwrap();
    assert_eq!(
        app.clone().oneshot(decide).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
}

#[tokio::test]
async fn events_socket_sends_permissions_on_open_and_change() {
    let (port, app, st, mut ws) = events_app().await;
    // The sessions snapshot comes first, then the (empty) permission list.
    assert_eq!(next_frame(&mut ws).await["type"], "sessions");
    let second = next_frame(&mut ws).await;
    assert_eq!(second["type"], "permissions");
    assert_eq!(second["data"], serde_json::json!([]));

    let _held = hold(&st, "claude", "t1", bash_request());
    let views = loop {
        let views = next_permissions(&mut ws).await;
        if !views.is_empty() {
            break views;
        }
    };
    assert_eq!(views.len(), 1);
    assert_eq!(views[0]["tab"], "t1");
    assert_eq!(views[0]["agent"], "claude");
    assert_eq!(views[0]["detail"]["kind"], "bash");
    assert_eq!(views[0]["detail"]["command"], "npm test");
    allow_on(port, &app, views[0]["rid"].as_str().unwrap()).await;
    assert_eq!(next_permissions(&mut ws).await, Vec::<serde_json::Value>::new());
}

#[tokio::test]
async fn decision_sends_sessions_before_permissions() {
    let (port, app, st, mut ws) = events_app().await;
    assert_eq!(next_frame(&mut ws).await["type"], "sessions");
    assert_eq!(next_frame(&mut ws).await["type"], "permissions");
    assert_eq!(next_frame(&mut ws).await["type"], "opens");

    // Both channels can be ready together; exercise that choice across repeated decisions.
    for _ in 0..32 {
        passes_on(port, &app, "claude", Some("t1"), &bash_request()).await;
        let _held = hold(&st, "claude", "t1", bash_request());
        let (mut waiting, mut rid) = (false, None);
        while !waiting || rid.is_none() {
            let frame = next_frame(&mut ws).await;
            match frame["type"].as_str().unwrap() {
                "sessions" => {
                    let row = frame["data"]["sessions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|r| r["tab_id"] == "t1")
                        .unwrap();
                    waiting = row["live"]["state"] == "needs_permission";
                }
                "permissions" => rid = Some(rid_of(&frame["data"][0])),
                other => panic!("unexpected frame: {other}"),
            }
        }
        allow_on(port, &app, &rid.unwrap()).await;
        let frame = next_frame(&mut ws).await;
        assert_eq!(
            frame["type"], "sessions",
            "permission removal arrived before the live status"
        );
        let row = frame["data"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["tab_id"] == "t1")
            .unwrap();
        assert_eq!(row["live"]["state"], "working");
        let frame = next_frame(&mut ws).await;
        assert_eq!(frame["type"], "permissions");
        assert_eq!(frame["data"], serde_json::json!([]));
    }
}

// ---- Antigravity: every call passes at once, and agy's own mode decides ----

const AGY_CWD: &str = if cfg!(windows) { "C:/proj" } else { "/proj" };

/// An app with Antigravity tabs: `a1` in Bypass, `m1` in Manual, `p1` in Plan, `e1` in Auto-edit, `f1` in Full auto and
/// `d1` in Don't ask, and `s1`, a shell tab (no agent) in Bypass. `tc` runs Claude Code. The agy version is pinned.
fn agy_app(agy_version: &str) -> (axum::Router, AppState) {
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_codex_version(Some("0.163.0".into()))
    .with_agy_version(Some(agy_version.into()))
    .with_agent_path(|_| None);
    for (tab, agent, mode) in [
        ("a1", Some("antigravity"), SessionMode::Bypass),
        ("m1", Some("antigravity"), SessionMode::Manual),
        ("p1", Some("antigravity"), SessionMode::Plan),
        ("e1", Some("antigravity"), SessionMode::AutoEdit),
        ("f1", Some("antigravity"), SessionMode::FullAuto),
        ("d1", Some("antigravity"), SessionMode::DontAsk),
        ("s1", None, SessionMode::Bypass),
        ("tc", Some("claude"), SessionMode::Bypass),
    ] {
        st.registry().reserve(
            tab,
            stackade_core::registry::Relaunch {
                elevated: false,
                profile_id: "none".into(),
                agent: agent.map(str::to_owned),
                cwd: AGY_CWD.into(),
                mode: Some(mode),
                name: tab.into(),
                preset: None,
            },
        );
    }
    (router(st.clone()), st)
}

/// What the bridge posts for agy's `PreToolUse`: the body plus the event name it adds.
fn agy_request(command: &str) -> serde_json::Value {
    serde_json::json!({
        "hook_event_name": "PreToolUse",
        "conversationId": "00000000-0000-4000-8000-000000000002",
        "modelName": "gemini-3.8-flash-high",
        "stepIdx": 2,
        "workspacePaths": [],
        "toolCall": {"name": "run_command", "args": {"CommandLine": command, "WaitMsBeforeAsync": 5000}}
    })
}

const RISKY: &str = "rm -rf build";
const SAFE: &str = "echo hi";

/// In every mode, Bypass too, a call passes at once with nothing, so none is held or denied; the row says that the
/// command runs, and never that it needs the person, whom agy's own prompt asks where its mode does (#711). A call
/// StackADE can't read passes as any other.
#[tokio::test]
async fn an_antigravity_call_passes_at_once_in_every_mode() {
    let (app, st) = agy_app("1.4.7");
    let mut renamed = agy_request(RISKY);
    renamed["toolCall"] = serde_json::json!({"name": "shell_exec", "args": {"Command": RISKY}});
    for tab in ["a1", "m1", "p1", "e1", "f1", "d1"] {
        for (request, phrase) in [
            (agy_request(RISKY), "Running Command"),
            (agy_request(SAFE), "Running Command"),
            (renamed.clone(), "Working"),
        ] {
            passes(&app, "antigravity", Some(tab), &request).await;
            let row = row_of(&st, tab);
            let live = row.live.unwrap();
            assert_eq!(
                (live.state, live.phrase.as_str()),
                (LiveState::Working, phrase),
                "{tab}"
            );
            assert!(row.attention.is_none(), "{tab}");
            assert!(!st.registry().awaits_answer(tab), "{tab}");
        }
    }
    assert!(st.permission_views().is_empty());
}

#[tokio::test]
async fn an_antigravity_call_of_an_unrecorded_version_passes_in_bypass() {
    let (app, st) = agy_app("1.9.0-rc.1");
    passes(&app, "antigravity", Some("a1"), &agy_request(RISKY)).await;
    // No guessed status: the row carries the note instead.
    let row = row_of(&st, "a1");
    assert_eq!(
        row.status_note.as_deref(),
        Some("Antigravity 1.9.0-rc.1 is not one StackADE has recorded yet")
    );
    assert!(row.live.is_none());
}

#[tokio::test]
async fn an_antigravity_request_from_a_shell_tab_passes() {
    let (app, st) = agy_app("1.4.7");
    // `s1` runs no agent (an Antigravity IDE started from a plain shell inherits its tab id); `tc` runs
    // Claude Code; `zz` is no tab at all; and a post with no tab id has none.
    for tab in [Some("s1"), Some("tc"), Some("zz"), None] {
        passes(&app, "antigravity", tab, &agy_request(RISKY)).await;
    }
    for tab in ["s1", "tc"] {
        assert!(row_of(&st, tab).live.is_none(), "{tab} took antigravity's status");
    }
}

/// An app whose tabs were launched as the own agent "stand-in" in Bypass, each a preset that runs a supported harness's
/// program: `oc` Claude Code's, `ox` Codex's and `oa` Antigravity's. `ma` is a plain Antigravity tab in Manual. Every
/// version is pinned, and no harness is on PATH.
fn own_agent_app() -> (axum::Router, AppState) {
    use stackade_core::registry::{Naming, Relaunch};
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_codex_version(Some("0.163.0".into()))
    .with_agy_version(Some("1.4.7".into()))
    .with_agent_path(|_| None);
    for (tab, agent, hooks, mode) in [
        ("oc", "stand-in", Some("claude"), SessionMode::Bypass),
        ("ox", "stand-in", Some("codex"), SessionMode::Bypass),
        ("oa", "stand-in", Some("antigravity"), SessionMode::Bypass),
        ("ma", "antigravity", None, SessionMode::Manual),
    ] {
        let relaunch = Relaunch {
            elevated: false,
            profile_id: "none".into(),
            agent: Some(agent.into()),
            cwd: AGY_CWD.into(),
            mode: Some(mode),
            name: tab.into(),
            preset: None,
        };
        let naming = Naming::Follows {
            shell: "cmd".into(),
            own: hooks.map(|_| "Stand in".into()),
        };
        st.registry()
            .reserve_script(tab, relaunch, None, None, naming, hooks.map(Into::into));
    }
    (router(st.clone()), st)
}

/// The owner's ruling 1 of 2026-12-11 on #420, which #715 gave every harness: a launched own agent whose program is a
/// supported harness's asks in its own terminal. Claude Code's and Codex's permission requests show Needs you on the row
/// and are answered at once with nothing (204). Antigravity's risky call in Bypass is neither held nor denied: it passes
/// as a plain tab's call does, and folds as one.
#[tokio::test]
async fn an_own_agents_permission_request_needs_you_and_is_answered_at_once() {
    let (app, st) = own_agent_app();
    for (tab, agent, body) in [
        ("oc", "claude", bash_request()),
        ("ox", "codex", codex_request("rm -rf build")),
        ("oa", "antigravity", agy_request(RISKY)),
    ] {
        passes(&app, agent, Some(tab), &body).await;
        assert_eq!(row_of(&st, tab).harness.as_deref(), Some("stand-in"), "{tab}");
    }
    assert_eq!(live_of(&st, "oc").state, LiveState::NeedsPermission);
    assert_eq!(live_of(&st, "ox").state, LiveState::NeedsPermission);
    passes(&app, "antigravity", Some("ma"), &agy_request(RISKY)).await;
    let (own, plain) = (live_of(&st, "oa"), live_of(&st, "ma"));
    assert_eq!(
        (own.state, own.phrase, own.detail),
        (plain.state, plain.phrase, plain.detail)
    );
}

// ---- Whose request a row takes ----

/// An app with `s1` (a shell tab with no agent) and `tc` (Claude Code).
fn shell_app() -> (axum::Router, AppState) {
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_codex_version(Some("0.163.0".into()))
    .with_agent_path(|_| None);
    for (tab, agent) in [("s1", None), ("tc", Some("claude"))] {
        st.registry().reserve(
            tab,
            stackade_core::registry::Relaunch {
                elevated: false,
                profile_id: "none".into(),
                agent: agent.map(str::to_owned),
                cwd: AGY_CWD.into(),
                mode: None,
                name: tab.into(),
                preset: None,
            },
        );
    }
    (router(st.clone()), st)
}

/// The harnesses whose request says that they are about to ask, with the request each posts. A recognised harness's hooks
/// mark no tab (#356), and Antigravity's status line alone says that it asks.
fn asking_harnesses() -> [(&'static str, serde_json::Value); 2] {
    [("claude", bash_request()), ("codex", codex_request("npm test"))]
}

#[tokio::test]
async fn a_request_from_a_shell_tab_that_runs_no_agent_passes_for_every_cli() {
    let (app, st) = shell_app();
    for (agent, request) in asking_harnesses() {
        // `s1` is an open plain shell tab with no foreground agent.
        passes(&app, agent, Some("s1"), &request).await;
        assert!(row_of(&st, "s1").live.is_none(), "{agent}");
        assert!(!st.registry().awaits_answer("s1"), "{agent}");
    }
    assert!(st.permission_views().is_empty());
}

#[tokio::test]
async fn a_request_from_a_shell_tab_whose_foreground_is_that_agent_needs_you() {
    for (agent, request) in asking_harnesses() {
        let (app, st) = shell_app();
        assert!(st.registry().mark_hook_agent("s1", agent, None), "{agent}");
        passes(&app, agent, Some("s1"), &request).await;
        assert_needs_you(&st, "s1", "npm test");
    }
}

#[tokio::test]
async fn a_request_from_a_wsl_tab_marked_by_the_agents_hook_needs_you() {
    for (agent, request) in asking_harnesses() {
        let profile = stackade_protocol::api::Profile {
            id: "wsl-ubuntu".into(),
            name: "Ubuntu".into(),
            command: vec!["wsl.exe".into(), "-d".into(), "Ubuntu".into()],
            family: stackade_protocol::api::ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        };
        let st = AppState::new(
            TOKEN.into(),
            PORT,
            vec!["http://tauri.localhost".into()],
            tempfile::tempdir().unwrap().keep(),
            vec![profile],
        )
        .with_claude_version(Some("2.1.302".into()))
        .with_codex_version(Some("0.163.0".into()))
        // The answer waits for the live-status fold, which asks the distro's own CLI for its version
        // (`agent_version_in`): pinned to each agent's, so no real `wsl.exe` boots a distro and the answer isn't behind
        // its 8 s timeout (#438).
        .with_wsl_version(Some(
            match agent {
                "codex" => "0.163.0",
                _ => "2.1.302",
            }
            .into(),
        ))
        .with_agent_path(|_| None);
        st.registry().reserve(
            "w1",
            stackade_core::registry::Relaunch {
                elevated: false,
                profile_id: "wsl-ubuntu".into(),
                agent: None,
                cwd: AGY_CWD.into(),
                mode: None,
                name: "w1".into(),
                preset: None,
            },
        );
        let app = router(st.clone());
        // The request's own hook marks the tab as running the agent.
        passes(&app, agent, Some("w1"), &request).await;
        assert_needs_you(&st, "w1", "npm test");
        assert_eq!(st.registry().effective_agent("w1").as_deref(), Some(agent));
    }
}

#[tokio::test]
async fn a_recognised_harness_permission_request_is_never_held() {
    // Copilot CLI and Qwen Code ask in their own terminals, and no card is made for either: they have no adapter
    // since #359 and #360, so a body from hooks an older StackADE installed is answered at once and held nowhere.
    let copilot = serde_json::json!({
        "hook_event_name": "permissionRequest",
        "sessionId": "00000000-0000-4000-8000-000000000001",
        "toolName": "powershell",
        "toolInput": {"command": "echo stackade"}
    });
    // Qwen Code's bodies are Claude-shaped.
    let qwen = serde_json::json!({
        "hook_event_name": "PermissionRequest",
        "session_id": "00000000-0000-4000-8000-000000000002",
        "tool_name": "write_file",
        "tool_input": {"file_path": "C:/proj/a.txt", "content": "x"}
    });
    for (agent, body) in [("copilot", copilot), ("qwen", qwen)] {
        let home = tempfile::tempdir().unwrap().keep();
        let st = AppState::new(
            TOKEN.into(),
            PORT,
            vec!["http://tauri.localhost".into()],
            home,
            Vec::new(),
        )
        .with_claude_version(Some("2.1.302".into()))
        .with_agent_path(|_| None);
        // A row that runs the agent, with no process: an open tab of the requesting agent, so only the agent decides.
        st.registry().reserve(
            "t0",
            stackade_core::registry::Relaunch {
                elevated: false,
                profile_id: "none".into(),
                agent: Some(agent.into()),
                cwd: String::new(),
                mode: None,
                name: "t0".into(),
                preset: None,
            },
        );
        let app = router(st.clone());
        assert!(st.registry().is_open("t0"));
        assert_eq!(st.registry().effective_agent("t0").as_deref(), Some(agent));
        passes(&app, agent, Some("t0"), &body).await;
        assert!(st.permission_views().is_empty(), "{agent}");
    }
}
