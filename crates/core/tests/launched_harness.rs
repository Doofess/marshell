//! #376: the core knows when the harness a terminal was launched as has exited while its shell stays
//! (`Registry::harness_running`). The launch line writes a private end mark with a per-launch secret once the harness
//! returns, and the session's output scanner picks it up. Nothing visible changes: the row keeps its agent and stays
//! Running, and the mark never shows on screen.
//!
//! Windows only: the shells here are cmd and Windows PowerShell, which every Windows has, and PowerShell 7 where it is
//! installed. The POSIX and WSL lines are covered by `line_argv`'s unit tests.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::stand_in::{STAND_IN, StandInReaper};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
/// How long the stand-in runs in Plan mode. Longer than a poll here, so a running value is seen first.
const LIFE: &str = "2";

/// A folder holding the stand-in. Under the target folder, whose path has no space for cmd to split.
fn stand_in_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), dir.path().join(STAND_IN)).unwrap();
    dir
}

/// An own agent whose command is the stand-in by its full path. Its modes are fake-agent's commands: Manual exits at
/// once, Plan runs for `LIFE` seconds, Auto edit prints `forged` end marks before it runs for `LIFE` seconds, Full
/// auto runs for a minute, and Bypass catches Ctrl+C, as a harness does, and exits on its own after four seconds.
fn own_agent(home: &Path, program: &Path) {
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": [program.to_string_lossy()], "exe_names": ["stand-in-marshell-test"],
        "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {
            "manual": ["exit", "0"],
            "plan": ["sleep-then-exit", LIFE],
            "auto-edit": ["forge-end", LIFE],
            "full-auto": ["sleep"],
            "bypass": ["catch-ctrl-c", "4"],
        },
    });
    std::fs::write(
        home.join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
}

fn cmd() -> Profile {
    common::family_profile("cmd", vec!["cmd.exe".into(), "/d".into()], ShellFamily::Cmd)
}

fn windows_powershell() -> Profile {
    common::family_profile(
        "powershell",
        vec!["powershell.exe".into(), "-NoLogo".into(), "-NoProfile".into()],
        ShellFamily::PowerShell,
    )
}

fn pwsh() -> Profile {
    common::family_profile(
        "pwsh",
        vec!["pwsh.exe".into(), "-NoLogo".into(), "-NoProfile".into()],
        ShellFamily::PowerShell,
    )
}

/// The shells every test runs in: cmd and Windows PowerShell always, PowerShell 7 where it is on PATH.
fn shells() -> Vec<Profile> {
    let mut list = vec![cmd(), windows_powershell()];
    if which("pwsh.exe") {
        list.push(pwsh());
    }
    list
}

fn which(program: &str) -> bool {
    std::process::Command::new("where.exe")
        .arg(program)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn state_in(home: &Path, profiles: Vec<Profile>) -> AppState {
    common::tie_children_to_test();
    AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.to_path_buf(), profiles)
        .with_agent_check(|_| true)
        .with_agent_path(|command| Some(PathBuf::from(command)))
        .with_codex_version(None)
        .with_tab_path(|| None)
}

/// A state with the stand-in as an own agent, and the router on it.
struct Fixture {
    _home: tempfile::TempDir,
    work: tempfile::TempDir,
    /// Before `_dir`: fields drop in order, so the stand-in is stopped before its folder goes.
    _reaper: StandInReaper,
    _dir: tempfile::TempDir,
    state: AppState,
    app: axum::Router,
}

fn fixture(profiles: Vec<Profile>) -> Fixture {
    fixture_with(profiles, |state| state)
}

fn fixture_with(profiles: Vec<Profile>, adapt: impl FnOnce(AppState) -> AppState) -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = stand_in_dir();
    own_agent(home.path(), &dir.path().join(STAND_IN));
    let state = adapt(state_in(home.path(), profiles));
    let app = router(state.clone());
    Fixture {
        _home: home,
        work,
        _reaper: StandInReaper::new(&dir.path().join(STAND_IN)),
        _dir: dir,
        state,
        app,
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

async fn create(f: &Fixture, profile: &str, mode: &str, extra: serde_json::Value) -> String {
    let mut body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile, "cwd": f.work.path().to_string_lossy(), "agent": "stand-in",
        "mode": mode,
    });
    if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        body.extend(extra.clone());
    }
    let res = f
        .app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let json = json_of(res).await;
    assert_eq!(status, StatusCode::OK, "{profile}: {json}");
    json["tab_id"].as_str().unwrap().to_string()
}

