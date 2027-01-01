//! Programs' status reports (OSC 7501, #791, #795) from end to end: a stand-in program in a real terminal reports, and the
//! row, the notifications, what StackADE types and what the program is typed say what came of it. No window is attached
//! to any of these tabs.
//!
//! Windows only: a shell tab's harness is named by the process chain, whose shell here is cmd.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use stackade_core::agents::identify::VersionCache;
use stackade_core::notify::{self, NotifyRequest, NotifySink};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Profile, ShellFamily, UiView};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5574;
/// The one answer to `ESC ] 7501 ; ? ST`.
const ANSWER: &str = "\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth\x1b\\";
const QUERY: &str = "\x1b]7501;?\x07";
/// A copy of fake-agent that the watcher reads as Codex CLI (the `codex-` prefix), under a name no real program uses.
const CODEX_COPY: &str = "codex-stackade-test.exe";

fn report(body: &str) -> String {
    format!("\x1b]7501;{body}\x1b\\")
}

/// A stand-in program that prints what the test has it say and keeps what it is typed.
struct Program {
    dir: tempfile::TempDir,
}

impl Program {
    fn new() -> Self {
        // Under the target folder, whose path has no space for cmd to split.
        let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), dir.path().join(CODEX_COPY)).unwrap();
        Self { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn text(&self, name: &str) -> String {
        self.path(name).to_string_lossy().into_owned()
    }

    /// The words that run it, under its own name.
    fn command(&self) -> Vec<String> {
        vec![
            env!("CARGO_BIN_EXE_fake-agent").into(),
            "follow".into(),
            self.text("says"),
            self.text("typed"),
        ]
    }

    /// cmd's line that runs it as Codex CLI.
    fn as_codex(&self) -> String {
        format!(r".\{CODEX_COPY} follow says typed")
    }

    fn says(&self, text: &str) {
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("says"))
            .unwrap()
            .write_all(text.as_bytes())
            .unwrap();
    }

    /// It says it, and has by the time this returns: the tab's screen shows the word printed after it.
    async fn has_said(&self, st: &AppState, tab: &str, text: &str, then: &str) {
        self.says(&format!("{text}\r\n{then}\r\n"));
        on_screen(st, tab, then).await;
    }

    async fn typed(&self, at_least: usize) -> String {
        String::from_utf8_lossy(&common::typed(&self.path("typed"), at_least).await).into_owned()
    }
}

/// `cmd /k` running `line`: the shell stays after the program.
fn cmd_running(line: String) -> Profile {
    let command = vec!["cmd.exe".into(), "/d".into(), "/k".into(), line];
    common::family_profile("shell", command, ShellFamily::Cmd)
}

fn state_of(home: &Path, shell: Profile) -> AppState {
    // The tests may run in a terminal that sets them, a StackADE tab among them.
    static UNSET: std::sync::Once = std::sync::Once::new();
    UNSET.call_once(|| {
        for name in ["AGY_CLI_OSC7501", "AGY_CLI_OSC7501_MESSAGES"] {
            unsafe { std::env::remove_var(name) }
        }
    });
    common::tie_children_to_test();
    AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home.to_path_buf(),
        vec![shell],
    )
    .with_agent_check(|_| true)
    .with_agent_path(|command| (command == "grok").then(grok_stand_in))
    .with_agent_versions(VersionCache::with_reader(|_| Some("grok 1.2.3 (abc1234)\n".into())))
    .with_codex_version(None)
}

/// A recognised harness is looked for by its file, which `with_agent_check` doesn't answer for. Nothing runs this one; it is
/// there for the time it was written, which the version cache reads.
fn grok_stand_in() -> PathBuf {
    let file = Path::new(env!("CARGO_TARGET_TMPDIR")).join("program-status-grok-stackade-test.exe");
    static WRITTEN: std::sync::Once = std::sync::Once::new();
    WRITTEN.call_once(|| std::fs::write(&file, "").unwrap());
    file
}

