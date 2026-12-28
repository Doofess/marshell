//! A tab's harness is whatever harness runs in it now (#406): the one the foreground watcher sees its shell run, the one
//! a launched tab started with until it returns to its shell, or the one whose own reports reach the core. The row's
//! `harness` and its name follow it both ways, and a name the person typed stays.
//!
//! Windows only: the shells are cmd, so the process chain has a shell for the watcher to read.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use stackade_core::registry::{HarnessReport, Start};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
/// A copy of fake-agent that the watcher reads as Codex (the `codex-` prefix), under a name no real program uses. Never
/// `codex.exe`: the person's own Codex runs on this machine.
const CODEX_COPY: &str = "codex-stackade-test.exe";

/// `cmd /k` running `line`: the shell stays after the program.
fn cmd_running(id: &str, line: String) -> Profile {
    common::family_profile(
        id,
        vec!["cmd.exe".into(), "/d".into(), "/k".into(), line],
        ShellFamily::Cmd,
    )
}

/// The shell tab's profile: the Codex copy, by a path, runs for `seconds` and exits, and cmd stays. With
/// NoDefaultCurrentDirectoryInExePath set, a bare name would find a real `codex` on PATH instead of the copy.
fn codex_for(seconds: u32) -> Profile {
    cmd_running("Command Prompt", format!(r".\{CODEX_COPY} sleep-then-exit {seconds}"))
}

fn state_in(home: &Path, profiles: Vec<Profile>) -> AppState {
    common::tie_children_to_test();
    AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.to_path_buf(), profiles)
        .with_agent_check(|_| true)
        .with_codex_version(None)
}

/// A folder holding the Codex-named copy of fake-agent.
fn codex_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), dir.path().join(CODEX_COPY)).unwrap();
    dir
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
    let bytes = axum::body::to_bytes(res.into_body(), 256 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// Opens a tab of `profile_id` in `cwd`, with the request's `extra` fields, and returns its id.
async fn open(app: &axum::Router, profile_id: &str, cwd: &Path, extra: serde_json::Value) -> String {
    let mut body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile_id, "cwd": cwd.to_string_lossy(),
    });
    if let (Some(body), Some(extra)) = (body.as_object_mut(), extra.as_object()) {
        body.extend(extra.clone());
    }
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    let status = res.status();
    let json = json_of(res).await;
    assert_eq!(status, StatusCode::OK, "{json}");
    json["tab_id"].as_str().unwrap().to_string()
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

/// Polls the tab's row until `done` holds, or fails with `what` and the last row.
async fn until_row(
    app: &axum::Router,
    tab: &str,
    what: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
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

/// Waits until `program`, as the process list names it without its ending, runs in the tab: a harness runs before its
/// hooks do. Read from the processes, since the row of a tab launched as a harness shows no program in front. Where it
/// never runs, fails with the row and the tab's screen, which holds what the shell said of a start that failed.
async fn until_runs(st: &AppState, tab: &str, program: &str) {
    let start = Instant::now();
    loop {
        let session = st.session(tab);
        let chain = session.as_ref().and_then(|s| s.foreground_chain());
        if chain.iter().flatten().any(|name| name == program) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "{program} never ran: chain {chain:?}, row {:?}, screen {:?}",
            st.registry().row(tab),
            session.map(|s| s.peek(24)),
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

/// Gives the killed copy a moment to let go of its file, then removes its folder.
async fn remove(dir: tempfile::TempDir) {
    tokio::time::sleep(Duration::from_millis(500)).await;
    std::fs::remove_dir_all(dir.path()).ok();
}

/// The OSC 7 report a shell prints for `dir`, its path percent-encoded as StackADE's scripts encode it.
fn osc7(dir: &str) -> String {
    let mut path = String::new();
    for byte in dir.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                path.push(byte as char)
            }
            _ => path.push_str(&format!("%{byte:02X}")),
        }
    }
    format!("\x1b]7;file://localhost/{path}\x1b\\")
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// A stand-in shell that reports `dir` once, as a shell does at its prompt, then stays up.
fn reporting(id: &str, dir: &Path) -> Profile {
    common::family_profile(
        id,
        vec![env!("CARGO_BIN_EXE_fake-agent").into(), "emit".into(), osc7(&text(dir))],
        ShellFamily::Posix,
    )
}

/// A harness's own reports (its hooks, wired in a later ticket) reach the core through one entry point: while the
/// harness runs, the directory it reports is the tab's, over the shell's; when it ends, the shell's applies again.
#[tokio::test]
async fn the_harness_reports_its_directory_while_it_runs_and_the_shells_applies_after() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let shell_dir = launch.path().join("shell");
    let worktree = launch.path().join("worktree");
    let st = state_in(home.path(), vec![reporting("bash", &shell_dir)]);
    let app = router(st.clone());
    let tab = open(&app, "bash", launch.path(), serde_json::json!({})).await;
    until_row(&app, &tab, "the shell reported", |r| {
        r["current_dir"] == text(&shell_dir)
    })
    .await;

    let started = st.registry().report_harness(
        &tab,
        HarnessReport::Running {
            agent: "claude",
            session_id: Some("s1"),
            dir: Some(&text(&worktree)),
        },
    );
    let running = row(&app, &tab).await;
    let ended = st.registry().report_harness(
        &tab,
        HarnessReport::Ended {
            agent: "claude",
            session_id: Some("s1"),
        },
    );
    let back = row(&app, &tab).await;
    stop(&st, &tab);
    assert!(started && ended, "each report changed the row");
    assert_eq!(running["harness"], "claude", "{running}");
    assert_eq!(running["name"], "Claude Code", "{running}");
    assert_eq!(running["current_dir"], text(&worktree), "{running}");
    assert_eq!(running["cwd"], text(launch.path()), "{running}");
    assert!(back["harness"].is_null(), "{back}");
    assert_eq!(back["name"], "bash", "{back}");
    assert_eq!(back["current_dir"], text(&shell_dir), "{back}");
}

