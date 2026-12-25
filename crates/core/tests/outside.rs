//! The resume command and "Open in system terminal" through the API. Every session runs the fake agent in `sleep`
//! mode (the profile's command), and no test opens a console window: the state's console only records what it would run.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::outside::ConsoleProbe;
use marshell_core::server::{AppState, router};
#[cfg(windows)]
use marshell_protocol::api::{LayoutDoc, SavedTab};
use marshell_protocol::api::{Profile, ShellFamily};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5561;
const ORIGIN: &str = "http://tauri.localhost";
/// What the state's tab PATH is swapped to, so no test depends on this machine's PATH.
const TAB_PATH: &str = "/zz-marshell-tab-path";
const OPEN_IN_TERMINAL: &str = "It's open in a system terminal.";

fn key() -> Option<String> {
    Some("sk-marshell-test-0000".into())
}

/// Every harness is found, in a folder no test looks into: Command Prompt's line names that file.
fn on_path(command: &str) -> Option<PathBuf> {
    Some(PathBuf::from(format!(r"C:\tools\{command}.exe")))
}

fn sleeper() -> Profile {
    common::tie_children_to_test();
    Profile {
        id: "sleeper".into(),
        name: "sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn state(home: &Path) -> AppState {
    state_with(home, vec![sleeper()])
}

/// `state`, with `profiles` for its shells.
fn state_with(home: &Path, profiles: Vec<Profile>) -> AppState {
    // An agent with no continue flag and one with a continue flag, as a person's own agents.json can hold.
    let own = json!({
        "id": "no-resume", "name": "No Resume", "cli": "No Resume", "mark": "copilot", "commands": ["no-resume"],
        "prompt": {"style": "none"}, "continue": null, "modes": {"manual": []},
    });
    let continues = json!({
        "id": "goes-on", "name": "Goes On", "cli": "Goes On", "mark": "generic", "commands": ["goes-on"],
        "prompt": {"style": "none"}, "continue": ["--continue"], "modes": {"manual": []},
    });
    // An own agent whose program is a Codex (`codex-` names one), set up its own way.
    let codex = json!({
        "id": "my-codex", "name": "My Codex", "cli": "My Codex", "mark": "generic", "commands": ["codex-own"],
        "prompt": {"style": "none"}, "continue": ["resume", "--last"], "modes": {"manual": []},
    });
    std::fs::write(
        home.join("agents.json"),
        json!({"version": 1, "agents": [own, continues, codex]}).to_string(),
    )
    .unwrap();
    AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.to_path_buf(), profiles)
        .with_agent_check(|_| true)
        .with_agent_path(on_path)
        .with_codex_version(Some("9.9.9".into()))
        .with_deepseek_key(key)
        .with_tab_path(|| Some(TAB_PATH.into()))
        .with_default_distro_now(|| None)
        .with_console(record_console)
}

/// Stands in for the console window: writes the command it would run to `opened.txt` in its folder, and the
/// environment and PATH it was given to `env.txt` and `path.txt`. Its probe says "running" until the test creates
/// `exited.txt` there. A new console is running, so it removes a leftover `exited.txt`. It fails with "boom" while
/// `fail.txt` is there.
fn record_console(
    argv: &[String],
    env: &[(String, String)],
    path: Option<&OsStr>,
    cwd: &Path,
) -> std::io::Result<ConsoleProbe> {
    if cwd.join("fail.txt").exists() {
        return Err(std::io::Error::other("boom"));
    }
    std::fs::write(cwd.join("opened.txt"), argv.join("\n"))?;
    let lines: Vec<String> = env.iter().map(|(name, value)| format!("{name}={value}")).collect();
    std::fs::write(cwd.join("env.txt"), lines.join("\n"))?;
    std::fs::write(
        cwd.join("path.txt"),
        path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
    )?;
    let exited = cwd.join("exited.txt");
    let _ = std::fs::remove_file(&exited);
    Ok(Box::new(move || !exited.exists()))
}

/// Like `record_console`, but slow, so a second request arrives while the first is still starting.
fn slow_console(
    argv: &[String],
    env: &[(String, String)],
    path: Option<&OsStr>,
    cwd: &Path,
) -> std::io::Result<ConsoleProbe> {
    std::thread::sleep(std::time::Duration::from_millis(400));
    record_console(argv, env, path, cwd)
}

fn api(method: &str, path: &str, body: Option<Value>) -> Request<Body> {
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

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn get(app: &axum::Router, path: &str) -> (StatusCode, Value) {
    let (status, text) = send(app, api("GET", path, None)).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

async fn post(app: &axum::Router, path: &str) -> (StatusCode, Value) {
    let (status, text) = send(app, api("POST", path, None)).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// Starts a session of `agent` (None: a plain shell) in `cwd`; its tab id.
async fn start(app: &axum::Router, agent: Option<&str>, cwd: &Path, extra: Value) -> String {
    let mut body = json!({
        "cols": 80, "rows": 24, "profile_id": "sleeper", "cwd": cwd.to_string_lossy(), "agent": agent,
    });
    for (k, v) in extra.as_object().unwrap() {
        body[k] = v.clone();
    }
    let (status, text) = send(app, api("POST", "/v1/sessions", Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str::<Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Indexes `session` for `tab`, as the SessionStart hook does. The transcript file exists when `write` is set.
fn note(st: &AppState, agent: &str, tab: &str, session: &str, transcript: &Path, cwd: &Path, write: bool) {
    if write {
        std::fs::write(transcript, "{}\n").unwrap();
    }
    let body = json!({
        "hook_event_name": "SessionStart",
        "session_id": session,
        "transcript_path": transcript.to_string_lossy(),
        "cwd": cwd.to_string_lossy(),
    });
    assert!(st.history().note_event(agent, tab, None, &body, 1, None).is_none());
    assert!(st.history().latest_for_tab(tab).is_some(), "the row was not indexed");
}

fn reason(body: &Value) -> &str {
    body["reason"].as_str().unwrap_or_else(|| panic!("no reason in {body}"))
}

#[tokio::test]
async fn resume_command_by_id() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    let claude = start(&app, Some("claude"), work.path(), json!({"mode": "plan"})).await;
    note(
        &st,
        "claude",
        &claude,
        "sess-1",
        &work.path().join("sess-1.jsonl"),
        work.path(),
        true,
    );
    let (status, body) = get(&app, &format!("/v1/sessions/{claude}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["form"], "by_id");
    let command = body["command"].as_str().unwrap();
    assert!(command.contains("--resume sess-1"), "{command}");
    assert!(command.contains("--permission-mode plan"), "{command}");
    assert!(
        command.starts_with(&format!("cd '{}' && ", work.path().display())),
        "{command}"
    );
    assert!(!command.contains(['\r', '\n']));

    let codex = start(&app, Some("codex"), work.path(), json!({})).await;
    let rollout = work.path().join("rollout-2026-01-01T00-00-00-cdx-1.jsonl");
    note(&st, "codex", &codex, "cdx-1", &rollout, work.path(), true);
    let (status, body) = get(&app, &format!("/v1/sessions/{codex}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["form"], "by_id");
    let command = body["command"].as_str().unwrap();
    // In the rollout's folder, which Codex is told with `-C` (#410, the owner's ruling 49).
    assert!(
        command.contains(&format!("codex resume -C '{}' cdx-1", work.path().display())),
        "{command}"
    );
    assert!(!command.contains("--no-daemon"), "{command}");
}

#[tokio::test]
async fn resume_command_falls_back_to_continue_last_then_fresh() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    // No row for the tab: the CLI's own continue flag.
    let claude = start(&app, Some("claude"), work.path(), json!({})).await;
    let (status, body) = get(&app, &format!("/v1/sessions/{claude}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["form"], "continue_last");
    assert!(
        body["command"].as_str().unwrap().ends_with("claude --continue"),
        "{body}"
    );

    // A row whose transcript was never written: a new conversation, with no resume flag.
    let fresh = start(&app, Some("claude"), work.path(), json!({})).await;
    note(
        &st,
        "claude",
        &fresh,
        "new-1",
        &work.path().join("new-1.jsonl"),
        work.path(),
        false,
    );
    let (status, body) = get(&app, &format!("/v1/sessions/{fresh}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["form"], "fresh");
    let command = body["command"].as_str().unwrap();
    assert!(command.ends_with("claude"), "{command}");
}

#[tokio::test]
async fn resume_command_continue_last_for_a_manifest_agent() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let app = router(state(home.path()));

    let mine = start(&app, Some("goes-on"), work.path(), json!({})).await;
    let (status, body) = get(&app, &format!("/v1/sessions/{mine}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["form"], "continue_last");
    assert!(
        body["command"].as_str().unwrap().ends_with("goes-on --continue"),
        "{body}"
    );

    // A recognised harness has no way to continue: refused.
    for (id, name) in [("cursor", "Cursor"), ("aider", "Aider")] {
        let tab = start(&app, Some(id), work.path(), json!({})).await;
        let (status, body) = get(&app, &format!("/v1/sessions/{tab}/resume-command")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(reason(&body), format!("{name} has no resume command."));
    }

    // An agent whose manifest has no `continue`: refused, for the copy and for the console.
    let own = start(&app, Some("no-resume"), work.path(), json!({})).await;
    let (status, body) = get(&app, &format!("/v1/sessions/{own}/resume-command")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&body), "No Resume has no resume command.");
}

#[tokio::test]
async fn resume_command_refuses_a_preset() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let app = router(state(home.path()));

    let tab = start(&app, Some("claude"), work.path(), json!({"preset": "deepseek"})).await;
    let (status, body) = get(&app, &format!("/v1/sessions/{tab}/resume-command")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        reason(&body),
        "A DeepSeek terminal needs Marshell to start it, so there is no command to copy."
    );
}

#[tokio::test]
async fn open_outside_refuses_a_preset() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let app = router(state(home.path()));

    let tab = start(&app, Some("claude"), work.path(), json!({"preset": "deepseek"})).await;
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&body), "A DeepSeek terminal needs Marshell to start it.");
}

#[tokio::test]
async fn open_outside_refuses_a_running_tab() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let app = router(state(home.path()));

    let tab = start(&app, Some("claude"), work.path(), json!({})).await;
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&body), "End the terminal first.");
}

/// Posts Claude's `name` hook event (a 2.1.302 fixture) from `tab`, its body changed by `edit` first.
async fn hook_with(app: &axum::Router, tab: &str, name: &str, edit: impl Fn(&mut Value)) {
    let file = format!(
        "{}/tests/fixtures/claude/2.1.302/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut body: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    edit(&mut body);
    let mut req = api("POST", "/v1/hook", None);
    *req.body_mut() = Body::from(body.to_string());
    let headers = req.headers_mut();
    headers.insert("x-marshell-role", "event".parse().unwrap());
    headers.insert("x-marshell-agent", "claude".parse().unwrap());
    headers.insert("x-marshell-tab", tab.parse().unwrap());
    headers.insert("x-marshell-version", "0.0.0".parse().unwrap());
    let (status, text) = send(app, req).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{name}: {text}");
}

/// Once Claude's SessionEnd arrives, the tab's shell living on doesn't hold the conversation: it opens outside.
#[tokio::test]
async fn open_outside_opens_a_tab_whose_agent_has_ended() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path())
        .with_claude_version(Some("2.1.302".into()))
        .with_claude_compact_paths(home.path().join("user"), Vec::new());
    let app = router(st.clone());

    let tab = start(&app, Some("claude"), work.path(), json!({})).await;
    // The conversation runs in the tab's folder: it opens where Resume would start it (#410, the owner's ruling 15).
    let here = |body: &mut Value| body["cwd"] = work.path().to_string_lossy().as_ref().into();
    hook_with(&app, &tab, "SessionStart", here).await;
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&body), "End the terminal first.");
    assert!(!work.path().join("opened.txt").exists());

    hook_with(&app, &tab, "SessionEnd", here).await;
    assert!(st.session(&tab).is_some_and(|s| !s.has_exited()), "the shell lives on");
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let opened = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
    assert!(opened.contains("claude"), "{opened}");
}

/// #410, the owner's ruling 15: "Open in system terminal" opens where Resume starts the harness, the conversation's own
/// directory, not the folder the tab was launched in; when that directory is gone it refuses with a sentence that says
/// so, never a 500, and opens nothing anywhere else.
#[tokio::test]
async fn open_outside_opens_in_the_conversations_directory_and_refuses_when_it_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let project = work.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    let tab = start(&app, Some("claude"), work.path(), json!({})).await;
    note(
        &st,
        "claude",
        &tab,
        "open-410",
        &project.join("open-410.jsonl"),
        &project,
        true,
    );
    st.session(&tab).unwrap().force_kill();
    let ended = std::time::Instant::now();
    while st.registry().row(&tab).is_some_and(|r| r.running()) {
        assert!(
            ended.elapsed() < std::time::Duration::from_secs(10),
            "the tab never stopped"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let opened = std::fs::read_to_string(project.join("opened.txt")).unwrap();
    assert!(opened.contains("--resume open-410"), "{opened}");
    assert!(!work.path().join("opened.txt").exists());

    // The console it opened has closed; then the conversation's directory goes.
    std::fs::write(project.join("exited.txt"), "").unwrap();
    std::fs::remove_dir_all(&project).unwrap();
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        reason(&body),
        format!("Its directory no longer exists: {}", project.display())
    );
    assert!(!work.path().join("opened.txt").exists());
}

#[tokio::test]
async fn open_outside_refuses_a_plain_shell_and_an_unknown_tab() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let app = router(state(home.path()));

    let shell = start(&app, None, work.path(), json!({})).await;
    assert_eq!(
        post(&app, &format!("/v1/sessions/{shell}/open-outside")).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        get(&app, &format!("/v1/sessions/{shell}/resume-command")).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(&app, "/v1/sessions/nope/open-outside").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/v1/sessions/nope/resume-command").await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn resume_command_for_a_conversation_in_history() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    let tab = start(&app, Some("claude"), work.path(), json!({})).await;
    note(
        &st,
        "claude",
        &tab,
        "hist-1",
        &work.path().join("hist-1.jsonl"),
        work.path(),
        true,
    );

    // Copying works while the conversation runs in a tab; opening outside does not.
    let (status, body) = get(&app, "/v1/history/claude/hist-1/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["form"], "by_id");
    let command = body["command"].as_str().unwrap();
    assert!(command.contains("claude --resume hist-1"), "{command}");
    assert!(
        command.starts_with(&format!("cd '{}' && ", work.path().display())),
        "{command}"
    );
    let (status, body) = post(&app, "/v1/history/claude/hist-1/open-outside").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reason(&body), "End the terminal first.");

    // A conversation Marshell has never seen, and an id that isn't one.
    assert_eq!(
        get(&app, "/v1/history/claude/nope-1/resume-command").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&app, "/v1/history/claude/..%2Fx/resume-command").await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&app, "/v1/history/aider/hist-1/open-outside").await.0,
        StatusCode::NOT_FOUND
    );

    // The transcript file goes: the same refusal as Resume.
    std::fs::remove_file(work.path().join("hist-1.jsonl")).unwrap();
    let (status, body) = get(&app, "/v1/history/claude/hist-1/resume-command").await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        reason(&body),
        "Claude Code no longer has this conversation, so it can't be resumed."
    );
}