async fn call(app: &axum::Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    let req = match body {
        Some(json) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string())),
        None => builder.body(Body::empty()),
    };
    let res = app.clone().oneshot(req.unwrap()).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Opens a tab in `cwd`, launched as `agent` or a shell tab.
async fn open(app: &axum::Router, cwd: &Path, agent: Option<&str>) -> String {
    let body = json!({ "cols": 120, "rows": 24, "cwd": cwd.to_string_lossy(), "agent": agent });
    let (status, tab) = call(app, "POST", "/v1/sessions", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{tab}");
    tab["tab_id"].as_str().unwrap().to_string()
}

async fn row(app: &axum::Router, tab: &str) -> Value {
    let (_, list) = call(app, "GET", "/v1/sessions", None).await;
    list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap_or_else(|| panic!("{tab} is not listed"))
}

async fn until_row(app: &axum::Router, tab: &str, what: &str, done: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let info = row(app, tab).await;
        if done(&info) {
            return info;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "never: {what}: {info}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn on_screen(st: &AppState, tab: &str, text: &str) -> Vec<String> {
    let start = Instant::now();
    loop {
        let screen = st.session(tab).map(|s| s.peek(24)).unwrap_or_default();
        if screen.iter().any(|line| line.contains(text)) {
            return screen;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "never printed {text}: {screen:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// StackADE puts `text` into the tab, as the composer does.
async fn fill(app: &axum::Router, tab: &str, text: &str) -> StatusCode {
    let body = json!({ "text": text, "wait": false });
    call(app, "POST", &format!("/v1/sessions/{tab}/fill"), Some(body))
        .await
        .0
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

#[tokio::test]
async fn a_folder_trust_question_is_told_once_and_nothing_is_typed_until_it_is_answered() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let shell = common::family_profile("shell", codex.command(), ShellFamily::Posix);
    let st = state_of(home.path(), shell);
    let app = router(st.clone());
    let got: Arc<Mutex<Vec<NotifyRequest>>> = Arc::default();
    let sink: NotifySink = {
        let got = got.clone();
        Arc::new(move |req| got.lock().unwrap().push(req))
    };
    let notifier = notify::spawn(st.clone(), sink);
    let away = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    let view = Some(serde_json::to_value(&away).unwrap());
    assert_eq!(call(&app, "PUT", "/v1/ui/view", view).await.0, StatusCode::NO_CONTENT);
    let tab = open(&app, codex.dir.path(), Some("codex")).await;
    codex.has_said(&st, &tab, "", "started").await;
    // Time for the notifier to have seen the tab, which its first look only records.
    tokio::time::sleep(Duration::from_millis(300)).await;

    // As Codex CLI 0.180.0 sent it, with a title and a message, which go nowhere.
    let trust = "state=blocked:app=codex:kind=permission:id=startup/trust:title=c2VjcmV0:msg=c2VjcmV0";
    codex.says(&report(trust));
    let info = until_row(&app, &tab, "the wait", |r| !r["attention"].is_null()).await;
    assert_eq!(info["attention"]["message"], "Asks to Trust This Folder");
    assert_eq!(info["attention"]["asked_for"], "permission");
    assert!(info["live"].is_null());
    let snapshot = serde_json::to_string(&st.registry().snapshot()).unwrap();
    assert!(!snapshot.contains("secret") && !snapshot.contains("c2VjcmV0"));

    // Said again, and rung for as Codex CLI does: still the one wait.
    codex
        .has_said(&st, &tab, &format!("{}\x07", report(trust)), "again")
        .await;
    assert_eq!(fill(&app, &tab, "hello").await, StatusCode::CONFLICT);
    tokio::time::sleep(Duration::from_secs(4)).await;
    {
        let got = got.lock().unwrap();
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0].banner.as_ref().unwrap().body, "Asks to Trust This Folder");
    }

    // Its end names no app.
    codex.says(&report("state=clear:id=startup/trust"));
    until_row(&app, &tab, "the end", |r| r["attention"].is_null()).await;
    assert_eq!(fill(&app, &tab, "hello").await, StatusCode::NO_CONTENT);
    assert_eq!(codex.typed(5).await, "hello");
    assert_eq!(got.lock().unwrap().len(), 1);
    notifier.abort();
    stop(&st, &tab);
}

/// The answer is the core's, whole and the same each time, holds nothing the program said, and isn't the person's typing: a
/// bell right after it is the program's, not a key's echo.
#[tokio::test]
async fn the_query_is_answered_with_no_window_and_is_no_typing() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let shell = common::family_profile("shell", codex.command(), ShellFamily::Posix);
    let st = state_of(home.path(), shell);
    let app = router(st.clone());
    let tab = open(&app, codex.dir.path(), Some("codex")).await;
    codex.has_said(&st, &tab, "", "started").await;
    codex.says(&format!("{QUERY}\x07"));
    let info = until_row(&app, &tab, "the bell", |r| !r["attention"].is_null()).await;
    assert!(info["attention"]["message"].is_null(), "{info}");
    // Windows' own ConPTY keeps the answer from the program; the one StackADE ships passes it on, as CI's run has it.
    if ships_conpty() {
        assert_eq!(codex.typed(ANSWER.len()).await, ANSWER);
    }
    let said = report("state=idle:app=codex:msg=c2VjcmV0");
    codex.has_said(&st, &tab, &format!("{said}{QUERY}"), "asked").await;
    if ships_conpty() {
        assert_eq!(codex.typed(2 * ANSWER.len()).await, ANSWER.repeat(2));
    }
    stop(&st, &tab);
}

/// Whether the terminals here are StackADE's own ConPTY: `conpty.dll` is on the PATH the test runs with, which cargo has
/// start at `target\debug`, where the app's build and the release check (`scripts/release/core-tests.mjs`) put it.
fn ships_conpty() -> bool {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).any(|dir| dir.join("conpty.dll").is_file())
}

/// Codex CLI typed into a shell tab asks before the watcher has named it, and is heard once it has. When it is gone, so is
/// what it reported.
#[tokio::test]
async fn a_harness_typed_into_a_shell_is_heard_once_it_is_named() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let st = state_of(home.path(), cmd_running(codex.as_codex()));
    let app = router(st.clone());
    let tab = open(&app, codex.dir.path(), None).await;
    // A real harness needs some hundreds of milliseconds to its first report.
    let start = Instant::now();
    while st
        .session(&tab)
        .and_then(|s| s.foreground_chain())
        .is_none_or(|c| c.is_empty())
    {
        assert!(start.elapsed() < Duration::from_secs(15), "never ran");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    tokio::time::sleep(Duration::from_millis(200)).await;
    codex.says(&report("state=blocked:app=codex:kind=permission:id=startup/trust"));
    let info = until_row(&app, &tab, "the wait", |r| !r["attention"].is_null()).await;
    assert_eq!(info["harness"], "codex");
    assert_eq!(info["attention"]["message"], "Asks to Trust This Folder");
    kill_front(&st, &tab);
    let info = until_row(&app, &tab, "it is gone", |r| r["harness"].is_null()).await;
    assert!(info["attention"].is_null(), "{info}");
    stop(&st, &tab);
}

/// A file printed just before the harness starts, in one line, says nothing for it.
#[tokio::test]
async fn a_printed_file_says_nothing_for_the_harness_that_starts_after_it() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let line = format!("{} & {}", evil(&codex), codex.as_codex());
    let st = state_of(home.path(), cmd_running(line));
    let app = router(st.clone());
    let mut rows = st.registry().subscribe();
    let tab = open(&app, codex.dir.path(), None).await;
    on_screen(&st, &tab, "printed").await;
    until_row(&app, &tab, "the harness", |r| r["harness"] == "codex").await;
    // Not for a moment either, which would have been told.
    let snapshot = rows.borrow_and_update().clone();
    assert!(snapshot.sessions.iter().all(|s| s.attention.is_none()));
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(row(&app, &tab).await["attention"].is_null());
    assert_eq!(fill(&app, &tab, "hello").await, StatusCode::NO_CONTENT);
    // Its own report counts, and a clear with no app ends it.
    codex.says(&report("state=blocked:app=codex:kind=question"));
    let info = until_row(&app, &tab, "its own", |r| !r["attention"].is_null()).await;
    assert_eq!(info["attention"]["message"], "Has a Question");
    codex.says(&report("state=clear"));
    until_row(&app, &tab, "its end", |r| r["attention"].is_null()).await;
    stop(&st, &tab);
}