/// An own agent whose command is the stand-in, a copy of fake-agent in `dir`, by its full path. Its Plan mode runs for
/// `life` seconds and exits; Full auto runs for a minute.
fn own_agent(home: &Path, dir: &Path, life: u32) -> std::path::PathBuf {
    let program = dir.join(STAND_IN);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &program).unwrap();
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": [program.to_string_lossy()], "exe_names": ["stand-in-stackade-test"],
        "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {"manual": ["sleep"], "plan": ["sleep-then-exit", life.to_string()], "full-auto": ["sleep"]},
    });
    std::fs::write(
        home.join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
    program
}

/// The stand-in harness: a copy of fake-agent under a name no real program uses, run by its full path.
const STAND_IN: &str = "stand-in-stackade-test.exe";

/// cmd, as the shell a harness launches in.
fn cmd() -> Profile {
    common::family_profile("cmd", vec!["cmd.exe".into(), "/d".into()], ShellFamily::Cmd)
}

#[tokio::test]
async fn a_launched_harness_that_returns_to_its_shell_leaves_a_shell_tab() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // Under the target folder, whose path has no space for cmd to split.
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    own_agent(home.path(), dir.path(), 2);
    // Nothing answers the side pane's opens here: the route answers once this has passed.
    let st = state_in(home.path(), vec![cmd()])
        .with_agent_path(|command| Some(command.into()))
        .with_open_wait(Duration::from_millis(50));
    let app = router(st.clone());
    let tab = open(
        &app,
        "cmd",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "plan" }),
    )
    .await;

    let launched = row(&app, &tab).await;
    let back = until_row(&app, &tab, "the stand-in returned to cmd", |r| r["harness"].is_null()).await;
    // A file the shell asks to open is marked as the shell's, not the stand-in's that left.
    let file = work.path().join("notes.txt");
    std::fs::write(&file, "x").unwrap();
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/open"),
            Some(serde_json::json!({ "target": text(&file), "from": tab })),
        ))
        .await
        .unwrap();
    let open_status = res.status();
    let opened_by: Vec<String> = st.opens().subscribe().borrow().iter().map(|o| o.by.clone()).collect();
    // A plain shell now: nothing types an agent's review into it.
    let review = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/review"),
            Some(serde_json::json!({})),
        ))
        .await
        .unwrap();
    let review_status = review.status();
    let review_body =
        String::from_utf8_lossy(&axum::body::to_bytes(review.into_body(), usize::MAX).await.unwrap()).into_owned();
    stop(&st, &tab);
    remove(dir).await;
    assert_eq!(review_status, StatusCode::CONFLICT, "{review_body}");
    assert!(review_body.contains("no_agent"), "{review_body}");
    assert_eq!(open_status, StatusCode::ACCEPTED);
    assert_eq!(opened_by, vec!["shell".to_string()]);
    assert_eq!(launched["harness"], "stand-in", "{launched}");
    // StackADE launched the own agent, so the row takes its name from agents.json while it runs, and its shell's after.
    assert_eq!(launched["name"], "Stand in", "{launched}");
    assert_eq!(back["name"], "cmd", "{back}");
    // What it was launched as stays, for Restart; the shell stays too.
    assert_eq!(back["agent"], "stand-in", "{back}");
    assert_eq!(back["state"]["kind"], "running", "{back}");
}

