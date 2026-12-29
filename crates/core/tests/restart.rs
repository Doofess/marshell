//! Restart starts an agent session again in another mode, in the same row. Every refusal
//! comes before the old process is touched.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";

fn state_in(home: &Path, agent_on_path: fn(&str) -> bool) -> AppState {
    common::tie_children_to_test();
    let profile = Profile {
        id: "sleeper".into(),
        name: "sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    };
    // The same program under PowerShell's family: its command lines start with the call operator.
    let pwsh = Profile {
        id: "pwsh".into(),
        family: ShellFamily::PowerShell,
        ..profile.clone()
    };
    // Prints the line it was given (`print -c <line>`) and exits, so the screen shows what a start ran.
    let printer = Profile {
        id: "printer".into(),
        name: "printer".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "print".into()],
        ..profile.clone()
    };
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![profile, pwsh, printer],
    )
    .with_agent_check(agent_on_path)
    .with_agent_path(|command| Some(std::path::PathBuf::from(command)))
    .with_codex_version(Some("9.9.9".into()))
}

/// Posts a create request and answers its status and body text.
async fn try_create(app: &axum::Router, body: serde_json::Value) -> (StatusCode, String) {
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

/// Waits until `tab`'s screen holds `needle`.
async fn wait_for_screen(state: &AppState, tab: &str, needle: &str) {
    let start = Instant::now();
    loop {
        let screen = state.session(tab).map(|s| s.peek(24).join("\n")).unwrap_or_default();
        if screen.contains(needle) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{needle:?} never showed; screen: {screen:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Waits until `tab`'s row is no longer running.
async fn wait_until_stopped(app: &axum::Router, tab: &str) {
    let start = Instant::now();
    loop {
        let rows = sessions(app).await;
        let row = rows["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["tab_id"] == tab)
            .cloned()
            .unwrap();
        if row["state"]["kind"] != "running" {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{tab} never stopped");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn row_of(rows: &serde_json::Value, tab: &str) -> serde_json::Value {
    rows["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["tab_id"] == tab)
        .cloned()
        .unwrap()
}

/// A recognised harness starts as its plain command in the chosen folder: no mode, first prompt or continue. Asking
/// for a mode or a prompt is refused with a plain sentence naming it; "Unknown agent" stays for ids that are neither
/// kind.
#[tokio::test]
async fn a_recognised_harness_starts_as_its_plain_command() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let cwd = work.path().to_string_lossy().into_owned();
    for (agent, program, cli) in [
        ("qwen", "qwen", "Qwen Code"),
        ("copilot", "copilot", "Copilot CLI"),
        ("cursor", "cursor-agent", "Cursor CLI"),
    ] {
        let body = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "printer", "cwd": cwd, "agent": agent });
        let (status, text) = try_create(&app, body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{agent}: {text}");
        let tab = serde_json::from_str::<serde_json::Value>(&text).unwrap()["tab_id"]
            .as_str()
            .unwrap()
            .to_string();
        wait_for_screen(&state, &tab, &format!("-c {program}; printf")).await;
        let row = row_of(&sessions(&app).await, &tab);
        assert_eq!(row["agent"], agent);
        assert!(row["mode"].is_null(), "{agent}: {row}");
        assert_eq!(row["cwd"], cwd.as_str());

        let mut with_mode = body.clone();
        with_mode["mode"] = "plan".into();
        assert_eq!(
            try_create(&app, with_mode).await,
            (
                StatusCode::BAD_REQUEST,
                format!("{cli} starts with its plain command, so it takes no mode.")
            ),
        );
        let mut with_prompt = body.clone();
        with_prompt["prompt"] = "hi".into();
        assert_eq!(
            try_create(&app, with_prompt).await,
            (
                StatusCode::BAD_REQUEST,
                format!("{cli} can't take a first prompt. Start it, then type it.")
            ),
        );
        stop(&state, &tab);
    }
    let unknown = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "printer", "agent": "nope" });
    assert_eq!(
        try_create(&app, unknown).await,
        (StatusCode::BAD_REQUEST, "Unknown agent: nope.".to_string())
    );
}

/// Restart and Resume of a recognised harness's tab run its plain command again in the same row: the bar's mode and a
/// mode saved by the old launcher are dropped, never refused.
#[tokio::test]
async fn a_recognised_harness_restarts_and_resumes_as_its_plain_command() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    for (agent, program) in [("qwen", "qwen"), ("copilot", "copilot"), ("amp", "amp")] {
        let tab = create_on(&app, "printer", work.path(), Some(agent), None).await;
        wait_until_stopped(&app, &tab).await;
        stop(&state, &tab);

        // The restart bar names the same plain command, as a new start.
        let bar = command(&app, &tab, "?for=restart&mode=plan").await;
        assert_eq!(
            (bar["command"].as_str(), bar["form"].as_str()),
            (Some(program), Some("fresh"))
        );
        let res = restart(&app, &tab, "plan").await;
        assert_eq!(res.status(), StatusCode::OK, "{agent}: {}", json_of(res).await);
        wait_for_screen(&state, &tab, &format!("-c {program}; printf")).await;
        assert!(row_of(&sessions(&app).await, &tab)["mode"].is_null(), "{agent}");
        wait_until_stopped(&app, &tab).await;
        stop(&state, &tab);

        // #410: StackADE keeps no conversation of a recognised harness, so Resume offers its shell, in its last current
        // directory, never the harness's command (spec #400, Resume). A mode the old launcher saved goes with it.
        state
            .registry()
            .set_mode(&tab, Some(stackade_protocol::api::SessionMode::Manual));
        let plan = app
            .clone()
            .oneshot(api("GET", &format!("/v1/sessions/{tab}/resume-plan"), None))
            .await
            .unwrap();
        assert_eq!(plan.status(), StatusCode::OK);
        let plan = json_of(plan).await;
        assert_eq!(plan["start"]["kind"], "shell", "{agent}: {plan}");
        assert_eq!(
            plan["directory"],
            work.path().to_string_lossy().as_ref(),
            "{agent}: {plan}"
        );
        let res = app
            .clone()
            .oneshot(api(
                "POST",
                &format!("/v1/sessions/{tab}/resume"),
                Some(serde_json::json!({ "cols": 80, "rows": 24 })),
            ))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK, "{agent}: {}", json_of(res).await);
        wait_until_stopped(&app, &tab).await;
        let resumed = row_of(&sessions(&app).await, &tab);
        let screen = state.session(&tab).map(|s| s.peek(24).join("\n")).unwrap_or_default();
        assert!(resumed["mode"].is_null(), "{agent}: {resumed}");
        assert!(resumed["harness"].is_null(), "{agent}: {resumed}");
        assert!(!screen.contains(&format!("-c {program}")), "{agent}: {screen:?}");
        stop(&state, &tab);
    }
}

/// The PATH of `copilot_starts_by_the_path_found_past_the_shim`: VS Code's `copilot-shim` folder, then a real one.
static SHIM_FIRST: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
/// The PATH of `copilot_starts_from_its_winget_folder_when_path_has_only_the_shim`: the shim's folder alone.
static SHIM_ONLY: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// Grok Build's `--version` line on this PC for any file in a `.grok\bin` folder, where its installer puts `grok.exe` and
/// an `agent.exe` copy of it (`docs/research/2026-12-07-recognised-official-install.md`, the 2026-12-07 addendum).
/// Nothing else answers, and nothing is run.
fn grok_build_version(path: &Path) -> Option<String> {
    path.parent()?
        .ends_with(Path::new(".grok").join("bin"))
        .then(|| "grok 1.0.70 (f50904eaee6c) [stable]\n".into())
}

/// A state that looks programs up on the PATH `tab_path` reads and in `local_app_data`, never this machine's. No
/// program is run: the printer profile prints the line it was given, and a `--version` is answered by
/// `grok_build_version`.
fn searching_state(home: &Path, tab_path: fn() -> Option<std::ffi::OsString>, local_app_data: &Path) -> AppState {
    common::tie_children_to_test();
    let printer = Profile {
        id: "printer".into(),
        name: "printer".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "print".into()],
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
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![printer],
    )
    .with_tab_path(tab_path)
    .with_local_app_data(local_app_data.to_path_buf())
    .with_agent_versions(stackade_core::agents::identify::VersionCache::with_reader(
        grok_build_version,
    ))
}

/// A folder under `root` holding an empty `file`, which is never run.
fn folder_with(root: &Path, segments: &[&str], file: &str) -> std::path::PathBuf {
    let dir = segments.iter().fold(root.to_path_buf(), |dir, s| dir.join(s));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), "").unwrap();
    dir
}

