//! Real shells started through Marshell's integration scripts. Each test is skipped (with a
//! printed note) when its shell is not on this machine.

mod common;

use marshell_core::profiles::detect::{command_on_path, git_bash_path};
use marshell_core::pty::{Mark, Pull, Session, SpawnNonce, SpawnSpec};
use marshell_core::shell;
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(20);

fn profile(command: &str, family: ShellFamily) -> Profile {
    Profile {
        id: "test".into(),
        name: "Test".into(),
        command: vec![command.into()],
        family,
        cwd: None,
        env: vec![],
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

/// A shell running through its integration script, with the marks it has printed so far.
struct Shell {
    session: Arc<Session>,
    marks: Arc<Mutex<Vec<Mark>>>,
    output: Vec<u8>,
    cursor: u64,
    /// How many marks the test has already matched.
    seen: usize,
    /// The nonce this start's script attests the shell's marks with (none for cmd). The session's scanner is built
    /// with it, as Marshell's is, so every mark a test sees from a scripted shell is an attested one.
    nonce: Option<String>,
    _home: tempfile::TempDir,
}

impl Shell {
    /// `setup` writes rc files into the temp home before the shell starts.
    fn start(profile: Profile, setup: impl FnOnce(&Path)) -> Shell {
        Shell::start_with(profile, setup, |_, _| {})
    }

    /// Like `start`, and `tweak` may change the integrated argv (given the temp home) before the shell starts.
    fn start_with(profile: Profile, setup: impl FnOnce(&Path), tweak: impl FnOnce(&mut Vec<String>, &Path)) -> Shell {
        common::tie_children_to_test();
        let home = tempfile::tempdir().unwrap();
        setup(home.path());
        let dir = shell::install(&home.path().join(".marshell")).unwrap();
        let mut applied = shell::integrate(&profile, &dir, &|k| std::env::var(k).ok()).unwrap();
        tweak(&mut applied.argv, home.path());
        let home_str = home.path().to_string_lossy().into_owned();
        // The temp home first, so the runner's own rc files don't load; integration env after.
        let mut env = vec![
            ("HOME".to_string(), home_str.clone()),
            ("USERPROFILE".to_string(), home_str.clone()),
            ("ZDOTDIR".to_string(), home_str),
        ];
        // The profile's own variables, then the integration's, as Marshell sets them.
        env.extend(profile.env.iter().cloned());
        env.extend(applied.env);
        // Last, as Marshell sets it; a WSL tab's `WSLENV` entry goes on at the spawn.
        let spawn_nonce = applied.nonce.map(|nonce| {
            env.extend(nonce.env);
            SpawnNonce {
                value: nonce.value,
                wslenv: nonce.wslenv,
            }
        });
        let nonce = spawn_nonce.as_ref().map(|nonce| nonce.value.clone());
        let marks = Arc::new(Mutex::new(Vec::new()));
        let sink = marks.clone();
        let spec = SpawnSpec {
            argv: applied.argv,
            cwd: Some(home.path().to_path_buf()),
            env,
            env_remove: vec![],
            env_strip: None,
            cols: 100,
            rows: 30,
            on_exit: None,
            on_mark: Some(Box::new(move |m| sink.lock().unwrap().push(m))),
            record: None,
            classify: None,
            initial_command: None,
            nonce: spawn_nonce,
        };
        let session = Session::spawn("t".into(), spec).unwrap();
        session.attach();
        session.resume(0);
        Shell {
            session,
            marks,
            output: Vec::new(),
            cursor: 0,
            seen: 0,
            nonce,
            _home: home,
        }
    }

    fn read_some(&mut self) {
        match self.session.pull(self.cursor, 64 * 1024) {
            Pull::Data { seq, bytes } => {
                self.cursor = seq + bytes.len() as u64;
                self.answer_cursor_queries(&bytes);
                self.output.extend(bytes);
                self.session.ack(self.cursor);
            }
            Pull::Reset { seq, screen } => {
                self.cursor = seq;
                self.output.extend(screen);
                self.session.ack(self.cursor);
            }
            Pull::Exit(code) => panic!("the shell exited ({code}): {}", self.text()),
            Pull::Idle => std::thread::sleep(Duration::from_millis(10)),
        }
    }

    /// PSReadLine asks where the cursor is (`ESC[6n`) and waits for the answer. A terminal (xterm.js in the app,
    /// ConPTY on Windows) replies; off Windows nothing else does here, so the test replies. A query split across two
    /// reads goes unanswered, and PSReadLine asks again.
    fn answer_cursor_queries(&self, bytes: &[u8]) {
        if cfg!(windows) {
            return;
        }
        for _ in bytes.windows(4).filter(|w| *w == b"\x1b[6n") {
            self.session.write_input(b"\x1b[1;1R".to_vec());
        }
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.output).into_owned()
    }

    /// Waits for the next mark after the ones already seen that equals `want`.
    fn expect(&mut self, want: Mark) {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            {
                let marks = self.marks.lock().unwrap();
                if let Some(i) = marks[self.seen..].iter().position(|m| *m == want) {
                    self.seen += i + 1;
                    return;
                }
            }
            assert!(
                Instant::now() < deadline,
                "no {want:?} after {:?}\noutput: {}",
                &self.marks.lock().unwrap()[..self.seen],
                self.text()
            );
            self.read_some();
        }
    }

    /// Waits for the next end mark after the ones already seen, whatever its code, and returns the code. Unlike
    /// `expect`, it never steps over an end mark with the wrong code.
    fn next_finished(&mut self) -> Option<i32> {
        let deadline = Instant::now() + TIMEOUT;
        loop {
            {
                let marks = self.marks.lock().unwrap();
                if let Some(i) = marks[self.seen..].iter().position(|m| matches!(m, Mark::Finished(_))) {
                    let Mark::Finished(code) = marks[self.seen + i] else {
                        unreachable!()
                    };
                    self.seen += i + 1;
                    return code;
                }
            }
            assert!(
                Instant::now() < deadline,
                "no end mark after {:?}\noutput: {}",
                &self.marks.lock().unwrap()[..self.seen],
                self.text()
            );
            self.read_some();
        }
    }

    /// Whether an end mark comes after the ones already seen within `wait`. Sees nothing past it.
    fn end_mark_within(&mut self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        loop {
            if self.marks.lock().unwrap()[self.seen..]
                .iter()
                .any(|m| matches!(m, Mark::Finished(_)))
            {
                return true;
            }
            if Instant::now() >= deadline {
                return false;
            }
            self.read_some();
        }
    }

    fn expect_text(&mut self, want: &str) {
        let deadline = Instant::now() + TIMEOUT;
        while !self.text().contains(want) {
            assert!(Instant::now() < deadline, "no {want:?} in output: {}", self.text());
            self.read_some();
        }
    }

    fn type_line(&mut self, line: &str) {
        if cfg!(windows) {
            self.session.write_input(line.as_bytes().to_vec());
            return;
        }
        // Off Windows, PSReadLine reads keys while it waits for a cursor reply, and can drop the Enter. So type once
        // the shell is quiet, and press Enter on its own.
        let (text, enter) = match line.strip_suffix('\r') {
            Some(text) => (text, true),
            None => (line, false),
        };
        self.settle();
        self.session.write_input(text.as_bytes().to_vec());
        if enter {
            self.settle();
            self.session.write_input(b"\r".to_vec());
        }
    }

    /// Reads until the shell has printed nothing for a moment.
    fn settle(&mut self) {
        let quiet = Duration::from_millis(300);
        let deadline = Instant::now() + TIMEOUT;
        let mut len = self.output.len();
        let mut since = Instant::now();
        while since.elapsed() < quiet && Instant::now() < deadline {
            self.read_some();
            if self.output.len() != len {
                len = self.output.len();
                since = Instant::now();
            }
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        self.session.force_kill();
    }
}

fn skipped(name: &str) {
    println!("skipped: {name} not found");
}

/// Git Bash on Windows, `bash` elsewhere.
fn bash() -> Option<String> {
    if cfg!(windows) {
        let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)"]
            .iter()
            .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
            .collect();
        git_bash_path(&roots).map(|p| p.to_string_lossy().into_owned())
    } else {
        command_on_path("bash").then(|| "bash".to_string())
    }
}

