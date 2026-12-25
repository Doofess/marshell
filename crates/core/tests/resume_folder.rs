//! #410, the owner's rulings 47 to 51: each supported harness's Resume starts in the conversation's own folder, which
//! the history recorder stores, never the folder the harness's last hook reported. History's "Copy resume command",
//! and the tab's Resume read that one folder.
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

/// marshell-reviewer's Important 1 on `d99cfc62`: Command Prompt can't pass a folder that needs quoting, so on a Command
/// Prompt profile Codex is never told its folder with `-C`, which made every path below refuse. History's "Copy resume
/// command", the tab's copied line, the bar's plan and `?for=resume`, History's Open in new tab and the tab's Resume all
/// start Codex by its conversation's id, in a folder whose name has a space.
#[tokio::test]
async fn codex_on_command_prompt_resumes_by_id_alone_on_every_path() {
    let home = tempfile::tempdir().unwrap();
    let codex_home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let work = base.path().join("my project");
    std::fs::create_dir(&work).unwrap();
    let cmd = Profile {
        id: "cmd".into(),
        name: "Command Prompt".into(),
        family: ShellFamily::Cmd,
        ..shell()
    };
    common::tie_children_to_test();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![cmd],
    )
    .with_agent_check(|_| true)
    // Command Prompt's line names the harness's file (#543).
    .with_agent_path(|command| Some(format!(r"C:\tools\{command}.exe").into()))
    .with_codex_version(None);
    let app = router(st.clone());
    // A tab launched as Codex, whose copied line is the tab's own.
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "cmd", "cwd": work.to_string_lossy(), "agent": "codex",
    });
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
    let tab = json_of(res).await["tab_id"].as_str().unwrap().to_string();
    let rollout = codex_rollout(codex_home.path(), &work);
    let start = serde_json::json!({
        "hook_event_name": "SessionStart",
        "session_id": CODEX_ID,
        "transcript_path": rollout.to_string_lossy(),
        "cwd": work.to_string_lossy(),
    });
    hook(&app, "codex", &tab, start).await;
    let copied = resume_command(&app, "codex", CODEX_ID, |c| c.contains("resume")).await;
    let (status, line) = get(&app, &format!("/v1/sessions/{tab}/resume-command")).await;
    assert_eq!(status, StatusCode::OK, "the tab's copied line: {line}");
    st.session(&tab).unwrap().force_kill();
    let plan = plan_of(&app, &tab).await;
    let (status, bar) = get(&app, &format!("/v1/sessions/{tab}/resume-command?for=resume")).await;
    assert_eq!(status, StatusCode::OK, "?for=resume: {bar}");
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/history/codex/{CODEX_ID}/resume"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"cols":80,"rows":24}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let opened_status = res.status();
    let opened = json_of(res).await;
    if let Some(new_tab) = opened["tab_id"].as_str() {
        stop(&st, new_tab);
    }
    let (status, resumed) = resume(&app, &tab).await;
    stop(&st, &tab);
    let by_id = format!(r"C:\tools\codex.exe resume {CODEX_ID}");
    assert!(copied.ends_with(&by_id), "History's copied line: {copied}");
    assert!(line["command"].as_str().is_some_and(|c| c.ends_with(&by_id)), "{line}");
    assert_eq!(plan["start"]["kind"], "harness", "{plan}");
    assert!(
        plan["start"]["command"].as_str().is_some_and(|c| c.starts_with(&by_id)),
        "{plan}"
    );
    assert!(bar["command"].as_str().is_some_and(|c| c.starts_with(&by_id)), "{bar}");
    assert_eq!(opened_status, StatusCode::OK, "History's Open in new tab: {opened}");
    assert_eq!(status, StatusCode::OK, "Resume: {resumed}");
}

/// A Codex rollout whose thread's own folder is `dir`, as Codex files it under `codex_home`.
fn codex_rollout(codex_home: &Path, dir: &Path) -> std::path::PathBuf {
    let day = codex_home.join("sessions").join("2026").join("12").join("12");
    std::fs::create_dir_all(&day).unwrap();
    let rollout = day.join(format!("rollout-2026-12-12T10-00-00-{CODEX_ID}.jsonl"));
    let meta = serde_json::json!({
        "type": "session_meta",
        "payload": { "id": CODEX_ID, "cwd": dir.to_string_lossy(), "originator": "codex_cli_rs" },
    });
    std::fs::write(&rollout, format!("{meta}\n")).unwrap();
    rollout
}