/// Starts an `agent` tab on the printer, wide enough that the line never wraps, and waits for `program` on screen.
async fn starts_agent_as(state: &AppState, agent: &str, work: &Path, program: &Path) {
    // Without its ending: the search names the file with PATHEXT's case (`copilot.CMD`), which this machine sets.
    starts_agent_showing(state, agent, work, &program.with_extension("").to_string_lossy()).await;
}

/// Starts an `agent` tab on the printer, wide enough that the line never wraps, and waits for `needle` on screen.
async fn starts_agent_showing(state: &AppState, agent: &str, work: &Path, needle: &str) {
    let app = router(state.clone());
    let body = serde_json::json!({
        "cols": 400, "rows": 24, "profile_id": "printer", "cwd": work.to_string_lossy(), "agent": agent,
    });
    let (status, text) = try_create(&app, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let tab = serde_json::from_str::<serde_json::Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for_screen(state, &tab, needle).await;
    stop(state, &tab);
}

/// #359: with VS Code's `copilot-shim` folder first on PATH, the bare word `copilot` would run the shim. Copilot CLI is
/// found past it, so its tab starts by the path the search found.
#[tokio::test]
async fn copilot_starts_by_the_path_found_past_the_shim() {
    let (home, work, root) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let shim = folder_with(root.path(), &["VS Code", "bin", "copilot-shim"], "copilot.exe");
    let real = folder_with(root.path(), &["npm"], "copilot.cmd");
    SHIM_FIRST.set(std::env::join_paths([&shim, &real]).unwrap()).unwrap();
    let state = searching_state(home.path(), || SHIM_FIRST.get().cloned(), &root.path().join("local"));
    starts_agent_as(&state, "copilot", work.path(), &real.join("copilot.cmd")).await;
}

/// #359: Copilot CLI's winget install is found in `%LOCALAPPDATA%\GitHubCopilotCLI` when the PATH has only the shim,
/// and its tab starts by that path, since the bare word would run the shim or nothing.
#[tokio::test]
async fn copilot_starts_from_its_winget_folder_when_path_has_only_the_shim() {
    let (home, work, root) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let shim = folder_with(root.path(), &["bin", "copilot-shim"], "copilot.cmd");
    let local = root.path().join("local");
    let winget = folder_with(&local, &["GitHubCopilotCLI"], "copilot.exe");
    SHIM_ONLY.set(std::env::join_paths([&shim]).unwrap()).unwrap();
    let state = searching_state(home.path(), || SHIM_ONLY.get().cloned(), &local);
    starts_agent_as(&state, "copilot", work.path(), &winget.join("copilot.exe")).await;
}

/// The PATH of `copilot_is_refused_naming_the_shim_when_nothing_else_is_found`: the shim's folder alone.
static SHIM_NOTHING_ELSE: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// #353 review: with only VS Code's shim on PATH and no winget install, Copilot CLI is refused by naming the shim and
/// the program's own name, since "isn't on PATH" would be wrong and "GitHub Copilot" could be read as the shim's.
#[tokio::test]
async fn copilot_is_refused_naming_the_shim_when_nothing_else_is_found() {
    let (home, work, root) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let shim = folder_with(root.path(), &["bin", "copilot-shim"], "copilot.cmd");
    SHIM_NOTHING_ELSE.set(std::env::join_paths([&shim]).unwrap()).unwrap();
    let state = searching_state(
        home.path(),
        || SHIM_NOTHING_ELSE.get().cloned(),
        &root.path().join("local"),
    );
    let body = serde_json::json!({
        "cols": 400, "rows": 24, "profile_id": "printer", "cwd": work.path().to_string_lossy(), "agent": "copilot",
    });
    let (status, text) = try_create(&router(state), body).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
    // The search names the file with PATHEXT's case (`copilot.CMD`), so the path is compared without case and the
    // rest exactly.
    let expected = format!(
        "Only {} was found, and it isn't Copilot CLI. Install Copilot CLI, then try again.",
        shim.join("copilot.cmd").display()
    );
    assert_eq!(text.to_lowercase(), expected.to_lowercase());
    assert!(
        text.ends_with(", and it isn't Copilot CLI. Install Copilot CLI, then try again."),
        "{text}"
    );
}

/// The PATH of `qwen_starts_from_its_standalone_folder_when_path_has_none`: one empty folder.
static NO_QWEN: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// #360: a standalone Qwen Code is found in `%LOCALAPPDATA%\qwen-code\bin` when the PATH has no `qwen`, and its tab
/// starts by that path, since the bare word would run nothing.
#[tokio::test]
async fn qwen_starts_from_its_standalone_folder_when_path_has_none() {
    let (home, work, root) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let empty = root.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let local = root.path().join("local");
    let standalone = folder_with(&local, &["qwen-code", "bin"], "qwen.cmd");
    NO_QWEN.set(std::env::join_paths([&empty]).unwrap()).unwrap();
    let state = searching_state(home.path(), || NO_QWEN.get().cloned(), &local);
    starts_agent_as(&state, "qwen", work.path(), &standalone.join("qwen.cmd")).await;
}

/// The PATHs of `cursor_and_grok_each_start_by_their_own_command`: Cursor's install alone, Grok Build's alone, and both
/// with Grok Build's first.
static CURSOR_ALONE: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
static GROK_ALONE: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
static GROK_THEN_CURSOR: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// #383: Cursor starts as `cursor-agent` from its own install and Grok as `grok` from its own, alone or side by side.
/// With only Grok Build's `.grok\bin`, whose `agent.exe` is a copy of `grok.exe`, Cursor is refused, naming the file that
/// isn't Cursor, rather than started as Grok (`docs/research/2026-12-07-recognised-official-install.md`, the 2026-12-07
/// addendum).
#[tokio::test]
async fn cursor_and_grok_each_start_by_their_own_command() {
    let (work, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let local = root.path().join("local");
    let cursor = folder_with(&local, &["cursor-agent"], "cursor-agent.exe");
    folder_with(&local, &["cursor-agent"], "agent.exe");
    let grok = folder_with(root.path(), &["u", ".grok", "bin"], "grok.exe");
    folder_with(root.path(), &["u", ".grok", "bin"], "agent.exe");
    CURSOR_ALONE.set(std::env::join_paths([&cursor]).unwrap()).unwrap();
    GROK_ALONE.set(std::env::join_paths([&grok]).unwrap()).unwrap();
    GROK_THEN_CURSOR
        .set(std::env::join_paths([&grok, &cursor]).unwrap())
        .unwrap();
    type TabPath = fn() -> Option<std::ffi::OsString>;
    let cases: [(TabPath, bool, bool); 3] = [
        (|| CURSOR_ALONE.get().cloned(), true, false),
        (|| GROK_ALONE.get().cloned(), false, true),
        (|| GROK_THEN_CURSOR.get().cloned(), true, true),
    ];
    for (path, has_cursor, has_grok) in cases {
        let home = tempfile::tempdir().unwrap();
        let state = searching_state(home.path(), path, &local);
        for (agent, has, command, name) in [
            ("cursor", has_cursor, "cursor-agent", "Cursor"),
            ("grok", has_grok, "grok", "Grok"),
        ] {
            if has {
                starts_agent_showing(&state, agent, work.path(), &format!("-c {command}; printf")).await;
            } else {
                let app = router(state.clone());
                let body = serde_json::json!({
                    "cols": 400, "rows": 24, "profile_id": "printer", "cwd": work.path().to_string_lossy(), "agent": agent,
                });
                let (status, text) = try_create(&app, body).await;
                assert_eq!(status, StatusCode::BAD_REQUEST, "{text}");
                if agent == "cursor" {
                    // Only Grok Build's `agent.exe` answers Cursor's second command. The search names the file with
                    // PATHEXT's case (`agent.EXE`), so the path is compared without case and the rest exactly. The
                    // refusal names the program, Cursor CLI, rather than the product.
                    let expected = format!(
                        "Only {} was found, and it isn't Cursor CLI. Install Cursor CLI, then try again.",
                        grok.join("agent.exe").display()
                    );
                    assert_eq!(text.to_lowercase(), expected.to_lowercase());
                    assert!(
                        text.ends_with(", and it isn't Cursor CLI. Install Cursor CLI, then try again."),
                        "{text}"
                    );
                } else {
                    assert_eq!(text, format!("{name} isn't installed, or isn't on PATH."));
                }
            }
        }
    }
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

async fn sessions(app: &axum::Router) -> serde_json::Value {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    json_of(res).await
}

/// Starts a session in `cwd`, an agent one when `agent` is given, and returns its tab id.
async fn create(app: &axum::Router, cwd: &Path, agent: Option<&str>, mode: Option<&str>) -> String {
    create_on(app, "sleeper", cwd, agent, mode).await
}

async fn create_on(app: &axum::Router, profile: &str, cwd: &Path, agent: Option<&str>, mode: Option<&str>) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile, "cwd": cwd.to_string_lossy(),
        "agent": agent, "mode": mode,
    });
    let (status, text) = try_create(app, body).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    serde_json::from_str::<serde_json::Value>(&text).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn restart(app: &axum::Router, tab: &str, mode: &str) -> axum::response::Response {
    let body = serde_json::json!({ "mode": mode, "cols": 80, "rows": 24 });
    app.clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/restart"), Some(body)))
        .await
        .unwrap()
}

fn stop(state: &AppState, tab: &str) {
    if let Some(session) = state.remove_session(tab) {
        session.force_kill();
    }
}

/// Links a Codex conversation, whose rollout exists, to `tab`, as Codex's SessionStart hook does.
fn note_chat(state: &AppState, tab: &str, agent: &str, work: &Path) {
    let transcript = work.join("rollout-2026-11-03T00-00-00-12345678-1234-1234-1234-123456789abc.jsonl");
    std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
    std::fs::write(&transcript, "{}\n").unwrap();
    let event = serde_json::json!({
        "hook_event_name": "SessionStart", "session_id": "12345678-1234-1234-1234-123456789abc",
        "transcript_path": transcript.to_string_lossy(), "cwd": work.to_string_lossy(),
    });
    state.history().note_event(agent, tab, &event, 1, None);
    assert!(state.history().latest_for_tab(tab).is_some());
}

async fn command(app: &axum::Router, tab: &str, query: &str) -> serde_json::Value {
    let res = app
        .clone()
        .oneshot(api("GET", &format!("/v1/sessions/{tab}/resume-command{query}"), None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await
}

#[tokio::test]
async fn restart_command_names_resume_by_id_in_the_bars_mode() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("codex"), Some("manual")).await;
    note_chat(&state, &tab, "codex", work.path());
    let body = command(&app, &tab, "?for=restart&mode=auto-edit").await;
    assert_eq!(
        body["command"],
        "codex resume 12345678-1234-1234-1234-123456789abc --no-daemon --sandbox workspace-write --ask-for-approval on-request"
    );
    assert_eq!(body["form"], "by_id");
    // Resume retains the original mode rather than the restart bar's requested mode, in the conversation's folder,
    // which Codex is told with `-C` (#410, the owner's ruling 49).
    assert_eq!(
        command(&app, &tab, "?for=resume").await["command"],
        format!(
            "codex resume -C '{}' 12345678-1234-1234-1234-123456789abc --no-daemon --sandbox read-only --ask-for-approval on-request",
            work.path().display()
        )
    );
    stop(&state, &tab);
}

#[tokio::test]
async fn restart_command_continues_when_no_id_is_known() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("codex"), Some("manual")).await;
    let body = command(&app, &tab, "?for=restart&mode=auto-edit").await;
    assert_eq!(
        body["command"],
        "codex resume --last --no-daemon --sandbox workspace-write --ask-for-approval on-request"
    );
    assert_eq!(body["form"], "continue_last");
    stop(&state, &tab);
}

