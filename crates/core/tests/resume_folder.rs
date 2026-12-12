//! #410, the owner's rulings 47 to 51: each supported harness's Resume starts in the conversation's own folder, which
//! the history recorder stores, never the folder the harness's last hook reported. History's "Copy resume command",
//! the tab's Resume and #450's typed line all read that one folder.
//!
//! Each test opens a tab, posts the hook bodies a harness sends through the hook route, and reads the folder the
//! conversation's resume command goes to (`GET /v1/history/{agent}/{id}/resume-command`).

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
const CLAUDE_ID: &str = "resume-folder-410";
const CODEX_ID: &str = "019b0000-0000-7000-8000-000000000410";
const AGY_ID: &str = "00000000-0000-4000-8000-000000000410";

/// A shell that stays up until it is killed: the tab the harness's hooks name.
fn shell() -> Profile {
    Profile {
        id: "shell".into(),
        name: "shell".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    }
}

fn state_in(home: &Path) -> AppState {
    common::tie_children_to_test();
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![shell()],
    )
    .with_agent_check(|_| true)
    .with_codex_version(None)
}

fn request(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

async fn json_of(res: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null)
}

/// Opens a tab in `cwd` and returns its id.
async fn open(app: &axum::Router, cwd: &Path) -> String {
    let body = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "shell", "cwd": cwd.to_string_lossy() });
    let res = app
        .clone()
        .oneshot(
            request("POST", "/v1/sessions")
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await["tab_id"].as_str().unwrap().to_string()
}

/// Posts one hook body of `agent` for `tab`, as the bridge does (`event` is agy's `--event`, which the bridge adds).
async fn hook(app: &axum::Router, agent: &str, tab: &str, body: serde_json::Value) {
    let req = request("POST", "/v1/hook")
        .header("x-marshell-role", "event")
        .header("x-marshell-agent", agent)
        .header("x-marshell-tab", tab)
        .header("x-marshell-version", "0.0.0")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert!(res.status().is_success(), "hook refused: {}", res.status());
}

/// Claude Code's body for `event`, in `cwd`, with its transcript at `transcript`.
fn claude(event: &str, cwd: &Path, transcript: &Path) -> serde_json::Value {
    serde_json::json!({
        "hook_event_name": event,
        "session_id": CLAUDE_ID,
        "transcript_path": transcript.to_string_lossy(),
        "cwd": cwd.to_string_lossy(),
    })
}