/// `GET path`: its status and body.
async fn get(app: &axum::Router, path: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(request("GET", path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    (status, json_of(res).await)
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

/// The network share a stopped tab's directory is in, in these tests (ADR 0008: never opened).
const SHARE: &str = r"\\server.invalid\share\work";

/// Moves the running tab's current directory to `dir`, as its shell's report does, then stops it.
async fn moved_then_stopped(st: &AppState, tab: &str, dir: &str) {
    let generation = st.registry().generation(tab).unwrap();
    st.registry().report_dir(tab, generation, dir);
    until("the tab is in its directory", || {
        st.registry().current_dir(tab).as_deref() == Some(dir)
    })
    .await;
    st.session(tab).unwrap().force_kill();
    until("the tab stopped", || {
        st.registry()
            .row(tab)
            .is_some_and(|r| r.state != marshell_protocol::api::SessionState::Running)
    })
    .await;
}

/// `GET /v1/sessions/{tab}/resume-plan` once: its status and body.
async fn plan_answer(app: &axum::Router, tab: &str) -> (StatusCode, serde_json::Value) {
    get(app, &format!("/v1/sessions/{tab}/resume-plan")).await
}

/// A reported directory is untrusted (ADR 0008), and the owner's ruling 20 on #410 treats a network location like a
/// gone directory: a shell tab whose last current directory is a network share is never started there. The bar says
/// it is a network location Marshell won't open, and Resume starts the shell in the launch directory. (Before ruling
/// 20 the whole Resume was refused.)
#[tokio::test]
async fn a_shell_whose_current_directory_is_a_network_share_starts_in_its_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    moved_then_stopped(&st, &tab, SHARE).await;

    let (plan_status, plan) = plan_answer(&app, &tab).await;
    let (status, body) = resume(&app, &tab).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan_status, StatusCode::OK, "{plan}");
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], launch.path().to_string_lossy().as_ref(), "{plan}");
    assert!(plan["gone"].is_null(), "a share isn't gone: {plan}");
    assert_eq!(
        plan["note"],
        format!(
            "{SHARE} is a network location, which Marshell won't open, so Resume opens the shell in the directory it \
             started in."
        ),
        "{plan}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        after["current_dir"],
        launch.path().to_string_lossy().as_ref(),
        "{after}"
    );
}

/// Ruling 20, and the reviewer's Minor on `gone_sentence`: when the launch directory can't be used either, Resume is
/// refused with one sentence that names both directories and why, and nothing starts.
#[tokio::test]
async fn a_share_and_a_gone_launch_directory_are_both_named_and_nothing_starts() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    std::fs::create_dir(&launch).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, &launch).await;
    moved_then_stopped(&st, &tab, SHARE).await;
    std::fs::remove_dir(&launch).unwrap();

    let (plan_status, plan) = plan_answer(&app, &tab).await;
    let (status, body) = resume(&app, &tab).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    let both = format!(
        "{SHARE} is a network location, which Marshell won't open, and the directory it started in, {}, no longer \
         exists.",
        launch.display()
    );
    assert_eq!(plan_status, StatusCode::CONFLICT, "{plan}");
    assert_eq!(plan["reason"], both.as_str(), "{plan}");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["reason"], both.as_str(), "{body}");
    assert_ne!(after["state"]["kind"], "running", "{after}");
}

/// The reviewer's Minor on `gone_sentence`: a current directory and a launch directory that are both gone are both
/// named, as directories.
#[tokio::test]
async fn a_gone_current_and_a_gone_launch_directory_are_both_named() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    let current = base.path().join("current");
    std::fs::create_dir(&launch).unwrap();
    std::fs::create_dir(&current).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, &launch).await;
    moved_then_stopped(&st, &tab, &current.to_string_lossy()).await;
    std::fs::remove_dir(&launch).unwrap();
    std::fs::remove_dir(&current).unwrap();

    let (plan_status, plan) = plan_answer(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan_status, StatusCode::CONFLICT, "{plan}");
    assert_eq!(
        plan["reason"],
        format!(
            "Its directory {} and the directory it started in, {}, no longer exist.",
            current.display(),
            launch.display()
        ),
        "{plan}"
    );
}

/// The owner's ruling 18 on #410 (marshell-reviewer's Important 2 on `d99cfc62`): a shell tab ran Claude Code, whose
/// conversation is gone (Marshell holds a copy, Claude Code's own file went). Resume isn't refused: one sentence says
/// so, and the shell starts in the tab's last current directory.
#[tokio::test]
async fn a_shell_tab_whose_harness_lost_its_conversation_offers_the_shell_where_it_was() {
    let home = tempfile::tempdir().unwrap();
    let claude_home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let current = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    let transcript = claude_transcript(claude_home.path(), current.path());
    names_harness(&st, &tab, "claude", CLAUDE_ID);
    hook(
        &app,
        "claude",
        &tab,
        claude("SessionStart", current.path(), &transcript),
    )
    .await;
    until("the history index knows the conversation", || {
        st.history().latest_for_tab_of(&tab, "claude").is_some()
    })
    .await;
    let meta = st.history().latest_for_tab_of(&tab, "claude").unwrap();
    marshell_core::history::archive::copy_transcript(home.path(), &meta).unwrap();
    std::fs::remove_file(&transcript).unwrap();
    moved_then_stopped(&st, &tab, &current.path().to_string_lossy()).await;

    let plan = plan_of(&app, &tab).await;
    let (status, body) = resume(&app, &tab).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], current.path().to_string_lossy().as_ref(), "{plan}");
    assert_eq!(
        plan["note"], "Claude Code no longer has this conversation, so Resume opens the shell.",
        "{plan}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(after["harness"].is_null(), "{after}");
    assert_eq!(
        after["current_dir"],
        current.path().to_string_lossy().as_ref(),
        "{after}"
    );
}