#[tokio::test]
async fn restart_command_for_codex_names_resume_by_id() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("codex"), Some("manual")).await;
    note_chat(&state, &tab, "codex", work.path());
    let body = command(&app, &tab, "?for=restart&mode=manual").await;
    assert_eq!(
        body["command"],
        "codex resume 12345678-1234-1234-1234-123456789abc --no-daemon --sandbox read-only --ask-for-approval on-request"
    );
    assert_eq!(body["form"], "by_id");
    stop(&state, &tab);
}

#[tokio::test]
async fn the_bars_name_the_bare_command_on_a_powershell_profile() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create_on(&app, "pwsh", work.path(), Some("codex"), Some("manual")).await;
    note_chat(&state, &tab, "codex", work.path());
    assert_eq!(
        command(&app, &tab, "?for=restart&mode=auto-edit").await["command"],
        "codex resume 12345678-1234-1234-1234-123456789abc --no-daemon --sandbox workspace-write --ask-for-approval on-request"
    );
    assert_eq!(
        command(&app, &tab, "?for=resume").await["command"],
        format!(
            "codex resume -C '{}' 12345678-1234-1234-1234-123456789abc --no-daemon --sandbox read-only --ask-for-approval on-request",
            work.path().display()
        )
    );
    stop(&state, &tab);
}