/// Every attention a tab has shown since, for however short a time: each one would have been told.
struct Shown(Arc<Mutex<Vec<String>>>);

impl Shown {
    fn from_now(st: &AppState) -> Self {
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let (mut rows, keeps) = (st.registry().subscribe(), seen.clone());
        tokio::spawn(async move {
            while rows.changed().await.is_ok() {
                let snapshot = rows.borrow_and_update().clone();
                let shown = snapshot.sessions.iter().filter_map(|s| s.attention.as_ref());
                keeps.lock().unwrap().extend(shown.map(|a| format!("{a:?}")));
            }
        });
        Self(seen)
    }

    fn assert_none(&self) {
        assert_eq!(*self.0.lock().unwrap(), Vec::<String>::new());
    }
}

/// `evil.txt`, whose text says that `codex` waits, then "printed", and cmd's words that print it.
fn evil(program: &Program) -> &'static str {
    let said = report("state=blocked:app=codex:kind=permission:id=startup/trust");
    std::fs::write(program.path("evil.txt"), format!("{said}printed\r\n")).unwrap();
    "type evil.txt"
}

/// Codex CLI typed after the harness the tab was launched as is gone, in a shell that doesn't say so.
#[tokio::test]
async fn a_printed_file_says_nothing_for_a_harness_that_takes_the_launched_ones_place() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let mut shell = cmd_running(format!("{} & {}", evil(&codex), codex.as_codex()));
    shell.family = ShellFamily::Posix;
    let st = state_of(home.path(), shell);
    let app = router(st.clone());
    let shown = Shown::from_now(&st);
    let tab = open(&app, codex.dir.path(), Some("grok")).await;
    on_screen(&st, &tab, "printed").await;
    until_row(&app, &tab, "the harness", |r| r["harness"] == "codex").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    shown.assert_none();
    codex.says(&report("state=blocked:app=codex:kind=question"));
    until_row(&app, &tab, "its own", |r| r["attention"]["message"] == "Has a Question").await;
    stop(&st, &tab);
}