/// Ruling 18: a shell tab ran Codex, which is no longer installed. One sentence says so, and the shell starts in the
/// tab's last current directory.
#[tokio::test]
async fn a_shell_tab_whose_harness_is_uninstalled_offers_the_shell_where_it_was() {
    let home = tempfile::tempdir().unwrap();
    let codex_home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    common::tie_children_to_test();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![shell()],
    )
    .with_agent_check(|_| false)
    .with_codex_version(None);
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    let rollout = codex_rollout(codex_home.path(), work.path());
    names_harness(&st, &tab, "codex", CODEX_ID);
    let start = serde_json::json!({
        "hook_event_name": "SessionStart",
        "session_id": CODEX_ID,
        "transcript_path": rollout.to_string_lossy(),
        "cwd": work.path().to_string_lossy(),
    });
    hook(&app, "codex", &tab, start).await;
    until("the history index knows the conversation", || {
        st.history().latest_for_tab_of(&tab, "codex").is_some()
    })
    .await;
    moved_then_stopped(&st, &tab, &work.path().to_string_lossy()).await;

    let plan = plan_of(&app, &tab).await;
    let (status, body) = resume(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], work.path().to_string_lossy().as_ref(), "{plan}");
    assert_eq!(
        plan["note"], "Codex isn't installed or isn't on PATH, so Resume opens the shell.",
        "{plan}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The owner's ruling 19 on #410: the watcher saw Claude Code in a shell tab, but no conversation was ever recorded for
/// the tab. Resume is "otherwise", the shell in its last current directory: it never runs `claude --continue`, which
/// could bring back another tab's conversation.
#[tokio::test]
async fn a_shell_tab_whose_harness_recorded_no_conversation_offers_the_shell() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let current = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    names_harness(&st, &tab, "claude", CLAUDE_ID);
    until("the row names the harness", || {
        st.registry()
            .row(&tab)
            .is_some_and(|r| r.harness.as_deref() == Some("claude"))
    })
    .await;
    moved_then_stopped(&st, &tab, &current.path().to_string_lossy()).await;

    let plan = plan_of(&app, &tab).await;
    let (status, body) = resume(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], current.path().to_string_lossy().as_ref(), "{plan}");
    assert!(plan["note"].is_null(), "{plan}");
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The owner's ruling 17 on #410: the click works the plan out again, and refuses when it differs from what the bar
/// showed, starting nothing. Here the conversation's directory went between the bar and the click. A click that sends
/// what the bar shows now starts it; one that sends nothing starts the plan as it is (before #415).
#[tokio::test]
async fn a_click_refuses_when_the_plan_changed_since_the_bar_showed_it() {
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
    let shown = plan_of(&app, &tab).await;
    assert_eq!(shown["start"]["kind"], "harness", "{shown}");
    std::fs::remove_dir(&project).unwrap();

    let (status, body) = resume_showing(&app, &tab, Some(&shown)).await;
    let after = row(&app, &tab).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(
        body["reason"], "The Resume command changed. Check the bar and try again.",
        "{body}"
    );
    assert_ne!(after["state"]["kind"], "running", "{after}");
    let now = plan_of(&app, &tab).await;
    assert_eq!(now["start"]["kind"], "shell", "{now}");
    let (status, body) = resume_showing(&app, &tab, Some(&now)).await;
    stop(&st, &tab);
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// `POST /v1/sessions/{tab}/resume` with what the bar showed (`shown`, none when absent): its status and body.
async fn resume_showing(
    app: &axum::Router,
    tab: &str,
    shown: Option<&serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut body = serde_json::json!({ "cols": 80, "rows": 24 });
    if let Some(shown) = shown {
        body["shown"] = shown.clone();
    }
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/sessions/{tab}/resume"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    (status, json_of(res).await)
}

/// Stands in for "Open in system terminal"'s console: no window opens in a test, and an open that gets this far fails.
fn no_console(
    _: &[String],
    _: &[(String, String)],
    _: Option<&std::ffi::OsStr>,
    _: &Path,
) -> std::io::Result<marshell_core::outside::ConsoleProbe> {
    Err(std::io::Error::other("no console opens in a test"))
}

/// Opens a tab of the profile `profile` in `cwd`, launched as `agent` when there is one, and returns its id.
async fn open_as(app: &axum::Router, profile: &str, agent: Option<&str>, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile, "cwd": cwd.to_string_lossy(), "agent": agent,
    });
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

/// `POST /v1/sessions/{tab}/open-outside`: its status and body.
async fn open_outside(app: &axum::Router, tab: &str) -> (StatusCode, serde_json::Value) {
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/sessions/{tab}/open-outside"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    (status, json_of(res).await)
}