/// Claude Code's name for a project folder, written out for these paths: every character but an ASCII letter or digit
/// becomes `-` (`C:\Users\x` is `C--Users-x`).
fn project_name(dir: &Path) -> String {
    dir.to_string_lossy()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// A transcript of Claude Code's conversation filed under `dir`'s project, as Claude Code files it.
fn claude_transcript(claude_home: &Path, dir: &Path) -> std::path::PathBuf {
    let folder = claude_home.join("projects").join(project_name(dir));
    std::fs::create_dir_all(&folder).unwrap();
    let transcript = folder.join(format!("{CLAUDE_ID}.jsonl"));
    std::fs::write(&transcript, "{}\n").unwrap();
    transcript
}

/// Polls until the conversation's resume command is there and `done` holds for it, or fails with the last answer.
async fn resume_command(app: &axum::Router, agent: &str, id: &str, done: impl Fn(&str) -> bool) -> String {
    let start = Instant::now();
    loop {
        let res = app
            .clone()
            .oneshot(
                request("GET", &format!("/v1/history/{agent}/{id}/resume-command"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let answer = json_of(res).await;
        let command = answer["command"].as_str().unwrap_or_default().to_string();
        if status == StatusCode::OK && done(&command) {
            return command;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "never: the command of {agent} {id}: {status} {answer}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `cd '<dir>' && `, the start of a POSIX profile's copied line for `dir`.
fn cd_into(dir: &Path) -> String {
    format!("cd '{}' && ", dir.to_string_lossy())
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

/// Claude Code's Bash tool ran `cd src`: its later hooks report the subfolder, while its transcript stays filed under
/// the project. Resume goes to the project.
#[tokio::test]
async fn claude_codes_resume_goes_to_its_project_after_a_cd_into_a_subfolder() {
    let home = tempfile::tempdir().unwrap();
    let claude_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let sub = work.path().join("src");
    std::fs::create_dir(&sub).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, work.path()).await;
    let transcript = claude_transcript(claude_home.path(), work.path());

    hook(&app, "claude", &tab, claude("SessionStart", work.path(), &transcript)).await;
    hook(&app, "claude", &tab, claude("Stop", &sub, &transcript)).await;
    let command = resume_command(&app, "claude", CLAUDE_ID, |c| c.contains("--resume")).await;
    stop(&st, &tab);
    assert!(
        command.starts_with(&cd_into(work.path())),
        "Resume doesn't go to the project: {command}"
    );
}

/// Claude Code's `/cd sub` refiles the transcript under `sub`'s project, and its SessionEnd names the new file. A later
/// `claude --resume` from another folder sends a SessionStart naming a transcript under that folder's project, which
/// doesn't exist: neither its folder nor its path is taken. Resume goes to `sub`, and finds the conversation there.
#[tokio::test]
async fn claude_codes_resume_follows_a_slash_cd_and_never_a_resumed_starts_folder() {
    let home = tempfile::tempdir().unwrap();
    let claude_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let sub = work.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, work.path()).await;
    let first = claude_transcript(claude_home.path(), work.path());

    hook(&app, "claude", &tab, claude("SessionStart", work.path(), &first)).await;
    let moved = claude_transcript(claude_home.path(), &sub);
    std::fs::remove_file(&first).unwrap();
    hook(&app, "claude", &tab, claude("SessionEnd", &sub, &moved)).await;
    let mut resumed = claude(
        "SessionStart",
        other.path(),
        &claude_home
            .path()
            .join("projects")
            .join(project_name(other.path()))
            .join(format!("{CLAUDE_ID}.jsonl")),
    );
    resumed["source"] = "resume".into();
    hook(&app, "claude", &tab, resumed).await;
    let command = resume_command(&app, "claude", CLAUDE_ID, |c| c.contains("--resume")).await;
    stop(&st, &tab);
    assert!(
        command.starts_with(&cd_into(&sub)),
        "Resume doesn't go to the folder /cd moved to: {command}"
    );
}

/// Codex's hooks may report a tool's folder; the thread's own is the rollout's `session_meta.payload.cwd`. Resume goes
/// there, and tells Codex so with `-C`, so its "Working directory" picker never appears (the owner's ruling 49).
#[tokio::test]
async fn codexs_resume_goes_to_its_rollouts_folder_and_says_so_with_dash_c() {
    let home = tempfile::tempdir().unwrap();
    let codex_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let sub = work.path().join("tool");
    std::fs::create_dir(&sub).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, &sub).await;
    let day = codex_home.path().join("sessions").join("2026").join("12").join("12");
    std::fs::create_dir_all(&day).unwrap();
    let rollout = day.join(format!("rollout-2026-12-12T10-00-00-{CODEX_ID}.jsonl"));
    let meta = serde_json::json!({
        "type": "session_meta",
        "payload": { "id": CODEX_ID, "cwd": work.path().to_string_lossy(), "originator": "codex_cli_rs" },
    });
    std::fs::write(&rollout, format!("{meta}\n")).unwrap();

    let body = serde_json::json!({
        "hook_event_name": "SessionStart",
        "session_id": CODEX_ID,
        "transcript_path": rollout.to_string_lossy(),
        "cwd": sub.to_string_lossy(),
    });
    hook(&app, "codex", &tab, body).await;
    let command = resume_command(&app, "codex", CODEX_ID, |c| c.contains("resume")).await;
    stop(&st, &tab);
    assert!(
        command.starts_with(&cd_into(work.path())),
        "Resume doesn't go to the rollout's folder: {command}"
    );
    assert!(
        command.ends_with(&format!(
            "codex resume -C '{}' {CODEX_ID}",
            work.path().to_string_lossy()
        )),
        "Codex isn't told its folder: {command}"
    );
}

/// agy's hooks name no folder. Its cache maps each workspace to its latest conversation: Resume goes to the workspace
/// that maps to this one, not the folder the tab is in (the owner's ruling 50).
#[tokio::test]
async fn antigravitys_resume_goes_to_the_workspace_its_cache_maps_to_the_conversation() {
    let home = tempfile::tempdir().unwrap();
    let gemini = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, elsewhere.path()).await;
    let root = gemini.path().join("antigravity-cli");
    let logs = root.join("brain").join(AGY_ID).join(".system_generated").join("logs");
    std::fs::create_dir_all(&logs).unwrap();
    let transcript = logs.join("transcript_full.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    std::fs::create_dir_all(root.join("cache")).unwrap();
    let cache = serde_json::json!({
        elsewhere.path().to_string_lossy(): "00000000-0000-4000-8000-0000000000ff",
        work.path().to_string_lossy(): AGY_ID,
    });
    std::fs::write(root.join("cache").join("last_conversations.json"), cache.to_string()).unwrap();

    let body = serde_json::json!({
        "hook_event_name": "PreToolUse",
        "conversationId": AGY_ID,
        "transcriptPath": transcript.to_string_lossy(),
        "workspacePaths": [],
    });
    names_harness(&st, &tab, "antigravity", AGY_ID);
    hook(&app, "antigravity", &tab, body).await;
    until("the history index knows agy's conversation", || {
        st.history().latest_for_tab_of(&tab, "antigravity").is_some()
    })
    .await;
    // History lists no agy conversation: the tab's Resume is where its folder shows.
    stop(&st, &tab);
    let plan = plan_of(&app, &tab).await;
    assert_eq!(plan["start"]["kind"], "harness", "{plan}");
    assert_eq!(plan["directory"], work.path().to_string_lossy().as_ref(), "{plan}");
    assert!(
        plan["start"]["command"]
            .as_str()
            .is_some_and(|c| c.ends_with(&format!("--conversation {AGY_ID}"))),
        "{plan}"
    );
}

/// The foreground watcher names a harness it sees in front of the shell (#406); no test may run a program named like
/// one (SCOPE.md), and this stand-in shell sends no Executed mark, so a hook alone can't name it (#478). The watcher's
/// naming is stood in for by the report a tab the watcher can't read takes (a WSL tab's), before any hook.
fn names_harness(st: &AppState, tab: &str, agent: &str, session: &str) {
    st.registry().report_harness(
        tab,
        marshell_core::registry::HarnessReport::Running {
            agent,
            session_id: Some(session),
            dir: None,
        },
    );
}

/// Polls until `done` holds, or fails with `what`.
async fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `GET /v1/sessions/{tab}/resume-plan` once the tab has stopped, and its 200 answer.
async fn plan_of(app: &axum::Router, tab: &str) -> serde_json::Value {
    let start = Instant::now();
    loop {
        let res = app
            .clone()
            .oneshot(
                request("GET", &format!("/v1/sessions/{tab}/resume-plan"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let status = res.status();
        let answer = json_of(res).await;
        if status == StatusCode::OK {
            return answer;
        }
        // A tab that is still stopping answers "It is already running."
        assert!(start.elapsed() < Duration::from_secs(10), "no plan: {status} {answer}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// `POST /v1/sessions/{tab}/resume`: its status and body.
async fn resume(app: &axum::Router, tab: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/sessions/{tab}/resume"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"cols":80,"rows":24}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    (status, json_of(res).await)
}

async fn row(app: &axum::Router, tab: &str) -> serde_json::Value {
    let res = app
        .clone()
        .oneshot(request("GET", "/v1/sessions").body(Body::empty()).unwrap())
        .await
        .unwrap();
    json_of(res).await["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap()
}

/// The conversation's folder is gone: the bar says so and offers the shell in the launch directory, and Resume starts
/// that shell, never the harness anywhere else (#410).
#[tokio::test]
async fn a_conversation_whose_folder_is_gone_resumes_as_the_shell_in_the_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let claude_home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let project = work.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    let transcript = claude_transcript(claude_home.path(), &project);
    names_harness(&st, &tab, "claude", CLAUDE_ID);
    hook(&app, "claude", &tab, claude("SessionStart", &project, &transcript)).await;
    until("the history index knows the conversation", || {
        st.history().latest_for_tab_of(&tab, "claude").is_some()
    })
    .await;
    st.session(&tab).unwrap().force_kill();
    std::fs::remove_dir(&project).unwrap();

    let plan = plan_of(&app, &tab).await;
    let (status, body) = resume(&app, &tab).await;
    let resumed = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["gone"], project.to_string_lossy().as_ref(), "{plan}");
    assert_eq!(plan["directory"], launch.path().to_string_lossy().as_ref(), "{plan}");
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        resumed["current_dir"],
        launch.path().to_string_lossy().as_ref(),
        "{resumed}"
    );
    assert!(resumed["harness"].is_null(), "{resumed}");
}

/// A reported directory is untrusted (ADR 0008): a shell tab whose last current directory is a network share is never
/// started there, and its bar says why.
#[tokio::test]
async fn a_shell_whose_current_directory_is_a_network_share_is_never_started_there() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    let share = r"\\server.invalid\share\work";
    let generation = st.registry().generation(&tab).unwrap();
    st.registry().report_dir(&tab, generation, share);
    until("the tab is in the share", || {
        st.registry().current_dir(&tab).as_deref() == Some(share)
    })
    .await;
    st.session(&tab).unwrap().force_kill();
    until("the tab stopped", || {
        st.registry()
            .row(&tab)
            .is_some_and(|r| r.state != marshell_protocol::api::SessionState::Running)
    })
    .await;

    let plan = app
        .clone()
        .oneshot(
            request("GET", &format!("/v1/sessions/{tab}/resume-plan"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let plan_status = plan.status();
    let plan = json_of(plan).await;
    let (status, body) = resume(&app, &tab).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan_status, StatusCode::CONFLICT, "{plan}");
    assert!(plan["reason"].as_str().is_some_and(|r| r.contains("network")), "{plan}");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_ne!(after["state"]["kind"], "running", "{after}");
}

/// The route sits behind the token, as every route does.
#[tokio::test]
async fn the_resume_plan_is_refused_without_the_bearer() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path()));
    let res = app
        .oneshot(
            Request::builder()
                .uri("/v1/sessions/t1/resume-plan")
                .header(header::HOST, format!("127.0.0.1:{PORT}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}
