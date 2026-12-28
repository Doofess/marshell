//! `POST /v1/sessions/{tab}/fill`: the answers, and that the text reaches the pty as it is.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use stackade_core::pty::{Pull, Session};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5557;

fn state(home: &Path) -> AppState {
    common::tie_children_to_test();
    let profile = |id: &str, mode: &str| Profile {
        id: id.into(),
        name: id.into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), mode.into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    };
    AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home.to_path_buf(),
        vec![profile("echoer", "echo"), profile("printer", "print")],
    )
}

fn api(method: &str, path: &str, body: Option<serde_json::Value>) -> Request<Body> {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    match body {
        Some(json) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => builder.body(Body::empty()).unwrap(),
    }
}

async fn body_of(res: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn start(app: &axum::Router, profile: &str, cwd: &Path) -> String {
    let body = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": profile, "cwd": cwd.to_string_lossy() });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let json: serde_json::Value = serde_json::from_str(&body_of(res).await).unwrap();
    json["tab_id"].as_str().unwrap().to_string()
}

fn output_has(session: &Session, needle: &str, wait: Duration) -> bool {
    let deadline = Instant::now() + wait;
    loop {
        if let Pull::Data { bytes, .. } = session.pull(0, 64 * 1024)
            && String::from_utf8_lossy(&bytes).contains(needle)
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A state whose Claude Code version and settings are pinned to scratch values, so no test runs a real `claude`
/// or reads the user's settings. CI has no `claude`, so the installed check is swapped too.
fn claude_state(home: &Path) -> AppState {
    state(home)
        .with_claude_version(Some("2.1.302".into()))
        .with_claude_compact_paths(home.join("user"), Vec::new())
        .with_claude_settings(home.join("claude-settings.json"))
        .with_agent_check(|_| true)
        .with_tab_path(|| None)
}

async fn start_claude(app: &axum::Router, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "echoer", "agent": "claude", "cwd": cwd.to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    serde_json::from_str::<serde_json::Value>(&body_of(res).await).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A Claude hook call carrying a recorded fixture.
fn hook_request(role: &str, tab: &str, name: &str) -> Request<Body> {
    let file = format!(
        "{}/tests/fixtures/claude/2.1.302/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut req = api("POST", "/v1/hook", None);
    *req.body_mut() = Body::from(std::fs::read(file).unwrap());
    let h = req.headers_mut();
    h.insert("x-stackade-role", role.parse().unwrap());
    h.insert("x-stackade-agent", "claude".parse().unwrap());
    h.insert("x-stackade-tab", tab.parse().unwrap());
    h.insert("x-stackade-version", "0.0.0".parse().unwrap());
    req
}

fn fill_body(text: &str, wait: bool) -> Option<serde_json::Value> {
    Some(serde_json::json!({ "text": text, "wait": wait }))
}

#[tokio::test]
async fn fill_without_wait_writes_the_text() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"));
    let app = router(st.clone());
    let tab = start(&app, "echoer", tmp.path()).await;
    let session = st.session(&tab).unwrap();
    let route = format!("/v1/sessions/{tab}/fill");
    let text = "fix the tests \u{2014} please";
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body(text, false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // No Enter was added: the agent has not seen a whole line yet.
    std::thread::sleep(Duration::from_millis(400));
    assert!(!output_has(&session, "got:", Duration::ZERO));
    // The person presses Enter, and the line that arrives is exactly the text.
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, &format!("got:{text}"), Duration::from_secs(10)));

    // A control character is refused with the line, and nothing is written.
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("a\x1b[13u", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body_of(res).await,
        "The text can't hold line breaks or other control characters: StackADE never presses Enter."
    );
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body(&"x".repeat(4001), true)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(body_of(res).await, "The text is over 4000 characters.");

    // An unknown session.
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/nope/fill", fill_body("x", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    assert_eq!(body_of(res).await, "No such terminal.");

    // Like every route, it is refused without the bearer.
    let mut req = api("POST", &route, fill_body("x", false));
    req.headers_mut().remove(header::AUTHORIZATION);
    assert_eq!(
        app.clone().oneshot(req).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn fill_refuses_an_ended_row() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"));
    let app = router(st.clone());
    // The printer writes a line and exits.
    let tab = start(&app, "printer", tmp.path()).await;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
        let json: serde_json::Value = serde_json::from_str(&body_of(res).await).unwrap();
        let row = json["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["tab_id"] == tab.as_str())
            .unwrap()
            .clone();
        if row["state"]["kind"] != "running" {
            break;
        }
        assert!(Instant::now() < deadline, "the printer never exited: {row}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for wait in [false, true] {
        let res = app
            .clone()
            .oneshot(api(
                "POST",
                &format!("/v1/sessions/{tab}/fill"),
                fill_body("hello", wait),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_eq!(body_of(res).await, r#"{"reason":"ended"}"#);
    }
}

/// An agent whose hooks reported SessionEnd while its shell lives on is ended for a fill.
#[tokio::test]
async fn fill_refuses_a_row_whose_agent_has_ended() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let st = claude_state(&home);
    let app = router(st.clone());
    let tab = start_claude(&app, tmp.path()).await;
    let hook = |name: &str| hook_request("event", &tab, name);
    let live = || st.registry().row(&tab).unwrap().live.map(|l| l.state);
    let res = app.clone().oneshot(hook("SessionStart")).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(live(), Some(stackade_protocol::api::LiveState::Idle));
    let res = app.clone().oneshot(hook("SessionEnd")).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(live(), Some(stackade_protocol::api::LiveState::Ended));
    // The pty is still alive; only the agent ended.
    assert!(st.session(&tab).is_some_and(|s| !s.has_exited()));
    for wait in [false, true] {
        let res = app
            .clone()
            .oneshot(api(
                "POST",
                &format!("/v1/sessions/{tab}/fill"),
                fill_body("hello", wait),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_eq!(body_of(res).await, r#"{"reason":"ended"}"#);
    }
    // A SessionStart (a `--resume` typed in the same tab) makes it take text again.
    let res = app.clone().oneshot(hook("SessionStart")).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/fill"),
            fill_body("hello", false),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
}

#[tokio::test]
async fn fill_refuses_a_paused_session() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"));
    let app = router(st.clone());
    let tab = start(&app, "echoer", tmp.path()).await;
    let res = app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/pause"), None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // Like `/input`: a frozen process would take the text only once it is continued.
    for wait in [false, true] {
        let res = app
            .clone()
            .oneshot(api(
                "POST",
                &format!("/v1/sessions/{tab}/fill"),
                fill_body("hello", wait),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::CONFLICT);
        assert_eq!(body_of(res).await, r#"{"reason":"It is paused."}"#);
    }
}

/// The end of the call the recorded `PermissionRequest` asks about: its hook event, with the request's own input (the
/// recorded `PostToolUse` is another call's).
fn asked_call_ran(tab: &str) -> Request<Body> {
    let file = format!(
        "{}/tests/fixtures/claude/2.1.302/PermissionRequest.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut body: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    body["hook_event_name"] = "PostToolUse".into();
    let mut req = hook_request("event", tab, "PostToolUse");
    *req.body_mut() = Body::from(body.to_string());
    req
}

/// A session that waits for an answer takes no text: the question stays unanswered, and nothing reaches the pty.
#[tokio::test]
async fn fill_refuses_a_session_waiting_for_an_answer() {
    let tmp = tempfile::tempdir().unwrap();
    let st = claude_state(&tmp.path().join("home"));
    let app = router(st.clone());
    let tab = start_claude(&app, tmp.path()).await;
    let session = st.session(&tab).unwrap();
    let res = app
        .clone()
        .oneshot(hook_request("event", &tab, "SessionStart"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // The permission request is passed on, and the harness asks in its terminal.
    let res = app
        .clone()
        .oneshot(hook_request("permission", &tab, "PermissionRequest"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let route = format!("/v1/sessions/{tab}/fill");
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("1", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(body_of(res).await, r#"{"reason":"waiting"}"#);
    // The question still waits: the fill is no answer to it.
    assert!(st.registry().awaits_answer(&tab));
    // Nothing was typed: the person's Enter reaches the echo agent as an empty line.
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:", Duration::from_secs(10)));
    assert!(
        !output_has(&session, "got:1", Duration::from_millis(300)),
        "the text was typed"
    );

    // Answered, and the command ran: the state clears and the fill lands.
    let res = app.clone().oneshot(asked_call_ran(&tab)).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let live = st.registry().row(&tab).unwrap().live.map(|l| l.state);
    assert_ne!(live, Some(stackade_protocol::api::LiveState::NeedsPermission));
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("hello", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
}

/// A question dismissed with Escape sends no hook, so the row keeps saying it has a question: a key typed in the
/// terminal since the question appeared ends the wait (found at the live recheck).
#[tokio::test]
async fn fill_goes_on_once_the_person_typed_after_the_question() {
    let tmp = tempfile::tempdir().unwrap();
    let st = claude_state(&tmp.path().join("home"));
    let app = router(st.clone());
    let tab = start_claude(&app, tmp.path()).await;
    let res = app
        .clone()
        .oneshot(hook_request("event", &tab, "SessionStart"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // Typed before the question: it doesn't answer it.
    st.typed_in_terminal(&tab, b"a");
    tokio::time::sleep(Duration::from_millis(20)).await;
    let mut question = hook_request("event", &tab, "PreToolUse");
    let mut body: serde_json::Value = serde_json::from_str(&body_of_request(&mut question).await).unwrap();
    body["tool_name"] = "AskUserQuestion".into();
    body["tool_input"] = serde_json::json!({ "questions": [] });
    *question.body_mut() = Body::from(body.to_string());
    // Claude Code sends a permission request for its own question too.
    let mut request = hook_request("permission", &tab, "PermissionRequest");
    body["hook_event_name"] = "PermissionRequest".into();
    *request.body_mut() = Body::from(body.to_string());
    for hook in [question, request] {
        assert_eq!(
            app.clone().oneshot(hook).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
    }
    let live = st.registry().row(&tab).unwrap().live.map(|l| l.state);
    assert_eq!(live, Some(stackade_protocol::api::LiveState::NeedsQuestion));
    let route = format!("/v1/sessions/{tab}/fill");
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("hello", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(body_of(res).await, r#"{"reason":"waiting"}"#);

    // Escape pressed in the pane: no hook follows, and the row still says it has a question.
    let _pane = press_in_pane(&app, &tab, b"\x1b").await;
    // The socket's frame lands a moment later; until then the fill is still refused, with no effect.
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        let status = app
            .clone()
            .oneshot(api("POST", &route, fill_body("hello", false)))
            .await
            .unwrap()
            .status();
        if status != StatusCode::CONFLICT || Instant::now() >= deadline {
            break status;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(status, StatusCode::NO_CONTENT);
    let live = st.registry().row(&tab).unwrap().live.map(|l| l.state);
    assert_eq!(live, Some(stackade_protocol::api::LiveState::NeedsQuestion));
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
}

/// #719, through the pane's own socket: an arrow leaves a permission request on the row, and Enter turns it to plain
/// Working.
#[tokio::test]
async fn enter_pressed_in_the_pane_turns_a_permission_request_to_working() {
    use futures_util::SinkExt;
    use stackade_protocol::api::LiveState;
    use stackade_protocol::frames::INPUT;
    common::tie_children_to_test();
    let tmp = tempfile::tempdir().unwrap();
    let st = claude_state(&tmp.path().join("home"));
    let app = router(st.clone());
    let tab = start_claude(&app, tmp.path()).await;
    for (role, event) in [("event", "SessionStart"), ("permission", "PermissionRequest")] {
        let res = app.clone().oneshot(hook_request(role, &tab, event)).await.unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT);
    }
    let live = || st.registry().row(&tab).unwrap().live.unwrap();
    assert_eq!(live().state, LiveState::NeedsPermission);
    let mut pane = press_in_pane(&app, &tab, b"\x1b[B").await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(live().state, LiveState::NeedsPermission, "an arrow");
    let mut enter = vec![INPUT];
    enter.extend_from_slice(b"\r");
    pane.send(tokio_tungstenite::tungstenite::Message::Binary(enter.into()))
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while live().state != LiveState::Working && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let live = live();
    assert_eq!((live.state, live.phrase.as_str()), (LiveState::Working, "Working"));
    st.remove_session(&tab).unwrap().force_kill();
}

/// Presses `keys` in the tab's pane the way the person does: an input frame on the pane's socket, which takes any
/// key (the API's `/input` refuses control characters). The socket is returned so it stays open.
async fn press_in_pane(
    app: &axum::Router,
    tab: &str,
    keys: &[u8],
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
    use futures_util::SinkExt;
    use stackade_protocol::frames::{INPUT, RESUME};
    use std::future::IntoFuture;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(axum::serve(listener, app.clone()).into_future());
    let mut req = format!("ws://127.0.0.1:{port}/v1/pty/{tab}")
        .into_client_request()
        .unwrap();
    // The state answers only to the Host of its own port, whichever port serves it here.
    req.headers_mut()
        .insert(header::HOST, format!("127.0.0.1:{PORT}").parse().unwrap());
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{TOKEN}").parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let mut resume = vec![RESUME];
    resume.extend_from_slice(&0u64.to_be_bytes());
    ws.send(Message::Binary(resume.into())).await.unwrap();
    let mut input = vec![INPUT];
    input.extend_from_slice(keys);
    ws.send(Message::Binary(input.into())).await.unwrap();
    ws
}

async fn body_of_request(req: &mut Request<Body>) -> String {
    let body = std::mem::replace(req.body_mut(), Body::empty());
    String::from_utf8(axum::body::to_bytes(body, usize::MAX).await.unwrap().to_vec()).unwrap()
}

/// A Claude state with StackADE's hooks installed in the scratch settings, the way the app does it: plan, then
/// apply what was shown.
async fn hooked_claude_state(tmp: &Path) -> (AppState, axum::Router) {
    let home = tmp.join("home");
    // Settings may be written only in a recorded project folder.
    let project = stackade_core::projects::canonical(tmp);
    std::fs::create_dir_all(&home).unwrap();
    stackade_core::projects::record(&home, &project, 1).unwrap();
    let st = claude_state(&home).with_claude_settings(project.join("settings.json"));
    let app = router(st.clone());
    // Install the hooks the way the app does: plan, then apply what was shown.
    let bridge = stackade_core::paths::bridge_exe(&home);
    std::fs::create_dir_all(bridge.parent().unwrap()).unwrap();
    std::fs::write(&bridge, "").unwrap();
    let post_json = |uri: &str, body: serde_json::Value| {
        let app = app.clone();
        let req = api("POST", uri, Some(body));
        async move {
            let res = app.oneshot(req).await.unwrap();
            let status = res.status();
            let json = serde_json::from_str::<serde_json::Value>(&body_of(res).await).unwrap_or_default();
            (status, json)
        }
    };
    let (status, preview) = post_json(
        "/v1/agents/claude/hooks/plan",
        serde_json::json!({"status": true, "statusline": true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let hashes: Vec<serde_json::Value> = preview["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| serde_json::json!({"path": f["path"], "hash": f.get("before_hash").cloned().unwrap_or_default()}))
        .collect();
    let (status, applied) = post_json(
        "/v1/config/apply",
        serde_json::json!({"changeset_id": preview["changeset_id"], "expected_hashes": hashes}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");

    (st, app)
}

/// A Claude row with StackADE's hooks installed is not ready until its SessionStart arrives, however quiet it is.
#[tokio::test]
async fn fill_with_wait_holds_for_session_start_when_the_hooks_are_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, app) = hooked_claude_state(tmp.path()).await;
    let tab = start_claude(&app, tmp.path()).await;
    let route = format!("/v1/sessions/{tab}/fill");
    let started = Instant::now();
    let filling = tokio::spawn({
        let app = app.clone();
        let req = api("POST", &route, fill_body("hello", true));
        async move { app.oneshot(req).await.unwrap().status() }
    });
    // Quiet for well over 1.5 s, but no SessionStart yet.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!filling.is_finished(), "filled before the SessionStart");
    let res = app
        .clone()
        .oneshot(hook_request("event", &tab, "SessionStart"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(filling.await.unwrap(), StatusCode::NO_CONTENT);
    assert!(started.elapsed() >= Duration::from_secs(3));
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
}

/// Claude sends `SessionStart` only after the folder-trust dialog is answered, and that dialog takes a typed
/// digit as its answer. So a hooked row without its `SessionStart` takes no text, even without `wait`.
#[tokio::test]
async fn fill_without_wait_refuses_a_hooked_claude_row_before_its_session_start() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, app) = hooked_claude_state(tmp.path()).await;
    let tab = start_claude(&app, tmp.path()).await;
    let session = st.session(&tab).unwrap();
    let route = format!("/v1/sessions/{tab}/fill");
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("1", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(body_of(res).await, r#"{"reason":"waiting"}"#);
    // Nothing was typed: the person's Enter reaches the echo agent as an empty line.
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:", Duration::from_secs(10)));
    assert!(
        !output_has(&session, "got:1", Duration::from_millis(300)),
        "the text was typed"
    );

    // The dialog is answered and Claude starts: the fill lands.
    let res = app
        .clone()
        .oneshot(hook_request("event", &tab, "SessionStart"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("hello", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
}

/// Fill reads the harness running in the tab now (#406), not what the tab was launched as: a Claude in a shell tab is
/// held until its SessionStart, as a launched one is.
#[tokio::test]
async fn fill_holds_for_the_session_start_of_the_claude_running_in_the_tab_now() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, app) = hooked_claude_state(tmp.path()).await;
    let fill = |tab: &str| {
        let req = api("POST", &format!("/v1/sessions/{tab}/fill"), fill_body("hello", false));
        let app = app.clone();
        async move {
            let res = app.oneshot(req).await.unwrap();
            let status = res.status();
            (status, body_of(res).await)
        }
    };

    // A shell tab whose hooks say Claude runs in it.
    let shell = start(&app, "echoer", tmp.path()).await;
    assert!(st.registry().mark_hook_agent(&shell, "claude", None));
    assert_eq!(
        fill(&shell).await,
        (StatusCode::CONFLICT, r#"{"reason":"waiting"}"#.into())
    );
    let res = app
        .clone()
        .oneshot(hook_request("event", &shell, "SessionStart"))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(fill(&shell).await.0, StatusCode::NO_CONTENT);
    if let Some(session) = st.remove_session(&shell) {
        session.force_kill();
    }
}

/// Where the injected lookup says an agent's `command` is: an empty file of a name no real program has, made by
/// `agent_state`, and never run.
fn stand_in(command: &str) -> Option<std::path::PathBuf> {
    let dir = std::env::temp_dir().join(format!("stackade-fill-test-{}", std::process::id()));
    Some(dir.join(format!("{command}-stackade-test.exe")))
}

/// A state whose agent lookups are injected, so no test depends on what this PC has installed or runs a real program:
/// every command resolves to `stand_in`, and `--version` answers as Grok Build without running anything (only Grok
/// Build's search asks it, and only of a file that exists). The tabs run the echo agent, which only prints the launch
/// line it is given.
fn agent_state(home: &Path) -> AppState {
    let grok = stand_in("grok").unwrap();
    std::fs::create_dir_all(grok.parent().unwrap()).unwrap();
    std::fs::write(&grok, "").unwrap();
    state(home)
        .with_agent_check(|_| true)
        .with_tab_path(|| None)
        .with_agent_path(stand_in)
        .with_agent_versions(stackade_core::agents::identify::VersionCache::with_reader(|_| {
            Some("grok 1.2.3 (abc1234)\n".into())
        }))
}

async fn start_agent(app: &axum::Router, agent: &str, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "echoer", "agent": agent, "cwd": cwd.to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let body = body_of(res).await;
    assert_eq!(status, StatusCode::OK, "{agent}: {body}");
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Fills `tab` with `text`: the status and the body.
async fn fill_answer(app: &axum::Router, tab: &str, text: &str, wait: bool) -> (StatusCode, String) {
    let req = api("POST", &format!("/v1/sessions/{tab}/fill"), fill_body(text, wait));
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    (status, body_of(res).await)
}

/// The refusal `fill` and `/input` answer a tab running the recognised harness named `cli` with.
fn recognised_refusal(cli: &str) -> (StatusCode, String) {
    let line = format!("StackADE can't tell when it is safe to type into {cli}, so it types nothing there.");
    (StatusCode::CONFLICT, serde_json::json!({ "reason": line }).to_string())
}

/// A quiet tab whose harness is `id`, the recognised harness named `cli`, refuses a fill of a digit at once, with and
/// without `wait`, and the same digit through `/input`, and nothing reaches its pty.
async fn types_nothing_into(app: &axum::Router, st: &AppState, tab: &str, id: &str, cli: &str) {
    let refused = recognised_refusal(cli);
    let session = st.session(tab).unwrap();
    // Quiet output would make `wait` ready: it is refused at once all the same, never held for 30 s or typed.
    tokio::time::sleep(Duration::from_millis(1600)).await;
    assert_eq!(st.registry().row(tab).unwrap().harness.as_deref(), Some(id), "{cli}");
    let started = Instant::now();
    for wait in [false, true] {
        assert_eq!(fill_answer(app, tab, "1", wait).await, refused, "{cli}, wait {wait}");
    }
    assert!(started.elapsed() < Duration::from_secs(5), "{cli}: held");
    let input = api(
        "POST",
        &format!("/v1/sessions/{tab}/input"),
        Some(serde_json::json!({ "text": "1" })),
    );
    let res = app.clone().oneshot(input).await.unwrap();
    let status = res.status();
    assert_eq!((status, body_of(res).await), refused, "{cli}: /input");
    // Nothing was typed: the person's Enter reaches the echo agent as an empty line.
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:", Duration::from_secs(10)), "{cli}");
    assert!(
        !output_has(&session, "got:1", Duration::from_millis(300)),
        "{cli}: the text was typed"
    );
}

/// #464: StackADE can't see a recognised harness's menus (Grok Build's permission card picks an option on any digit,
/// `docs/research/2026-12-10-grok-card-hooks.md`), so `fill` types nothing into a tab launched as one. A tab launched
/// as a supported harness is still typed into.
#[tokio::test]
async fn fill_never_types_into_a_tab_launched_as_a_recognised_harness() {
    let tmp = tempfile::tempdir().unwrap();
    let st = agent_state(&tmp.path().join("home"));
    let app = router(st.clone());
    let qwen = start_agent(&app, "qwen", tmp.path()).await;
    types_nothing_into(&app, &st, &qwen, "qwen", "Qwen Code").await;

    let codex = start_agent(&app, "codex", tmp.path()).await;
    let session = st.session(&codex).unwrap();
    assert_eq!(
        fill_answer(&app, &codex, "hello", false).await.0,
        StatusCode::NO_CONTENT
    );
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:hello", Duration::from_secs(10)));
    for tab in [qwen, codex] {
        if let Some(session) = st.remove_session(&tab) {
            session.force_kill();
        }
    }
}

/// #508: the side pane's `paste` and `paste-paths` follow the same rule as `fill`: nothing is typed into a tab launched as
/// a recognised harness, whose row names it, and a tab launched as a supported one is typed into as before.
#[tokio::test]
async fn paste_and_paste_paths_never_type_into_a_tab_launched_as_a_recognised_harness() {
    let tmp = tempfile::tempdir().unwrap();
    let st = agent_state(&tmp.path().join("home"));
    let app = router(st.clone());
    let file = tmp.path().join("dropped one.txt");
    std::fs::write(&file, b"x").unwrap();
    let file = file.to_string_lossy().into_owned();
    let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(b"rest");

    // Saves a PNG for `tab`, then pastes it and the dropped file: the two answers.
    let paste_both = |tab: String| {
        let (app, png, file) = (app.clone(), png.clone(), file.clone());
        async move {
            let save = Request::builder()
                .method("POST")
                .uri(format!("/v1/sessions/{tab}/attachments"))
                .header(header::HOST, format!("127.0.0.1:{PORT}"))
                .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header(header::CONTENT_TYPE, "image/png")
                .body(Body::from(png))
                .unwrap();
            let saved: serde_json::Value =
                serde_json::from_str(&body_of(app.clone().oneshot(save).await.unwrap()).await).unwrap();
            let name = saved["name"].as_str().unwrap().to_string();
            let mut answers = Vec::new();
            for (route, body) in [
                ("paste", serde_json::json!({ "attachment": name, "text": "1" })),
                ("paste-paths", serde_json::json!({ "paths": [file] })),
            ] {
                let res = app
                    .clone()
                    .oneshot(api("POST", &format!("/v1/sessions/{tab}/{route}"), Some(body)))
                    .await
                    .unwrap();
                let status = res.status();
                answers.push((status, body_of(res).await));
            }
            answers
        }
    };

    let qwen = start_agent(&app, "qwen", tmp.path()).await;
    let session = st.session(&qwen).unwrap();
    tokio::time::sleep(Duration::from_millis(1600)).await;
    assert_eq!(st.registry().row(&qwen).unwrap().harness.as_deref(), Some("qwen"));
    let refused = recognised_refusal("Qwen Code");
    assert_eq!(paste_both(qwen.clone()).await, vec![refused.clone(), refused]);
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:", Duration::from_secs(10)));
    assert!(
        !output_has(&session, "got:\"", Duration::from_millis(300)),
        "a paste was typed"
    );

    let codex = start_agent(&app, "codex", tmp.path()).await;
    let session = st.session(&codex).unwrap();
    let answers = paste_both(codex.clone()).await;
    assert!(
        answers.iter().all(|(status, _)| *status == StatusCode::NO_CONTENT),
        "{answers:?}"
    );
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "dropped one.txt", Duration::from_secs(10)));
    for tab in [qwen, codex] {
        if let Some(session) = st.remove_session(&tab) {
            session.force_kill();
        }
    }
}

/// #464, the owner's rule: the copy rule holds whenever the tab's foreground program is a recognised harness, typed
/// into a shell tab too. Only the foreground watcher names one there (a hook can't), and it would take a forged
/// reading back within a second or two, so the router is built outside any runtime, where it starts no watcher.
#[test]
fn fill_never_types_into_a_recognised_harness_run_in_front_of_a_shell() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"));
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let shell = start(&app, "echoer", tmp.path()).await;
        let in_front = |program: &str| {
            let generation = st.registry().generation(&shell).unwrap();
            st.registry().set_foreground(
                &shell,
                generation,
                Some(stackade_protocol::api::Foreground {
                    program: program.into(),
                    command_line: None,
                    agent: Some(program.into()),
                }),
            );
        };
        in_front("grok");
        types_nothing_into(&app, &st, &shell, "grok", "Grok Build").await;
        // What the person sends to Grok Build in front of a shell on Windows itself is copied, as to a tab launched as it.
        if cfg!(windows) {
            assert_eq!(
                send_answer(&app, &shell, "1", false).await,
                (StatusCode::OK, r#"{"paste_into":"Grok Build"}"#.into())
            );
        }

        // Codex CLI in front of the same shell is typed into.
        in_front("codex");
        let session = st.session(&shell).unwrap();
        assert_eq!(
            fill_answer(&app, &shell, "hello", false).await.0,
            StatusCode::NO_CONTENT
        );
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:hello", Duration::from_secs(10)));
        if let Some(session) = st.remove_session(&shell) {
            session.force_kill();
        }
    });
}

/// Types `text` into `tab` through `/input`: the status and the body.
async fn input_answer(app: &axum::Router, tab: &str, text: &str) -> (StatusCode, String) {
    let body = Some(serde_json::json!({ "text": text }));
    let res = app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/input"), body))
        .await
        .unwrap();
    let status = res.status();
    (status, body_of(res).await)
}

/// A fresh reading of a tab's processes that finds Grok Build in front, as one would right after the person typed `grok`
/// into the tab's shell, before the watcher's next reading.
fn grok_read_now(_: &stackade_core::agents::manifest::Agents, _: &Session) -> Option<Option<String>> {
    Some(Some("grok".into()))
}

/// #464, the lead's ruling: the watcher reads a shell tab once a second, so a request within that second of the person
/// typing `grok` finds no harness in the row. Right before it writes, a route reads the tab's processes again and judges
/// by that reading too: `fill` and `/input` refuse, and `send` copies on Windows. The Sidebar Shell's tab has no row at
/// all, and `/input` judges it by the fresh reading alone. Built outside a runtime, where no watcher runs, so the row's
/// reading stays empty.
#[test]
fn a_harness_the_watcher_has_not_read_yet_is_judged_by_a_fresh_reading() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home")).with_foreground_reader(grok_read_now);
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let refused = recognised_refusal("Grok Build");
        let shell = start(&app, "echoer", tmp.path()).await;
        let session = st.session(&shell).unwrap();
        assert_eq!(st.registry().row(&shell).unwrap().harness, None);
        for wait in [false, true] {
            assert_eq!(fill_answer(&app, &shell, "1", wait).await, refused, "wait {wait}");
        }
        assert_eq!(input_answer(&app, &shell, "1").await, refused, "/input");
        if cfg!(windows) {
            assert_eq!(
                send_answer(&app, &shell, "1", false).await,
                (StatusCode::OK, r#"{"paste_into":"Grok Build"}"#.into())
            );
        }
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:", Duration::from_secs(10)));
        assert!(
            !output_has(&session, "got:1", Duration::from_millis(300)),
            "the text was typed"
        );

        let body = serde_json::json!({ "cols": 80, "rows": 24, "cwd": tmp.path().to_string_lossy() });
        let res = app
            .clone()
            .oneshot(api("POST", "/v1/shell-panel", Some(body)))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let panel: serde_json::Value = serde_json::from_str(&body_of(res).await).unwrap();
        let panel = panel["tab_id"].as_str().unwrap().to_string();
        assert!(st.registry().row(&panel).is_none());
        let panel_session = st.session(&panel).unwrap();
        assert_eq!(input_answer(&app, &panel, "1").await, refused, "the Sidebar Shell");
        panel_session.write_input(b"\r".to_vec());
        assert!(output_has(&panel_session, "got:", Duration::from_secs(10)));
        assert!(
            !output_has(&panel_session, "got:1", Duration::from_millis(300)),
            "the text was typed into the Sidebar Shell"
        );
        for tab in [shell, panel] {
            if let Some(session) = st.remove_session(&tab) {
                session.force_kill();
            }
        }
    });
}

static ASK_IN_FILL: common::AskOnRead = common::AskOnRead::new();
fn ask_in_fill(_: &stackade_core::agents::manifest::Agents, _: &Session) -> Option<Option<String>> {
    ASK_IN_FILL.read()
}

/// #510: a permission request that comes while `fill` reads the tab's processes, right before it writes, is never
/// answered by the text: `fill` judges the tab again after the read, answers that it is waiting and types nothing, and
/// the question still waits. Built outside a runtime, as above.
#[test]
fn fill_never_types_behind_a_question_asked_while_the_tab_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home")).with_foreground_reader(ask_in_fill);
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let shell = start(&app, "echoer", tmp.path()).await;
        let session = st.session(&shell).unwrap();
        ASK_IN_FILL.arm(&st, &shell, 1);
        assert_eq!(
            fill_answer(&app, &shell, "1", false).await,
            (StatusCode::CONFLICT, r#"{"reason":"waiting"}"#.into())
        );
        assert!(ASK_IN_FILL.still_asks(), "the question counts as answered");
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:", Duration::from_secs(10)));
        assert!(
            !output_has(&session, "got:1", Duration::from_millis(300)),
            "the text was typed"
        );
        if let Some(session) = st.remove_session(&shell) {
            session.force_kill();
        }
    });
}

/// The person's Enter reaches the echo agent as an empty line: no digit was typed before it.
fn assert_nothing_typed(session: &Session, case: &str) {
    session.write_input(b"\r".to_vec());
    assert!(output_has(session, "got:", Duration::from_secs(10)), "{case}");
    assert!(
        !output_has(session, "got:1", Duration::from_millis(300)),
        "{case}: the text was typed"
    );
}

/// #717: `/input` carries StackADE's own text ("Ask <agent> to fix them"), so a digit in it never answers a question of
/// the harness's. It is refused, nothing reaches the terminal and the question still waits; once the person answered
/// with a key of their own, the text is typed.
#[tokio::test]
async fn input_never_answers_an_open_question_of_any_harness() {
    let tmp = tempfile::tempdir().unwrap();
    let st = claude_state(&tmp.path().join("home"))
        .with_codex_version(Some("0.163.0".into()))
        .with_agy_version(Some("1.4.7".into()));
    let app = router(st.clone());
    for agent in ["claude", "codex", "antigravity"] {
        let tab = if agent == "antigravity" {
            start_agy(&app, tmp.path()).await
        } else {
            let tab = start(&app, "echoer", tmp.path()).await;
            assert!(st.registry().mark_hook_agent(&tab, agent, None), "{agent}");
            tab
        };
        let asks = if agent == "antigravity" {
            agy_request("statusline", &tab, "statusline", "pending", None)
        } else {
            let mut asks = hook_request("permission", &tab, "PermissionRequest");
            asks.headers_mut().insert("x-stackade-agent", agent.parse().unwrap());
            asks
        };
        let status = app.clone().oneshot(asks).await.unwrap().status();
        assert_eq!(status, StatusCode::NO_CONTENT, "{agent}");
        assert!(st.registry().awaits_answer(&tab), "{agent} asks");
        let session = st.session(&tab).unwrap();

        assert_eq!(
            input_answer(&app, &tab, "1").await,
            (StatusCode::CONFLICT, r#"{"reason":"waiting"}"#.into()),
            "{agent}"
        );
        assert!(st.registry().awaits_answer(&tab), "{agent}: it counts as answered");
        assert_nothing_typed(&session, agent);

        st.typed_in_terminal(&tab, b"\r");
        assert!(!st.registry().awaits_answer(&tab), "{agent}: the person's key");
        assert_eq!(
            input_answer(&app, &tab, "hello").await.0,
            StatusCode::NO_CONTENT,
            "{agent}"
        );
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:hello", Duration::from_secs(10)), "{agent}");
        st.remove_session(&tab).unwrap().force_kill();
    }
}

static ASK_IN_INPUT: common::AskOnRead = common::AskOnRead::new();
fn ask_in_input(_: &stackade_core::agents::manifest::Agents, _: &Session) -> Option<Option<String>> {
    ASK_IN_INPUT.read()
}

/// #717: a question asked while `/input` reads the tab's processes, right before it writes, is never answered by the
/// text either, as for `fill` (#510). Built outside a runtime, as above.
#[test]
fn input_never_types_behind_a_question_asked_while_the_tab_is_read() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home")).with_foreground_reader(ask_in_input);
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let shell = start(&app, "echoer", tmp.path()).await;
        let session = st.session(&shell).unwrap();
        ASK_IN_INPUT.arm(&st, &shell, 1);
        assert_eq!(
            input_answer(&app, &shell, "1").await,
            (StatusCode::CONFLICT, r#"{"reason":"waiting"}"#.into())
        );
        assert!(ASK_IN_INPUT.still_asks(), "the question counts as answered");
        assert_nothing_typed(&session, "/input");
        st.remove_session(&shell).unwrap().force_kill();
    });
}

/// #717: Claude Code's folder-trust dialog takes a digit as its answer, and no hook tells of it, so `/input` types
/// nothing into a hooked Claude row before its `SessionStart`, as `fill` doesn't.
#[tokio::test]
async fn input_refuses_a_hooked_claude_row_before_its_session_start() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, app) = hooked_claude_state(tmp.path()).await;
    let tab = start_claude(&app, tmp.path()).await;
    let session = st.session(&tab).unwrap();
    assert_eq!(
        input_answer(&app, &tab, "1").await,
        (StatusCode::CONFLICT, r#"{"reason":"waiting"}"#.into())
    );
    assert_nothing_typed(&session, "/input");
    let start = hook_request("event", &tab, "SessionStart");
    assert_eq!(
        app.clone().oneshot(start).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    assert_eq!(input_answer(&app, &tab, "hello").await.0, StatusCode::NO_CONTENT);
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:hello", Duration::from_secs(10)));
    st.remove_session(&tab).unwrap().force_kill();
}

/// #717: the same through the window's door, for an administrator tab.
#[tokio::test]
async fn own_text_refuses_an_elevated_hooked_claude_row_before_its_session_start() {
    let tmp = tempfile::tempdir().unwrap();
    let (st, app) = hooked_claude_state(tmp.path()).await;
    st.registry().reserve(
        "te",
        stackade_core::registry::Relaunch {
            elevated: true,
            profile_id: "echoer".into(),
            agent: Some("claude".into()),
            cwd: String::new(),
            mode: None,
            name: "te".into(),
            preset: None,
        },
    );
    let spec = stackade_core::pty::SpawnSpec {
        argv: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "echo".into()],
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
    };
    let session = Session::spawn_marked_elevated_for_tests("te".into(), spec).unwrap();
    st.insert_session(session.clone());
    let trusted = st.trusted_for_tests();
    assert_eq!(trusted.type_own_text("te", "1").await, Err("waiting".into()));
    assert_nothing_typed(&session, "the window's door");
    let start = hook_request("event", "te", "SessionStart");
    assert_eq!(
        app.clone().oneshot(start).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    trusted.type_own_text("te", "hello").await.unwrap();
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:hello", Duration::from_secs(10)));
    st.remove_session("te").unwrap().force_kill();
}

/// A fresh reading that finds an `agent` no install folder placed in front (#509): its file can't be read, or is in no
/// folder Grok Build or Cursor CLI installs it in.
fn unplaced_agent_read_now(_: &stackade_core::agents::manifest::Agents, _: &Session) -> Option<Option<String>> {
    Some(Some(stackade_core::agents::recognised::unplaced("agent")))
}

/// #509, the lead's ruling: an `agent` a fresh reading can't place may be Grok Build's or Cursor CLI's, so `fill` and
/// `/input` refuse it by its program's name, and `send` copies on Windows with the text to paste into `agent`. The row
/// shows no harness: it never shows a guess.
#[test]
fn an_agent_a_fresh_reading_cannot_place_is_never_typed_into() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home")).with_foreground_reader(unplaced_agent_read_now);
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let refused = recognised_refusal("agent");
        let shell = start(&app, "echoer", tmp.path()).await;
        let session = st.session(&shell).unwrap();
        assert_eq!(st.registry().row(&shell).unwrap().harness, None);
        for wait in [false, true] {
            assert_eq!(fill_answer(&app, &shell, "1", wait).await, refused, "wait {wait}");
        }
        assert_eq!(input_answer(&app, &shell, "1").await, refused, "/input");
        if cfg!(windows) {
            assert_eq!(
                send_answer(&app, &shell, "1", false).await,
                (StatusCode::OK, r#"{"paste_into":"agent"}"#.into())
            );
        }
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:", Duration::from_secs(10)));
        assert!(
            !output_has(&session, "got:1", Duration::from_millis(300)),
            "the text was typed"
        );
        assert_eq!(st.registry().row(&shell).unwrap().harness, None);
        if let Some(session) = st.remove_session(&shell) {
            session.force_kill();
        }
    });
}

/// Sends `text` to `tab` as `stade send` does: the status and the body.
async fn send_answer(app: &axum::Router, tab: &str, text: &str, wait: bool) -> (StatusCode, String) {
    let req = api("POST", &format!("/v1/sessions/{tab}/send"), fill_body(text, wait));
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    (status, body_of(res).await)
}

/// The owner's rulings of 2026-12-10 on #464: what the person sends through `stade send` is typed into a recognised
/// harness, as into a supported one: only `fill` and `/input` refuse it.
#[tokio::test]
async fn send_types_into_a_recognised_harness_and_a_supported_one() {
    let tmp = tempfile::tempdir().unwrap();
    let st = agent_state(&tmp.path().join("home"));
    let app = router(st.clone());
    for agent in ["qwen", "codex"] {
        let tab = start_agent(&app, agent, tmp.path()).await;
        let session = st.session(&tab).unwrap();
        assert_eq!(
            send_answer(&app, &tab, "hello", false).await,
            (StatusCode::NO_CONTENT, String::new()),
            "{agent}"
        );
        // No Enter was added: the person presses it, and the line is the text.
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:hello", Duration::from_secs(10)), "{agent}");
        if let Some(session) = st.remove_session(&tab) {
            session.force_kill();
        }
    }
}

/// The owner's rulings of 2026-12-10 on #464: on Windows itself a digit answers Grok Build's cards, and Cursor CLI's
/// `agent` may be Grok Build's program, so what the person sends to either is copied: the answer says where to paste it,
/// and nothing is typed, with or without `wait`.
#[cfg(windows)]
#[tokio::test]
async fn send_to_grok_or_cursor_on_windows_answers_copy_and_types_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let st = agent_state(&tmp.path().join("home"));
    let app = router(st.clone());
    for (agent, cli) in [("grok", "Grok Build"), ("cursor", "Cursor CLI")] {
        let tab = start_agent(&app, agent, tmp.path()).await;
        let session = st.session(&tab).unwrap();
        tokio::time::sleep(Duration::from_millis(1600)).await;
        let copy = (StatusCode::OK, serde_json::json!({ "paste_into": cli }).to_string());
        let started = Instant::now();
        for wait in [false, true] {
            assert_eq!(send_answer(&app, &tab, "1", wait).await, copy, "{agent}, wait {wait}");
        }
        assert!(started.elapsed() < Duration::from_secs(5), "{agent}: held");
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:", Duration::from_secs(10)), "{agent}");
        assert!(
            !output_has(&session, "got:1", Duration::from_millis(300)),
            "{agent}: the text was typed"
        );
        if let Some(session) = st.remove_session(&tab) {
            session.force_kill();
        }
    }
}

/// #464: an own agent is judged by the program it runs, as #420 maps one to its harness. One whose program is Grok
/// Build's is Grok Build's for `fill` and `/input` (refused) and, on Windows itself, for `send` (copied); one whose
/// program is Qwen Code's is refused by `fill` and still typed into by `send`. Cursor CLI's Windows command is `agent`,
/// which no running program is named by (its `exe_names` hold only `cursor-agent`) and which may be Grok Build's
/// program: an own agent whose command is `agent` is Cursor CLI's by the recognised table's commands.
#[tokio::test]
async fn an_own_agent_is_judged_by_the_harness_its_program_is() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let own = |id: &str, command: &str| {
        serde_json::json!({
            "id": id, "name": id, "cli": id, "mark": "generic", "commands": [command], "exe_names": [],
            "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null, "modes": {},
        })
    };
    let agents = [
        own("my-grok", "grok"),
        own("my-qwen", "qwen"),
        own("my-cursor", "agent"),
    ];
    std::fs::write(
        home.join("agents.json"),
        serde_json::json!({"version": 1, "agents": agents}).to_string(),
    )
    .unwrap();
    let st = agent_state(&home);
    let app = router(st.clone());

    let grok = start_agent(&app, "my-grok", tmp.path()).await;
    types_nothing_into(&app, &st, &grok, "my-grok", "Grok Build").await;
    if cfg!(windows) {
        assert_eq!(
            send_answer(&app, &grok, "1", false).await,
            (StatusCode::OK, r#"{"paste_into":"Grok Build"}"#.into())
        );
    }

    let cursor = start_agent(&app, "my-cursor", tmp.path()).await;
    types_nothing_into(&app, &st, &cursor, "my-cursor", "Cursor CLI").await;
    if cfg!(windows) {
        assert_eq!(
            send_answer(&app, &cursor, "1", false).await,
            (StatusCode::OK, r#"{"paste_into":"Cursor CLI"}"#.into())
        );
    }
    if let Some(session) = st.remove_session(&cursor) {
        session.force_kill();
    }

    let qwen = start_agent(&app, "my-qwen", tmp.path()).await;
    types_nothing_into(&app, &st, &qwen, "my-qwen", "Qwen Code").await;
    let session = st.session(&qwen).unwrap();
    assert_eq!(send_answer(&app, &qwen, "hello", false).await.0, StatusCode::NO_CONTENT);
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:hello", Duration::from_secs(10)));
    for tab in [grok, qwen] {
        if let Some(session) = st.remove_session(&tab) {
            session.force_kill();
        }
    }
}

/// `send` keeps `fill`'s refusals and checks: the text, an unknown tab, an ended row.
#[tokio::test]
async fn send_keeps_fills_refusals() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"));
    let app = router(st.clone());
    assert_eq!(
        send_answer(&app, "nope", "x", false).await,
        (StatusCode::NOT_FOUND, "No such terminal.".into())
    );
    let tab = start(&app, "printer", tmp.path()).await;
    assert_eq!(
        send_answer(&app, &tab, "a\rb", false).await,
        (
            StatusCode::BAD_REQUEST,
            "The text can't hold line breaks or other control characters: StackADE never presses Enter.".into()
        )
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while st.registry().row(&tab).unwrap().running() {
        assert!(Instant::now() < deadline, "the printer never exited");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for wait in [false, true] {
        assert_eq!(
            send_answer(&app, &tab, "hello", wait).await,
            (StatusCode::CONFLICT, r#"{"reason":"ended"}"#.into())
        );
    }
}

/// PLAN's refusals come before the seam's answer (`docs/PLAN.md`, the elevated slice's decisions 8 and 9): a paused tab
/// is refused whatever runs in it, so `send` to a paused Grok Build tab on Windows says it is paused and copies nothing.
#[tokio::test]
async fn send_refuses_a_paused_tab_before_it_copies() {
    let tmp = tempfile::tempdir().unwrap();
    let st = agent_state(&tmp.path().join("home"));
    let app = router(st.clone());
    let shell = start(&app, "echoer", tmp.path()).await;
    let grok = start_agent(&app, "grok", tmp.path()).await;
    for tab in [&shell, &grok] {
        let res = app
            .clone()
            .oneshot(api("POST", &format!("/v1/sessions/{tab}/pause"), None))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::NO_CONTENT, "{tab}");
        for wait in [false, true] {
            assert_eq!(
                send_answer(&app, tab, "1", wait).await,
                (StatusCode::CONFLICT, r#"{"reason":"It is paused."}"#.into()),
                "{tab}, wait {wait}"
            );
        }
    }
    for tab in [shell, grok] {
        if let Some(session) = st.remove_session(&tab) {
            session.thaw();
            session.force_kill();
        }
    }
}

/// Puts `program`, a harness, in front of `tab`'s shell, as the foreground watcher would.
fn put_in_front(st: &AppState, tab: &str, program: &str) {
    let generation = st.registry().generation(tab).unwrap();
    st.registry().set_foreground(
        tab,
        generation,
        Some(stackade_protocol::api::Foreground {
            program: program.into(),
            command_line: None,
            agent: Some(program.into()),
        }),
    );
}

/// #464: `wait` judges the tab at every look, so a recognised harness that comes to the front while it holds the text
/// back is refused, never typed into once the tab is ready. A pending answer keeps the tab not ready until then. Built
/// outside a runtime, where no watcher takes the forged reading back.
#[test]
fn fill_refuses_a_recognised_harness_that_comes_to_the_front_while_wait_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"));
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let shell = start(&app, "echoer", tmp.path()).await;
        let session = st.session(&shell).unwrap();
        st.registry().question_asked(
            shell.as_str(),
            &serde_json::json!({"hook_event_name": "PermissionRequest"}),
        );
        let held = tokio::spawn({
            let (app, shell) = (app.clone(), shell.clone());
            async move { fill_answer(&app, &shell, "1", true).await }
        });
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(!held.is_finished(), "wait didn't hold the text back");
        put_in_front(&st, &shell, "grok");
        let answer = tokio::time::timeout(Duration::from_secs(5), held)
            .await
            .expect("wait went on holding")
            .unwrap();
        assert_eq!(answer, recognised_refusal("Grok Build"));
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:", Duration::from_secs(10)));
        assert!(
            !output_has(&session, "got:1", Duration::from_millis(300)),
            "the text was typed"
        );
        if let Some(session) = st.remove_session(&shell) {
            session.force_kill();
        }
    });
}

/// The owner's ruling of 2026-12-10 on #464, at the route: in a WSL distro Grok Build's cards ignore a paste, so what the
/// person sends to Grok Build in front of a WSL tab's shell is typed, on Windows too (`platform_of`). `fill` still
/// refuses it there: StackADE's own requests copy for every recognised harness. Built outside a runtime, where no
/// watcher takes the forged reading back. The distro and host lookups are stand-ins, as in the attachments tests.
#[test]
fn send_types_into_grok_in_front_of_a_wsl_tab() {
    common::tie_children_to_test();
    let tmp = tempfile::tempdir().unwrap();
    let command = vec![env!("CARGO_BIN_EXE_fake-agent").into(), "echo".into()];
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        tmp.path().join("home"),
        vec![common::family_profile("wsl", command, ShellFamily::Wsl)],
    )
    .with_default_distro(|| None)
    .with_wsl_host(|_| None);
    let app = router(st.clone());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let tab = start(&app, "wsl", tmp.path()).await;
        let session = st.session(&tab).unwrap();
        put_in_front(&st, &tab, "grok");
        assert_eq!(
            fill_answer(&app, &tab, "1", false).await,
            recognised_refusal("Grok Build")
        );
        assert_eq!(
            send_answer(&app, &tab, "hello", false).await,
            (StatusCode::NO_CONTENT, String::new())
        );
        session.write_input(b"\r".to_vec());
        assert!(output_has(&session, "got:hello", Duration::from_secs(10)));
        if let Some(session) = st.remove_session(&tab) {
            session.force_kill();
        }
    });
}

async fn start_agy(app: &axum::Router, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "echoer", "agent": "antigravity", "cwd": cwd.to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    serde_json::from_str::<serde_json::Value>(&body_of(res).await).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// An Antigravity hook call carrying a recorded fixture: `hooks/<name>` for an event, `statusline/<name>` for the
/// status line.
fn agy_request(role: &str, tab: &str, dir: &str, name: &str, event: Option<&str>) -> Request<Body> {
    let file = format!(
        "{}/tests/fixtures/antigravity/{dir}/1.4.7/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut body: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    if let Some(event) = event {
        body["hook_event_name"] = event.into();
    }
    let mut req = api("POST", "/v1/hook", None);
    *req.body_mut() = Body::from(body.to_string());
    let h = req.headers_mut();
    h.insert("x-stackade-role", role.parse().unwrap());
    h.insert("x-stackade-agent", "antigravity".parse().unwrap());
    h.insert("x-stackade-tab", tab.parse().unwrap());
    h.insert("x-stackade-version", "0.0.0".parse().unwrap());
    req
}

/// agy asks for a tool's confirmation in its own prompt and stays Working: only the status line's
/// `tool_confirmation_pending` says so. A digit typed there would answer it.
#[tokio::test]
async fn fill_without_wait_refuses_an_antigravity_row_showing_its_own_prompt() {
    let tmp = tempfile::tempdir().unwrap();
    let st = state(&tmp.path().join("home"))
        .with_agy_version(Some("1.4.7".into()))
        .with_agent_check(|_| true)
        .with_tab_path(|| None);
    let app = router(st.clone());
    let tab = start_agy(&app, tmp.path()).await;
    let session = st.session(&tab).unwrap();
    let post = |req: Request<Body>| {
        let app = app.clone();
        async move { app.oneshot(req).await.unwrap().status() }
    };
    let pre = agy_request("event", &tab, "hooks", "PreToolUse-run_command", Some("PreToolUse"));
    assert_eq!(post(pre).await, StatusCode::NO_CONTENT);
    let pending = || agy_request("statusline", &tab, "statusline", "pending", None);
    assert_eq!(post(pending()).await, StatusCode::NO_CONTENT);
    assert!(
        st.registry().row(&tab).unwrap().attention.is_some(),
        "agy's prompt raised no attention"
    );

    let route = format!("/v1/sessions/{tab}/fill");
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("1", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(body_of(res).await, r#"{"reason":"waiting"}"#);
    // Nothing was typed: the person's Enter reaches the echo agent as an empty line.
    session.write_input(b"\r".to_vec());
    assert!(output_has(&session, "got:", Duration::from_secs(10)));
    assert!(
        !output_has(&session, "got:1", Duration::from_millis(300)),
        "the text was typed"
    );

    // The prompt is answered: the next status line has no pending key, and the fill lands.
    let working = agy_request("statusline", &tab, "statusline", "working", None);
    assert_eq!(post(working).await, StatusCode::NO_CONTENT);
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("hello", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);

    // A key typed in the terminal takes the flag, so it answers the prompt for fill too. The prompt is raised
    // again if the next status line still says it shows.
    assert_eq!(post(pending()).await, StatusCode::NO_CONTENT);
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("1", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::CONFLICT);
    st.typed_in_terminal(&tab, b"y");
    let res = app
        .clone()
        .oneshot(api("POST", &route, fill_body("hello", false)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
}