/// The owner's ruling 32 on #410 (marshell-reviewer's Important A on `ab98c3ff`): a shell's last directory with no
/// Windows form (Git Bash's `/tmp`) is treated like a network location: the bar says so in the ruling's words, and
/// Resume starts the shell in the launch directory. (Before, the whole Resume was refused.)
#[tokio::test]
async fn a_shell_whose_last_directory_has_no_windows_form_starts_in_its_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    moved_then_stopped(&st, &tab, "/tmp").await;

    let (plan_status, plan) = plan_answer(&app, &tab).await;
    let (status, body) = resume_showing(&app, &tab, Some(&plan)).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan_status, StatusCode::OK, "{plan}");
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], launch.path().to_string_lossy().as_ref(), "{plan}");
    assert!(plan["gone"].is_null(), "{plan}");
    assert_eq!(
        plan["note"], "Marshell can't tell where /tmp is on this PC, so the shell opens where the tab started.",
        "{plan}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        after["current_dir"],
        launch.path().to_string_lossy().as_ref(),
        "{after}"
    );
}

/// Ruling 32, for a harness with no recorded folder: a tab launched as Claude Code recorded no conversation, so its
/// harness would start in the tab's last directory, MSYS2's `/usr/bin`, which has no Windows form. Resume offers the shell
/// in the launch directory with the ruling's sentence, never the harness anywhere else; "Open in system terminal", which
/// only opens a harness, refuses with a sentence that says why.
#[tokio::test]
async fn a_harness_whose_last_directory_has_no_windows_form_gives_the_shell_its_place() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = state_in(home.path()).with_console(no_console);
    let app = router(st.clone());
    let tab = open_as(&app, "shell", Some("claude"), launch.path()).await;
    moved_then_stopped(&st, &tab, "/usr/bin").await;

    let (plan_status, plan) = plan_answer(&app, &tab).await;
    let (open_status, opened) = open_outside(&app, &tab).await;
    let (status, body) = resume_showing(&app, &tab, Some(&plan)).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan_status, StatusCode::OK, "{plan}");
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], launch.path().to_string_lossy().as_ref(), "{plan}");
    assert_eq!(
        plan["note"], "Marshell can't tell where /usr/bin is on this PC, so the shell opens where the tab started.",
        "{plan}"
    );
    assert_eq!(open_status, StatusCode::CONFLICT, "{opened}");
    assert_eq!(
        opened["reason"], "Marshell can't tell where /usr/bin is on this PC.",
        "{opened}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(after["harness"].is_null(), "{after}");
}

/// The owner's ruling 33 on #410 (marshell-reviewer's Important B on `ab98c3ff`): the bar's plan never reads a WSL
/// share, so a WSL tab's last directory shows as recorded; the click, which reads it, finds it gone and refuses under
/// ruling 17. The core remembers that for the tab: the next bar shows the shell in the launch directory with the gone
/// sentence, unread, and a click that sends it starts that shell. (Before, every click refused.) The directory is a
/// Windows drive's (`/mnt/c/...`), which needs no distro to read.
#[tokio::test]
async fn a_gone_directory_the_bar_cant_read_is_remembered_for_the_next_bar() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let project = work.path().join("project");
    std::fs::create_dir(&project).unwrap();
    let text = project.to_string_lossy().replace('\\', "/");
    let (drive, rest) = text.split_once(":/").unwrap();
    let linux = format!("/mnt/{}/{rest}", drive.to_ascii_lowercase());
    let wsl = Profile {
        id: "wsl".into(),
        name: "WSL".into(),
        family: ShellFamily::Wsl,
        ..shell()
    };
    common::tie_children_to_test();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![shell(), wsl],
    )
    .with_agent_check(|_| true)
    .with_codex_version(None);
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, launch.path()).await;
    moved_then_stopped(&st, &tab, &linux).await;
    std::fs::remove_dir(&project).unwrap();

    let (_, first) = plan_answer(&app, &tab).await;
    let (refused, why) = resume_showing(&app, &tab, Some(&first)).await;
    let (second_status, second) = plan_answer(&app, &tab).await;
    let (status, body) = resume_showing(&app, &tab, Some(&second)).await;
    stop(&st, &tab);
    assert_eq!(first["directory"], linux.as_str(), "the bar reads no share: {first}");
    assert_eq!(refused, StatusCode::CONFLICT, "{why}");
    assert_eq!(
        why["reason"], "The Resume command changed. Check the bar and try again.",
        "{why}"
    );
    assert_eq!(second_status, StatusCode::OK, "{second}");
    assert_eq!(second["start"]["kind"], "shell", "{second}");
    assert_eq!(second["gone"], linux.as_str(), "{second}");
    assert_eq!(
        second["directory"],
        launch.path().to_string_lossy().as_ref(),
        "{second}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Ruling 32 beside a gone launch directory: both are named, each with its reason, and nothing starts.
#[tokio::test]
async fn a_directory_with_no_windows_form_and_a_gone_launch_directory_are_both_named() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    std::fs::create_dir(&launch).unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, &launch).await;
    moved_then_stopped(&st, &tab, "/tmp").await;
    std::fs::remove_dir(&launch).unwrap();

    let (plan_status, plan) = plan_answer(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan_status, StatusCode::CONFLICT, "{plan}");
    assert_eq!(
        plan["reason"],
        format!(
            "Marshell can't tell where /tmp is on this PC, and the directory it started in, {}, no longer exists.",
            launch.display()
        ),
        "{plan}"
    );
}

