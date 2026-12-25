//! #391: after an unclean shutdown (the PC lost power with a harness running in a tab), the next start lists the tab as
//! "Ended last time", and its Resume should start the harness's resume in the folder the conversation ran in, as
//! History's resume command does.
//!
//! Each test runs a first core whose tab runs a stand-in, posts the harness's SessionStart through the hook route, waits
//! for layout.json to list the tab, then kills the process mid-run and drops the core without closing anything. A second
//! core on the same `MARSHELL_HOME` resumes the tab with a profile whose program prints the line it was given.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{LayoutDoc, Profile, SavedTab, SessionState, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
const SESSION: &str = "crash-391";

/// The tab's shell profile. The first core's runs the fake agent in "sleep" (it stays up until killed); the second
/// core's runs it in "print", which writes the line a launch appended (`-c <line>`) and ends.
fn shell(mode: &str) -> Profile {
    Profile {
        id: "shell".into(),
        name: "shell".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), mode.into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn state_in(home: &Path, mode: &str) -> AppState {
    common::tie_children_to_test();
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![shell(mode)],
    )
    .with_agent_check(|_| true)
}

fn request(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

fn api(method: &str, path: &str, body: Option<serde_json::Value>) -> Request<Body> {
    match body {
        Some(json) => request(method, path)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string()))
            .unwrap(),
        None => request(method, path).body(Body::empty()).unwrap(),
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
        .unwrap_or_else(|| panic!("{tab} is not listed"))
}

/// Claude Code's SessionStart for the tab, as the bridge posts it: the conversation runs in `work`.
async fn session_start(app: &axum::Router, tab: &str, work: &Path) {
    let transcript = work.join(format!("{SESSION}.jsonl"));
    std::fs::write(&transcript, "{}\n").unwrap();
    let body = serde_json::json!({
        "hook_event_name": "SessionStart",
        "session_id": SESSION,
        "transcript_path": transcript.to_string_lossy(),
        "cwd": work.to_string_lossy(),
    });
    post_hook(app, tab, body).await;
}

/// Posts a Claude Code hook body for `tab`, as the bridge does.
async fn post_hook(app: &axum::Router, tab: &str, body: serde_json::Value) {
    let req = request("POST", "/v1/hook")
        .header("x-marshell-role", "event")
        .header("x-marshell-agent", "claude")
        .header("x-marshell-tab", tab)
        .header("x-marshell-version", "0.0.0")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert!(res.status().is_success(), "hook refused: {}", res.status());
}

/// Polls until `done` holds, or fails with `what`.
async fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// The tab layout.json saves, if it saves it.
fn saved_tab(home: &Path, tab: &str) -> Option<serde_json::Value> {
    std::fs::read(home.join("layout.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|doc| {
            doc["tabs"]
                .as_array()
                .and_then(|tabs| tabs.iter().find(|t| t["tab_id"] == tab).cloned())
        })
}

/// Opens one tab with `create`, lets Claude Code start in it in `work`, then cuts the power: the process is killed
/// and the core dropped, with nothing closed. Returns the tab id.
async fn run_then_crash(home: &Path, work: &Path, create: serde_json::Value) -> String {
    run_then_quit(home, work, create, Quit::Crash).await
}

/// How the first core goes: the power is cut, or the app quits.
enum Quit {
    Crash,
    Clean,
}

/// `run_then_crash`, ending as `quit` says.
async fn run_then_quit(home: &Path, work: &Path, create: serde_json::Value, quit: Quit) -> String {
    let first = state_in(home, "sleep");
    let app = router(first.clone());
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(create)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let tab = json_of(res).await["tab_id"].as_str().unwrap().to_string();
    // The foreground watcher names a Claude Code it sees in front of the shell (#406); no test may run a program named
    // like it (SCOPE.md), and this stand-in shell sends no Executed mark, so a hook alone can't name it (#478). The
    // watcher's naming is stood in for by the report a tab the watcher can't read takes (a WSL tab's), before the hook.
    first.registry().report_harness(
        tab.as_str(),
        marshell_core::registry::HarnessReport::Running {
            agent: "claude",
            session_id: Some(SESSION),
            dir: Some(&work.to_string_lossy()),
        },
    );
    session_start(&app, &tab, work).await;
    until("the history index knows the tab's conversation", || {
        first.history().latest_for_tab(&tab).is_some()
    })
    .await;
    // #410: the harness running in the tab is saved with it, so the crash comes only once it is.
    until("layout.json saves the tab with Claude Code running in it", || {
        saved_tab(home, &tab).is_some_and(|saved| saved["harness"] == "claude")
    })
    .await;
    match quit {
        Quit::Crash => {
            if let Some(session) = first.remove_session(&tab) {
                session.force_kill();
            }
        }
        // A clean quit kills each session in place (`RunningCore::shutdown`): the row reads its exit, layout.json is
        // written after it, and a hook of the killed harness that lands late changes nothing.
        Quit::Clean => {
            first.session(&tab).unwrap().force_kill();
            until("the row reads the exit", || {
                first
                    .registry()
                    .row(&tab)
                    .is_some_and(|r| r.state != SessionState::Running)
            })
            .await;
            let mut end = serde_json::json!({
                "hook_event_name": "SessionEnd",
                "session_id": SESSION,
                "transcript_path": work.join(format!("{SESSION}.jsonl")).to_string_lossy(),
                "cwd": work.to_string_lossy(),
            });
            end["reason"] = "other".into();
            post_hook(&app, &tab, end).await;
            // Time for a save the late hook would cause.
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert_eq!(saved_tab(home, &tab).unwrap()["harness"], "claude");
            first.remove_session(&tab);
        }
    }
    drop(app);
    drop(first);
    tab
}