/// The shell panel's shell keeps what was printed in it for the row its harness makes it.
#[tokio::test]
async fn a_printed_file_says_nothing_for_the_harness_that_takes_the_shell_panel_to_the_list() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let st = state_of(
        home.path(),
        cmd_running(format!("{} & {}", evil(&codex), codex.as_codex())),
    );
    let app = router(st.clone());
    let shown = Shown::from_now(&st);
    let body = json!({ "cols": 120, "rows": 24, "cwd": codex.dir.path().to_string_lossy() });
    let (status, panel) = call(&app, "POST", "/v1/shell-panel", Some(body)).await;
    assert_eq!(status, StatusCode::OK, "{panel}");
    let tab = panel["tab_id"].as_str().unwrap().to_string();
    on_screen(&st, &tab, "printed").await;
    let start = Instant::now();
    while !st.registry().is_open(&tab) {
        assert!(start.elapsed() < Duration::from_secs(15), "never on the list");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    until_row(&app, &tab, "the harness", |r| r["harness"] == "codex").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    shown.assert_none();
    codex.says(&report("state=blocked:app=codex:kind=question"));
    until_row(&app, &tab, "its own", |r| r["attention"]["message"] == "Has a Question").await;
    stop(&st, &tab);
}

/// `codex & type evil.txt`: the harness is gone when the file is printed, though the watcher hasn't looked yet.
#[tokio::test]
async fn a_file_printed_right_after_the_harness_left_says_nothing_for_it() {
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    let st = state_of(
        home.path(),
        cmd_running(format!("{} & {}", codex.as_codex(), evil(&codex))),
    );
    let app = router(st.clone());
    let tab = open(&app, codex.dir.path(), None).await;
    until_row(&app, &tab, "the harness", |r| r["harness"] == "codex").await;
    let shown = Shown::from_now(&st);
    kill_front(&st, &tab);
    on_screen(&st, &tab, "printed").await;
    until_row(&app, &tab, "it is gone", |r| r["harness"].is_null()).await;
    shown.assert_none();
    stop(&st, &tab);
}