/// A WSL tab whose directory is a Windows drive's, as `/mnt/<drive>/...` names it, which needs no distro to read.
fn wsl_state(home: &Path) -> AppState {
    let wsl = Profile {
        id: "wsl".into(),
        name: "WSL".into(),
        family: ShellFamily::Wsl,
        ..shell()
    };
    common::tie_children_to_test();
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![shell(), wsl],
    )
    .with_agent_check(|_| true)
    .with_codex_version(None)
}

/// `dir` as a WSL tab names it: `/mnt/c/...`.
fn on_mnt(dir: &Path) -> String {
    let text = dir.to_string_lossy().replace('\\', "/");
    let (drive, rest) = text.split_once(":/").unwrap();
    format!("/mnt/{}/{rest}", drive.to_ascii_lowercase())
}

/// The owner's ruling 41 on #410, which widens ruling 33 to whatever a click finds that the bar couldn't check: a WSL
/// tab's last directory has no Windows form (`..` is never followed). The bar doesn't read a WSL tab's directory, so it
/// shows it as recorded; the click finds it has no form and refuses under ruling 17. The next bar shows the shell in
/// the launch directory with ruling 32's sentence, unread, and a click that sends it starts that shell.
#[tokio::test]
async fn a_directory_with_no_windows_form_the_bar_cant_read_is_remembered_for_the_next_bar() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, launch.path()).await;
    let odd = "/home/someone/../elsewhere";
    moved_then_stopped(&st, &tab, odd).await;

    let (_, first) = plan_answer(&app, &tab).await;
    let (refused, why) = resume_showing(&app, &tab, Some(&first)).await;
    let (second_status, second) = plan_answer(&app, &tab).await;
    let (status, body) = resume_showing(&app, &tab, Some(&second)).await;
    stop(&st, &tab);
    assert_eq!(first["directory"], odd, "the bar reads no WSL tab's directory: {first}");
    assert_eq!(refused, StatusCode::CONFLICT, "{why}");
    assert_eq!(
        why["reason"], "The Resume command changed. Check the bar and try again.",
        "{why}"
    );
    assert_eq!(second_status, StatusCode::OK, "{second}");
    assert_eq!(second["start"]["kind"], "shell", "{second}");
    assert_eq!(
        second["directory"],
        launch.path().to_string_lossy().as_ref(),
        "{second}"
    );
    assert_eq!(
        second["note"],
        format!("Marshell can't tell where {odd} is on this PC, so the shell opens where the tab started."),
        "{second}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// #553: a WSL tab's last directory is in a distro Marshell can't tell (its profile's program is no `wsl.exe`), so it is
/// opened nowhere. Unlike a directory the click must read, the first bar knows it: it shows the shell in the launch
/// directory with ruling 32's sentence, and the first click starts that shell, for a tab launched as a harness with no
/// conversation recorded too.
#[tokio::test]
async fn a_directory_of_a_distro_that_cant_be_told_starts_the_shell_in_the_launch_directory() {
    for agent in [None, Some("claude")] {
        let home = tempfile::tempdir().unwrap();
        let launch = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path());
        let app = router(st.clone());
        let tab = open_as(&app, "wsl", agent, launch.path()).await;
        moved_then_stopped(&st, &tab, "/home/someone/proj").await;

        let (plan_status, plan) = plan_answer(&app, &tab).await;
        let (status, body) = resume_showing(&app, &tab, Some(&plan)).await;
        let after = row(&app, &tab).await;
        stop(&st, &tab);
        assert_eq!(plan_status, StatusCode::OK, "{agent:?}: {plan}");
        assert_eq!(plan["start"]["kind"], "shell", "{agent:?}: {plan}");
        assert_eq!(
            plan["directory"],
            launch.path().to_string_lossy().as_ref(),
            "{agent:?}: {plan}"
        );
        assert!(plan["gone"].is_null(), "{agent:?}: {plan}");
        assert_eq!(
            plan["note"],
            "Marshell can't tell where /home/someone/proj is on this PC, so the shell opens where the tab started.",
            "{agent:?}: {plan}"
        );
        assert_eq!(status, StatusCode::OK, "{agent:?}: {body}");
        assert_eq!(
            after["current_dir"],
            launch.path().to_string_lossy().as_ref(),
            "{agent:?}: {after}"
        );
        assert!(after["harness"].is_null(), "{agent:?}: {after}");
    }
}

