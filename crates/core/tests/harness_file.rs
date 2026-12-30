//! #563: the line that launches or restarts a harness names the file the tab's own shell starts for the harness's word,
//! and a batch file gets its arguments as they are written, or there is no line and a sentence says why. #564: so do the
//! line "Copy resume command" copies and the one "Open in system terminal" runs.
//!
//! By SCOPE.md's exception of 2026-12-07: the harness is a made-up word, whose launcher scripts are in a temp folder of the
//! test's own and start a second made-up word, a helper, on the terminal's own PATH. The helper's scripts run a stand-in
//! by its full path, which is stopped by its PID.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::stand_in::{STAND_IN, StandInReaper};
use serde_json::{Value, json};
use stackade_core::outside::ConsoleProbe;
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{LayoutDoc, Profile, SavedTab, ShellFamily};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5563;
const ORIGIN: &str = "http://tauri.localhost";
const SYSTEM32: &str = r"C:\Windows\System32";
const LOOKUP_VAR: &str = "NoDefaultCurrentDirectoryInExePath";
const PATHEXT: &str = ".COM;.EXE;.BAT;.CMD";

/// The harness's id and its word, and the word of the helper its scripts start.
const ID: &str = "mine";
const WORD: &str = "own-agent-stackade-test";
const HELPER: &str = "helper-stackade-test";

/// Who logs a line: the helper on PATH, another file of the same word, and the shell the harness left behind.
const ON_PATH: &str = "helper-on-path";
const BESIDE: &str = "beside";
const AFTER: &str = "after";

/// The stopped tab a line is copied for, and that is opened outside.
const STOPPED: &str = "t1";
/// Names the line `run_console` gives the shell once the harness has returned.
const THEN: &str = "STACKADE_TEST_THEN";

/// The folders a harness is installed in: a plain one, and two whose names hold what a shell acts on. One with a `;` is
/// in quotes on PATH.
const PLAIN: &str = "plain";
const FOLDERS: [&str; 2] = ["A B & 100%! \u{e9} (x)", "a&b;c!d%\u{e9}"];

/// How the harness is installed.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Installed {
    /// A program, which starts nothing.
    Exe,
    /// One batch file.
    Cmd,
    /// One batch file that starts its program inside a block, the first of two or the second, as pnpm writes them.
    Block { first: bool },
    /// The three files npm writes: a batch file, a PowerShell script and an sh script with no ending.
    Npm,
}

struct Rig {
    profile: Profile,
    home: tempfile::TempDir,
    /// The terminal's folder.
    work: PathBuf,
    /// The folder on PATH that holds the harness.
    installed: PathBuf,
    log: PathBuf,
    exe: PathBuf,
    /// Before `_base`: fields drop in order, so the stand-in is stopped before its folder goes.
    _reaper: StandInReaper,
    _base: tempfile::TempDir,
}