/// Follows the tab until its harness reads as exited: whether the value said running while the stand-in ran in front
/// of the shell, and whether it then said exited. Gives up after `limit`.
async fn follow(state: &AppState, tab: &str, limit: Duration) -> (bool, bool) {
    let start = Instant::now();
    let mut running_seen = false;
    while start.elapsed() < limit {
        let chain = state
            .session(tab)
            .and_then(|s| s.foreground_chain())
            .unwrap_or_default();
        let value = state.registry().harness_running(tab);
        if value == Some(true) && chain.iter().any(|p| p == "stand-in-marshell-test") {
            running_seen = true;
        }
        if value == Some(false) {
            return (running_seen, true);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    (running_seen, false)
}

/// The screen's rows, joined.
fn screen(state: &AppState, tab: &str) -> String {
    state.session(tab).map(|s| s.peek(24).join("\n")).unwrap_or_default()
}

/// Whether anything of an end mark shows: its name, its OSC number, or a control character drawn as text.
fn shows_a_mark(text: &str) -> bool {
    text.contains("633") || text.to_lowercase().contains("marshell") || text.contains('\u{1b}') || text.contains('←')
}

fn stop(state: &AppState, tab: &str) {
    if let Some(session) = state.remove_session(tab) {
        session.force_kill();
    }
}

#[tokio::test]
async fn a_launched_harness_that_exits_while_its_shell_stays_reads_as_exited() {
    for profile in shells() {
        let f = fixture(vec![profile.clone()]);
        let tab = create(&f, &profile.id, "plan", serde_json::json!({})).await;
        assert_eq!(
            f.state.registry().harness_running(&tab),
            Some(true),
            "{}: a harness just launched runs",
            profile.id
        );
        let (running_seen, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        // The shell outlived the harness: give it a moment to draw its prompt, then read what shows.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let shown = row(&f.app, &tab).await;
        let chain = f.state.session(&tab).and_then(|s| s.foreground_chain());
        let text = screen(&f.state, &tab);
        let recording = f.state.session(&tab).and_then(|s| s.recording_path());
        stop(&f.state, &tab);
        // The recording drops the mark with every other 633. (cmd's window title names the `set /p` that writes it, so
        // a cmd recording can hold the secret in a title; by then the mark has come, and a second one changes nothing.)
        // The shell's prompt, which comes after the mark, names the work folder. The recording is written out once the
        // session's reader ends.
        let folder = f.work.path().file_name().unwrap().to_string_lossy().into_owned();
        let read = || {
            recording
                .as_ref()
                .map(|p| std::fs::read_to_string(p).unwrap_or_default())
        };
        let start = Instant::now();
        while !read().is_some_and(|c| c.contains(&folder)) && start.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let cast = read();
        assert!(
            cast.as_deref().is_some_and(|c| c.contains(&folder)),
            "{}: the recording has no prompt after the mark: {cast:?}",
            profile.id
        );
        let cast = cast.unwrap_or_default();
        assert!(
            !cast.contains(r"\u001b]633"),
            "{}: the recording keeps the mark: {cast:?}",
            profile.id
        );
        assert!(
            running_seen,
            "{}: the value never said running while the harness ran",
            profile.id
        );
        assert!(
            exited,
            "{}: the value never said the harness exited; screen {text:?}",
            profile.id
        );
        assert_eq!(
            chain,
            Some(Vec::new()),
            "{}: something still runs below the shell",
            profile.id
        );
        assert_eq!(shown["state"]["kind"], "running", "{}: {shown}", profile.id);
        assert_eq!(shown["agent"], "stand-in", "{}: {shown}", profile.id);
        assert!(
            !shows_a_mark(&text),
            "{}: the end mark shows on screen: {text:?}",
            profile.id
        );
    }
}

#[tokio::test]
async fn an_end_mark_without_the_launchs_secret_is_ignored() {
    // The stand-in prints end marks with made-up secrets (an empty one too), then `forged`, and runs on: a program's
    // output can't end its harness.
    for profile in shells() {
        let f = fixture(vec![profile.clone()]);
        let tab = create(&f, &profile.id, "auto-edit", serde_json::json!({})).await;
        let start = Instant::now();
        while !screen(&f.state, &tab).contains("forged") && start.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let printed = screen(&f.state, &tab);
        let after_forgery = f.state.registry().harness_running(&tab);
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        stop(&f.state, &tab);
        assert!(
            printed.contains("forged"),
            "{}: the stand-in never printed; {printed:?}",
            profile.id
        );
        assert!(
            !shows_a_mark(&printed),
            "{}: a mark shows on screen: {printed:?}",
            profile.id
        );
        assert_eq!(
            after_forgery,
            Some(true),
            "{}: a forged end mark ended the harness",
            profile.id
        );
        assert!(
            exited,
            "{}: the real end mark was not seen after the forged ones",
            profile.id
        );
    }
}

#[tokio::test]
async fn a_restart_in_another_mode_starts_the_harness_again() {
    for profile in shells() {
        let f = fixture(vec![profile.clone()]);
        let tab = create(&f, &profile.id, "manual", serde_json::json!({})).await;
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        assert!(exited, "{}: the first harness never read as exited", profile.id);

        // The mode bar's change is a Restart in the new mode: the new harness runs, then exits in its turn.
        let body = serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24 });
        let res = f
            .app
            .clone()
            .oneshot(api("POST", &format!("/v1/sessions/{tab}/restart"), Some(body)))
            .await
            .unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let restarted = f.state.registry().harness_running(&tab);
        let (running_seen, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        let shown = row(&f.app, &tab).await;
        stop(&f.state, &tab);
        assert_eq!(
            restarted,
            Some(true),
            "{}: a restart starts the harness again",
            profile.id
        );
        assert!(
            running_seen,
            "{}: the value never said running while the new harness ran",
            profile.id
        );
        assert!(exited, "{}: the new harness never read as exited", profile.id);
        assert_eq!(shown["mode"], "plan", "{}: {shown}", profile.id);
        assert_eq!(shown["agent"], "stand-in", "{}: {shown}", profile.id);
    }
}

/// #411, Resume (b): with "Allow Marshell to Input" off the window's door refuses, and the tab restarts as before. With
/// it on, a launched tab's leftover shell is still refused: the launch line runs no shell integration, so its shell
/// never attests a prompt (#434's nonce), and the old rules are never typed into. The token route's Resume refuses a
/// live tab either way.
///
/// The owner's ruling 17: the line goes to the folder the harness last reported, where its conversation lives, not the
/// launch folder; once that folder is gone the Resume is refused with the reason, never typed for another folder.
#[tokio::test]
async fn resume_into_a_launched_tabs_leftover_shell_needs_an_attested_prompt() {
    let f = fixture(vec![cmd()]);
    // The stand-in gets a resume command, so the refusal is the gate's and not "no resume command".
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    // Plan mode runs the stand-in a moment: long enough for it to report where it works, as a harness's hook does.
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let worked = f.work.path().join("worktree");
    std::fs::create_dir(&worked).unwrap();
    let worked_text = worked.to_string_lossy().into_owned();
    let deadline = Instant::now() + Duration::from_secs(20);
    while f.state.registry().harness_running(&tab) != Some(true) {
        assert!(Instant::now() < deadline, "the harness never ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    f.state.registry().report_harness(
        &tab,
        marshell_core::registry::HarnessReport::Running {
            agent: "stand-in",
            session_id: None,
            dir: Some(&worked_text),
        },
    );
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    assert!(exited, "the harness never read as exited");
    let typist = f.state.typist_for_tests();

    let off = typist.resume_live(&tab, None).await;
    let body = serde_json::json!({ "cols": 80, "rows": 24 });
    let token_resume = f
        .app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/resume"), Some(body)))
        .await
        .unwrap()
        .status();
    typist.set_allow_input(true).unwrap();
    let line = f.state.resume_line_for_tests(&tab).await;
    let on = typist.resume_live(&tab, None).await;
    std::fs::remove_dir(&worked).unwrap();
    let gone = typist.resume_live(&tab, None).await;
    let still_exited = f.state.registry().harness_running(&tab);
    // Off again, the window restarts the tab as before.
    typist.set_allow_input(false).unwrap();
    let body = serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24 });
    let restart = f
        .app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/restart"), Some(body)))
        .await
        .unwrap()
        .status();
    let restarted = f.state.registry().harness_running(&tab);
    stop(&f.state, &tab);
    assert_eq!(off, Err(marshell_core::server::TypingRefusal::Off));
    assert_eq!(token_resume, StatusCode::CONFLICT);
    // #450: Command Prompt has no input keys, so Resume has no line for it, and says so by name (the owner's ruling 4).
    assert_eq!(line, Err(marshell_core::server::TypingRefusal::CommandPrompt));
    assert_eq!(on, Err(marshell_core::server::TypingRefusal::CommandPrompt));
    assert_eq!(
        gone,
        Err(marshell_core::server::TypingRefusal::Folder(format!(
            "Its folder no longer exists: {worked_text}"
        )))
    );
    assert_eq!(still_exited, Some(false), "a refused Resume started nothing");
    assert_eq!(restart, StatusCode::OK);
    assert_eq!(restarted, Some(true));
}

/// #450, review Minor 2 of the stage 1 fix round: a Command Prompt tab is refused as Command Prompt (the owner's ruling
/// 4) before the harness's program is looked up, so a program Marshell's PATH lacks (one an AutoRun script put on the
/// shell's own PATH) never shows "isn't on PATH", which would say fixing PATH lets Marshell type.
#[tokio::test]
async fn resume_in_command_prompt_says_command_prompt_before_the_programs_path() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let worked = f.work.path().join("worktree");
    std::fs::create_dir(&worked).unwrap();
    let worked_text = worked.to_string_lossy().into_owned();
    let deadline = Instant::now() + Duration::from_secs(20);
    while f.state.registry().harness_running(&tab) != Some(true) {
        assert!(Instant::now() < deadline, "the harness never ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    f.state.registry().report_harness(
        &tab,
        marshell_core::registry::HarnessReport::Running {
            agent: "stand-in",
            session_id: None,
            dir: Some(&worked_text),
        },
    );
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    // Once it has exited, the harness's command becomes a bare word on no PATH: a name no real program uses.
    doc["agents"][0]["commands"] = serde_json::json!(["marshell-absent-450"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    f.state.typist_for_tests().set_allow_input(true).unwrap();
    let line = f.state.resume_line_for_tests(&tab).await;
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited");
    assert_eq!(line, Err(marshell_core::server::TypingRefusal::CommandPrompt));
}

/// #410, the owner's ruling 22: the typed Resume types only the line its bar showed. The tab is one Resume can type
/// into: Windows PowerShell with integration on, started with "Allow Marshell to Input" on, at the prompt its harness
/// left. The bar reads the plan (`GET .../resume-plan`); the harness's resume command changes after that, so the line
/// worked out at the click differs, and the click is refused with ruling 17's sentence, nothing typed. The plan as it
/// is now is typed: its resume words run the stand-in as `fake-agent cwd`, which prints the folder it runs in.
#[tokio::test]
async fn the_typed_resume_refuses_a_line_that_changed_since_the_bar_showed_it() {
    // PSReadLine keeps its history under APPDATA or USERPROFILE: both point into the temp folder, so the line typed
    // here never joins the developer's own history (as in the test below).
    let (f, profiles) = leftover_fixture(|home| {
        integrated_shells(home)
            .into_iter()
            .filter(|p| p.id == "powershell")
            .map(|mut p| {
                let roaming = home.join("AppData").join("Roaming");
                p.env.push(("APPDATA".into(), roaming.to_string_lossy().into_owned()));
                p.env.push(("USERPROFILE".into(), home.to_string_lossy().into_owned()));
                p
            })
            .collect()
    });
    let profile = profiles.first().expect("Windows PowerShell is always there").clone();
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let typist = f.state.typist_for_tests();
    typist.set_allow_input(true).unwrap();
    let tab = create(&f, &profile.id, "plan", serde_json::json!({})).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while f.state.registry().harness_running(&tab) != Some(true) {
        assert!(Instant::now() < deadline, "the harness never ran");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // A `'` in its name: the typed line doubles it, so only the stand-in's own output shows the name as it is.
    let worked = f.work.path().join("it's 410");
    std::fs::create_dir(&worked).unwrap();
    let worked_text = worked.to_string_lossy().into_owned();
    f.state.registry().report_harness(
        &tab,
        marshell_core::registry::HarnessReport::Running {
            agent: "stand-in",
            session_id: None,
            dir: Some(&worked_text),
        },
    );
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    let prompt = leftover_prompt(&f, &profile, &tab).await;
    // The prompt drawn and PSReadLine reading, then the window's focus moves to the Resume button and back.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let session = f.state.session(&tab).unwrap();
    session.write_input(b"\x1b[O".to_vec());
    session.write_input(b"\x1b[I".to_vec());
    let plan_now = || async {
        let res = f
            .app
            .clone()
            .oneshot(api("GET", &format!("/v1/sessions/{tab}/resume-plan"), None))
            .await
            .unwrap();
        (res.status(), json_of(res).await)
    };
    let (status, bar) = plan_now().await;
    // The harness's resume command changes once the bar has shown its line.
    doc["agents"][0]["continue"] = serde_json::json!(["cwd"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let shown: Option<marshell_protocol::api::ResumePlan> = serde_json::from_value(bar.clone()).ok();
    let changed = typist.resume_live(&tab, shown).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let after_refusal = screen(&f.state, &tab);
    let (_, now) = plan_now().await;
    let current = typist.resume_live(&tab, serde_json::from_value(now.clone()).ok()).await;
    let deadline = Instant::now() + Duration::from_secs(20);
    while current.is_ok() && !screen(&f.state, &tab).contains("it's 410") && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let text = screen(&f.state, &tab);
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited; {text:?}");
    assert!(prompt, "no prompt after the harness; {text:?}");
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "types", "{bar}");
    assert!(
        bar["start"]["line"].as_str().is_some_and(|l| l.contains("'exit' '0'")),
        "{bar}"
    );
    assert_eq!(
        changed,
        Err(marshell_core::server::TypingRefusal::PlanChanged),
        "{after_refusal}"
    );
    assert_eq!(
        changed.unwrap_err().text(),
        "The Resume command changed. Check the bar and try again."
    );
    assert!(
        !after_refusal.contains("Set-Location"),
        "a refused Resume typed its line: {after_refusal}"
    );
    assert_eq!(current, Ok(()), "{now}: {text}");
    assert!(
        text.contains("it's 410"),
        "the line the bar shows now never ran: {text}"
    );
}

/// Stands in for "Open in system terminal"'s console: no window opens in a test.
fn no_console(
    _: &[String],
    _: &[(String, String)],
    _: Option<&std::ffi::OsStr>,
    _: &Path,
) -> std::io::Result<marshell_core::outside::ConsoleProbe> {
    Err(std::io::Error::other("a console would have opened"))
}

/// #410, the owner's ruling 34: "Open in system terminal" picks the harness Resume brings back, the one running when the
/// tab stopped. Here the launched harness had exited before the tab stopped, so Resume starts the shell, and there is no
/// harness to open: it refuses with a sentence that says so, and opens nothing. (Before, it opened the launched one.)
#[tokio::test]
async fn open_outside_of_a_tab_whose_launched_harness_exited_opens_nothing() {
    let f = fixture_with(vec![cmd()], |state| state.with_console(no_console));
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    f.state.session(&tab).unwrap().force_kill();
    let deadline = Instant::now() + Duration::from_secs(20);
    while f.state.registry().row(&tab).is_some_and(|r| r.running()) {
        assert!(Instant::now() < deadline, "the tab never stopped");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let res = f
        .app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/open-outside"), None))
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    let body = String::from_utf8_lossy(&bytes).into_owned();
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited");
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(
        body.contains("Resume opens the shell for this terminal, so there is no harness to open in a system terminal."),
        "{body}"
    );
}

/// #410, the owner's ruling 36: with "Allow Marshell to Input" off, Resume on a live tab whose launched harness exited
/// restarts the tab (`Refusal::Off`, and the window's Restart). The bar's plan says so: the harness, by the command the
/// Restart runs (`?for=restart` in the tab's mode), in the launch directory, never "It is already running.".
#[tokio::test]
async fn the_plan_of_a_live_tab_with_input_off_is_the_restart() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    let app = f.app.clone();
    let get = |path: String| {
        let app = app.clone();
        async move {
            let res = app.oneshot(api("GET", &path, None)).await.unwrap();
            (res.status(), json_of(res).await)
        }
    };
    let (status, plan) = get(format!("/v1/sessions/{tab}/resume-plan")).await;
    let (_, restart) = get(format!("/v1/sessions/{tab}/resume-command?for=restart&mode=plan")).await;
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited");
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["start"]["kind"], "harness", "{plan}");
    assert_eq!(plan["start"]["harness"], "stand-in", "{plan}");
    assert_eq!(plan["start"]["command"], restart["command"], "{plan} {restart}");
    assert_eq!(plan["directory"], f.work.path().to_string_lossy().as_ref(), "{plan}");
    assert_eq!(
        plan["note"], "Allow Marshell to Input is off, so Resume restarts the tab with this command.",
        "{plan}"
    );
}

/// The bar's plan for `tab` (`GET .../resume-plan`): its status and its answer.
async fn bar_plan(f: &Fixture, tab: &str) -> (StatusCode, serde_json::Value) {
    let res = f
        .app
        .clone()
        .oneshot(api("GET", &format!("/v1/sessions/{tab}/resume-plan"), None))
        .await
        .unwrap();
    (res.status(), json_of(res).await)
}

/// `POST .../restart` with `body`: its status and its answer, as JSON, or as text when it isn't.
async fn restart_with(f: &Fixture, tab: &str, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let res = f
        .app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/restart"), Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    let answer = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).into_owned()));
    (status, answer)
}

/// Waits until nothing but the shell of the tab, a Command Prompt, runs in it, as the core reads that for "A program
/// runs in the terminal." Call it once `follow` says the harness exited: a second cmd draws the end mark as its prompt
/// and ends after it (`detect::line_with_end`), and until it has, the bar and the click refuse rightly (#604). The
/// line starts nothing after that cmd, so one clear reading is enough. `Err` says what still ran, for the test to
/// assert once it stopped its tab.
async fn only_the_command_prompt_runs(state: &AppState, tab: &str) -> Result<(), String> {
    const BOUND: Duration = Duration::from_secs(20);
    let deadline = Instant::now() + BOUND;
    loop {
        let tree = state.session(tab).and_then(|s| s.shell_tree());
        if tree
            .as_ref()
            .is_some_and(|t| t.processes.is_empty() && t.others_on_console == Some(0))
        {
            return Ok(());
        }
        if Instant::now() > deadline {
            return Err(format!(
                "something besides the shell still ran after {BOUND:?}: {tree:#?}\nscreen: {}",
                screen(state, tab)
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// #410, the owner's rulings 17 and 36: Resume's Restart of a live tab whose launched harness exited (Allow Marshell to
/// Input off) starts only what the bar showed. The bar reads the plan; the harness's resume command changes after that,
/// so the Restart worked out at the click differs, and the click is refused with ruling 17's sentence, nothing
/// restarted. The plan as it is now restarts the tab.
#[tokio::test]
async fn the_restart_click_refuses_a_restart_that_changed_since_the_bar_showed_it() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    let alone = only_the_command_prompt_runs(&f.state, &tab).await;
    let (status, bar) = bar_plan(&f, &tab).await;
    // The harness's resume command changes once the bar has shown it.
    doc["agents"][0]["continue"] = serde_json::json!(["cwd"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let send =
        |shown: &serde_json::Value| serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24, "shown": shown });
    let (changed_status, changed) = restart_with(&f, &tab, send(&bar)).await;
    let untouched = f.state.registry().harness_running(&tab);
    let (_, now) = bar_plan(&f, &tab).await;
    let (now_status, started) = restart_with(&f, &tab, send(&now)).await;
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited");
    assert_eq!(alone, Ok(()));
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "harness", "{bar}");
    assert_eq!(changed_status, StatusCode::CONFLICT, "{changed}");
    assert_eq!(
        changed["reason"], "The Resume command changed. Check the bar and try again.",
        "{changed}"
    );
    assert_eq!(untouched, Some(false), "a refused Restart started nothing");
    assert_ne!(now, bar, "the plan shows the new command");
    assert_eq!(now_status, StatusCode::OK, "{now}: {started}");
}

/// #540: Marshell types into no Command Prompt, so with Allow Marshell to Input on, the bar of a tab whose harness
/// exited there offers a Restart that says why, and the click that sends that plan restarts the tab. Resume's typed line
/// stays refused.
#[tokio::test]
async fn a_command_prompt_tabs_resume_with_input_on_is_a_restart_whose_click_works() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let typist = f.state.typist_for_tests();
    typist.set_allow_input(true).unwrap();
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    // Before the bar too: its Restart is refused while a program runs, as the click is.
    let alone = only_the_command_prompt_runs(&f.state, &tab).await;
    let (status, bar) = bar_plan(&f, &tab).await;
    let typed = typist.resume_live(&tab, None).await;
    let before = f.state.registry().generation(&tab);
    let send = serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24, "shown": bar });
    let (clicked, started) = restart_with(&f, &tab, send).await;
    let after = f.state.registry().generation(&tab);
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited");
    assert_eq!(alone, Ok(()));
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "harness", "{bar}");
    assert_eq!(
        bar["note"],
        "Command Prompt has no safe way to take Marshell's line, so Resume restarts the tab with this command.",
        "{bar}"
    );
    assert!(typed.is_err(), "nothing is typed");
    assert_eq!(clicked, StatusCode::OK, "{started}");
    assert_ne!(after, before, "the click started a new process");
}

/// A Windows PowerShell tab with Marshell's script where `integration` says so, started with Allow Marshell to Input
/// `input`: its harness, the stand-in, ran for `LIFE` seconds, reported the work folder and returned to the shell. Its
/// resume words run the stand-in as long again.
async fn powershell_after_its_harness(integration: bool, input: bool) -> (Fixture, String) {
    shell_after_its_harness("powershell", integration, input).await
}

/// Whether Git Bash is installed: a test that needs it says it skipped where it isn't.
fn has_git_bash() -> bool {
    let found = integrated_shells(&std::env::temp_dir())
        .iter()
        .any(|p| p.id == "git-bash");
    if !found {
        eprintln!("skipped Git Bash: not installed");
    }
    found
}

/// A person's own profile that runs a shell of Git for Windows, by its id: the shell's program in the install. The
/// launchers in `bin` start `usr\bin\bash.exe`; the shells in `usr\bin` have none before them.
fn own_shell(id: &str) -> Option<&'static str> {
    match id {
        "own-bash" => Some(r"usr\bin\bash.exe"),
        "own-git-bash" => Some(r"bin\bash.exe"),
        "own-sh" => Some(r"usr\bin\sh.exe"),
        "own-git-sh" => Some(r"bin\sh.exe"),
        _ => None,
    }
}

/// `powershell_after_its_harness` for the shell `id` of `integrated_shells`, or of `own_shell`.
async fn shell_after_its_harness(id: &str, integration: bool, input: bool) -> (Fixture, String) {
    let own = own_shell(id);
    let (f, profiles) = leftover_fixture(|home| {
        let stock = if own.is_some() { "git-bash" } else { id };
        let mut profile = integrated_shells(home).into_iter().find(|p| p.id == stock).unwrap();
        if let Some(program) = own {
            profile.id = id.into();
            // From the launcher's `<Git>\bin\bash.exe`.
            let git = Path::new(&profile.command[0]).parent().and_then(Path::parent).unwrap();
            profile.command[0] = git.join(program).to_string_lossy().into_owned();
            // What the line leaves in such a profile's tab. The same as bash sets where nothing did, whatever shell this
            // test run was started from.
            profile.env.push(("SHELL".into(), "/usr/bin/bash".into()));
        }
        profile.shell_integration = integration;
        // PSReadLine's history goes to the temp folder, never the developer's own.
        let roaming = home.join("AppData").join("Roaming");
        profile
            .env
            .push(("APPDATA".into(), roaming.to_string_lossy().into_owned()));
        profile
            .env
            .push(("USERPROFILE".into(), home.to_string_lossy().into_owned()));
        vec![profile]
    });
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["sleep-then-exit", LIFE]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    f.state.typist_for_tests().set_allow_input(input).unwrap();
    let tab = create(&f, id, "plan", serde_json::json!({})).await;
    harness_returns(&f, &tab).await;
    // Marshell has no script for `sh`.
    if integration && !id.ends_with("-sh") {
        assert!(leftover_prompt(&f, &profiles[0], &tab).await, "no prompt");
    }
    (f, tab)
}

/// #540, review round 3: in a tab of a person's own bash or sh, the shell that ran the harness's line waits above the one
/// it left at the prompt, and neither is a program of the person's: an idle tab gets its Restart, whether or not its
/// shell attests its prompt, and its click works. The trees are Git for Windows's own.
#[tokio::test]
async fn an_idle_tab_of_a_persons_own_posix_shell_offers_a_restart_whose_click_works() {
    if !has_git_bash() {
        return;
    }
    const STARTED_OFF: &str = "This tab started before Allow Marshell to Input was on";
    const NO_WAY: &str = "This shell doesn't offer Marshell a way to type its line";
    const NOT_YET: &str = "Marshell can't type into zsh, fish or a WSL tab yet";
    // The shell, whether Marshell's script loads, whether it started with the switch on, and why the bar restarts it.
    for (id, integration, input, why) in [
        ("own-bash", true, false, STARTED_OFF),
        ("own-git-bash", true, false, STARTED_OFF),
        ("own-git-bash", false, true, NO_WAY),
        ("own-sh", false, true, NOT_YET),
        ("own-git-sh", true, true, NOT_YET),
    ] {
        let case = format!("{id}, integration {integration}, input {input}");
        let (f, tab) = shell_after_its_harness(id, integration, input).await;
        f.state.typist_for_tests().set_allow_input(true).unwrap();
        let bar = idle_bar(&f, &tab).await;
        let tree = f.state.session(&tab).and_then(|s| s.shell_tree());
        let before = f.state.registry().generation(&tab);
        let (clicked, answer) = restart_with(&f, &tab, restart_click(&bar)).await;
        let after = f.state.registry().generation(&tab);
        stop(&f.state, &tab);
        assert_eq!(bar["start"]["kind"], "harness", "{case}: {bar} {tree:?}");
        assert_eq!(
            bar["note"],
            format!("{why}, so Resume restarts the tab with this command."),
            "{case}: {bar}"
        );
        assert_eq!(clicked, StatusCode::OK, "{case}: {answer}");
        assert_ne!(after, before, "{case}: the click started a new process");
    }
}

/// #540, review round 3: in a tab of a person's own bash profile the harness's line leaves a shell the write pins for
/// Git Bash's own profile alone, so every click on a typed line is refused, at an idle prompt too. The bar offers the
/// Restart from the start instead, and nothing is typed.
#[tokio::test]
async fn a_persons_own_bash_that_takes_no_line_after_its_harness_offers_a_restart() {
    if !has_git_bash() {
        return;
    }
    for id in ["own-bash", "own-git-bash"] {
        let (f, tab) = shell_after_its_harness(id, true, true).await;
        let mut notices = f.state.typed_notices();
        let bar = idle_bar(&f, &tab).await;
        let typed = f.state.typist_for_tests().resume_live(&tab, None).await;
        let (clicked, answer) = restart_with(&f, &tab, restart_click(&bar)).await;
        stop(&f.state, &tab);
        assert_eq!(
            typed,
            Err(marshell_core::server::TypingRefusal::Started),
            "{id}: the write refuses an idle prompt"
        );
        assert!(notices.try_recv().is_err(), "{id}: nothing was typed");
        assert_eq!(bar["start"]["kind"], "harness", "{id}: {bar}");
        assert_eq!(
            bar["note"],
            "This shell doesn't offer Marshell a way to type its line, so Resume restarts the tab with this command.",
            "{id}: {bar}"
        );
        assert_eq!(clicked, StatusCode::OK, "{id}: {answer}");
    }
}

/// The bar of a tab nobody uses: the first plan, whatever it starts, that is still given a second later. Until then the
/// shell may be running its profile's or its prompt's own programs (Git Bash's prompt runs `git`), one after another,
/// which are programs in front.
async fn idle_bar(f: &Fixture, tab: &str) -> serde_json::Value {
    let seen = std::cell::RefCell::new((serde_json::Value::Null, Instant::now()));
    bar_until(f, tab, |bar| {
        let mut seen = seen.borrow_mut();
        if seen.0 != *bar {
            *seen = (bar.clone(), Instant::now());
        }
        !bar["start"].is_null() && seen.1.elapsed() > Duration::from_secs(1)
    })
    .await
}

/// Asks for the tab's plan until `ok` holds of it, for up to 20 s, and gives the last answer.
async fn bar_until(f: &Fixture, tab: &str, ok: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    bar_within(f, tab, Duration::from_secs(20), ok).await
}

/// `bar_until`, for up to `time`.
async fn bar_within(
    f: &Fixture,
    tab: &str,
    time: Duration,
    ok: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let deadline = Instant::now() + time;
    loop {
        let (_, bar) = bar_plan(f, tab).await;
        if ok(&bar) || Instant::now() > deadline {
            return bar;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Waits until the tab's Git Bash prompt has run its own programs (#588, `common::prompts_programs_end`), off the
/// runtime's thread. `Err` says what still ran, for the test to assert once it stopped its tab.
async fn prompts_programs_end(state: &AppState, tab: &str) -> Result<(), String> {
    let (state, tab) = (state.clone(), tab.to_string());
    tokio::task::spawn_blocking(move || common::prompts_programs_end(&state, &tab, || {}))
        .await
        .unwrap()
}

/// Runs `line` at the tab's prompt and waits for the prompt after it.
async fn run_line(f: &Fixture, tab: &str, line: &str) {
    let since = epoch(&f.state, tab);
    let session = f.state.session(tab).unwrap();
    session.write_input(format!("{line}\r").into_bytes());
    // The line's C and D, then the A.
    assert!(
        fresh_prompt(&f.state, tab, since + 2).await,
        "no prompt after {line}: {}",
        screen(&f.state, tab)
    );
}

/// The body of Resume's Restart click on a bar that showed `shown`.
fn restart_click(shown: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24, "shown": shown })
}

/// #540, review round 1: a program in front is the person's to end, so it wins over whatever makes Resume a Restart.
/// While one runs the bar refuses, "Check again" too, and a click on the Restart the bar showed before it started is
/// refused with the program still running. In a tab started before the switch was on, in Command Prompt, and in shells
/// with no script of Marshell's, where only the process list tells. In a PowerShell whose PSReadLine is gone (review
/// round 2), which marks no command and whose cmdlet starts no process, only the typing since its prompt tells.
#[tokio::test]
async fn a_program_in_front_is_never_killed_by_the_restart_a_lasting_refusal_offers() {
    // Each case's Ctrl+C has to reach its program, whatever started this test run.
    common::allow_ctrl_c_in_children();
    const AWAY: &str = "The shell isn't at its prompt.";
    const RUNS: &str = "A program runs in the terminal.";
    const TYPED: &str = "You've typed in this tab since its prompt. Press Ctrl+C for a fresh prompt, then try again.";
    // A program that isn't the tab's harness, whose own refusal comes first.
    const PING: &str = "ping -n 60 127.0.0.1";
    const SUBSHELL: &str = "( echo runs-$((500+40)); read -t 60 waits )";
    const UNTOLD: &str = "Marshell can't tell what runs in the terminal.";
    // The program and words the harness's line leaves its shell with. The fork that started it is gone, as with any
    // Cygwin program run from a prompt, so it is on the console and not in the tree.
    const NESTED: &str = "PROMPT_COMMAND='echo runs-$((500+40))' bash -l";
    // Left running at a fresh prompt of the shell's, where its marks say nothing runs.
    const BEHIND: &str = "ping -n 60 127.0.0.1 > /dev/null & sleep 1; echo runs-$((500+40))";
    // As in a PowerShell that never loaded it: the script's wrapper, which marks each command, is gone with it.
    const NO_READLINE: &str = "Remove-Module PSReadLine -Force; Remove-Item Function:\\PSConsoleHostReadLine";
    // The shell, whether Marshell's script loads, whether it started with the switch on, a line run before the bar is
    // read, the line that then runs in front, and what the bar says of it.
    let mut cases = vec![
        ("powershell", true, false, "", "Start-Sleep 60", AWAY),
        ("powershell", true, false, "", PING, AWAY),
        ("powershell", true, true, NO_READLINE, "Start-Sleep 60", TYPED),
        ("powershell", true, true, NO_READLINE, PING, RUNS),
        ("cmd", true, true, "", PING, RUNS),
        ("powershell", false, true, "", PING, RUNS),
    ];
    if has_git_bash() {
        cases.extend([
            ("git-bash", true, false, "", "read -t 60 waits", AWAY),
            ("git-bash", false, true, "", PING, RUNS),
            ("own-bash", false, true, "", PING, RUNS),
            // A subshell of the person's is a bash too, one step below the shell at the prompt.
            ("own-bash", false, true, "", SUBSHELL, RUNS),
            ("own-git-sh", false, true, "", NESTED, UNTOLD),
            ("own-bash", true, false, "", PING, AWAY),
            ("own-bash", true, false, "", BEHIND, RUNS),
            ("own-git-bash", true, true, "", BEHIND, RUNS),
        ]);
    }
    for (id, integration, input, first, line, said) in cases {
        let case = format!("{id}, integration {integration}, input {input}, {first:?}, {line:?}");
        let (f, tab) = shell_after_its_harness(id, integration, input).await;
        f.state.typist_for_tests().set_allow_input(true).unwrap();
        if !first.is_empty() {
            run_line(&f, &tab, first).await;
        }
        let bar = bar_until(&f, &tab, |bar| bar["start"]["kind"] == "harness").await;
        assert_eq!(bar["start"]["kind"], "harness", "{case}: {bar}");
        let session = f.state.session(&tab).unwrap();
        session.write_input(format!("{line}\r").into_bytes());
        // Until the program itself runs: a shell without Marshell's script may still be running its profile's own
        // programs, which the bar says too, with the line only typed ahead. A builtin shows nothing, and the marks tell.
        let shows = match line {
            PING => "TTL=",
            SUBSHELL | NESTED | BEHIND => "runs-540",
            _ => "",
        };
        // How the person ends it.
        let end = match line {
            NESTED => "exit\r",
            BEHIND => "kill %1\r",
            _ => "\x03",
        };
        let started = wait_until(&f.state, &tab, |st, tab| screen(st, tab).contains(shows)).await;
        assert!(started, "{case}: {}", screen(&f.state, &tab));
        let busy = bar_until(&f, &tab, |bar| bar["reason"] == said).await;
        let recheck = f
            .app
            .clone()
            .oneshot(api("POST", &format!("/v1/sessions/{tab}/resume-plan/recheck"), None))
            .await
            .unwrap();
        let recheck = (recheck.status(), json_of(recheck).await);
        let before = f.state.registry().generation(&tab);
        let (clicked, answer) = restart_with(&f, &tab, restart_click(&bar)).await;
        let after = f.state.registry().generation(&tab);
        let alive = !session.has_exited();
        // Ended by the person, the same Restart is offered again. They press Ctrl+C again if the first one came too soon
        // to reach a builtin, which nothing shows has started.
        let mut idle = serde_json::Value::Null;
        for _ in 0..3 {
            session.write_input(end.as_bytes().to_vec());
            idle = bar_within(&f, &tab, Duration::from_secs(6), |now| now == &bar).await;
            if idle == bar {
                break;
            }
        }
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        assert_eq!(busy["reason"], said, "{case}: {busy} {text}");
        assert_eq!(recheck, (StatusCode::CONFLICT, busy.clone()), "{case}");
        assert_eq!(clicked, StatusCode::CONFLICT, "{case}: {answer}");
        assert_eq!(answer["reason"], said, "{case}: {answer}");
        assert_eq!(after, before, "{case}: nothing restarted");
        assert!(alive, "{case}: the shell still runs");
        assert_eq!(idle, bar, "{case}: {text}");
    }
}

/// #540, review round 1: what a click learned of the shell's settings holds only until its next prompt, since the person
/// may have changed them there. Once they have, the bar shows the typed line again, and a click on the Restart it showed
/// before is refused, nothing restarted.
#[tokio::test]
async fn a_setting_the_person_cleared_since_the_click_brings_the_typed_line_back() {
    if !has_git_bash() {
        return;
    }
    let (f, tab) = shell_after_its_harness("git-bash", true, true).await;
    let typist = f.state.typist_for_tests();
    run_line(&f, &tab, "shopt -s cdspell").await;
    let (_, first) = bar_plan(&f, &tab).await;
    let idle = prompts_programs_end(&f.state, &tab).await;
    let refused = typist.resume_live(&tab, None).await;
    let (_, bar) = bar_plan(&f, &tab).await;
    run_line(&f, &tab, "shopt -u cdspell").await;
    let (_, cleared) = bar_plan(&f, &tab).await;
    let before = f.state.registry().generation(&tab);
    let (clicked, answer) = restart_with(&f, &tab, restart_click(&bar)).await;
    let after = f.state.registry().generation(&tab);
    let text = screen(&f.state, &tab);
    stop(&f.state, &tab);
    assert_eq!(first["start"]["kind"], "types", "{first}");
    assert_eq!(idle, Ok(()));
    assert_eq!(
        refused,
        Err(marshell_core::server::TypingRefusal::NotReady("no-cdspell".into())),
        "{text}"
    );
    assert_eq!(
        bar["note"], "Your bash has cdspell on, so Resume restarts the tab with this command.",
        "{bar}"
    );
    assert_eq!(cleared, first);
    assert_eq!(clicked, StatusCode::CONFLICT, "{answer}");
    assert_eq!(
        answer["reason"],
        "The Resume command changed. Check the bar and try again."
    );
    assert_eq!(after, before, "nothing restarted");
}

/// #540, review round 1: a Git Bash too old for the line says so at its prompt, so its first bar is the Restart, with no
/// click before it. No old bash is at hand, so this one's own version check is made to fail: the report still comes from
/// Marshell's script at a real prompt, with the tab's nonce. The same for line editing turned off, which bash alone says
/// that way.
#[tokio::test]
async fn the_first_bar_says_why_a_shell_that_told_its_prompt_takes_no_line() {
    if !has_git_bash() {
        return;
    }
    for (line, why) in [
        (
            "__marshell_input_new_enough() { return 1; }",
            "This bash is older than 5.1, the oldest bash Marshell types into",
        ),
        ("set +o emacs +o vi", "Line editing is off in this bash"),
    ] {
        let (f, tab) = shell_after_its_harness("git-bash", true, true).await;
        run_line(&f, &tab, line).await;
        // Before the bar too: its Restart is refused while a program runs, as the click is.
        let idle = prompts_programs_end(&f.state, &tab).await;
        let (status, bar) = bar_plan(&f, &tab).await;
        let click = f.state.typist_for_tests().resume_live(&tab, None).await;
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        assert_eq!(idle, Ok(()), "{line}");
        assert_eq!(status, StatusCode::OK, "{line}: {bar} {text}");
        assert_eq!(bar["start"]["kind"], "harness", "{line}: {bar} {text}");
        assert_eq!(
            bar["note"],
            format!("{why}, so Resume restarts the tab with this command."),
            "{line}: {bar}"
        );
        if why.starts_with("Line editing") {
            assert_eq!(click.unwrap_err().typed().message, "Line editing is off in this bash.");
        }
    }
}

/// #540, review round 1: a Restart is sent with why its bar said it restarts, the note included: a plan without one is a
/// stopped tab's, and one with another reason is another bar's.
#[tokio::test]
async fn a_restart_click_without_the_note_its_bar_showed_is_refused() {
    let (f, tab) = shell_after_its_harness("cmd", true, true).await;
    let bar = bar_until(&f, &tab, |bar| bar["start"]["kind"] == "harness").await;
    let before = f.state.registry().generation(&tab);
    let mut stripped = bar.clone();
    stripped.as_object_mut().unwrap().remove("note");
    let mut other = bar.clone();
    other["note"] = serde_json::json!("Allow Marshell to Input is off, so Resume restarts the tab with this command.");
    let mut answers = Vec::new();
    for shown in [&stripped, &other] {
        answers.push(restart_with(&f, &tab, restart_click(shown)).await);
    }
    // With the switch off the same two are refused: no note, and the reason of a bar shown while it was on.
    f.state.typist_for_tests().set_allow_input(false).unwrap();
    let (_, off) = bar_plan(&f, &tab).await;
    for shown in [&stripped, &bar] {
        answers.push(restart_with(&f, &tab, restart_click(shown)).await);
    }
    let after = f.state.registry().generation(&tab);
    stop(&f.state, &tab);
    assert!(bar["note"].is_string(), "{bar}");
    assert_eq!(
        off["note"], other["note"],
        "the switch-off bar, whose click the cases above stand in for"
    );
    for (status, answer) in answers {
        assert_eq!(status, StatusCode::CONFLICT, "{answer}");
        assert_eq!(
            answer["reason"],
            "The Resume command changed. Check the bar and try again."
        );
    }
    assert_eq!(after, before, "nothing restarted");
}

/// The tab's running harness reports the work folder, and then returns to its shell.
async fn harness_returns(f: &Fixture, tab: &str) {
    f.state.registry().report_harness(
        tab,
        marshell_core::registry::HarnessReport::Running {
            agent: "stand-in",
            session_id: None,
            dir: Some(&f.work.path().to_string_lossy()),
        },
    );
    let (_, exited) = follow(&f.state, tab, Duration::from_secs(20)).await;
    assert!(exited, "the harness never read as exited");
}

/// #540: a tab started while Allow Marshell to Input was off has no file for Marshell's line, so every click on a typed
/// Resume would refuse. Once the switch is on, its bar offers a Restart that says so, before any click. The process that
/// Restart starts gets the file, so the tab's next bar shows the typed line.
#[tokio::test]
async fn a_tab_started_before_input_was_on_restarts_and_then_takes_the_line() {
    let (f, tab) = powershell_after_its_harness(true, false).await;
    f.state.typist_for_tests().set_allow_input(true).unwrap();
    let (status, bar) = bar_plan(&f, &tab).await;
    let send = serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24, "shown": bar });
    let (clicked, started) = restart_with(&f, &tab, send).await;
    harness_returns(&f, &tab).await;
    let (_, after) = bar_plan(&f, &tab).await;
    stop(&f.state, &tab);
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "harness", "{bar}");
    assert_eq!(
        bar["note"],
        "This tab started before Allow Marshell to Input was on, so Resume restarts the tab with this command.",
        "{bar}"
    );
    assert_eq!(clicked, StatusCode::OK, "{started}");
    assert_eq!(after["start"]["kind"], "types", "{after}");
}