/// The owner's ruling 41 on #410 for a network location (marshell-reviewer's Important 2 on `10f87257`): a WSL tab's
/// last directory is a network share. The bar reads no WSL tab's directory, so it shows it as recorded; the click finds
/// it a network location and refuses under ruling 17. The next bar shows ruling 20's sentence and the shell in the
/// launch directory, unread, and a click that sends it starts that shell.
#[tokio::test]
async fn a_network_directory_the_bar_cant_read_is_remembered_for_the_next_bar() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, launch.path()).await;
    moved_then_stopped(&st, &tab, SHARE).await;

    let (_, first) = plan_answer(&app, &tab).await;
    let (refused, why) = resume_showing(&app, &tab, Some(&first)).await;
    let (second_status, second) = plan_answer(&app, &tab).await;
    let (status, body) = resume_showing(&app, &tab, Some(&second)).await;
    stop(&st, &tab);
    assert_eq!(
        first["directory"], SHARE,
        "the bar reads no WSL tab's directory: {first}"
    );
    assert_eq!(refused, StatusCode::CONFLICT, "{why}");
    assert_eq!(
        why["reason"], "The Resume command changed. Check the bar and try again.",
        "{why}"
    );
    assert_eq!(second_status, StatusCode::OK, "{second}");
    assert_eq!(second["start"]["kind"], "shell", "{second}");
    assert_eq!(
        second["directory"],
        launch.path().to_string_lossy().as_ref(),
        "{second}"
    );
    assert_eq!(
        second["note"],
        format!(
            "{SHARE} is a network location, which Marshell won't open, so Resume opens the shell in the directory it \
             started in."
        ),
        "{second}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// The owner's ruling 46 on #410: a plan refused because of what a click found has a "Check again" that drops the tab's
/// findings and checks again, asking the distro, and answers the fresh plan. A WSL tab's last directory and its launch
/// directory are gone; the click finds both, and the bar refuses from that. Both are made again: the bar still refuses
/// (it reads neither), and the recheck answers the true plan, the shell in its last directory, as the next bar does.
#[tokio::test]
async fn a_recheck_drops_what_a_click_found_and_answers_the_true_plan() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    let project = base.path().join("project");
    std::fs::create_dir(&launch).unwrap();
    std::fs::create_dir(&project).unwrap();
    let linux = on_mnt(&project);
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, &launch).await;
    moved_then_stopped(&st, &tab, &linux).await;
    std::fs::remove_dir(&project).unwrap();
    std::fs::remove_dir(&launch).unwrap();
    let (_, first) = plan_answer(&app, &tab).await;
    let (refused, _) = resume_showing(&app, &tab, Some(&first)).await;
    let (found_status, _) = plan_answer(&app, &tab).await;
    std::fs::create_dir(&launch).unwrap();
    std::fs::create_dir(&project).unwrap();
    let (still_status, _) = plan_answer(&app, &tab).await;
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/sessions/{tab}/resume-plan/recheck"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let recheck_status = res.status();
    let rechecked = json_of(res).await;
    let (after_status, after) = plan_answer(&app, &tab).await;
    stop(&st, &tab);
    assert_ne!(refused, StatusCode::OK);
    assert_eq!(found_status, StatusCode::CONFLICT, "the bar refuses from the findings");
    assert_eq!(still_status, StatusCode::CONFLICT, "the bar reads neither directory");
    assert_eq!(recheck_status, StatusCode::OK, "{rechecked}");
    assert_eq!(rechecked["start"]["kind"], "shell", "{rechecked}");
    assert_eq!(rechecked["directory"], linux.as_str(), "{rechecked}");
    assert!(rechecked["gone"].is_null(), "{rechecked}");
    assert_eq!(after_status, StatusCode::OK, "{after}");
    assert_eq!(after, rechecked);
}

/// marshell-reviewer's Important 2 on `b97c8398` (#410, the owner's ruling 46): the recheck reads what the bar can't, as
/// a click does. A WSL tab's last directory and its launch directory are gone, and stay gone: the bar, which reads
/// neither, offers the shell there, and the recheck finds both gone and names both.
#[tokio::test]
async fn a_recheck_reads_what_the_bar_cant_and_names_both_gone_directories() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    let project = base.path().join("project");
    std::fs::create_dir(&launch).unwrap();
    std::fs::create_dir(&project).unwrap();
    let linux = on_mnt(&project);
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, &launch).await;
    moved_then_stopped(&st, &tab, &linux).await;
    std::fs::remove_dir(&project).unwrap();
    std::fs::remove_dir(&launch).unwrap();
    let (bar_status, bar) = plan_answer(&app, &tab).await;
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/sessions/{tab}/resume-plan/recheck"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = res.status();
    let rechecked = json_of(res).await;
    stop(&st, &tab);
    let both = format!(
        "Its directory {linux} and the directory it started in, {}, no longer exist.",
        launch.display()
    );
    assert_eq!(bar_status, StatusCode::OK, "the bar reads neither: {bar}");
    assert_eq!(status, StatusCode::CONFLICT, "{rechecked}");
    assert_eq!(rechecked["reason"], both.as_str(), "{rechecked}");
}

