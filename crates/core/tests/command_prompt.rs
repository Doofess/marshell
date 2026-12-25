//! #543: in Command Prompt a harness starts by the full path of its file on the terminal's PATH, whichever folder the
//! terminal is in. It holds for the harness Marshell launches and restarts, the line it copies, and the terminal it opens
//! outside, for a supported harness, a recognised one and an own agent alike.
//!
//! By SCOPE.md's exception of 2026-12-07: each harness here is a launcher script in a temp folder of the test's own, which
//! runs a stand-in by its full path, and the stand-in is stopped by its PID. The terminals' PATH is that folder and
//! System32 only, so no harness of this machine can start.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::stand_in::{STAND_IN, StandInReaper};
use marshell_core::outside::ConsoleProbe;
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{LayoutDoc, Profile, SavedTab, ShellFamily};
use serde_json::{Value, json};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5571;
const ORIGIN: &str = "http://tauri.localhost";
const SYSTEM32: &str = r"C:\Windows\System32";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// The variable that changes where Command Prompt looks for a program. An agent's shell can hand it to the tests, and a
/// person's Command Prompt doesn't have it.
const LOOKUP_VAR: &str = "NoDefaultCurrentDirectoryInExePath";

/// The endings the terminals run a program by.
const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// A harness of each kind: its id and its command word. Only the first and the last have a line to resume by.
const SUPPORTED: (&str, &str) = ("claude", "claude");
const RECOGNISED: (&str, &str) = ("aider", "aider");
const OWN: (&str, &str) = ("mine", "own-agent-marshell-test");

/// The folders a harness is installed in: a plain one, and one whose name holds what Command Prompt acts on.
const FOLDERS: [&str; 2] = ["plain", "A B & 100% (x86) ^c, d=e"];

/// Where the console's stand-in keeps what was printed, in the terminals' folder.
const CONSOLE_OUT: &str = "console.txt";

/// What each launcher script writes to the log.
const INSTALLED: &str = "installed";
const BESIDE: &str = "beside";

/// The arguments of the Command Prompt profile. With none, as detected, it has shell integration; with any it has none,
/// and a launch is written another way.
const PROFILE_ARGS: [&[&str]; 2] = [&[], &["/d"]];

struct Rig {
    /// The profile's arguments, one of `PROFILE_ARGS`.
    args: &'static [&'static str],
    home: tempfile::TempDir,
    /// The terminals' folder. It holds a script of each harness's name too.
    work: PathBuf,
    /// The folder on PATH that holds each harness.
    installed: PathBuf,
    /// The terminals' PATH: that folder, then System32.
    path: String,
    log: PathBuf,
    exe: PathBuf,
    /// Before `_base`: fields drop in order, so the stand-in is stopped before its folder goes.
    _reaper: StandInReaper,
    _base: tempfile::TempDir,
}