/// Starts a second core on the same home, presses Resume on the "Ended last time" row, and returns the line the
/// resumed program was given and the row after the start.
async fn resume_after_restart(home: &Path, tab: &str) -> (String, serde_json::Value) {
    resume_after_restart_in(home, tab, "print", |_| {}).await
}

/// `resume_after_restart`, the second core's profile running the fake agent in `mode`, and `before` run on the second
/// core before the click.
async fn resume_after_restart_in(
    home: &Path,
    tab: &str,
    mode: &str,
    before: impl Fn(&AppState),
) -> (String, serde_json::Value) {
    let second = state_in(home, mode);
    before(&second);
    let app = router(second.clone());
    assert_eq!(row(&app, tab).await["state"]["kind"], "ended");
    // Wide, so a temp folder's path fits on one screen line.
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/resume"),
            Some(serde_json::json!({ "cols": 250, "rows": 24 })),
        ))
        .await
        .unwrap();
    let status = res.status();
    assert_eq!(status, StatusCode::OK, "{}", json_of(res).await);
    // "print" ends once it wrote its line; the screen then holds all of it.
    let start = Instant::now();
    loop {
        let now = row(&app, tab).await;
        if now["state"]["kind"] != "running" {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the resumed program never ended: {now}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let screen = second.session(tab).map(|s| s.peek(24).join("\n")).unwrap_or_default();
    let after = row(&app, tab).await;
    if let Some(session) = second.remove_session(tab) {
        session.force_kill();
    }
    (screen, after)
}

/// (a) A tab launched as Claude Code in the project folder.
#[tokio::test]
async fn a_tab_launched_as_the_harness_resumes_its_conversation_in_its_folder_after_a_crash() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let create = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "shell", "cwd": work.path().to_string_lossy(), "agent": "claude",
    });
    let tab = run_then_crash(home.path(), work.path(), create).await;

    let (screen, after) = resume_after_restart(home.path(), &tab).await;
    assert!(
        screen.contains(&format!("claude --resume {SESSION}")),
        "Resume didn't run the harness's resume: {screen:?}"
    );
    assert_eq!(after["current_dir"], work.path().to_string_lossy().as_ref(), "{after}");
    assert_eq!(after["cwd"], work.path().to_string_lossy().as_ref(), "{after}");
}

/// (b) A plain shell tab started in the home folder; the person runs Claude Code in the project inside it. The
/// resumed tab is in the project from the start, and its launch directory (`cwd`, which never changes) stays the home
/// folder (#410; the repro of 2026-12-08 asserted `cwd`, from before #405 split the two).
#[tokio::test]
async fn a_shell_tab_that_ran_the_harness_resumes_its_conversation_in_its_folder_after_a_crash() {
    let home = tempfile::tempdir().unwrap();
    let user_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let create = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "shell", "cwd": user_home.path().to_string_lossy(),
    });
    let tab = run_then_crash(home.path(), work.path(), create).await;

    let (screen, after) = resume_after_restart(home.path(), &tab).await;
    let resumed = screen.contains(&format!("claude --resume {SESSION}"));
    let in_folder = after["current_dir"] == work.path().to_string_lossy().as_ref();
    assert!(
        resumed && in_folder,
        "Resume ran {screen:?} with agent {} in {}, not the harness's resume in {}",
        after["agent"],
        after["current_dir"],
        work.path().display()
    );
    assert_eq!(after["cwd"], user_home.path().to_string_lossy().as_ref(), "{after}");
}

/// (c) As (b), after a clean quit instead of a crash: the harness that ran is saved with the tab, a hook of the killed
/// harness that lands after the exit doesn't take it away, and Resume brings it back in its folder (#410).
#[tokio::test]
async fn a_shell_tab_that_ran_the_harness_resumes_its_conversation_after_a_clean_quit() {
    let home = tempfile::tempdir().unwrap();
    let user_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let create = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "shell", "cwd": user_home.path().to_string_lossy(),
    });
    let tab = run_then_quit(home.path(), work.path(), create, Quit::Clean).await;

    let (screen, after) = resume_after_restart(home.path(), &tab).await;
    assert!(
        screen.contains(&format!("claude --resume {SESSION}")),
        "Resume didn't run the harness's resume: {screen:?}"
    );
    assert_eq!(after["current_dir"], work.path().to_string_lossy().as_ref(), "{after}");
}