fn exit_code_cycle(mut sh: Shell, command: &str, code: i32) {
    sh.expect(Mark::PromptStart);
    sh.type_line(command);
    sh.expect(Mark::Executed);
    sh.expect(Mark::Finished(Some(code)));
    sh.expect(Mark::PromptStart);
}

#[test]
fn pwsh_reports_prompt_running_and_exit() {
    let mut names = vec!["pwsh"];
    if cfg!(windows) {
        names.push("powershell");
    }
    for name in names {
        if !command_on_path(name) {
            skipped(name);
            continue;
        }
        let sh = Shell::start(profile(name, ShellFamily::PowerShell), |_| {});
        let command = if cfg!(windows) {
            "cmd /c exit 3\r"
        } else {
            "sh -c 'exit 3'\r"
        };
        exit_code_cycle(sh, command, 3);
    }
}

/// The PowerShells on this machine.
fn powershells() -> Vec<&'static str> {
    let mut names = vec!["pwsh"];
    if cfg!(windows) {
        names.push("powershell");
    }
    names
        .into_iter()
        .filter(|n| command_on_path(n) || (skipped(n), false).1)
        .collect()
}

/// PowerShell's profile lives in the Documents folder, which a temp HOME does not move. So the test skips the real
/// profile and loads `profile.ps1` from the temp home the way PowerShell would: before Marshell's script.
fn pwsh_with_profile(name: &str, body: &str) -> Shell {
    let body = body.to_string();
    Shell::start_with(
        profile(name, ShellFamily::PowerShell),
        |home| std::fs::write(home.join("profile.ps1"), body).unwrap(),
        |argv, home| {
            argv.insert(1, "-NoProfile".into());
            let load = argv.pop().unwrap();
            let path = home.join("profile.ps1").to_string_lossy().replace('\'', "''");
            // As a scriptblock, like Marshell's own script: a Restricted ExecutionPolicy blocks only script files.
            argv.push(format!(
                ". ([scriptblock]::Create([IO.File]::ReadAllText('{path}'))); {load}"
            ));
        },
    )
}

fn exit_3() -> &'static str {
    if cfg!(windows) {
        "cmd /c exit 3\r"
    } else {
        "sh -c 'exit 3'\r"
    }
}

/// The body of the first `OSC 633;E` in the terminal output: the command line as the shell escaped it, without the
/// `;<nonce>` that ends it (an escaped line holds no `;`).
fn command_line_body<'a>(text: &'a str, nonce: &str) -> Option<&'a str> {
    const START: &str = "\x1b]633;E;";
    let rest = &text[text.find(START)? + START.len()..];
    let body = &rest[..rest.find("\x1b\\")?];
    body.strip_suffix(nonce)?.strip_suffix(';')
}

#[test]
fn pwsh_reports_only_the_first_line_of_a_long_command_capped_at_200_chars() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        // An open quote makes PSReadLine take Enter as a new line, so the command has two lines.
        sh.type_line(&format!("\"{}\r", "a".repeat(300)));
        sh.type_line("second line\"\r");
        sh.expect(Mark::Executed);
        sh.settle();
        let text = sh.text();
        let body = command_line_body(&text, &nonce_of(&sh)).unwrap_or_else(|| panic!("{name}: no 633;E in {text}"));
        assert!(body.starts_with("\"aaa"), "{name}: {body}");
        assert!(body.chars().count() <= 200, "{name}: {} chars", body.chars().count());
        assert!(!body.contains("second"), "{name}: the second line leaked: {body}");
    }
}