impl Rig {
    /// The harnesses are installed in a folder named `folder`.
    fn new(folder: &str) -> Self {
        static LOOKUP: std::sync::Once = std::sync::Once::new();
        // SAFETY: Windows' own environment calls are thread-safe, and no test here reads these variables.
        LOOKUP.call_once(|| unsafe {
            std::env::remove_var(LOOKUP_VAR);
            // Without the script endings, so a `.vbs` file is one Command Prompt opens by its association only.
            std::env::set_var("PATHEXT", PATHEXT);
        });
        common::tie_children_to_test();
        let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let exe = base.path().join(STAND_IN);
        std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &exe).unwrap();
        let log = base.path().join("log.txt");
        let (work, installed) = (base.path().join("work"), base.path().join(folder));
        let rig = Self {
            args: PROFILE_ARGS[0],
            home: tempfile::tempdir().unwrap(),
            path: format!("{};{SYSTEM32}", installed.display()),
            work,
            installed,
            log,
            _reaper: StandInReaper::new(&exe),
            exe,
            _base: base,
        };
        for (dir, says) in [(&rig.work, BESIDE), (&rig.installed, INSTALLED)] {
            for (_, word) in [SUPPORTED, RECOGNISED, OWN] {
                rig.write_script(dir, word, says);
            }
        }
        rig.write_own_agent(OWN.1);
        rig
    }

    /// Writes the launcher script `word`.cmd in `dir`: it logs `says`, then runs the stand-in, which exits at once.
    fn write_script(&self, dir: &Path, word: &str, says: &str) {
        let (log, exe) = (self.log.display(), self.exe.display());
        std::fs::create_dir_all(dir).unwrap();
        let script = format!("@echo off\r\n>>\"{log}\" echo {says}\r\n\"{exe}\" exit 0\r\n");
        std::fs::write(dir.join(format!("{word}.cmd")), script).unwrap();
    }

    /// Writes the script `word`.vbs in `dir`, which Windows opens with its script host: it logs `says`.
    fn write_associated_script(&self, dir: &Path, word: &str, says: &str) {
        let log = self.log.display();
        // Not interactive: a script that fails ends, and never puts a message box on the desktop.
        let script = format!(
            "WScript.Interactive = False\r\n\
             Set file = CreateObject(\"Scripting.FileSystemObject\").OpenTextFile(\"{log}\", 8, True)\r\n\
             file.WriteLine \"{says}\"\r\nfile.Close\r\n"
        );
        std::fs::write(dir.join(format!("{word}.vbs")), script).unwrap();
    }

    /// What ran, once something has: a shell can return before a file it opened by its association has run.
    async fn ran_in_the_end(&self) -> Vec<String> {
        let start = Instant::now();
        while self.ran().is_empty() && start.elapsed() < Duration::from_secs(15) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.ran()
    }

    fn write_own_agent(&self, command: &str) {
        let own = json!({
            "id": OWN.0, "name": "Mine", "cli": "Mine", "mark": "generic", "commands": [command],
            "prompt": {"style": "none"}, "continue": ["--continue"], "modes": {"manual": []},
        });
        let file = json!({"version": 1, "agents": [own]});
        std::fs::write(self.home.path().join("agents.json"), file.to_string()).unwrap();
    }

    fn state(&self) -> AppState {
        let command = std::iter::once(&"cmd.exe").chain(self.args).map(|s| s.to_string());
        let mut profile: Profile = common::family_profile("cmd", command.collect(), ShellFamily::Cmd);
        profile.shell_integration = true;
        profile.env = vec![("PATH".into(), self.path.clone()), ("PATHEXT".into(), PATHEXT.into())];
        let integrated = marshell_core::shell::describe(&profile, Some(self.home.path()), &|_| None).applies;
        assert_eq!(integrated, self.args.is_empty(), "both ways of a launch are tested");
        AppState::new(
            TOKEN.into(),
            PORT,
            vec![ORIGIN.into()],
            self.home.path().to_path_buf(),
            vec![profile],
        )
        .with_codex_version(None)
        .with_tab_path(|| None)
        .with_console(run_console)
    }

    /// A state with the stopped tab `t1` of `agent` in the terminals' folder. Claude Code's has the conversation
    /// `sess-1`.
    fn state_with_a_stopped_tab(&self, agent: &str) -> AppState {
        let tab = SavedTab {
            tab_id: "t1".into(),
            name: agent.into(),
            agent: Some(agent.into()),
            profile_id: "cmd".into(),
            cwd: self.work.to_string_lossy().into_owned(),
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
        marshell_core::layout::save(self.home.path(), &layout).unwrap();
        let st = self.state();
        if agent == SUPPORTED.0 {
            let transcript = self.home.path().join("sess-1.jsonl");
            std::fs::write(&transcript, "{}\n").unwrap();
            let body = json!({
                "hook_event_name": "SessionStart", "session_id": "sess-1",
                "transcript_path": transcript.to_string_lossy(), "cwd": self.work.to_string_lossy(),
            });
            assert!(st.history().note_event(agent, "t1", None, &body, 1, None).is_none());
        }
        st
    }

    /// Which launcher scripts ran, in order.
    fn ran(&self) -> Vec<String> {
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        log.lines().map(|line| line.trim().to_string()).collect()
    }

    fn forget(&self) {
        common::forget_log(&self.log);
    }

    /// Runs `line` in a Command Prompt as a paste does, as a line on the shell's input. What the shell printed.
    fn paste(&self, line: &str) -> String {
        use std::io::Write;
        let mut shell = Command::new(Path::new(SYSTEM32).join("cmd.exe"))
            .args(["/d", "/q"])
            .env("PATH", &self.path)
            .env("PATHEXT", PATHEXT)
            .env_remove(LOOKUP_VAR)
            .current_dir(self.home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        write!(shell.stdin.take().unwrap(), "{line}\r\n").unwrap();
        let out = shell.wait_with_output().unwrap();
        [out.stdout, out.stderr]
            .map(|o| String::from_utf8_lossy(&o).into_owned())
            .concat()
    }

    /// Launches `agent` in the terminals' folder and waits until it has returned. Its tab and what ran.
    async fn launch(&self, st: &AppState, agent: &str) -> (String, Vec<String>) {
        self.forget();
        let body = json!({
            "cols": 80, "rows": 24, "profile_id": "cmd", "cwd": self.work.to_string_lossy(), "agent": agent,
        });
        let (status, body) = send(&router(st.clone()), "POST", "/v1/sessions", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{agent}: {body}");
        let tab = body["tab_id"].as_str().unwrap().to_string();
        harness_returns(st, &tab).await;
        (tab, self.ran())
    }
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

/// `dir` as it is named from this process's folder.
fn relative(dir: &Path) -> String {
    let here = std::env::current_dir().unwrap();
    let ups = here.components().count() - 2;
    let below: PathBuf = dir.components().skip(2).collect();
    assert_eq!(here.components().next(), dir.components().next(), "one drive");
    format!(r"{}{}", r"..\".repeat(ups), below.display())
}

/// Stands in for the console window: runs what it was given, with no window, until the shell has read all of no input.
/// What it printed goes to `CONSOLE_OUT` in its folder.
fn run_console(
    argv: &[String],
    env: &[(String, String)],
    path: Option<&OsStr>,
    cwd: &Path,
) -> std::io::Result<ConsoleProbe> {
    let mut command = Command::new(Path::new(SYSTEM32).join("cmd.exe"));
    command
        .args(&argv[1..])
        .envs(env.iter().map(|(name, value)| (name, value)))
        .env("PATH", path.expect("a console gets a PATH"))
        .env_remove(LOOKUP_VAR)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(cwd.join(CONSOLE_OUT))?)
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    Ok(Box::new(|| false))
}

async fn send(app: &axum::Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |json| Body::from(json.to_string())))
        .unwrap();
    let res = app.clone().oneshot(request).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

/// Waits until the harness of `tab` has returned to its shell, or fails with what the terminal shows.
async fn harness_returns(st: &AppState, tab: &str) {
    let start = Instant::now();
    while st.registry().harness_running(tab) != Some(false) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the harness never returned: {:?}",
            st.session(tab).map(|s| s.peek(24).join("\n"))
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn a_launch_and_a_restart_in_command_prompt_run_the_installed_harness() {
    for (folder, args) in FOLDERS.into_iter().flat_map(|f| PROFILE_ARGS.map(|args| (f, args))) {
        let mut rig = Rig::new(folder);
        rig.args = args;
        for (agent, _) in [SUPPORTED, RECOGNISED, OWN] {
            let st = rig.state();
            let (tab, launched) = rig.launch(&st, agent).await;
            let (status, body) = send(
                &router(st.clone()),
                "POST",
                &format!("/v1/sessions/{tab}/restart"),
                Some(json!({"cols": 80, "rows": 24})),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{agent} in {folder}: {body}");
            harness_returns(&st, &tab).await;
            let screen = st.session(&tab).map(|s| s.peek(24).join("\n"));
            stop(&st, &tab);
            let restarted = rig.ran().split_off(launched.len());
            assert_eq!(
                [launched, restarted],
                [[INSTALLED], [INSTALLED]],
                "{agent} in {folder} with {args:?}, launched and then restarted: {screen:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_line_copied_for_command_prompt_runs_the_installed_harness() {
    for folder in FOLDERS {
        let rig = Rig::new(folder);
        for (agent, _) in [SUPPORTED, OWN] {
            rig.forget();
            let app = router(rig.state_with_a_stopped_tab(agent));
            let (status, body) = send(&app, "GET", "/v1/sessions/t1/resume-command", None).await;
            assert_eq!(status, StatusCode::OK, "{agent} in {folder}: {body}");
            let line = body["command"].as_str().unwrap();
            let said = rig.paste(line);
            assert_eq!(rig.ran(), [INSTALLED], "{agent} in {folder}: {line}\n{said}");
        }
    }
}

#[tokio::test]
async fn a_command_prompt_opened_outside_runs_the_installed_harness() {
    for folder in FOLDERS {
        let rig = Rig::new(folder);
        for (agent, _) in [SUPPORTED, OWN] {
            rig.forget();
            let app = router(rig.state_with_a_stopped_tab(agent));
            let (status, body) = send(&app, "POST", "/v1/sessions/t1/open-outside", None).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{agent} in {folder}: {body}");
            assert_eq!(rig.ran(), [INSTALLED], "{agent} in {folder}");
        }
    }
}

/// A harness that is a program and not a script reads its arguments from its whole command line, its own path first, so
/// that path is one word there too. The own agent's program here is the stand-in, which prints what it is told to.
#[tokio::test]
async fn a_program_in_any_folder_gets_its_own_arguments() {
    const HEARD: &str = "heard-its-arguments";
    let folders = ["plain", "a&b,c=(d)^e", "A B", FOLDERS[1]];
    for (folder, args) in folders.into_iter().flat_map(|f| PROFILE_ARGS.map(|args| (f, args))) {
        let mut rig = Rig::new(folder);
        rig.args = args;
        std::fs::copy(&rig.exe, rig.installed.join(format!("{}.exe", OWN.1))).unwrap();
        let own = json!({
            "id": OWN.0, "name": "Mine", "cli": "Mine", "mark": "generic", "commands": [OWN.1],
            "prompt": {"style": "none"}, "continue": ["print", HEARD], "modes": {"manual": ["print", HEARD]},
        });
        let file = json!({"version": 1, "agents": [own]});
        std::fs::write(rig.home.path().join("agents.json"), file.to_string()).unwrap();

        let st = rig.state();
        let start = json!({
            "cols": 80, "rows": 24, "profile_id": "cmd", "cwd": rig.work.to_string_lossy(), "agent": OWN.0,
            "mode": "manual",
        });
        let (status, body) = send(&router(st.clone()), "POST", "/v1/sessions", Some(start)).await;
        assert_eq!(status, StatusCode::OK, "{folder}: {body}");
        let tab = body["tab_id"].as_str().unwrap().to_string();
        harness_returns(&st, &tab).await;
        let screen = st.session(&tab).map(|s| s.peek(24).join("\n")).unwrap_or_default();
        stop(&st, &tab);
        assert!(screen.contains(HEARD), "launched in {folder} with {args:?}: {screen}");

        let app = router(rig.state_with_a_stopped_tab(OWN.0));
        let (status, body) = send(&app, "GET", "/v1/sessions/t1/resume-command", None).await;
        assert_eq!(status, StatusCode::OK, "{folder}: {body}");
        let line = body["command"].as_str().unwrap();
        let said = rig.paste(line);
        assert!(said.contains(HEARD), "{line}\n{said}");

        let (status, body) = send(&app, "POST", "/v1/sessions/t1/open-outside", None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{folder}: {body}");
        let said = std::fs::read_to_string(rig.work.join(CONSOLE_OUT)).unwrap();
        assert!(said.contains(HEARD), "opened outside in {folder}: {said}");
    }
}

/// A PATH can hold a relative folder, and a folder with a file of the harness's name that Command Prompt doesn't run (the
/// shell script npm writes): both are passed over for the harness's own.
#[tokio::test]
async fn command_prompt_passes_over_a_relative_folder_and_a_file_it_doesnt_run() {
    let mut rig = Rig::new("plain");
    let no_ending = rig.home.path().join("no ending");
    std::fs::create_dir(&no_ending).unwrap();
    for (_, word) in [SUPPORTED, RECOGNISED, OWN] {
        std::fs::write(no_ending.join(word), "#!/bin/sh\n").unwrap();
    }
    let work = relative(&rig.work);
    assert!(Path::new(&work).join("claude.cmd").is_file(), "{work}");
    rig.path = format!(".;{work};{};{}", no_ending.display(), rig.path);
    for (agent, _) in [SUPPORTED, RECOGNISED, OWN] {
        let st = rig.state();
        let (tab, ran) = rig.launch(&st, agent).await;
        stop(&st, &tab);
        assert_eq!(ran, [INSTALLED], "{agent}");
    }
}

/// An own agent's command can hold a folder, below one on PATH or the whole path, with either separator.
#[tokio::test]
async fn an_own_agent_named_with_its_folder_runs_the_file_found_for_it() {
    let rig = Rig::new("A B & 100%");
    for (dir, says) in [(&rig.work, BESIDE), (&rig.installed, INSTALLED)] {
        rig.write_script(&dir.join("bin"), OWN.1, says);
    }
    let slashed = format!("bin/{}", OWN.1);
    let whole = Rig::new("a (b) c");
    let whole_path = whole.installed.join(OWN.1).display().to_string().replace('\\', "/");
    for (rig, command) in [
        (&rig, slashed.as_str()),
        (&rig, &slashed.replace('/', "\\")),
        (&whole, &whole_path),
        (&whole, &format!("{whole_path}.cmd")),
    ] {
        rig.write_own_agent(command);
        let st = rig.state();
        let (tab, ran) = rig.launch(&st, OWN.0).await;
        stop(&st, &tab);
        assert_eq!(ran, [INSTALLED], "{command}");
    }
}

/// #673: the script host can still have the log open once its line is there. A delete fails then and leaves the line, so
/// `forget` waits until the log is gone.
#[test]
fn a_log_that_is_still_open_is_forgotten_once_it_is_closed() {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    let rig = Rig::new("plain");
    rig.forget();
    std::fs::write(&rig.log, format!("{INSTALLED}\r\n")).unwrap();
    // Others may read and write it but not delete it, as while the script host has it open.
    let held = std::fs::OpenOptions::new()
        .append(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(&rig.log)
        .unwrap();
    assert!(std::fs::remove_file(&rig.log).is_err(), "deleted while it was open");
    assert_eq!(rig.ran(), [INSTALLED], "one delete leaves the line");
    let kept_open = common::delete_within(&rig.log, Duration::from_millis(50)).unwrap_err();
    assert_eq!(kept_open.raw_os_error(), Some(ERROR_SHARING_VIOLATION), "{kept_open}");
    let closes = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        drop(held);
    });
    rig.forget();
    assert!(!rig.log.try_exists().unwrap(), "the log is still there");
    closes.join().unwrap();
}

/// An own agent's command can name a file Windows opens with another program, by its ending. Command Prompt starts it.
#[tokio::test]
async fn an_own_agent_whose_file_opens_by_its_ending_starts() {
    let rig = Rig::new("A B & 100%");
    rig.write_associated_script(&rig.installed, OWN.1, INSTALLED);
    rig.write_own_agent(&format!("{}.vbs", OWN.1));

    let st = rig.state();
    let (tab, _) = rig.launch(&st, OWN.0).await;
    let launched = rig.ran_in_the_end().await;
    let screen = st.session(&tab).map(|s| s.peek(24).join("\n"));
    stop(&st, &tab);
    assert_eq!(launched, [INSTALLED], "launched: {screen:?}");

    rig.forget();
    let app = router(rig.state_with_a_stopped_tab(OWN.0));
    let (status, body) = send(&app, "GET", "/v1/sessions/t1/resume-command", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let line = body["command"].as_str().unwrap();
    let said = rig.paste(line);
    assert_eq!(rig.ran_in_the_end().await, [INSTALLED], "{line}\n{said}");

    rig.forget();
    let (status, body) = send(&app, "POST", "/v1/sessions/t1/open-outside", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
    assert_eq!(rig.ran_in_the_end().await, [INSTALLED], "opened outside");
}

/// Command Prompt doesn't run a file with no ending, and its line never names one by a relative folder. A harness found
/// only as one of these is there, so what is said is what keeps it from starting.
#[tokio::test]
async fn a_harness_command_prompt_cant_run_is_said_to_be_found_and_gets_no_line() {
    for ((agent, word), name) in [(SUPPORTED, "Claude Code"), (RECOGNISED, "Aider"), (OWN, "Mine")] {
        let mut rig = Rig::new("plain");
        let no_ending = rig.home.path().join("no ending");
        std::fs::create_dir(&no_ending).unwrap();
        std::fs::write(no_ending.join(word), "#!/bin/sh\n").unwrap();
        let work = relative(&rig.work);
        for (dir, sentence) in [
            (
                no_ending.display().to_string(),
                format!(
                    r"{name} was found only as {}\{word}, and Command Prompt doesn't run a file with no ending such as .exe or .cmd",
                    no_ending.display()
                ),
            ),
            (
                work.clone(),
                format!(
                    r"{name} was found only as {work}\{word}.CMD, through a relative folder on PATH, and Command Prompt starts a harness by its full path"
                ),
            ),
        ] {
            rig.path = format!("{dir};{SYSTEM32}");
            let app = router(rig.state_with_a_stopped_tab(agent));
            let start = json!({
                "cols": 80, "rows": 24, "profile_id": "cmd", "cwd": rig.work.to_string_lossy(), "agent": agent,
            });
            let (status, body) = send(&app, "POST", "/v1/sessions", Some(start)).await;
            assert_eq!((status, body), (StatusCode::BAD_REQUEST, json!(format!("{sentence}."))));
            if agent != RECOGNISED.0 {
                let (status, body) = send(&app, "GET", "/v1/sessions/t1/resume-command", None).await;
                assert_eq!(status, StatusCode::CONFLICT, "{body}");
                assert_eq!(body["reason"], format!("{sentence}, so there is no command to copy."));
                let (_, body) = send(&app, "POST", "/v1/sessions/t1/open-outside", None).await;
                let said = body.get("reason").cloned().unwrap_or(body);
                assert_eq!(said, format!("{sentence}."));
            }
            if agent == SUPPORTED.0 {
                let (status, body) = send(&app, "GET", "/v1/sessions/t1/resume-plan", None).await;
                assert_eq!(status, StatusCode::OK, "{body}");
                let said = format!("{sentence}, so Resume opens the shell.");
                assert!(body.to_string().contains(&json!(said).to_string()), "{body}");
            }
            assert_eq!(rig.ran(), [""; 0], "{agent}");
        }
    }
}

#[tokio::test]
async fn a_harness_command_prompt_cant_find_gets_a_sentence_and_no_line() {
    for ((agent, _), sentence) in [
        (SUPPORTED, "Claude Code isn't installed or isn't on PATH"),
        (RECOGNISED, "Aider isn't installed, or isn't on PATH"),
        (OWN, "Mine isn't installed, or isn't on PATH"),
    ] {
        let mut rig = Rig::new("plain");
        rig.path = SYSTEM32.into();
        let app = router(rig.state_with_a_stopped_tab(agent));
        let start = json!({
            "cols": 80, "rows": 24, "profile_id": "cmd", "cwd": rig.work.to_string_lossy(), "agent": agent,
        });
        let (status, body) = send(&app, "POST", "/v1/sessions", Some(start)).await;
        assert_eq!((status, body), (StatusCode::BAD_REQUEST, json!(format!("{sentence}."))));
        if agent != RECOGNISED.0 {
            let (status, body) = send(&app, "GET", "/v1/sessions/t1/resume-command", None).await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["reason"], format!("{sentence}, so there is no command to copy."));
            let (status, body) = send(&app, "POST", "/v1/sessions/t1/open-outside", None).await;
            // Either answer's sentence reaches the person: a supported harness's as the refusal's reason, an own agent's as
            // the start's own error, as in every shell.
            let said = format!("{sentence}.");
            let expected = if agent == OWN.0 {
                (StatusCode::BAD_REQUEST, json!(said))
            } else {
                (StatusCode::CONFLICT, json!({ "reason": said }))
            };
            assert_eq!((status, body), expected, "{agent}");
        }
        if agent == SUPPORTED.0 {
            let (status, body) = send(&app, "GET", "/v1/history/claude/sess-1/resume-command", None).await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["reason"], format!("{sentence}, so there is no command to copy."));
            let (status, body) = send(&app, "POST", "/v1/history/claude/sess-1/open-outside", None).await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body["reason"], format!("{sentence}."));
        }
        assert_eq!(rig.ran(), [""; 0], "{agent}");
    }
}

#[tokio::test]
async fn a_restart_of_a_harness_since_removed_says_so_and_runs_nothing() {
    let rig = Rig::new("plain");
    let st = rig.state();
    let app = router(st.clone());
    let (tab, launched) = rig.launch(&st, SUPPORTED.0).await;
    assert_eq!(launched, [INSTALLED]);
    std::fs::remove_file(rig.installed.join("claude.cmd")).unwrap();
    let said = json!({"reason": "Claude Code isn't installed or isn't on PATH."});
    let bar = send(
        &app,
        "GET",
        &format!("/v1/sessions/{tab}/resume-command?for=restart"),
        None,
    )
    .await;
    let size = json!({"cols": 80, "rows": 24});
    let restart = send(&app, "POST", &format!("/v1/sessions/{tab}/restart"), Some(size)).await;
    stop(&st, &tab);
    assert_eq!(bar, (StatusCode::CONFLICT, said.clone()));
    assert_eq!(restart, (StatusCode::CONFLICT, said));
    assert_eq!(rig.ran(), [INSTALLED]);
}