/// #540: a shell started without Marshell's script never offers its input keys, so the bar offers a Restart that says so.
#[tokio::test]
async fn a_tab_whose_shell_has_no_script_offers_a_restart_that_says_so() {
    let (f, tab) = powershell_after_its_harness(false, true).await;
    let (status, bar) = bar_plan(&f, &tab).await;
    stop(&f.state, &tab);
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "harness", "{bar}");
    assert_eq!(
        bar["note"],
        "This shell doesn't offer Marshell a way to type its line, so Resume restarts the tab with this command.",
        "{bar}"
    );
}

/// #540: what only the shell can say, a click learns. A half-typed line is the person's to clear, so the bar keeps the
/// typed line. A shell whose PSReadLine is gone takes no line at any prompt, so the tab's next bar offers the Restart
/// with the shell's reason, and nothing was typed. "Check again" forgets what the click learned, and the shell's own
/// prompt still says it.
#[tokio::test]
async fn the_bar_after_a_click_the_shell_refused_for_good_offers_a_restart() {
    let (f, tab) = powershell_after_its_harness(true, true).await;
    let typist = f.state.typist_for_tests();
    let mut notices = f.state.typed_notices();
    let session = f.state.session(&tab).unwrap();
    let (_, first) = bar_plan(&f, &tab).await;
    session.write_input(b"$half".to_vec());
    let half = typist.resume_live(&tab, None).await;
    let (_, after_half) = bar_plan(&f, &tab).await;
    session.write_input(b" = 1; Remove-Module PSReadLine -Force; 'gone-540'.ToUpper()\r".to_vec());
    let deadline = Instant::now() + Duration::from_secs(20);
    let gone = loop {
        let answer = typist.resume_live(&tab, None).await;
        if answer
            == Err(marshell_core::server::TypingRefusal::NoInput(Some(
                "no-psreadline".into(),
            )))
            || Instant::now() > deadline
        {
            break answer;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let (status, bar) = bar_plan(&f, &tab).await;
    let recheck = f
        .app
        .clone()
        .oneshot(api("POST", &format!("/v1/sessions/{tab}/resume-plan/recheck"), None))
        .await
        .unwrap();
    let rechecked = json_of(recheck).await;
    let text = screen(&f.state, &tab);
    stop(&f.state, &tab);
    assert_eq!(first["start"]["kind"], "types", "{first}");
    assert!(half.is_err(), "{half:?}");
    assert_eq!(
        after_half, first,
        "a refusal the person can clear changes no plan: {half:?}"
    );
    assert_eq!(
        gone,
        Err(marshell_core::server::TypingRefusal::NoInput(Some(
            "no-psreadline".into()
        ))),
        "{text}"
    );
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "harness", "{bar}");
    assert_eq!(
        bar["note"], "PSReadLine isn't loaded in this PowerShell, so Resume restarts the tab with this command.",
        "{bar}"
    );
    assert!(notices.try_recv().is_err(), "nothing was typed: {text}");
    assert_eq!(rechecked, bar);
}

/// #410, ruling 36 for a tab launched with no mode: the bar's plan carries the mode its Restart is sent with, none
/// here, so the click restarts the command the bar showed, with no mode's flags added. (Before, the Restart needed a
/// mode, and any mode sent changed the command.) A tab launched in a mode carries that mode.
#[tokio::test]
async fn the_restart_plan_carries_the_mode_its_click_sends_none_for_a_tab_with_no_mode() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let plain = create(&f, "cmd", "plan", serde_json::json!({ "mode": null })).await;
    let moded = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let (_, plain_exited) = follow(&f.state, &plain, Duration::from_secs(20)).await;
    let (_, moded_exited) = follow(&f.state, &moded, Duration::from_secs(20)).await;
    let (status, bar) = bar_plan(&f, &plain).await;
    let (_, moded_bar) = bar_plan(&f, &moded).await;
    let send = serde_json::json!({ "cols": 80, "rows": 24, "shown": bar });
    let (clicked, started) = restart_with(&f, &plain, send).await;
    let after = row(&f.app, &plain).await;
    stop(&f.state, &plain);
    stop(&f.state, &moded);
    assert!(plain_exited && moded_exited, "a harness never read as exited");
    assert_eq!(status, StatusCode::OK, "{bar}");
    assert_eq!(bar["start"]["kind"], "harness", "{bar}");
    assert!(bar["start"]["mode"].is_null(), "{bar}");
    assert_eq!(moded_bar["start"]["mode"], "plan", "{moded_bar}");
    assert_eq!(clicked, StatusCode::OK, "{started}");
    assert!(after["mode"].is_null(), "{after}");
}