#[test]
fn pwsh_strict_mode_profile_still_marks() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "Set-StrictMode -Version Latest\n");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        sh.expect(Mark::Executed);
        sh.expect(Mark::Finished(Some(3)));
        sh.expect(Mark::PromptStart);
        assert!(!sh.text().contains("cannot be retrieved"), "{name}: {}", sh.text());
    }
}

#[test]
fn pwsh_user_prompt_still_sees_a_failure() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "function prompt { \"ok=$($global:?)> \" }\n");
        sh.expect(Mark::PromptStart);
        sh.type_line("Get-Item ./no-such-marshell-file\r");
        sh.expect(Mark::Finished(Some(1)));
        sh.expect_text("ok=False");
    }
}

#[test]
fn pwsh_failed_cmdlet_after_native_exit_reports_1() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        sh.expect(Mark::Finished(Some(3)));
        sh.type_line("Get-Item ./no-such-marshell-file\r");
        sh.expect(Mark::Finished(Some(1)));
    }
}

/// #459: a cmdlet that fails under `-ErrorAction Ignore` records no error, and `$LASTEXITCODE` still holds the earlier
/// native command's code. The cmdlet's own failure is 1, never that code.
#[test]
fn pwsh_ignored_cmdlet_error_after_native_exit_reports_1() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        assert_eq!(sh.next_finished(), Some(3), "{name}");
        sh.expect(Mark::PromptStart);
        sh.type_line("Get-Item ./no-such-marshell-file -ErrorAction Ignore\r");
        sh.expect(Mark::Executed);
        assert_eq!(sh.next_finished(), Some(1), "{name}: {}", sh.text());
    }
}

/// #459: a cmdlet stopped by Ctrl+C records no error either. Its end is 1, never the earlier native code.
#[test]
fn pwsh_cmdlet_stopped_by_ctrl_c_after_native_exit_reports_1() {
    common::allow_ctrl_c_in_children();
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        assert_eq!(sh.next_finished(), Some(3), "{name}");
        sh.expect(Mark::PromptStart);
        // Longer than the test's timeout, so only the Ctrl+C can end it in time.
        sh.type_line("Start-Sleep 60\r");
        sh.expect(Mark::Executed);
        // As a person would: once it has started, and again if the first one came too soon to reach it.
        for _ in 0..3 {
            sh.settle();
            sh.session.write_input(b"\x03".to_vec());
            if sh.end_mark_within(Duration::from_secs(3)) {
                break;
            }
        }
        assert_eq!(sh.next_finished(), Some(1), "{name}: {}", sh.text());
    }
}

/// #459: the same native code twice in a row leaves `$LASTEXITCODE` at the same value, and the second run still
/// reports it: what counts is that a native command ran, not that the value changed.
#[test]
fn pwsh_same_native_exit_twice_reports_it_both_times() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        assert_eq!(sh.next_finished(), Some(3), "{name}");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        sh.expect(Mark::Executed);
        assert_eq!(sh.next_finished(), Some(3), "{name}: {}", sh.text());
    }
}

/// #459: the person's own prompt still sees the real `$LASTEXITCODE` and `$?` after Marshell reports a cmdlet's
/// failure, at the next prompt too. Like starship or oh-my-posh, the prompt reads them first and then runs a native
/// command of its own, which Marshell undoes. Each prompt names the history id of the command before it, so the
/// assertion is about the prompt after the ignored error, never the one after `exit 3`. `$?` is read first, as any
/// statement (the `Get-History` too) resets it, and the names are braced because `$code:ok` reads as a drive's variable.
#[test]
fn pwsh_user_prompt_sees_the_real_exit_code_after_a_reported_cmdlet_failure() {
    let native = if cfg!(windows) {
        "cmd /c exit 0"
    } else {
        "sh -c 'exit 0'"
    };
    let body = format!(
        "function prompt {{ $ok = $global:?; $code = $LASTEXITCODE; \
         $t = \"h$((Get-History -Count 1).Id):code=${{code}}:ok=${{ok}}> \"; $null = {native}; $t }}\n"
    );
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, &body);
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        assert_eq!(sh.next_finished(), Some(3), "{name}");
        sh.expect(Mark::PromptStart);
        sh.type_line("Get-Item ./no-such-marshell-file -ErrorAction Ignore\r");
        assert_eq!(sh.next_finished(), Some(1), "{name}: {}", sh.text());
        // History id 1 is the line that loads Marshell's script, 2 is `exit 3`, and 3 is the ignored error.
        sh.expect_text("h3:code=3:ok=False");
    }
}

/// Windows PowerShell 5.1 sets `$?` to false when a native command's stderr is redirected with `2>&1` and it writes
/// there, even when it exits 0 (`$LASTEXITCODE` 0), so the prompt reports 1 for a command that succeeded. PowerShell 7
/// reports 0. Seen on 5.1.26100.10068 with this script and with the one before #459.
#[test]
#[ignore = "#459: known, unfixed; the owner decides whether Windows PowerShell 5.1 should report 0 here"]
fn pwsh_native_success_with_redirected_stderr_reports_0() {
    if !cfg!(windows) {
        return;
    }
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line("cmd /c \"echo x 1>&2 & exit 0\" 2>&1\r");
        assert_eq!(sh.next_finished(), Some(0), "{name}: {}", sh.text());
    }
}