#[tokio::test]
async fn a_harness_the_watcher_sees_in_a_shell_tab_names_the_row_until_it_exits() {
    let home = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let st = state_in(home.path(), vec![codex_for(3)]);
    let app = router(st.clone());
    let tab = open(&app, "Command Prompt", dir.path(), serde_json::json!({})).await;

    let running = until_row(&app, &tab, "the tab runs Codex", |r| r["harness"] == "codex").await;
    let back = until_row(&app, &tab, "the tab is a shell again", |r| r["harness"].is_null()).await;
    stop(&st, &tab);
    remove(dir).await;
    assert_eq!(running["name"], "Codex", "{running}");
    // What it was launched as does not change: Restart reads it.
    assert!(running["agent"].is_null(), "{running}");
    assert_eq!(back["name"], "Command Prompt", "{back}");
    assert_eq!(back["state"]["kind"], "running", "the shell outlived Codex: {back}");
}

/// The harness's own reports and the foreground watcher name the same harness at the same time, in whatever order they
/// land: the row runs it, in the directory it reports. Once it exits, the watcher, which sees this tab's processes, takes
/// it away though no report of its end came, and the shell's directory applies again.
#[tokio::test]
async fn hook_reports_and_the_watcher_arriving_together_agree() {
    let home = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let worktree = dir.path().join("worktree");
    let st = state_in(home.path(), vec![codex_for(5)]);
    let app = router(st.clone());
    let tab = open(&app, "Command Prompt", dir.path(), serde_json::json!({})).await;

    // Reports every 10 ms for two seconds, across the watcher's readings.
    let reporter = {
        let (st, tab, worktree) = (st.clone(), tab.clone(), text(&worktree));
        tokio::spawn(async move {
            let start = Instant::now();
            let mut first = true;
            while start.elapsed() < Duration::from_secs(2) {
                let (agent, session_id, dir) = ("codex", Some("s1"), Some(worktree.as_str()));
                let report = if first {
                    HarnessReport::Started {
                        agent,
                        session_id,
                        dir,
                        start: Start::Conversation,
                    }
                } else {
                    HarnessReport::Running { agent, session_id, dir }
                };
                first = false;
                st.registry().report_harness(&tab, report);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    };
    let running = until_row(&app, &tab, "the tab runs Codex in its worktree", |r| {
        // The watcher's own reading, which names the copy's program, not the hooks' `codex`.
        r["harness"] == "codex"
            && r["current_dir"] == text(&worktree)
            && r["foreground"]["program"] == "codex-stackade-test"
    })
    .await;
    reporter.await.unwrap();
    let back = until_row(&app, &tab, "the tab is a shell again", |r| r["harness"].is_null()).await;
    stop(&st, &tab);
    remove(dir).await;
    assert_eq!(running["name"], "Codex", "{running}");
    assert_eq!(back["name"], "Command Prompt", "{back}");
    assert_eq!(back["current_dir"], running["cwd"], "{back}");
}

/// The command line a shell reports (OSC 633;E) is text, which any program can print: it never names the tab's harness,
/// only what runs does. `pnpm test && claude` names nothing while the tests run (here a stand-in that is no harness
/// reports that line and runs), and a line that names a harness names nothing while nothing runs.
#[tokio::test]
async fn a_reported_command_line_never_names_the_harness() {
    let home = tempfile::tempdir().unwrap();
    let fake = env!("CARGO_BIN_EXE_fake-agent");
    let profiles = vec![
        // cmd runs the stand-in, which reports the line, marks the command running and runs 2 s.
        cmd_running("Command Prompt", format!("{fake} cmdline pnpm test ^&^& claude")),
        // The tab's own program prints a line that names Claude Code, and nothing runs in front of it.
        common::family_profile(
            "printer",
            vec![fake.into(), "emit".into(), "\x1b]633;E;claude\x07".into()],
            ShellFamily::Posix,
        ),
    ];
    let st = state_in(home.path(), profiles);
    let app = router(st.clone());
    let work = tempfile::tempdir().unwrap();
    let tests = open(&app, "Command Prompt", work.path(), serde_json::json!({})).await;
    let printer = open(&app, "printer", work.path(), serde_json::json!({})).await;

    let during = until_row(&app, &tests, "the watcher read the stand-in", |r| {
        r["foreground"]["program"] == "fake-agent"
    })
    .await;
    let idle = until_row(&app, &printer, "the watcher read the printed line", |r| {
        r["foreground"]["command_line"] == "claude"
    })
    .await;
    stop(&st, &tests);
    stop(&st, &printer);
    assert_eq!(during["foreground"]["command_line"], "pnpm test && claude", "{during}");
    assert!(during["harness"].is_null(), "{during}");
    assert!(during["foreground"]["agent"].is_null(), "{during}");
    assert_eq!(during["name"], "Command Prompt", "{during}");
    assert!(idle["harness"].is_null(), "{idle}");
    assert!(idle["foreground"]["agent"].is_null(), "{idle}");
}

/// Fails unless the real `node`, which an npm-installed harness runs as, is on this PC's PATH: cmd finds it there by name
/// (its folder may hold a space cmd would split).
fn assert_node_on_path() {
    let found = std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("node.exe").is_file()));
    assert!(found, "node.exe on PATH");
}

/// An npm Claude Code runs as `node …\@anthropic-ai\claude-code\cli.js`, which names no harness by its program: its own
/// command line's script does. Its Bash tool's `codex exec` below it is its child, so the row stays Claude Code's.
/// Here the script is a stand-in at that path (it starts the Codex copy and waits), run by the real node.
#[tokio::test]
async fn an_npm_harness_running_another_below_it_names_the_row() {
    let home = tempfile::tempdir().unwrap();
    // Under the target folder, whose path has no space for cmd to split.
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let package = dir.path().join(r"node_modules\@anthropic-ai\claude-code");
    std::fs::create_dir_all(&package).unwrap();
    let script = package.join("cli.js");
    std::fs::write(
        &script,
        "require('child_process').spawn(process.argv[2], ['sleep'], { stdio: 'ignore' });\n\
         setTimeout(() => {}, 60000);\n",
    )
    .unwrap();
    let codex = dir.path().join(CODEX_COPY);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &codex).unwrap();
    assert_node_on_path();
    let line = format!("node {} {}", text(&script), text(&codex));
    let st = state_in(home.path(), vec![cmd_running("Command Prompt", line)]);
    let app = router(st.clone());
    let tab = open(&app, "Command Prompt", dir.path(), serde_json::json!({})).await;

    let running = until_row(&app, &tab, "the watcher read Codex below node", |r| {
        r["foreground"]["program"] == "codex-stackade-test"
    })
    .await;
    // A few more readings: it stays.
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let later = row(&app, &tab).await;
    stop(&st, &tab);
    remove(dir).await;
    assert_eq!(running["harness"], "claude", "{running}");
    assert_eq!(running["name"], "Claude Code", "{running}");
    assert_eq!(later["harness"], "claude", "{later}");
}