/// #410, ruling 36 beside the Restart's own check: the live tab's launch directory, where a Restart starts, is gone. The
/// bar shows the refusal the Restart click gives, never a restart the click then refuses.
#[tokio::test]
async fn the_restart_plan_of_a_tab_whose_launch_directory_is_gone_is_the_clicks_refusal() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let launch = f.work.path().join("launch");
    std::fs::create_dir(&launch).unwrap();
    let tab = create(
        &f,
        "cmd",
        "plan",
        serde_json::json!({ "cwd": launch.to_string_lossy() }),
    )
    .await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    // The shell left behind moves out, so its launch directory can go.
    let away = format!("cd /d \"{}\"\r", f.work.path().display());
    f.state.session(&tab).unwrap().write_input(away.into_bytes());
    let deadline = Instant::now() + Duration::from_secs(20);
    while std::fs::remove_dir(&launch).is_err() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let (status, bar) = bar_plan(&f, &tab).await;
    let (clicked, refusal) =
        restart_with(&f, &tab, serde_json::json!({ "mode": "plan", "cols": 80, "rows": 24 })).await;
    stop(&f.state, &tab);
    let gone = format!("Its folder no longer exists: {}", launch.display());
    assert!(exited, "the harness never read as exited");
    assert!(!launch.exists(), "the launch directory never went");
    assert_eq!(clicked, StatusCode::CONFLICT, "{refusal}");
    assert_eq!(refusal["reason"], gone.as_str(), "{refusal}");
    assert_eq!(status, StatusCode::CONFLICT, "{bar}");
    assert_eq!(bar["reason"], gone.as_str(), "{bar}");
}

/// #450, the owner-level criterion: Resume types its line into the shell a supported harness left behind, after a
/// session in which the person typed into the harness, in Windows PowerShell 5.1 and PowerShell 7 (WSL bash comes with
/// #450's bash stage). The harness is the stand-in, launched in a tab started with "Allow Marshell to Input" on: in Plan
/// it reads the person's lines (`fake-agent echo`) until they type `exit`. It reports a folder whose name holds a space,
/// a `'` and a `‘`, as a harness's hook does. Resume (`Typist::resume_live`) then builds its line and types it: its
/// resume words run the stand-in by its absolute path as `fake-agent cwd`, which prints the folder it runs in.
#[tokio::test]
async fn resume_types_its_line_into_the_powershell_a_harness_left_after_the_person_typed_into_it() {
    let shells: Vec<Profile> = integrated_shells(&std::env::temp_dir())
        .into_iter()
        .filter(|p| p.family == ShellFamily::PowerShell)
        .collect();
    assert!(!shells.is_empty(), "Windows PowerShell is always there");
    for profile in shells {
        // PSReadLine keeps its history under APPDATA (pwsh 7) or USERPROFILE (Windows PowerShell 5.1): both point into
        // the temp folder, so the lines this test runs never join the developer's own history (review Minor 9).
        let (f, _) = leftover_fixture(|home| {
            integrated_shells(home)
                .into_iter()
                .filter(|p| p.id == profile.id)
                .map(|mut p| {
                    let roaming = home.join("AppData").join("Roaming");
                    p.env.push(("APPDATA".into(), roaming.to_string_lossy().into_owned()));
                    p.env.push(("USERPROFILE".into(), home.to_string_lossy().into_owned()));
                    p
                })
                .collect()
        });
        let history = f
            .work
            .path()
            .join(r"AppData\Roaming\Microsoft\Windows\PowerShell\PSReadLine\ConsoleHost_history.txt");
        let agents = f._home.path().join("agents.json");
        let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
        doc["agents"][0]["modes"]["plan"] = serde_json::json!(["echo"]);
        doc["agents"][0]["continue"] = serde_json::json!(["cwd"]);
        std::fs::write(&agents, doc.to_string()).unwrap();
        let typist = f.state.typist_for_tests();
        typist.set_allow_input(true).unwrap();
        let tab = create(&f, &profile.id, "plan", serde_json::json!({})).await;
        let deadline = Instant::now() + Duration::from_secs(20);
        while f.state.registry().harness_running(&tab) != Some(true) {
            assert!(Instant::now() < deadline, "{}: the harness never ran", profile.id);
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let worked = f.work.path().join("it's a \u{2018}dir\u{2019}");
        std::fs::create_dir(&worked).unwrap();
        let worked_text = worked.to_string_lossy().into_owned();
        f.state.registry().report_harness(
            &tab,
            marshell_core::registry::HarnessReport::Running {
                agent: "stand-in",
                session_id: None,
                dir: Some(&worked_text),
            },
        );
        let session = f.state.session(&tab).unwrap();
        session.write_input(b"hello harness\r".to_vec());
        let deadline = Instant::now() + Duration::from_secs(20);
        while !screen(&f.state, &tab).contains("got:hello harness") {
            assert!(
                Instant::now() < deadline,
                "{}: the harness never read the person's line: {}",
                profile.id,
                screen(&f.state, &tab)
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        session.write_input(b"exit\r".to_vec());
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        let prompt = leftover_prompt(&f, &profile, &tab).await;
        // The prompt drawn and PSReadLine reading, then the window's focus moves to the Resume button and back.
        tokio::time::sleep(Duration::from_millis(500)).await;
        session.write_input(b"\x1b[O".to_vec());
        session.write_input(b"\x1b[I".to_vec());
        let resumed = typist.resume_live(&tab, None).await;
        let deadline = Instant::now() + Duration::from_secs(20);
        while resumed.is_ok() && !screen(&f.state, &tab).contains("it's a ") && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let in_history = loop {
            let found = std::fs::read_to_string(&history).is_ok_and(|text| text.contains("Set-Location -LiteralPath"));
            if found || resumed.is_err() || Instant::now() > deadline {
                break found;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        };
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        assert!(exited, "{}: the harness never read as exited; {text:?}", profile.id);
        assert!(prompt, "{}: no prompt after the harness; {text:?}", profile.id);
        assert_eq!(resumed, Ok(()), "{}: {text}", profile.id);
        assert!(
            text.contains("it's a "),
            "{}: Resume's line never ran in the harness's folder: {text}",
            profile.id
        );
        assert!(
            in_history,
            "{}: Resume's line isn't in the temp history {}",
            profile.id,
            history.display()
        );
    }
}

/// #411, the owner's ruling 17: a harness that never reported where it worked leaves no folder its conversation is
/// known to live in, so Resume into its shell is refused, never typed for the launch folder.
#[tokio::test]
async fn resume_into_a_shell_whose_harness_never_reported_its_folder_is_refused() {
    let f = fixture(vec![cmd()]);
    let agents = f._home.path().join("agents.json");
    let mut doc: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&agents).unwrap()).unwrap();
    doc["agents"][0]["continue"] = serde_json::json!(["exit", "0"]);
    std::fs::write(&agents, doc.to_string()).unwrap();
    let tab = create(&f, "cmd", "manual", serde_json::json!({})).await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    assert!(exited, "the harness never read as exited");
    let typist = f.state.typist_for_tests();
    typist.set_allow_input(true).unwrap();
    let line = f.state.resume_line_for_tests(&tab).await;
    let resumed = typist.resume_live(&tab, None).await;
    stop(&f.state, &tab);
    assert!(
        matches!(line, Err(marshell_core::server::TypingRefusal::Folder(_))),
        "{line:?}"
    );
    assert_eq!(resumed, line.map(|_| ()));
}

#[tokio::test]
async fn a_plain_shell_has_no_harness_to_follow() {
    let f = fixture(vec![cmd()]);
    let body =
        serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "cmd", "cwd": f.work.path().to_string_lossy() });
    let res = f
        .app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let tab = json_of(res).await["tab_id"].as_str().unwrap().to_string();
    let value = f.state.registry().harness_running(&tab);
    stop(&f.state, &tab);
    assert_eq!(value, None);
}

#[tokio::test]
async fn an_elevated_launch_reports_its_end_the_same_way() {
    // The elevated helper's pipes feed the same reader as a local pty: a session marked elevated stands in for it.
    for profile in shells() {
        let f = fixture_with(vec![profile.clone()], |state| {
            state.with_elevated_spawner(std::sync::Arc::new(|id, spec| {
                marshell_core::pty::Session::spawn_marked_elevated_for_tests(id, spec)
            }))
        });
        // Only the window's own door starts a terminal as administrator. It starts the agent in its own mode (Manual
        // here), so the stand-in exits at once.
        let body = serde_json::json!({
            "cols": 80, "rows": 24, "profile_id": profile.id, "cwd": f.work.path().to_string_lossy(),
            "agent": "stand-in", "elevated": true,
        });
        let created = f
            .state
            .trusted_for_tests()
            .create(serde_json::from_value(body).unwrap())
            .await;
        let tab = created.unwrap_or_else(|e| panic!("{}: {e}", profile.id)).tab_id;
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        let shown = row(&f.app, &tab).await;
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        assert_eq!(shown["elevated"], true, "{}: {shown}", profile.id);
        assert_eq!(shown["mode"], "manual", "{}: {shown}", profile.id);
        // The shell stays: the value is the harness's end, not the tab's.
        assert_eq!(shown["state"]["kind"], "running", "{}: {shown}", profile.id);
        assert!(exited, "{}: the value never said the harness exited", profile.id);
        assert!(
            !shows_a_mark(&text),
            "{}: the end mark shows on screen: {text:?}",
            profile.id
        );
    }
}

#[tokio::test]
async fn ctrl_c_in_the_harness_still_reads_as_exited() {
    // Ctrl+C reaches every program on the console, the shell too. The stand-in dies of it; the shell stays.
    common::allow_ctrl_c_in_children();
    let mut results = Vec::new();
    for profile in shells() {
        let f = fixture(vec![profile.clone()]);
        let tab = create(&f, &profile.id, "full-auto", serde_json::json!({})).await;
        let session = f.state.session(&tab).unwrap();
        let start = Instant::now();
        while !session
            .foreground_chain()
            .is_some_and(|c| c.iter().any(|p| p == "stand-in-marshell-test"))
            && start.elapsed() < Duration::from_secs(20)
        {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        // As a person would: once it has started, and again if the first one came too soon to reach it.
        let gone = || {
            session
                .foreground_chain()
                .is_some_and(|c| !c.iter().any(|p| p == "stand-in-marshell-test"))
        };
        for sent in 1..=3 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            session.write_input(b"\x03".to_vec());
            let start = Instant::now();
            while !gone() && start.elapsed() < Duration::from_secs(3) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if gone() {
                eprintln!("{}: Ctrl+C sent {sent} time(s)", profile.id);
                break;
            }
        }
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(10)).await;
        let chain = session.foreground_chain();
        let alive = !session.has_exited();
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        results.push((profile.id, alive, chain, exited, text));
    }
    for (id, alive, chain, exited, text) in &results {
        assert!(alive, "{id}: the shell ended with the harness; {results:?}");
        assert_eq!(
            chain,
            &Some(Vec::new()),
            "{id}: the stand-in outlived Ctrl+C; {results:?}"
        );
        assert!(
            exited,
            "{id}: the value never said exited after Ctrl+C; screen {text:?}; {results:?}"
        );
    }
}

#[tokio::test]
async fn a_harness_that_catches_ctrl_c_still_runs_until_it_exits() {
    // A harness takes Ctrl+C itself (to stop a turn) and runs on. The shell sees the Ctrl+C too, and must neither write
    // the end mark then nor drop it once the harness does exit.
    common::allow_ctrl_c_in_children();
    let mut results = Vec::new();
    for profile in shells() {
        let f = fixture(vec![profile.clone()]);
        let tab = create(&f, &profile.id, "bypass", serde_json::json!({})).await;
        let start = Instant::now();
        while !screen(&f.state, &tab).contains("catching") && start.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let session = f.state.session(&tab).unwrap();
        session.write_input(b"\x03".to_vec());
        let start = Instant::now();
        while !screen(&f.state, &tab).contains("caught") && start.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
        let caught = screen(&f.state, &tab).contains("caught");
        let still = session
            .foreground_chain()
            .is_some_and(|c| c.iter().any(|p| p == "stand-in-marshell-test"));
        let during = f.state.registry().harness_running(&tab);
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(10)).await;
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        results.push((profile.id, caught, still, during, exited, text));
    }
    for (id, caught, still, during, exited, _) in &results {
        assert!(
            *caught && *still,
            "{id}: the stand-in didn't catch Ctrl+C and run on; {results:?}"
        );
        assert_eq!(
            during,
            &Some(true),
            "{id}: Ctrl+C read as the harness's end; {results:?}"
        );
        assert!(
            exited,
            "{id}: the end after a caught Ctrl+C was never seen; {results:?}"
        );
    }
}

/// A fixture whose own agent is a batch file that runs the stand-in, the way many harnesses are installed (a `.cmd`
/// shim). cmd asks "Terminate batch job (Y/N)?" when Ctrl+C stops a program a batch file runs.
fn fixture_through_a_batch_file(profiles: Vec<Profile>) -> Fixture {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = stand_in_dir();
    let wrapper = dir.path().join("stand-in-marshell-test.cmd");
    let exe = dir.path().join(STAND_IN);
    std::fs::write(&wrapper, format!("@echo off\r\n\"{}\" %*\r\n", exe.display())).unwrap();
    own_agent(home.path(), &wrapper);
    let state = state_in(home.path(), profiles);
    let app = router(state.clone());
    Fixture {
        _home: home,
        work,
        _reaper: StandInReaper::new(&exe),
        _dir: dir,
        state,
        app,
    }
}

#[tokio::test]
async fn ctrl_c_at_cmds_terminate_batch_job_prompt_still_reads_as_exited() {
    // The stand-in dies of Ctrl+C under a batch file, and cmd asks whether to end the batch job. Whatever the person
    // answers, the harness has ended, and the value says so.
    common::allow_ctrl_c_in_children();
    let mut results = Vec::new();
    for answer in ["Y", "N"] {
        let f = fixture_through_a_batch_file(vec![cmd()]);
        let tab = create(&f, "cmd", "full-auto", serde_json::json!({})).await;
        let session = f.state.session(&tab).unwrap();
        let stand_in_runs = || {
            session
                .foreground_chain()
                .is_some_and(|c| c.iter().any(|p| p == "stand-in-marshell-test"))
        };
        let start = Instant::now();
        while !stand_in_runs() {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "{answer}: the stand-in never started"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let asked = || screen(&f.state, &tab).contains("Terminate batch job");
        for _ in 0..3 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            session.write_input(b"\x03".to_vec());
            let start = Instant::now();
            while !asked() && start.elapsed() < Duration::from_secs(3) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // Another Ctrl+C only while the stand-in still runs: one at cmd's question would answer it (#438).
            if asked() || !stand_in_runs() {
                break;
            }
        }
        // Ctrl+C has ended the stand-in: wait for cmd's question itself, however slowly the screen comes.
        let start = Instant::now();
        while !asked() && start.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let was_asked = asked();
        // As a person does: the letter, then Enter.
        session.write_input(format!("{answer}\r").into_bytes());
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(10)).await;
        // The mark comes only once the batch, and so the stand-in, has returned: the stand-in is gone already.
        let at_mark = session.foreground_chain();
        let stand_in_at_mark = at_mark
            .as_ref()
            .is_some_and(|c| c.iter().any(|p| p == "stand-in-marshell-test"));
        // The mark is the prompt of the launch line's second cmd, drawn before it reads `nul` and ends: what runs below
        // the shell is read once that cmd has gone (#438).
        let mut chain = at_mark;
        let start = Instant::now();
        while exited && chain != Some(Vec::new()) && start.elapsed() < Duration::from_secs(10) {
            tokio::time::sleep(Duration::from_millis(50)).await;
            chain = session.foreground_chain();
        }
        let alive = !session.has_exited();
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        results.push((answer, was_asked, alive, chain, exited, text, stand_in_at_mark));
    }
    for (answer, was_asked, alive, chain, exited, text, stand_in_at_mark) in &results {
        assert!(
            was_asked,
            "{answer}: cmd never asked to end the batch job; screen {text:?}"
        );
        assert!(alive, "{answer}: the shell ended with the harness; {results:?}");
        assert!(!stand_in_at_mark, "{answer}: the stand-in outlived Ctrl+C; {results:?}");
        assert_eq!(
            chain,
            &Some(Vec::new()),
            "{answer}: something still runs below the shell; {results:?}"
        );
        assert!(
            exited,
            "{answer}: the value never said exited after the answer; {results:?}"
        );
        assert!(!shows_a_mark(text), "{answer}: the end mark shows on screen: {text:?}");
    }
}

