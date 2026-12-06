//! #376: the core follows the harness a terminal was launched as, and knows when it has exited while its shell stays
//! (`Registry::harness_running`). Nothing visible changes: the row keeps its agent and stays Running.
//!
//! Windows only: the harness runs under `cmd.exe /k`, which outlives it, as PowerShell's `-NoExit` does for a launch.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
/// A copy of fake-agent that the watcher names as Codex (the `codex-` prefix), under a name no real program uses.
/// Never `codex.exe`: the person's own Codex runs on this machine.
const CODEX_COPY: &str = "codex-marshell-test.exe";
/// How long the stand-in harness runs. Longer than the watcher's one-second poll, so a pass sees it.
const LIFE: &str = "3";

/// A `cmd /k` shell whose first command is `program`, by its full path, ending after `LIFE` seconds. A launch appends
/// `/k <agent line>` (`line_argv`); cmd passes that line to `program` as extra words, which it ignores, so no real
/// harness ever starts and the shell stays after `program` exits.
fn ends_profile(id: &str, program: &Path) -> Profile {
    Profile {
        id: id.into(),
        name: id.into(),
        command: vec![
            "cmd.exe".into(),
            "/d".into(),
            "/k".into(),
            program.to_string_lossy().into_owned(),
            "sleep-then-exit".into(),
            LIFE.into(),
        ],
        family: ShellFamily::Cmd,
        cwd: None,
        env: Vec::new(),
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    }
}

/// A folder holding the Codex-named copy of fake-agent. Under the target folder, whose path has no space for cmd to
/// split.
fn codex_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), dir.path().join(CODEX_COPY)).unwrap();
    dir
}

fn state_in(home: &Path, profiles: Vec<Profile>) -> AppState {
    common::tie_children_to_test();
    AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.to_path_buf(), profiles)
        .with_agent_check(|_| true)
        .with_agent_path(|command| Some(PathBuf::from(command)))
        .with_codex_version(None)
        .with_tab_path(|| None)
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

async fn json_of(res: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn row(app: &axum::Router, tab: &str) -> serde_json::Value {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    json_of(res).await["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap()
}

async fn create(app: &axum::Router, profile_id: &str, cwd: &Path, agent: &str) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile_id, "cwd": cwd.to_string_lossy(), "agent": agent,
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await["tab_id"].as_str().unwrap().to_string()
}

/// Follows the tab until its harness is gone: whether the value said running while `program` ran in front of the
/// shell, and whether it then said exited. Gives up after ten seconds.
async fn follow(state: &AppState, tab: &str, program: &str) -> (bool, bool) {
    let start = Instant::now();
    let mut running_seen = false;
    while start.elapsed() < Duration::from_secs(10) {
        let chain = state
            .session(tab)
            .and_then(|s| s.foreground_chain())
            .unwrap_or_default();
        let value = state.registry().harness_running(tab);
        if value == Some(true) && chain.iter().any(|p| p == program) {
            running_seen = true;
        }
        if value == Some(false) {
            return (running_seen, true);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    (running_seen, false)
}

fn stop(state: &AppState, tab: &str) {
    if let Some(session) = state.remove_session(tab) {
        session.force_kill();
    }
}

#[tokio::test]
async fn a_launched_harness_that_exits_while_its_shell_stays_reads_as_exited() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let state = state_in(home.path(), vec![ends_profile("ends", &dir.path().join(CODEX_COPY))]);
    let app = router(state.clone());
    let tab = create(&app, "ends", work.path(), "codex").await;
    assert_eq!(
        state.registry().harness_running(&tab),
        Some(true),
        "a harness just launched runs"
    );

    let (running_seen, exited) = follow(&state, &tab, "codex-marshell-test").await;
    let shown = row(&app, &tab).await;
    let chain = state.session(&tab).and_then(|s| s.foreground_chain());
    stop(&state, &tab);
    assert!(running_seen, "the value never said running while the harness ran");
    assert!(exited, "the value never said the harness exited; chain {chain:?}");
    // The shell outlived the harness, and nothing visible changed.
    assert_eq!(chain, Some(Vec::new()), "something still runs below the shell");
    assert_eq!(shown["state"]["kind"], "running", "{shown}");
    assert_eq!(shown["agent"], "codex", "{shown}");
}

#[tokio::test]
async fn a_restart_in_another_mode_follows_the_new_harness() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let state = state_in(home.path(), vec![ends_profile("ends", &dir.path().join(CODEX_COPY))]);
    let app = router(state.clone());
    let tab = create(&app, "ends", work.path(), "codex").await;
    let (_, exited) = follow(&state, &tab, "codex-marshell-test").await;
    assert!(exited, "the first harness never read as exited");

    // The mode bar's change is a Restart in the new mode: the new harness runs, then exits in its turn.
    let body = serde_json::json!({ "mode": "manual", "cols": 80, "rows": 24 });
    let res = app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/restart"), Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let restarted = state.registry().harness_running(&tab);
    let (running_seen, exited) = follow(&state, &tab, "codex-marshell-test").await;
    let shown = row(&app, &tab).await;
    stop(&state, &tab);
    assert_eq!(restarted, Some(true), "a restart starts the harness again");
    assert!(running_seen, "the value never said running while the new harness ran");
    assert!(exited, "the new harness never read as exited");
    assert_eq!(shown["mode"], "manual", "{shown}");
    assert_eq!(shown["agent"], "codex", "{shown}");
}

#[tokio::test]
async fn a_harness_named_by_its_manifest_is_followed_too() {
    // An own agent that claims fake-agent's executable name: the manifest lookup recognised harnesses go through too,
    // with no real CLI's name used.
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot", "commands": ["stand-in-marshell-test"],
        "exe_names": ["fake-agent"], "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {"manual": []},
    });
    std::fs::write(
        home.path().join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
    let fake = PathBuf::from(env!("CARGO_BIN_EXE_fake-agent"));
    let state = state_in(home.path(), vec![ends_profile("ends", &fake)]);
    let app = router(state.clone());
    let tab = create(&app, "ends", work.path(), "stand-in").await;
    let (running_seen, exited) = follow(&state, &tab, "fake-agent").await;
    let shown = row(&app, &tab).await;
    stop(&state, &tab);
    assert!(running_seen, "the value never said running while the harness ran");
    assert!(exited, "the value never said the harness exited");
    assert_eq!(shown["state"]["kind"], "running", "{shown}");
    assert_eq!(shown["agent"], "stand-in", "{shown}");
}

#[tokio::test]
async fn a_plain_shell_has_no_harness_to_follow() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let fake = PathBuf::from(env!("CARGO_BIN_EXE_fake-agent"));
    let state = state_in(home.path(), vec![ends_profile("ends", &fake)]);
    let app = router(state.clone());
    let body =
        serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "ends", "cwd": work.path().to_string_lossy() });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let tab = json_of(res).await["tab_id"].as_str().unwrap().to_string();
    let value = state.registry().harness_running(&tab);
    stop(&state, &tab);
    assert_eq!(value, None);
}