/// stackade-reviewer on `9bc7a698` (#410): `?for=restart` with no mode is what `POST .../restart` with no mode runs, the
/// tab's harness as it was launched, with none, never refused for wanting one.
#[tokio::test]
async fn restart_command_with_no_mode_is_the_launch_without_one() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("codex"), None).await;
    note_chat(&state, &tab, "codex", work.path());
    let body = command(&app, &tab, "?for=restart").await;
    stop(&state, &tab);
    assert_eq!(
        body["command"],
        "codex resume 12345678-1234-1234-1234-123456789abc --no-daemon"
    );
    assert_eq!(body["form"], "by_id");
}

#[tokio::test]
async fn restart_command_is_refused_without_the_bearer() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path(), |_| true));
    let mut request = api("GET", "/v1/sessions/unknown/resume-command?for=restart&mode=plan", None);
    request.headers_mut().remove(header::AUTHORIZATION);
    assert_eq!(app.oneshot(request).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn resume_command_without_for_is_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("codex"), Some("manual")).await;
    note_chat(&state, &tab, "codex", work.path());
    let body = command(&app, &tab, "").await;
    assert_eq!(
        body["command"],
        format!(
            "cd '{0}' && codex resume -C '{0}' 12345678-1234-1234-1234-123456789abc --sandbox read-only --ask-for-approval on-request",
            work.path().display()
        )
    );
    assert_eq!(body["form"], "by_id");
    stop(&state, &tab);
}