#[tokio::test]
async fn cmd_launches_whatever_comspec_says() {
    // COMSPEC can name another command processor, under a folder with a space (Take Command in Program Files). The
    // launch must not run through it: the stand-in still runs, and its end is still seen.
    let mut profile = cmd();
    profile.env = vec![("COMSPEC".into(), r"C:\Program Files\JPSoft\TCMD35\tcc.exe".into())];
    let f = fixture(vec![profile]);
    let tab = create(&f, "cmd", "plan", serde_json::json!({})).await;
    let (running_seen, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
    let text = screen(&f.state, &tab);
    stop(&f.state, &tab);
    assert!(running_seen, "the stand-in never ran; screen {text:?}");
    assert!(exited, "the value never said exited; screen {text:?}");
    assert!(!text.contains("not recognized"), "{text:?}");
}

#[tokio::test]
async fn a_harness_that_exits_at_once_is_seen_every_time() {
    // A startup crash: the stand-in exits as soon as it starts. Twenty launches per shell, five at a time.
    for profile in shells() {
        let f = fixture(vec![profile.clone()]);
        let mut seen = 0;
        for _ in 0..4 {
            let mut tabs = Vec::new();
            for _ in 0..5 {
                tabs.push(create(&f, &profile.id, "manual", serde_json::json!({})).await);
            }
            for tab in tabs {
                let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
                let text = screen(&f.state, &tab);
                stop(&f.state, &tab);
                assert!(
                    !shows_a_mark(&text),
                    "{}: the end mark shows on screen: {text:?}",
                    profile.id
                );
                seen += usize::from(exited);
            }
        }
        assert_eq!(seen, 20, "{}: exits seen out of 20", profile.id);
    }
}

/// Where the recognised harness's plain command leads: a batch file that runs the stand-in for a few seconds, the way a
/// recognised harness (which starts with no mode) is installed. Read by `find_recognised`, a plain function.
static RECOGNISED_PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn find_recognised(command: &str) -> Option<PathBuf> {
    match command {
        "aider" => RECOGNISED_PROGRAM.get().cloned(),
        other => Some(PathBuf::from(other)),
    }
}

/// #357: a recognised harness started from the launcher runs inside its shell, which stays when the harness exits. The
/// notifier follows the end mark's value (`harness_running`) and tells that stop once, naming the harness's terminal.
#[tokio::test]
async fn a_recognised_harness_started_from_the_launcher_raises_a_stop_when_it_exits() {
    use marshell_core::notify::{NotifyRequest, NotifySink};
    use marshell_protocol::api::UiView;

    let dir = stand_in_dir();
    let wrapper = dir.path().join("aider.cmd");
    let exe = dir.path().join(STAND_IN);
    // After `dir`, so on an unwind it drops first: the stand-in is stopped by its PID before its folder goes.
    let reaper = StandInReaper::new(&exe);
    std::fs::write(
        &wrapper,
        format!("@echo off\r\n\"{}\" sleep-then-exit 3 %*\r\n", exe.display()),
    )
    .unwrap();
    RECOGNISED_PROGRAM.set(wrapper).unwrap();
    // The launch line runs the harness by its command word, `aider`, which the shell looks up on its PATH: the folder of
    // the batch file goes first on the tab's, and on no other.
    let path = format!("{};{}", dir.path().display(), std::env::var("PATH").unwrap_or_default());
    for mut profile in shells() {
        profile.env = vec![("PATH".into(), path.clone())];
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let state = state_in(home.path(), vec![profile.clone()]).with_agent_path(find_recognised);
        let app = router(state.clone());
        state.report_view(UiView {
            window_focused: false,
            visible_tabs: vec![],
            main_tab: None,
        });
        let got: std::sync::Arc<std::sync::Mutex<Vec<NotifyRequest>>> = Default::default();
        let sink: NotifySink = {
            let got = got.clone();
            std::sync::Arc::new(move |req| got.lock().unwrap().push(req))
        };
        let notifier = marshell_core::notify::spawn(state.clone(), sink);
        // The notifier's first look only records: let it have it before the harness starts.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let body = serde_json::json!({
            "cols": 80, "rows": 24, "profile_id": profile.id, "cwd": work.path().to_string_lossy(),
            "agent": "aider", "name": "g1",
        });
        let res = app
            .clone()
            .oneshot(api("POST", "/v1/sessions", Some(body)))
            .await
            .unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        assert_eq!(
            status,
            StatusCode::OK,
            "{}: {}",
            profile.id,
            String::from_utf8_lossy(&bytes)
        );
        let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let tab = json["tab_id"].as_str().unwrap().to_string();
        tokio::time::sleep(Duration::from_millis(800)).await;
        let silent_while_running = got.lock().unwrap().is_empty();
        let (running_seen, exited) = follow(&state, &tab, Duration::from_secs(20)).await;
        // The notifier looks every 250 ms.
        let start = Instant::now();
        while got.lock().unwrap().is_empty() && start.elapsed() < Duration::from_secs(5) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let seen = got.lock().unwrap().clone();
        let shown = row(&app, &tab).await;
        stop(&state, &tab);
        notifier.abort();
        assert!(
            silent_while_running,
            "{}: a notice came while it ran: {seen:?}",
            profile.id
        );
        assert!(
            running_seen,
            "{}: the stand-in never ran in front of the shell",
            profile.id
        );
        assert!(exited, "{}: the harness never read as exited", profile.id);
        assert_eq!(
            shown["state"]["kind"], "running",
            "{}: the shell stays: {shown}",
            profile.id
        );
        assert_eq!(seen.len(), 1, "{}: got {seen:?}", profile.id);
        let banner = seen[0].banner.as_ref().expect("a banner");
        assert!(banner.title.ends_with("g1 stopped"), "{}: {banner:?}", profile.id);
        assert_eq!(banner.body, "Stopped running.", "{}", profile.id);
        assert_eq!(banner.tab_id.as_deref(), Some(tab.as_str()), "{}", profile.id);
    }
    drop(reaper);
    drop(dir);
}

/// The folder of the launcher scripts of `a_conversation_whose_harness_left_its_shell_resumes_from_history`, read by
/// `find_supported`, a plain function.
static SUPPORTED_PROGRAMS: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn find_supported(command: &str) -> Option<PathBuf> {
    Some(SUPPORTED_PROGRAMS.get()?.join(format!("{command}.cmd")))
}

/// #647: a harness exits with no `SessionEnd` report and its shell stays, so only the launch line's end mark says it
/// left. While it ran, though it never reported a status, History refused its conversation; now Resume, and Fork where
/// the harness has it, start a new tab, and the old tab keeps its shell. Every harness whose conversations History lists.
#[tokio::test]
async fn a_conversation_whose_harness_left_its_shell_resumes_from_history() {
    const SESSION: &str = "00000000-0000-4000-8000-000000000647";
    let dir = stand_in_dir();
    let exe = dir.path().join(STAND_IN);
    // After `dir`, so on an unwind it drops first: the stand-ins are stopped by their PIDs before their folder goes.
    let reaper = StandInReaper::new(&exe);
    for command in ["claude", "codex"] {
        std::fs::write(
            dir.path().join(format!("{command}.cmd")),
            format!("@echo off\r\n\"{}\" sleep-then-exit 4\r\n", exe.display()),
        )
        .unwrap();
    }
    SUPPORTED_PROGRAMS.set(dir.path().to_path_buf()).unwrap();
    // The launch line runs the harness by its command word: the scripts' folder goes first on the tab's PATH.
    let path = format!("{};{}", dir.path().display(), std::env::var("PATH").unwrap_or_default());
    for (agent, file) in [
        ("claude", format!("{SESSION}.jsonl")),
        ("codex", format!("rollout-2026-12-25T10-00-00-{SESSION}.jsonl")),
    ] {
        for mut profile in [cmd(), windows_powershell()] {
            let case = format!("{agent} in {}", profile.id);
            profile.env = vec![("PATH".into(), path.clone())];
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            // No version is known, so the row never shows a live status.
            let state = state_in(home.path(), vec![profile.clone()])
                .with_claude_version(None)
                .with_agent_path(find_supported);
            let app = router(state.clone());
            let post = async |path: &str, body: serde_json::Value| {
                let res = app.clone().oneshot(api("POST", path, Some(body))).await.unwrap();
                let status = res.status();
                (status, json_of(res).await)
            };
            let cwd = work.path().to_string_lossy().into_owned();
            let (status, created) = post(
                "/v1/sessions",
                serde_json::json!({"cols": 80, "rows": 24, "profile_id": profile.id, "cwd": cwd, "agent": agent}),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{case}: {created}");
            let tab = created["tab_id"].as_str().unwrap().to_string();
            let transcript = work.path().join(&file);
            std::fs::write(&transcript, "{}\n").unwrap();
            let start = serde_json::json!({
                "hook_event_name": "SessionStart", "session_id": SESSION, "cwd": cwd,
                "transcript_path": transcript.to_string_lossy(),
            });
            let mut hook = api("POST", "/v1/hook", Some(start));
            for (name, value) in [
                ("x-marshell-role", "event"),
                ("x-marshell-agent", agent),
                ("x-marshell-tab", &tab),
                ("x-marshell-version", "0.0.0"),
            ] {
                hook.headers_mut().insert(name, value.parse().unwrap());
            }
            let hooked = app.clone().oneshot(hook).await.unwrap().status();
            let size = || serde_json::json!({"cols": 80, "rows": 24});
            let conversation = format!("/v1/history/{agent}/{SESSION}");
            let live = row(&app, &tab).await["live"].clone();
            let while_running = post(&format!("{conversation}/resume"), size()).await;
            let ran = state.registry().harness_running(&tab);

            let (_, exited) = follow(&state, &tab, Duration::from_secs(20)).await;
            let resumed = post(&format!("{conversation}/resume"), size()).await;
            let forked = post(&format!("{conversation}/fork"), size()).await;
            let shell_stays = state.session(&tab).is_some_and(|s| !s.has_exited());
            let left = state.registry().harness_running(&tab);
            for tab in [Some(&created), Some(&resumed.1), Some(&forked.1)]
                .into_iter()
                .flatten()
            {
                if let Some(tab) = tab["tab_id"].as_str() {
                    stop(&state, tab);
                }
            }

            assert_eq!(hooked, StatusCode::NO_CONTENT, "{case}");
            assert!(live.is_null(), "{case}: {live}");
            assert_eq!(ran, Some(true), "{case}: it left before the first Resume was asked");
            assert_eq!(while_running.0, StatusCode::CONFLICT, "{case}: {}", while_running.1);
            assert_eq!(
                while_running.1["reason"], "This conversation is already running in a terminal. Use Go to terminal.",
                "{case}"
            );
            assert!(exited, "{case}: the harness never read as exited");
            assert_eq!(resumed.0, StatusCode::OK, "{case}: {}", resumed.1);
            assert_ne!(resumed.1["tab_id"], tab.as_str(), "{case}");
            // Codex has no fork.
            let forks = if agent == "claude" {
                StatusCode::OK
            } else {
                StatusCode::CONFLICT
            };
            assert_eq!(forked.0, forks, "{case}: {}", forked.1);
            assert!(shell_stays, "{case}: the old tab's shell ended");
            assert_eq!(left, Some(false), "{case}: something started in the old tab");
        }
    }
    drop(reaper);
    drop(dir);
}

/// SCOPE.md's exception of 2026-12-07: a stand-in a launcher script started is stopped by its PID, which the reaper
/// finds by the stand-in's full path. One with the same name in another folder is not its to stop.
#[test]
fn the_reaper_stops_its_own_stand_in_by_its_pid_and_no_other() {
    let start = |dir: &tempfile::TempDir| {
        std::process::Command::new(dir.path().join(STAND_IN))
            .arg("sleep")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap()
    };
    let ours = stand_in_dir();
    let other = stand_in_dir();
    let mut mine = start(&ours);
    let mut theirs = start(&other);
    let reaper = StandInReaper::new(&ours.path().join(STAND_IN));
    drop(reaper);
    let begin = Instant::now();
    while mine.try_wait().unwrap().is_none() && begin.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(50));
    }
    let mine_ended = mine.try_wait().unwrap().is_some();
    let theirs_ran = theirs.try_wait().unwrap().is_none();
    let _ = mine.kill();
    let _ = theirs.kill();
    let _ = mine.wait();
    let _ = theirs.wait();
    assert!(mine_ended, "the reaper left its own stand-in running");
    assert!(theirs_ran, "the reaper stopped a stand-in of another folder");
}

/// #423: the shells with integration on, as a person's profiles have it: cmd, Windows PowerShell, PowerShell 7 where it
/// is on PATH, and Git Bash where it is installed (with `HOME` in `home`, so no rc of the person's loads).
fn integrated_shells(home: &Path) -> Vec<Profile> {
    let mut list = shells();
    let git_bash = Path::new(r"C:\Program Files\Git\bin\bash.exe");
    if git_bash.is_file() {
        let mut profile = common::family_profile(
            "git-bash",
            vec![git_bash.to_string_lossy().into_owned(), "-l".into()],
            ShellFamily::Posix,
        );
        profile.env.push(("HOME".into(), home.to_string_lossy().into_owned()));
        list.push(profile);
    } else {
        eprintln!("skipped Git Bash: not installed");
    }
    for profile in &mut list {
        profile.shell_integration = true;
        // cmd as it is detected: integration takes a cmd with no arguments of its own.
        if profile.family == ShellFamily::Cmd {
            profile.command = vec!["cmd.exe".into()];
        }
    }
    list
}

/// A fixture whose own agent, the stand-in, prints a plain prompt, command and end mark with code 7 and exits in Auto
/// edit (fake-agent's `osc133`), says whether it got the tab's nonce in Full auto, and runs two seconds in Plan.
fn leftover_fixture(profiles: impl FnOnce(&Path) -> Vec<Profile>) -> (Fixture, Vec<Profile>) {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = stand_in_dir();
    let exe = dir.path().join(STAND_IN);
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": [exe.to_string_lossy()], "exe_names": ["stand-in-marshell-test"],
        "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {
            "manual": ["exit", "0"],
            "plan": ["sleep-then-exit", LIFE],
            "auto-edit": ["osc133"],
            "full-auto": ["env-present", "MARSHELL_NONCE", "__marshell_n"],
            "bypass": ["catch-ctrl-c", "4"],
        },
    });
    std::fs::write(
        home.path().join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
    let profiles = profiles(work.path());
    let state = state_in(home.path(), profiles.clone());
    let app = router(state.clone());
    let fixture = Fixture {
        _home: home,
        work,
        _reaper: StandInReaper::new(&exe),
        _dir: dir,
        state,
        app,
    };
    (fixture, profiles)
}