/// marshell-reviewer's Minor 1 on `b97c8398` (#410): the recheck sits behind the token, as every route does.
#[tokio::test]
async fn the_resume_plan_recheck_is_refused_without_the_bearer() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path()));
    let res = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/v1/sessions/t1/resume-plan/recheck")
                .header(header::HOST, format!("127.0.0.1:{PORT}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
}

/// marshell-reviewer's Minor on `9bc7a698` (#410): what a click found is the tab's only until the tab tells otherwise.
/// A click finds the WSL tab's directory D gone; D is made again, the resumed shell goes into it and the tab stops
/// there. The bar shows the shell in D, never "gone" from the old finding.
#[tokio::test]
async fn a_directory_found_gone_then_made_again_and_entered_is_not_gone() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    let project = base.path().join("project");
    std::fs::create_dir(&launch).unwrap();
    std::fs::create_dir(&project).unwrap();
    let linux = on_mnt(&project);
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, &launch).await;
    moved_then_stopped(&st, &tab, &linux).await;
    std::fs::remove_dir(&project).unwrap();
    let (_, first) = plan_answer(&app, &tab).await;
    let (refused, _) = resume_showing(&app, &tab, Some(&first)).await;
    let (_, marked) = plan_answer(&app, &tab).await;
    // The shell is resumed in the launch directory; D comes back, the shell goes into it, and the tab stops there.
    let (resumed, body) = resume_showing(&app, &tab, Some(&marked)).await;
    assert_eq!(resumed, StatusCode::OK, "{body}");
    std::fs::create_dir(&project).unwrap();
    until("the tab runs again", || {
        st.registry()
            .row(&tab)
            .is_some_and(|r| r.state == marshell_protocol::api::SessionState::Running)
    })
    .await;
    moved_then_stopped(&st, &tab, &linux).await;
    let (status, after) = plan_answer(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(refused, StatusCode::CONFLICT);
    assert_eq!(marked["gone"], linux.as_str(), "{marked}");
    assert_eq!(resumed, StatusCode::OK, "{body}");
    assert_eq!(status, StatusCode::OK, "{after}");
    assert!(after["gone"].is_null(), "{after}");
    assert_eq!(after["directory"], linux.as_str(), "{after}");
}

/// Ruling 33 for the launch directory too: a click that finds both the last directory and the launch directory gone,
/// where the bar can't look, refuses with the sentence that names both, and the next bar shows that refusal, unread,
/// never a shell in a launch directory that is gone.
#[tokio::test]
async fn a_gone_launch_directory_the_bar_cant_read_is_remembered_too() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    let project = base.path().join("project");
    std::fs::create_dir(&launch).unwrap();
    std::fs::create_dir(&project).unwrap();
    let linux = on_mnt(&project);
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", None, &launch).await;
    moved_then_stopped(&st, &tab, &linux).await;
    std::fs::remove_dir(&project).unwrap();
    std::fs::remove_dir(&launch).unwrap();

    let (_, first) = plan_answer(&app, &tab).await;
    let (refused, why) = resume_showing(&app, &tab, Some(&first)).await;
    let (second_status, second) = plan_answer(&app, &tab).await;
    stop(&st, &tab);
    let both = format!(
        "Its directory {linux} and the directory it started in, {}, no longer exist.",
        launch.display()
    );
    assert_eq!(first["directory"], linux.as_str(), "the bar reads no share: {first}");
    assert_eq!(refused, StatusCode::CONFLICT, "{why}");
    assert_eq!(why["reason"], both.as_str(), "{why}");
    assert_eq!(second_status, StatusCode::CONFLICT, "{second}");
    assert_eq!(second["reason"], both.as_str(), "{second}");
}