/// #459: without PSReadLine the wrapper that snapshots `$LASTEXITCODE` before a command never runs (and no C mark
/// comes), so the prompt's own snapshot keeps an ignored cmdlet error after a native exit at 1, never the stale code.
#[test]
fn pwsh_without_psreadline_reports_no_stale_exit_code() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "Remove-Module PSReadLine\n");
        sh.expect(Mark::PromptStart);
        sh.type_line("\"rl=$(Test-Path Function:\\PSConsoleHostReadLine)\"\r");
        assert_eq!(sh.next_finished(), Some(0), "{name}: {}", sh.text());
        sh.expect_text("rl=False");
        sh.expect(Mark::PromptStart);
        sh.type_line(exit_3());
        assert_eq!(sh.next_finished(), Some(3), "{name}: {}", sh.text());
        sh.expect(Mark::PromptStart);
        sh.type_line("Get-Item ./no-such-marshell-file -ErrorAction Ignore\r");
        assert_eq!(sh.next_finished(), Some(1), "{name}: {}", sh.text());
    }
}

#[test]
fn pwsh_reports_its_folder_after_cd() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        std::fs::create_dir(sh._home.path().join("sub")).unwrap();
        sh.expect(Mark::PromptStart);
        sh.type_line("cd sub\r");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let cwd = sh.session.current_cwd();
            if cwd.as_deref().is_some_and(|p| p.ends_with("sub")) {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "{name}: folder is {cwd:?}\noutput: {}",
                sh.text()
            );
            sh.read_some();
        }
    }
}

/// Folder names a report must bring back exactly: a space, a literal `%20`, a `;` and Unicode.
const ODD_NAMES: [&str; 4] = ["a b", "100%20", "x;y", "é日本"];

/// Reads until the folder the session reports passes `ok`, and returns it.
fn wait_for_cwd(sh: &mut Shell, what: &str, ok: impl Fn(&str) -> bool) -> String {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let cwd = sh.session.current_cwd().map(|p| p.to_string_lossy().into_owned());
        if let Some(cwd) = cwd.filter(|c| ok(c)) {
            return cwd;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: folder is {:?}\noutput: {}",
            sh.session.current_cwd(),
            sh.text()
        );
        sh.read_some();
    }
}

/// A PowerShell expression for `text`, built from char codes, so typing it doesn't depend on the console's code page.
fn pwsh_literal(text: &str) -> String {
    let codes: Vec<String> = text.encode_utf16().map(|unit| unit.to_string()).collect();
    format!("(-join [char[]]({}))", codes.join(","))
}

#[test]
fn pwsh_reports_odd_folder_names_exactly_with_osc_7() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        let home = sh._home.path().to_path_buf();
        for dir in ODD_NAMES {
            std::fs::create_dir(home.join(dir)).unwrap();
        }
        sh.expect(Mark::PromptStart);
        let start = wait_for_cwd(&mut sh, name, |_| true);
        for dir in ODD_NAMES {
            sh.type_line(&format!("Set-Location -LiteralPath {}\r", pwsh_literal(dir)));
            let want = Path::new(&start).join(dir).to_string_lossy().into_owned();
            wait_for_cwd(&mut sh, &format!("{name}, {dir}"), |cwd| cwd == want);
            sh.type_line("Set-Location ..\r");
            wait_for_cwd(&mut sh, &format!("{name}, back from {dir}"), |cwd| cwd == start);
        }
        let text = sh.text();
        assert!(text.contains("\x1b]7;file://"), "{name}: no OSC 7 in {text}");
        assert!(!text.contains("\x1b]9;9;"), "{name}: still OSC 9;9 in {text}");
    }
}

#[test]
fn pwsh_keeps_reporting_after_a_theme_replaces_the_prompt() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        std::fs::create_dir(sh._home.path().join("sub")).unwrap();
        sh.expect(Mark::PromptStart);
        let start = wait_for_cwd(&mut sh, name, |_| true);
        // As oh-my-posh or starship do when loaded after Marshell's script: their prompt replaces ours outright.
        sh.type_line("function global:prompt { 'themed> ' }; Set-Location sub\r");
        wait_for_cwd(&mut sh, &format!("{name}, sub"), |cwd| cwd.ends_with("sub"));
        sh.expect(Mark::PromptStart);
        sh.type_line("Set-Location ..\r");
        wait_for_cwd(&mut sh, &format!("{name}, back"), |cwd| cwd == start);
        sh.expect(Mark::PromptStart);
        // The theme's prompt is still the one shown.
        sh.expect_text("themed> ");
    }
}

#[test]
fn pwsh_never_wraps_its_own_prompt_in_itself() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "function prompt { 'mine> ' }\n");
        std::fs::create_dir(sh._home.path().join("sub")).unwrap();
        sh.expect(Mark::PromptStart);
        // What the ReadLine fallback does whenever a prompt went unmarked while Marshell's own was installed.
        sh.type_line(
            "$global:__MarshellPrompted = $false; __MarshellInstallPrompt; __MarshellInstallPrompt; Set-Location sub\r",
        );
        wait_for_cwd(&mut sh, name, |cwd| cwd.ends_with("sub"));
        sh.expect(Mark::PromptStart);
        sh.type_line("prompt\r");
        sh.expect(Mark::PromptStart);
        sh.expect_text("mine> ");
        let text = sh.text();
        assert!(!text.to_lowercase().contains("call depth"), "{name}: {text}");
    }
}