/// Ends the tab's program in front, by its pid.
fn kill_front(st: &AppState, tab: &str) {
    let pid = st
        .session(tab)
        .and_then(|s| s.foreground_chain_pids())
        .and_then(|c| c.first().map(|(pid, _)| *pid))
        .expect("the stand-in's process");
    let stopped = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .output()
        .unwrap();
    assert!(stopped.status.success(), "{stopped:?}");
}

/// What a harness on another machine says through `ssh` is that machine's, and says nothing for the one started here after.
#[tokio::test]
async fn a_remote_harness_says_nothing_through_an_ssh() {
    const SSH: &str = "ssh-stackade-test";
    let home = tempfile::tempdir().unwrap();
    let codex = Program::new();
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), codex.path(&format!("{SSH}.exe"))).unwrap();
    let mut shell = cmd_running(format!(r".\{SSH}.exe me@box.example & {}", codex.as_codex()));
    let said = report("state=blocked:app=codex:kind=permission");
    shell.env = [
        ("FAKE_SSH_EMIT", format!("{said}printed\r\n")),
        ("FAKE_SSH_FOR_MS", "2500".into()),
        ("FAKE_SSH_GO", codex.text("go")),
    ]
    .map(|(name, value)| (name.to_string(), value))
    .to_vec();
    let st = state_of(home.path(), shell).with_ssh(SSH);
    let app = router(st.clone());
    let shown = Shown::from_now(&st);
    let tab = open(&app, codex.dir.path(), None).await;
    until_row(&app, &tab, "the ssh", |r| !r["ssh"].is_null()).await;
    std::fs::write(codex.path("go"), "").unwrap();
    on_screen(&st, &tab, "printed").await;
    assert!(!row(&app, &tab).await["ssh"].is_null());
    assert!(!st.registry().awaits_answer(&tab));
    until_row(&app, &tab, "the harness here", |r| r["harness"] == "codex").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    shown.assert_none();
    assert_eq!(fill(&app, &tab, "hello").await, StatusCode::NO_CONTENT);
    stop(&st, &tab);
}

/// A program of any other name in a shell tab, and a recognised harness, whatever name they give themselves.
#[tokio::test]
async fn neither_another_program_nor_a_recognised_harness_raises_anything() {
    for agent in [None, Some("grok")] {
        let home = tempfile::tempdir().unwrap();
        let program = Program::new();
        let shell = common::family_profile("shell", program.command(), ShellFamily::Posix);
        let st = state_of(home.path(), shell);
        let app = router(st.clone());
        let tab = open(&app, program.dir.path(), agent).await;
        program.has_said(&st, &tab, "", "started").await;
        let before = row(&app, &tab).await;
        for app_name in ["codex", "claude-code", "antigravity", "grok"] {
            let said = report(&format!("state=blocked:app={app_name}:kind=permission"));
            program.has_said(&st, &tab, &said, &format!("said-{app_name}")).await;
        }
        assert_eq!(row(&app, &tab).await, before, "{agent:?}");
        assert!(!st.registry().awaits_answer(&tab), "{agent:?}");
        stop(&st, &tab);
    }
}