/// #647: "Open in system terminal" of a History entry follows Resume's answer. A harness started by hand in a shell tab
/// holds its conversation until the shell is back at its prompt; copying its command works all along.
#[tokio::test]
async fn a_conversation_whose_harness_left_its_shell_opens_outside() {
    use marshell_core::pty::Mark;
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    let tab = start(&app, None, work.path(), json!({})).await;
    let mark = |mark| {
        let away = marshell_protocol::api::UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
        };
        st.registry().mark(&tab, mark, &away);
    };
    mark(Mark::Executed);
    let transcript = work.path().join("left-1.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    let in_front = |body: &mut Value| {
        body["session_id"] = "left-1".into();
        body["transcript_path"] = transcript.to_string_lossy().as_ref().into();
        body["cwd"] = work.path().to_string_lossy().as_ref().into();
    };
    hook_with(&app, &tab, "SessionStart", in_front).await;
    let refused = post(&app, "/v1/history/claude/left-1/open-outside").await;
    let copied = get(&app, "/v1/history/claude/left-1/resume-command").await.0;
    let opened_early = opened(work.path());
    mark(Mark::Finished(Some(0)));
    let copied_after = get(&app, "/v1/history/claude/left-1/resume-command").await.0;
    let after = post(&app, "/v1/history/claude/left-1/open-outside").await;
    if let Some(session) = st.remove_session(&tab) {
        session.force_kill();
    }
    assert_eq!(refused.0, StatusCode::CONFLICT, "{}", refused.1);
    assert_eq!(reason(&refused.1), "End the terminal first.");
    assert!(!opened_early);
    assert_eq!((copied, copied_after), (StatusCode::OK, StatusCode::OK));
    assert_eq!(after.0, StatusCode::NO_CONTENT, "{}", after.1);
    assert!(opened(work.path()));
}

/// Ends the tab's process and waits until its row is Exited.
async fn end_tab(st: &AppState, tab: &str) {
    st.session(tab).expect("the tab runs").force_kill();
    for _ in 0..200 {
        if st.registry().row(tab).is_some_and(|row| !row.running()) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("the tab never ended");
}

/// The console has gone: the probe of the console opened in `work` answers false from now on.
fn close_console(work: &Path) {
    std::fs::write(work.join("exited.txt"), "").unwrap();
}

/// True once a console was started in `work` since the last `forget_opened`.
fn opened(work: &Path) -> bool {
    work.join("opened.txt").exists()
}

fn forget_opened(work: &Path) {
    let _ = std::fs::remove_file(work.join("opened.txt"));
}

fn resume_body() -> Value {
    json!({"cols": 80, "rows": 24})
}

async fn post_json(app: &axum::Router, path: &str, body: Value) -> (StatusCode, Value) {
    let (status, text) = send(app, api("POST", path, Some(body))).await;
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// A tab on this Codex starts with `--no-daemon`; the console opened outside is the person's own, so it does not.
/// Otherwise it runs the command Resume runs (#410, the owner's ruling 23): Codex is told its conversation's folder with
/// `-C`, so its "Working directory" picker never appears (ruling 49).
#[tokio::test]
async fn open_outside_runs_codex_without_no_daemon() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    let tab = start(&app, Some("codex"), work.path(), json!({})).await;
    let rollout = work.path().join("rollout-2026-01-01T00-00-00-cdx-2.jsonl");
    note(&st, "codex", &tab, "cdx-2", &rollout, work.path(), true);
    end_tab(&st, &tab).await;
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let argv = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
    assert!(
        argv.contains(&format!("codex resume -C '{}' cdx-2", work.path().display())),
        "{argv}"
    );
    assert!(!argv.contains("--no-daemon"), "{argv}");
}

/// #410, the owner's ruling 34: "Open in system terminal" picks the harness Resume brings back, the one running when the
/// tab stopped. A shell tab that ran Claude Code opens its conversation, as Resume would. (Before, a tab not launched as
/// a harness had nothing to open.)
#[tokio::test]
async fn open_outside_opens_the_harness_a_shell_tab_ran() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    let tab = start(&app, None, work.path(), json!({})).await;
    // The watcher's naming, stood in for by the report a tab it can't read takes (as in `resume_folder.rs`).
    st.registry().report_harness(
        &tab,
        marshell_core::registry::HarnessReport::Running {
            agent: "claude",
            session_id: Some("sess-34"),
            dir: None,
        },
    );
    for _ in 0..200 {
        if st
            .registry()
            .row(&tab)
            .is_some_and(|r| r.harness.as_deref() == Some("claude"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    note(
        &st,
        "claude",
        &tab,
        "sess-34",
        &work.path().join("sess-34.jsonl"),
        work.path(),
        true,
    );
    end_tab(&st, &tab).await;
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let argv = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
    assert!(argv.contains("claude --resume sess-34"), "{argv}");
}

/// #410, the owner's ruling 23: on Command Prompt, which can't pass a folder that needs quoting, the console runs Codex
/// by its conversation's id alone, as Resume does there (ruling 49), in the conversation's folder.
#[tokio::test]
async fn open_outside_on_command_prompt_never_tells_codex_its_folder() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let work = base.path().join("my project");
    std::fs::create_dir(&work).unwrap();
    let cmd = Profile {
        id: "cmd".into(),
        name: "Command Prompt".into(),
        family: ShellFamily::Cmd,
        ..sleeper()
    };
    let st = state_with(home.path(), vec![cmd]);
    let app = router(st.clone());
    let body = json!({"cols": 80, "rows": 24, "profile_id": "cmd", "cwd": work.to_string_lossy(), "agent": "codex"});
    let (status, text) = send(&app, api("POST", "/v1/sessions", Some(body))).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let tab = serde_json::from_str::<Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string();
    let rollout = work.join("rollout-2026-01-01T00-00-00-cdx-3.jsonl");
    note(&st, "codex", &tab, "cdx-3", &rollout, &work, true);
    end_tab(&st, &tab).await;
    let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let argv = std::fs::read_to_string(work.join("opened.txt")).unwrap();
    assert!(argv.ends_with("\\codex.exe resume cdx-3"), "{argv}");
    assert!(!argv.contains("-C"), "{argv}");
}

/// A tab opened outside leaves its console to hold the conversation: opening again, a tab Resume, a Restart and a
/// History Resume or open are refused until the console is gone. Copying the command is not.
#[tokio::test]
async fn a_conversation_open_in_a_console_is_not_resumed_or_opened_again() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    let tab = start(&app, Some("claude"), work.path(), json!({})).await;
    note(
        &st,
        "claude",
        &tab,
        "sess-1",
        &work.path().join("sess-1.jsonl"),
        work.path(),
        true,
    );
    end_tab(&st, &tab).await;

    let open = format!("/v1/sessions/{tab}/open-outside");
    let (status, body) = post(&app, &open).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(opened(work.path()));
    forget_opened(work.path());

    // Every way to start this conversation again is refused while the console runs.
    let (status, body) = post(&app, &open).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(reason(&body), OPEN_IN_TERMINAL);
    let (status, body) = post(&app, "/v1/history/claude/sess-1/open-outside").await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    let (status, body) = post_json(&app, &format!("/v1/sessions/{tab}/resume"), resume_body()).await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    let restart = json!({"mode": "plan", "cols": 80, "rows": 24});
    let (status, body) = post_json(&app, &format!("/v1/sessions/{tab}/restart"), restart.clone()).await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    let (status, body) = post_json(&app, "/v1/history/claude/sess-1/resume", resume_body()).await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    assert!(!opened(work.path()), "no second console");
    assert!(
        st.session(&tab).is_some_and(|s| s.has_exited()),
        "the tab was not started again"
    );

    // Copying the command is unaffected, and another conversation is free.
    let (status, body) = get(&app, &format!("/v1/sessions/{tab}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = get(&app, "/v1/history/claude/sess-1/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    note(
        &st,
        "claude",
        "ghost",
        "sess-2",
        &work.path().join("sess-2.jsonl"),
        work.path(),
        true,
    );
    let (status, body) = post_json(&app, "/v1/history/claude/sess-2/resume", resume_body()).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The console goes: the conversation can be opened (and resumed) again.
    close_console(work.path());
    let (status, body) = post(&app, &open).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(opened(work.path()), "the new console opened");
    // ... and that one holds it in turn.
    let (status, body) = post(&app, "/v1/history/claude/sess-1/open-outside").await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    close_console(work.path());
    let (status, body) = post_json(&app, &format!("/v1/sessions/{tab}/resume"), resume_body()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        st.session(&tab).is_some_and(|s| !s.has_exited()),
        "Resume started the tab"
    );
}

/// The refusal when a hook-reported transcript is reached through a link the file guard refuses for anything but a
/// network target: too many links, a loop, an unreadable link, a volume mount point (ruling 43 on #437).
const CANT_FOLLOW_LINK: &str =
    "Marshell won't open this conversation: its file is reached through a link Marshell can't follow safely.";

/// A new folder under `dir` reached through a chain of 45 junctions, past the file guard's 40 hops: the guard refuses
/// every path through it as it refuses a link to `\\host\share`, while Windows still follows it to a local folder, so
/// a test never reaches the network. A junction needs no privilege, so the test never skips.
#[cfg(windows)]
fn refused_link_chain(dir: &Path) -> PathBuf {
    let real = dir.join("real");
    std::fs::create_dir(&real).unwrap();
    let mut next = real;
    for hop in (0..45).rev() {
        let link = dir.join(format!("j{hop}"));
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&next)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(made, "mklink /J {}", link.display());
        next = link;
    }
    next
}

/// The transcript path came from a hook (ADR 0008). When the file guard refuses a link on its way, the tab's Resume,
/// Restart, "Open in system terminal" and the resume command (copied, or the bars' `for=resume` and `for=restart`)
/// refuse with the true reason, and none starts a blank conversation in its place (the owner's rulings 1 and 43 on
/// #437). The chain is refused for its hops, so the reason is the one for a link that isn't to a network location.
/// Claude's, which Marshell may hold a copy of, and Codex's, which it never does.
#[cfg(windows)]
#[tokio::test]
async fn a_conversation_reached_through_a_refused_link_is_refused_with_its_reason() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let links = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    let chained = refused_link_chain(links.path());

    for (agent, session, file) in [
        ("claude", "sess-l1", "sess-l1.jsonl".to_string()),
        (
            "codex",
            "cdx-l1",
            "rollout-2026-01-01T00-00-00-cdx-l1.jsonl".to_string(),
        ),
    ] {
        let tab = start(&app, Some(agent), work.path(), json!({})).await;
        let transcript = chained.join(&file);
        note(&st, agent, &tab, session, &transcript, work.path(), true);
        // Windows follows the chain, so without the guard the conversation would resume by id.
        assert!(transcript.is_file());
        end_tab(&st, &tab).await;

        for query in ["", "?for=resume", "?for=restart&mode=manual"] {
            let (status, body) = get(&app, &format!("/v1/sessions/{tab}/resume-command{query}")).await;
            assert_eq!(
                (status, reason(&body)),
                (StatusCode::CONFLICT, CANT_FOLLOW_LINK),
                "{agent} resume-command{query}"
            );
        }
        let (status, body) = post_json(&app, &format!("/v1/sessions/{tab}/resume"), resume_body()).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, CANT_FOLLOW_LINK),
            "{agent} Resume"
        );
        let restart = json!({"mode": "manual", "cols": 80, "rows": 24});
        let (status, body) = post_json(&app, &format!("/v1/sessions/{tab}/restart"), restart).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, CANT_FOLLOW_LINK),
            "{agent} Restart"
        );
        let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, CANT_FOLLOW_LINK),
            "{agent} open"
        );
        assert!(!opened(work.path()), "{agent}: no console opened");
        assert!(
            st.session(&tab).is_some_and(|s| s.has_exited()),
            "{agent}: the tab was not started again"
        );
    }
}