/// Waits until the shell the launched harness left behind is at its own prompt: an attested one where the shell attests
/// its marks (every shell but cmd), the prompt mark of a cmd, whose marks carry no nonce, after the harness's end mark.
async fn leftover_prompt(f: &Fixture, profile: &Profile, tab: &str) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        let at_prompt = if profile.family == ShellFamily::Cmd {
            row(&f.app, tab).await["command"]["kind"] == "prompt"
        } else {
            f.state.session(tab).and_then(|s| s.shell_state()) == Some(marshell_core::pty::ShellState::Prompt)
        };
        if at_prompt {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// #423 (the owner's ruling on #411, question 13): the shell a launched harness leaves behind has integration, so it
/// marks its own prompt once the harness returns, with the tab's nonce where the shell has a script. What the harness
/// printed while it ran (a plain prompt and a command that ended with 7) never reached the row.
#[tokio::test]
async fn a_launched_harnesss_shell_marks_its_own_prompt_once_the_harness_returns() {
    for profile in integrated_shells(&std::env::temp_dir()) {
        let (f, _) = leftover_fixture(|home| {
            integrated_shells(home)
                .into_iter()
                .filter(|p| p.id == profile.id)
                .collect()
        });
        let tab = create(&f, &profile.id, "auto-edit", serde_json::json!({})).await;
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        let prompt = leftover_prompt(&f, &profile, &tab).await;
        let shown = row(&f.app, &tab).await;
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        assert!(exited, "{}: the harness never read as exited; {text:?}", profile.id);
        assert!(
            prompt,
            "{}: the shell left behind never marked its prompt; {text:?}",
            profile.id
        );
        assert_eq!(shown["command"]["kind"], "prompt", "{}: {shown}", profile.id);
        assert_ne!(
            shown["command"]["last_exit"], 7,
            "{}: the harness's own marks reached the row: {shown}",
            profile.id
        );
    }
}

/// #423: the tab's nonce goes to the shell's script alone, never to the harness that runs before it.
#[tokio::test]
async fn a_launched_harness_never_gets_the_tabs_nonce() {
    for profile in integrated_shells(&std::env::temp_dir()) {
        if profile.family == ShellFamily::Cmd {
            continue;
        }
        let (f, _) = leftover_fixture(|home| {
            integrated_shells(home)
                .into_iter()
                .filter(|p| p.id == profile.id)
                .collect()
        });
        let tab = create(&f, &profile.id, "full-auto", serde_json::json!({})).await;
        let start = Instant::now();
        while !screen(&f.state, &tab).contains("MARSHELL_NONCE=") && start.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let text = screen(&f.state, &tab);
        let prompt = leftover_prompt(&f, &profile, &tab).await;
        stop(&f.state, &tab);
        assert!(text.contains("MARSHELL_NONCE=absent"), "{}: {text:?}", profile.id);
        assert!(prompt, "{}: the shell left behind never attested", profile.id);
    }
}

/// #423: a Git Bash login profile that leaves `set -a` on exports every variable set after it, and the variable that keeps
/// the nonce past the harness is never one of them.
#[tokio::test]
async fn a_login_profile_that_exports_every_variable_still_keeps_the_nonce_from_the_harness() {
    if !integrated_shells(&std::env::temp_dir())
        .iter()
        .any(|p| p.id == "git-bash")
    {
        eprintln!("skipped Git Bash: not installed");
        return;
    }
    let (f, profiles) = leftover_fixture(|home| {
        std::fs::write(home.join(".bash_profile"), "set -a\n").unwrap();
        integrated_shells(home)
            .into_iter()
            .filter(|p| p.id == "git-bash")
            .collect()
    });
    let tab = create(&f, "git-bash", "full-auto", serde_json::json!({})).await;
    let start = Instant::now();
    while !screen(&f.state, &tab).contains("__marshell_n=") && start.elapsed() < Duration::from_secs(20) {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let text = screen(&f.state, &tab);
    let prompt = leftover_prompt(&f, &profiles[0], &tab).await;
    stop(&f.state, &tab);
    assert!(text.contains("MARSHELL_NONCE=absent"), "{text:?}");
    assert!(text.contains("__marshell_n=absent"), "{text:?}");
    assert!(prompt, "the shell left behind never attested");
}

/// #423 and #478, end to end on Windows: in the shell a launched harness left behind, a harness's hook names the row only
/// where it can tell that harness runs in front (the owner's rule 2 of 2026-12-10). Where the watcher has read another
/// program in front (a stand-in it names no agent for), and in cmd, which sends no Executed mark, the hook names nothing
/// and folds nothing: the row waits for the watcher's own reading. When the program exits, the shell's own prompt leaves
/// the row the shell's. Each supported harness in turn, in the same tab, each by its own start report (Antigravity's
/// names its conversation `conversationId`).
#[tokio::test]
async fn a_harness_typed_in_a_launched_tabs_shell_leaves_the_row_at_its_shells_next_prompt() {
    let harnesses = [
        (
            "claude",
            serde_json::json!({"hook_event_name": "SessionStart", "session_id": "typed-c"}),
        ),
        (
            "codex",
            serde_json::json!({"hook_event_name": "SessionStart", "session_id": "typed-x"}),
        ),
        (
            "antigravity",
            serde_json::json!({"hook_event_name": "SessionStart", "conversationId": "typed-a"}),
        ),
    ];
    for profile in integrated_shells(&std::env::temp_dir()) {
        let (f, _) = leftover_fixture(|home| {
            integrated_shells(home)
                .into_iter()
                .filter(|p| p.id == profile.id)
                .collect()
        });
        let tab = create(&f, &profile.id, "manual", serde_json::json!({})).await;
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        assert!(exited, "{}: the launched harness never exited", profile.id);
        assert!(leftover_prompt(&f, &profile, &tab).await, "{}: no prompt", profile.id);
        // A program the tab knows as no agent, standing in for the typed harness, which only its hook names. It runs
        // until the test stops it by its PID, after its hook: a life of its own (three seconds) could end before a
        // hook that came late under load, and then no later prompt took the name back (#438).
        let plain = f._dir.path().join("plain-marshell-test.exe");
        std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &plain).unwrap();
        // Dropped before `f`, so on an unwind too the program is stopped before its folder goes.
        let plain_reaper = StandInReaper::new(&plain);
        let exe = plain.to_string_lossy().into_owned();
        let line = match profile.family {
            ShellFamily::Cmd => format!("{exe} sleep\r"),
            ShellFamily::PowerShell => format!("& '{exe}' sleep\r"),
            _ => format!("'{}' sleep\r", exe.replace('\\', "/")),
        };
        let session = f.state.session(&tab).unwrap();
        let generation = f.state.registry().generation(&tab).unwrap().to_string();
        let mut seen = Vec::new();
        for (agent, start_report) in &harnesses {
            session.write_input(line.clone().into_bytes());
            // Until it runs and, where the row reads it (every shell but cmd, whose row reads nothing in front while it
            // sends no command mark), the watcher has read it in front: the hook that comes after can't tell its harness
            // is the program in front, which the watcher names no agent for (#478).
            let start = Instant::now();
            loop {
                let in_front = session
                    .foreground_chain()
                    .is_some_and(|c| c.iter().any(|p| p == "plain-marshell-test"))
                    && (profile.family == ShellFamily::Cmd
                        || row(&f.app, &tab).await["foreground"]["program"] == "plain-marshell-test");
                if in_front {
                    break;
                }
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "{}, {agent}: the typed program never read as in front",
                    profile.id
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            // Its hook says the harness runs in the tab, from this process.
            let request = Request::builder()
                .method("POST")
                .uri("/v1/hook")
                .header(header::HOST, format!("127.0.0.1:{PORT}"))
                .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                .header("x-marshell-role", "event")
                .header("x-marshell-agent", *agent)
                .header("x-marshell-tab", tab.as_str())
                .header("x-marshell-generation", generation.as_str())
                .header("x-marshell-version", "0.0.0")
                .body(Body::from(start_report.to_string()))
                .unwrap();
            let res = f.app.clone().oneshot(request).await.unwrap();
            let status = res.status();
            let named = row(&f.app, &tab).await;
            // Now, and not before its hook, the typed harness ends: with no end hook, as one that crashed.
            plain_reaper.stop();
            // No end hook: only the shell's prompt after the typed harness exits can take the name.
            let start = Instant::now();
            let mut back = named.clone();
            while back["harness"] == *agent && start.elapsed() < Duration::from_secs(20) {
                tokio::time::sleep(Duration::from_millis(100)).await;
                back = row(&f.app, &tab).await;
            }
            // The next one is typed at the shell's own prompt.
            let at_prompt = leftover_prompt(&f, &profile, &tab).await;
            seen.push((status, named, back, at_prompt));
        }
        stop(&f.state, &tab);
        for ((agent, _), (status, named, back, at_prompt)) in harnesses.iter().zip(seen) {
            let case = format!("{}, {agent}", profile.id);
            assert_eq!(status, StatusCode::NO_CONTENT, "{case}");
            assert!(named["harness"].is_null(), "{case}: {named}");
            assert_eq!(named["name"], profile.name.as_str(), "{case}: {named}");
            assert!(named["live"].is_null(), "{case}: {named}");
            assert!(back["harness"].is_null(), "{case}: {back}");
            assert_eq!(back["name"], profile.name.as_str(), "{case}: {back}");
            assert!(at_prompt, "{case}: no prompt after it");
        }
    }
}

/// #423 in WSL: the shell a launched harness leaves behind attests its prompt, the harness never got the tab's nonce, and
/// the plain mark it printed never reached the row. The harness is the distro's own `sh`, run as an own agent. Runs the
/// default distro, with `HOME` in a temp folder so no rc of the person's loads, and only when `MARSHELL_TEST_WSL=1` asks:
/// it starts the distro's VM.
#[tokio::test]
async fn a_wsl_launch_leaves_a_shell_that_attests_while_its_harness_never_gets_the_nonce() {
    if std::env::var_os("MARSHELL_TEST_WSL").is_none_or(|v| v != "1") {
        eprintln!("skipped WSL (set MARSHELL_TEST_WSL=1)");
        return;
    }
    let home = tempfile::tempdir().unwrap();
    let linux_home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = stand_in_dir();
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": ["sh"], "exe_names": ["sh-marshell-test"],
        "prompt": {"style": "none"}, "continue": null,
        "modes": {
            "manual": [
                "-c",
                r#"printf 'nonce=%s.\n' "${MARSHELL_NONCE-unset}"; [ -e /proc/$$/fd/9 ] || echo "fd=$((4+5))-closed"; printf '\033]133;D;7\007'"#,
            ],
        },
    });
    std::fs::write(
        home.path().join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
    let mut profile = common::family_profile("wsl", vec!["wsl.exe".into()], ShellFamily::Wsl);
    profile.shell_integration = true;
    // `/p`: the temp folder as the distro sees it.
    profile.env = vec![
        ("HOME".into(), linux_home.path().to_string_lossy().into_owned()),
        ("WSLENV".into(), "HOME/p".into()),
    ];
    let state = state_in(home.path(), vec![profile.clone()]);
    let app = router(state.clone());
    let f = Fixture {
        _home: home,
        work,
        _reaper: StandInReaper::new(&dir.path().join(STAND_IN)),
        _dir: dir,
        state,
        app,
    };
    let tab = create(&f, "wsl", "manual", serde_json::json!({})).await;
    let (_, exited) = follow(&f.state, &tab, Duration::from_secs(60)).await;
    let prompt = leftover_prompt(&f, &profile, &tab).await;
    let shown = row(&f.app, &tab).await;
    let text = screen(&f.state, &tab);
    stop(&f.state, &tab);
    assert!(exited, "the harness never read as exited; {text:?}");
    assert!(text.contains("nonce=unset."), "{text:?}");
    assert!(text.contains("fd=9-closed"), "the harness got the descriptor: {text:?}");
    assert!(prompt, "the shell left behind never attested; {text:?}");
    assert_ne!(shown["command"]["last_exit"], 7, "{shown}");
}

/// Where `aider`, the recognised harness's command, leads in #516's launched test: a batch file that runs the stand-in as
/// `fake-agent read-keys`. Read by `find_key_reader`, a plain function.
static KEY_READER: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn find_key_reader(command: &str) -> Option<PathBuf> {
    match command {
        "aider" => KEY_READER.get().cloned(),
        other => Some(PathBuf::from(other)),
    }
}

/// How long the key-reading stand-in (`fake-agent read-keys`) runs on once it read the Esc, in seconds, before it exits
/// on its own. Until the Esc it waits, however long the test takes to send it.
const READS_FOR: &str = "6";

/// #535: the key-reading stand-in says it read the Esc while it still runs, not as it exits: its reader once waited for
/// a stdout its main thread held for all its life, so whether the line came at all was a race with the process's end.
#[test]
fn the_key_reading_stand_in_says_it_read_an_esc_while_it_still_runs() {
    use std::io::{BufRead, Write};
    common::tie_children_to_test();
    let mut stand_in = std::process::Command::new(env!("CARGO_BIN_EXE_fake-agent"))
        .args(["read-keys", "60"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut keys = stand_in.stdin.take().unwrap();
    let out = std::io::BufReader::new(stand_in.stdout.take().unwrap());
    let (said, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in out.lines().map_while(Result::ok) {
            let _ = said.send(line);
        }
    });
    let ready = lines.recv_timeout(Duration::from_secs(20));
    keys.write_all(b"\x1b").unwrap();
    let read = lines.recv_timeout(Duration::from_secs(20));
    let runs = stand_in.try_wait().unwrap().is_none();
    stand_in.kill().unwrap();
    stand_in.wait().unwrap();
    assert_eq!(ready.as_deref(), Ok("keys-ready"));
    assert_eq!(read.as_deref(), Ok("read:1"), "it never said it read the Esc");
    assert!(runs, "it had exited by the time it said so");
}

/// A copy of the stand-in that the watcher reads as Codex (the `codex-` prefix), under a name no real program uses.
/// Never `codex.exe`: the person's own Codex runs on this machine.
const CODEX_COPY: &str = "codex-marshell-test.exe";

/// The ids of the PowerShells with integration on (`integrated_shells`): Windows PowerShell 5.1, and PowerShell 7 where
/// it is on PATH.
fn integrated_powershells() -> Vec<String> {
    integrated_shells(&std::env::temp_dir())
        .into_iter()
        .filter(|p| p.family == ShellFamily::PowerShell)
        .map(|p| p.id)
        .collect()
}

/// A core with "Allow Marshell to Input" on, whose one profile is the integrated PowerShell `id` with `path` as its tabs'
/// PATH, and its router. PSReadLine keeps its history under APPDATA (pwsh 7) or USERPROFILE (Windows PowerShell 5.1):
/// both point into `home`, so the lines these tests type never join the developer's own history.
fn typing_core(home: &Path, id: &str, path: &str) -> (AppState, axum::Router) {
    let profiles: Vec<Profile> = integrated_shells(home)
        .into_iter()
        .filter(|p| p.id == id)
        .map(|mut p| {
            let roaming = home.join("AppData").join("Roaming");
            p.env.push(("PATH".into(), path.into()));
            p.env.push(("APPDATA".into(), roaming.to_string_lossy().into_owned()));
            p.env.push(("USERPROFILE".into(), home.to_string_lossy().into_owned()));
            p
        })
        .collect();
    let state = state_in(home, profiles).with_agent_path(find_key_reader);
    state.typist_for_tests().set_allow_input(true).unwrap();
    let app = router(state.clone());
    (state, app)
}

/// Starts a tab of `profile` in `work`, launched as `agent` (in `mode`, where one is given) where one is given.
async fn start_tab(app: &axum::Router, profile: &str, work: &Path, agent: Option<(&str, Option<&str>)>) -> String {
    let mut body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile, "cwd": work.to_string_lossy(),
    });
    if let Some((agent, mode)) = agent {
        body["agent"] = serde_json::json!(agent);
        if let Some(mode) = mode {
            body["mode"] = serde_json::json!(mode);
        }
    }
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let json = json_of(res).await;
    assert_eq!(status, StatusCode::OK, "{profile}: {json}");
    json["tab_id"].as_str().unwrap().to_string()
}