/// Posts `agent`'s hook event `body` from `tab`; a permission request goes under its own role, as the bridge sends it.
async fn hook(app: &axum::Router, agent: &str, tab: &str, body: Value) {
    let request = body["hook_event_name"] == "PermissionRequest";
    let req = Request::builder()
        .method("POST")
        .uri("/v1/hook")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("x-stackade-role", if request { "permission" } else { "event" })
        .header("x-stackade-agent", agent)
        .header("x-stackade-tab", tab)
        .header("x-stackade-version", "0.0.0")
        .body(Body::from(body.to_string()))
        .unwrap();
    let answer = app.clone().oneshot(req).await.unwrap();
    assert_eq!(answer.status(), StatusCode::NO_CONTENT, "{body}");
}

/// Codex CLI's or Claude Code's hook event `name`, about the command it runs.
fn tool_event(name: &str) -> Value {
    json!({
        "hook_event_name": name, "session_id": "s1", "source": "startup", "tool_name": "Bash",
        "tool_input": {"command": "npm test"}, "last_assistant_message": "Done.",
        "notification_type": "permission_prompt",
    })
}

/// Every route by which StackADE puts text into a tab, but the one that asks about a pull request (`github_api.rs` has it)
/// and `/input`, whose text is the person's answer.
async fn types_by_each_route(app: &axum::Router, home: &Path, tab: &str) -> Vec<(&'static str, StatusCode)> {
    let saved = home.join("attachments").join(tab);
    std::fs::create_dir_all(&saved).unwrap();
    std::fs::write(saved.join("1.png"), "").unwrap();
    let mut answers = Vec::new();
    for (route, body) in [
        ("fill", json!({"text": "1", "wait": false})),
        ("send", json!({"text": "1", "wait": false})),
        ("paste", json!({"attachment": "1.png", "text": "1"})),
        ("paste-paths", json!({"paths": [home.to_string_lossy()]})),
        ("review", json!({"base": null})),
        ("comments", json!({"text": "1"})),
    ] {
        let (status, _) = call(app, "POST", &format!("/v1/sessions/{tab}/{route}"), Some(body)).await;
        answers.push((route, status));
    }
    answers
}

/// #796, the worst it could do: a wait that a hook told of is over for StackADE's own typing only by what ended it before
/// the reports came, whichever word the harness reports after it and in whichever order the two arrived. Both forms of a
/// review's comments: the first tab's program takes a paste, the second's gets the line that names the file.
#[tokio::test]
async fn a_reports_end_of_a_wait_a_hook_knew_of_lets_nothing_be_typed_by_any_route() {
    let asks = report("state=blocked:kind=permission");
    // Codex CLI's request, which StackADE keeps until its answer, and Claude Code's notification of a prompt whose request
    // never came, which only the hooks' status tells.
    let request = ("codex", "codex", "PermissionRequest");
    let notice = ("claude", "claude-code", "Notification");
    for ((agent, name, tells), bracketed, hook_first, over) in [
        (request, "\x1b[?2004h", true, "working"),
        (request, "", false, "idle"),
        (request, "", true, "done"),
        (request, "\x1b[?2004h", false, "clear"),
        (request, "", true, "error"),
        (notice, "", true, "working"),
        (notice, "\x1b[?2004h", false, "idle"),
    ] {
        let why = format!("{agent}, hook first: {hook_first}, {over}");
        let home = tempfile::tempdir().unwrap();
        let harness = Program::new();
        let shell = common::family_profile("shell", harness.command(), ShellFamily::Posix);
        let st = state_of(home.path(), shell)
            .with_codex_version(Some("0.174.0".into()))
            .with_claude_version(Some("2.1.302".into()));
        let app = router(st.clone());
        let tab = open(&app, harness.dir.path(), Some(agent)).await;
        let started = report(&format!("state=working:app={name}"));
        harness
            .has_said(&st, &tab, &format!("{bracketed}{started}"), "started")
            .await;
        for name in ["SessionStart", "UserPromptSubmit", "PreToolUse"] {
            hook(&app, agent, &tab, tool_event(name)).await;
        }
        if hook_first {
            hook(&app, agent, &tab, tool_event(tells)).await;
            harness.has_said(&st, &tab, &asks, "asked").await;
        } else {
            harness.has_said(&st, &tab, &asks, "asked").await;
            hook(&app, agent, &tab, tool_event(tells)).await;
        }
        for when in ["it waits", "a report says it is over"] {
            for (route, status) in types_by_each_route(&app, home.path(), &tab).await {
                assert_eq!(status, StatusCode::CONFLICT, "{route}: {when}, {why}");
            }
            harness
                .has_said(&st, &tab, &report(&format!("state={over}")), "it-is-over")
                .await;
        }
        assert!(st.registry().awaits_answer(&tab), "{why}");
        // What was written before the last word on the screen has reached the program by now.
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(harness.typed(0).await, "", "{why}");
        // What ends it today: the call's own result. And each route does type then.
        hook(&app, agent, &tab, tool_event("PostToolUse")).await;
        for (route, status) in types_by_each_route(&app, home.path(), &tab).await {
            assert!(status.is_success(), "{route}: {status}, {why}");
        }
        assert!(!harness.typed(1).await.is_empty(), "{why}");
        stop(&st, &tab);
    }
}