/// History's "Copy resume command" and "Open in system terminal" refuse a conversation whose transcript is reached
/// through a link the file guard refuses with the same true reason as the tab's (the owner's rulings 1 and 43 on #437,
/// #440), never "no longer has this conversation", and open no console. Claude's and Codex's, of a tab Marshell no
/// longer has.
#[cfg(windows)]
#[tokio::test]
async fn a_history_conversation_reached_through_a_refused_link_is_refused_with_its_reason() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let links = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    let chained = refused_link_chain(links.path());

    for (agent, session, file) in [
        ("claude", "hist-l1", "hist-l1.jsonl".to_string()),
        (
            "codex",
            "cdx-h1",
            "rollout-2026-01-01T00-00-00-cdx-h1.jsonl".to_string(),
        ),
    ] {
        let transcript = chained.join(&file);
        note(&st, agent, "ghost", session, &transcript, work.path(), true);
        // Windows follows the chain, so without the guard the conversation would open by id.
        assert!(transcript.is_file());

        let (status, body) = get(&app, &format!("/v1/history/{agent}/{session}/resume-command")).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, CANT_FOLLOW_LINK),
            "{agent} resume-command"
        );
        let (status, body) = post(&app, &format!("/v1/history/{agent}/{session}/open-outside")).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, CANT_FOLLOW_LINK),
            "{agent} open"
        );
        assert!(!opened(work.path()), "{agent}: no console opened");
    }
}

/// The guard refuses only the links it must: a transcript reached through one junction to a local folder passes it, so
/// the resume command, copied or for the bars' Resume and Restart, still picks the conversation up by its id.
#[cfg(windows)]
#[tokio::test]
async fn resume_command_follows_a_transcript_through_a_local_link() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let links = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    let real = links.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let link = links.path().join("linked");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(&real)
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(made, "mklink /J {}", link.display());

    let tab = start(&app, Some("claude"), work.path(), json!({})).await;
    note(
        &st,
        "claude",
        &tab,
        "sess-j1",
        &link.join("sess-j1.jsonl"),
        work.path(),
        true,
    );
    end_tab(&st, &tab).await;
    for query in ["", "?for=resume", "?for=restart&mode=manual"] {
        let (status, body) = get(&app, &format!("/v1/sessions/{tab}/resume-command{query}")).await;
        assert_eq!(status, StatusCode::OK, "resume-command{query}: {body}");
        assert_eq!(body["form"], "by_id", "resume-command{query}");
        let command = body["command"].as_str().unwrap();
        assert!(command.contains("--resume sess-j1"), "{command}");
    }
}

#[tokio::test]
async fn a_conversation_opened_from_history_is_held_by_its_console() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    // A conversation whose tab Marshell no longer has.
    note(
        &st,
        "claude",
        "ghost",
        "hist-9",
        &work.path().join("hist-9.jsonl"),
        work.path(),
        true,
    );
    let (status, body) = post(&app, "/v1/history/claude/hist-9/open-outside").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    forget_opened(work.path());

    let (status, body) = post(&app, "/v1/history/claude/hist-9/open-outside").await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    let (status, body) = post_json(&app, "/v1/history/claude/hist-9/resume", resume_body()).await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    assert!(!opened(work.path()));

    close_console(work.path());
    let (status, body) = post(&app, "/v1/history/claude/hist-9/open-outside").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert!(opened(work.path()));
}

/// marshell-reviewer on `91de7b67` (#526): History's "Copy resume command" and "Open in system terminal" run the command
/// History's Resume runs (#410, the owner's rulings 23 and 34). An own agent's conversation is copied and opened as the
/// own agent, by its id as the harness its program is takes it, never its "continue the last one". Its console holds
/// the conversation under the conversation's harness, as History's Resume checks it, so Resume can't start a second CLI on
/// it. Once the own agent is gone, both start the harness and say so.
#[tokio::test]
async fn an_own_agents_conversation_is_copied_and_opened_as_the_own_agent() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    let dir = work.path().display().to_string();

    // A Codex conversation of a tab launched as My Codex, which Marshell no longer has.
    let rollout = work.path().join("rollout-2026-01-01T00-00-00-cdx-o.jsonl");
    std::fs::write(&rollout, "{}\n").unwrap();
    let body = json!({
        "hook_event_name": "SessionStart",
        "session_id": "cdx-o",
        "transcript_path": rollout.to_string_lossy(),
        "cwd": work.path().to_string_lossy(),
    });
    let own = marshell_protocol::history::OwnAgentRef {
        id: "my-codex".into(),
        name: "My Codex".into(),
    };
    st.history()
        .note_event_as("codex", "ghost", None, &body, 1, None, Some(&own));

    let (status, copied) = get(&app, "/v1/history/codex/cdx-o/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    let command = copied["command"].as_str().unwrap();
    assert!(
        command.contains(&format!("codex-own resume -C '{dir}' cdx-o")),
        "{command}"
    );
    assert!(!command.contains("--last"), "{command}");
    assert!(copied.get("note").is_none(), "{copied}");

    let (status, body) = post(&app, "/v1/history/codex/cdx-o/open-outside").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let argv = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
    assert!(argv.contains(&format!("codex-own resume -C '{dir}' cdx-o")), "{argv}");
    assert!(!argv.contains("--last"), "{argv}");
    forget_opened(work.path());
    let (status, body) = post_json(&app, "/v1/history/codex/cdx-o/resume", resume_body()).await;
    assert_eq!((status, reason(&body)), (StatusCode::CONFLICT, OPEN_IN_TERMINAL));
    assert!(!opened(work.path()));
    close_console(work.path());

    // My Codex is deleted: both start Codex, and say why.
    std::fs::write(
        home.path().join("agents.json"),
        json!({"version": 1, "agents": []}).to_string(),
    )
    .unwrap();
    let (status, copied) = get(&app, "/v1/history/codex/cdx-o/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    let command = copied["command"].as_str().unwrap();
    assert!(command.contains(&format!("codex resume -C '{dir}' cdx-o")), "{command}");
    assert_eq!(
        copied["note"],
        "My Codex no longer exists, so the copied command opens this conversation in Codex."
    );
    let (status, body) = post(&app, "/v1/history/codex/cdx-o/open-outside").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        body["note"],
        "My Codex no longer exists, so Open in system terminal opens this conversation in Codex."
    );
    let argv = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
    assert!(argv.contains(&format!("codex resume -C '{dir}' cdx-o")), "{argv}");
}

/// A WSL profile of `distro` (`-d` names it): its program is the fake agent, so nothing asks or starts a real distro.
#[cfg(windows)]
fn wsl_profile(distro: &str) -> Profile {
    let mut wsl = sleeper();
    wsl.id = format!("wsl-{distro}");
    wsl.name = distro.into();
    wsl.command.extend(["-d".to_string(), distro.to_string()]);
    wsl.family = ShellFamily::Wsl;
    wsl
}

/// `C:\a\b` as a distro names it: `/mnt/c/a/b`.
#[cfg(windows)]
fn on_mnt(windows: &Path) -> String {
    let text = windows.display().to_string();
    let (drive, rest) = text.split_once(':').unwrap();
    format!("/mnt/{}{}", drive.to_lowercase(), rest.replace('\\', "/"))
}

/// Indexes the Codex conversation `id` that ran in `distro` (its sidecar names it), in `cwd`, as the own agent `own` (its
/// id and name) or as plain Codex. Its rollout is in `work`, and Marshell no longer has its tab.
#[cfg(windows)]
fn record_in_distro(
    st: &AppState,
    home: &Path,
    work: &Path,
    distro: &str,
    id: &str,
    own: Option<(&str, &str)>,
    cwd: &str,
) {
    let rollout = work.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl"));
    std::fs::write(&rollout, "{}\n").unwrap();
    let body = json!({
        "hook_event_name": "SessionStart",
        "session_id": id,
        "transcript_path": rollout.to_string_lossy(),
        "cwd": cwd,
    });
    let own = own.map(|(id, name)| marshell_protocol::history::OwnAgentRef {
        id: id.into(),
        name: name.into(),
    });
    st.history()
        .note_event_as("codex", id, None, &body, 1, None, own.as_ref());
    let mut meta = st.history().latest_for_tab(id).unwrap();
    meta.distro = Some(distro.into());
    marshell_core::history::archive::write_meta(home, &meta).unwrap();
}