/// The directory the resumed process really started in, and what it was given, as the fake agent's "cwd" mode prints
/// them: its first line, and the line after `given:`.
fn started(screen: &str) -> (String, String) {
    let mut lines = screen.lines().map(str::trim_end).filter(|l| !l.is_empty());
    let dir = lines.next().unwrap_or_default().to_string();
    let given = lines
        .find_map(|l| l.strip_prefix("given:"))
        .unwrap_or_default()
        .to_string();
    (dir, given)
}

/// Whether `printed` is the folder `dir`, as Windows prints a process's folder (any case).
fn same_dir(printed: &str, dir: &Path) -> bool {
    printed.eq_ignore_ascii_case(&dir.to_string_lossy())
}

/// marshell-reviewer's Important 3 on `d99cfc62` (#410): where the resumed process really starts, not what the row
/// says. A shell tab launched in the home folder ran Claude Code in the project: the resumed harness's process starts
/// in the project, its conversation's own directory, and runs its resume.
#[tokio::test]
async fn a_resumed_harness_starts_in_its_conversations_directory() {
    let home = tempfile::tempdir().unwrap();
    let user_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let create = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "shell", "cwd": user_home.path().to_string_lossy(),
    });
    let tab = run_then_crash(home.path(), work.path(), create).await;

    let (screen, _) = resume_after_restart_in(home.path(), &tab, "cwd", |_| {}).await;
    let (dir, given) = started(&screen);
    assert!(
        same_dir(&dir, work.path()),
        "started in {dir:?}, not {}: {screen:?}",
        work.path().display()
    );
    assert!(given.contains(&format!("claude --resume {SESSION}")), "{screen:?}");
}

/// A saved tab, as layout.json keeps it, that ran in `cwd`, was last in `current` and ran `harness` when it stopped.
fn saved(tab: &str, agent: Option<&str>, cwd: &Path, current: &Path, harness: Option<&str>) -> SavedTab {
    SavedTab {
        tab_id: tab.into(),
        name: "Tab".into(),
        agent: agent.map(str::to_string),
        profile_id: "shell".into(),
        cwd: cwd.to_string_lossy().into_owned(),
        current_dir: Some(current.to_string_lossy().into_owned()),
        mode: None,
        muted: false,
        elevated: false,
        preset: None,
        // Saved as what ran: null when only its shell did.
        harness: Some(harness.map(str::to_string)),
        named: None,
        terminal_background: None,
    }
}

/// Important 3: a plain shell tab, saved in a current directory other than its launch directory, starts in its current
/// directory, with no launch line.
#[tokio::test]
async fn a_resumed_shell_starts_in_its_current_directory_not_its_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let current = tempfile::tempdir().unwrap();
    let layout = LayoutDoc {
        tabs: vec![saved("t-shell", None, launch.path(), current.path(), None)],
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();

    let (screen, after) = resume_after_restart_in(home.path(), "t-shell", "cwd", |_| {}).await;
    let (dir, given) = started(&screen);
    assert!(
        same_dir(&dir, current.path()),
        "started in {dir:?}, not {}: {screen:?}",
        current.path().display()
    );
    assert_eq!(given, "", "a shell start runs no launch line: {screen:?}");
    assert_eq!(after["cwd"], launch.path().to_string_lossy().as_ref(), "{after}");
}

/// Important 3: a tab launched as Claude Code whose harness had exited before the stop (it returned to its shell, which
/// then went to another directory) starts its shell there, never the harness, though its conversation is recorded.
#[tokio::test]
async fn a_tab_whose_harness_had_exited_resumes_its_shell_in_its_current_directory() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let current = tempfile::tempdir().unwrap();
    let layout = LayoutDoc {
        tabs: vec![saved("t-exited", Some("claude"), work.path(), current.path(), None)],
        ..Default::default()
    };
    marshell_core::layout::save(home.path(), &layout).unwrap();
    let transcript = work.path().join(format!("{SESSION}.jsonl"));
    std::fs::write(&transcript, "{}\n").unwrap();
    let body = serde_json::json!({
        "hook_event_name": "SessionStart",
        "session_id": SESSION,
        "transcript_path": transcript.to_string_lossy(),
        "cwd": work.path().to_string_lossy(),
    });
    let recorded = |st: &AppState| {
        st.history().note_event("claude", "t-exited", None, &body, 1, None);
        assert!(st.history().latest_for_tab("t-exited").is_some());
    };

    let (screen, after) = resume_after_restart_in(home.path(), "t-exited", "cwd", recorded).await;
    let (dir, given) = started(&screen);
    assert!(
        same_dir(&dir, current.path()),
        "started in {dir:?}, not {}: {screen:?}",
        current.path().display()
    );
    assert!(!given.contains("claude"), "the harness started: {screen:?}");
    assert!(after["harness"].is_null(), "{after}");
}