/// Ruling 33 for a Restart, the row menu's: a WSL tab's Restart that finds the launch directory gone refuses, and once the
/// tab has stopped its bar shows that refusal, still unread, never a start every click refuses.
#[tokio::test]
async fn a_launch_directory_a_restart_found_gone_is_the_next_bars_refusal() {
    let home = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let launch = base.path().join("launch");
    std::fs::create_dir(&launch).unwrap();
    let st = wsl_state(home.path());
    let app = router(st.clone());
    let tab = open_as(&app, "wsl", Some("codex"), &launch).await;
    st.session(&tab).unwrap().force_kill();
    until("the tab stopped", || {
        st.registry()
            .row(&tab)
            .is_some_and(|r| r.state != marshell_protocol::api::SessionState::Running)
    })
    .await;
    std::fs::remove_dir(&launch).unwrap();

    let (before_status, before) = plan_answer(&app, &tab).await;
    let res = app
        .clone()
        .oneshot(
            request("POST", &format!("/v1/sessions/{tab}/restart"))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(r#"{"mode":"manual","cols":80,"rows":24}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    let click = (res.status(), json_of(res).await);
    let (after_status, after) = plan_answer(&app, &tab).await;
    stop(&st, &tab);
    let gone = |what: &str| format!("Its {what} no longer exists: {}", launch.display());
    assert_eq!(
        before_status,
        StatusCode::OK,
        "the bar reads no WSL tab's directory: {before}"
    );
    assert_eq!(click.0, StatusCode::CONFLICT, "{}", click.1);
    assert_eq!(click.1["reason"], gone("folder").as_str(), "{}", click.1);
    assert_eq!(after_status, StatusCode::CONFLICT, "{after}");
    assert_eq!(after["reason"], gone("directory").as_str(), "{after}");
}

/// The owner's ruling 35 on #410: in a shell tab, a recorded conversation whose file is gone (a Codex rollout, a Claude
/// Code transcript Marshell holds no copy of, an Antigravity transcript) falls under ruling 18: one sentence, and the
/// shell in the tab's last current directory, never the harness started fresh in its place. One test per harness, so
/// each shows its own failure without the fix.
#[tokio::test]
async fn a_shell_tabs_codex_rollout_that_is_gone_offers_the_shell_where_it_was() {
    lost_in_a_shell_tab("codex", "Codex", |app, st, tab, files, current| async move {
        let rollout = codex_rollout(&files, &current);
        names_harness(&st, &tab, "codex", CODEX_ID);
        let start = serde_json::json!({
            "hook_event_name": "SessionStart",
            "session_id": CODEX_ID,
            "transcript_path": rollout.to_string_lossy(),
            "cwd": current.to_string_lossy(),
        });
        hook(&app, "codex", &tab, start).await;
        rollout
    })
    .await;
}

/// Ruling 35 for Claude Code: its transcript goes, and Marshell holds no copy of it.
#[tokio::test]
async fn a_shell_tabs_claude_code_transcript_that_is_gone_offers_the_shell_where_it_was() {
    lost_in_a_shell_tab("claude", "Claude Code", |app, st, tab, files, current| async move {
        let transcript = claude_transcript(&files, &current);
        names_harness(&st, &tab, "claude", CLAUDE_ID);
        hook(&app, "claude", &tab, claude("SessionStart", &current, &transcript)).await;
        transcript
    })
    .await;
}

/// Ruling 35 for Antigravity: its transcript goes.
#[tokio::test]
async fn a_shell_tabs_antigravity_transcript_that_is_gone_offers_the_shell_where_it_was() {
    lost_in_a_shell_tab("antigravity", "Antigravity", |app, st, tab, files, _| async move {
        let logs = files
            .join("antigravity-cli")
            .join("brain")
            .join(AGY_ID)
            .join(".system_generated")
            .join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let transcript = logs.join("transcript_full.jsonl");
        std::fs::write(&transcript, "{}\n").unwrap();
        names_harness(&st, &tab, "antigravity", AGY_ID);
        let body = serde_json::json!({
            "hook_event_name": "PreToolUse",
            "conversationId": AGY_ID,
            "transcriptPath": transcript.to_string_lossy(),
            "workspacePaths": [],
        });
        hook(&app, "antigravity", &tab, body).await;
        transcript
    })
    .await;
}

/// Ruling 35's check for one harness, `agent` by its `name`: a shell tab records a conversation (`record`, given the
/// app, the state, the tab, a folder for the harness's files and the tab's current directory, answers the file it
/// wrote), the file goes, and the tab stops. Its plan is the shell in its current directory, with the sentence, and a
/// click that sends it starts that shell.
async fn lost_in_a_shell_tab<F, Fut>(agent: &str, name: &str, record: F)
where
    F: FnOnce(axum::Router, AppState, String, std::path::PathBuf, std::path::PathBuf) -> Fut,
    Fut: std::future::Future<Output = std::path::PathBuf>,
{
    let home = tempfile::tempdir().unwrap();
    let files = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let current = tempfile::tempdir().unwrap();
    let st = state_in(home.path());
    let app = router(st.clone());
    let tab = open(&app, launch.path()).await;
    let file = record(
        app.clone(),
        st.clone(),
        tab.clone(),
        files.path().to_path_buf(),
        current.path().to_path_buf(),
    )
    .await;
    until("the history index knows the conversation", || {
        st.history().latest_for_tab_of(&tab, agent).is_some()
    })
    .await;
    std::fs::remove_file(&file).unwrap();
    moved_then_stopped(&st, &tab, &current.path().to_string_lossy()).await;
    let plan = plan_of(&app, &tab).await;
    let (status, body) = resume_showing(&app, &tab, Some(&plan)).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    assert_eq!(plan["start"]["kind"], "shell", "{plan}");
    assert_eq!(plan["directory"], current.path().to_string_lossy().as_ref(), "{plan}");
    assert_eq!(
        plan["note"],
        format!("{name} no longer has this conversation, so Resume opens the shell."),
        "{plan}"
    );
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(after["harness"].is_null(), "{after}");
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