/// #530: the WSL conversation of a plain harness, and of an own agent that no longer exists, is copied and opened in its
/// distro's profile, where History's Resume starts it: the harness here is installed only in the distro, which holds the
/// conversation. The sentence that says Codex opens it in the own agent's place is then true of both.
#[cfg(windows)]
#[tokio::test]
async fn a_harnesss_wsl_conversation_is_copied_and_opened_in_its_distros_profile() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // No harness is on this PC's PATH.
    let st = state_with(home.path(), vec![sleeper(), wsl_profile("Ubuntu")]).with_agent_path(|_| None);
    let app = router(st.clone());
    let linux = on_mnt(work.path());
    let windows = work.path().display().to_string();

    for (id, own) in [("cdx-p", None), ("cdx-g", Some(("gone", "Gone")))] {
        record_in_distro(&st, home.path(), work.path(), "Ubuntu", id, own, &windows);
        let note =
            |what: &str| own.map(|_| format!("Gone no longer exists, so {what} opens this conversation in Codex."));

        let (status, copied) = get(&app, &format!("/v1/history/codex/{id}/resume-command")).await;
        assert_eq!(status, StatusCode::OK, "{id}: {copied}");
        let command = copied["command"].as_str().unwrap_or_default();
        assert!(
            command.starts_with(&format!("cd '{linux}' && codex resume -C ")),
            "{id}: {command}"
        );
        assert!(command.ends_with(&format!(" {id}")), "{command}");
        assert!(!command.contains(&windows), "{command}");
        assert_eq!(copied["note"].as_str(), note("the copied command").as_deref(), "{id}");

        let (status, opened) = post(&app, &format!("/v1/history/codex/{id}/open-outside")).await;
        let expected = if own.is_some() {
            StatusCode::OK
        } else {
            StatusCode::NO_CONTENT
        };
        assert_eq!(status, expected, "{id}: {opened}");
        assert_eq!(
            opened["note"].as_str(),
            note("Open in system terminal").as_deref(),
            "{id}"
        );
        let argv = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
        assert!(argv.contains("-d\nUbuntu\n"), "{id}: {argv}");
        assert!(argv.contains("codex resume -C "), "{id}: {argv}");
        assert!(argv.contains(&linux), "{id}: {argv}");
        forget_opened(work.path());
    }
}

/// #530: with no profile for the distro, both refuse with the sentence History's Resume refuses with. Another distro's
/// profile, and the default one, never stand in for it: neither holds the conversation.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_conversation_without_its_distros_profile_is_neither_copied_nor_opened() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state_with(home.path(), vec![sleeper(), wsl_profile("Debian")]);
    let app = router(st.clone());
    let windows = work.path().display().to_string();

    for (id, own) in [
        ("cdx-p", None),
        ("cdx-o", Some(("my-codex", "My Codex"))),
        ("cdx-g", Some(("gone", "Gone"))),
    ] {
        record_in_distro(&st, home.path(), work.path(), "Fedora", id, own, &windows);
        let conversation = format!("/v1/history/codex/{id}");
        let copied = get(&app, &format!("{conversation}/resume-command")).await;
        let opened_outside = post(&app, &format!("{conversation}/open-outside")).await;
        let resumed = post_json(&app, &format!("{conversation}/resume"), resume_body()).await;
        for (button, (status, body)) in [("Copy", copied), ("Open", opened_outside), ("Resume", resumed)] {
            assert_eq!(status, StatusCode::CONFLICT, "{id} {button}: {body}");
            assert_eq!(reason(&body), "No WSL profile for Fedora.", "{id} {button}");
        }
        assert!(!opened(work.path()), "{id}: no console opened");
    }
}

/// Review round 2 on #526: the conversation of an own agent that ran in a WSL distro is copied and opened in that distro's
/// profile, where History's Resume starts it, so an own agent installed only in the distro is not "not installed". The
/// copied line goes to the folder as the distro names it.
#[cfg(windows)]
#[tokio::test]
async fn an_own_agents_wsl_conversation_is_copied_and_opened_in_its_distros_profile() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state_with(home.path(), vec![sleeper(), wsl_profile("Ubuntu")])
        .with_agent_path(|command| (command != "codex-own").then(|| PathBuf::from(command)));
    let app = router(st.clone());

    let record = |id: &str, cwd: &str| {
        let own = Some(("my-codex", "My Codex"));
        record_in_distro(&st, home.path(), work.path(), "Ubuntu", id, own, cwd);
    };
    record("cdx-w", &work.path().display().to_string());

    let (status, copied) = get(&app, "/v1/history/codex/cdx-w/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    let command = copied["command"].as_str().unwrap_or_default();
    let linux = on_mnt(work.path());
    assert!(
        command.starts_with(&format!("cd '{linux}' && codex-own resume -C ")),
        "{command}"
    );
    assert_eq!(command.matches(&linux).count(), 2, "{command}");
    assert!(command.ends_with(" cdx-w"), "{command}");
    assert!(copied.get("note").is_none(), "{copied}");

    let (status, body) = post(&app, "/v1/history/codex/cdx-w/open-outside").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let argv = std::fs::read_to_string(work.path().join("opened.txt")).unwrap();
    assert!(argv.contains("-d\nUbuntu\n"), "{argv}");
    assert!(argv.contains("codex-own resume -C "), "{argv}");
    assert!(argv.contains(&linux), "{argv}");

    // A folder of the distro's own is recorded as its share, and the copied line names it as the distro does. Only copied:
    // opening it would ask WSL.
    record("cdx-s", r"\\wsl.localhost\Ubuntu\home\u\my proj");
    let (status, copied) = get(&app, "/v1/history/codex/cdx-s/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{copied}");
    assert_eq!(
        copied["command"],
        "cd '/home/u/my proj' && codex-own resume -C '/home/u/my proj' cdx-s"
    );
}

/// #530: the line copied from a WSL tab goes to its directory as the distro names it, whichever way the conversation is
/// picked up: a Windows folder is under `/mnt`, and one on the distro's share, in any spelling the file guard reads as
/// one, is the distro's own. A directory the distro can't name keeps its Windows text, so the `cd` fails and nothing
/// starts in a folder of the same name in the wrong distro. A profile that names no distro takes a drive's folder, which
/// every distro names the same way, and no share (#534). The tabs are saved ones: copying starts nothing, and reads
/// nothing in their directories.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tabs_copied_line_goes_to_its_directory_as_the_distro_names_it() {
    const DISTRO: &str = "NoSuchDistro6k";
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let default_distro = bare_wsl();
    let named = wsl_profile(DISTRO);
    let on_drive = (work.path().display().to_string(), on_mnt(work.path()));
    let cases = [
        (&named, on_drive.0.as_str(), on_drive.1.as_str()),
        (
            &named,
            r"\\wsl.localhost\NoSuchDistro6k\home\u\my proj",
            "/home/u/my proj",
        ),
        (&named, r"\\wsl$\nosuchdistro6k\home\u", "/home/u"),
        (&named, r"\/wsl.localhost/NoSuchDistro6k/home/u", "/home/u"),
        (&default_distro, on_drive.0.as_str(), on_drive.1.as_str()),
        (
            &named,
            r"\\wsl.localhost\NoSuchDistro7k\home\u",
            r"\\wsl.localhost\NoSuchDistro7k\home\u",
        ),
    ];
    let tabs = cases.iter().enumerate().map(|(i, (profile, cwd, _))| SavedTab {
        tab_id: format!("t{i}"),
        name: "Claude Code".into(),
        agent: Some("claude".into()),
        profile_id: profile.id.clone(),
        cwd: cwd.to_string(),
        current_dir: None,
        mode: None,
        muted: false,
        elevated: false,
        preset: None,
        harness: None,
        named: None,
        terminal_background: None,
    });
    let layout = LayoutDoc {
        tabs: tabs.collect(),
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();
    let st = state_with(home.path(), vec![sleeper(), named.clone(), default_distro.clone()]);
    let app = router(st.clone());

    for (i, (_, cwd, linux)) in cases.iter().enumerate() {
        let route = format!("/v1/sessions/t{i}/resume-command");
        // No conversation is known: the CLI's own continue flag, which looks in the folder it starts in.
        let (status, body) = get(&app, &route).await;
        assert_eq!(status, StatusCode::OK, "{cwd}: {body}");
        assert_eq!(body["command"], format!("cd '{linux}' && claude --continue"), "{cwd}");

        // The conversation by its id, in the directory it recorded.
        let (tab, id) = (format!("t{i}"), format!("sess-{i}"));
        let transcript = work.path().join(format!("{id}.jsonl"));
        note(&st, "claude", &tab, &id, &transcript, Path::new(cwd), true);
        let (status, body) = get(&app, &route).await;
        assert_eq!(status, StatusCode::OK, "{cwd}: {body}");
        assert_eq!(
            body["command"],
            format!("cd '{linux}' && claude --resume {id}"),
            "{cwd}"
        );
    }
}