#[test]
fn pwsh_marks_nothing_at_a_pushed_runspaces_prompt() {
    if !cfg!(windows) {
        return skipped("Enter-PSHostProcess");
    }
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        // Another PowerShell of the same kind, started by this one, and entered: the host now runs that process's
        // prompt and this one's ReadLine. -NoNewWindow keeps it on this test's own console, so no window opens
        // anywhere (a new console could open a terminal window that takes focus). It reads no input. Entered once
        // its host pipe is up, polled for at most 15 s.
        sh.type_line(
            "$p = Start-Process (Get-Process -Id $PID).Path -ArgumentList '-NoProfile','-NonInteractive','-Command',\
             'Start-Sleep 60' -PassThru -NoNewWindow; $t = [Diagnostics.Stopwatch]::StartNew(); \
             while (-not (Get-PSHostProcessInfo -Id $p.Id -ErrorAction Ignore) -and $t.Elapsed.TotalSeconds -lt 15) \
             { Start-Sleep -Milliseconds 100 }; Enter-PSHostProcess -Id $p.Id\r",
        );
        sh.expect(Mark::Executed);
        sh.expect_text("[Process:");
        let entered = sh.marks.lock().unwrap().len();
        sh.type_line("'probe-' + 'one'\r");
        sh.expect_text("probe-one");
        sh.type_line("'probe-' + 'two'\r");
        sh.expect_text("probe-two");
        sh.settle();
        let pushed: Vec<Mark> = sh.marks.lock().unwrap()[entered..]
            .iter()
            .filter(|m| matches!(m, Mark::PromptStart | Mark::Finished(_) | Mark::Cwd(_)))
            .cloned()
            .collect();
        assert!(
            pushed.is_empty(),
            "{name}: marked a pushed prompt: {pushed:?}\noutput: {}",
            sh.text()
        );
        // Back home, the prompt marks again, and nothing was wrapped in itself.
        sh.type_line("exit\r");
        sh.expect(Mark::PromptStart);
        sh.type_line("Stop-Process -Id $p.Id\r");
        sh.expect(Mark::PromptStart);
        assert!(
            !sh.text().to_lowercase().contains("call depth"),
            "{name}: {}",
            sh.text()
        );
    }
}

#[test]
fn cmd_reports_its_folder_after_cd_with_osc_9_9() {
    if !cfg!(windows) {
        return skipped("cmd");
    }
    let mut sh = Shell::start(profile("cmd.exe", ShellFamily::Cmd), |home| {
        std::fs::create_dir(home.join("a b")).unwrap();
    });
    sh.expect(Mark::PromptStart);
    sh.type_line("cd \"a b\"\r");
    wait_for_cwd(&mut sh, "cmd", |cwd| cwd.ends_with("\\a b"));
    assert!(sh.text().contains("\x1b]9;9;"), "no OSC 9;9 in {}", sh.text());
}

/// A bash `$'…'` word for `text`, each byte in octal, so typing it needs only ASCII.
fn bash_literal(text: &str) -> String {
    let bytes: String = text.bytes().map(|b| format!("\\{b:03o}")).collect();
    format!("$'{bytes}'")
}

#[test]
fn bash_reports_odd_folder_names_exactly() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |home| {
        for dir in ODD_NAMES {
            std::fs::create_dir(home.join(dir)).unwrap();
        }
    });
    sh.expect(Mark::PromptStart);
    let start = wait_for_cwd(&mut sh, "bash", |_| true);
    for dir in ODD_NAMES {
        sh.type_line(&format!("cd {}\r", bash_literal(dir)));
        let want = format!("{start}/{dir}");
        wait_for_cwd(&mut sh, dir, |cwd| cwd == want);
        sh.type_line("cd ..\r");
        wait_for_cwd(&mut sh, &format!("back from {dir}"), |cwd| cwd == start);
    }
}

/// Starts `shell` (zsh or fish) with the odd folder names in its home, and checks each comes back exactly after `cd`.
/// `word` turns a name into what is typed after `cd`.
fn posix_reports_odd_folder_names_exactly(shell: &str, word: impl Fn(&str) -> String) {
    if !command_on_path(shell) {
        return skipped(shell);
    }
    let mut sh = Shell::start(profile(shell, ShellFamily::Posix), |home| {
        for dir in ODD_NAMES {
            std::fs::create_dir(home.join(dir)).unwrap();
        }
    });
    sh.expect(Mark::PromptStart);
    let start = wait_for_cwd(&mut sh, shell, |_| true);
    for dir in ODD_NAMES {
        sh.type_line(&format!("cd {}\r", word(dir)));
        let want = format!("{start}/{dir}");
        wait_for_cwd(&mut sh, &format!("{shell}, {dir}"), |cwd| cwd == want);
        sh.type_line("cd ..\r");
        wait_for_cwd(&mut sh, &format!("{shell}, back from {dir}"), |cwd| cwd == start);
    }
}

#[test]
fn zsh_reports_odd_folder_names_exactly() {
    posix_reports_odd_folder_names_exactly("zsh", bash_literal);
}

#[test]
fn fish_reports_odd_folder_names_exactly() {
    // In fish's single quotes only \' and \\ are special, and none of the names holds either.
    posix_reports_odd_folder_names_exactly("fish", |dir| format!("'{dir}'"));
}

#[test]
fn bash_never_reports_a_folder_named_with_esc_or_bel() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |_| {});
    sh.expect(Mark::PromptStart);
    let start = wait_for_cwd(&mut sh, "bash", |_| true);
    // Raw, a BEL would end the report at `b`, a real folder beside it, and an ESC would start a new sequence.
    for dir in ["b\x07x", "b\x1b]133;A\x07"] {
        sh.type_line(&format!("mkdir -p b {0} && cd {0}\r", bash_literal(dir)));
        sh.expect(Mark::PromptStart);
        sh.type_line("cd ..\r");
        sh.expect(Mark::PromptStart);
        let reports: Vec<Mark> = sh
            .marks
            .lock()
            .unwrap()
            .iter()
            .filter(|m| matches!(m, Mark::Cwd(_) | Mark::Remote(_)))
            .cloned()
            .collect();
        // A plain report at a prompt before any attested command is a hint, not dropped (review finding 2 of #434):
        // it still names only the start folder.
        let names_start = |m: &Mark| match m {
            Mark::Cwd(dir) => *dir == start,
            Mark::Remote(report) => {
                report.source == marshell_core::pty::RemoteSource::Unattested
                    && report.directory.as_deref() == Some(start.as_str())
            }
            _ => false,
        };
        assert!(
            reports.iter().all(names_start),
            "{dir:?}: {reports:?}\noutput: {}",
            sh.text()
        );
    }
}