/// A name the person typed in the launcher stays while a harness runs in the tab, and after.
#[tokio::test]
async fn a_typed_name_is_never_replaced() {
    let home = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let st = state_in(home.path(), vec![codex_for(3)]);
    let app = router(st.clone());
    let tab = open(
        &app,
        "Command Prompt",
        dir.path(),
        serde_json::json!({ "name": "billing" }),
    )
    .await;

    let running = until_row(&app, &tab, "the tab runs Codex", |r| r["harness"] == "codex").await;
    let back = until_row(&app, &tab, "the tab is a shell again", |r| r["harness"].is_null()).await;
    stop(&st, &tab);
    remove(dir).await;
    assert_eq!(running["name"], "billing", "{running}");
    assert_eq!(back["name"], "billing", "{back}");
}

/// A name the person typed stays on a tab launched as an own agent too, while it runs and after it returns to its shell.
/// And an own agent that a shell tab's shell runs, which StackADE only sees, names nothing: the row keeps its shell's
/// name, as for any harness that has no name of its own.
#[tokio::test]
async fn an_own_agent_names_only_the_tab_stackade_launched_as_it() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // Under the target folder, whose path has no space for cmd to split.
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let program = own_agent(home.path(), dir.path(), 2);
    let typed = cmd_running("Command Prompt", format!("{} sleep-then-exit 3", text(&program)));
    let st = state_in(home.path(), vec![cmd(), typed]).with_agent_path(|command| Some(command.into()));
    let app = router(st.clone());
    let named = open(
        &app,
        "cmd",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "plan", "name": "billing" }),
    )
    .await;
    let shell = open(&app, "Command Prompt", work.path(), serde_json::json!({})).await;

    let launched = row(&app, &named).await;
    let seen = until_row(&app, &shell, "the watcher saw the stand-in", |r| {
        r["harness"] == "stand-in"
    })
    .await;
    let back = until_row(&app, &named, "the stand-in returned to cmd", |r| r["harness"].is_null()).await;
    let shell_back = until_row(&app, &shell, "the shell tab is a shell again", |r| {
        r["harness"].is_null()
    })
    .await;
    stop(&st, &named);
    stop(&st, &shell);
    remove(dir).await;
    assert_eq!(launched["harness"], "stand-in", "{launched}");
    assert_eq!(launched["name"], "billing", "{launched}");
    assert_eq!(back["name"], "billing", "{back}");
    assert_eq!(seen["name"], "Command Prompt", "{seen}");
    assert_eq!(shell_back["name"], "Command Prompt", "{shell_back}");
}