#[tokio::test]
async fn restart_refuses_a_plain_shell_without_killing_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), None, None).await;
    let old = state.session(&tab).unwrap();

    let res = restart(&app, &tab, "plan").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(json_of(res).await["reason"], "Only an agent terminal has a mode.");
    // The same process is still in the map and still running; the row did not change.
    assert!(Arc::ptr_eq(&old, &state.session(&tab).unwrap()));
    assert!(!old.has_exited());
    let row = sessions(&app).await["sessions"][0].clone();
    assert_eq!(row["state"]["kind"], "running");
    assert!(row["mode"].is_null());
    stop(&state, &tab);
}

#[tokio::test]
async fn restart_refuses_an_agent_that_is_not_installed_without_killing_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // Installed when the session starts, gone when the restart looks.
    static INSTALLED: AtomicBool = AtomicBool::new(true);
    let state = state_in(home.path(), |_| INSTALLED.load(Ordering::SeqCst));
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("claude"), Some("manual")).await;
    let old = state.session(&tab).unwrap();
    INSTALLED.store(false, Ordering::SeqCst);

    let res = restart(&app, &tab, "plan").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(
        json_of(res).await["reason"],
        "Claude Code isn't installed or isn't on PATH."
    );
    assert!(Arc::ptr_eq(&old, &state.session(&tab).unwrap()));
    assert!(!old.has_exited());
    let row = sessions(&app).await["sessions"][0].clone();
    assert_eq!(row["state"]["kind"], "running");
    assert_eq!(row["mode"], "manual");
    stop(&state, &tab);
}

