//! Administrator sessions through the local API: how they start and come back, what the token-guarded routes refuse
//! for them, and the trusted door the window uses instead. Rows that must already be elevated run on the local pty,
//! marked elevated (`spawn_marked_elevated_for_tests`); the real helper is covered in `crates/host/tests`.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures_util::SinkExt;
use stackade_core::hooks::holds::{Hold, Outcome};
use stackade_core::pty::elevated::ElevatedError;
use stackade_core::pty::{Session, SpawnSpec};
use stackade_core::registry::Relaunch;
use stackade_core::server::{AppState, CoreConfig, ElevatedSpawner, router, start};
use stackade_protocol::api::{Profile, ShellFamily};
use stackade_protocol::hook::{PermissionBehavior, PermissionDecision, PermissionScope};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use tokio::sync::oneshot::Receiver;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5561;
const ORIGIN: &str = "http://tauri.localhost";

const API_WRITE: &str = "This terminal runs as administrator, so it takes input only from StackADE's own window.";
const ALWAYS: &str =
    "A terminal running as administrator can't keep an always-allow rule from StackADE. Allow this once instead.";
const START_CREATE: &str = "Only StackADE's own window can start a terminal as administrator.";
const START_AGAIN: &str = "This terminal runs as administrator, so only StackADE's own window can start it.";
const PAUSE: &str = "Pause isn't available for a terminal running as administrator.";
const NOT_ELEVATED: &str = "Not an administrator terminal.";
const NO_PLAN: &str =
    "StackADE's window didn't say what the Resume bar showed, so nothing was started. Check the bar and try again.";