/// What "Copy resume command" answers for a stopped Claude Code tab of `profile` whose hook reported `cwd` for the
/// conversation `sess-1`. Copying starts nothing, and reads nothing in `cwd`.
#[cfg(windows)]
async fn copied_from(profile: &Profile, cwd: &str) -> (StatusCode, Value) {
    copied(profile, r"C:\", Some(cwd)).await
}

/// The same for a tab launched in `launch`, which has a conversation only when a hook `reported` its directory.
#[cfg(windows)]
async fn copied(profile: &Profile, launch: &str, reported: Option<&str>) -> (StatusCode, Value) {
    copied_with_default(profile, launch, reported, || None).await
}

/// `copied`, where `default_now` says which distro a bare `wsl.exe` starts.
#[cfg(windows)]
async fn copied_with_default(
    profile: &Profile,
    launch: &str,
    reported: Option<&str>,
    default_now: fn() -> Option<String>,
) -> (StatusCode, Value) {
    copied_on(profile, launch, reported, default_now, || Some(TAB_PATH.into())).await
}

/// `copied_with_default`, where `tab_path` is the PATH a tab gets.
#[cfg(windows)]
async fn copied_on(
    profile: &Profile,
    launch: &str,
    reported: Option<&str>,
    default_now: fn() -> Option<String>,
    tab_path: fn() -> Option<std::ffi::OsString>,
) -> (StatusCode, Value) {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tab = SavedTab {
        tab_id: "t1".into(),
        name: "Claude Code".into(),
        agent: Some("claude".into()),
        profile_id: profile.id.clone(),
        cwd: launch.into(),
        current_dir: None,
        mode: None,
        muted: false,
        elevated: false,
        preset: None,
        harness: None,
        named: None,
        terminal_background: None,
    };
    let layout = LayoutDoc {
        tabs: vec![tab],
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();
    let st = state_with(home.path(), vec![sleeper(), profile.clone()])
        .with_default_distro_now(default_now)
        .with_tab_path(tab_path);
    if let Some(cwd) = reported {
        let transcript = work.path().join("sess-1.jsonl");
        note(&st, "claude", "t1", "sess-1", &transcript, Path::new(cwd), true);
    }
    get(&router(st), "/v1/sessions/t1/resume-command").await
}

#[cfg(windows)]
fn command_prompt() -> Profile {
    Profile {
        id: "cmd".into(),
        name: "Command Prompt".into(),
        family: ShellFamily::Cmd,
        ..sleeper()
    }
}

/// Makes the folder `name`, copies the line of a Command Prompt tab whose hook reported it, and has the real cmd run the
/// line as a paste runs it (a line on its input), with an `echo` in the harness's place. The line must run that harness in
/// that folder, and nothing its name holds.
#[cfg(windows)]
async fn command_prompt_goes_to(name: &str) {
    use std::io::Write;
    let base = tempfile::tempdir().unwrap();
    let folder = base.path().join(name);
    std::fs::create_dir(&folder).unwrap();
    let (status, body) = copied_from(&command_prompt(), &folder.display().to_string()).await;
    assert_eq!(status, StatusCode::OK, "{name}: {body}");
    let command = body["command"].as_str().unwrap();
    let cd = command
        .strip_suffix(r" && C:\tools\claude.exe --resume sess-1")
        .expect(command);

    let mut shell = std::process::Command::new(r"C:\Windows\System32\cmd.exe")
        .args(["/d", "/q"])
        .env("PROMPT", "$G")
        .env("MARSHELL_TEST_534", "expanded")
        .current_dir(base.path())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = shell.stdin.take().unwrap();
    write!(input, "{cd} && echo HARNESS&& cd\r\n").unwrap();
    drop(input);
    let out = shell.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    let lines: Vec<&str> = said.lines().map(|line| line.trim_start_matches('>').trim()).collect();
    assert!(
        !lines.contains(&"INJECTED"),
        "{command}\nran what the folder's name holds:\n{said}"
    );
    let ran = lines.iter().position(|line| *line == "HARNESS");
    assert!(
        ran.is_some_and(|at| lines[at + 1].ends_with(&format!("\\{name}"))),
        "{command}\nnever reached the folder:\n{said}{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// #534: Command Prompt expands `%NAME%` inside quotes too, so a folder named that way got a line that went elsewhere, or
/// ran what the variable held.
#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_reaches_a_folder_with_a_percent_sign() {
    for name in ["%MARSHELL_TEST_534%", "100% of a%MARSHELL_TEST_534%b", "%", "%%"] {
        command_prompt_goes_to(name).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_reaches_a_folder_with_a_caret() {
    for name in ["^", "^a^", "a^%MARSHELL_TEST_534^%"] {
        command_prompt_goes_to(name).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_reaches_a_folder_with_an_ampersand() {
    for name in [
        "a & echo INJECTED",
        "a%&echo INJECTED&%b",
        "a^&echo INJECTED&%MARSHELL_TEST_534%",
    ] {
        command_prompt_goes_to(name).await;
    }
}

/// Copying is refused for a Command Prompt tab whose hook reported `cwd`, with `expected`.
#[cfg(windows)]
async fn command_prompt_refuses(cwd: &str, expected: &str) {
    let (status, body) = copied_from(&command_prompt(), cwd).await;
    assert_eq!(status, StatusCode::CONFLICT, "{cwd}: {body}");
    assert_eq!(reason(&body), expected, "{cwd}");
}

#[cfg(windows)]
const NOT_A_WINDOWS_NAME: &str = "Its directory holds a character no Windows folder name can have (\", <, >, |, *, ? \
                                  or :), so there is no command to copy.";

/// In a batch file cmd drops an unknown `%NAME:` up to its `:` alone, and with it a quote of the line, so a line pasted
/// into one would run what follows. A prompt doesn't, but no folder has a `:` in its name.
#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_colon_after_a_percent_sign() {
    command_prompt_refuses(r"C:\%x:& echo INJECTED &%", NOT_A_WINDOWS_NAME).await;
}

/// #534: a `"` ended the quotes, so the pasted line ran what follows it.
#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_quote() {
    command_prompt_refuses("C:\\a\" & echo INJECTED & rem \"", NOT_A_WINDOWS_NAME).await;
}

/// `cd` takes a `<` as a wildcard: `C:\Win<` is `C:\Windows`.
#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_less_than_sign() {
    command_prompt_refuses(r"C:\Win<", NOT_A_WINDOWS_NAME).await;
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_greater_than_sign() {
    command_prompt_refuses(r"C:\a>b", NOT_A_WINDOWS_NAME).await;
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_pipe() {
    command_prompt_refuses(r"C:\a | echo INJECTED", NOT_A_WINDOWS_NAME).await;
}

/// `cd` takes a `*` or a `?` as a wildcard too, so the line could go to another folder than the one it names.
#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_wildcard() {
    for cwd in [r"C:\Win*", r"C:\Window?"] {
        command_prompt_refuses(cwd, NOT_A_WINDOWS_NAME).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_line_break() {
    for cwd in ["C:\\a\necho INJECTED", "C:\\a\recho INJECTED"] {
        command_prompt_refuses(
            cwd,
            "Its folder's name holds a line break or another control character, so there is no one-line command to copy.",
        )
        .await;
    }
}

/// A bare `wsl.exe` profile: it names no distro. Its tabs are only copied from, so nothing runs it.
#[cfg(windows)]
fn bare_wsl() -> Profile {
    wsl_with(&["wsl.exe"])
}

/// A hand-made WSL profile that runs `command`, which no test starts.
#[cfg(windows)]
fn wsl_with(command: &[&str]) -> Profile {
    Profile {
        id: "wsl-default".into(),
        name: "WSL".into(),
        command: command.iter().map(|word| word.to_string()).collect(),
        family: ShellFamily::Wsl,
        ..sleeper()
    }
}

/// #544: a bare profile starts the default distro, so a tab whose directory is in that one gets its line, whether a hook
/// reported the directory or the tab was launched there. A distro's name is the same in any case.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_no_distro_copies_its_line_for_a_directory_in_the_default_distro() {
    for dir in [
        r"\\wsl.localhost\NoSuchDistro6k\home\u",
        r"\\wsl$\nosuchdistro6k\home\u",
        r"\/wsl.localhost/NoSuchDistro6k/home/u",
    ] {
        for (launch, reported, flag) in [(dir, None, "--continue"), (r"C:\", Some(dir), "--resume sess-1")] {
            let (status, body) =
                copied_with_default(&bare_wsl(), launch, reported, || Some("NoSuchDistro6k".into())).await;
            assert_eq!(status, StatusCode::OK, "{dir} {reported:?}: {body}");
            assert_eq!(body["command"], format!("cd '/home/u' && claude {flag}"), "{dir}");
        }
    }
}

/// #544: `distro_of_argv` finds no name in these either, but they start another distro than the default one, or one the
/// text doesn't tell, so a directory in the default distro gets them no line.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_that_may_start_another_distro_copies_no_line_for_the_default_one() {
    let id = "{01234567-89ab-cdef-0123-456789abcdef}";
    let padded = "\u{a0}".repeat(36);
    let partly_padded = format!("{}1-", "\u{a0}".repeat(34));
    let vowel_separators = "\u{180e}".repeat(36);
    let partly_separators = format!("{}1-", "\u{180e}".repeat(34));
    let mut wrong = Vec::new();
    for command in [
        // WSL reads an id as its first argument as the distro to start, with or without the braces, and one with short
        // parts and other letters after them too.
        &["wsl.exe", id][..],
        &["wsl.exe", id, "~"],
        &["wsl.exe", "01234567-89ab-cdef-0123-456789abcdef"],
        &["wsl.exe", "1-2-3-0405-060708090a0bzzzzzzzzzzzzz"],
        &["wsl.exe", "{1-2-3-0405-060708090a0bzzzzzzzzzzzzz}"],
        &["wsl.exe", "{01234567-89AB-CDEF-0123-456789ABCDEF}"],
        &["WSL.EXE", "01234567-89AB-CDEF-0123-456789ABCDEF"],
        // One that ends in a dot or a space, still as long as an id.
        &["wsl.exe", "1-2-3-0405-060708090a0bzzzzzzzzzzzz."],
        &["wsl.exe", "1-2-3-0405-060708090a0bzzzzzzzzzzzz "],
        &["wsl.exe", "{1-2-3-0405-060708090a0bzzzzzzzzzzzz.}"],
        // WSL's scan skips a no-break space and reads on into the next word, where the rest of the id is (#546).
        &["wsl.exe", &padded, "01234567-89ab-cdef-0123-456789abcdef"],
        &["wsl.exe", &partly_padded, "2-3-0405-060708090a0b"],
        // So it does a Mongolian vowel separator, which Rust doesn't call whitespace (#551).
        &["wsl.exe", &vowel_separators, "01234567-89ab-cdef-0123-456789abcdef"],
        &["wsl.exe", &partly_separators, "2-3-0405-060708090a0b"],
        &["wsl.exe", "--distribution-id", id],
        &["wsl.exe", "--cd", "~", "--distribution-id", id],
        &["wsl.exe", "~", "--distribution-id", id],
        &["wsl.exe", "--system"],
        &["wsl.exe", "-u", "root", "--system"],
        &["wsl.exe", "-d"],
        &["wsl.exe", "--distribution="],
        &["wsl.exe", "--some-new-option"],
        &["wsl.exe", "--cd"],
        &["marshell-test-distro.exe"],
        // A person's own wrapper, which may start any distro.
        &["wsl.cmd"],
        &["wsl.bat"],
        &[r"C:\tools\WSL.CMD"],
        &["wsl.ps1"],
        &["wsl.com"],
        // Windows drops a trailing dot or space, so these run the wrapper too.
        &["wsl.cmd."],
        &["wsl.cmd "],
        &["wsl.exe."],
        &["wsl.exe "],
        &[],
    ] {
        let dir = r"\\wsl.localhost\NoSuchDistro6k\home\u";
        for (launch, reported) in [(dir, None), (r"C:\", Some(dir))] {
            let (status, body) =
                copied_with_default(&wsl_with(command), launch, reported, || Some("NoSuchDistro6k".into())).await;
            let refused = status == StatusCode::CONFLICT
                && body["reason"]
                    == "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so there is no \
                        command to copy.";
            if !refused {
                wrong.push(format!("{command:?} {reported:?}: {status} {body}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The options that leave the distro alone, and a command run in it: each starts the default distro.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_options_that_name_no_distro_copies_its_line_for_the_default_one() {
    for command in [
        &[r"C:\Windows\System32\WSL.EXE"][..],
        &["wsl"],
        &["wsl.exe", "~"],
        // An id anywhere but first is the Linux command.
        &["wsl.exe", "~", "01234567-89ab-cdef-0123-456789abcdef"],
        // A first word as long as an id that can't be one, and an id with a dot after it: too long for WSL.
        &["wsl.exe", "/usr/local/bin/marshell-test-program"],
        &["wsl.exe", "01234567-89ab-cdef-0123-456789abcdef."],
        &["wsl.exe", "--cd", "~", "-u", "root", "--shell-type", "login"],
        &["wsl.exe", "--user", "me", "--", "bash", "-l"],
        &["wsl.exe", "-e", "zsh", "--system"],
        &["wsl.exe", "--exec", "zsh"],
        &["wsl.exe", "zsh"],
    ] {
        let dir = r"\\wsl.localhost\NoSuchDistro6k\home\u";
        let (status, body) = copied_with_default(&wsl_with(command), dir, None, || Some("NoSuchDistro6k".into())).await;
        assert_eq!(status, StatusCode::OK, "{command:?}: {body}");
        assert_eq!(body["command"], "cd '/home/u' && claude --continue", "{command:?}");
    }
}

/// #544: the default distro is read for each line, never remembered: once the person makes another distro the default, a
/// bare profile opens that one, so the same tab's line is refused. A profile that names its distro never asks.
#[cfg(windows)]
#[tokio::test]
async fn a_default_distro_changed_since_the_last_line_refuses_the_next_one() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static READS: AtomicUsize = AtomicUsize::new(0);
    let home = tempfile::tempdir().unwrap();
    let dir = r"\\wsl.localhost\NoSuchDistro6k\home\u";
    let profiles = [bare_wsl(), wsl_profile("NoSuchDistro6k")];
    let tabs = profiles.iter().map(|profile| SavedTab {
        tab_id: profile.id.clone(),
        name: "Claude Code".into(),
        agent: Some("claude".into()),
        profile_id: profile.id.clone(),
        cwd: dir.into(),
        current_dir: None,
        mode: None,
        muted: false,
        elevated: false,
        preset: None,
        harness: None,
        named: None,
        terminal_background: None,
    });
    let layout = LayoutDoc {
        tabs: tabs.collect(),
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();
    let st = state_with(home.path(), profiles.to_vec()).with_default_distro_now(|| {
        let first = READS.fetch_add(1, Ordering::SeqCst) == 0;
        Some(if first { "NoSuchDistro6k" } else { "NoSuchDistro7k" }.into())
    });
    let app = router(st);

    let (status, body) = get(&app, "/v1/sessions/wsl-NoSuchDistro6k/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["command"], "cd '/home/u' && claude --continue");
    assert_eq!(READS.load(Ordering::SeqCst), 0, "a named distro needs no default");

    let (status, body) = get(&app, "/v1/sessions/wsl-default/resume-command").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = get(&app, "/v1/sessions/wsl-default/resume-command").await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        reason(&body),
        "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so there is no command to \
         copy."
    );
}

/// #534: a profile that names no distro starts the default one, so a directory on the share of another distro, or of any
/// when Marshell can't tell which is the default, gets no line: the same Linux path is another directory there, where
/// `claude --continue` would go on with another conversation. It is refused whether a hook reported the directory or the
/// tab was launched there.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_no_distro_copies_no_line_for_a_share() {
    for dir in [
        r"\\wsl.localhost\NoSuchDistro6k\home\u",
        r"\\wsl$\NoSuchDistro6k",
        "//wsl.localhost/NoSuchDistro6k/home/u",
        r"\/wsl.localhost/NoSuchDistro6k/home/u",
    ] {
        for (launch, reported) in [(dir, None), (r"C:\", Some(dir))] {
            for default_now in [(|| None) as fn() -> Option<String>, || Some("NoSuchDistro6".into())] {
                let (status, body) = copied_with_default(&bare_wsl(), launch, reported, default_now).await;
                assert_eq!(status, StatusCode::CONFLICT, "{dir} {reported:?}: {body}");
                assert_eq!(
                    reason(&body),
                    "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so there is \
                     no command to copy.",
                    "{dir} {reported:?}"
                );
            }
        }
    }
    // Every distro names a Windows drive's folder the same way, and a Linux path stays as it is. A real hook's Linux path
    // is recorded on its distro's share instead (the next test).
    for (dir, linux) in [(r"C:\a b", "/mnt/c/a b"), ("/home/u", "/home/u")] {
        let (status, body) = copied_from(&bare_wsl(), dir).await;
        assert_eq!(status, StatusCode::OK, "{dir}: {body}");
        assert_eq!(body["command"], format!("cd '{linux}' && claude --resume sess-1"));
    }
}

/// What the line of a bare profile's tab and of one that names the distro answers, in that order, where a real hook in
/// `NoSuchDistro6k` reported the Linux directory `/home/u`: the core knows the tab's distro, so the directory is recorded
/// on that distro's share. `default_now` says which distro a bare `wsl.exe` starts.
#[cfg(windows)]
async fn copied_after_a_distros_hook(default_now: fn() -> Option<String>) -> Vec<(StatusCode, Value)> {
    const DISTRO: &str = "NoSuchDistro6k";
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let transcript = work.path().join("sess-1.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    let profiles = [bare_wsl(), wsl_profile(DISTRO)];
    let tabs = profiles.iter().map(|profile| SavedTab {
        tab_id: profile.id.clone(),
        name: "Claude Code".into(),
        agent: Some("claude".into()),
        profile_id: profile.id.clone(),
        cwd: r"C:\".into(),
        current_dir: None,
        mode: None,
        muted: false,
        elevated: false,
        preset: None,
        harness: None,
        named: None,
        terminal_background: None,
    });
    let layout = LayoutDoc {
        tabs: tabs.collect(),
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();
    // No distro runs, so nothing asks WSL about one.
    let st = state_with(home.path(), profiles.to_vec())
        .with_running_distros(Vec::new)
        .with_default_distro_now(default_now);
    let app = router(st.clone());
    let body = json!({
        "hook_event_name": "SessionStart",
        "session_id": "sess-1",
        "transcript_path": on_mnt(&transcript),
        "cwd": "/home/u",
    });
    let mut answers = Vec::new();
    for profile in &profiles {
        st.history()
            .note_event("claude", &profile.id, None, &body, 1, Some(DISTRO));
        let recorded = st.history().latest_for_tab(&profile.id).unwrap();
        assert_eq!(recorded.cwd, r"\\wsl.localhost\NoSuchDistro6k\home\u");
        answers.push(get(&app, &format!("/v1/sessions/{}/resume-command", profile.id)).await);
    }
    answers
}

/// #544: the default distro's own hook reported the directory, so the bare profile's line goes there too.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_no_distro_copies_its_line_for_a_directory_the_default_distros_hook_reported() {
    for (status, body) in copied_after_a_distros_hook(|| Some("NoSuchDistro6k".into())).await {
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["command"], "cd '/home/u' && claude --resume sess-1");
    }
}

/// The same as a real hook records it (#534, review round 1): the bare profile's line is refused, and a profile that
/// names the distro gets its line.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_no_distro_copies_no_line_for_a_directory_its_distros_hook_reported() {
    let answers = copied_after_a_distros_hook(|| None).await;
    let (status, body) = &answers[0];
    assert_eq!(*status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        reason(body),
        "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so there is no command to \
         copy."
    );
    let (status, body) = &answers[1];
    assert_eq!(*status, StatusCode::OK, "{body}");
    assert_eq!(body["command"], "cd '/home/u' && claude --resume sess-1");
}

/// #546: "Open in system terminal" gets the refusal a copied line has: a bare profile starts the default distro, so a tab
/// whose directory is in another one, or in any when Marshell can't tell which is the default, opens nothing and says why,
/// from the stopped tab and from History. Said before the directory is read, which would start that other distro.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_no_distro_opens_nothing_for_a_share() {
    for dir in [
        r"\\wsl.localhost\NoSuchDistro6k\home\u",
        r"\\wsl$\NoSuchDistro6k",
        r"\/wsl.localhost/NoSuchDistro6k/home/u",
    ] {
        for (launch, reported) in [(dir, None), (r"C:\", Some(dir))] {
            for default_now in [(|| None) as fn() -> Option<String>, || Some("NoSuchDistro6".into())] {
                refuses_to_open(&bare_wsl(), launch, reported, default_now, || Some(TAB_PATH.into())).await;
            }
        }
    }
}

/// #551: a first word of Mongolian vowel separators, which WSL's scan for a distro's id skips, may lead to another distro's
/// id in the next word, so "Open in system terminal" doesn't take it for the default distro's either.
#[cfg(windows)]
#[tokio::test]
async fn an_id_padded_with_vowel_separators_opens_nothing() {
    let dir = r"\\wsl.localhost\NoSuchDistro6k\home\u";
    let padded = "\u{180e}".repeat(36);
    let profile = wsl_with(&["wsl.exe", &padded, "01234567-89ab-cdef-0123-456789abcdef"]);
    for (launch, reported) in [(dir, None), (r"C:\", Some(dir))] {
        let default = || Some("NoSuchDistro6k".into());
        refuses_to_open(&profile, launch, reported, default, || Some(TAB_PATH.into())).await;
    }
}

/// #551: a profile that names its distro starts that one, so "Open in system terminal" opens nothing for a tab whose
/// directory is on another's share, and says why, from the stopped tab and from History. The copied line's answer stays:
/// its `cd` to that share fails, and nothing starts.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_that_names_another_distro_opens_nothing_for_a_share() {
    let profile = wsl_profile("NoSuchDistro7k");
    // Whichever the default is.
    for default_now in [(|| None) as fn() -> Option<String>, || Some("NoSuchDistro6k".into())] {
        for (dir, line) in [
            (
                r"\\wsl.localhost\NoSuchDistro6k\home\u",
                r"cd '\\wsl.localhost\NoSuchDistro6k\home\u' && claude",
            ),
            (r"\\wsl$\NoSuchDistro6k", r"cd '\\wsl$\NoSuchDistro6k' && claude"),
        ] {
            for (launch, reported, flag) in [(dir, None, "--continue"), (r"C:\", Some(dir), "--resume sess-1")] {
                let sentence = "Its directory is in the WSL distro NoSuchDistro6k and its profile names NoSuchDistro7k, so \
                                Open in system terminal doesn't open it.";
                let tab_path = || Some(TAB_PATH.into());
                open_is_refused(&profile, launch, reported, default_now, tab_path, sentence).await;
                let (status, body) = copied_with_default(&profile, launch, reported, default_now).await;
                assert_eq!(status, StatusCode::OK, "{dir}: {body}");
                assert_eq!(body["command"], format!("{line} {flag}"));
            }
        }
    }
}

/// `open_is_refused` for a directory in the distro `NoSuchDistro6k`, where the profile names none.
#[cfg(windows)]
async fn refuses_to_open(
    profile: &Profile,
    launch: &str,
    reported: Option<&str>,
    default_now: fn() -> Option<String>,
    tab_path: fn() -> Option<std::ffi::OsString>,
) {
    let sentence = "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so Open in system \
                    terminal doesn't open it.";
    open_is_refused(profile, launch, reported, default_now, tab_path, sentence).await;
}

/// "Open in system terminal" is refused with `sentence` for a stopped tab of `profile` launched in `launch`, and for its
/// conversation in History when a hook `reported` its directory. `default_now` says which distro a bare `wsl.exe` starts,
/// and `tab_path` is the PATH a tab gets. No console starts.
#[cfg(windows)]
async fn open_is_refused(
    profile: &Profile,
    launch: &str,
    reported: Option<&str>,
    default_now: fn() -> Option<String>,
    tab_path: fn() -> Option<std::ffi::OsString>,
    sentence: &str,
) {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let tab = SavedTab {
        tab_id: "t1".into(),
        name: "Claude Code".into(),
        agent: Some("claude".into()),
        profile_id: profile.id.clone(),
        cwd: launch.into(),
        current_dir: None,
        mode: None,
        muted: false,
        elevated: false,
        preset: None,
        harness: Some(Some("claude".into())),
        named: None,
        terminal_background: None,
    };
    let layout = LayoutDoc {
        tabs: vec![tab],
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();
    let st = state_with(home.path(), vec![profile.clone()])
        .with_default_distro_now(default_now)
        .with_tab_path(tab_path)
        // An error of its own: a console started would answer 500, never the refusal.
        .with_console(|_, _, _, _| Err(std::io::Error::other("a console started")));
    let mut routes = vec!["/v1/sessions/t1/open-outside"];
    if let Some(cwd) = reported {
        let transcript = work.path().join("sess-1.jsonl");
        note(&st, "claude", "t1", "sess-1", &transcript, Path::new(cwd), true);
        routes.push("/v1/history/claude/sess-1/open-outside");
    }
    let app = router(st);
    for route in routes {
        let (status, body) = post(&app, route).await;
        let about = format!("{:?} {launch} {reported:?} {route}: {body}", profile.command);
        assert_eq!(status, StatusCode::CONFLICT, "{about}");
        assert_eq!(reason(&body), sentence, "{about}");
    }
}

/// A folder whose only file is an empty `wsl.cmd`, which nothing here runs: a person's own wrapper.
#[cfg(windows)]
fn wrapper_folder() -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("wsl-wrapper-546");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("wsl.cmd"), "").unwrap();
    folder
}

/// #546: a tab's start replaces the word's ending along PATH, so a person's own `wsl.cmd` in a folder ahead of System32
/// runs behind `wsl` and `wsl.exe`, and may start any distro. Neither the copied line nor the opened console takes it for
/// the default distro's.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_word_that_runs_a_wrapper_is_not_taken_for_the_default_distro() {
    let dir = r"\\wsl.localhost\NoSuchDistro6k\home\u";
    let default = || Some("NoSuchDistro6k".to_string());
    let folder = wrapper_folder();
    // The wrapper is on this PATH too, but Windows' own `wsl.exe`, which every Windows has there, comes first.
    let system32_first = std::env::join_paths([Path::new(r"C:\Windows\System32"), &folder]).unwrap();
    let wrapper_first = || {
        let system32 = PathBuf::from(r"C:\Windows\System32");
        Some(std::env::join_paths([wrapper_folder(), system32]).unwrap())
    };
    let wsl_on = |word: &str, path: Option<&OsStr>| {
        let mut profile = wsl_with(&[word]);
        // As Windows sets it, so no test depends on this PC's.
        profile.env.push(("PathExt".into(), ".COM;.EXE;.BAT;.CMD".into()));
        if let Some(path) = path {
            profile.env.push(("Path".into(), path.to_str().unwrap().into()));
        }
        profile
    };
    let full = |word: &str| folder.join(word).display().to_string();
    for profile in [
        wsl_on("wsl.exe", None),
        wsl_on("wsl", None),
        wsl_on("WSL.EXE", None),
        // A full path is looked up the same way: no `wsl.exe` is there, and the wrapper is.
        wsl_on(&full("wsl.exe"), None),
        wsl_on(&full("wsl"), None),
    ] {
        for (launch, reported) in [(dir, None), (r"C:\", Some(dir))] {
            let (status, body) = copied_on(&profile, launch, reported, default, wrapper_first).await;
            assert_eq!(status, StatusCode::CONFLICT, "{:?}: {body}", profile.command);
            assert_eq!(
                reason(&body),
                "Its directory is in the WSL distro NoSuchDistro6k and its profile names no distro, so there is no \
                 command to copy.",
                "{:?}",
                profile.command
            );
            refuses_to_open(&profile, launch, reported, default, wrapper_first).await;
        }
    }
    // The profile's own PATH is the one its tab gets.
    let own = wsl_on("wsl.exe", Some(folder.as_os_str()));
    let (status, body) = copied_on(&own, dir, None, default, || Some(r"C:\Windows\System32".into())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    refuses_to_open(&own, dir, None, default, || Some(r"C:\Windows\System32".into())).await;

    // With Windows' own `wsl.exe` first, by either word, or by its full path, the line is given as before.
    for profile in [
        wsl_on("wsl.exe", Some(&system32_first)),
        wsl_on("wsl", Some(&system32_first)),
        wsl_on(r"C:\Windows\System32\wsl.exe", None),
    ] {
        let (status, body) = copied_on(&profile, dir, None, default, wrapper_first).await;
        assert_eq!(status, StatusCode::OK, "{:?}: {body}", profile.command);
        assert_eq!(body["command"], "cd '/home/u' && claude --continue");
    }
    // A directory on a drive is the same one in every distro, so its line stays.
    let (status, body) = copied_on(&wsl_on("wsl.exe", None), r"C:\a b", None, default, wrapper_first).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// #534: `cd '-'` and `cd '-P'` succeed in bash and go somewhere else, and a relative path is one of the shell the line is
/// pasted into, so a WSL tab's line is refused for a reported directory that isn't absolute.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tabs_line_is_refused_for_a_directory_that_isnt_absolute() {
    for profile in [wsl_profile("NoSuchDistro6k"), bare_wsl()] {
        for dir in ["-", "-P", "proj", "../proj", ".", "~", r"\proj", "C:proj", "C:"] {
            let (status, body) = copied_from(&profile, dir).await;
            assert_eq!(status, StatusCode::CONFLICT, "{dir}: {body}");
            assert_eq!(
                reason(&body),
                "Its directory isn't a full path, so there is no command to copy.",
                "{dir}"
            );
        }
        let (status, body) = copied_from(&profile, "/home/u").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["command"], "cd '/home/u' && claude --resume sess-1");
    }
}

/// Copying is refused for a tab of `profile` for each directory of `dirs`, which a hook reported, as not a full path.
#[cfg(windows)]
async fn refuses_as_not_a_full_path(profile: &Profile, dirs: &[&str]) {
    for dir in dirs {
        let (status, body) = copied_from(profile, dir).await;
        assert_eq!(status, StatusCode::CONFLICT, "{dir}: {body}");
        assert_eq!(
            reason(&body),
            "Its directory isn't a full path, so there is no command to copy.",
            "{dir}"
        );
    }
}

/// The spellings no shell of Windows takes as a full path. A drive with no separator is that drive's current directory,
/// and `\proj` is on the drive the shell is on.
#[cfg(windows)]
const NEVER_FULL: [&str; 12] = [
    "-",
    "-P",
    "--",
    "..",
    ".",
    "~",
    "proj",
    "../proj",
    r"\proj",
    "C:",
    "C:proj",
    r"\??\C:\proj",
];

/// #534: `cd /d` takes a relative directory from wherever the shell the line is pasted into is, so the line is refused for
/// one, as a WSL tab's is.
#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_is_refused_for_a_directory_that_isnt_absolute() {
    refuses_as_not_a_full_path(&command_prompt(), &NEVER_FULL).await;
    let on_this_drive = ["/proj", r"\/proj", r"/\proj", r"\\\proj", r"\\", "//"];
    refuses_as_not_a_full_path(&command_prompt(), &on_this_drive).await;
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_goes_to_an_ordinary_directory() {
    for dir in [r"C:\", r"C:\Users\a b", "C:/work", r"\\server\share\proj"] {
        let (status, body) = copied_from(&command_prompt(), dir).await;
        assert_eq!(status, StatusCode::OK, "{dir}: {body}");
        assert_eq!(
            body["command"],
            format!("cd /d \"{dir}\" && C:\\tools\\claude.exe --resume sess-1")
        );
    }
}

/// The launch directory is the person's own setting, the profile's Folder, recorded as they wrote it. With no recorded
/// conversation the line goes there as they wrote it, a full path or not.
#[cfg(windows)]
async fn goes_to_the_launch_directory(profile: &Profile, launch: &str, expected: &str) {
    let (status, body) = copied(profile, launch, None).await;
    assert_eq!(status, StatusCode::OK, "{launch}: {body}");
    assert_eq!(body["command"], expected, "{launch}");
}

#[cfg(windows)]
#[tokio::test]
async fn a_command_prompt_line_goes_to_the_launch_directory_as_the_profile_has_it() {
    let line = "cd /d \"D:\" && C:\\tools\\claude.exe --continue";
    goes_to_the_launch_directory(&command_prompt(), "D:", line).await;
}

#[cfg(windows)]
fn powershell() -> Profile {
    Profile {
        id: "powershell".into(),
        name: "PowerShell".into(),
        family: ShellFamily::PowerShell,
        ..sleeper()
    }
}

/// #534: PowerShell reads `~` as the home folder even in `-LiteralPath`, and a path that starts with one separator, or
/// with a `\` and a `/`, as one on the drive it is on.
#[cfg(windows)]
#[tokio::test]
async fn a_powershell_line_is_refused_for_a_directory_that_isnt_absolute() {
    refuses_as_not_a_full_path(&powershell(), &NEVER_FULL).await;
    let on_this_drive = ["/proj", r"\/proj", r"/\proj", r"\\\proj", r"\\", "//"];
    refuses_as_not_a_full_path(&powershell(), &on_this_drive).await;
}

#[cfg(windows)]
#[tokio::test]
async fn a_powershell_line_goes_to_an_ordinary_directory() {
    let dirs = [
        r"C:\",
        r"C:\Users\a b",
        "C:/work",
        r"\\server\share\proj",
        r"\\wsl.localhost\NoSuchDistro6k\home\u",
        r"\\?\C:\work",
    ];
    for dir in dirs {
        let (status, body) = copied_from(&powershell(), dir).await;
        assert_eq!(status, StatusCode::OK, "{dir}: {body}");
        assert_eq!(
            body["command"],
            format!("Set-Location -LiteralPath '{dir}' -ErrorAction Stop; & claude --resume sess-1")
        );
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_powershell_line_goes_to_the_launch_directory_as_the_profile_has_it() {
    for (launch, expected) in [
        (
            "D:",
            "Set-Location -LiteralPath 'D:' -ErrorAction Stop; & claude --continue",
        ),
        (
            "~",
            "Set-Location -LiteralPath '~' -ErrorAction Stop; & claude --continue",
        ),
    ] {
        goes_to_the_launch_directory(&powershell(), launch, expected).await;
    }
}

#[cfg(windows)]
fn git_bash() -> Profile {
    Profile {
        id: "git-bash".into(),
        name: "Git Bash".into(),
        ..sleeper()
    }
}

/// #534: bash's `cd` takes `-` as the directory it was in before, and `-P` as an option with no directory after it, which
/// is the home folder. Git Bash takes `\\\proj` and its like as a directory on a drive they don't name.
#[cfg(windows)]
#[tokio::test]
async fn a_git_bash_line_is_refused_for_a_directory_that_isnt_absolute() {
    refuses_as_not_a_full_path(&git_bash(), &NEVER_FULL).await;
    let names_no_drive = [r"\/proj", r"/\proj", r"\\\proj", r"//\proj", r"/\\proj", r"\\", "//"];
    refuses_as_not_a_full_path(&git_bash(), &names_no_drive).await;
}

/// A harness on Windows reports a Windows path in Git Bash too; Git Bash's own spellings are full paths to it as well.
#[cfg(windows)]
#[tokio::test]
async fn a_git_bash_line_goes_to_an_ordinary_directory() {
    let dirs = [
        r"C:\",
        r"C:\Users\a b",
        "C:/work",
        r"\\server\share\proj",
        "//server/share/proj",
        "/c/Users/a b",
        "/home/u",
        "/",
    ];
    for dir in dirs {
        let (status, body) = copied_from(&git_bash(), dir).await;
        assert_eq!(status, StatusCode::OK, "{dir}: {body}");
        assert_eq!(body["command"], format!("cd '{dir}' && claude --resume sess-1"));
    }
}

#[cfg(windows)]
#[tokio::test]
async fn a_git_bash_line_goes_to_the_launch_directory_as_the_profile_has_it() {
    goes_to_the_launch_directory(&git_bash(), "D:", "cd 'D:' && claude --continue").await;
}

/// A distro names a drive's folder under `/mnt`, a launch directory's too.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tabs_line_goes_to_the_launch_directory_as_the_distro_names_it() {
    let expected = "cd '/mnt/d' && claude --continue";
    goes_to_the_launch_directory(&wsl_profile("NoSuchDistro6k"), "D:", expected).await;
}

#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profile_with_no_distro_copies_a_line_to_the_launch_directory() {
    goes_to_the_launch_directory(&bare_wsl(), "D:", "cd '/mnt/d' && claude --continue").await;
}

/// A conversation in History has only the directory it recorded, so its line is refused for one that isn't a full path, in
/// each shell.
#[cfg(windows)]
#[tokio::test]
async fn a_history_line_is_refused_for_a_reported_directory_that_isnt_absolute() {
    for profile in [command_prompt(), powershell(), git_bash()] {
        for cwd in ["..", "-", "~", "C:"] {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let st = state_with(home.path(), vec![profile.clone()]);
            let transcript = work.path().join("sess-1.jsonl");
            note(&st, "claude", "ghost", "sess-1", &transcript, Path::new(cwd), true);
            let (status, body) = get(&router(st), "/v1/history/claude/sess-1/resume-command").await;
            assert_eq!(status, StatusCode::CONFLICT, "{} {cwd}: {body}", profile.id);
            assert_eq!(
                reason(&body),
                "Its directory isn't a full path, so there is no command to copy.",
                "{} {cwd}",
                profile.id
            );
        }
    }
}

/// "Open in system terminal" on Command Prompt starts cmd in the directory, whose name is never in the line cmd runs. A
/// directory that can't be there opens nothing.
#[cfg(windows)]
#[tokio::test]
async fn open_outside_on_command_prompt_never_puts_the_folder_in_the_line() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let work = base.path().join("%OS% & ^echo INJECTED^");
    std::fs::create_dir(&work).unwrap();
    let st = state_with(home.path(), vec![command_prompt()]);
    let app = router(st.clone());
    note(&st, "claude", "ghost", "cmd-1", &work.join("cmd-1.jsonl"), &work, true);
    let (status, body) = post(&app, "/v1/history/claude/cmd-1/open-outside").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let argv = std::fs::read_to_string(work.join("opened.txt")).unwrap();
    assert!(argv.ends_with("\n/k\nC:\\tools\\claude.exe --resume cmd-1"), "{argv}");

    for (i, tail) in ["\" & echo INJECTED & rem \"", "<", ">", "|", "\necho INJECTED"]
        .iter()
        .enumerate()
    {
        let id = format!("cmd-bad-{i}");
        let cwd = format!("{}{tail}", work.display());
        let transcript = work.join(format!("{id}.jsonl"));
        std::fs::remove_file(work.join("opened.txt")).unwrap_or_default();
        note(&st, "claude", "ghost", &id, &transcript, Path::new(&cwd), true);
        let (status, body) = post(&app, &format!("/v1/history/claude/{id}/open-outside")).await;
        assert_eq!(status, StatusCode::CONFLICT, "{cwd}: {body}");
        assert!(!opened(&work), "{cwd}");
    }
}

/// A reported folder is untrusted (ADR 0008): opening a conversation outside never stats a network share, a look-alike
/// of a WSL one or a relative folder a hook reported, says why, and opens no console. The relative case comes first:
/// before the fix it resolves against the test's own folder, where `../../target` (the build folder) exists, so the test
/// fails there before any share is named to the disk.
#[tokio::test]
async fn open_outside_never_opens_a_network_or_relative_folder_a_hook_reported() {
    let cases = [
        (
            "../../target",
            "Marshell can't tell where ../../target is on this PC, so Open in system terminal can't open it."
                .to_string(),
        ),
        (
            r"\\nohost.invalid\share\proj",
            r"\\nohost.invalid\share\proj is on a network share, so Open in system terminal doesn't read it.".into(),
        ),
        (
            r"\\wsl.localhost.evil\Ubuntu\home",
            r"\\wsl.localhost.evil\Ubuntu\home is on a network share, so Open in system terminal doesn't read it."
                .into(),
        ),
        (
            r"\\?\UNC\nohost.invalid\share",
            r"\\?\UNC\nohost.invalid\share is on a network share, so Open in system terminal doesn't read it.".into(),
        ),
    ];
    for (cwd, expected) in cases {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let st = state(home.path());
        let app = router(st.clone());
        // A conversation whose tab Marshell no longer has, reported in `cwd`.
        note(
            &st,
            "claude",
            "ghost",
            "hist-9",
            &work.path().join("hist-9.jsonl"),
            Path::new(cwd),
            true,
        );
        let (status, body) = post(&app, "/v1/history/claude/hist-9/open-outside").await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, expected.as_str()),
            "{cwd}"
        );
    }
}

/// #534: the directories the copied line is refused for open nothing either, in any shell, from History or from the stopped
/// tab: the console would start in one as Marshell's own process sees it. `..` and `C:` are there for Marshell too.
#[cfg(windows)]
#[tokio::test]
async fn open_outside_never_opens_a_directory_that_isnt_absolute() {
    for profile in [command_prompt(), powershell(), git_bash()] {
        for cwd in NEVER_FULL {
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let tab = SavedTab {
                tab_id: "t1".into(),
                name: "Claude Code".into(),
                agent: Some("claude".into()),
                profile_id: profile.id.clone(),
                cwd: work.path().display().to_string(),
                current_dir: None,
                mode: None,
                muted: false,
                elevated: false,
                preset: None,
                harness: Some(Some("claude".into())),
                named: None,
                terminal_background: None,
            };
            let layout = LayoutDoc {
                tabs: vec![tab],
                ..Default::default()
            };
            marshell_core::layout::save(home.path(), &layout).unwrap();
            let st = state_with(home.path(), vec![profile.clone()]);
            let app = router(st.clone());
            let transcript = work.path().join("sess-1.jsonl");
            note(&st, "claude", "t1", "sess-1", &transcript, Path::new(cwd), true);
            for route in ["/v1/history/claude/sess-1/open-outside", "/v1/sessions/t1/open-outside"] {
                let (status, body) = post(&app, route).await;
                assert_eq!(status, StatusCode::CONFLICT, "{} {cwd} {route}: {body}", profile.id);
                assert!(
                    reason(&body).starts_with(&format!("Marshell can't tell where {cwd} is on this PC")),
                    "{} {cwd} {route}: {body}",
                    profile.id
                );
            }
            assert!(!opened(work.path()), "{} {cwd}", profile.id);
        }
    }
}

/// Without an id the console is held by agent and folder: another tab of that agent in the folder is refused, one
/// in another folder is not.
#[tokio::test]
async fn continue_last_is_held_per_agent_and_folder() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());

    let first = start(&app, Some("goes-on"), work.path(), json!({})).await;
    let second = start(&app, Some("goes-on"), work.path(), json!({})).await;
    let other = start(&app, Some("goes-on"), elsewhere.path(), json!({})).await;
    for tab in [&first, &second, &other] {
        end_tab(&st, tab).await;
    }
    let (status, body) = post(&app, &format!("/v1/sessions/{first}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    for tab in [&first, &second] {
        let (status, body) = post(&app, &format!("/v1/sessions/{tab}/open-outside")).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, OPEN_IN_TERMINAL),
            "{tab}"
        );
        let (status, body) = post_json(&app, &format!("/v1/sessions/{tab}/resume"), resume_body()).await;
        assert_eq!(
            (status, reason(&body)),
            (StatusCode::CONFLICT, OPEN_IN_TERMINAL),
            "{tab}"
        );
    }
    let (status, body) = post(&app, &format!("/v1/sessions/{other}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");

    close_console(work.path());
    let (status, body) = post(&app, &format!("/v1/sessions/{second}/open-outside")).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// A second open that arrives while the first console is still starting is refused, not run beside it.
#[tokio::test]
async fn a_second_open_while_one_is_starting_is_refused() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path()).with_console(slow_console);
    let app = router(st.clone());
    note(
        &st,
        "claude",
        "ghost",
        "hist-7",
        &work.path().join("hist-7.jsonl"),
        work.path(),
        true,
    );

    let path = "/v1/history/claude/hist-7/open-outside";
    let (a, b) = tokio::join!(post(&app, path), post(&app, path));
    let mut statuses = [a.0, b.0];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::NO_CONTENT, StatusCode::CONFLICT], "{a:?} {b:?}");
    let refused = if a.0 == StatusCode::CONFLICT { &a.1 } else { &b.1 };
    assert_eq!(reason(refused), OPEN_IN_TERMINAL);
}

/// A console that failed to start doesn't hold the conversation, and the error reaches the page as the OS said it.
#[tokio::test]
async fn a_failed_open_gives_the_conversation_back() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    note(
        &st,
        "claude",
        "ghost",
        "hist-8",
        &work.path().join("hist-8.jsonl"),
        work.path(),
        true,
    );

    std::fs::write(work.path().join("fail.txt"), "").unwrap();
    let path = "/v1/history/claude/hist-8/open-outside";
    let (status, text) = send(&app, api("POST", path, None)).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    // The page puts "Couldn't open a system terminal: " in front itself.
    assert_eq!(text, "boom");

    std::fs::remove_file(work.path().join("fail.txt")).unwrap();
    let (status, body) = post(&app, path).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
}

/// The console gets the environment a session gets (the app's variables among them), the PATH its program is looked
/// up on is the tab PATH, and none of Marshell's markers are in it.
#[tokio::test]
async fn the_console_gets_the_apps_environment_and_the_tab_path() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let st = state(home.path());
    let app = router(st.clone());
    note(
        &st,
        "claude",
        "ghost",
        "hist-6",
        &work.path().join("hist-6.jsonl"),
        work.path(),
        true,
    );

    let (status, body) = post(&app, "/v1/history/claude/hist-6/open-outside").await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    let env = std::fs::read_to_string(work.path().join("env.txt")).unwrap();
    // Cargo sets this in the test process only: it comes from the app's environment, not a profile.
    assert!(env.contains("CARGO_MANIFEST_DIR="), "{env}");
    for marker in [
        "MARSHELL_TAB_ID",
        "MARSHELL_TERMINAL_ID",
        "MARSHELL_AGENT",
        "MARSHELL_SESSION_NUMBER",
    ] {
        assert!(!env.to_uppercase().contains(marker), "{marker} in the environment");
    }
    let bin = marshell_core::paths::bin_dir(home.path());
    let path_line = env
        .lines()
        .find(|l| l.to_uppercase().starts_with("PATH="))
        .unwrap_or_default();
    assert!(!path_line.contains(&*bin.to_string_lossy()), "{path_line}");
    assert_eq!(std::fs::read_to_string(work.path().join("path.txt")).unwrap(), TAB_PATH);
}

#[tokio::test]
async fn the_new_routes_are_refused_without_the_bearer() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state(home.path()));
    for (method, path) in [
        ("GET", "/v1/sessions/t1/resume-command"),
        ("POST", "/v1/sessions/t1/open-outside"),
        ("GET", "/v1/history/claude/s1/resume-command"),
        ("POST", "/v1/history/claude/s1/open-outside"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .body(Body::empty())
            .unwrap();
        let (status, _) = send(&app, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::AUTHORIZATION, "Bearer wrong")
            .body(Body::empty())
            .unwrap();
        let (status, _) = send(&app, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path} with a wrong token");
    }
}