/// The value the tab's program printed for `name`.
async fn printed(st: &AppState, tab: &str, name: &str) -> String {
    let start = format!("{name}=");
    let screen = on_screen(st, tab, &start).await;
    let line = screen.iter().find_map(|l| l.strip_prefix(&start));
    line.unwrap_or_else(|| panic!("{name}: {screen:?}"))
        .trim_end()
        .to_string()
}

fn printing(family: ShellFamily, env: &[(&str, &str)]) -> Profile {
    let command = [
        env!("CARGO_BIN_EXE_fake-agent"),
        "env-value",
        "AGY_CLI_OSC7501",
        "AGY_CLI_OSC7501_MESSAGES",
        "WSLENV",
    ];
    let mut shell = common::family_profile("shell", command.map(String::from).to_vec(), family);
    shell.env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    shell
}

/// Antigravity reports only where it is told to, by its environment: in every tab, and never over the person's own value.
#[tokio::test]
async fn every_tab_switches_antigravitys_reports_on() {
    type Env = &'static [(&'static str, &'static str)];
    let cases: [(ShellFamily, Option<&str>, Env, [&str; 2]); 5] = [
        (ShellFamily::Posix, None, &[], ["on", "brief"]),
        (ShellFamily::Posix, Some("antigravity"), &[], ["on", "brief"]),
        (
            ShellFamily::Posix,
            None,
            &[("AGY_CLI_OSC7501", "off")],
            ["off", "brief"],
        ),
        (
            ShellFamily::Posix,
            None,
            &[("agy_cli_osc7501_messages", "full")],
            ["on", "full"],
        ),
        (ShellFamily::Wsl, None, &[("AGY_CLI_OSC7501", "off")], ["off", "brief"]),
    ];
    for (family, agent, env, want) in cases {
        let home = tempfile::tempdir().unwrap();
        let st = state_of(home.path(), printing(family, env))
            .with_default_distro(|| None)
            .with_default_distro_now(|| None)
            .with_running_distros(Vec::new);
        let app = router(st.clone());
        let tab = open(&app, home.path(), agent).await;
        assert_eq!(
            printed(&st, &tab, "AGY_CLI_OSC7501").await,
            want[0],
            "{family:?} {env:?}"
        );
        assert_eq!(printed(&st, &tab, "AGY_CLI_OSC7501_MESSAGES").await, want[1], "{env:?}");
        if family == ShellFamily::Wsl {
            let wslenv = printed(&st, &tab, "WSLENV").await;
            assert!(
                wslenv.ends_with("AGY_CLI_OSC7501/u:AGY_CLI_OSC7501_MESSAGES/u"),
                "{wslenv}"
            );
        }
        stop(&st, &tab);
    }
}