/// Waits up to 20 s for `ok` to hold of the tab.
async fn wait_until(state: &AppState, tab: &str, ok: impl Fn(&AppState, &str) -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(20) {
        if ok(state, tab) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    false
}

/// Waits for the tab's shell to be at a fresh attested prompt: one after the epoch `since`, and a moment for PSReadLine
/// to start reading there.
async fn fresh_prompt(state: &AppState, tab: &str, since: u64) -> bool {
    let at = wait_until(state, tab, |st, tab| {
        st.session(tab).is_some_and(|s| {
            s.command_epoch() > since && s.shell_state() == Some(marshell_core::pty::ShellState::Prompt)
        })
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    at
}

/// The tab's command epoch now.
fn epoch(state: &AppState, tab: &str) -> u64 {
    state.session(tab).map_or(0, |s| s.command_epoch())
}

/// The guarded write as Resume (b) calls it (`typing::type_line`), into `tab`, off the runtime's thread: it waits for the
/// shell's answers.
async fn resume_types(state: &AppState, tab: &str, line: &str) -> Result<(), marshell_core::server::TypingRefusal> {
    let (state, tab, line) = (state.clone(), tab.to_string(), line.to_string());
    tokio::task::spawn_blocking(move || {
        state.type_line_for_tests(&tab, marshell_protocol::api::InputFeature::ResumeHarness, &line)
    })
    .await
    .unwrap()
}

/// A PowerShell line whose output (`marker-<word>-516`) differs from its own text, so the output proves the line ran.
fn marker_line(word: &str) -> (String, String) {
    (
        format!("Write-Output ('marker-{word}-' + (500+16))"),
        format!("marker-{word}-516"),
    )
}

/// #516, the owner's ruling of 2026-12-12 (question 14): an Esc the person pressed in the harness the tab was launched as
/// (the recognised one, `aider`, whose batch file runs a stand-in that reads its keys raw, as a harness does, and exits
/// on its own) was that harness's to read. Once it returns to its shell, Marshell's line goes in at the shell's next
/// attested prompt as Resume types it, with no Ctrl+C first. In Windows PowerShell 5.1 and PowerShell 7.
#[tokio::test]
async fn an_esc_a_launched_harness_read_leaves_the_shell_it_returns_to_open_to_marshells_line() {
    let dir = stand_in_dir();
    let exe = dir.path().join(STAND_IN);
    // After `dir`, so on an unwind it drops first: the stand-in is stopped by its PID before its folder goes.
    let reaper = StandInReaper::new(&exe);
    let wrapper = dir.path().join("aider.cmd");
    std::fs::write(
        &wrapper,
        format!("@echo off\r\n\"{}\" read-keys {READS_FOR} %*\r\n", exe.display()),
    )
    .unwrap();
    KEY_READER.set(wrapper).unwrap();
    // The launch line runs the harness by its command word, `aider`, which the shell looks up on its PATH: the folder of
    // the batch file goes first on the tab's, and on no other.
    let path = format!("{};{}", dir.path().display(), std::env::var("PATH").unwrap_or_default());
    for id in integrated_powershells() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (state, app) = typing_core(home.path(), &id, &path);
        let tab = start_tab(&app, &id, work.path(), Some(("aider", None))).await;
        let ready = wait_until(&state, &tab, |st, tab| screen(st, tab).contains("keys-ready")).await;
        let session = state.session(&tab).unwrap();
        session.write_input(b"\x1b".to_vec());
        let read = wait_until(&state, &tab, |st, tab| screen(st, tab).contains("read:")).await;
        let (_, exited) = follow(&state, &tab, Duration::from_secs(30)).await;
        let prompt = fresh_prompt(&state, &tab, 0).await;
        let (line, out) = marker_line("launched");
        let typed = resume_types(&state, &tab, &line).await;
        let ran = typed.is_ok() && wait_until(&state, &tab, |st, tab| screen(st, tab).contains(&out)).await;
        let text = screen(&state, &tab);
        stop(&state, &tab);
        assert!(ready, "{id}: the harness never read its keys: {text}");
        assert!(read, "{id}: the harness never read the Esc: {text}");
        assert!(exited, "{id}: the harness never read as exited: {text}");
        assert!(prompt, "{id}: no attested prompt after the harness: {text}");
        assert_eq!(typed, Ok(()), "{id}: {text}");
        assert!(ran, "{id}: Marshell's line never ran: {text}");
    }
    drop(reaper);
    drop(dir);
}

/// #516: the same for a supported harness the watcher names in front of the shell, typed at its prompt (Codex, by a copy
/// of the stand-in the watcher reads as Codex's, run by its full path): the Esc it read leaves the shell's next attested
/// prompt open to Marshell's line. A program the watcher names no harness for (the stand-in under its plain name)
/// reading the same Esc leaves it the shell's, as #513 has it: Marshell's line is refused with the typed-since sentence
/// until Ctrl+C gives a fresh prompt, where it goes in.
#[tokio::test]
async fn an_esc_a_harness_in_front_of_the_shell_read_leaves_its_next_prompt_open_to_marshells_line() {
    use marshell_core::server::TypingRefusal;
    let dir = stand_in_dir();
    let plain = dir.path().join(STAND_IN);
    let codex = dir.path().join(CODEX_COPY);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &codex).unwrap();
    // After `dir`, so on an unwind they drop first: each copy is stopped by its PID before the folder goes.
    let reapers = [StandInReaper::new(&plain), StandInReaper::new(&codex)];
    let path = std::env::var("PATH").unwrap_or_default();
    for id in integrated_powershells() {
        for (exe, harness) in [(&codex, Some("codex")), (&plain, None)] {
            let case = format!("{id}, {}", exe.display());
            let home = tempfile::tempdir().unwrap();
            let work = tempfile::tempdir().unwrap();
            let (state, app) = typing_core(home.path(), &id, &path);
            let tab = start_tab(&app, &id, work.path(), None).await;
            assert!(fresh_prompt(&state, &tab, 0).await, "{case}: no first prompt");
            let session = state.session(&tab).unwrap();
            let before = epoch(&state, &tab);
            session.write_input(format!("& '{}' read-keys {READS_FOR}\r", exe.display()).into_bytes());
            let ready = wait_until(&state, &tab, |st, tab| screen(st, tab).contains("keys-ready")).await;
            // The watcher has read it in front: as the harness it is, or as a plain program.
            let program = exe.file_stem().unwrap().to_string_lossy().into_owned();
            let named = wait_until(&state, &tab, |st, tab| {
                st.registry().row(tab).is_some_and(|row| {
                    row.harness.as_deref() == harness && row.foreground.as_ref().is_some_and(|f| f.program == program)
                })
            })
            .await;
            session.write_input(b"\x1b".to_vec());
            let read = wait_until(&state, &tab, |st, tab| screen(st, tab).contains("read:")).await;
            let prompt = fresh_prompt(&state, &tab, before + 1).await;
            let (line, out) = marker_line("front");
            let first = resume_types(&state, &tab, &line).await;
            // Where it was refused, Ctrl+C gives a fresh prompt, where it goes in.
            let typed = match &first {
                Ok(()) => Ok(()),
                Err(_) => {
                    let at = epoch(&state, &tab);
                    session.write_input(b"\x03".to_vec());
                    fresh_prompt(&state, &tab, at).await;
                    resume_types(&state, &tab, &line).await
                }
            };
            let ran = typed.is_ok() && wait_until(&state, &tab, |st, tab| screen(st, tab).contains(&out)).await;
            let text = screen(&state, &tab);
            stop(&state, &tab);
            assert!(ready, "{case}: it never read its keys: {text}");
            assert!(named, "{case}: the watcher never read it in front: {text}");
            assert!(read, "{case}: it never read the Esc: {text}");
            assert!(prompt, "{case}: no attested prompt after it: {text}");
            match harness {
                Some(_) => assert_eq!(first, Ok(()), "{case}: {text}"),
                None => assert_eq!(first, Err(TypingRefusal::TypedSince), "{case}: {text}"),
            }
            assert_eq!(typed, Ok(()), "{case}: {text}");
            assert!(ran, "{case}: Marshell's line never ran: {text}");
        }
    }
    drop(reapers);
    drop(dir);
}

/// #516 in Git Bash (review finding 4), whose leftover shell a launch reaches by `exec` (`shell::integrate_after`) and
/// whose readline would read a leaked Esc and Marshell's query key as one key. An Esc read by the harness the tab was
/// launched as (an own agent whose program, the Codex copy run by its full path, is Codex's, as the delivery seam judges
/// it), or by Codex typed at the shell's prompt, leaves the shell's next attested prompt open to Marshell's line. The
/// same Esc read by a program the watcher names no harness for leaves it the shell's: refused until Ctrl+C.
#[tokio::test]
async fn an_esc_a_harness_read_leaves_git_bashs_next_prompt_open_to_marshells_line() {
    use marshell_core::server::TypingRefusal;
    if !integrated_shells(&std::env::temp_dir())
        .iter()
        .any(|p| p.id == "git-bash")
    {
        eprintln!("skipped Git Bash: not installed");
        return;
    }
    let dir = stand_in_dir();
    let plain = dir.path().join(STAND_IN);
    let codex = dir.path().join(CODEX_COPY);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &codex).unwrap();
    // After `dir`, so on an unwind they drop first: each copy is stopped by its PID before the folder goes.
    let reapers = [StandInReaper::new(&plain), StandInReaper::new(&codex)];
    let path = std::env::var("PATH").unwrap_or_default();
    let bash_path = |exe: &Path| exe.to_string_lossy().replace('\\', "/");
    // Launched as the own agent, or typed at the prompt; and the harness the row names while it runs.
    let cases = [
        ("launched", &codex, true, Some("stand-in")),
        ("typed", &codex, false, Some("codex")),
        ("typed", &plain, false, None),
    ];
    for (how, exe, launched, harness) in cases {
        let case = format!("git-bash, {how}, {}", exe.display());
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let own = serde_json::json!({
            "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
            "commands": [codex.to_string_lossy()], "exe_names": ["codex-marshell-test"],
            "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
            "modes": {"plan": ["read-keys", READS_FOR]},
        });
        std::fs::write(
            home.path().join("agents.json"),
            serde_json::json!({"version": 1, "agents": [own]}).to_string(),
        )
        .unwrap();
        let (state, app) = typing_core(home.path(), "git-bash", &path);
        let agent = launched.then_some(("stand-in", Some("plan")));
        let tab = start_tab(&app, "git-bash", work.path(), agent).await;
        let session = state.session(&tab).unwrap();
        let before = if launched {
            0
        } else {
            assert!(fresh_prompt(&state, &tab, 0).await, "{case}: no first prompt");
            let before = epoch(&state, &tab);
            session.write_input(format!("'{}' read-keys {READS_FOR}\r", bash_path(exe)).into_bytes());
            before + 1
        };
        let ready = wait_until(&state, &tab, |st, tab| screen(st, tab).contains("keys-ready")).await;
        let named = launched
            || wait_until(&state, &tab, |st, tab| {
                st.registry()
                    .row(tab)
                    .is_some_and(|row| row.harness.as_deref() == harness && row.foreground.is_some())
            })
            .await;
        session.write_input(b"\x1b".to_vec());
        let read = wait_until(&state, &tab, |st, tab| screen(st, tab).contains("read:")).await;
        let exited = !launched || follow(&state, &tab, Duration::from_secs(30)).await.1;
        let prompt = fresh_prompt(&state, &tab, before).await;
        let (line, out) = ("echo marker-bash-$((500+16))", "marker-bash-516");
        let mut idle = prompts_programs_end(&state, &tab).await;
        let first = resume_types(&state, &tab, line).await;
        let typed = match &first {
            Ok(()) => Ok(()),
            Err(_) => {
                let at = epoch(&state, &tab);
                session.write_input(b"\x03".to_vec());
                fresh_prompt(&state, &tab, at).await;
                idle = idle.and(prompts_programs_end(&state, &tab).await);
                resume_types(&state, &tab, line).await
            }
        };
        let ran = typed.is_ok() && wait_until(&state, &tab, |st, tab| screen(st, tab).contains(out)).await;
        let text = screen(&state, &tab);
        stop(&state, &tab);
        assert!(ready, "{case}: it never read its keys: {text}");
        assert!(named, "{case}: the watcher never read it in front: {text}");
        assert!(read, "{case}: it never read the Esc: {text}");
        assert!(exited, "{case}: the harness never read as exited: {text}");
        assert!(prompt, "{case}: no attested prompt after it: {text}");
        assert_eq!(idle, Ok(()), "{case}");
        match harness {
            Some(_) => assert_eq!(first, Ok(()), "{case}: {text}"),
            None => assert_eq!(first, Err(TypingRefusal::TypedSince), "{case}: {text}"),
        }
        assert_eq!(typed, Ok(()), "{case}: {text}");
        assert!(ran, "{case}: Marshell's line never ran: {text}");
    }
    drop(reapers);
    drop(dir);
}

/// How a tab of #538's test came to its Git Bash prompt.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Came {
    New,
    /// By Resume on a row a core before it left ("Ended last time").
    Resumed,
    /// The shell of a launch line whose harness has exited.
    LeftBehind,
}

/// Every program the tab's row showed in front while the row was at its prompt, read every 10 ms from the moment it was
/// made, so a program named for one pass of the watcher is seen too.
struct AtPrompt {
    seen: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    reader: tokio::task::JoinHandle<()>,
}