/// The shells as they are found on Windows, by their programs: PowerShell, Git Bash and Command Prompt.
#[cfg(windows)]
fn real_shells() -> [Profile; 3] {
    [
        (powershell(), r"C:\Program Files\PowerShell\7\pwsh.exe"),
        (git_bash(), r"C:\Program Files\Git\bin\bash.exe"),
        (command_prompt(), "cmd.exe"),
    ]
    .map(|(profile, program)| Profile {
        command: vec![program.into()],
        ..profile
    })
}

/// The line copied in each of `real_shells` for the Codex conversation `cdx-1` in `cwd`, where Codex is the file `codex`.
#[cfg(windows)]
async fn codex_lines(codex: fn(&str) -> Option<PathBuf>, cwd: &str) -> Vec<(StatusCode, Value)> {
    let mut answers = Vec::new();
    for profile in real_shells() {
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: "Codex".into(),
            agent: Some("codex".into()),
            profile_id: profile.id.clone(),
            cwd: r"C:\src".into(),
            current_dir: None,
            mode: None,
            muted: false,
            elevated: false,
            preset: None,
            harness: None,
            named: None,
            terminal_background: None,
        };
        let layout = LayoutDoc {
            tabs: vec![tab],
            ..Default::default()
        };
        marshell_core::layout::save(home.path(), &layout).unwrap();
        let st = state_with(home.path(), vec![profile]).with_agent_path(codex);
        let rollout = work.path().join("rollout-2026-01-01T00-00-00-cdx-1.jsonl");
        note(&st, "codex", "t1", "cdx-1", &rollout, Path::new(cwd), true);
        let (status, body) = get(&router(st), "/v1/sessions/t1/resume-command").await;
        answers.push((status, body.get("command").or(body.get("reason")).unwrap().clone()));
    }
    answers
}