#[test]
fn bash_reports_prompt_running_and_exit() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let sh = Shell::start(profile(&bash, ShellFamily::Posix), |_| {});
    exit_code_cycle(sh, "false\r", 1);
}

/// A core with "Allow Marshell to Input" on and `sh`, started from `profile`, as its tab `t`, with a row as every tab
/// has (#411). The gate reads the tab's family from its profile.
#[cfg(windows)]
fn typing_state(sh: &Shell, profile: Profile, home: &Path) -> marshell_core::server::AppState {
    let id = profile.id.clone();
    let st = marshell_core::server::AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), vec![profile]);
    st.typist_for_tests().set_allow_input(true).unwrap();
    st.registry().reserve(
        "t",
        marshell_core::registry::Relaunch {
            profile_id: id,
            agent: None,
            cwd: home.to_string_lossy().into_owned(),
            mode: None,
            name: "Test".into(),
            preset: None,
            elevated: false,
        },
    );
    st.insert_session(sh.session.clone());
    st
}

/// #411: the guarded write ("Allow Marshell to Input") types into Git Bash at its own attested prompt, and the shell runs
/// the pasted line, at its first prompt and at a later one. Git Bash's `bin\bash.exe` starts the real bash as its child a
/// moment before the first prompt: that process is the shell's own start, never one run since a prompt. Windows only:
/// elsewhere the gate can't read the shell's processes, so it refuses.
#[cfg(windows)]
#[test]
fn bash_runs_a_line_typed_at_its_attested_prompt() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |_| {});
    let home = tempfile::tempdir().unwrap();
    let st = typing_state(&sh, profile(&bash, ShellFamily::Posix), home.path());
    let feature = marshell_protocol::api::InputFeature::ResumeHarness;
    for (line, out) in [
        ("echo first-$((400+11))", "first-411"),
        ("echo marker-$((400+11))", "marker-411"),
    ] {
        sh.expect(Mark::PromptStart);
        // Readline asks for bracketed paste once it reads the line, just after the prompt.
        let deadline = Instant::now() + TIMEOUT;
        while !sh.session.bracketed_paste() {
            assert!(Instant::now() < deadline, "no bracketed paste: {}", sh.text());
            sh.read_some();
        }
        assert_eq!(st.type_line_for_tests("t", feature, line), Ok(()), "{line}");
        sh.expect_text(out);
    }
}

/// #411, fix round 2, finding 3: a focus report Git Bash's readline never asked for lands on its line, so after one the
/// guarded write refuses as it would after a key. Windows only, as above.
#[cfg(windows)]
#[test]
fn bash_counts_a_focus_report_at_its_prompt_as_typed() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |_| {});
    let home = tempfile::tempdir().unwrap();
    let st = typing_state(&sh, profile(&bash, ShellFamily::Posix), home.path());
    sh.expect(Mark::PromptStart);
    let deadline = Instant::now() + TIMEOUT;
    while !sh.session.bracketed_paste() {
        assert!(Instant::now() < deadline, "no bracketed paste: {}", sh.text());
        sh.read_some();
    }
    sh.session.write_input(b"\x1b[I".to_vec());
    assert_eq!(
        st.type_line_for_tests("t", marshell_protocol::api::InputFeature::ResumeHarness, "echo x"),
        Err(marshell_core::server::TypingRefusal::Typed)
    );
}

#[test]
fn zsh_reports_prompt_running_and_exit() {
    if !command_on_path("zsh") {
        return skipped("zsh");
    }
    let sh = Shell::start(profile("zsh", ShellFamily::Posix), |_| {});
    exit_code_cycle(sh, "false\r", 1);
}

/// #458: fish's attested marks arrive whole, so its tab reaches the attested prompt and hears how a command ended, and
/// the nonce never reaches the screen as text.
#[test]
fn fish_reports_prompt_running_and_exit() {
    if !command_on_path("fish") {
        return skipped("fish");
    }
    let mut sh = Shell::start(profile("fish", ShellFamily::Posix), |_| {});
    sh.expect(Mark::PromptStart);
    sh.type_line("false\r");
    sh.expect(Mark::Executed);
    sh.expect(Mark::Finished(Some(1)));
    sh.expect(Mark::PromptStart);
    let nonce = nonce_of(&sh);
    let screen = sh.session.peek(30);
    assert!(screen.iter().all(|line| !line.contains(&nonce)), "{screen:#?}");
}

#[test]
fn cmd_reports_prompts() {
    if !cfg!(windows) {
        return skipped("cmd");
    }
    let mut sh = Shell::start(profile("cmd.exe", ShellFamily::Cmd), |_| {});
    sh.expect(Mark::PromptStart);
    sh.type_line("echo hi\r");
    sh.expect(Mark::PromptStart);
}

#[test]
fn profile_error_still_marks() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |home| {
        std::fs::write(home.join(".bashrc"), "false; echo broken >&2\n").unwrap();
    });
    sh.expect_text("broken");
    sh.expect(Mark::PromptStart);
}

#[test]
fn bash_prompt_command_overwriting_ps1_keeps_marks() {
    let Some(bash) = bash() else {
        return skipped("bash");
    };
    let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |home| {
        std::fs::write(home.join(".bashrc"), "PROMPT_COMMAND='PS1=\"x$ \"'\n").unwrap();
    });
    sh.expect(Mark::PromptStart);
    sh.type_line("\r");
    sh.expect(Mark::PromptStart);
}

/// The marks that say where a prompt and a command begin and end, without the folder and command-line ones.
fn shape_marks(sh: &Shell) -> Vec<Mark> {
    sh.marks
        .lock()
        .unwrap()
        .iter()
        .filter(|m| matches!(m, Mark::PromptStart | Mark::Executed | Mark::Finished(_)))
        .cloned()
        .collect()
}