#[tokio::test]
async fn restart_unknown_tab_is_404() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path(), |_| true));
    assert_eq!(restart(&app, "nope", "plan").await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn restart_starts_a_new_process_in_the_same_row_in_the_new_mode() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("claude"), Some("manual")).await;
    let other = create(&app, work.path(), None, None).await;
    // Each tab's current project is found beside its start (#524): the untouched row is read once it has it.
    let started_at = std::time::Instant::now();
    let before = loop {
        let list = sessions(&app).await;
        if list["sessions"][1].get("current_project").is_some() {
            break list;
        }
        assert!(
            started_at.elapsed() < std::time::Duration::from_secs(10),
            "the tab never named its project: {list}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    };
    let old = state.session(&tab).unwrap();

    let res = restart(&app, &tab, "bypass").await;
    assert_eq!(res.status(), StatusCode::OK);
    let started = json_of(res).await;
    assert_eq!(started["tab_id"], tab.as_str());
    assert!(started.get("terminal_id").is_none());

    let after = sessions(&app).await;
    let rows = after["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["tab_id"], tab.as_str());
    assert_eq!(rows[0]["name"], before["sessions"][0]["name"]);
    assert_eq!(rows[0]["mode"], "bypass");
    assert_eq!(rows[0]["state"]["kind"], "running");
    assert_eq!(rows[1], before["sessions"][1]);
    // A new process is in the map under the same id.
    assert!(!Arc::ptr_eq(&old, &state.session(&tab).unwrap()));
    assert_eq!(state.live_session_count(), 2);

    // The old process is killed; its exit must not mark the new run Exited.
    let start = Instant::now();
    while !old.has_exited() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the old process never exited"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(sessions(&app).await["sessions"][0]["state"]["kind"], "running");
    stop(&state, &tab);
    stop(&state, &other);
}

/// Waits until `session`'s reader has folded a C, D or A mark past `epoch`, and answers how many it has then.
#[cfg(windows)]
async fn marks_past(session: &stackade_core::pty::Session, epoch: u64) -> u64 {
    let start = Instant::now();
    while session.command_epoch() <= epoch {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "no mark past {epoch}; screen: {:?}",
            session.peek(24)
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // The D and the A of one prompt may come in two reads.
    tokio::time::sleep(Duration::from_millis(300)).await;
    session.command_epoch()
}

/// #554: a prompt the replaced process reaches once a Restart moved the row on comes through that process's own reader
/// and mark callback, and is no prompt of the new process: its row stays with no command state. The row moves on here
/// as a Restart moves it (`begin_restart`, before the old process is killed), with the old shell still there to print.
#[cfg(windows)]
#[tokio::test]
async fn a_replaced_shells_late_prompt_never_reaches_the_new_processs_row() {
    use stackade_protocol::api::CommandState;
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // With no arguments of its own: integration takes no other cmd.
    let cmd = Profile {
        shell_integration: true,
        ..common::family_profile("cmd", vec!["cmd.exe".into()], ShellFamily::Cmd)
    };
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![cmd],
    );
    let app = router(state.clone());
    let tab = create_on(&app, "cmd", work.path(), None, None).await;
    let old = state.session(&tab).unwrap();
    let command = || state.registry().row(&tab).unwrap().command;
    let mut epoch = marks_past(&old, 0).await;
    let first = command();
    assert!(matches!(first, CommandState::Prompt { .. }), "{first:?}");
    // While the row is this process's, an empty Enter reaches it as a new prompt.
    old.write_input(b"\r".to_vec());
    epoch = marks_past(&old, epoch).await;
    let second = command();
    assert!(matches!(second, CommandState::Prompt { .. }), "{second:?}");
    assert_ne!(second, first);

    state.registry().begin_restart(&tab, None).unwrap();
    // Two prompts: the reader takes one read at a time, so once the second's marks are in, the callback has had the
    // first's.
    for _ in 0..2 {
        old.write_input(b"\r".to_vec());
        epoch = marks_past(&old, epoch).await;
    }
    assert_eq!(command(), CommandState::Unknown);
    old.force_kill();
}

/// #748: a size that no window has would only take memory, and a start that can't get it ends the whole app. Refused before
/// anything is touched, so a refused Restart leaves the old process running.
#[tokio::test]
async fn a_start_larger_than_a_terminal_can_be_is_refused_and_changes_nothing() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let tab = create(&app, work.path(), Some("claude"), Some("manual")).await;
    let process = state.session(&tab).unwrap().pid();
    let before = sessions(&app).await;
    let refused = |path: String, cols: u16, rows: u16| {
        let app = app.clone();
        let body = serde_json::json!({ "cols": cols, "rows": rows });
        async move {
            let res = app.oneshot(api("POST", &path, Some(body))).await.unwrap();
            assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{path} at {cols}x{rows}");
            let text = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
            assert_eq!(text, "A terminal can have at most 2000 columns and 1000 rows.");
        }
    };
    for (cols, rows) in [(2001, 24), (80, 1001)] {
        refused("/v1/sessions".into(), cols, rows).await;
        refused("/v1/shell-panel".into(), cols, rows).await;
        refused(format!("/v1/sessions/{tab}/restart"), cols, rows).await;
        assert_eq!(sessions(&app).await, before);
        assert_eq!(state.live_session_count(), 1);
        assert_eq!(state.session(&tab).unwrap().pid(), process);
        assert!(!state.session(&tab).unwrap().has_exited());
    }
    state.session(&tab).unwrap().force_kill();
    wait_until_stopped(&app, &tab).await;
    let before = sessions(&app).await;
    refused(format!("/v1/sessions/{tab}/resume"), 2001, 24).await;
    assert_eq!(sessions(&app).await, before);
    let largest = serde_json::json!({ "cols": 2000, "rows": 1000, "profile_id": "sleeper" });
    let (status, text) = try_create(&app, largest).await;
    assert_eq!(status, StatusCode::OK, "{text}");
    let created: serde_json::Value = serde_json::from_str(&text).unwrap();
    stop(&state, created["tab_id"].as_str().unwrap());
}

#[tokio::test]
async fn a_setup_result_on_create_lists_back_and_a_restart_clears_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let state = state_in(home.path(), |_| true);
    let app = router(state.clone());
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "sleeper", "cwd": work.path().to_string_lossy(),
        "agent": "claude", "mode": "manual",
        "setup": {"tab_id": "t-setup", "outcome": {"kind": "failed", "code": 1}},
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let tab = json_of(res).await["tab_id"].as_str().unwrap().to_string();
    let listed = sessions(&app).await;
    assert_eq!(
        listed["sessions"][0]["setup"],
        serde_json::json!({"tab_id": "t-setup", "outcome": {"kind": "failed", "code": 1}})
    );
    assert_eq!(restart(&app, &tab, "bypass").await.status(), StatusCode::OK);
    assert!(sessions(&app).await["sessions"][0].get("setup").is_none());
    stop(&state, &tab);
}