/// An own agent is often a supported harness's program set up another way (a preset for another model provider), so the
/// watcher reads the launched own agent's program as that harness. It is still the own agent StackADE launched: the row
/// keeps its harness and its name, not the supported harness's. Windows PowerShell runs the launch line's program as its
/// own child, the first program of the chain the watcher reads (cmd puts a cmd between).
#[tokio::test]
async fn an_own_agent_running_a_harness_program_keeps_its_name() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    own_codex_agent(home.path(), dir.path());
    let ps = common::family_profile(
        "powershell",
        vec!["powershell.exe".into(), "-NoLogo".into(), "-NoProfile".into()],
        ShellFamily::PowerShell,
    );
    let st = state_in(home.path(), vec![ps, codex_for(2)]).with_agent_path(|command| Some(command.into()));
    let app = router(st.clone());
    let tab = open(
        &app,
        "powershell",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "full-auto" }),
    )
    .await;
    // A shell tab opened after it runs the same Codex copy for 2 s: the watcher reads both tabs in each pass, so once it
    // has read that copy start and then end, it has read the own agent's program in front at least once.
    let shell = open(&app, "Command Prompt", dir.path(), serde_json::json!({})).await;
    until_row(&app, &shell, "the watcher read Codex in the shell tab", |r| {
        r["harness"] == "codex"
    })
    .await;
    until_row(&app, &shell, "the watcher read Codex end in the shell tab", |r| {
        r["harness"].is_null()
    })
    .await;
    let later = row(&app, &tab).await;
    stop(&st, &tab);
    stop(&st, &shell);
    remove(dir).await;
    assert_eq!(later["harness"], "stand-in", "{later}");
    assert_eq!(later["name"], "Stand in", "{later}");
}

/// An own agent "Stand in" whose command is the Codex-named copy of fake-agent in `dir`, by its full path, with no
/// program name of its own: a preset that runs Codex. Every mode runs for a minute.
fn own_codex_agent(home: &Path, dir: &Path) {
    let program = dir.join(CODEX_COPY);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &program).unwrap();
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": [program.to_string_lossy()], "exe_names": [],
        "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {"manual": ["sleep"], "full-auto": ["sleep"]},
    });
    std::fs::write(
        home.join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
}