/// An empty line, then `false`: one `Executed` for the real command and none at a bare prompt.
fn real_commands_only(sh: &mut Shell) {
    sh.expect(Mark::PromptStart);
    sh.type_line("\r");
    sh.expect(Mark::PromptStart);
    sh.type_line("false\r");
    sh.expect(Mark::Finished(Some(1)));
    sh.expect(Mark::PromptStart);
    assert_eq!(
        shape_marks(sh),
        vec![
            Mark::Finished(None),
            Mark::PromptStart,
            Mark::Finished(None),
            Mark::PromptStart,
            Mark::Executed,
            Mark::Finished(Some(1)),
            Mark::PromptStart,
        ],
        "output: {}",
        sh.text()
    );
}

fn bash_with_rc(rc: &'static str) -> Option<Shell> {
    let Some(bash) = bash() else {
        skipped("bash");
        return None;
    };
    Some(Shell::start(profile(&bash, ShellFamily::Posix), |home| {
        std::fs::write(home.join(".bashrc"), rc).unwrap();
    }))
}

const LATE_HOOK_RC: &str = "late_hook() { :; }\nPROMPT_COMMAND+=('')\nPROMPT_COMMAND+=(late_hook)\n";

#[test]
fn bash_array_prompt_command_entry_after_ours_marks_only_real_commands() {
    let Some(mut sh) = bash_with_rc(LATE_HOOK_RC) else {
        return;
    };
    real_commands_only(&mut sh);
}

#[test]
fn bash_lazy_prompt_hook_appended_at_the_first_prompt() {
    let Some(mut sh) = bash_with_rc(
        "late_hook() { :; }\nlazy() { [[ \" ${PROMPT_COMMAND[*]} \" == *\" late_hook \"* ]] || PROMPT_COMMAND+=(late_hook); }\nPROMPT_COMMAND+=(lazy)\n",
    ) else {
        return;
    };
    real_commands_only(&mut sh);
}

#[test]
fn bash_array_entry_overwriting_ps1_keeps_marks() {
    let Some(mut sh) = bash_with_rc("PROMPT_COMMAND+=('')\nPROMPT_COMMAND+=('PS1=\"x$ \"')\n") else {
        return;
    };
    real_commands_only(&mut sh);
}

#[test]
fn bash_without_promptvars_falls_back_to_the_trap() {
    let Some(mut sh) =
        bash_with_rc("late_hook() { :; }\nPROMPT_COMMAND+=('')\nPROMPT_COMMAND+=(late_hook)\nshopt -u promptvars\n")
    else {
        return;
    };
    real_commands_only(&mut sh);
    assert!(!sh.text().contains("${__marshell"), "output: {}", sh.text());
}

#[test]
fn bash_with_its_own_debug_trap_reports_running_commands() {
    let Some(mut sh) = bash_with_rc("trap ': user trap' DEBUG\n") else {
        return;
    };
    real_commands_only(&mut sh);
    sh.type_line("trap -p DEBUG\r");
    sh.expect_text("': user trap' DEBUG");
}

#[test]
fn bash_keeps_the_last_argument() {
    for rc in ["", "shopt -u promptvars\n"] {
        let Some(mut sh) = bash_with_rc(rc) else {
            return;
        };
        sh.expect(Mark::PromptStart);
        sh.type_line("echo one two >/dev/null; echo \"U=$_\"\r");
        sh.expect_text("U=two");
    }
}

/// The nonce this shell's script attests its marks with.
fn nonce_of(sh: &Shell) -> String {
    sh.nonce.clone().expect("a scripted shell has a nonce")
}

/// A POSIX shell line that prints `n=` and how many of its environment's entries are `MARSHELL_NONCE` or hold the
/// nonce: the typed line never holds `n=0`, so only the shell's answer can match.
fn posix_nonce_count(nonce: &str) -> String {
    format!("echo \"n=$(env | grep -c -e ^MARSHELL_NONCE= -e {nonce})\"\r")
}

/// #434: each shell's script takes the nonce out of its environment before anything else runs, so nothing the shell
/// starts inherits it; its marks still carry it (every mark these tests see is attested).
#[test]
fn each_shell_clears_its_nonce_from_the_environment() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        let nonce = nonce_of(&sh);
        sh.type_line(&format!(
            "'n=' + @(Get-ChildItem env: | Where-Object {{ $_.Name -eq 'MARSHELL_NONCE' -or $_.Value -like '*{nonce}*' }}).Count\r"
        ));
        sh.expect_text("n=0");
        sh.expect(Mark::Executed);
        sh.expect(Mark::PromptStart);
    }
    let mut posix: Vec<(String, String)> = Vec::new();
    if let Some(bash) = bash() {
        posix.push((bash, posix_nonce_count("{}")));
    } else {
        skipped("bash");
    }
    for name in ["zsh", "fish"] {
        if command_on_path(name) {
            // fish's command substitution is `(…)`.
            let line = if name == "fish" {
                "echo n=(env | grep -c -e ^MARSHELL_NONCE= -e {})\r".to_string()
            } else {
                posix_nonce_count("{}")
            };
            posix.push((name.to_string(), line));
        } else {
            skipped(name);
        }
    }
    for (shell, line) in posix {
        let mut sh = Shell::start(profile(&shell, ShellFamily::Posix), |_| {});
        sh.expect(Mark::PromptStart);
        let nonce = nonce_of(&sh);
        sh.type_line(&line.replace("{}", &nonce));
        sh.expect_text("n=0");
        sh.expect(Mark::PromptStart);
    }
}