impl AtPrompt {
    /// `marked`: only while the row's marks put it at its prompt. Without integration it has none, so every row counts.
    fn watch(state: &AppState, tab: &str, marked: bool) -> Self {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (state, tab, into) = (state.clone(), tab.to_string(), seen.clone());
        let reader = tokio::spawn(async move {
            loop {
                if let Some(row) = state.registry().row(&tab)
                    && (!marked || matches!(row.command, marshell_protocol::api::CommandState::Prompt { .. }))
                    && let Some(foreground) = row.foreground
                {
                    let mut seen = into.lock().unwrap();
                    if seen.last() != Some(&foreground.program) {
                        seen.push(foreground.program);
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        Self { seen, reader }
    }

    /// What it saw, three more passes of the watcher (it reads every second) from now.
    async fn programs(self) -> Vec<String> {
        tokio::time::sleep(Duration::from_millis(3300)).await;
        self.reader.abort();
        self.seen.lock().unwrap().clone()
    }
}

/// Waits up to 20 s for the tab's row to show `program` in front.
async fn shows_program(f: &Fixture, tab: &str, program: &str) -> bool {
    wait_until(&f.state, tab, |st, tab| {
        st.registry()
            .row(tab)
            .is_some_and(|row| row.foreground.as_ref().is_some_and(|f| f.program == program))
    })
    .await
}

/// A program that is no agent of Marshell's, as the watcher names it (`plain_program`).
const PLAIN: &str = "plain-marshell-test";

/// `PLAIN` in the fixture's folder, as Git Bash writes its path, and what stops it. A Windows program, whose parent is
/// the shell that ran it: one of Git Bash's own (`sleep`) leaves the shell's process tree as Cygwin starts it, unless the
/// shell `exec`s it.
fn plain_program(f: &Fixture) -> (String, StandInReaper) {
    let exe = f._dir.path().join(format!("{PLAIN}.exe"));
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &exe).unwrap();
    (exe.to_string_lossy().replace('\\', "/"), StandInReaper::new(&exe))
}

/// A program a `.bash_profile` of these tests can start by `"$HOME/prompt-marshell-test.exe"`: the stand-in, copied there.
const IN_PROMPT: &str = "prompt-marshell-test";

/// A Git Bash tab that came to its prompt as `came` says, with `bash_profile` as its home's `.bash_profile` and Marshell's
/// integration on or off, its fixture, and what its row showed at its prompt from the tab's start on (without integration,
/// which has no mark to tell the prompt by, from a second and a half after its prompt was drawn on). Its folder is a git
/// checkout, so Git Bash's own prompt text runs `git`. `None` where Git Bash isn't installed.
async fn git_bash_at_its_first_prompt(
    came: Came,
    integration: bool,
    bash_profile: &str,
) -> Option<(Fixture, String, AtPrompt)> {
    if !integrated_shells(&std::env::temp_dir())
        .iter()
        .any(|p| p.id == "git-bash")
    {
        eprintln!("skipped Git Bash: not installed");
        return None;
    }
    let (mut f, profiles) = leftover_fixture(|home| {
        std::fs::write(home.join(".bash_profile"), bash_profile).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), home.join(format!("{IN_PROMPT}.exe"))).unwrap();
        let init = std::process::Command::new("git")
            .args(["init", "-q", "-b", "main"])
            .current_dir(home)
            .status()
            .unwrap();
        assert!(init.success(), "no checkout");
        integrated_shells(home)
            .into_iter()
            .filter(|p| p.id == "git-bash")
            .map(|p| Profile {
                shell_integration: integration,
                ..p
            })
            .collect()
    });
    let tab = match came {
        Came::New | Came::LeftBehind => {
            f.state.typist_for_tests().set_allow_input(true).unwrap();
            match came {
                // With integration, the harness prints plain marks of its own, which are none of the shell's. Without it
                // they would read as the shell's, so it prints none, as a real one does.
                Came::LeftBehind => {
                    let mode = if integration { "auto-edit" } else { "manual" };
                    create(&f, "git-bash", mode, serde_json::json!({})).await
                }
                _ => start_tab(&f.app, "git-bash", f.work.path(), None).await,
            }
        }
        Came::Resumed => {
            let work = f.work.path().to_string_lossy().into_owned();
            let layout = marshell_protocol::api::LayoutDoc {
                tabs: vec![marshell_protocol::api::SavedTab {
                    tab_id: "t-resumed".into(),
                    name: "Git Bash".into(),
                    agent: None,
                    profile_id: "git-bash".into(),
                    cwd: work.clone(),
                    current_dir: Some(work),
                    mode: None,
                    muted: false,
                    elevated: false,
                    preset: None,
                    harness: Some(None),
                    named: None,
                    terminal_background: None,
                }],
                ..Default::default()
            };
            marshell_core::layout::save(f._home.path(), &layout).unwrap();
            // The core after the restart: it reads the layout as it starts.
            f.state = state_in(f._home.path(), profiles);
            f.state.typist_for_tests().set_allow_input(true).unwrap();
            f.app = router(f.state.clone());
            assert_eq!(row(&f.app, "t-resumed").await["state"]["kind"], "ended");
            let res = f
                .app
                .clone()
                .oneshot(api(
                    "POST",
                    "/v1/sessions/t-resumed/resume",
                    Some(serde_json::json!({ "cols": 80, "rows": 24 })),
                ))
                .await
                .unwrap();
            let status = res.status();
            assert_eq!(status, StatusCode::OK, "{}", json_of(res).await);
            "t-resumed".to_string()
        }
    };
    let mut shown = AtPrompt::watch(&f.state, &tab, integration);
    if came == Came::LeftBehind {
        let (_, exited) = follow(&f.state, &tab, Duration::from_secs(20)).await;
        assert!(exited, "the harness never read as exited: {}", screen(&f.state, &tab));
    }
    let prompt = wait_until(&f.state, &tab, |st, tab| {
        let attested = st.session(tab).and_then(|s| s.shell_state());
        // Without integration only the screen says it: Git Bash's own prompt ends in a line of `$`.
        (!integration || attested == Some(marshell_core::pty::ShellState::Prompt))
            && screen(st, tab).trim_end().ends_with('$')
    })
    .await;
    assert!(prompt, "no first prompt: {:?}", screen(&f.state, &tab));
    if !integration {
        // No mark tells this tab's prompt from its login script, or when its prompt text is drawn.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        shown.reader.abort();
        shown = AtPrompt::watch(&f.state, &tab, false);
    }
    Some((f, tab, shown))
}

/// #538: Git Bash's own start (the launcher's `usr\bin\bash.exe`, and the two more a launched harness's line leaves) is
/// no program in front of its shell. A Git Bash at its prompt that has run nothing shows none, whether the tab is new,
/// resumed after a restart or left behind by the harness it was launched as, with Marshell's integration on or off. A
/// program it then runs is shown, so the watcher did read the tab. The guarded write never read this foreground: where
/// integration is on, Marshell's line goes in at that prompt.
#[tokio::test]
async fn a_git_bash_that_has_run_nothing_shows_no_program_in_front() {
    let mut failures = Vec::new();
    for (came, integration) in [
        (Came::New, true),
        (Came::Resumed, true),
        (Came::LeftBehind, true),
        (Came::New, false),
        (Came::LeftBehind, false),
    ] {
        let case = format!("{came:?}, integration {integration}");
        let Some((f, tab, shown)) = git_bash_at_its_first_prompt(came, integration, "").await else {
            return;
        };
        let session = f.state.session(&tab).unwrap();
        let shown = shown.programs().await;
        let chain = session.foreground_chain();
        eprintln!("{case}: chain {chain:?}, deepest {:?}", session.foreground_argv());
        let typed = match integration {
            true => {
                let typed = resume_types(&f.state, &tab, "echo marker-$((500+38))").await;
                let ran = wait_until(&f.state, &tab, |st, tab| screen(st, tab).contains("marker-538")).await;
                Some((typed, ran))
            }
            false => None,
        };
        eprintln!("{case}: Marshell's line {typed:?}");
        let (program, _reaper) = plain_program(&f);
        session.write_input(format!("'{program}' sleep\r").into_bytes());
        let named = shows_program(&f, &tab, PLAIN).await;
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        // The launcher's own bash runs: the row shows nothing because it is told apart, not because it isn't there.
        assert!(chain.is_some_and(|c| !c.is_empty()), "{case}: {text}");
        if !shown.is_empty() {
            failures.push(format!("{case}: at its first prompt the row showed {shown:?}"));
        }
        if typed.is_some_and(|typed| typed != (Ok(()), true)) {
            failures.push(format!("{case}: Marshell's line didn't go in: {text}"));
        }
        if !named {
            failures.push(format!("{case}: the row never showed the program it ran: {text}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// #538, review round 1: a program Git Bash's prompt itself starts runs while the row is at its prompt: one its prompt
/// text runs (as its own `__git_ps1` runs `git`) after the prompt's mark, which wakes the watcher, and one a
/// `PROMPT_COMMAND` hook runs after an empty line, before the next mark. The row never shows it, before the shell's first
/// command either, and shows the program the person then runs. Each runs for two seconds here, longer than a pass.
#[tokio::test]
async fn a_program_git_bashs_prompt_starts_is_never_shown_in_front() {
    let mut failures = Vec::new();
    for (case, rc) in [
        (
            "its prompt text",
            format!("PS1='$(\"$HOME/{IN_PROMPT}.exe\" sleep-then-exit 2)$ '\n"),
        ),
        (
            "a prompt hook",
            format!("PS1='$ '\nPROMPT_COMMAND='\"$HOME/{IN_PROMPT}.exe\" sleep-then-exit 2'\n"),
        ),
    ] {
        let Some((f, tab, first)) = git_bash_at_its_first_prompt(Came::New, true, &rc).await else {
            return;
        };
        let session = f.state.session(&tab).unwrap();
        let first = first.programs().await;
        let later = AtPrompt::watch(&f.state, &tab, true);
        let before = epoch(&f.state, &tab);
        session.write_input(b"\r".to_vec());
        let ran_in_prompt = wait_until(&f.state, &tab, |st, tab| {
            st.session(tab)
                .and_then(|s| s.foreground_chain())
                .is_some_and(|c| c.iter().any(|p| p == IN_PROMPT))
        })
        .await;
        let next = wait_until(&f.state, &tab, |st, tab| epoch(st, tab) > before).await;
        let later = later.programs().await;
        let (program, _reaper) = plain_program(&f);
        session.write_input(format!("'{program}' sleep\r").into_bytes());
        let named = shows_program(&f, &tab, PLAIN).await;
        let text = screen(&f.state, &tab);
        stop(&f.state, &tab);
        assert!(ran_in_prompt, "{case} never ran its program: {text}");
        assert!(next, "{case}: no second prompt: {text}");
        if !first.is_empty() {
            failures.push(format!("{case}: at its first prompt the row showed {first:?}"));
        }
        if !later.is_empty() {
            failures.push(format!("{case}: at its second prompt the row showed {later:?}"));
        }
        if !named {
            failures.push(format!(
                "{case}: the row never showed the program the person ran: {text}"
            ));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// #538 with #478's shell: a Git Bash that sends no Executed mark (`promptvars` off and a DEBUG trap of the person's) is
/// at its prompt for all Marshell can tell. It shows no program there, before its first command and after one, and the
/// program that really runs in it is shown, a `bash` the person started included.
#[tokio::test]
async fn a_git_bash_that_sends_no_executed_mark_shows_the_program_it_runs_and_never_its_own_start() {
    let rc = "shopt -u promptvars\ntrap ':' DEBUG\n";
    let Some((f, tab, first)) = git_bash_at_its_first_prompt(Came::New, true, rc).await else {
        return;
    };
    let launcher = integrated_shells(f.work.path())
        .into_iter()
        .find(|p| p.id == "git-bash")
        .map(|p| p.command[0].replace('\\', "/"))
        .unwrap();
    let session = f.state.session(&tab).unwrap();
    let first = first.programs().await;
    let before = epoch(&f.state, &tab);
    let (program, _reaper) = plain_program(&f);
    session.write_input(format!("'{program}' sleep-then-exit 4\r").into_bytes());
    let named = shows_program(&f, &tab, PLAIN).await;
    // Its next prompt's marks, which take the program off the row.
    let left = wait_until(&f.state, &tab, |st, tab| {
        epoch(st, tab) > before && st.registry().row(tab).is_some_and(|row| row.foreground.is_none())
    })
    .await;
    let later = AtPrompt::watch(&f.state, &tab, true).programs().await;
    // The person's own: the launcher by its full path, which is Git Bash's own start in name and folder but not in place.
    session.write_input(format!("'{launcher}' --norc\r").into_bytes());
    let bash = shows_program(&f, &tab, "bash").await;
    let ran = session.marks_commands();
    let text = screen(&f.state, &tab);
    stop(&f.state, &tab);
    assert!(!ran, "it sent an Executed mark, so this tests another shell: {text}");
    assert!(named, "the row never showed the program it ran: {text}");
    assert!(left, "the program never ended: {text}");
    assert!(bash, "the row never showed the person's own bash: {text}");
    assert_eq!(first, [""; 0], "at its first prompt: {text}");
    assert_eq!(later, [""; 0], "at its prompt after a command: {text}");
}

/// Whether the tab's row comes to name no program, and names none for two and a half seconds on end, while its command
/// runs, with every program it named before that. The watcher reads the tab every second, so a name one reading caught
/// of a process there for a moment is gone at the next and only makes this wait, while a name for what runs comes back
/// at each reading.
async fn comes_to_name_nothing(state: &AppState, tab: &str) -> (bool, Vec<String>) {
    let mut shown: Vec<String> = Vec::new();
    let mut unnamed = Instant::now();
    loop {
        let row = state.registry().row(tab).unwrap();
        if row.command != marshell_protocol::api::CommandState::Running {
            return (false, shown);
        }
        if let Some(foreground) = row.foreground {
            if shown.last() != Some(&foreground.program) {
                shown.push(foreground.program);
            }
            unnamed = Instant::now();
        } else if unnamed.elapsed() >= Duration::from_millis(2500) {
            return (true, shown);
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// #542, the owner's ruling of 2026-12-24: while a Git Bash tab runs a command and only the shell's own start, copies of
/// it and its own tools (`sleep`) are in front, the row names no program and still runs a command, which it shows as
/// Working and "Running a Command". A bell of such a command, long after the person's typing, still raises attention. A
/// Windows program in the same tab is still named, alone and in a pipeline with one of Git Bash's own tools.
#[tokio::test]
async fn a_git_bash_that_runs_its_own_tool_names_no_program_and_still_runs_a_command() {
    use marshell_protocol::api::CommandState;
    let Some((f, tab, first)) = git_bash_at_its_first_prompt(Came::New, true, "").await else {
        return;
    };
    first.reader.abort();
    let session = f.state.session(&tab).unwrap();
    let running = |st: &AppState, tab: &str| {
        st.registry()
            .row(tab)
            .is_some_and(|row| row.command == CommandState::Running)
    };
    let mut failures = Vec::new();
    for (line, rings) in [
        ("sleep 3; printf '\\a'; sleep 8", true),
        // A copy of the shell stays in front of it while each of these runs.
        ("(sleep 8; true)", false),
        ("x=$(sleep 8; true)", false),
        ("sleep 8 | cat", false),
    ] {
        let before = epoch(&f.state, &tab);
        let asked = f.state.registry().row(&tab).unwrap().attention.is_some();
        assert!(!(rings && asked), "{line}: attention before its bell");
        session.write_input(format!("{line}\r").into_bytes());
        let started = wait_until(&f.state, &tab, running).await;
        // The bell rings between the two sleeps, with the second one's eight seconds left for it to be seen in.
        let rang = !rings
            || wait_until(&f.state, &tab, |st, tab| {
                st.registry()
                    .row(tab)
                    .is_some_and(|row| row.attention.is_some() && row.command == CommandState::Running)
            })
            .await;
        let (unnamed, shown) = comes_to_name_nothing(&f.state, &tab).await;
        let row = f.state.registry().row(&tab).unwrap();
        let chain = session.foreground_chain();
        eprintln!("{line}: showed {shown:?}, chain {chain:?}");
        assert!(started, "{line}: never ran: {row:?}");
        if unnamed {
            // The command ran all along, and what it left in front of the shell was read, not absent.
            assert_eq!(row.command, CommandState::Running, "{line}");
            assert!(chain.is_some_and(|c| c.iter().any(|p| p == "bash")), "{line}");
        } else {
            failures.push(format!("{line}: the row went on naming {shown:?}"));
        }
        if !rang {
            failures.push(format!("{line}: its bell raised no attention"));
        }
        assert!(
            fresh_prompt(&f.state, &tab, before + 1).await,
            "{line}: never ended: {}",
            screen(&f.state, &tab)
        );
    }
    let (program, _reaper) = plain_program(&f);
    for line in [
        format!("'{program}' sleep-then-exit 4"),
        format!("'{program}' sleep-then-exit 4 | cat"),
        format!("sleep 4 | '{program}' sleep-then-exit 4"),
    ] {
        let before = epoch(&f.state, &tab);
        session.write_input(format!("{line}\r").into_bytes());
        if !shows_program(&f, &tab, PLAIN).await {
            failures.push(format!("{line}: the row never showed it"));
        }
        assert!(fresh_prompt(&f.state, &tab, before + 1).await, "{line}: never ended");
    }
    stop(&f.state, &tab);
    assert!(failures.is_empty(), "{failures:#?}");
}

/// #538, the owner's answer of 2026-12-25: a PowerShell whose profile sends `[Console]::Out` elsewhere says at each prompt
/// that it will mark the next command, and never does. The harness it runs as its first command may go unnamed; the
/// command's end, with no start seen, ends the belief, and the harness it runs next is named, and so is the one after
/// an empty Enter. The guarded write is refused with a harness in front, and at such a shell's prompt, whose answers to
/// Marshell's input keys go where its marks do. In Windows PowerShell 5.1 and PowerShell 7.
#[tokio::test]
async fn a_harness_in_a_powershell_whose_marks_never_come_is_named_from_its_second_command_on() {
    let dir = stand_in_dir();
    let codex = dir.path().join(CODEX_COPY);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &codex).unwrap();
    // After `dir`, so on an unwind it drops first: the stand-in is stopped by its PID before its folder goes.
    let reaper = StandInReaper::new(&codex);
    let path = std::env::var("PATH").unwrap_or_default();
    for id in integrated_powershells() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let (state, app) = typing_core(home.path(), &id, &path);
        // The person's profile, which this test can't put where PowerShell looks for it (the real Documents folder): its
        // lines go before the installed script's own, which PowerShell runs right after the profile.
        let script = marshell_core::paths::shell_dir(home.path()).join("marshell.ps1");
        let history = home.path().join("history.txt").to_string_lossy().replace('\'', "''");
        let own = std::fs::read_to_string(&script).unwrap();
        std::fs::write(
            &script,
            format!(
                "Set-PSReadLineOption -HistorySavePath '{history}'\n[Console]::SetOut([IO.TextWriter]::Null)\n{own}"
            ),
        )
        .unwrap();
        let tab = start_tab(&app, &id, work.path(), None).await;
        assert!(fresh_prompt(&state, &tab, 0).await, "{id}: no first prompt");
        let session = state.session(&tab).unwrap();
        let promised = session.marks_commands();
        let names = |st: &AppState, tab: &str| {
            st.registry()
                .row(tab)
                .is_some_and(|row| row.harness.as_deref() == Some("codex"))
        };
        let run = |how: &str| format!("& '{}' {how}\r", codex.display()).into_bytes();

        let before = epoch(&state, &tab);
        session.write_input(run("sleep-then-exit 3"));
        // No C came, so the end's D and the next prompt's A are the only two marks.
        let mut ended = fresh_prompt(&state, &tab, before + 1).await;
        let mut named = Vec::new();
        let mut refused = Vec::new();
        for enter_first in [false, true] {
            if enter_first {
                let before = epoch(&state, &tab);
                session.write_input(b"\r".to_vec());
                ended &= fresh_prompt(&state, &tab, before + 1).await;
            }
            let before = epoch(&state, &tab);
            session.write_input(run("sleep"));
            named.push(wait_until(&state, &tab, names).await);
            refused.push(resume_types(&state, &tab, "Write-Output 'marker-538'").await.is_err());
            reaper.stop();
            ended &= fresh_prompt(&state, &tab, before + 1).await;
        }
        let left = wait_until(&state, &tab, |st, tab| !names(st, tab)).await;
        let at_prompt = resume_types(&state, &tab, "Write-Output 'marker-538'").await;
        let marked = session.ever_executed();
        let text = screen(&state, &tab);
        stop(&state, &tab);
        assert!(
            promised,
            "{id}: it promised nothing, so this tests another shell: {text}"
        );
        assert!(
            !marked,
            "{id}: it marked a command, so this tests another shell: {text}"
        );
        assert!(ended, "{id}: a command or an empty Enter brought no new prompt: {text}");
        assert_eq!(named, [true, true], "{id}: the row's harness, by command: {text}");
        assert_eq!(refused, [true, true], "{id}: Marshell typed at the harness: {text}");
        assert!(left, "{id}: the harness that ended stayed on the row: {text}");
        assert!(
            at_prompt.is_err(),
            "{id}: Marshell typed into it: {at_prompt:?}: {text}"
        );
        assert!(!text.contains("marker-538"), "{id}: {text}");
    }
    drop(reaper);
    drop(dir);
}