/// One of Codex's recorded hook calls (`fixtures/codex/hooks/0.163.0`), from `tab`, as its bridge sends it. `session`
/// replaces the recorded session id.
async fn codex_hook(app: &axum::Router, role: &str, tab: &str, body: &str, session: &str) -> StatusCode {
    let mut json: serde_json::Value = serde_json::from_str(body).unwrap();
    json["session_id"] = session.into();
    let req = Request::builder()
        .method("POST")
        .uri("/v1/hook")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("x-stackade-role", role)
        .header("x-stackade-agent", "codex")
        .header("x-stackade-tab", tab)
        .header("x-stackade-version", "0.0.0")
        .body(Body::from(json.to_string()))
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

/// The owner's ruling of 2026-12-09 on #420: an own agent whose program is a supported harness's (a preset that runs
/// `codex`) keeps the own agent's name on its row, and keeps that harness's hook status: Working, Needs you, Done. The
/// name and the status are separate, so a tab the person named gets the status too. Of that harness's sessions only the
/// one the tab follows drives the row (#478): a second one, which the own agent's tool runs, changes nothing.
#[tokio::test]
async fn an_own_agent_running_a_harness_program_shows_that_harnesss_status() {
    const START: &str = include_str!("fixtures/codex/hooks/0.163.0/SessionStart.json");
    const PROMPT: &str = include_str!("fixtures/codex/hooks/0.163.0/UserPromptSubmit.json");
    const ASKS: &str = include_str!("fixtures/codex/hooks/0.163.0/PermissionRequest-shell.json");
    const STOP: &str = include_str!("fixtures/codex/hooks/0.163.0/Stop.json");
    const MAIN: &str = "00000000-0000-4000-8000-000000000001";
    const BELOW: &str = "00000000-0000-4000-8000-000000000009";
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    own_codex_agent(home.path(), dir.path());
    let st = state_in(home.path(), vec![cmd()])
        .with_codex_version(Some("0.163.0".into()))
        .with_agent_path(|command| Some(command.into()));
    let app = router(st.clone());
    let live = |tab: &str| {
        st.registry()
            .snapshot()
            .sessions
            .into_iter()
            .find(|s| s.tab_id == tab)
            .and_then(|s| s.live)
            .map(|l| l.state)
    };
    use stackade_protocol::api::LiveState;
    for (case, extra, name) in [
        (
            "named by StackADE",
            serde_json::json!({ "agent": "stand-in", "mode": "full-auto" }),
            "Stand in",
        ),
        (
            "named by the person",
            serde_json::json!({ "agent": "stand-in", "mode": "full-auto", "name": "billing" }),
            "billing",
        ),
    ] {
        let tab = open(&app, "cmd", work.path(), extra).await;
        until_runs(&st, &tab, "codex-stackade-test").await;
        codex_hook(&app, "event", &tab, START, MAIN).await;
        codex_hook(&app, "event", &tab, PROMPT, MAIN).await;
        let working = live(&tab);
        codex_hook(&app, "permission", &tab, ASKS, MAIN).await;
        let asking = live(&tab);
        // A second Codex session starts in the followed one's turn, as the own agent's tool would run one, and ends its
        // own turn: the row stays as the followed session left it.
        codex_hook(&app, "event", &tab, START, BELOW).await;
        codex_hook(&app, "event", &tab, PROMPT, BELOW).await;
        codex_hook(&app, "event", &tab, STOP, BELOW).await;
        let below = live(&tab);
        // The person answers in the terminal: until a key is typed, the question outlives a `Stop` (#715).
        st.registry().note_input(&tab);
        codex_hook(&app, "event", &tab, STOP, MAIN).await;
        let done = live(&tab);
        let after = row(&app, &tab).await;
        stop(&st, &tab);
        assert_eq!(working, Some(LiveState::Working), "{case}");
        assert_eq!(asking, Some(LiveState::NeedsPermission), "{case}");
        assert_eq!(below, Some(LiveState::NeedsPermission), "{case}");
        assert_eq!(done, Some(LiveState::Done), "{case}");
        assert_eq!(after["harness"], "stand-in", "{case}: {after}");
        assert_eq!(after["name"], name, "{case}: {after}");
    }
    remove(dir).await;
}

/// The tab as layout.json has it, once `done` accepts it.
async fn until_saved(home: &Path, tab: &str, what: &str, done: impl Fn(&serde_json::Value) -> bool) {
    let saved = || -> Option<serde_json::Value> {
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(home.join("layout.json")).ok()?).ok()?;
        doc["tabs"].as_array()?.iter().find(|t| t["tab_id"] == tab).cloned()
    };
    let start = Instant::now();
    loop {
        let tab = saved();
        if tab.as_ref().is_some_and(&done) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "never saved: {what}: {tab:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// layout.json keeps the harness running in each tab, so a core started after this one was killed lists the tab with
/// the harness that ran in it (what Resume brings back), under its name. StackADE named it, so once the tab runs again
/// its name follows what runs in it.
#[tokio::test]
async fn the_harness_running_in_a_tab_comes_back_after_the_process_was_killed() {
    let home = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let first = state_in(home.path(), vec![codex_for(60)]);
    let app = router(first.clone());
    let tab = open(&app, "Command Prompt", dir.path(), serde_json::json!({})).await;
    until_row(&app, &tab, "the tab runs Codex", |r| r["harness"] == "codex").await;
    until_saved(home.path(), &tab, "the harness and the name's source", |t| {
        t["harness"] == "codex" && t["named"] == false
    })
    .await;
    // The power goes: the process is killed and nothing is closed.
    stop(&first, &tab);
    drop(app);
    drop(first);

    // The same profile, now a bare cmd.
    let second = state_in(home.path(), vec![cmd_running("Command Prompt", "rem".into())]);
    let app = router(second.clone());
    let restored = row(&app, &tab).await;
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/resume"),
            Some(serde_json::json!({ "cols": 80, "rows": 24 })),
        ))
        .await
        .unwrap();
    let resumed_status = res.status();
    let resumed = row(&app, &tab).await;
    stop(&second, &tab);
    remove(dir).await;
    assert_eq!(restored["state"]["kind"], "ended", "{restored}");
    assert_eq!(restored["harness"], "codex", "{restored}");
    assert_eq!(restored["name"], "Codex", "{restored}");
    assert!(resumed_status.is_success(), "{resumed_status}");
    assert!(resumed["harness"].is_null(), "{resumed}");
    assert_eq!(resumed["name"], "Command Prompt", "{resumed}");
}