/// Review amendment (a): with an rc that exports `PS1`, a nested `bash -i` inherits the prompt Marshell's script put
/// together, which must not hold the nonce: its prompts attest nothing, so the tab stays running the nested shell, and
/// nothing it starts has the nonce in its environment.
#[test]
fn a_nested_bash_under_an_exported_ps1_attests_nothing() {
    // The nested bash keeps the prompt it inherits, Marshell's marks and all.
    let Some(mut sh) = bash_with_rc("case \"$PS1\" in *133*) ;; *) export PS1='nested$ ' ;; esac\n") else {
        return;
    };
    sh.expect(Mark::PromptStart);
    let nonce = nonce_of(&sh);
    sh.type_line("bash -i\r");
    sh.expect(Mark::Executed);
    let from = sh.output.len();
    let seen = sh.marks.lock().unwrap().len();
    sh.type_line(&posix_nonce_count(&nonce));
    sh.expect_text("n=0");
    sh.type_line("true\r");
    sh.settle();
    let nested = String::from_utf8_lossy(&sh.output[from..]).into_owned();
    assert!(
        !nested.contains("\x1b]633;A;"),
        "the nested bash attested a prompt: {nested:?}"
    );
    let after: Vec<Mark> = sh.marks.lock().unwrap()[seen..].to_vec();
    assert!(
        !after.iter().any(|m| matches!(m, Mark::PromptStart | Mark::Finished(_))),
        "{after:?}\noutput: {nested}"
    );
    assert!(sh.session.command_running());
    sh.type_line("exit\r");
    sh.expect(Mark::PromptStart);
}

/// A theme that puts its own `133;A` in `PS1` (oh-my-posh's `shell_integration`) leaves Marshell's plain mark out, and
/// never the attested one.
#[test]
fn a_theme_prompt_mark_in_ps1_still_lets_the_shell_attest() {
    let Some(sh) = bash_with_rc("PS1='\\[\\e]133;A\\e\\\\\\]themed$ '\n") else {
        return;
    };
    exit_code_cycle(sh, "false\r", 1);
    if command_on_path("zsh") {
        let sh = Shell::start(profile("zsh", ShellFamily::Posix), |home| {
            std::fs::write(home.join(".zshrc"), "PS1=$'%{\\e]133;A\\e\\\\%}themed%# '\n").unwrap();
        });
        exit_code_cycle(sh, "false\r", 1);
    } else {
        skipped("zsh");
    }
}

/// A theme's own `133;C` in `PS0` must not leave the attested C out: the tab would sit at its prompt while a command
/// runs.
#[test]
fn a_theme_command_mark_in_ps0_still_lets_the_shell_attest() {
    let Some(sh) = bash_with_rc("PS0='\\e]133;C\\e\\\\'\n") else {
        return;
    };
    exit_code_cycle(sh, "false\r", 1);
    // A PS0 that starts with an expansion (Ubuntu's own does) still expands after ours, whose last `\` would
    // otherwise escape its `$`.
    let Some(mut sh) = bash_with_rc("x=ps0; PS0='<${x}-ran>'\n") else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.type_line("false\r");
    sh.expect(Mark::Executed);
    sh.expect(Mark::Finished(Some(1)));
    sh.expect_text("<ps0-ran>");
}

/// What a WSL distro's `/bin/sh` and the default user's bash do with the nonce (review 4.3): the dispatcher takes it out
/// of the environment and hands it to the script on fd 9, so the shell's `/proc/$$/environ` never holds it, and
/// `WSLENV` keeps the person's own entries before `MARSHELL_NONCE/u`. It runs the default distro, with `HOME` in a temp
/// folder so no rc of the person's loads, and only when `MARSHELL_TEST_WSL=1` asks: it starts the distro's VM.
#[cfg(windows)]
#[test]
fn wsl_hands_the_nonce_over_and_keeps_it_out_of_the_shells_environ() {
    if std::env::var_os("MARSHELL_TEST_WSL").is_none_or(|v| v != "1") {
        return skipped("WSL (set MARSHELL_TEST_WSL=1)");
    }
    let mut wsl = profile("wsl.exe", ShellFamily::Wsl);
    wsl.env.push(("WSLENV".into(), "MARSHELL_TEST_KEEP/u".into()));
    let mut sh = Shell::start_with(
        wsl,
        |_| {},
        |argv, home| {
            // `/mnt/<drive>/…`: the temp home as the distro sees it.
            let win = home.to_string_lossy().replace('\\', "/");
            let (drive, rest) = win.split_once(":/").unwrap();
            let linux = format!("/mnt/{}/{rest}", drive.to_lowercase());
            let sh_at = argv.iter().position(|a| a == "/bin/sh").unwrap();
            argv.splice(
                sh_at..sh_at,
                [
                    "/usr/bin/env".to_string(),
                    format!("HOME={linux}"),
                    "SHELL=/bin/bash".into(),
                ],
            );
        },
    );
    // An attested prompt: the script got the nonce on fd 9.
    sh.expect(Mark::PromptStart);
    let nonce = nonce_of(&sh);
    sh.type_line(&format!(
        // `MARSHELL_NONCE_FD=9`, the flag, is there: `/proc/$$/environ` is the environment at exec, before the
        // script unsets it.
        "echo \"n=$(tr '\\0' '\\n' </proc/$$/environ | grep -c -e ^MARSHELL_NONCE= -e {nonce})\"\r"
    ));
    sh.expect_text("n=0");
    sh.type_line("echo \"w=$WSLENV.\"\r");
    sh.expect_text("w=MARSHELL_TEST_KEEP/u:MARSHELL_NONCE/u.");
    // The descriptor is closed, so nothing the shell starts inherits it.
    sh.type_line("[ -e /proc/$$/fd/9 ] || echo \"fd=$((4+5))-closed\"\r");
    sh.expect_text("fd=9-closed");
    sh.type_line(&posix_nonce_count(&nonce));
    sh.expect_text("n=0");
}

#[test]
fn bash_nounset_rc_keeps_marks() {
    let Some(mut sh) = bash_with_rc("late_hook() { :; }\nPROMPT_COMMAND+=('')\nPROMPT_COMMAND+=(late_hook)\nset -u\n")
    else {
        return;
    };
    real_commands_only(&mut sh);
}