impl Rig {
    /// The harness, installed as `how` in a folder named `folder`, and a terminal of the shell `shell` whose
    /// environment has `LOOKUP_VAR` as `preset`. The harness gets the arguments `args` in Manual.
    fn new(shell: &Shell, folder: &str, how: Installed, args: &[&str], preset: Option<&str>) -> Self {
        static LOOKUP: std::sync::Once = std::sync::Once::new();
        // SAFETY: Windows' own environment calls are thread-safe, and no test here reads this variable. An agent's shell
        // can hand it to the tests, which would then pass whatever the line does.
        LOOKUP.call_once(|| unsafe { std::env::remove_var(LOOKUP_VAR) });
        common::tie_children_to_test();
        let base = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let exe = base.path().join(STAND_IN);
        std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &exe).unwrap();
        let (work, installed, tools) = (
            base.path().join("work"),
            base.path().join(folder),
            base.path().join("tools"),
        );
        for dir in [&work, &installed, &tools] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let home = tempfile::tempdir().unwrap();
        let mut profile = shell.profile(home.path());
        profile.env.extend([
            // The helper's folder first: Git Bash loses the folders after one in quotes.
            (
                "PATH".into(),
                format!("{};\"{}\";{SYSTEM32}", tools.display(), installed.display()),
            ),
            ("PATHEXT".into(), PATHEXT.into()),
            // The scripts here run whatever this PC's policy is.
            ("PSExecutionPolicyPreference".into(), "Bypass".into()),
            ("HOME".into(), home.path().display().to_string()),
            ("SHELL".into(), "/usr/bin/bash".into()),
            // PSReadLine's history goes to the temp folder, never the developer's own.
            ("USERPROFILE".into(), home.path().display().to_string()),
            (
                "APPDATA".into(),
                home.path().join("AppData").join("Roaming").display().to_string(),
            ),
        ]);
        if let Some(preset) = preset {
            profile.env.push((LOOKUP_VAR.into(), preset.into()));
        }
        let rig = Self {
            profile,
            home,
            log: base.path().join("log.txt"),
            _reaper: StandInReaper::new(&exe),
            work,
            installed,
            exe,
            _base: base,
        };
        for word in [WORD, HELPER] {
            rig.write_ends(&rig.work, word, BESIDE);
        }
        rig.write_ends(&tools, HELPER, ON_PATH);
        match how {
            Installed::Exe => {
                std::fs::copy(&rig.exe, rig.installed.join(format!("{WORD}.exe"))).unwrap();
            }
            Installed::Cmd => rig.write_starts(false),
            Installed::Block { first } => write(
                &rig.installed,
                &format!("{WORD}.cmd"),
                &format!("@IF {first}==true (\r\n  {HELPER} %*\r\n) ELSE (\r\n  @SET X=1\r\n  {HELPER} %*\r\n)\r\n"),
            ),
            Installed::Npm => rig.write_starts(true),
        }
        let log = rig.log.display().to_string();
        let own: &[&str] = if how == Installed::Exe {
            &["logged", &log, ON_PATH]
        } else {
            &[]
        };
        rig.write_own_agent(WORD, &[own, args].concat(), &[own, &["stay"]].concat());
        rig
    }

    /// Makes `command` the harness's command, not its word, with the arguments `args` in Manual.
    fn commanded(&self, command: &str, how: Installed, args: &[&str]) {
        let log = self.log.display().to_string();
        let own: &[&str] = if how == Installed::Exe {
            &["logged", &log, ON_PATH]
        } else {
            &[]
        };
        self.write_own_agent(command, &[own, args].concat(), &[own, &["stay"]].concat());
    }

    /// Puts files of the harness's word in the folder `dir` too: none of them may run.
    fn install_beside(&self, dir: &Path, how: Installed) {
        std::fs::create_dir_all(dir).unwrap();
        self.write_ends(dir, WORD, BESIDE);
        if how == Installed::Exe {
            std::fs::copy(&self.exe, dir.join(format!("{WORD}.exe"))).unwrap();
        }
    }

    /// Writes the three files of `word` in `dir`, which log their arguments as `who`.
    fn write_ends(&self, dir: &Path, word: &str, who: &str) {
        let (log, exe) = (self.log.display().to_string(), self.exe.display().to_string());
        let slashed = |path: &str| path.replace('\\', "/");
        write(
            dir,
            &format!("{word}.cmd"),
            &format!("@\"{exe}\" logged \"{log}\" {who} %*\r\n"),
        );
        write(
            dir,
            &format!("{word}.ps1"),
            &format!("& '{exe}' logged '{log}' {who} @args\r\n"),
        );
        write(
            dir,
            word,
            &format!(
                "#!/bin/sh\nexec '{}' logged '{}' {who} \"$@\"\n",
                slashed(&exe),
                slashed(&log)
            ),
        );
    }

    /// Writes the harness's launcher scripts, which start the helper by its word: the batch file, and with `all` the
    /// other two npm writes.
    fn write_starts(&self, all: bool) {
        write(&self.installed, &format!("{WORD}.cmd"), &format!("@{HELPER} %*\r\n"));
        if all {
            write(
                &self.installed,
                &format!("{WORD}.ps1"),
                &format!("& {HELPER} @args\r\n"),
            );
            write(&self.installed, WORD, &format!("#!/bin/sh\nexec {HELPER} \"$@\"\n"));
        }
    }

    /// The own agent, which starts by `command`. Its arguments are `manual` in Manual, and in Plan `plan`, which keep it
    /// running.
    fn write_own_agent(&self, command: &str, manual: &[&str], plan: &[&str]) {
        let own = json!({
            "id": ID, "name": "Mine", "cli": "Mine", "mark": "generic", "commands": [command],
            "prompt": {"style": "positional"}, "continue": null, "modes": {"manual": manual, "plan": plan},
        });
        let file = json!({"version": 1, "agents": [own]});
        std::fs::write(self.home.path().join("agents.json"), file.to_string()).unwrap();
    }

    fn state(&self) -> AppState {
        AppState::new(
            TOKEN.into(),
            PORT,
            vec![ORIGIN.into()],
            self.home.path().to_path_buf(),
            vec![self.profile.clone()],
        )
        .with_codex_version(None)
        .with_tab_path(|| None)
        .with_console(run_console)
    }

    /// Makes `command` the harness's command, and gives the harness, installed as `how`, the arguments `args` to continue
    /// its last conversation with.
    fn continues(&self, command: &str, how: Installed, args: &[&str]) {
        let mut log = self.log.display().to_string();
        if self.profile.family == ShellFamily::Cmd {
            // No harness's own arguments have a drive, whose `:` changes how a batch file reads the line. The harness runs
            // on the log's drive.
            log = log.split_off(2);
        }
        let own: &[&str] = if how == Installed::Exe {
            &["logged", &log, ON_PATH]
        } else {
            &[]
        };
        let args = [own, args].concat();
        let own = json!({
            "id": ID, "name": "Mine", "cli": "Mine", "mark": "generic", "commands": [command],
            "prompt": {"style": "none"}, "continue": args, "modes": {"manual": []},
        });
        let file = json!({"version": 1, "agents": [own]});
        std::fs::write(self.home.path().join("agents.json"), file.to_string()).unwrap();
    }

    /// Gives the terminal the folder `name` instead, with the same files in it.
    fn in_folder(&mut self, name: &str) {
        self.work = self.work.with_file_name(name);
        std::fs::create_dir_all(&self.work).unwrap();
        for word in [WORD, HELPER] {
            self.write_ends(&self.work, word, BESIDE);
        }
    }

    /// A state with a stopped tab of the harness, `STOPPED`, in the terminal's folder.
    fn state_with_a_stopped_tab(&self) -> AppState {
        let tab = SavedTab {
            tab_id: STOPPED.into(),
            name: "Mine".into(),
            agent: Some(ID.into()),
            profile_id: self.profile.id.clone(),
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
        stackade_core::layout::save(self.home.path(), &layout).unwrap();
        self.state()
    }

    /// The answer to "Copy resume command".
    async fn copies(&self) -> (StatusCode, Value) {
        let path = format!("/v1/sessions/{STOPPED}/resume-command");
        send(&self.state_with_a_stopped_tab(), "GET", &path, None).await
    }

    /// The line "Copy resume command" copies.
    async fn copied(&self) -> String {
        let (status, body) = self.copies().await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["command"].as_str().unwrap().to_string()
    }

    /// Types `line` at the prompt of a terminal in another folder, as a paste and Enter do, and waits until it has started
    /// something: the terminal's tab.
    async fn type_line(&self, st: &AppState, line: &str, what: &str) -> String {
        self.forget();
        let body = json!({
            "cols": 200, "rows": 40, "profile_id": self.profile.id, "cwd": self.home.path().to_string_lossy(),
        });
        let (status, body) = send(st, "POST", "/v1/sessions", Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{what}: {body}");
        let tab = body["tab_id"].as_str().unwrap().to_string();
        let session = st.session(&tab).unwrap();
        prompts(self, st, &tab, &format!("{what}\n{line}")).await;
        session.write_input(line.as_bytes().to_vec());
        tokio::time::sleep(Duration::from_millis(300)).await;
        session.write_input(b"\r".to_vec());
        logs(self, st, &tab, 1, &format!("{what}\n{line}")).await;
        tab
    }

    /// `type_line`, for a harness that ends. What it logged, and then the shell's own `LOOKUP_VAR`.
    async fn paste(&self, line: &str, what: &str) -> (Vec<Value>, Value) {
        let st = self.state();
        let tab = self.type_line(&st, line, what).await;
        let own = lookup_of_the_shell(self, &st, &tab, what).await;
        stop(&st, &tab);
        let mut logged = self.logged();
        logged.pop();
        (logged, own)
    }

    /// Puts other files below the terminal's folder: none of them may run.
    fn install_beside_parts(&self, how: Installed) {
        let folder = self.installed.file_name().unwrap().to_str().unwrap();
        for (at, c) in folder.char_indices().filter(|(_, c)| !c.is_alphanumeric()) {
            let rest = folder[at + c.len_utf8()..].trim();
            for part in [rest.to_string(), rest.replace('!', "")] {
                if part.is_empty() {
                    continue;
                }
                self.install_beside(&self.work.join(&part), how);
                if let Some(word) = part.split([' ', '&', '!']).find(|word| !word.is_empty()) {
                    write(
                        &self.work,
                        &format!("{word}.cmd"),
                        &format!(
                            "@\"{}\" logged \"{}\" {BESIDE} %*\r\n",
                            self.exe.display(),
                            self.log.display()
                        ),
                    );
                }
            }
        }
    }

    /// Runs `line` from a batch file, which has an argument, in the folder `cwd`, after the line `before`. What it logged.
    fn run_from_a_batch_file(&self, before: &str, line: &str, cwd: &Path) -> Vec<Value> {
        self.forget();
        write(
            self.home.path(),
            "pasted.bat",
            &format!("@echo off\r\n{before}\r\n{line}\r\n"),
        );
        let file = self.home.path().join("pasted.bat").display().to_string();
        let mut drives = ('E'..='Z').map(|drive| format!(r"{drive}:\"));
        let missing = drives.find(|drive| !Path::new(drive).exists()).unwrap();
        let argv = ["cmd.exe", "/d", "/c", &file, &missing].map(String::from);
        let _ended = run_console(&argv, &self.profile.env, None, cwd).unwrap();
        self.logged()
    }

    /// Opens the stopped tab outside. What it logged.
    async fn opens(&self, what: &str) -> Vec<Value> {
        self.forget();
        let path = format!("/v1/sessions/{STOPPED}/open-outside");
        let (status, body) = send(&self.state_with_a_stopped_tab(), "POST", &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{what}: {body}");
        self.logged()
    }

    /// A line for the terminal's shell that logs `AFTER`.
    fn after(&self) -> String {
        let line = format!("{} logged {} {AFTER}", self.exe.display(), self.log.display());
        match self.profile.family {
            ShellFamily::Posix => line.replace('\\', "/"),
            _ => line,
        }
    }

    fn forget(&self) {
        common::forget_log(&self.log);
    }

    /// What was logged, in order.
    fn logged(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(&self.log).unwrap_or_default();
        log.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    /// Launches the harness in the terminal's folder: its tab.
    async fn start(&self, st: &AppState) -> String {
        let (status, body) = self.ask_to_start(st, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["tab_id"].as_str().unwrap().to_string()
    }

    async fn ask_to_start(&self, st: &AppState, prompt: Option<&str>) -> (StatusCode, Value) {
        let body = json!({
            "cols": 200, "rows": 40, "profile_id": self.profile.id, "cwd": self.work.to_string_lossy(), "agent": ID,
            "mode": "manual", "prompt": prompt,
        });
        send(st, "POST", "/v1/sessions", Some(body)).await
    }
}

fn write(dir: &Path, name: &str, text: &str) {
    std::fs::write(dir.join(name), text).unwrap();
}

/// Stands in for the console window: runs `argv` in `cwd` with no window and, once its line has returned, the line
/// `THEN` names in `env`, which the shell reads from its input. It ends with that input.
fn run_console(
    argv: &[String],
    env: &[(String, String)],
    path: Option<&OsStr>,
    cwd: &Path,
) -> std::io::Result<ConsoleProbe> {
    use std::io::Write;
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .envs(env.iter().map(|(name, value)| (name, value)))
        .current_dir(cwd)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if let Some(path) = path {
        command.env("PATH", path);
    }
    let mut child = command.spawn()?;
    let then = env.iter().find(|(name, _)| name == THEN).map(|(_, line)| line.as_str());
    let _ = writeln!(child.stdin.take().unwrap(), "{}\r", then.unwrap_or_default());
    let start = Instant::now();
    while child.try_wait()?.is_none() {
        if start.elapsed() > Duration::from_secs(60) {
            child.kill()?;
            return Err(std::io::Error::other("the console never ended"));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(Box::new(|| false))
}

/// A shell's program and arguments, with StackADE's shell integration or without.
#[derive(Clone, Debug)]
struct Shell {
    id: &'static str,
    command: Vec<String>,
    family: ShellFamily,
    integration: bool,
}

impl Shell {
    fn profile(&self, home: &Path) -> Profile {
        let mut profile = common::family_profile(self.id, self.command.clone(), self.family);
        profile.shell_integration = self.integration;
        let applies = stackade_core::shell::describe(&profile, Some(home), &|_| None).applies;
        assert_eq!(applies, self.integration, "both ways of a launch are tested: {self:?}");
        profile
    }
}

/// Windows PowerShell, and PowerShell 7 where it is installed, each with shell integration and without.
fn powershells() -> Vec<Shell> {
    let mut programs = vec![(
        "powershell",
        PathBuf::from(r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe"),
    )];
    match stackade_core::profiles::detect::command_path("pwsh.exe") {
        Some(pwsh) => programs.push(("pwsh", pwsh)),
        None => eprintln!("skipped PowerShell 7: not installed"),
    }
    both_ways(programs.into_iter().map(|(id, program)| {
        let command = vec![program.display().to_string(), "-NoLogo".into(), "-NoProfile".into()];
        (id, command, ShellFamily::PowerShell)
    }))
}

/// Git Bash with shell integration and without. None where it isn't installed.
fn git_bash() -> Vec<Shell> {
    let program = r"C:\Program Files\Git\bin\bash.exe";
    if !Path::new(program).is_file() {
        eprintln!("skipped Git Bash: not installed");
        return Vec::new();
    }
    let command = vec![program.into(), "-l".into()];
    both_ways([("git-bash", command, ShellFamily::Posix)].into_iter())
}

/// Git's bash as a profile the person added, a copy of the built-in one under an id of its own, both ways.
fn added_bash() -> Vec<Shell> {
    let copy = |shell: Shell| Shell {
        id: "custom-1",
        ..shell
    };
    git_bash().into_iter().map(copy).collect()
}

/// Command Prompt as it is detected, with shell integration, and with an argument of its own, without.
fn command_prompts() -> Vec<Shell> {
    [
        (true, vec!["cmd.exe".into()]),
        (false, vec!["cmd.exe".into(), "/d".into()]),
    ]
    .map(|(integration, command)| Shell {
        id: "cmd",
        command,
        family: ShellFamily::Cmd,
        integration,
    })
    .to_vec()
}

fn both_ways(shells: impl Iterator<Item = (&'static str, Vec<String>, ShellFamily)>) -> Vec<Shell> {
    shells
        .flat_map(|(id, command, family)| {
            [true, false].map(|integration| Shell {
                id,
                command: command.clone(),
                family,
                integration,
            })
        })
        .collect()
}

async fn send(st: &AppState, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(body.map_or_else(Body::empty, |json| Body::from(json.to_string())))
        .unwrap();
    let res = router(st.clone()).oneshot(request).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    (status, serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

fn screen(st: &AppState, tab: &str) -> String {
    st.session(tab).map(|s| s.peek(40).join("\n")).unwrap_or_default()
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

/// Waits until the harness of `tab` has returned to its shell, or fails with what the terminal shows.
async fn harness_returns(st: &AppState, tab: &str, what: &str) {
    let start = Instant::now();
    while st.registry().harness_running(tab) != Some(false) {
        assert!(
            start.elapsed() < Duration::from_secs(40),
            "{what}: the harness never returned: {}",
            screen(st, tab)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn restart(st: &AppState, tab: &str, mode: &str) {
    let path = format!("/v1/sessions/{tab}/restart");
    let (status, body) = send(st, "POST", &path, Some(json!({"cols": 200, "rows": 40, "mode": mode}))).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Waits until `count` lines were logged.
async fn logs(rig: &Rig, st: &AppState, tab: &str, count: usize, what: &str) {
    let start = Instant::now();
    while rig.logged().len() < count {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{what}: {:?}\n{}",
            rig.logged(),
            screen(st, tab)
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Waits until the shell of `tab` has drawn a prompt that nothing is typed at yet: the last line on the screen, and the
/// prompt alone. An earlier prompt has the line that was typed at it, so it never counts. A line typed before the prompt
/// can have its Enter run ahead of it in Git Bash (#741).
async fn prompts(rig: &Rig, st: &AppState, tab: &str, what: &str) {
    let start = Instant::now();
    loop {
        let shown = screen(st, tab);
        let last = shown.trim_end().lines().last().unwrap_or_default();
        let at_prompt = match rig.profile.family {
            ShellFamily::PowerShell => last.starts_with("PS ") && last.ends_with('>'),
            ShellFamily::Cmd => last.get(1..3) == Some(r":\") && last.ends_with('>'),
            // Git Bash's own prompt ends in a line of `$`.
            _ => last == "$",
        };
        if at_prompt {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "{what}: the shell never drew its prompt: {shown}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Stops the harness of `tab`, whose helper stays, with Ctrl+C as a person does: once it runs, on its own, and again
/// only while something still runs below the shell, until `returned`. Where cmd asks whether to end the batch job, the
/// answer is Y. Whether the shell is still there.
async fn interrupt(st: &AppState, tab: &str, what: &str, returned: impl Fn() -> bool) -> bool {
    interrupt_with(st, tab, what, b"\x03", returned).await
}

/// `interrupt`, with `keys` for its Ctrl+C.
async fn interrupt_with(st: &AppState, tab: &str, what: &str, keys: &[u8], returned: impl Fn() -> bool) -> bool {
    const ASKS: &str = "Terminate batch job";
    let session = st.session(tab).unwrap();
    let runs = || session.foreground_chain().is_none_or(|chain| !chain.is_empty());
    let (start, mut sent, mut answered) = (Instant::now(), None::<Instant>, 0);
    tokio::time::sleep(Duration::from_millis(500)).await;
    while !returned() && !session.has_exited() {
        let shown = screen(st, tab);
        assert!(start.elapsed() < Duration::from_secs(40), "{what}: {shown}");
        let asked = shown.matches(ASKS).count();
        if asked > answered {
            answered = asked;
            session.write_input(b"Y".to_vec());
            tokio::time::sleep(Duration::from_millis(100)).await;
            session.write_input(b"\r".to_vec());
        } else if asked == 0 && sent.is_none_or(|at| at.elapsed() > Duration::from_secs(4)) && runs() {
            for (n, key) in keys.iter().enumerate() {
                if n > 0 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                session.write_input(vec![*key]);
            }
            sent = Some(Instant::now());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    !session.has_exited()
}

/// The value of `LOOKUP_VAR` in the shell `tab` is left at, as a program typed there sees it: null for none.
async fn lookup_of_the_shell(rig: &Rig, st: &AppState, tab: &str, what: &str) -> Value {
    let before = rig.logged().len();
    let line = rig.after();
    let session = st.session(tab).unwrap();
    prompts(rig, st, tab, what).await;
    session.write_input(line.into_bytes());
    tokio::time::sleep(Duration::from_millis(200)).await;
    session.write_input(b"\r".to_vec());
    logs(rig, st, tab, before + 1, what).await;
    let last = rig.logged().pop().unwrap();
    assert_eq!(last["who"], AFTER, "{what}: {last}");
    last["lookup"].clone()
}

/// The harness and its helper have `LOOKUP_VAR` where the harness starts from a batch file, and the shell they return to
/// has it as it was before, whichever way the harness ends.
async fn only_the_harness_gets_the_variable(shells: Vec<Shell>) {
    common::allow_ctrl_c_in_children();
    for shell in shells {
        for how in [Installed::Exe, Installed::Cmd, Installed::Npm] {
            for preset in [None, Some("kept")] {
                let what = format!("{how:?}, {preset:?}, {shell:?}");
                let rig = Rig::new(&shell, PLAIN, how, &[], preset);
                let st = rig.state();
                let tab = rig.start(&st).await;
                harness_returns(&st, &tab, &what).await;
                let after_its_end = lookup_of_the_shell(&rig, &st, &tab, &what).await;

                restart(&st, &tab, "plan").await;
                logs(&rig, &st, &tab, 3, &what).await;
                // The shell stays, whichever file starts the harness (Git Bash by its line's `trap`, #648).
                let left = interrupt(&st, &tab, &what, || st.registry().harness_running(&tab) == Some(false)).await;
                assert!(left, "{what}: the shell after Ctrl+C\n{}", screen(&st, &tab));
                let after_ctrl_c = lookup_of_the_shell(&rig, &st, &tab, &what).await;
                let shown = screen(&st, &tab);
                stop(&st, &tab);

                assert_eq!(
                    [after_its_end, after_ctrl_c],
                    [json!(preset), json!(preset)],
                    "{what}: the shell's own, after a normal end and after Ctrl+C\n{shown}"
                );
                let batch = how != Installed::Exe && (how == Installed::Cmd || shell.family == ShellFamily::Cmd);
                let expected = if batch { json!("1") } else { json!(preset) };
                for line in rig.logged().iter().filter(|line| line["who"] != AFTER) {
                    assert_eq!(
                        // On the terminal itself, as a full-screen harness needs, whichever file starts it.
                        (&line["who"], &line["lookup"], &line["terminal"]),
                        (&json!(ON_PATH), &expected, &json!([true, true, true])),
                        "{what}: {line}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn only_a_harness_in_powershell_gets_the_variable() {
    only_the_harness_gets_the_variable(powershells()).await;
}

#[tokio::test]
async fn only_a_harness_in_git_bash_gets_the_variable() {
    only_the_harness_gets_the_variable(git_bash()).await;
}

#[tokio::test]
async fn only_a_harness_in_command_prompt_gets_the_variable() {
    only_the_harness_gets_the_variable(command_prompts()).await;
}

/// The shell stays, and takes a line, after `keys` stop a harness installed as each of `hows`.
async fn the_shell_outlives(shells: Vec<Shell>, hows: &[Installed], keys: &[u8]) {
    common::allow_ctrl_c_in_children();
    for shell in shells {
        for &how in hows {
            let what = format!("{how:?}, {} Ctrl+C, {shell:?}", keys.len());
            let rig = Rig::new(&shell, PLAIN, how, &["stay"], None);
            let st = rig.state();
            let tab = rig.start(&st).await;
            logs(&rig, &st, &tab, 1, &what).await;
            let returned = || st.registry().harness_running(&tab) == Some(false);
            let left = interrupt_with(&st, &tab, &what, keys, returned).await;
            assert!(left, "{what}: the shell after Ctrl+C\n{}", screen(&st, &tab));
            lookup_of_the_shell(&rig, &st, &tab, &what).await;
            stop(&st, &tab);
        }
    }
}

/// A second Ctrl+C right after the first ended Git Bash every time before its line's `trap` (#648, #767). Known limit, so
/// only a batch file here: a program can be gone at the first, and the second then meets the next bash while it starts,
/// which can end it or cut its prompt short (#774).
#[tokio::test]
async fn a_second_ctrl_c_leaves_git_bash_its_shell() {
    the_shell_outlives(git_bash(), &[Installed::Cmd], b"\x03\x03").await;
}

/// A bash the person added keeps its shell as the built-in one does (#767).
#[tokio::test]
async fn ctrl_c_leaves_an_added_bash_its_shell() {
    the_shell_outlives(added_bash(), &[Installed::Exe, Installed::Cmd], b"\x03").await;
    the_shell_outlives(added_bash(), &[Installed::Cmd], b"\x03\x03").await;
}

/// Launches and then restarts the harness in `shell`: each time the helper on PATH runs, with the harness's own
/// arguments, and nothing else does, whichever folder the terminal is in.
async fn starts_its_own_file(shell: &Shell, folder: &str, how: Installed, args: &[&str]) {
    let what = format!("{how:?} in {folder:?}, {shell:?}");
    let rig = Rig::new(shell, folder, how, args, None);
    launches_and_restarts(&rig, args, &what).await;
}

/// `starts_its_own_file`, for the harness `rig` installed.
async fn launches_and_restarts(rig: &Rig, args: &[&str], what: &str) {
    let st = rig.state();
    let tab = rig.start(&st).await;
    harness_returns(&st, &tab, what).await;
    let launched = rig.logged();
    restart(&st, &tab, "manual").await;
    harness_returns(&st, &tab, what).await;
    let screen = screen(&st, &tab);
    stop(&st, &tab);
    let ran: Vec<_> = rig
        .logged()
        .iter()
        .map(|l| (l["who"].clone(), l["args"].clone()))
        .collect();
    let once = (json!(ON_PATH), json!(args));
    assert_eq!(launched.len(), 1, "{what}, launched: {launched:?}\n{screen}");
    assert_eq!(
        ran,
        [once.clone(), once],
        "{what}, launched and then restarted\n{screen}"
    );
    // A script's helper runs the stand-in in the test's own folder. A harness that is a program is the installed file.
    for line in rig.logged() {
        let program = PathBuf::from(line["program"].as_str().unwrap());
        assert!(
            program == rig.exe || program.starts_with(&rig.installed),
            "{what}: {program:?}"
        );
    }
}

#[tokio::test]
async fn a_harness_in_powershell_starts_from_its_own_file() {
    // Bare, PowerShell would split `-m.x` and `-m=x-5.1`, and a script would lose `--`.
    let args = ["--name=x.y", "two words", "-m.x", "-m=x-5.1", "--", "last"];
    every_harness_starts(powershells(), &args).await;
}

#[tokio::test]
async fn a_harness_in_git_bash_starts_from_its_own_file() {
    every_harness_starts(git_bash(), &["--name=x.y", "two words", "last"]).await;
    for shell in git_bash() {
        // Two `%` round a variable's name: cmd reads the path of a batch file too.
        starts_its_own_file(&shell, "%OS%&^x", Installed::Cmd, &["two words", "last"]).await;
        starts_its_own_file(&shell, "A %OS% B", Installed::Cmd, &["two words", "last"]).await;
    }
}

/// Texts a batch file gets as they are written in PowerShell and in Git Bash, though cmd reads some of them for itself,
/// and Git Bash makes another path of some that hold a `/`, where nothing keeps them from that.
const ARRIVE: [&str; 40] = [
    "fix the bug",
    r"C:\a b&c",
    "x & y | z > w ^ v",
    "100% and 50% done",
    "%OS%",
    r"C:\src\a&b",
    r"C:\src\x(1)",
    r"C:\src\x)",
    "a&echo",
    "a|b",
    "a>b",
    "a<b",
    "a^b",
    "^",
    "/init",
    "/review the code & more",
    "/",
    "C:/a/b",
    "--p=/a:/b",
    r"\\server\share\x",
    r"a\\b",
    r"a\\",
    "a\\\\\"b\" c",
    "say %OS% twice",
    "%CD%",
    "50%",
    "say \"hi\" please",
    "a\"b\" c",
    "it's \u{2019} \u{201c}ok\u{201d}",
    "a!b !OS!",
    "a;b,c=d (e)",
    "tab\tx & y",
    r"a\",
    r"ends in\ a\",
    "c:\\x y\\\" z",
    "",
    "--name=x.y",
    "$HOME `x` {a} @b",
    "\u{e9} \u{1f600}",
    "last",
];

/// Texts only PowerShell gets to a batch file, each with the character that a quote of the text's own leaves outside
/// quotes in Git Bash.
const POWERSHELL_ONLY: [(&str, char); 7] = [
    ("say \"x & y\" now", '&'),
    ("x\" & echo \"y", '&'),
    ("x \"y | z", '|'),
    ("a \"<b>\" c", '<'),
    ("a \"b>\" c", '>'),
    ("a \"^\" b", '^'),
    ("fix \"foo()\" now", ')'),
];

/// Every text PowerShell gets to a batch file.
fn powershell_texts() -> Vec<&'static str> {
    ARRIVE
        .into_iter()
        .chain(POWERSHELL_ONLY.map(|(text, _)| text))
        .collect()
}

/// A batch file that starts its program at once, and one that does inside a block.
const BATCH: [Installed; 3] = [
    Installed::Cmd,
    Installed::Block { first: true },
    Installed::Block { first: false },
];

#[tokio::test]
async fn a_batch_file_in_powershell_gets_its_arguments_as_they_are_written() {
    every_batch_file_gets(powershells(), &powershell_texts()).await;
}

#[tokio::test]
async fn a_batch_file_in_git_bash_gets_its_arguments_as_they_are_written() {
    every_batch_file_gets(git_bash(), &ARRIVE).await;
}

async fn every_batch_file_gets(shells: Vec<Shell>, texts: &[&str]) {
    for shell in shells {
        for (folder, how) in BATCH
            .map(|how| (PLAIN, how))
            .into_iter()
            .chain([(FOLDERS[0], BATCH[0])])
        {
            // As Resume names Codex its folder.
            for dir in [r"C:\src\a&b", r"C:\src\x(1)"] {
                starts_its_own_file(&shell, folder, how, &["resume", "-C", dir, "ID"]).await;
            }
            starts_its_own_file(&shell, folder, how, texts).await;
        }
    }
}

#[tokio::test]
async fn a_batch_file_in_powershell_gets_a_first_prompt_as_it_is_written() {
    let texts = powershell_texts();
    for shell in powershells().into_iter().filter(|shell| shell.integration) {
        a_batch_file_gets_each_prompt(&shell, PLAIN, &texts).await;
    }
}

#[tokio::test]
async fn a_batch_file_in_git_bash_gets_a_first_prompt_as_it_is_written() {
    for shell in git_bash().into_iter().filter(|shell| shell.integration) {
        a_batch_file_gets_each_prompt(&shell, PLAIN, &ARRIVE).await;
        a_batch_file_gets_each_prompt(&shell, "A B", &ARRIVE[..5]).await;
    }
}

/// Where a text can't arrive, nothing starts and a sentence says what is in the way. It offers PowerShell only where
/// PowerShell does it.
#[tokio::test]
async fn a_text_that_cant_reach_a_batch_file_starts_nothing() {
    let refuses = async |shell: &Shell, prompt: &str, sentence: &str| {
        let rig = Rig::new(shell, PLAIN, Installed::Cmd, &[], None);
        let answer = rig.ask_to_start(&rig.state(), Some(prompt)).await;
        assert_eq!(
            answer,
            (StatusCode::BAD_REQUEST, json!(sentence)),
            "{prompt:?}, {shell:?}"
        );
        assert_eq!(rig.logged(), [json!(null); 0]);
    };
    for (name, shells) in [("PowerShell", powershells()), ("Git Bash", git_bash())] {
        for shell in shells {
            for prompt in ["two\nlines", "two\r\nlines & \"more\"", "a\rb"] {
                let sentence = format!("{name} can't pass a line break to a batch file (.cmd or .bat).");
                refuses(&shell, prompt, &sentence).await;
            }
        }
    }
    for shell in git_bash() {
        for (prompt, has) in POWERSHELL_ONLY {
            let sentence = format!(
                "Git Bash can't pass the \"{has}\" in the first prompt to a batch file (.cmd or .bat). Use PowerShell."
            );
            refuses(&shell, prompt, &sentence).await;
        }
    }
}

/// Windows PowerShell reads brackets in a path as a pattern, which another folder's name can match.
#[tokio::test]
async fn a_harness_in_a_folder_with_brackets_starts_from_its_own_file() {
    for shell in powershells().into_iter().chain(git_bash()) {
        for (folder, matched) in [("n[1]m", "n1m"), ("n[ab", "nab")] {
            for how in [Installed::Exe, Installed::Cmd, Installed::Npm] {
                let rig = Rig::new(&shell, folder, how, &[], None);
                rig.install_beside(&rig.installed.with_file_name(matched), how);
                // A program is named by its path where that is the harness's command.
                let whole = rig.installed.join(format!("{WORD}.exe")).display().to_string();
                rig.commanded(if how == Installed::Exe { &whole } else { WORD }, how, &["last"]);
                let what = format!("{how:?} in {folder:?}, {shell:?}");
                launches_and_restarts(&rig, &["last"], &what).await;
            }
        }
    }
}

/// An own agent's command can be a word with a folder, which is found below a folder of PATH.
#[tokio::test]
async fn a_word_with_a_folder_starts_the_file_found_on_path() {
    const BELOW: &str = "below";
    for shell in powershells().into_iter().chain(git_bash()).chain(command_prompts()) {
        for how in [Installed::Exe, Installed::Cmd, Installed::Npm] {
            let mut rig = Rig::new(&shell, &format!(r"on path\{BELOW}"), how, &[], None);
            let on_path = rig.installed.parent().unwrap().display().to_string();
            let (_, path) = rig.profile.env.iter_mut().find(|(name, _)| name == "PATH").unwrap();
            *path = format!("{on_path};{path}");
            rig.install_beside(&rig.work.join(BELOW), how);
            rig.commanded(&format!(r"{BELOW}\{WORD}"), how, &["last"]);
            launches_and_restarts(&rig, &["last"], &format!("{how:?}, {shell:?}")).await;
        }
    }
}

/// The harness, a batch file in `folder`, gets each text of `texts` as a first prompt.
async fn a_batch_file_gets_each_prompt(shell: &Shell, folder: &str, texts: &[&str]) {
    let mut wrong = Vec::new();
    // An empty prompt is no prompt.
    for prompt in texts.iter().filter(|text| !text.is_empty()) {
        let rig = Rig::new(shell, folder, Installed::Cmd, &[], None);
        let st = rig.state();
        let (status, body) = rig.ask_to_start(&st, Some(prompt)).await;
        if status == StatusCode::OK {
            let tab = body["tab_id"].as_str().unwrap().to_string();
            harness_returns(&st, &tab, prompt).await;
            stop(&st, &tab);
        }
        let got: Vec<Value> = rig.logged().iter().map(|line| line["args"].clone()).collect();
        if got != [json!([prompt])] {
            wrong.push(format!("{prompt:?}: {status} {body} {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{folder}, {shell:?}\n{}", wrong.join("\n"));
}

#[tokio::test]
async fn a_harness_in_command_prompt_starts_from_its_own_file() {
    // Command Prompt takes no argument that needs quoting.
    every_harness_starts(command_prompts(), &["--name=x.y", "last"]).await;
}

async fn every_harness_starts(shells: Vec<Shell>, args: &[&str]) {
    for shell in shells {
        for folder in [PLAIN].into_iter().chain(FOLDERS) {
            for how in [Installed::Exe, Installed::Cmd, Installed::Npm] {
                // A program's line keeps the word, and not every shell reads quotes on PATH.
                if how == Installed::Exe && folder.contains(';') && shell.family != ShellFamily::Cmd {
                    continue;
                }
                starts_its_own_file(&shell, folder, how, args).await;
            }
        }
    }
}

/// Each shell of `shells` without StackADE's shell integration, as a terminal StackADE didn't open.
fn plain(shells: Vec<Shell>) -> impl Iterator<Item = Shell> {
    shells.into_iter().filter(|shell| !shell.integration)
}

/// What the harness logged when it ran once from its own file with the arguments `args`: the helper on PATH ran, and had
/// `LOOKUP_VAR` only where the harness starts from a batch file (`preset` else).
fn ran_once(rig: &Rig, logged: &[Value], how: Installed, args: &[&str], preset: Option<&str>, what: &str) {
    let batch = how == Installed::Cmd || (how == Installed::Npm && rig.profile.family == ShellFamily::Cmd);
    let lookup = if batch { Some("1") } else { preset };
    let ran: Vec<_> = logged.iter().map(|l| [&l["who"], &l["args"], &l["lookup"]]).collect();
    assert_eq!(ran, [[&json!(ON_PATH), &json!(args), &json!(lookup)]], "{what}");
    let program = PathBuf::from(logged[0]["program"].as_str().unwrap());
    assert!(
        program == rig.exe || program.starts_with(&rig.installed),
        "{what}: {program:?}"
    );
}

/// The harness started in the folder of the terminal the line is for.
fn starts_in_the_terminals_folder(rig: &Rig, logged: &[Value], what: &str) {
    let started_in = |line: &Value| std::fs::canonicalize(line["folder"].as_str().unwrap()).unwrap();
    let work = std::fs::canonicalize(&rig.work).unwrap();
    assert!(logged.iter().all(|line| started_in(line) == work), "{what}: {logged:?}");
}

/// Every way a harness is installed, in folders a shell of `family` finds it in by its word.
fn installed_in(family: ShellFamily) -> Vec<(&'static str, Installed)> {
    [PLAIN]
        .into_iter()
        .chain(FOLDERS)
        .flat_map(|folder| [Installed::Exe, Installed::Cmd, Installed::Npm].map(|how| (folder, how)))
        // A program's line keeps the word, and not every shell reads quotes on PATH.
        .filter(|(folder, how)| *how != Installed::Exe || !folder.contains(';') || family == ShellFamily::Cmd)
        .collect()
}

/// The copied line starts the harness from its own file with its own arguments, typed at the prompt of a terminal in
/// another folder, and that terminal keeps `LOOKUP_VAR` as it was.
async fn a_copied_line_starts_the_harness(shells: Vec<Shell>, args: &[&str]) {
    for shell in plain(shells) {
        for (folder, how) in installed_in(shell.family) {
            for preset in [None, Some("kept")] {
                if preset.is_some() && folder != PLAIN {
                    continue;
                }
                let rig = Rig::new(&shell, folder, how, &[], preset);
                rig.continues(WORD, how, args);
                let line = rig.copied().await;
                let what = format!("{how:?} in {folder:?}, {preset:?}, {shell:?}\n{line}");
                let (logged, own) = rig.paste(&line, &what).await;
                starts_in_the_terminals_folder(&rig, &logged, &what);
                ran_once(&rig, &logged, how, args, preset, &what);
                assert_eq!(own, json!(preset), "{what}: the shell's own");
            }
        }
    }
}

#[tokio::test]
async fn a_line_copied_for_powershell_starts_the_harness_from_its_own_file() {
    let args = ["--name=x.y", "two words", "-m.x", r"C:\src\a&b", "last"];
    a_copied_line_starts_the_harness(powershells(), &args).await;
}

#[tokio::test]
async fn a_line_copied_for_git_bash_starts_the_harness_from_its_own_file() {
    let args = ["--name=x.y", "two words", "a!b", r"C:\src\a&b", "last"];
    a_copied_line_starts_the_harness(git_bash(), &args).await;
}

#[tokio::test]
async fn a_line_copied_for_command_prompt_starts_the_harness_from_its_own_file() {
    a_copied_line_starts_the_harness(command_prompts(), &["--name=x.y", "last"]).await;
}

/// A line copied for Command Prompt starts the harness from a batch file as at a prompt, whatever the batch file did
/// before it, or it is for a prompt only and starts nothing there.
#[tokio::test]
async fn a_line_copied_for_command_prompt_starts_the_harness_or_nothing_from_a_batch_file() {
    const ARGS: [&str; 2] = ["--name=x.y", "last"];
    const FOLDERS: [&str; 9] = [
        PLAIN,
        "A B",
        "a&b",
        "A & B",
        "A & tool B",
        "A 5% & tool B",
        "100%&co",
        "a&b!c",
        "a!b",
    ];
    let shell = plain(command_prompts()).next().unwrap();
    for how in [Installed::Exe, Installed::Cmd] {
        for (folder, work) in FOLDERS
            .iter()
            .flat_map(|folder| ["work", "c & d", "50% off", "%OS%", "5% & tool x"].map(|work| (*folder, work)))
        {
            let mut rig = Rig::new(&shell, folder, how, &[], None);
            rig.in_folder(work);
            rig.install_beside_parts(how);
            rig.continues(WORD, how, &ARGS);
            let line = rig.copied().await;
            let what = format!("{how:?} in {folder:?} for {work:?}\n{line}");
            let harness_reads_otherwise = folder.contains(['%', '!']);
            let for_a_prompt = match how {
                Installed::Exe => {
                    harness_reads_otherwise || (work.contains('%') && folder.contains(' ') && folder.contains('&'))
                }
                _ => harness_reads_otherwise || work.contains('%'),
            };
            // From a batch file a program's line finds no such folder, or goes to another: a known limit of ADR 0001.
            let other_folder = how == Installed::Exe && work.contains('%');
            let mut befores = vec!["", "shift", "setlocal enabledelayedexpansion"];
            if for_a_prompt {
                // Without extensions no line changes the folder.
                befores.push("setlocal disableextensions");
            }
            for before in befores {
                let what = format!("from a batch file, after {before:?}, {what}");
                let logged = rig.run_from_a_batch_file(before, &line, &rig.work);
                if for_a_prompt {
                    assert_eq!(logged, [json!(null); 0], "{what}");
                } else if !(other_folder && logged.is_empty()) {
                    ran_once(&rig, &logged, how, &ARGS, None, &what);
                }
            }
            if for_a_prompt && (folder.contains('&') || work == "work") {
                let (logged, _) = rig.paste(&line, &what).await;
                ran_once(&rig, &logged, how, &ARGS, None, &what);
            }
        }
    }
}

/// A harness whose path has more than one `!` starts nothing in Command Prompt, whether it has delayed expansion on or not:
/// copied, opened outside, launched or restarted, a sentence says why.
#[tokio::test]
async fn a_path_with_more_than_one_exclamation_mark_starts_nothing_in_command_prompt() {
    const SENTENCE: &str = "Command Prompt can't start a program whose path has more than one !. Use PowerShell.";
    const NAME: &str = "STACKADE_TEST_NAME";
    let refused = || (StatusCode::BAD_REQUEST, json!(SENTENCE));
    for options in [&["/d", "/v:on"][..], &["/d"]] {
        let shell = Shell {
            id: "cmd",
            command: [&["cmd.exe"], options].concat().into_iter().map(String::from).collect(),
            family: ShellFamily::Cmd,
            integration: false,
        };
        for folder in [format!("a!{NAME}!&b"), format!("a!{NAME}!b")] {
            for how in [Installed::Exe, Installed::Cmd] {
                let what = format!("{how:?} in {folder:?}, {options:?}");
                let mut rig = Rig::new(&shell, &folder, how, &[], None);
                rig.profile.env.push((NAME.into(), "near".into()));
                let near = rig
                    .installed
                    .with_file_name(folder.replace(&format!("!{NAME}!"), "near"));
                rig.install_beside(&near, how);
                rig.continues(WORD, how, &["last"]);
                let open = format!("/v1/sessions/{STOPPED}/open-outside");
                let opened = send(&rig.state_with_a_stopped_tab(), "POST", &open, None).await;
                let ran: Vec<_> = rig.logged().iter().map(|line| line["program"].clone()).collect();
                assert_eq!((opened, ran), (refused(), vec![]), "opened, {what}");
                let copied = (StatusCode::CONFLICT, json!({"reason": SENTENCE}));
                assert_eq!(rig.copies().await, copied, "copied, {what}");

                rig.commanded(WORD, how, &[]);
                assert_eq!(
                    rig.ask_to_start(&rig.state(), None).await,
                    refused(),
                    "launched, {what}"
                );
                assert_eq!(rig.logged(), [json!(null); 0], "{what}");

                // Launched from another folder of PATH first, whose file is then gone.
                let ending = if how == Installed::Exe { "exe" } else { "cmd" };
                let first = rig.work.with_file_name("tools").join(format!("{WORD}.{ending}"));
                std::fs::copy(rig.installed.join(first.file_name().unwrap()), &first).unwrap();
                let st = rig.state();
                let tab = rig.start(&st).await;
                harness_returns(&st, &tab, &what).await;
                std::fs::remove_file(&first).unwrap();
                rig.forget();
                let path = format!("/v1/sessions/{tab}/restart");
                let size = json!({"cols": 200, "rows": 40, "mode": "manual"});
                let restarted = send(&st, "POST", &path, Some(size)).await;
                stop(&st, &tab);
                assert_eq!(restarted, refused(), "restarted, {what}");
                assert_eq!(rig.logged(), [json!(null); 0], "{what}");
            }
        }
    }
}

/// With cmd's delayed expansion on, a harness starts from its own file too: launched, restarted, by a copied line and
/// opened outside.
#[tokio::test]
async fn a_harness_starts_from_its_own_file_in_a_command_prompt_with_options() {
    const ARGS: [&str; 2] = ["--name=x.y", "last"];
    let shell = Shell {
        id: "cmd",
        command: ["cmd.exe", "/d", "/v:on"].map(String::from).to_vec(),
        family: ShellFamily::Cmd,
        integration: false,
    };
    for folder in [PLAIN, "a!b", "a&b!c", "a!b&c", "a(b),c=d;e!f", "A & B!"] {
        for how in [Installed::Exe, Installed::Cmd] {
            let what = format!("{how:?} in {folder:?}");
            let rig = Rig::new(&shell, folder, how, &ARGS, None);
            rig.install_beside_parts(how);
            launches_and_restarts(&rig, &ARGS, &what).await;
            rig.continues(WORD, how, &ARGS);
            let line = rig.copied().await;
            let what = format!("{what}\n{line}");
            let (logged, _) = rig.paste(&line, &what).await;
            ran_once(&rig, &logged, how, &ARGS, None, &what);
            ran_once(
                &rig,
                &rig.opens(&what).await,
                how,
                &ARGS,
                None,
                &format!("opened, {what}"),
            );
        }
    }
}

/// The line copied for one PowerShell starts the same file in the other, though only Windows PowerShell reads brackets in
/// a path as a pattern.
#[tokio::test]
async fn a_line_copied_for_either_powershell_starts_the_same_file_in_both() {
    let shells: Vec<Shell> = plain(powershells()).collect();
    for shell in &shells {
        for how in [Installed::Cmd, Installed::Npm] {
            for (folder, matched) in [("n[1]m", "n1m"), ("n[ab", "nab")] {
                let mut rig = Rig::new(shell, folder, how, &[], None);
                rig.install_beside(&rig.installed.with_file_name(matched), how);
                rig.continues(WORD, how, &["last"]);
                let line = rig.copied().await;
                for pasted_in in &shells {
                    rig.profile.command = pasted_in.command.clone();
                    let what = format!("{how:?} in {folder:?}, for {shell:?} in {pasted_in:?}\n{line}");
                    let (logged, _) = rig.paste(&line, &what).await;
                    ran_once(&rig, &logged, how, &["last"], None, &what);
                }
            }
        }
    }
}

/// An own agent's command can be a word with a folder, found below a folder of PATH: the copied line names its file. With
/// no such file there is no line.
#[tokio::test]
async fn a_line_copied_for_a_word_with_a_folder_starts_the_file_found_on_path() {
    const BELOW: &str = "below";
    let word = format!(r"{BELOW}\{WORD}");
    for shell in plain(powershells()).chain(plain(git_bash())) {
        for how in [Installed::Exe, Installed::Cmd, Installed::Npm] {
            let mut rig = Rig::new(&shell, &format!(r"on path\{BELOW}"), how, &[], None);
            let on_path = rig.installed.parent().unwrap().display().to_string();
            let (_, path) = rig.profile.env.iter_mut().find(|(name, _)| name == "PATH").unwrap();
            *path = format!("{on_path};{path}");
            rig.install_beside(&rig.work.join(BELOW), how);
            rig.continues(&word, how, &["last"]);
            let line = rig.copied().await;
            let what = format!("{how:?}, {shell:?}\n{line}");
            let (logged, _) = rig.paste(&line, &what).await;
            ran_once(&rig, &logged, how, &["last"], None, &what);
        }
        let rig = Rig::new(&shell, PLAIN, Installed::Cmd, &[], None);
        rig.install_beside(&rig.work.join(BELOW), Installed::Cmd);
        rig.continues(&word, Installed::Cmd, &["last"]);
        let sentence = format!(
            "StackADE found no file for \"{word}\" that it can start by its full path. Give the agent's command as a \
             program name on PATH, or a full path."
        );
        assert_eq!(rig.copies().await, (StatusCode::CONFLICT, json!({"reason": sentence})));
    }
}

/// "Open in system terminal" starts the harness from its own file in the terminal's folder, with its own arguments, and
/// the shell it leaves behind has `LOOKUP_VAR` as it was.
async fn a_terminal_opened_outside_starts_the_harness(shells: Vec<Shell>, args: &[&str]) {
    for shell in shells {
        for (folder, how) in installed_in(shell.family) {
            for preset in [None, Some("kept")] {
                if preset.is_some() && folder != PLAIN {
                    continue;
                }
                let mut rig = Rig::new(&shell, folder, how, &[], preset);
                rig.continues(WORD, how, args);
                rig.profile.env.push((THEN.into(), rig.after()));
                let what = format!("{how:?} in {folder:?}, {preset:?}, {shell:?}");
                let mut logged = rig.opens(&what).await;
                let own = logged.pop().unwrap();
                assert_eq!(own["who"], AFTER, "{what}: {own}");
                assert_eq!(own["lookup"], json!(preset), "{what}: the shell's own");
                starts_in_the_terminals_folder(&rig, &logged, &what);
                ran_once(&rig, &logged, how, args, preset, &what);
            }
        }
    }
}

#[tokio::test]
async fn a_powershell_opened_outside_starts_the_harness_from_its_own_file() {
    let args = ["--name=x.y", "two words", "-m.x", r"C:\src\a&b", "last"];
    a_terminal_opened_outside_starts_the_harness(powershells(), &args).await;
}

#[tokio::test]
async fn a_git_bash_opened_outside_starts_the_harness_from_its_own_file() {
    let args = ["--name=x.y", "two words", "a!b", r"C:\src\a&b", "last"];
    a_terminal_opened_outside_starts_the_harness(git_bash(), &args).await;
}

#[tokio::test]
async fn a_command_prompt_opened_outside_starts_the_harness_from_its_own_file() {
    a_terminal_opened_outside_starts_the_harness(command_prompts(), &["--name=x.y", "last"]).await;
}

/// Where Git Bash can't give a batch file a text as it is written, nothing is copied or opened, and the sentence a launch
/// has says why.
#[tokio::test]
async fn a_text_that_cant_reach_a_batch_file_is_neither_copied_nor_opened() {
    for shell in git_bash() {
        let rig = Rig::new(&shell, PLAIN, Installed::Cmd, &[], None);
        for (text, has) in POWERSHELL_ONLY {
            rig.continues(WORD, Installed::Cmd, &[text]);
            let sentence = format!(
                "Git Bash can't pass the \"{has}\" in \"{text}\" to a batch file (.cmd or .bat). Use PowerShell."
            );
            assert_eq!(rig.copies().await, (StatusCode::CONFLICT, json!({"reason": sentence})));
            let path = format!("/v1/sessions/{STOPPED}/open-outside");
            let opened = send(&rig.state_with_a_stopped_tab(), "POST", &path, None).await;
            assert_eq!(opened, (StatusCode::BAD_REQUEST, json!(sentence)));
        }
        assert_eq!(rig.logged(), [json!(null); 0]);
    }
}

/// A copied line whose harness Ctrl+C stops leaves the shell it was pasted into with its own `LOOKUP_VAR`. A harness that is
/// a batch file is the one whose line sets it.
async fn ctrl_c_leaves_the_shell_as_it_was(shells: Vec<Shell>) {
    common::allow_ctrl_c_in_children();
    for shell in plain(shells) {
        for preset in [None, Some("kept")] {
            let rig = Rig::new(&shell, PLAIN, Installed::Cmd, &[], preset);
            rig.continues(WORD, Installed::Cmd, &["stay"]);
            let line = rig.copied().await;
            let what = format!("{preset:?}, {shell:?}\n{line}");
            let st = rig.state();
            let tab = rig.type_line(&st, &line, &what).await;
            let session = st.session(&tab).unwrap();
            // Git Bash's own program starts the shell itself, one more `bash`.
            let nothing_runs = || {
                let chain = session.foreground_chain();
                chain.is_some_and(|chain| chain.iter().all(|program| program == "bash"))
            };
            assert!(!nothing_runs(), "{what}: the harness stays");
            let left = interrupt(&st, &tab, &what, nothing_runs).await;
            assert!(left, "{what}: the shell after Ctrl+C\n{}", screen(&st, &tab));
            let own = lookup_of_the_shell(&rig, &st, &tab, &what).await;
            stop(&st, &tab);
            assert_eq!(own, json!(preset), "{what}: the shell's own");
            ran_once(&rig, &rig.logged()[..1], Installed::Cmd, &["stay"], preset, &what);
        }
    }
}

#[tokio::test]
async fn ctrl_c_in_a_line_copied_for_powershell_leaves_the_shell_as_it_was() {
    ctrl_c_leaves_the_shell_as_it_was(powershells()).await;
}

#[tokio::test]
async fn ctrl_c_in_a_line_copied_for_git_bash_leaves_the_shell_as_it_was() {
    ctrl_c_leaves_the_shell_as_it_was(git_bash()).await;
}

#[tokio::test]
async fn ctrl_c_in_a_line_copied_for_command_prompt_leaves_the_shell_as_it_was() {
    ctrl_c_leaves_the_shell_as_it_was(command_prompts()).await;
}