fn profile(id: &str, mode: &str) -> Profile {
    Profile {
        id: id.into(),
        name: id.into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), mode.into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn spec(mode: &str) -> SpawnSpec {
    SpawnSpec {
        argv: vec![env!("CARGO_BIN_EXE_fake-agent").into(), mode.into()],
        cwd: None,
        env: Vec::new(),
        env_remove: Vec::new(),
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

fn state_in(home: &Path) -> AppState {
    common::tie_children_to_test();
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![
            profile("sleeper", "sleep"),
            profile("echoer", "echo"),
            profile("printer", "print"),
        ],
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_agent_path(|_| None)
}

/// An elevated spawner that runs the session on the local pty, marked elevated, and counts its calls.
fn marked_spawner(calls: Arc<AtomicUsize>) -> ElevatedSpawner {
    Arc::new(move |id, spec| {
        calls.fetch_add(1, Ordering::SeqCst);
        Session::spawn_marked_elevated_for_tests(id, spec)
    })
}

/// An elevated spawner that fails with `error`.
fn failing_spawner(error: fn() -> ElevatedError) -> ElevatedSpawner {
    Arc::new(move |_, _| Err(anyhow::Error::new(error())))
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

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn rows(app: &axum::Router) -> Vec<serde_json::Value> {
    let (status, body) = send(app, api("GET", "/v1/sessions", None)).await;
    assert_eq!(status, StatusCode::OK);
    serde_json::from_str::<serde_json::Value>(&body).unwrap()["sessions"]
        .as_array()
        .unwrap()
        .clone()
}

/// The window's door: a create request from JSON.
async fn trusted_create(
    st: &AppState,
    body: serde_json::Value,
) -> Result<stackade_protocol::api::CreateSessionResponse, String> {
    let req = serde_json::from_value(body).unwrap();
    st.trusted_for_tests().create(req).await
}

fn create_body(profile_id: &str) -> serde_json::Value {
    serde_json::json!({ "cols": 80, "rows": 24, "profile_id": profile_id, "elevated": true })
}

/// #699: an administrator terminal is recorded nowhere, as no terminal is.
#[cfg(windows)]
#[tokio::test]
async fn an_administrator_terminal_writes_no_recording() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_elevated_spawner(marked_spawner(Default::default()));
    let tab = trusted_create(&st, create_body("sleeper")).await.unwrap().tab_id;
    let session = st.session(&tab).unwrap();
    assert!(session.is_elevated());
    assert!(!home.path().join("history").join("recordings").exists());
    session.force_kill();
}

#[cfg(windows)]
const OLD_CODEX_ADMIN: &str = "Codex 0.162.9 can't run as administrator. StackADE needs Codex 0.163.0 or newer to keep an administrator Codex apart from your other Codex sessions. Update Codex, then try again.";
#[cfg(windows)]
const UNREADABLE_CODEX_ADMIN: &str =
    "StackADE couldn't read this Codex's version, so it can't start it as administrator.";

/// Never starts the real Codex; counts starts and substitutes the test child.
#[cfg(windows)]
fn codex_spawner(calls: Arc<AtomicUsize>) -> ElevatedSpawner {
    Arc::new(move |id, mut run| {
        calls.fetch_add(1, Ordering::SeqCst);
        run.argv = spec("sleep").argv;
        Session::spawn_marked_elevated_for_tests(id, run)
    })
}

#[cfg(windows)]
async fn trusted_codex_create(version: Option<&str>, refusal: Option<&str>) {
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_codex_version(version.map(str::to_string))
        .with_agent_check(|_| true)
        .with_elevated_spawner(codex_spawner(calls.clone()));
    let app = router(st.clone());
    let mut body = create_body("sleeper");
    body["agent"] = serde_json::json!("codex");
    let result = trusted_create(&st, body).await;
    if let Some(reason) = refusal {
        assert_eq!(result.unwrap_err(), reason);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert_eq!(st.live_session_count(), 0);
        assert!(rows(&app).await.is_empty());
    } else {
        let tab = result.unwrap().tab_id;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(st.session(&tab).unwrap().is_elevated());
        st.remove_session(&tab).unwrap().force_kill();
    }
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_codex_refuses_an_old_version_without_starting() {
    trusted_codex_create(Some("0.162.9"), Some(OLD_CODEX_ADMIN)).await;
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_codex_refuses_an_unreadable_version_without_starting() {
    for version in [None, Some("garbage")] {
        trusted_codex_create(version, Some(UNREADABLE_CODEX_ADMIN)).await;
    }
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_codex_starts_at_the_no_daemon_version_or_newer() {
    for version in ["0.163.0", "0.170.2"] {
        trusted_codex_create(Some(version), None).await;
    }
}

/// The lead's ruling on #526: an own agent whose program is Codex's is held to what holds a tab of Codex, so as
/// administrator it needs a Codex that takes `--no-daemon` too (slice 6a decision 14), and gets the flag when it does.
#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_codex_own_agent_is_held_to_codexs_version() {
    for (version, refusal) in [
        (Some("0.162.9"), Some(OLD_CODEX_ADMIN)),
        (None, Some(UNREADABLE_CODEX_ADMIN)),
        (Some("0.163.0"), None),
    ] {
        let home = tempfile::tempdir().unwrap();
        let own = serde_json::json!({
            "id": "my-codex", "name": "My Codex", "cli": "My Codex", "mark": "generic",
            "commands": ["codex"], "prompt": {"style": "none"}, "continue": ["resume", "--last"],
            "modes": {"manual": []},
        });
        std::fs::write(
            home.path().join("agents.json"),
            serde_json::json!({"version": 1, "agents": [own]}).to_string(),
        )
        .unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let argv = Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = argv.clone();
        let counted = calls.clone();
        let st = state_in(home.path())
            .with_codex_version(version.map(str::to_string))
            .with_agent_check(|_| true)
            .with_agent_path(|command| (command == "codex").then(|| r"C:\tools\codex.exe".into()))
            .with_elevated_spawner(Arc::new(move |id, mut run: SpawnSpec| {
                counted.fetch_add(1, Ordering::SeqCst);
                *seen.lock().unwrap() = std::mem::replace(&mut run.argv, spec("sleep").argv);
                Session::spawn_marked_elevated_for_tests(id, run)
            }));
        let mut body = create_body("sleeper");
        body["agent"] = serde_json::json!("my-codex");
        let result = trusted_create(&st, body).await;
        match refusal {
            Some(reason) => {
                assert_eq!(result.unwrap_err(), reason, "{version:?}");
                assert_eq!(calls.load(Ordering::SeqCst), 0);
                assert_eq!(st.live_session_count(), 0);
            }
            None => {
                let tab = result.unwrap().tab_id;
                assert_eq!(calls.load(Ordering::SeqCst), 1);
                let argv = argv.lock().unwrap().join(" ");
                assert!(argv.contains("codex --no-daemon"), "{argv}");
                st.remove_session(&tab).unwrap().force_kill();
            }
        }
    }
}

/// A script in `dir` that prints Codex's version line for `version`, and nothing else. StackADE only asks it `--version`.
#[cfg(windows)]
fn codex_stand_in(dir: &Path, file: &str, version: &str) -> std::path::PathBuf {
    let script = dir.join(file);
    std::fs::write(&script, format!("@echo off\r\necho codex-cli {version}\r\n")).unwrap();
    script
}

/// Writes the own agent "my-codex", whose command is `command`, to the StackADE home's `agents.json`.
#[cfg(windows)]
fn write_own_codex(home: &Path, command: &str) {
    let own = serde_json::json!({
        "id": "my-codex", "name": "My Codex", "cli": "My Codex", "mark": "generic",
        "commands": [command], "prompt": {"style": "none"}, "continue": ["resume", "--last"],
        "modes": {"manual": []},
    });
    std::fs::write(
        home.join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
}

/// An elevated spawner that starts the test child in place of what it is given, and keeps that argv in `seen`.
#[cfg(windows)]
fn argv_spawner(seen: Arc<std::sync::Mutex<Vec<String>>>) -> ElevatedSpawner {
    Arc::new(move |id, mut run: SpawnSpec| {
        *seen.lock().unwrap() = std::mem::replace(&mut run.argv, spec("sleep").argv);
        Session::spawn_marked_elevated_for_tests(id, run)
    })
}

/// The stand-in of the WSL test below; the agent-path seam is a plain `fn`, so it reads this.
#[cfg(windows)]
static WSL_CODEX: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Review round 2 on #526: in a WSL profile no file is searched for, so Codex's version is the Windows Codex's, for a tab
/// of Codex and for an own agent whose program is Codex's alike. Both get `--no-daemon`, so neither's hooks run in a
/// daemon that carries another tab's id, and both start as administrator. The version isn't pinned: a pin answers without
/// a file, which hid this.
#[cfg(windows)]
#[tokio::test]
async fn in_wsl_codex_and_its_own_agent_get_no_daemon_and_start_as_administrator() {
    common::tie_children_to_test();
    let scripts = tempfile::tempdir().unwrap();
    WSL_CODEX
        .set(codex_stand_in(scripts.path(), "codex-stackade-test.cmd", "0.163.0"))
        .unwrap();
    let home = tempfile::tempdir().unwrap();
    write_own_codex(home.path(), "codex");
    // `-d` names the distro, so nothing asks WSL for the default one. The command only prints its arguments.
    let mut wsl = profile("wsl", "print");
    wsl.command.extend(["-d".to_string(), "Ubuntu".to_string()]);
    wsl.family = ShellFamily::Wsl;
    let argv = Arc::new(std::sync::Mutex::new(Vec::new()));
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![wsl],
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_agent_check(|_| true)
    .with_agent_path(|command| (command == "codex").then(|| WSL_CODEX.get().cloned()).flatten())
    .with_running_distros(Vec::new)
    .with_elevated_spawner(argv_spawner(argv.clone()));
    let app = router(st.clone());
    for agent in ["codex", "my-codex"] {
        let mut body = create_body("wsl");
        body["agent"] = serde_json::json!(agent);
        let tab = trusted_create(&st, body.clone())
            .await
            .unwrap_or_else(|reason| panic!("{agent}: {reason}"))
            .tab_id;
        st.remove_session(&tab).unwrap().force_kill();
        let elevated = argv.lock().unwrap().join(" ");
        assert!(elevated.contains("codex --no-daemon"), "{agent}: {elevated}");

        body["elevated"] = serde_json::json!(false);
        let (status, text) = send(&app, api("POST", "/v1/sessions", Some(body))).await;
        assert_eq!(status, StatusCode::OK, "{agent}: {text}");
        let created: serde_json::Value = serde_json::from_str(&text).unwrap();
        let session = st.session(created["tab_id"].as_str().unwrap()).unwrap();
        wait_for_screen(&session, "codex --no-daemon").await;
        session.force_kill();
    }
}

/// The two stand-ins of the test below, `(Codex's, the own agent's)`.
#[cfg(windows)]
static TWO_CODEXES: std::sync::OnceLock<(std::path::PathBuf, std::path::PathBuf)> = std::sync::OnceLock::new();

/// Review round 2 on #526: an own agent whose program is a Codex of its own is judged by that file's version, never by
/// the version of the Codex a tab of Codex runs. The stand-ins' versions are read from the files, not pinned.
#[cfg(windows)]
#[tokio::test]
async fn a_codex_own_agent_goes_by_the_version_of_its_own_file() {
    let scripts = tempfile::tempdir().unwrap();
    let plain = scripts.path().join("codex-stackade-test.cmd");
    let own = scripts.path().join("codex-own-stackade-test.cmd");
    TWO_CODEXES.set((plain, own)).unwrap();
    for (plain, own, refusal) in [
        ("0.162.9", "0.163.0", None),
        ("0.163.0", "0.162.9", Some(OLD_CODEX_ADMIN)),
    ] {
        codex_stand_in(scripts.path(), "codex-stackade-test.cmd", plain);
        codex_stand_in(scripts.path(), "codex-own-stackade-test.cmd", own);
        let home = tempfile::tempdir().unwrap();
        write_own_codex(home.path(), "codex-own");
        let argv = Arc::new(std::sync::Mutex::new(Vec::new()));
        let st = state_in(home.path())
            .with_agent_check(|_| true)
            .with_agent_path(|command| {
                let (plain, own) = TWO_CODEXES.get()?;
                match command {
                    "codex" => Some(plain.clone()),
                    "codex-own" => Some(own.clone()),
                    _ => None,
                }
            })
            .with_elevated_spawner(argv_spawner(argv.clone()));
        let mut body = create_body("sleeper");
        body["agent"] = serde_json::json!("my-codex");
        let result = trusted_create(&st, body).await;
        match refusal {
            Some(reason) => {
                assert_eq!(result.unwrap_err(), reason);
                assert_eq!(st.live_session_count(), 0);
            }
            None => {
                let tab = result.unwrap().tab_id;
                st.remove_session(&tab).unwrap().force_kill();
                let argv = argv.lock().unwrap().join(" ");
                assert!(argv.contains("codex-own --no-daemon"), "{argv}");
            }
        }
    }
}

#[cfg(windows)]
async fn trusted_codex_start_again(action: &str) {
    use stackade_protocol::api::{RestartRequest, SessionMode};
    for (version, reason) in [(Some("0.162.9"), OLD_CODEX_ADMIN), (None, UNREADABLE_CODEX_ADMIN)] {
        let home = tempfile::tempdir().unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let st = state_in(home.path())
            .with_codex_version(version.map(str::to_string))
            .with_agent_check(|_| true)
            .with_elevated_spawner(codex_spawner(calls.clone()));
        st.registry().reserve(
            "tc",
            Relaunch {
                profile_id: "sleeper".into(),
                agent: Some("codex".into()),
                cwd: String::new(),
                mode: Some(SessionMode::Manual),
                name: "Codex".into(),
                preset: None,
                elevated: true,
            },
        );
        let session = Session::spawn_marked_elevated_for_tests("tc".into(), spec("sleep")).unwrap();
        st.insert_session(session.clone());
        let trusted = st.trusted_for_tests();
        if action == "restart" {
            let restart = serde_json::from_value::<RestartRequest>(
                serde_json::json!({ "mode": "bypass", "cols": 80, "rows": 24 }),
            )
            .unwrap();
            assert_eq!(trusted.restart("tc", restart).await.unwrap_err(), reason);
            assert!(Arc::ptr_eq(&st.session("tc").unwrap(), &session));
            assert_eq!(st.registry().row("tc").unwrap().mode, Some(SessionMode::Manual));
            st.remove_session("tc").unwrap().force_kill();
        } else {
            st.remove_session("tc").unwrap().force_kill();
            st.registry()
                .mark_exited("tc", st.registry().generation("tc").unwrap(), 0);
            if action == "resume" {
                // The plan a bar showed while Codex could still run: the version's refusal comes before the comparison.
                let shown = serde_json::from_value(serde_json::json!({
                    "start": { "kind": "harness", "harness": "codex", "command": "codex", "form": "continue_last" },
                }))
                .unwrap();
                assert_eq!(
                    trusted.resume("tc", 80, 24, Some(shown), None).await.unwrap_err(),
                    reason
                );
                assert!(matches!(
                    st.registry().row("tc").unwrap().state,
                    stackade_protocol::api::SessionState::Exited { .. }
                ));
            } else {
                st.registry().close("tc");
                assert_eq!(trusted.reopen(Some("tc".into()), None).await.unwrap_err(), reason);
                assert!(st.registry().peek_closed(Some("tc")).is_some());
            }
            assert_eq!(st.live_session_count(), 0);
        }
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_elevated_codex_restart_refuses_before_changing_the_row() {
    trusted_codex_start_again("restart").await;
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_elevated_codex_resume_refuses_before_changing_the_row() {
    trusted_codex_start_again("resume").await;
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_elevated_codex_reopen_refuses_before_changing_the_row() {
    trusted_codex_start_again("reopen").await;
}

/// A Running elevated row with a (locally run, marked) session behind it.
fn elevated_row(st: &AppState, tab: &str, mode: &str) -> Arc<Session> {
    st.registry().reserve(
        tab,
        Relaunch {
            profile_id: "sleeper".into(),
            agent: None,
            cwd: String::new(),
            mode: None,
            name: tab.into(),
            preset: None,
            elevated: true,
        },
    );
    let session = Session::spawn_marked_elevated_for_tests(tab.into(), spec(mode)).unwrap();
    st.insert_session(session.clone());
    session
}

/// A Running ordinary row with a session behind it.
fn plain_row(st: &AppState, tab: &str, mode: &str) -> Arc<Session> {
    st.registry().reserve(
        tab,
        Relaunch {
            profile_id: "sleeper".into(),
            agent: None,
            cwd: String::new(),
            mode: None,
            name: tab.into(),
            preset: None,
            elevated: false,
        },
    );
    let session = Session::spawn(tab.into(), spec(mode)).unwrap();
    st.insert_session(session.clone());
    session
}

fn screen(session: &Session) -> String {
    session.peek(24).join("\n")
}

async fn wait_for_screen(session: &Session, needle: &str) {
    let start = Instant::now();
    while !screen(session).contains(needle) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{needle:?} never showed; screen: {:?}",
            screen(session)
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

// -- create --

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_declined_says_so() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_elevated_spawner(failing_spawner(|| ElevatedError::Declined));
    let app = router(st.clone());
    let err = trusted_create(&st, create_body("sleeper")).await.unwrap_err();
    assert_eq!(err, "Administrator rights were declined. Nothing was started.");
    // Nothing was started: no row, no session.
    assert!(rows(&app).await.is_empty());
    assert_eq!(st.live_session_count(), 0);
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_other_failures_say_their_copy() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_elevated_spawner(failing_spawner(|| ElevatedError::Missing));
    let err = trusted_create(&st, create_body("sleeper")).await.unwrap_err();
    assert_eq!(
        err,
        "The administrator helper (stackade-host) is missing next to StackADE. Reinstall StackADE."
    );
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_starts_through_the_elevated_spawner_and_marks_the_row() {
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path()).with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    let tab = trusted_create(&st, create_body("sleeper")).await.unwrap().tab_id;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(st.session(&tab).unwrap().is_elevated());
    let listed = rows(&app).await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["elevated"], true);
    st.remove_session(&tab).unwrap().force_kill();
}

/// Decision 5: elevation is never remembered, so an elevated start (whose agent mode is forced to Manual) leaves the
/// folder's launcher memory as it was.
#[cfg(windows)]
#[tokio::test]
async fn trusted_create_elevated_leaves_the_launcher_memory_alone() {
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path()).with_elevated_spawner(marked_spawner(calls.clone()));
    let cwd = home.path().to_string_lossy().to_string();
    let mut body = create_body("sleeper");
    body["cwd"] = serde_json::Value::String(cwd);
    let tab = trusted_create(&st, body).await.unwrap().tab_id;
    let doc = stackade_core::layout::load(home.path());
    assert!(doc.launcher.is_empty(), "{:?}", doc.launcher);
    st.remove_session(&tab).unwrap().force_kill();
}

#[cfg(not(windows))]
#[tokio::test]
async fn create_elevated_off_windows_is_400() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path()));
    let (status, body) = send(&app, api("POST", "/v1/sessions", Some(create_body("sleeper")))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, "Running as administrator is available on Windows only for now.");
}

// -- starting is the window's alone (decision 10) --

/// A Running elevated agent row (Claude, in `mode`) with a marked local session behind it.
fn elevated_agent_row(st: &AppState, tab: &str, mode: stackade_protocol::api::SessionMode) -> Arc<Session> {
    st.registry().reserve(
        tab,
        Relaunch {
            profile_id: "sleeper".into(),
            agent: Some("claude".into()),
            cwd: String::new(),
            mode: Some(mode),
            name: tab.into(),
            preset: None,
            elevated: true,
        },
    );
    let session = Session::spawn_marked_elevated_for_tests(tab.into(), spec("sleep")).unwrap();
    st.insert_session(session.clone());
    session
}

#[cfg(windows)]
#[tokio::test]
async fn api_create_elevated_is_409_and_starts_nothing() {
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path()).with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    let (status, body) = send(&app, api("POST", "/v1/sessions", Some(create_body("sleeper")))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body, START_CREATE);
    // An explicit shell argv is no way round it.
    let mut shell = create_body("sleeper");
    shell["shell"] = serde_json::json!(["cmd.exe"]);
    let (status, body) = send(&app, api("POST", "/v1/sessions", Some(shell))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert!(rows(&app).await.is_empty());
}

#[cfg(windows)]
#[tokio::test]
async fn api_create_cli_task_elevated_is_409() {
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path()).with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st);
    let mut body = create_body("sleeper");
    body["cli_task"] = serde_json::json!({ "agent": "claude", "kind": "sign_in" });
    let (status, text) = send(&app, api("POST", "/v1/sessions", Some(body))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{text}");
    assert_eq!(text, START_CREATE);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn api_restart_and_resume_of_an_elevated_row_are_409() {
    use stackade_protocol::api::SessionMode;
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_agent_check(|_| true);
    let app = router(st.clone());
    let old = elevated_agent_row(&st, "te", SessionMode::Manual);
    let attempts = [
        (
            "restart",
            serde_json::json!({ "mode": "bypass", "cols": 80, "rows": 24 }),
        ),
        ("resume", serde_json::json!({ "cols": 80, "rows": 24 })),
    ];
    for (verb, body) in attempts {
        let (status, text) = send(&app, api("POST", &format!("/v1/sessions/te/{verb}"), Some(body))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{verb}: {text}");
        assert!(text.contains(START_AGAIN), "{verb}: {text}");
    }
    // Refused before anything was touched: the same process still runs, in the same mode.
    assert!(Arc::ptr_eq(&old, &st.session("te").unwrap()));
    assert!(!old.has_exited());
    assert_eq!(rows(&app).await[0]["mode"], "manual");
    st.remove_session("te").unwrap().force_kill();
}

#[tokio::test]
async fn api_reopen_of_a_saved_elevated_row_is_409_and_keeps_it() {
    use stackade_protocol::api::SessionMode;
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_agent_check(|_| true)
        .with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    elevated_agent_row(&st, "te", SessionMode::Manual);
    st.registry().close("te");
    st.remove_session("te").unwrap().force_kill();
    for body in [serde_json::json!({}), serde_json::json!({ "tab_id": "te" })] {
        let (status, text) = send(&app, api("POST", "/v1/sessions/reopen", Some(body))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{text}");
        assert!(text.contains(START_AGAIN), "{text}");
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    // The entry is still there for the window's Reopen.
    assert!(st.registry().peek_closed(Some("te")).is_some());
}

#[cfg(windows)]
#[tokio::test]
async fn trusted_create_of_an_elevated_agent_forces_manual_and_refuses_an_ordinary_request() {
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_agent_check(|_| true)
        .with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    let mut body = create_body("sleeper");
    body["agent"] = serde_json::json!("claude");
    body["mode"] = serde_json::json!("bypass");
    let tab = trusted_create(&st, body).await.unwrap().tab_id;
    let listed = rows(&app).await;
    assert_eq!(listed[0]["mode"], "manual");
    assert_eq!(listed[0]["elevated"], true);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    st.remove_session(&tab).unwrap().force_kill();

    // An ordinary request keeps using the API: the window's door takes none, and a sign-in tab is never elevated.
    let mut plain = create_body("sleeper");
    plain["elevated"] = serde_json::json!(false);
    assert_eq!(trusted_create(&st, plain).await.unwrap_err(), NOT_ELEVATED);
    let mut task = create_body("sleeper");
    task["cli_task"] = serde_json::json!({ "agent": "claude", "kind": "sign_in" });
    assert!(trusted_create(&st, task).await.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn trusted_restart_takes_the_bar_mode_and_refuses_an_ordinary_row() {
    use stackade_protocol::api::{RestartRequest, SessionMode};
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_agent_check(|_| true)
        .with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    elevated_agent_row(&st, "te", SessionMode::Manual);
    // With no mode it is no Restart of the bar's or the row menu's, so it starts nothing (#533, #607).
    let bare = RestartRequest {
        mode: None,
        cols: 80,
        rows: 24,
        terminal_background: None,
    };
    let before = rows(&app).await[0].clone();
    let refused = st
        .trusted_for_tests()
        .restart("te", bare)
        .await
        .map(|started| started.tab_id);
    assert_eq!(refused, Err(NO_PLAN.to_string()));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(rows(&app).await[0], before);
    let bypass = || RestartRequest {
        mode: Some(SessionMode::Bypass),
        cols: 80,
        rows: 24,
        terminal_background: None,
    };
    st.trusted_for_tests().restart("te", bypass()).await.unwrap();
    // The Bypass bar's choice is kept: it is the one path with the confirmation.
    assert_eq!(rows(&app).await[0]["mode"], "bypass");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(st.session("te").unwrap().is_elevated());

    st.registry().reserve(
        "tp",
        Relaunch {
            profile_id: "sleeper".into(),
            agent: Some("claude".into()),
            cwd: String::new(),
            mode: Some(SessionMode::Manual),
            name: "tp".into(),
            preset: None,
            elevated: false,
        },
    );
    let err = st.trusted_for_tests().restart("tp", bypass()).await.unwrap_err();
    assert_eq!(err, NOT_ELEVATED);
    st.remove_session("te").unwrap().force_kill();
}

/// What the Resume bar of `tab` shows: the plan as its route answers it, which the window sends back with the click.
async fn bar_plan(app: &axum::Router, tab: &str) -> stackade_protocol::api::ResumePlan {
    let (status, body) = send(app, api("GET", &format!("/v1/sessions/{tab}/resume-plan"), None)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_str(&body).unwrap()
}

/// #607: a live tab has no Resume plan, a plain shell's and an administrator agent's as any other's
/// (`a_live_tabs_plan_is_one_sentence_and_no_plan` in `launched_harness.rs`). The window's "Check again" says the same of
/// the administrator tab, and the token's stays refused at its door.
#[cfg(windows)]
#[tokio::test]
async fn a_live_plain_or_administrator_tab_has_no_plan() {
    use stackade_protocol::api::SessionMode;
    const LIVE: &str = "This terminal is still running, so resume a conversation from History instead.";
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_agent_check(|_| true);
    let app = router(st.clone());
    elevated_agent_row(&st, "te", SessionMode::Manual);
    plain_row(&st, "tp", "sleep");
    let sentence = serde_json::json!({ "reason": LIVE }).to_string();
    let recheck = |tab: &str| api("POST", &format!("/v1/sessions/{tab}/resume-plan/recheck"), None);
    for tab in ["te", "tp"] {
        let shown = send(&app, api("GET", &format!("/v1/sessions/{tab}/resume-plan"), None)).await;
        assert_eq!(shown, (StatusCode::CONFLICT, sentence.clone()), "{tab}");
    }
    assert_eq!(send(&app, recheck("tp")).await, (StatusCode::CONFLICT, sentence));
    let window = st.trusted_for_tests().recheck("te").await;
    assert_eq!(window, Err(LIVE.to_string()));
    let (status, refused) = send(&app, recheck("te")).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(refused.contains(START_AGAIN), "{refused}");
    for tab in ["te", "tp"] {
        st.remove_session(tab).unwrap().force_kill();
    }
}

/// #443: the window's "Check again" on a stopped administrator tab answers the plan its bar shows, in Manual (PLAN 6j2
/// decision 10), while the token's route refuses the tab at its door. An ordinary tab keeps its one path, the token's
/// route, and a tab that isn't there is "No such terminal."
#[cfg(windows)]
#[tokio::test]
async fn the_windows_recheck_answers_a_stopped_administrator_tabs_plan_and_no_other_tabs() {
    use stackade_protocol::api::{ResumeStart, SessionMode};
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_agent_check(|_| true);
    let app = router(st.clone());
    elevated_agent_row(&st, "te", SessionMode::Bypass);
    plain_row(&st, "tp", "sleep");
    for tab in ["te", "tp"] {
        st.remove_session(tab).unwrap().force_kill();
        st.registry()
            .mark_exited(tab, st.registry().generation(tab).unwrap(), 0);
    }
    let trusted = st.trusted_for_tests();
    let shown = bar_plan(&app, "te").await;
    assert_eq!(trusted.recheck("te").await, Ok(shown.clone()));
    let ResumeStart::Harness { mode, .. } = shown.start else {
        panic!("{shown:?}");
    };
    assert_eq!(mode, Some(SessionMode::Manual));
    let (status, refused) = send(&app, api("POST", "/v1/sessions/te/resume-plan/recheck", None)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert!(refused.contains(START_AGAIN), "{refused}");
    assert_eq!(trusted.recheck("tp").await, Err(NOT_ELEVATED.to_string()));
    assert_eq!(trusted.recheck("nope").await, Err("No such terminal.".to_string()));
}

/// #533, the owner's rulings 37 and 45 on #410: the window's Resume must send the plan its bar showed. Without it the
/// door refuses before anything starts, and the row stays as it was; with it, Resume starts the tab as before.
#[cfg(windows)]
#[tokio::test]
async fn the_windows_resume_starts_nothing_without_the_plan_its_bar_showed() {
    use stackade_protocol::api::{SessionMode, SessionState};
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_agent_check(|_| true)
        .with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    let trusted = st.trusted_for_tests();
    elevated_agent_row(&st, "te", SessionMode::Bypass);
    st.remove_session("te").unwrap().force_kill();
    st.registry()
        .mark_exited("te", st.registry().generation("te").unwrap(), 0);

    let refused = trusted
        .resume("te", 80, 24, None, None)
        .await
        .map(|started| started.tab_id);
    assert_eq!(refused, Err(NO_PLAN.to_string()));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(st.live_session_count(), 0);
    let row = st.registry().row("te").unwrap();
    assert!(matches!(row.state, SessionState::Exited { .. }), "{:?}", row.state);
    assert_eq!(row.mode, Some(SessionMode::Bypass));

    let shown = bar_plan(&app, "te").await;
    trusted.resume("te", 80, 24, Some(shown), None).await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(st.session("te").unwrap().is_elevated());
    st.remove_session("te").unwrap().force_kill();
}

/// #533, the owner's ruling 37 on #410: only the window's doors need the bar's plan. The token's routes start a tab
/// that doesn't run as administrator without it, a Restart that names no mode either included.
#[tokio::test]
async fn the_token_routes_resume_and_restart_without_the_plan_a_bar_showed() {
    use stackade_protocol::api::SessionMode;
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_agent_check(|_| true);
    let app = router(st.clone());
    st.registry().reserve(
        "tp",
        Relaunch {
            profile_id: "sleeper".into(),
            agent: Some("claude".into()),
            cwd: String::new(),
            mode: Some(SessionMode::Manual),
            name: "tp".into(),
            preset: None,
            elevated: false,
        },
    );
    st.registry()
        .mark_exited("tp", st.registry().generation("tp").unwrap(), 0);
    for action in ["resume", "restart"] {
        let size = serde_json::json!({ "cols": 80, "rows": 24 });
        let (status, body) = send(&app, api("POST", &format!("/v1/sessions/tp/{action}"), Some(size))).await;
        assert_eq!(status, StatusCode::OK, "{action}: {body}");
        assert!(st.session("tp").is_some(), "{action} started nothing");
    }
    st.remove_session("tp").unwrap().force_kill();
}

#[cfg(windows)]
#[tokio::test]
async fn resume_and_reopen_start_an_elevated_agent_in_manual_whatever_it_was_saved_in() {
    use stackade_protocol::api::SessionMode;
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_agent_check(|_| true)
        .with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    let trusted = st.trusted_for_tests();

    // Resume: an ended row saved in Bypass.
    elevated_agent_row(&st, "te", SessionMode::Bypass);
    st.remove_session("te").unwrap().force_kill();
    st.registry()
        .mark_exited("te", st.registry().generation("te").unwrap(), 0);
    assert_eq!(rows(&app).await[0]["mode"], "bypass");
    let shown = bar_plan(&app, "te").await;
    trusted.resume("te", 80, 24, Some(shown), None).await.unwrap();
    assert_eq!(rows(&app).await[0]["mode"], "manual");
    st.remove_session("te").unwrap().force_kill();

    // Reopen: a closed row saved in Bypass.
    elevated_agent_row(&st, "tr", SessionMode::Bypass);
    st.registry().close("tr");
    st.remove_session("tr").unwrap().force_kill();
    let reopened = trusted.reopen(Some("tr".into()), None).await.unwrap();
    let listed = rows(&app).await;
    let row = listed.iter().find(|r| r["tab_id"] == reopened.tab_id).unwrap();
    assert_eq!(row["mode"], "manual");
    assert_eq!(row["elevated"], true);
    st.remove_session(&reopened.tab_id).unwrap().force_kill();

    // The window's Reopen takes administrator rows only.
    elevated_row(&st, "tq", "sleep");
    st.registry().close("tq");
    st.remove_session("tq").unwrap().force_kill();
    plain_row(&st, "tp", "sleep");
    st.registry().close("tp");
    st.remove_session("tp").unwrap().force_kill();
    assert_eq!(trusted.reopen(Some("tp".into()), None).await.unwrap_err(), NOT_ELEVATED);
}

/// A recognised harness has no modes, so an administrator start and Reopen of one run its plain command instead of
/// forcing Manual (which it can't take), and Resume starts the tab's shell (#410); a mode the old launcher saved on
/// its tab is dropped.
#[cfg(windows)]
#[tokio::test]
async fn an_elevated_recognised_harness_starts_as_its_plain_command_and_resumes_as_its_shell() {
    use stackade_protocol::api::SessionMode;
    let home = tempfile::tempdir().unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let st = state_in(home.path())
        .with_agent_path(|command| Some(std::path::PathBuf::from(command)))
        .with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(st.clone());
    let trusted = st.trusted_for_tests();
    let mode_of =
        |rows: &[serde_json::Value], tab: &str| rows.iter().find(|r| r["tab_id"] == tab).unwrap()["mode"].clone();

    // Create: the Administrator chip on Cursor.
    let mut body = create_body("printer");
    body["agent"] = serde_json::json!("cursor");
    let tab = trusted_create(&st, body).await.unwrap().tab_id;
    let session = st.session(&tab).unwrap();
    assert!(session.is_elevated());
    wait_for_screen(&session, "-c cursor-agent; printf").await;
    assert!(mode_of(&rows(&app).await, &tab).is_null());
    st.remove_session(&tab).unwrap().force_kill();

    // Resume: an ended administrator Kimi tab the old launcher saved in Manual.
    let saved = |tab: &str, agent: &str| {
        st.registry().reserve(
            tab,
            Relaunch {
                profile_id: "printer".into(),
                agent: Some(agent.into()),
                cwd: String::new(),
                mode: Some(SessionMode::Manual),
                name: tab.into(),
                preset: None,
                elevated: true,
            },
        );
        let session = Session::spawn_marked_elevated_for_tests(tab.into(), spec("sleep")).unwrap();
        st.insert_session(session);
        st.remove_session(tab).unwrap().force_kill();
    };
    saved("tk", "kimi");
    st.registry()
        .mark_exited("tk", st.registry().generation("tk").unwrap(), 0);
    // StackADE keeps no conversation of a recognised harness, so Resume starts the tab's shell, still elevated, and
    // the printer, given no line, prints none.
    let plan = bar_plan(&app, "tk").await;
    assert!(
        matches!(plan.start, stackade_protocol::api::ResumeStart::Shell { .. }),
        "{plan:?}"
    );
    trusted.resume("tk", 80, 24, Some(plan), None).await.unwrap();
    let resumed = st.session("tk").unwrap();
    assert!(resumed.is_elevated());
    let started = Instant::now();
    while !resumed.has_exited() {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the printer never ran to its end"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(!screen(&resumed).contains("-c kimi"), "{:?}", screen(&resumed));
    assert!(mode_of(&rows(&app).await, "tk").is_null());
    st.remove_session("tk").unwrap().force_kill();

    // Reopen: a closed administrator Crush tab saved in Manual.
    saved("tc", "crush");
    st.registry().close("tc");
    let reopened = trusted.reopen(Some("tc".into()), None).await.unwrap().tab_id;
    wait_for_screen(&st.session(&reopened).unwrap(), "-c crush; printf").await;
    assert!(mode_of(&rows(&app).await, &reopened).is_null());
    st.remove_session(&reopened).unwrap().force_kill();
    assert_eq!(calls.load(Ordering::SeqCst), 3);
}

// -- the API's writes --

#[tokio::test]
async fn send_fill_and_attachments_refuse_an_elevated_row() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let session = elevated_row(&st, "te", "echo");
    let attempts = [
        ("/v1/sessions/te/input", serde_json::json!({ "text": "refused-input" })),
        (
            "/v1/sessions/te/fill",
            serde_json::json!({ "text": "refused-fill", "wait": false }),
        ),
        (
            "/v1/sessions/te/send",
            serde_json::json!({ "text": "refused-send", "wait": false }),
        ),
        (
            "/v1/sessions/te/paste",
            serde_json::json!({ "attachment": "1.png", "text": "refused-paste" }),
        ),
        (
            "/v1/sessions/te/paste-paths",
            serde_json::json!({ "paths": [home.path().to_string_lossy()] }),
        ),
    ];
    for (path, body) in attempts {
        let (status, text) = send(&app, api("POST", path, Some(body))).await;
        assert_eq!(status, StatusCode::CONFLICT, "{path}: {text}");
        assert!(text.contains(API_WRITE), "{path}: {text}");
    }
    // Nothing reached the program: the window's own door still works, and shows only its own line.
    st.trusted_for_tests().input("te", b"ok\r".to_vec()).unwrap();
    wait_for_screen(&session, "got:ok").await;
    assert!(!screen(&session).contains("refused"), "screen: {}", screen(&session));
    st.remove_session("te").unwrap().force_kill();
}

/// #719: an administrator tab's keys come through the window's own door and not the socket, and answer a permission
/// request there as in any other tab.
#[tokio::test]
async fn a_key_through_the_windows_door_answers_an_elevated_rows_permission_request() {
    use stackade_protocol::api::LiveState;
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let _session = elevated_row(&st, "te", "echo");
    let asks = || {
        let request = serde_json::json!({"hook_event_name": "PermissionRequest", "tool_name": "Bash"});
        st.registry().question_asked("te", &request);
        st.registry().update_live_event("te", &request, false, |prev| {
            stackade_core::agents::claude::status::fold_event(prev, &request, 1_000)
        });
    };
    let shown = || {
        let live = st.registry().row("te").unwrap().live.unwrap();
        (live.state, live.phrase)
    };
    let trusted = st.trusted_for_tests();
    for key in [&b"\r"[..], b"\x1b", b"1"] {
        asks();
        for no_answer in [&b"\x1b[B"[..], b"\x1b[I"] {
            trusted.input("te", no_answer.to_vec()).unwrap();
            assert_eq!(shown().0, LiveState::NeedsPermission, "{no_answer:?}");
        }
        trusted.input("te", key.to_vec()).unwrap();
        assert_eq!(shown(), (LiveState::Working, "Working".to_string()), "{key:?}");
    }
    asks();
    trusted.input("te", b"\x1b[200~1\x1b[201~".to_vec()).unwrap();
    assert_eq!(shown().0, LiveState::NeedsPermission, "a paste");
    st.remove_session("te").unwrap().force_kill();
}

/// #796 in an administrator tab: a hook and a report of one wait are one in either order, its reported end shows at once, and
/// it opens nothing. No route types there anyway, and a key through the window's own door opens the guard as it did.
#[tokio::test]
async fn an_elevated_rows_report_and_hook_are_one_wait_whose_reported_end_opens_nothing() {
    use stackade_core::pty::{BlockedKind, ReportedState, StatusReport};
    use stackade_protocol::api::{Foreground, LiveState};
    for report_first in [true, false] {
        for (over, says) in [
            (ReportedState::Working, LiveState::Working),
            (ReportedState::Idle, LiveState::Idle),
        ] {
            let why = format!("report first: {report_first}, {over:?}");
            let home = tempfile::tempdir().unwrap();
            let st = state_in(home.path());
            let app = router(st.clone());
            let session = elevated_row(&st, "te", "echo");
            let reg = st.registry();
            let generation = reg.generation("te").unwrap();
            let claude = Foreground {
                program: "claude".into(),
                command_line: None,
                agent: Some("claude".into()),
            };
            reg.set_foreground("te", generation, Some(claude));
            let reports = |state, kind| {
                let app = Some("claude-code".into());
                let report = StatusReport {
                    state,
                    kind,
                    id: None,
                    app,
                };
                reg.status_reported("te", generation, report);
            };
            let hook = |name: &str| {
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let at = now.unwrap().as_millis() as u64;
                let body = serde_json::json!({"hook_event_name": name, "tool_name": "Bash", "tool_input": {"command": "npm test"}});
                if name == "PermissionRequest" {
                    reg.question_asked("te", &body);
                }
                reg.update_live_event("te", &body, name == "UserPromptSubmit", |prev| {
                    stackade_core::agents::claude::status::fold_event(prev, &body, at)
                });
            };
            reports(ReportedState::Working, None);
            hook("UserPromptSubmit");
            let told = [
                &|| reports(ReportedState::Blocked, Some(BlockedKind::Permission)) as (),
                &|| hook("PermissionRequest") as (),
            ] as [&dyn Fn(); 2];
            told[usize::from(!report_first)]();
            let first = reg.row("te").unwrap().live.unwrap().since_ms;
            std::thread::sleep(Duration::from_millis(20));
            told[usize::from(report_first)]();
            let live = reg.row("te").unwrap().live.unwrap();
            assert_eq!(live.state, LiveState::NeedsPermission, "{why}");
            assert_eq!(live.detail.as_deref(), Some("npm test"), "{why}");
            assert_eq!(live.since_ms, first, "{why}: the earlier time");
            reports(over, None);
            assert_eq!(reg.row("te").unwrap().live.unwrap().state, says, "{why}");
            assert!(reg.awaits_answer("te"), "{why}");
            for path in ["input", "fill", "send"] {
                let body = serde_json::json!({ "text": "1", "wait": false });
                let (status, _) = send(&app, api("POST", &format!("/v1/sessions/te/{path}"), Some(body))).await;
                assert_eq!(status, StatusCode::CONFLICT, "{why} {path}");
            }
            assert!(!screen(&session).contains("got:1"), "{why}");
            st.trusted_for_tests().input("te", b"\r".to_vec()).unwrap();
            assert!(!reg.awaits_answer("te"), "{why}: the person's own key");
            st.remove_session("te").unwrap().force_kill();
        }
    }
}

/// PLAN's elevated decision 8: the API refuses writes to an elevated row, `stade send` included. That refusal comes
/// before the delivery seam's answer (#464), so a Grok Build in front of an elevated row is refused, never copied to. The
/// router is built outside a runtime, where it starts no foreground watcher to take the forged reading back.
#[test]
fn send_refuses_an_elevated_row_with_grok_in_front_rather_than_copying() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let session = elevated_row(&st, "tg", "echo");
    let generation = st.registry().generation("tg").unwrap();
    st.registry().set_foreground(
        "tg",
        generation,
        Some(stackade_protocol::api::Foreground {
            program: "grok".into(),
            command_line: None,
            agent: Some("grok".into()),
        }),
    );
    assert_eq!(st.registry().row("tg").unwrap().harness.as_deref(), Some("grok"));
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        for path in ["/v1/sessions/tg/send", "/v1/sessions/tg/fill", "/v1/sessions/tg/input"] {
            for wait in [false, true] {
                let body = serde_json::json!({ "text": "1", "wait": wait });
                let (status, text) = send(&app, api("POST", path, Some(body))).await;
                assert_eq!(status, StatusCode::CONFLICT, "{path}, wait {wait}: {text}");
                assert!(text.contains(API_WRITE), "{path}, wait {wait}: {text}");
            }
        }
    });
    assert!(!screen(&session).contains("got:1"), "screen: {}", screen(&session));
    st.remove_session("tg").unwrap().force_kill();
}

#[tokio::test]
async fn ws_input_to_an_elevated_row_is_dropped() {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let core = start(CoreConfig {
        home: home.path().to_path_buf(),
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
    })
    .await
    .unwrap();
    let st = core.state.clone();
    let session = elevated_row(&st, "tw", "echo");
    let mut req = format!("ws://127.0.0.1:{}/v1/pty/tw", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{}", core.endpoint.token).parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let mut resume = vec![0x13];
    resume.extend_from_slice(&0u64.to_be_bytes());
    ws.send(Message::Binary(resume.into())).await.unwrap();
    // An Input frame and a Resize frame, which a foreign client could send.
    let mut input = vec![0x10];
    input.extend_from_slice(b"dropped\r");
    ws.send(Message::Binary(input.into())).await.unwrap();
    let mut resize = vec![0x11];
    resize.extend_from_slice(&200u16.to_be_bytes());
    resize.extend_from_slice(&50u16.to_be_bytes());
    ws.send(Message::Binary(resize.into())).await.unwrap();
    // The socket still delivers output: the window's own input comes through the trusted door and is echoed.
    st.trusted_for_tests().input("tw", b"kept\r".to_vec()).unwrap();
    wait_for_screen(&session, "got:kept").await;
    assert!(!screen(&session).contains("dropped"), "screen: {}", screen(&session));
    // And the socket is still open and carries what the session printed.
    let frame = tokio::time::timeout(Duration::from_secs(5), futures_util::StreamExt::next(&mut ws))
        .await
        .expect("the socket should still deliver output");
    assert!(matches!(frame, Some(Ok(Message::Binary(_)))));
    // The drop left the size alone.
    st.trusted_for_tests().resize("tw", 100, 30).unwrap();
    st.remove_session("tw").unwrap().force_kill();
    core.shutdown();
}

#[tokio::test]
async fn pause_on_an_elevated_row_is_409() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    elevated_row(&st, "te", "sleep");
    let (status, body) = send(&app, api("POST", "/v1/sessions/te/pause", None)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains(PAUSE), "{body}");
    assert_eq!(rows(&app).await[0]["paused"], false);
    st.remove_session("te").unwrap().force_kill();
}

// -- approvals --

fn bash_request() -> serde_json::Value {
    serde_json::json!({
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "npm test" },
        "permission_suggestions": [
            { "type": "addRules", "behavior": "allow", "rules": [{ "toolName": "Bash", "ruleContent": "npm test:*" }] }
        ]
    })
}

/// Holds a permission request for `tab`, for the routes that answer one until they go (#238). Held while the `Hold` lives.
fn hold(st: &AppState, tab: &str) -> (Hold, Receiver<Outcome>, String) {
    let (hold, answer) = st.holds().open(Some(tab.into()), "claude".into(), bash_request());
    let pending = st.holds().pending();
    let rid = &pending.iter().find(|p| p.tab.as_deref() == Some(tab)).unwrap().rid;
    (hold, answer, rid.clone())
}

fn decision(scope: PermissionScope) -> PermissionDecision {
    PermissionDecision {
        behavior: PermissionBehavior::Allow,
        scope,
        message: None,
    }
}

#[tokio::test]
async fn the_permission_route_refuses_an_elevated_row_and_trusted_decide_accepts() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    elevated_row(&st, "te", "sleep");
    plain_row(&st, "tp", "sleep");
    let (_held, mut answer, rid) = hold(&st, "te");

    // The token-guarded route refuses, and the request stays pending.
    let (status, body) = send(
        &app,
        api(
            "POST",
            &format!("/v1/permissions/{rid}/decision"),
            Some(serde_json::json!({ "behavior": "allow" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(body.contains(API_WRITE), "{body}");
    assert_eq!(st.holds().pending().len(), 1);
    assert!(answer.try_recv().is_err(), "it was answered");

    // The window's door answers it.
    st.trusted_for_tests()
        .decide(&rid, decision(PermissionScope::Once))
        .await
        .unwrap();
    assert!(matches!(answer.await.unwrap(), Outcome::Decided(_)));
    assert!(st.holds().pending().is_empty());

    // A request of an ordinary tab is not the trusted door's to answer.
    let (_ordinary, answer, rid) = hold(&st, "tp");
    let refused = st
        .trusted_for_tests()
        .decide(&rid, decision(PermissionScope::Once))
        .await
        .unwrap_err();
    assert_eq!(refused.1, NOT_ELEVATED);
    assert_eq!(st.holds().pending().len(), 1);
    // The route still answers it, as before.
    let (status, _) = send(
        &app,
        api(
            "POST",
            &format!("/v1/permissions/{rid}/decision"),
            Some(serde_json::json!({ "behavior": "allow" })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(matches!(answer.await.unwrap(), Outcome::Decided(_)));
    for tab in ["te", "tp"] {
        st.remove_session(tab).unwrap().force_kill();
    }
}

#[tokio::test]
async fn always_scope_on_an_elevated_row_is_409_and_the_view_has_no_rule() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    elevated_row(&st, "te", "sleep");
    plain_row(&st, "tp", "sleep");
    let (_elevated, answer, rid) = hold(&st, "te");
    let _ordinary = hold(&st, "tp");

    let views = st.permission_views();
    let view_of = |tab: &str| views.iter().find(|v| v.tab == tab).unwrap();
    assert_eq!(view_of("te").always_rule, None);
    assert_eq!(view_of("tp").always_rule.as_deref(), Some("Bash(npm test:*)"));

    let refused = st
        .trusted_for_tests()
        .decide(&rid, decision(PermissionScope::Project))
        .await
        .unwrap_err();
    assert_eq!(refused, (409, ALWAYS.to_string()));
    // It stays pending, and the window can still allow it once.
    assert_eq!(st.holds().pending().len(), 2);
    st.trusted_for_tests()
        .decide(&rid, decision(PermissionScope::Once))
        .await
        .unwrap();
    assert!(matches!(answer.await.unwrap(), Outcome::Decided(_)));
    for tab in ["te", "tp"] {
        st.remove_session(tab).unwrap().force_kill();
    }
}

// -- trusted --

#[tokio::test]
async fn trusted_input_refuses_a_plain_session() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let plain = plain_row(&st, "tp", "echo");
    let trusted = st.trusted_for_tests();
    assert_eq!(trusted.input("tp", b"x\r".to_vec()), Err(NOT_ELEVATED.to_string()));
    assert_eq!(trusted.resize("tp", 100, 30), Err(NOT_ELEVATED.to_string()));
    assert!(trusted.input("nope", b"x".to_vec()).is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!screen(&plain).contains("got:"), "screen: {}", screen(&plain));
    st.remove_session("tp").unwrap().force_kill();
}

// -- restart, resume, layout --

fn saved_elevated(home: &Path) -> Option<Vec<bool>> {
    let text = std::fs::read(home.join("layout.json")).ok()?;
    let doc: serde_json::Value = serde_json::from_slice(&text).ok()?;
    Some(
        doc["tabs"]
            .as_array()?
            .iter()
            .map(|t| t["elevated"].as_bool().unwrap_or(false))
            .collect(),
    )
}

#[tokio::test]
async fn elevated_round_trips_through_layout_and_restores_ended() {
    let home = tempfile::tempdir().unwrap();
    let first = state_in(home.path());
    let app = router(first.clone());
    elevated_row(&first, "te", "sleep");
    plain_row(&first, "tp", "sleep");
    let start = Instant::now();
    while saved_elevated(home.path()) != Some(vec![true, false]) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "layout.json never kept the flag: {:?}",
            saved_elevated(home.path())
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    for tab in ["te", "tp"] {
        first.remove_session(tab).unwrap().force_kill();
    }
    drop(app);
    drop(first);

    // A new core on the same home: both come back Ended, and nothing is started.
    let calls = Arc::new(AtomicUsize::new(0));
    let second = state_in(home.path()).with_elevated_spawner(marked_spawner(calls.clone()));
    let app = router(second.clone());
    let listed = rows(&app).await;
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0]["state"]["kind"], "ended");
    assert_eq!(listed[0]["elevated"], true);
    assert_eq!(listed[1]["elevated"], false);
    assert_eq!(second.live_session_count(), 0);
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    // The window's Resume starts it elevated again, through the elevated spawner. The ordinary one does not use it.
    let shown = bar_plan(&app, "te").await;
    second
        .trusted_for_tests()
        .resume("te", 80, 24, Some(shown), None)
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(second.session("te").unwrap().is_elevated());
    let (status, _) = send(
        &app,
        api(
            "POST",
            "/v1/sessions/tp/resume",
            Some(serde_json::json!({ "cols": 80, "rows": 24 })),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(!second.session("tp").unwrap().is_elevated());
    for tab in ["te", "tp"] {
        second.remove_session(tab).unwrap().force_kill();
    }
}

#[tokio::test]
async fn resume_of_an_elevated_tab_never_falls_back_to_a_plain_start() {
    let home = tempfile::tempdir().unwrap();
    let first = state_in(home.path());
    let app = router(first.clone());
    elevated_row(&first, "te", "sleep");
    let start = Instant::now();
    while saved_elevated(home.path()) != Some(vec![true]) {
        assert!(start.elapsed() < Duration::from_secs(5), "layout.json never saved");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    first.remove_session("te").unwrap().force_kill();
    drop(app);
    drop(first);

    let second = state_in(home.path()).with_elevated_spawner(failing_spawner(|| ElevatedError::Declined));
    let app = router(second.clone());
    let shown = bar_plan(&app, "te").await;
    let err = second
        .trusted_for_tests()
        .resume("te", 80, 24, Some(shown), None)
        .await
        .unwrap_err();
    assert_eq!(err, "Administrator rights were declined. Nothing was started.");
    // Still Ended and elevated; no process of any kind.
    let listed = rows(&app).await;
    assert_eq!(listed[0]["state"]["kind"], "ended");
    assert_eq!(listed[0]["elevated"], true);
    assert_eq!(second.live_session_count(), 0);
}

// -- the guard --

#[tokio::test]
async fn the_changed_routes_are_refused_without_the_bearer() {
    let home = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    elevated_row(&st, "te", "sleep");
    let routes = [
        (
            "POST",
            "/v1/sessions",
            serde_json::json!({ "cols": 80, "rows": 24, "elevated": true }),
        ),
        ("POST", "/v1/sessions/reopen", serde_json::json!({})),
        (
            "POST",
            "/v1/sessions/te/resume",
            serde_json::json!({ "cols": 80, "rows": 24 }),
        ),
        (
            "POST",
            "/v1/sessions/te/restart",
            serde_json::json!({ "mode": "manual", "cols": 80, "rows": 24 }),
        ),
        ("POST", "/v1/sessions/te/pause", serde_json::json!({})),
        ("POST", "/v1/sessions/te/input", serde_json::json!({ "text": "x" })),
        (
            "POST",
            "/v1/sessions/te/fill",
            serde_json::json!({ "text": "x", "wait": false }),
        ),
        (
            "POST",
            "/v1/sessions/te/send",
            serde_json::json!({ "text": "x", "wait": false }),
        ),
        (
            "POST",
            "/v1/sessions/te/paste",
            serde_json::json!({ "attachment": "1.png", "text": "" }),
        ),
        (
            "POST",
            "/v1/sessions/te/paste-paths",
            serde_json::json!({ "paths": [] }),
        ),
        (
            "POST",
            "/v1/permissions/r1/decision",
            serde_json::json!({ "behavior": "allow" }),
        ),
    ];
    for (method, path, body) in routes {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _) = send(&app, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
    st.remove_session("te").unwrap().force_kill();
}