/// A harness that is a program is copied by its word, and in Command Prompt by its path, as before #564.
#[cfg(windows)]
#[tokio::test]
async fn a_line_copied_for_a_program_keeps_its_word() {
    let lines = [
        r"Set-Location -LiteralPath 'C:\src\50% off' -ErrorAction Stop; & codex resume -C 'C:\src\50% off' cdx-1",
        r"cd 'C:\src\50% off' && codex resume -C 'C:\src\50% off' cdx-1",
        r#"cd /d "C:\src\50"%" off" && C:\tools\codex.exe resume cdx-1"#,
    ];
    assert_eq!(
        codex_lines(on_path, r"C:\src\50% off").await,
        lines.map(|line| (StatusCode::OK, json!(line)))
    );
}

/// #564: a harness that starts from a batch file is copied by that file's path, with its arguments written for it.
#[cfg(windows)]
#[tokio::test]
async fn a_line_copied_for_a_batch_file_names_it() {
    let lines = [
        "Set-Location -LiteralPath 'C:\\src\\a&b' -ErrorAction Stop; & { $was = $env:NoDefaultCurrentDirectoryInExePath; \
         $env:NoDefaultCurrentDirectoryInExePath = '1'; $PSNativeCommandArgumentPassing = 'Legacy'; \
         try { & C:\\npm\\codex.cmd resume -C '\"C:\\src\\a&b\"' cdx-1 } \
         finally { $env:NoDefaultCurrentDirectoryInExePath = $was } }",
        "cd 'C:\\src\\a&b' && NoDefaultCurrentDirectoryInExePath=1 \\builtin command \
         \"$SYSTEMROOT\"/System32/cmd.exe ./d/c 'C:\\npm\\codex.cmd' resume -C '%cd:~, 0%C:\\src\\a&b' cdx-1",
        "cd /d \"C:\\src\\a&b\" && %SystemRoot%\\System32\\cmd.exe /d /c \
         set NoDefaultCurrentDirectoryInExePath=1^&^& C:\\npm\\codex.cmd resume cdx-1",
    ];
    // Command Prompt's word for it is the file's path already.
    let batch = |command: &str| {
        let word = command.trim_start_matches(r"C:\npm\").trim_end_matches(".cmd");
        Some(PathBuf::from(format!(r"C:\npm\{word}.cmd")))
    };
    assert_eq!(
        codex_lines(batch, r"C:\src\a&b").await,
        lines.map(|line| (StatusCode::OK, json!(line)))
    );
    // Codex is told the folder too, and still the sentence is the folder's own.
    let sentence =
        "Its folder's name holds a line break or another control character, so there is no one-line command to copy.";
    assert_eq!(
        codex_lines(batch, "C:\\src\\a\nb").await,
        [sentence; 3].map(|reason| (StatusCode::CONFLICT, json!(reason)))
    );
}