/// An own agent's name is saved with its tab: a core started after this one was killed lists the tab under it, and once
/// Resume starts the own agent again the row takes the name `agents.json` gives it.
#[tokio::test]
async fn an_own_agents_name_comes_back_after_the_process_was_killed() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // Under the target folder, whose path has no space for cmd to split.
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    own_agent(home.path(), dir.path(), 60);
    let first = state_in(home.path(), vec![cmd()]).with_agent_path(|command| Some(command.into()));
    let app = router(first.clone());
    let tab = open(
        &app,
        "cmd",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "full-auto" }),
    )
    .await;
    until_saved(home.path(), &tab, "the own agent's name", |t| {
        t["name"] == "Stand in" && t["named"] == false && t["harness"] == "stand-in"
    })
    .await;
    // The power goes: the process is killed and nothing is closed.
    stop(&first, &tab);
    drop(app);
    drop(first);

    let second = state_in(home.path(), vec![cmd()]).with_agent_path(|command| Some(command.into()));
    let app = router(second.clone());
    let restored = row(&app, &tab).await;
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/resume"),
            Some(serde_json::json!({ "cols": 80, "rows": 24 })),
        ))
        .await
        .unwrap();
    let resumed_status = res.status();
    let resumed = row(&app, &tab).await;
    stop(&second, &tab);
    remove(dir).await;
    assert_eq!(restored["state"]["kind"], "ended", "{restored}");
    assert_eq!(restored["name"], "Stand in", "{restored}");
    assert!(resumed_status.is_success(), "{resumed_status}");
    assert_eq!(resumed["harness"], "stand-in", "{resumed}");
    assert_eq!(resumed["name"], "Stand in", "{resumed}");
}

/// Only the program StackADE launched as the own agent says whose hooks speak for it, not any command `agents.json` lists:
/// an own agent that runs a wrapper of its own, listed before `codex`, is no preset that runs Codex. A `codex exec` the
/// wrapper runs inside it reports from the tab, and drives nothing on the row.
#[tokio::test]
async fn only_the_launched_program_gives_an_own_agent_its_harnesss_status() {
    const START: &str = include_str!("fixtures/codex/hooks/0.163.0/SessionStart.json");
    const PROMPT: &str = include_str!("fixtures/codex/hooks/0.163.0/UserPromptSubmit.json");
    const INNER: &str = "00000000-0000-4000-8000-000000000001";
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    // The wrapper, launched first, and Codex's program after it.
    let wrapper = dir.path().join(STAND_IN);
    let codex = dir.path().join(CODEX_COPY);
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &wrapper).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &codex).unwrap();
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": [wrapper.to_string_lossy(), codex.to_string_lossy()], "exe_names": [],
        "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {"manual": ["sleep"], "full-auto": ["sleep"]},
    });
    std::fs::write(
        home.path().join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
    let st = state_in(home.path(), vec![cmd()])
        .with_codex_version(Some("0.163.0".into()))
        .with_agent_path(|command| Some(command.into()));
    let app = router(st.clone());
    let tab = open(
        &app,
        "cmd",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "full-auto" }),
    )
    .await;
    until_runs(&st, &tab, "stand-in-stackade-test").await;
    let before = row(&app, &tab).await;
    codex_hook(&app, "event", &tab, START, INNER).await;
    codex_hook(&app, "event", &tab, PROMPT, INNER).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    remove(dir).await;
    for (when, r) in [("before", &before), ("after", &after)] {
        assert_eq!(r["state"]["kind"], "running", "{when}: {r}");
        assert_eq!(r["harness"], "stand-in", "{when}: {r}");
        assert_eq!(r["name"], "Stand in", "{when}: {r}");
    }
    assert!(after["live"].is_null(), "{after}");
}

/// The version that gates a launched own agent's status is its own program's, the one StackADE launched (a preset that
/// runs a Codex of its own, by its full path), not that of a Codex on PATH, which here there is none of.
#[tokio::test]
async fn an_own_agents_status_is_gated_by_its_own_programs_version() {
    const PROMPT: &str = include_str!("fixtures/codex/hooks/0.163.0/UserPromptSubmit.json");
    const MAIN: &str = "00000000-0000-4000-8000-000000000001";
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    // A fake-agent copy that answers `--version` as Codex 0.163.0 does.
    let program = dir.path().join("codex-versioned-stackade-test.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &program).unwrap();
    let own = serde_json::json!({
        "id": "stand-in", "name": "Stand in", "cli": "Stand in", "mark": "copilot",
        "commands": [program.to_string_lossy()], "exe_names": [],
        "prompt": {"style": "flag", "flag": "--prompt"}, "continue": null,
        "modes": {"manual": ["sleep"], "full-auto": ["sleep"]},
    });
    std::fs::write(
        home.path().join("agents.json"),
        serde_json::json!({"version": 1, "agents": [own]}).to_string(),
    )
    .unwrap();
    // As `state_in`, but with no version pinned, and only a full path is found: the bare `codex` is on no PATH, so no
    // Codex installed here ever runs.
    common::tie_children_to_test();
    let st = AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.path().into(), vec![cmd()])
        .with_agent_check(|_| true)
        .with_agent_path(|command| Path::new(command).is_absolute().then(|| command.into()));
    let app = router(st.clone());
    let tab = open(
        &app,
        "cmd",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "full-auto" }),
    )
    .await;
    until_runs(&st, &tab, "codex-versioned-stackade-test").await;
    codex_hook(&app, "event", &tab, PROMPT, MAIN).await;
    let after = row(&app, &tab).await;
    stop(&st, &tab);
    remove(dir).await;
    assert_eq!(after["status_note"], serde_json::Value::Null, "{after}");
    assert_eq!(after["live"]["state"], "working", "{after}");
}

/// A tab launched as an own agent whose program is a supported harness's comes back after the process was killed, and
/// once Resume starts the own agent again that harness's hooks give the row its status, under the own agent's name.
#[tokio::test]
async fn an_own_agent_running_a_harness_program_shows_its_status_after_a_restart() {
    const PROMPT: &str = include_str!("fixtures/codex/hooks/0.163.0/UserPromptSubmit.json");
    const STOP: &str = include_str!("fixtures/codex/hooks/0.163.0/Stop.json");
    const MAIN: &str = "00000000-0000-4000-8000-000000000001";
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    own_codex_agent(home.path(), dir.path());
    let first = state_in(home.path(), vec![cmd()]).with_agent_path(|command| Some(command.into()));
    let app = router(first.clone());
    let tab = open(
        &app,
        "cmd",
        work.path(),
        serde_json::json!({ "agent": "stand-in", "mode": "full-auto" }),
    )
    .await;
    until_saved(home.path(), &tab, "the own agent's tab", |t| t["harness"] == "stand-in").await;
    // The power goes: the process is killed and nothing is closed.
    stop(&first, &tab);
    drop(app);
    drop(first);

    let second = state_in(home.path(), vec![cmd()])
        .with_codex_version(Some("0.163.0".into()))
        .with_agent_path(|command| Some(command.into()));
    let app = router(second.clone());
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            &format!("/v1/sessions/{tab}/resume"),
            Some(serde_json::json!({ "cols": 80, "rows": 24 })),
        ))
        .await
        .unwrap();
    let resumed_status = res.status();
    let live = || {
        second
            .registry()
            .snapshot()
            .sessions
            .into_iter()
            .find(|s| s.tab_id == tab)
            .and_then(|s| s.live)
            .map(|l| l.state)
    };
    // Asserted before the wait, which a refused Resume would never end.
    assert!(resumed_status.is_success(), "{resumed_status}");
    until_runs(&second, &tab, "codex-stackade-test").await;
    codex_hook(&app, "event", &tab, PROMPT, MAIN).await;
    let working = live();
    codex_hook(&app, "event", &tab, STOP, MAIN).await;
    let done = live();
    let after = row(&app, &tab).await;
    stop(&second, &tab);
    remove(dir).await;
    use stackade_protocol::api::LiveState;
    assert_eq!(working, Some(LiveState::Working));
    assert_eq!(done, Some(LiveState::Done));
    assert_eq!(after["harness"], "stand-in", "{after}");
    assert_eq!(after["name"], "Stand in", "{after}");
}

/// A tab closed while a harness ran under StackADE's name for it comes back, reopened, named after what runs in it
/// again: the harness's name it had at close is not taken for one someone chose.
#[tokio::test]
async fn a_reopened_tab_names_itself_after_what_runs_in_it_again() {
    let home = tempfile::tempdir().unwrap();
    let dir = codex_dir();
    let st = state_in(home.path(), vec![codex_for(60)]);
    let app = router(st.clone());
    let tab = open(&app, "Command Prompt", dir.path(), serde_json::json!({})).await;
    until_row(&app, &tab, "the tab runs Codex", |r| r["name"] == "Codex").await;
    let closed = app
        .clone()
        .oneshot(api("DELETE", &format!("/v1/sessions/{tab}"), None))
        .await
        .unwrap();
    assert!(closed.status().is_success(), "{}", closed.status());

    let res = app
        .clone()
        .oneshot(api(
            "POST",
            "/v1/sessions/reopen",
            Some(serde_json::json!({ "tab_id": tab })),
        ))
        .await
        .unwrap();
    let status = res.status();
    let id = json_of(res).await["tab_id"].as_str().unwrap_or_default().to_string();
    let reopened = row(&app, &id).await;
    let named = st.registry().name_kept(&id);
    stop(&st, &id);
    remove(dir).await;
    assert!(status.is_success(), "{status}");
    assert!(!named, "{reopened}");
    assert_eq!(reopened["name"], "Command Prompt", "{reopened}");
}
