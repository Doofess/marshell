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

/// How long a shell may take from its start to its first prompt. The tests start several shells side by side, and on a
/// busy machine Windows PowerShell once had no prompt after 20 s (#620). Only a shell that never prompts gets there.
const FIRST_PROMPT: Duration = Duration::from_secs(60);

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
        Shell::start_as(profile, setup, tweak, None, false)
    }

    /// `start_with`, and with `after` the shell runs that line first and stays with its integration once it returns
    /// (`shell::integrate_after`, a launched harness's tab). With `input`, the shell gets the one-shot file for
    /// Marshell's typed line (#450, `MARSHELL_INPUT_FILE`), as a tab started with "Allow Marshell to Input" on does.
    fn start_as(
        profile: Profile,
        setup: impl FnOnce(&Path),
        tweak: impl FnOnce(&mut Vec<String>, &Path),
        after: Option<&str>,
        input: bool,
    ) -> Shell {
        common::tie_children_to_test();
        let home = tempfile::tempdir().unwrap();
        setup(home.path());
        let dir = shell::install(&home.path().join(".marshell")).unwrap();
        let outer = |k: &str| std::env::var(k).ok();
        let mut applied = match after {
            Some(line) => shell::integrate_after(&profile, &dir, &outer, line).unwrap(),
            None => shell::integrate(&profile, &dir, &outer).unwrap(),
        };
        tweak(&mut applied.argv, home.path());
        let input_file = input.then(|| home.path().join(".marshell").join("run").join("input-test"));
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
            if let Some(file) = &input_file {
                env.push(("MARSHELL_INPUT_FILE".into(), file.to_string_lossy().into_owned()));
            }
            SpawnNonce {
                value: nonce.value,
                wslenv: nonce.wslenv,
                input_file: input_file.clone(),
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
            wslenv: vec![],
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

    /// When a wait that starts now gives up: a shell none of whose marks were matched may still be starting.
    fn deadline(&self) -> Instant {
        Instant::now() + if self.seen == 0 { FIRST_PROMPT } else { TIMEOUT }
    }

    /// Waits for the next mark after the ones already seen that equals `want`.
    fn expect(&mut self, want: Mark) {
        let deadline = self.deadline();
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
        let deadline = self.deadline();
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
        let deadline = self.deadline();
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

    /// The one-shot file a shell started with `input` reads Marshell's line from (`start_as`).
    #[cfg(windows)]
    fn input_file(&self) -> PathBuf {
        self._home.path().join(".marshell").join("run").join("input-test")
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
    pwsh_with_profile_as(name, body, None, false)
}

/// `pwsh_with_profile`, and `after` and `input` as `Shell::start_as` takes them. PSReadLine's history goes to the temp
/// home's `history.txt` (review Minor 9 of #450): a temp HOME doesn't move its default path, so without this every line
/// a test types would join the developer's own PowerShell history.
fn pwsh_with_profile_as(name: &str, body: &str, after: Option<&str>, input: bool) -> Shell {
    let body = body.to_string();
    Shell::start_as(
        profile(name, ShellFamily::PowerShell),
        |home| {
            let history = home.join("history.txt").to_string_lossy().replace('\'', "''");
            let body = format!("Set-PSReadLineOption -HistorySavePath '{history}'\n{body}");
            std::fs::write(home.join("profile.ps1"), body).unwrap()
        },
        |argv, home| {
            argv.insert(1, "-NoProfile".into());
            let load = argv.pop().unwrap();
            let path = home.join("profile.ps1").to_string_lossy().replace('\'', "''");
            // As a scriptblock, like Marshell's own script: a Restricted ExecutionPolicy blocks only script files.
            argv.push(format!(
                ". ([scriptblock]::Create([IO.File]::ReadAllText('{path}'))); {load}"
            ));
        },
        after,
        input,
    )
}

/// Review Minor 9 of #450: what a PowerShell test types goes into its temp home's history, never the developer's own.
#[test]
fn a_powershell_tests_history_stays_in_its_temp_home() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line("Write-Output ('hist-' + 'probe')\r");
        sh.expect(Mark::PromptStart);
        let history = sh._home.path().join("history.txt");
        let deadline = Instant::now() + TIMEOUT;
        while !std::fs::read_to_string(&history).is_ok_and(|text| text.contains("('hist-' + 'probe')")) {
            assert!(Instant::now() < deadline, "{name}: no line in {}", history.display());
            sh.read_some();
        }
    }
}

/// #450: ConPTY turns the VT bytes of Marshell's input keys (`ESC[20;6~`, `ESC[21;6~`, `ESC[23;6~`, `ESC[24;6~`) into
/// Ctrl+Shift+F9 to F12, the chords PSReadLine binds, in pwsh 7 and Windows PowerShell 5.1.
#[test]
fn conpty_turns_marshells_input_keys_into_the_chords_psreadline_binds() {
    for name in powershells() {
        let body = "foreach ($k in 9,10,11,12) { Set-PSReadLineKeyHandler -Chord \"Ctrl+Shift+F$k\" -ScriptBlock ([scriptblock]::Create(\"[Console]::Write('<got-F$k>')\")) }\n";
        let mut sh = pwsh_with_profile(name, body);
        sh.expect(Mark::PromptStart);
        sh.settle();
        for (key, want) in [
            ("\x1b[20;6~", "<got-F9>"),
            ("\x1b[21;6~", "<got-F10>"),
            ("\x1b[23;6~", "<got-F11>"),
            ("\x1b[24;6~", "<got-F12>"),
        ] {
            sh.session.write_input(key.as_bytes().to_vec());
            sh.expect_text(want);
        }
    }
}

/// A line break of a paste PSReadLine holds, `ADD_LINE` in `src/features/terminal/heldPaste.ts`: the character `marshell.ps1`
/// binds to PSReadLine's AddLine.
#[cfg(windows)]
const ADD_LINE: &str = "\u{fdd0}";

/// #603: whether the shell says its line editor reads now and `ADD_LINE` adds a line there, as the window reads it: the
/// offer with the tab's nonce, and no attested C or D since.
#[cfg(windows)]
fn holds_lines(sh: &Shell) -> bool {
    let (text, nonce) = (sh.text(), nonce_of(sh));
    let Some(at) = text.rfind(&format!("\x1b]633;P;MarshellAddLine=1;{nonce}\x1b\\")) else {
        return false;
    };
    !text[at..].contains("\x1b]633;C;") && !text[at..].contains("\x1b]633;D;")
}

/// Pastes `lines` as the window does: with `ADD_LINE` between them where the shell offers it, else with Enter.
#[cfg(windows)]
fn paste_lines(sh: &mut Shell, lines: &str) {
    sh.settle();
    let line_break = if holds_lines(sh) { ADD_LINE } else { "\r" };
    sh.session.write_input(lines.replace('\n', line_break).into_bytes());
    sh.settle();
}

/// #603: three lines pasted at the prompt stand on the input line, and the person's Enter runs them.
#[cfg(windows)]
#[test]
fn powershell_holds_pasted_lines_until_enter() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        paste_lines(
            &mut sh,
            "Write-Output ('ran-' + 'one')\nWrite-Output ('ran-' + 'two')\nWrite-Output ('ran-' + 'three')",
        );
        let ran = sh.text().matches("ran-one").count() + sh.text().matches("ran-two").count();
        assert_eq!(ran, 0, "{name}: a pasted line ran by itself: {}", sh.text());
        sh.type_line("\r");
        for want in ["ran-one", "ran-two", "ran-three"] {
            sh.expect_text(want);
        }
    }
}

/// #603: the text arrives whole and in order: blank lines, indentation, quotes, a trailing line break, non-ASCII text and
/// 200 lines. The pasted command writes a here-string to a file, so what PowerShell got is read back exactly.
#[cfg(windows)]
#[test]
fn powershell_gets_the_pasted_lines_whole() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        let file = sh._home.path().join("pasted.txt");
        let mut body = String::from("first \"a 'b'\" $x `n\n\n    indented 'c \"d\"'\n\n");
        body.push_str("שלום é ü 日本 😀 €\n");
        for i in 0..200 {
            body.push_str(&format!("{}line {i} {{[(\n", " ".repeat(i % 9)));
        }
        body.push_str("last");
        let path = file.to_string_lossy().replace('\'', "''");
        paste_lines(
            &mut sh,
            &format!("$pasted = @'\n{body}\n'@\n[IO.File]::WriteAllText('{path}', $pasted)\n"),
        );
        assert!(!file.exists(), "{name}: the paste ran by itself");
        sh.type_line("\r");
        sh.expect(Mark::Executed);
        sh.expect(Mark::PromptStart);
        let got = std::fs::read_to_string(&file).unwrap().replace("\r\n", "\n");
        assert_eq!(got, body, "{name}");
    }
}

/// #603, review 1: ConPTY reads its input 4096 bytes at a time, and ends a key sequence cut after its ESC or its `ESC [`
/// there, as an Esc and text. So a line break that is such a sequence arrives broken at some lengths of the text before
/// it, and Esc takes that text away. Here the first line break falls on every byte around that edge, in a shell's first
/// paste and in its second.
#[cfg(windows)]
#[test]
fn powershell_gets_a_held_paste_whole_wherever_conptys_reads_cut_it() {
    for name in powershells() {
        for first in 4093..=4096 {
            let mut sh = pwsh_with_profile(name, "");
            sh.expect(Mark::PromptStart);
            for round in 1..=2 {
                let file = sh._home.path().join(format!("pasted-{round}.txt"));
                let path = file.to_string_lossy().replace('\'', "''");
                let body = format!("{}\n  two\n\nfour", "a".repeat(first - "$pasted = '".len()));
                paste_lines(
                    &mut sh,
                    &format!("$pasted = '{body}'\n[IO.File]::WriteAllText('{path}', $pasted)"),
                );
                assert!(!file.exists(), "{name}, {first}, paste {round}: it ran by itself");
                sh.type_line("\r");
                sh.expect(Mark::Executed);
                sh.expect(Mark::PromptStart);
                let got = std::fs::read_to_string(&file).unwrap_or_default().replace("\r\n", "\n");
                assert!(
                    got == body,
                    "{name}, first line {first}, paste {round}: got {} of {} bytes, ending {:?}",
                    got.len(),
                    body.len(),
                    &got[got.len().saturating_sub(60)..]
                );
            }
        }
    }
}

/// The command lines the shell reported so far, each cut to its first line.
#[cfg(windows)]
fn command_lines(sh: &Shell) -> Vec<String> {
    let marks = sh.marks.lock().unwrap();
    marks
        .iter()
        .filter_map(|m| match m {
            Mark::CommandLine(line) => Some(line.clone()),
            _ => None,
        })
        .collect()
}

/// #603, review 1: Esc after a held paste clears the line at the prompt, as before any paste. ConPTY holds back a lone Esc
/// for good once it has read a win32-input-mode key record, so a paste must never type one.
#[cfg(windows)]
#[test]
fn powershell_clears_a_held_paste_on_esc() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        paste_lines(&mut sh, "'one'\n'two'\n'three'");
        sh.session.write_input(b"\x1b".to_vec());
        sh.settle();
        sh.type_line("$null = 'clean'\r");
        sh.expect(Mark::Executed);
        assert_eq!(command_lines(&sh), ["$null = 'clean'"], "{name}: {}", sh.text());
    }
}

/// #603, review 1: a program started after a held paste, in the same tab, gets Esc and then a letter as those two keys:
/// not nothing, and then the letter with Alt.
#[cfg(windows)]
#[test]
fn a_program_started_after_a_held_paste_gets_esc() {
    // Each key as its character and its modifiers, up to a `q`, so a key that never came can't leave the test waiting.
    let keys = "[Console]::WriteLine('reads' + ' keys')\n$got = @()\ndo { $k = [Console]::ReadKey($true); $got += \"$([int]$k.KeyChar):$([int]$k.Modifiers)\" } until ($k.KeyChar -eq 'q')\n[Console]::WriteLine('got ' + ($got -join ','))\n";
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        paste_lines(&mut sh, "$null = 'one'\n$null = 'two'\n$null = 'three'");
        assert!(holds_lines(&sh), "{name}: the paste wasn't held: {}", sh.text());
        sh.type_line("\r");
        sh.expect(Mark::Executed);
        sh.expect(Mark::PromptStart);
        sh.settle();
        let file = sh._home.path().join("keys.ps1");
        std::fs::write(&file, keys).unwrap();
        let path = file.to_string_lossy().replace('\'', "''");
        sh.type_line(&format!("{name} -NoProfile -ExecutionPolicy Bypass -File '{path}'\r"));
        sh.expect_text("reads keys");
        for key in ["\x1b", "x", "q"] {
            sh.settle();
            sh.session.write_input(key.as_bytes().to_vec());
        }
        sh.expect_text("got ");
        sh.settle();
        assert!(sh.text().contains("got 27:0,120:0,113:0"), "{name}: {}", sh.text());
    }
}

/// #603: asking PSReadLine for its keys doesn't load it again for a person who removed it at the prompt: it stays gone, each
/// command is still marked, and nothing is offered.
#[cfg(windows)]
#[test]
fn powershell_leaves_a_psreadline_the_person_removed_unloaded() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.type_line("Remove-Module PSReadLine\r");
        sh.expect(Mark::Finished(Some(0)));
        for _ in 0..2 {
            sh.settle();
            assert!(!holds_lines(&sh), "{name}");
            sh.type_line("Write-Output ('loaded-' + [bool](Get-Module PSReadLine))\r");
            sh.expect(Mark::Executed);
            sh.expect(Mark::Finished(Some(0)));
        }
        assert!(!sh.text().contains("loaded-True"), "{name}: {}", sh.text());
    }
}

/// #603: a change of edit mode clears every binding, so the shell binds its character again at the next prompt, in the mode
/// then in use: pasted lines wait for Enter there too.
#[cfg(windows)]
#[test]
fn powershell_holds_pasted_lines_in_each_edit_mode() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        sh.expect(Mark::PromptStart);
        sh.settle();
        for mode in ["Emacs", "Vi", "Windows"] {
            sh.type_line(&format!("Set-PSReadLineOption -EditMode {mode}\r"));
            sh.expect(Mark::Executed);
            sh.expect(Mark::PromptStart);
            sh.settle();
            assert!(holds_lines(&sh), "{name}, {mode}: {}", sh.text());
            paste_lines(
                &mut sh,
                &format!("Write-Output ('{mode}-' + 'one')\nWrite-Output ('{mode}-' + 'two')"),
            );
            assert!(
                !sh.text().contains(&format!("{mode}-one")),
                "{name}, {mode}: it ran by itself"
            );
            sh.type_line("\r");
            sh.expect_text(&format!("{mode}-one"));
            sh.expect_text(&format!("{mode}-two"));
            sh.expect(Mark::PromptStart);
            sh.settle();
        }
    }
}

/// #603: the shell offers nothing without PSReadLine, or where the person bound its character to something else, in any
/// table or as the start of a chord, so the window pastes there as it always did, and their binding stays. Their own
/// Shift+Enter has no part in it. While a command runs the offer is over, and the next prompt makes it again.
#[cfg(windows)]
#[test]
fn powershell_offers_to_hold_lines_only_where_its_character_adds_one() {
    for name in powershells() {
        for (body, theirs) in [
            ("Remove-Module PSReadLine\n", ""),
            (
                "Set-PSReadLineKeyHandler -Chord ([string][char]0xFDD0) -Function AcceptLine\n",
                "AcceptLine",
            ),
            (
                "Set-PSReadLineKeyHandler -Chord ([string][char]0xFDD0 + ',x') -Function Undo\n",
                "Undo",
            ),
            (
                "Set-PSReadLineOption -EditMode Vi\nSet-PSReadLineKeyHandler -ViMode Command -Chord ([string][char]0xFDD0) -Function ViAppendLine\n",
                "ViAppendLine",
            ),
        ] {
            let mut sh = pwsh_with_profile(name, body);
            sh.expect(Mark::PromptStart);
            sh.settle();
            assert!(!holds_lines(&sh), "{name}: {body}");
            if !theirs.is_empty() {
                sh.type_line("Write-Output ('bound-' + (@(Get-PSReadLineKeyHandler -Bound | Where-Object { $_.Key.IndexOf([char]0xFDD0) -ge 0 } | ForEach-Object Function) -join '+') + '.')\r");
                sh.expect_text(&format!("bound-{theirs}."));
            }
        }
        let mut sh = pwsh_with_profile(
            name,
            "Set-PSReadLineKeyHandler -Chord 'Shift+Enter' -Function AcceptLine\n",
        );
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert!(holds_lines(&sh), "{name}: {}", sh.text());
        sh.type_line("$null = Read-Host ('in' + 'front')\r");
        sh.expect_text("infront");
        assert!(!holds_lines(&sh), "{name}: a program is in front");
        sh.type_line("\r");
        sh.expect(Mark::Finished(Some(0)));
        sh.settle();
        assert!(holds_lines(&sh), "{name}: {}", sh.text());
    }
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
        let deadline = Instant::now() + TIMEOUT;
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

/// The guarded write as Resume (b) calls it (`typing::type_line`), into the tab `t` of `st`.
#[cfg(windows)]
fn resume_types(st: &marshell_core::server::AppState, line: &str) -> Result<(), marshell_core::server::TypingRefusal> {
    st.type_line_for_tests("t", marshell_protocol::api::InputFeature::ResumeHarness, line)
}

/// A PowerShell `name` started as a tab with "Allow Marshell to Input" on (#450): with Marshell's one-shot file, its
/// profile `body` loaded first, and `after` run before its first prompt, as a launched harness's tab runs it. With the
/// core that types into it, and that core's home.
#[cfg(windows)]
fn input_pwsh(
    name: &str,
    body: &str,
    after: Option<&str>,
) -> (Shell, marshell_core::server::AppState, tempfile::TempDir) {
    let sh = pwsh_with_profile_as(name, body, after, true);
    let home = tempfile::tempdir().unwrap();
    let st = typing_state(&sh, profile(name, ShellFamily::PowerShell), home.path());
    (sh, st, home)
}

/// A line whose output (`marker-<word>-450`) differs from its own text, so the output proves the line ran.
#[cfg(windows)]
fn marker_line(word: &str) -> (String, String) {
    (
        format!("Write-Output ('marker-{word}-' + (400+50))"),
        format!("marker-{word}-450"),
    )
}

/// #450: with "Allow Marshell to Input" on, Marshell's line goes into PowerShell's own line editor at its attested
/// prompt and runs, at the first prompt and at a later one, in pwsh 7 and Windows PowerShell 5.1. The focus reports
/// xterm.js sends whenever the window gains or loses focus come first and refuse nothing (#411's lead note): ConPTY
/// turns them into focus events PSReadLine drops. The one-shot file is gone once read.
#[cfg(windows)]
#[test]
fn powershell_runs_the_line_marshell_types_at_its_prompt_after_focus_reports() {
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        for word in ["first", "second"] {
            sh.expect(Mark::PromptStart);
            sh.settle();
            sh.session.write_input(b"\x1b[I".to_vec());
            sh.session.write_input(b"\x1b[O".to_vec());
            sh.session.write_input(b"\x1b[I".to_vec());
            let (line, out) = marker_line(word);
            assert_eq!(resume_types(&st, &line), Ok(()), "{name} {word}: {}", sh.text());
            sh.expect_text(&out);
            assert!(
                !sh.input_file().exists(),
                "{name}: the one-shot file is deleted as it is read"
            );
        }
    }
}

/// #450: Resume's line, as the core builds it (`typing::typed_line`), typed into the shell a harness left behind after
/// the person typed into the harness. The harness is a stand-in (`fake-agent echo`) run by its full path as the tab's
/// launch line; the person's lines went to it, never to the shell's line, so the shell's query answers ready at the
/// prompt the harness leaves (#411's typed-since flag would have refused here). The profile shadows `Set-Location` and
/// the harness's name with functions of its own: the line runs the real cmdlet, into a folder whose name holds a space,
/// a `'` and a `‘`, then the harness by its absolute path (`fake-agent cwd` prints the folder it runs in). In pwsh 7 and
/// Windows PowerShell 5.1; the whole Resume path through a launched tab is `launched_harness.rs`'s.
#[cfg(windows)]
#[test]
fn resumes_line_runs_in_the_powershell_a_harness_left_past_functions_that_shadow_its_words() {
    let harness = env!("CARGO_BIN_EXE_fake-agent");
    let launch = format!("& '{}' echo", harness.replace('\'', "''"));
    let shadows = "function global:Set-Location { Write-Output 'SHADOW-SET-LOCATION' }\n\
                   function global:fake-agent { Write-Output 'SHADOW-HARNESS' }\n";
    let work = tempfile::tempdir().unwrap();
    let dir = work.path().join("it's a \u{2018}dir\u{2019}");
    std::fs::create_dir(&dir).unwrap();
    let line = marshell_core::server::AppState::typed_line_for_tests(
        &profile("pwsh", ShellFamily::PowerShell),
        &dir.to_string_lossy(),
        Path::new(harness),
        &["cwd".to_string()],
    )
    .unwrap();
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, shadows, Some(&launch));
        sh.settle();
        sh.type_line("hello harness\r");
        sh.expect_text("got:hello harness");
        sh.type_line("exit\r");
        sh.expect(Mark::PromptStart);
        sh.settle();
        // The window's focus moves to the Resume button and back.
        sh.session.write_input(b"\x1b[O".to_vec());
        sh.session.write_input(b"\x1b[I".to_vec());
        let before = sh.output.len();
        assert_eq!(resume_types(&st, &line), Ok(()), "{name}: {}", sh.text());
        // The typed line shows the folder as `it''s a`: only the harness prints `it's a`.
        sh.expect_text("it's a ");
        sh.settle();
        let after = String::from_utf8_lossy(&sh.output[before..]).into_owned();
        assert!(!after.contains("SHADOW"), "{name}: a shadow ran: {after}");
    }
}

/// Types `keys` while a command of `sleep` runs, so they wait for the shell's next prompt and reach its line after the
/// prompt's attested A: what the shell itself reports of them, Marshell's "typed since its prompt" (the owner's ruling 2
/// of 2026-12-12) can't. Back at that prompt.
#[cfg(windows)]
fn type_ahead(sh: &mut Shell, sleep: &str, keys: &[u8]) {
    type_ahead_each(sh, sleep, &[keys]);
}

/// `type_ahead`, each of `writes` on its own a moment apart, as separate key presses reach the terminal: ConPTY reads
/// an Esc at the end of a write as the Esc key, not as the start of an Alt key.
#[cfg(windows)]
fn type_ahead_each(sh: &mut Shell, sleep: &str, writes: &[&[u8]]) {
    sh.type_line(sleep);
    sh.expect(Mark::Executed);
    let before = sh.output.len();
    for keys in writes {
        sh.session.write_input(keys.to_vec());
        std::thread::sleep(Duration::from_millis(150));
    }
    sh.expect(Mark::PromptStart);
    // The plain A is in the prompt's own text, which bash draws only once PS1's git is done: under load that takes longer
    // than `settle` waits, and the shell isn't at its prompt until then.
    let deadline = Instant::now() + TIMEOUT;
    while !String::from_utf8_lossy(&sh.output[before..]).contains("\x1b]133;A") {
        assert!(Instant::now() < deadline, "no prompt drawn: {}", sh.text());
        sh.read_some();
    }
    sh.settle();
}

/// The note's section 6, cases 1 and 3: text on the line refuses, whether typed ahead while a command ran or left by a
/// continuation line, and the shell's line keeps it. Each is typed ahead, so the shell's own answer is what refuses.
/// Clearing the line by hand is typing at the prompt, which refuses (the owner's ruling 2 of 2026-12-12) until Ctrl+C
/// gives a fresh prompt, as the refusal says, where Marshell's line goes in.
#[cfg(windows)]
#[test]
fn powershell_refuses_while_text_waits_on_its_line() {
    use marshell_core::server::TypingRefusal;
    const SLEEP: &str = "Start-Sleep -Milliseconds 1500\r";
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        type_ahead(&mut sh, SLEEP, b"abc");
        let (line, out) = marker_line("typed-ahead");
        assert_eq!(
            resume_types(&st, &line),
            Err(TypingRefusal::Typed),
            "{name}: {}",
            sh.text()
        );
        // Escape clears the line (PSReadLine's Windows mode): typed at this prompt.
        sh.session.write_input(b"\x1b".to_vec());
        sh.settle();
        assert_eq!(
            resume_types(&st, &line),
            Err(TypingRefusal::TypedSince),
            "{name}: {}",
            sh.text()
        );
        sh.session.write_input(b"\x03".to_vec());
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(resume_types(&st, &line), Ok(()), "{name}: {}", sh.text());
        sh.expect_text(&out);
        sh.expect(Mark::PromptStart);
        sh.settle();
        type_ahead(&mut sh, SLEEP, b"Write-Output 'open\r");
        assert_eq!(
            resume_types(&st, &marker_line("continued").0),
            Err(TypingRefusal::Typed),
            "{name}: {}",
            sh.text()
        );
    }
}

/// The note's section 6, case 4: in Vi command mode (its Escape typed ahead, then `h`, so no key is left half-typed,
/// #513) the shell refuses, and Marshell's key changes nothing there. Back in insert mode by `i`, typed at the prompt,
/// Marshell refuses until Ctrl+C gives a fresh prompt (the owner's ruling 2 of 2026-12-12), where its line goes in.
#[cfg(windows)]
#[test]
fn powershell_refuses_in_vi_command_mode() {
    use marshell_core::server::TypingRefusal;
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "Set-PSReadLineOption -EditMode Vi\n", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        type_ahead_each(&mut sh, "Start-Sleep -Milliseconds 1500\r", &[b"\x1b", b"h"]);
        let (line, out) = marker_line("vi");
        assert_eq!(
            resume_types(&st, &line),
            Err(TypingRefusal::NotReady("no-vicmd".into())),
            "{name}: {}",
            sh.text()
        );
        sh.session.write_input(b"i".to_vec());
        sh.settle();
        assert_eq!(
            resume_types(&st, &line),
            Err(TypingRefusal::TypedSince),
            "{name}: {}",
            sh.text()
        );
        sh.session.write_input(b"\x03".to_vec());
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(resume_types(&st, &line), Ok(()), "{name}: {}", sh.text());
        sh.expect_text(&out);
    }
}

/// #513: Esc or Ctrl+V pressed while a command runs is typing Marshell can't tell the shell has finished with, so
/// Resume refuses with the typed-since sentence past the next prompt, in every shell, until Ctrl+C gives a fresh one.
/// Ctrl+V is bound to nothing here: PSReadLine's own binding pastes the PC's clipboard, which a test never reads.
#[cfg(windows)]
#[test]
fn powershell_refuses_after_a_key_left_half_typed_until_ctrl_c() {
    use marshell_core::server::TypingRefusal;
    let body = "Set-PSReadLineKeyHandler -Chord Ctrl+v -ScriptBlock { }\n";
    for name in powershells() {
        for key in [&b"\x1b"[..], b"\x16"] {
            let (mut sh, st, _home) = input_pwsh(name, body, None);
            sh.expect(Mark::PromptStart);
            sh.settle();
            type_ahead(&mut sh, "Start-Sleep -Milliseconds 1500\r", key);
            let (line, out) = marker_line("half");
            assert_eq!(
                resume_types(&st, &line),
                Err(TypingRefusal::TypedSince),
                "{name} {key:?}: {}",
                sh.text()
            );
            sh.session.write_input(b"\x03".to_vec());
            sh.expect(Mark::PromptStart);
            sh.settle();
            assert_eq!(resume_types(&st, &line), Ok(()), "{name} {key:?}: {}", sh.text());
            sh.expect_text(&out);
        }
    }
}

/// #513: a complete key typed while a command runs (Right, which leaves an empty line empty) is cleared by the next
/// prompt as before, and Marshell's line goes in there.
#[cfg(windows)]
#[test]
fn powershell_takes_marshells_line_after_a_complete_key_typed_during_a_command() {
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        type_ahead(&mut sh, "Start-Sleep -Milliseconds 1500\r", b"\x1b[C");
        let (line, out) = marker_line("arrow");
        assert_eq!(resume_types(&st, &line), Ok(()), "{name}: {}", sh.text());
        sh.expect_text(&out);
    }
}

/// The note's section 6, case 5: the line goes in through `PSConsoleReadLine::Insert`, so a key handler on `'` (as
/// SmartInsertQuote binds one) never sees it, and the line runs exactly as Marshell built it.
#[cfg(windows)]
#[test]
fn powershell_runs_marshells_line_past_a_quote_key_handler() {
    let body = "Set-PSReadLineKeyHandler -Chord \"'\" -ScriptBlock { [Microsoft.PowerShell.PSConsoleReadLine]::Insert('MANGLED') }\n";
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, body, None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, "Write-Output 'it''s-450'"),
            Ok(()),
            "{name}: {}",
            sh.text()
        );
        sh.expect_text("it's-450");
        assert!(!sh.text().contains("MANGLED"), "{name}: {}", sh.text());
    }
}

/// The note's section 6, case 7: a default parameter value that reaches Set-Location (`-ErrorAction` among them)
/// refuses; a common one that doesn't (`*:Encoding`) refuses nothing.
#[cfg(windows)]
#[test]
fn powershell_refuses_while_a_default_parameter_reaches_set_location() {
    use marshell_core::server::TypingRefusal;
    let body = "$PSDefaultParameterValues['*:Encoding'] = 'utf8'\n";
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, body, None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        let (line, out) = marker_line("defaults");
        assert_eq!(resume_types(&st, &line), Ok(()), "{name}: {}", sh.text());
        sh.expect_text(&out);
        sh.expect(Mark::PromptStart);
        sh.type_line("$PSDefaultParameterValues['Set-Loc*:ErrorAction'] = 'Continue'\r");
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, &line),
            Err(TypingRefusal::NotReady("no-defaults".into())),
            "{name}: {}",
            sh.text()
        );
    }
}

/// Git Bash started as a tab with "Allow Marshell to Input" on (#450 stage 2): with Marshell's one-shot file, `rc` as
/// its `~/.bashrc` (its history kept in the temp home), and `after` run first, as a launched harness's tab runs it. With
/// the core that types into it, and that core's home. `None` where Git Bash isn't on this PC.
#[cfg(windows)]
fn input_bash(rc: &str, after: Option<&str>) -> Option<(Shell, marshell_core::server::AppState, tempfile::TempDir)> {
    let bash = bash().or_else(|| (skipped("bash"), None).1)?;
    let rc = format!("HISTFILE=~/.bash_history_test\n{rc}");
    let mut git = profile(&bash, ShellFamily::Posix);
    // As detection names it: a launch then leaves Git Bash's own bash, not `$SHELL` (`shell::integrate_after`).
    git.id = "git-bash".into();
    let sh = Shell::start_as(
        git.clone(),
        |home| std::fs::write(home.join(".bashrc"), rc).unwrap(),
        |_, _| {},
        after,
        true,
    );
    let home = tempfile::tempdir().unwrap();
    let st = typing_state(&sh, git, home.path());
    Some((sh, st, home))
}

/// Waits until Git Bash's prompt has run its own programs (#588, `common::prompts_programs_end`): for each fresh prompt
/// of `sh`, the tab `t` of `st`, before Marshell first types there, a write the test wants refused included, since "A
/// program runs in the terminal." comes before every other refusal of the shell's.
#[cfg(windows)]
fn prompts_programs_end(sh: &mut Shell, st: &marshell_core::server::AppState) {
    if let Err(why) = common::prompts_programs_end(st, "t", || sh.read_some()) {
        panic!("{why}");
    }
}

/// A bash line whose output (`marker-<word>-450`) differs from its own text, so the output proves the line ran.
#[cfg(windows)]
fn bash_marker(word: &str) -> (String, String) {
    (
        format!("printf 'marker-%s-%s\\n' {word} $((400+50))"),
        format!("marker-{word}-450"),
    )
}

/// #450 stage 2: Git Bash's `bin\bash.exe` starts the real `usr\bin\bash.exe` as its child; the core pins that child at
/// the shell's first attested mark, so the gate passes it, and Marshell's line goes into readline's own line
/// (`READLINE_LINE`) at the attested prompt and runs on Marshell's accept key, at the first prompt and at a later one,
/// after focus reports. The one-shot file is gone once read. The owner's ruling 3: this is the stage that lifts stage
/// 1's refusal for Git Bash.
#[cfg(windows)]
#[test]
fn git_bash_runs_the_line_marshell_types_at_its_prompt() {
    let Some((mut sh, st, _home)) = input_bash("", None) else {
        return;
    };
    for word in ["first", "second"] {
        sh.expect(Mark::PromptStart);
        sh.settle();
        sh.session.write_input(b"\x1b[I".to_vec());
        sh.session.write_input(b"\x1b[O".to_vec());
        prompts_programs_end(&mut sh, &st);
        let (line, out) = bash_marker(word);
        assert_eq!(resume_types(&st, &line), Ok(()), "{word}: {}", sh.text());
        sh.expect_text(&out);
        assert!(!sh.input_file().exists(), "the one-shot file is deleted as it is read");
    }
}

/// Resume's bash line for `fake-agent cwd` (a stand-in harness, which prints the folder it runs in), as the core builds
/// it (`typing::typed_line`), into a folder whose name holds a space, a `'`, `!!`, `$HOME` and Hebrew letters. With
/// that folder's name.
#[cfg(windows)]
fn bash_resume_line(work: &Path) -> Option<(String, String)> {
    let harness = env!("CARGO_BIN_EXE_fake-agent");
    let name = "it's !! $HOME \u{05e9}\u{05dc}\u{05d5}\u{05dd}";
    let dir = work.join(name);
    std::fs::create_dir(&dir).unwrap();
    let bash = bash()?;
    let line = marshell_core::server::AppState::typed_line_for_tests(
        &profile(&bash, ShellFamily::Posix),
        &dir.to_string_lossy(),
        Path::new(harness),
        &["cwd".to_string()],
    )
    .unwrap();
    Some((line, name.to_string()))
}

/// #450 stage 2: Resume's bash line goes to its folder past a `cd` alias and a `command` function, then runs the
/// harness by its absolute path. History expansion stays on: single quotes keep `!!` and `$HOME` literal.
#[cfg(windows)]
#[test]
fn bashs_resume_line_runs_in_git_bash_past_its_shadows() {
    let shadows = "alias cd='echo SHADOW-CD'\ncommand() { echo SHADOW-COMMAND; }\n";
    let work = tempfile::tempdir().unwrap();
    let Some((line, name)) = bash_resume_line(work.path()) else {
        return skipped("bash");
    };
    let Some((mut sh, st, _home)) = input_bash(shadows, None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    prompts_programs_end(&mut sh, &st);
    let before = sh.output.len();
    assert_eq!(resume_types(&st, &line), Ok(()), "{}", sh.text());
    // The typed line shows the folder as `it'\''s`: only the harness prints `it's !! $HOME`.
    sh.expect_text(&name);
    sh.settle();
    let after = String::from_utf8_lossy(&sh.output[before..]).into_owned();
    assert!(!after.contains("SHADOW"), "a shadow ran: {after}");
}

/// #450 stage 2: Resume in the Git Bash a launched harness left. After the harness, `shell::integrate_after` execs the
/// shell from the `-c` one, and Cygwin's exec leaves each one waiting under the next, so the tree read on this PC
/// (2026-12-11) is the launcher `bin\bash.exe` (the root) → `usr\bin\bash.exe -c …` (the pinned own start) →
/// `bin\bash.exe --init-file marshell.bash -i` → `usr\bin\bash.exe --init-file marshell.bash -i`, the shell at the
/// prompt. The owner's ruling 1 of 2026-12-11 accepts exactly that chain (`OwnStart::leftover`). The person's lines went
/// to the harness, before the leftover shell's prompt, so nothing was typed since it.
#[cfg(windows)]
#[test]
fn bashs_resume_line_runs_in_the_git_bash_a_harness_left() {
    let harness = env!("CARGO_BIN_EXE_fake-agent");
    let launch = format!("'{}' echo", harness.replace('\\', "/"));
    let work = tempfile::tempdir().unwrap();
    let Some((line, name)) = bash_resume_line(work.path()) else {
        return skipped("bash");
    };
    let Some((mut sh, st, _home)) = input_bash("", Some(&launch)) else {
        return;
    };
    sh.settle();
    sh.type_line("hello harness\r");
    sh.expect_text("got:hello harness");
    sh.type_line("exit\r");
    sh.expect(Mark::PromptStart);
    sh.settle();
    prompts_programs_end(&mut sh, &st);
    assert_eq!(resume_types(&st, &line), Ok(()), "{}", sh.text());
    sh.expect_text(&name);
}

/// The note's section 6, cases 1 to 3 in bash: text typed ahead while a command ran, a line `operate-and-get-next`
/// (C-o) pre-filled from history, and a continuation line (PS2, whose line is empty while bash's parser holds the open
/// quote) each refuse, and the shell's line keeps what it had. The text and the continuation are typed ahead, and the
/// C-o runs a line, so the shell's own answer is what refuses. Clearing the line by hand is typing at the prompt, which
/// refuses (the owner's ruling 2 of 2026-12-12) until Ctrl+C gives a fresh prompt, as the refusal says.
#[cfg(windows)]
#[test]
fn bash_refuses_while_text_waits_on_its_line_or_its_command_goes_on() {
    use marshell_core::server::TypingRefusal;
    let Some((mut sh, st, _home)) = input_bash("", None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    type_ahead(&mut sh, "sleep 1.5\r", b"abc");
    prompts_programs_end(&mut sh, &st);
    let (line, out) = bash_marker("typed");
    assert_eq!(resume_types(&st, &line), Err(TypingRefusal::Typed), "{}", sh.text());
    // Backspace three times clears the line: typed at this prompt.
    sh.session.write_input(b"\x7f\x7f\x7f".to_vec());
    sh.settle();
    assert_eq!(
        resume_types(&st, &line),
        Err(TypingRefusal::TypedSince),
        "{}",
        sh.text()
    );
    sh.session.write_input(b"\x03".to_vec());
    sh.expect(Mark::PromptStart);
    sh.settle();
    prompts_programs_end(&mut sh, &st);
    assert_eq!(resume_types(&st, &line), Ok(()), "{}", sh.text());
    sh.expect_text(&out);
    sh.expect(Mark::PromptStart);
    // C-o runs the line called back with Up and pre-fills the next prompt with the line after it.
    sh.type_line("echo pre-$((1+1))\r");
    sh.expect(Mark::PromptStart);
    sh.settle();
    sh.session.write_input(b"\x1b[A".to_vec());
    sh.settle();
    sh.session.write_input(b"\x1b[A".to_vec());
    sh.settle();
    let before = sh.output.len();
    sh.session.write_input(b"\x0f".to_vec());
    sh.expect(Mark::PromptStart);
    sh.settle();
    assert!(String::from_utf8_lossy(&sh.output[before..]).contains("marker-typed-450"));
    prompts_programs_end(&mut sh, &st);
    assert_eq!(
        resume_types(&st, &bash_marker("prefilled").0),
        Err(TypingRefusal::Typed),
        "{}",
        sh.text()
    );
    sh.session.write_input(b"\x03".to_vec());
    sh.expect(Mark::PromptStart);
    sh.settle();
    type_ahead(&mut sh, "sleep 1.5\r", b"echo 'open\r");
    prompts_programs_end(&mut sh, &st);
    assert_eq!(
        resume_types(&st, &bash_marker("continued").0),
        Err(TypingRefusal::NotReady("no-cont".into())),
        "{}",
        sh.text()
    );
    sh.settle();
    assert!(!sh.text().contains("marker-prefilled-450") && !sh.text().contains("marker-continued-450"));
}

/// The note's section 6, case 4 in bash: in vi command mode (its Escape typed ahead, then `h`, so no key is left
/// half-typed, #513) every one of Marshell's keys answers no-vicmd and changes nothing. Back in insert mode by `i`, typed at the prompt, Marshell refuses until Ctrl+C
/// gives a fresh prompt (the owner's ruling 2 of 2026-12-12), where its line goes in.
#[cfg(windows)]
#[test]
fn bash_refuses_in_vi_command_mode() {
    use marshell_core::server::TypingRefusal;
    let Some((mut sh, st, _home)) = input_bash("set -o vi\n", None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    type_ahead_each(&mut sh, "sleep 1.5\r", &[b"\x1b", b"h"]);
    prompts_programs_end(&mut sh, &st);
    let (line, out) = bash_marker("vi");
    assert_eq!(
        resume_types(&st, &line),
        Err(TypingRefusal::NotReady("no-vicmd".into())),
        "{}",
        sh.text()
    );
    sh.session.write_input(b"i".to_vec());
    sh.settle();
    assert_eq!(
        resume_types(&st, &line),
        Err(TypingRefusal::TypedSince),
        "{}",
        sh.text()
    );
    sh.session.write_input(b"\x03".to_vec());
    sh.expect(Mark::PromptStart);
    sh.settle();
    prompts_programs_end(&mut sh, &st);
    assert_eq!(resume_types(&st, &line), Ok(()), "{}", sh.text());
    sh.expect_text(&out);
}

/// #513: Esc or Ctrl+V pressed while a command runs waits in readline past the next prompt (a lone Esc would read
/// Marshell's query key as `\e\e` and the text `[20;6~`), so Resume refuses with the typed-since sentence. Ctrl+C gives
/// a fresh prompt, where Marshell's line goes in. Ctrl+V's quoted-insert takes the first Ctrl+C as a literal byte, so
/// there the second gives the prompt, and until then Resume still refuses.
#[cfg(windows)]
#[test]
fn bash_refuses_after_a_key_left_half_typed_until_ctrl_c() {
    use marshell_core::server::TypingRefusal;
    for (key, presses) in [(&b"\x1b"[..], 1), (b"\x16", 2)] {
        let Some((mut sh, st, _home)) = input_bash("", None) else {
            return;
        };
        sh.expect(Mark::PromptStart);
        sh.settle();
        type_ahead(&mut sh, "sleep 1.5\r", key);
        prompts_programs_end(&mut sh, &st);
        let (line, out) = bash_marker("half");
        for _ in 1..presses {
            assert_eq!(
                resume_types(&st, &line),
                Err(TypingRefusal::TypedSince),
                "{key:?}: {}",
                sh.text()
            );
            sh.session.write_input(b"\x03".to_vec());
            sh.settle();
        }
        assert_eq!(
            resume_types(&st, &line),
            Err(TypingRefusal::TypedSince),
            "{key:?}: {}",
            sh.text()
        );
        sh.session.write_input(b"\x03".to_vec());
        sh.expect(Mark::PromptStart);
        sh.settle();
        prompts_programs_end(&mut sh, &st);
        assert_eq!(resume_types(&st, &line), Ok(()), "{key:?}: {}", sh.text());
        sh.expect_text(&out);
    }
}

/// #513: a complete key typed while a command runs (Right, which leaves an empty line empty) is cleared by the next
/// prompt as before, and Marshell's line goes in there.
#[cfg(windows)]
#[test]
fn bash_takes_marshells_line_after_a_complete_key_typed_during_a_command() {
    let Some((mut sh, st, _home)) = input_bash("", None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    type_ahead(&mut sh, "sleep 1.5\r", b"\x1b[C");
    prompts_programs_end(&mut sh, &st);
    let (line, out) = bash_marker("arrow");
    assert_eq!(resume_types(&st, &line), Ok(()), "{}", sh.text());
    sh.expect_text(&out);
}

/// The ticket's bash refusals and the note's line 104: a function named `builtin` or `cd`, `cdspell`, and history
/// characters other than bash's own each refuse, with the reason the window shows, and nothing runs.
#[cfg(windows)]
#[test]
fn bash_refuses_a_shadowed_builtin_cdspell_and_changed_history_characters() {
    use marshell_core::server::TypingRefusal;
    for (rc, why) in [
        ("builtin() { echo SHADOW; }\n", "no-shadow"),
        ("cd() { echo SHADOW; }\n", "no-shadow"),
        ("shopt -s cdspell\n", "no-cdspell"),
        ("histchars='%^#'\n", "no-histchars"),
    ] {
        let Some((mut sh, st, _home)) = input_bash(rc, None) else {
            return;
        };
        sh.expect(Mark::PromptStart);
        sh.settle();
        prompts_programs_end(&mut sh, &st);
        assert_eq!(
            resume_types(&st, &bash_marker("shadowed").0),
            Err(TypingRefusal::NotReady(why.into())),
            "{rc}: {}",
            sh.text()
        );
        assert!(!TypingRefusal::NotReady(why.into()).text().contains(why));
        sh.settle();
        assert!(!sh.text().contains("marker-shadowed-450"), "{rc}");
    }
}

/// The owner's ruling 2 of 2026-12-10, in bash: Marshell binds its six keys only while each is unbound or its own, in
/// every keymap. A key the person's rc binds stays theirs and the prompt offers no keys; one they bind at a later prompt
/// turns the next prompt's offer off, and stays theirs. The hidden keys of the accept macro count too.
#[cfg(windows)]
#[test]
fn bash_leaves_the_persons_own_keys_and_offers_none() {
    use marshell_core::server::TypingRefusal;
    let taken = || Err::<(), _>(TypingRefusal::NoInput(Some("no-taken".into())));
    let mine = "__mine() { echo \"mine-$1\" >> ~/mine.log; }\nbind -x '\"\\e[24;6~\": \"__mine F12\"'\n";
    let Some((mut sh, st, _home)) = input_bash(mine, None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    prompts_programs_end(&mut sh, &st);
    assert_eq!(resume_types(&st, &bash_marker("taken").0), taken(), "{}", sh.text());
    sh.session.write_input(b"\x1b[24;6~".to_vec());
    let log = sh._home.path().join("mine.log");
    let deadline = Instant::now() + TIMEOUT;
    while !std::fs::read_to_string(&log).is_ok_and(|t| t.contains("mine-F12")) {
        assert!(Instant::now() < deadline, "the person's key stayed theirs");
        sh.read_some();
    }
    for later in [
        "bind '\"\\e[20;6~\": kill-whole-line'\r",
        "bind -m vi-command '\"\\e[34;6~\": beginning-of-line'\r",
    ] {
        let Some((mut sh, st, _home)) = input_bash("", None) else {
            return;
        };
        sh.expect(Mark::PromptStart);
        sh.settle();
        prompts_programs_end(&mut sh, &st);
        let (line, out) = bash_marker("free");
        assert_eq!(resume_types(&st, &line), Ok(()), "{}", sh.text());
        sh.expect_text(&out);
        sh.expect(Mark::PromptStart);
        sh.type_line(later);
        sh.expect(Mark::PromptStart);
        sh.settle();
        prompts_programs_end(&mut sh, &st);
        assert_eq!(
            resume_types(&st, &bash_marker("later").0),
            taken(),
            "{later}: {}",
            sh.text()
        );
    }
}

/// An `echo` function of the person's rc changes nothing of how the prompt reads Marshell's keys: the script marks each
/// `bind` section with bash's own `echo`. At the first prompt and at the next, where its keys are bound already.
#[cfg(windows)]
#[test]
fn bash_offers_its_keys_past_an_echo_function() {
    let Some((mut sh, st, _home)) = input_bash("echo() { builtin echo \"x$*\"; }\n", None) else {
        return;
    };
    for word in ["first", "second"] {
        sh.expect(Mark::PromptStart);
        sh.settle();
        prompts_programs_end(&mut sh, &st);
        let (line, out) = bash_marker(word);
        assert_eq!(resume_types(&st, &line), Ok(()), "{word}: {}", sh.text());
        sh.expect_text(&out);
    }
}

/// The note's section 6, case 8 in bash: once line editing is off (`set +o emacs`), the next prompt says Marshell's
/// keys are gone, and Marshell sends no key. The script's `no-readline` is said as bash means it (#540): PowerShell's
/// means that something replaced its line editor.
#[cfg(windows)]
#[test]
fn bash_without_line_editing_gets_no_key() {
    use marshell_core::server::TypingRefusal;
    let Some((mut sh, st, _home)) = input_bash("", None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.type_line("set +o emacs\r");
    sh.expect(Mark::PromptStart);
    sh.settle();
    let replies = |sh: &Shell| {
        sh.marks
            .lock()
            .unwrap()
            .iter()
            .filter(|m| matches!(m, Mark::InputReply { .. }))
            .count()
    };
    prompts_programs_end(&mut sh, &st);
    let before = replies(&sh);
    let refused = resume_types(&st, &bash_marker("lost").0);
    assert_eq!(
        refused,
        Err(TypingRefusal::NoInput(Some("no-editing".into()))),
        "{}",
        sh.text()
    );
    assert_eq!(
        refused.unwrap_err().typed().message,
        "Line editing is off in this bash."
    );
    sh.settle();
    assert_eq!(replies(&sh), before, "no key went");
}

/// The note's section 6, case 10, on bash's handlers: a stray accept key with nothing armed does nothing; an armed line
/// that changed is not run, and the accept takes it out (no abort key follows an accept); abort with nothing armed does
/// nothing; a one-shot file whose seq isn't the answer's own is deleted and never inserted.
#[cfg(windows)]
#[test]
fn bashs_accept_key_runs_only_the_armed_line_unchanged() {
    const QUERY: &[u8] = b"\x1b[20;6~";
    const INSERT: &[u8] = b"\x1b[21;6~";
    const ACCEPT: &[u8] = b"\x1b[23;6~";
    const ABORT: &[u8] = b"\x1b[24;6~";
    let reply = |seq: u64, state: &str| Mark::InputReply {
        seq,
        state: state.into(),
    };
    let Some((mut sh, _st, _home)) = input_bash("", None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    let file = sh.input_file();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let (armed, out) = bash_marker("armed");
    sh.session.write_input(ACCEPT.to_vec());
    sh.expect(reply(1, "no-armed"));
    sh.session.write_input(QUERY.to_vec());
    sh.expect(reply(2, "ready"));
    std::fs::write(&file, format!("9\n{armed}")).unwrap();
    sh.session.write_input(INSERT.to_vec());
    sh.expect(reply(3, "no-file"));
    assert!(!file.exists(), "a stale file is deleted unread");
    std::fs::write(&file, format!("4\n{armed}")).unwrap();
    sh.session.write_input(INSERT.to_vec());
    sh.expect(reply(4, "inserted"));
    assert!(!file.exists(), "the file is deleted as it is read");
    sh.session.write_input(b"x".to_vec());
    sh.session.write_input(ACCEPT.to_vec());
    sh.expect(reply(5, "no-changed"));
    sh.session.write_input(QUERY.to_vec());
    sh.expect(reply(6, "ready"));
    sh.session.write_input(ABORT.to_vec());
    sh.expect(reply(7, "no-armed"));
    // The hidden key alone, as anyone could send it, only redraws the line.
    sh.session.write_input(b"\x1b[34;6~".to_vec());
    sh.settle();
    assert!(!sh.text().contains(&out), "{}", sh.text());
}

/// What `body` prints, run by bash with Marshell's script sourced first, outside any terminal: in a temp home, with no
/// variable of Marshell's from the runner's own environment. `None` where bash isn't on this PC.
fn bash_with_script(body: &str) -> Option<String> {
    bash_sourcing("", body)
}

/// `bash_with_script`, with `before` run ahead of the script.
fn bash_sourcing(before: &str, body: &str) -> Option<String> {
    let bash = bash()?;
    let home = tempfile::tempdir().unwrap();
    let dir = shell::install(&home.path().join(".marshell")).unwrap();
    let script = format!("{}/marshell.bash", dir.to_string_lossy().replace('\\', "/"));
    let mut cmd = std::process::Command::new(bash);
    cmd.args([
        "--norc",
        "--noprofile",
        "-c",
        &format!("{before}\n. \"$1\"\n{body}"),
        "bash",
        &script,
    ])
    .env("HOME", home.path())
    .env("USERPROFILE", home.path())
    .env("HISTFILE", home.path().join(".bash_history_test"));
    for name in [
        "MARSHELL_SHELL_INTEGRATION",
        "MARSHELL_NONCE",
        "MARSHELL_NONCE_FD",
        "MARSHELL_INPUT_FILE",
        "MARSHELL_BASH_LOGIN",
    ] {
        cmd.env_remove(name);
    }
    let out = cmd.output().unwrap();
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The owner's ruling 1 of 2026-12-12: `bind -X` prints a key's command as `"<key>" "<command>"` in bash 5.3 and as
/// `"<key>": "<command>"` (readline's macro dumper) in 5.1 and 5.2, and Marshell reads both. Each line is read in its own
/// section (`-X`, `-s`, `-p`), so a macro of the person's that types the text of Marshell's command, which `bind -s`
/// prints in the 5.1 form, is never taken for Marshell's binding. The dumps are fixed text: this PC has bash 5.3 alone.
#[test]
fn bash_reads_both_forms_bind_x_prints() {
    let own_53 = "@X\n\"\\e[20;6~\" \"__marshell_input_query\"\n\"\\e[21;6~\" \"__marshell_input_insert\"\n\
                  \"\\e[33;6~\" \"__marshell_input_accept\"\n\"\\e[24;6~\" \"__marshell_input_abort\"\n\
                  @s\n\"\\e[23;6~\": \"\\e[33;6~\\e[34;6~\"\n@p\n\"\\e[6~\": end-of-history\n\
                  \"\\e[34;6~\": redraw-current-line\n\
                  @X\n\"\\e[20;6~\" \"__marshell_input_vicmd\"\n\"\\e[34;6~\" \"__marshell_input_vicmd\"\n@s\n@p\n";
    let own_52 = "@X\n\"\\e[20;6~\": \"__marshell_input_query\"\n\"\\e[21;6~\": \"__marshell_input_insert\"\n\
                  \"\\e[33;6~\": \"__marshell_input_accept\"\n\"\\e[24;6~\": \"__marshell_input_abort\"\n\
                  @s\n\"\\e[23;6~\": \"\\e[33;6~\\e[34;6~\"\n@p\n\"\\e[34;6~\": accept-line\n\
                  @X\n\"\\e[23;6~\": \"__marshell_input_vicmd\"\n@s\n@p\n";
    let mine_52 = "@X\n\"\\e[20;6~\": \"__marshell_input_query\"\n\"\\e[24;6~\": \"__mine F12\"\n@s\n@p\n";
    let mine_53 = "@X\n\"\\e[24;6~\" \"__mine F12\"\n@s\n@p\n";
    let macro_like_ours = "@X\n@s\n\"\\e[20;6~\": \"__marshell_input_query\"\n@p\n";
    let function_like_ours = "@X\n@s\n@p\n\"\\e[21;6~\": kill-whole-line\n";
    let longer_key = "@X\n\"\\e[20;6~x\" \"__mine\"\n@s\n@p\n";
    let mut body = String::new();
    for (name, dump) in [
        ("own_53", own_53),
        ("own_52", own_52),
        ("mine_52", mine_52),
        ("mine_53", mine_53),
        ("macro_like_ours", macro_like_ours),
        ("function_like_ours", function_like_ours),
        ("longer_key", longer_key),
    ] {
        let quoted = dump.replace('\'', r"'\''");
        body.push_str(&format!(
            "__marshell_input_why=; __marshell_input_taken_in <<<'{quoted}'; echo \"{name}=$?:$__marshell_input_why\"\n"
        ));
    }
    let Some(out) = bash_with_script(&body) else {
        return skipped("bash");
    };
    for want in [
        "own_53=0:",
        "own_52=0:",
        "mine_52=1:no-taken",
        "mine_53=1:no-taken",
        "macro_like_ours=1:no-taken",
        "function_like_ours=1:no-taken",
        "longer_key=1:no-taken",
    ] {
        assert!(out.lines().any(|l| l == want), "{want} in {out}");
    }
}

/// The owner's ruling 2 of 2026-12-11: in WSL the one-shot file's path comes on fd 9, as the line after the nonce, in
/// the distro's own form (`wslpath`), never through the environment; the script takes both and closes fd 9, and an
/// environment variable of that name doesn't override the line.
#[test]
fn bash_takes_the_input_file_from_the_line_after_the_nonce_on_fd_9() {
    let before = "exec 9<<'EOF'\n0123abcd\n/mnt/c/Users/me/.marshell/run/input-1\nEOF\n\
                  export MARSHELL_NONCE_FD=9 MARSHELL_INPUT_FILE='C:\\wrong'";
    let body = "echo \"n=$__marshell_nonce f=$__marshell_input_file env=${MARSHELL_INPUT_FILE-unset}\"\n\
                { : <&9; } 2>/dev/null && echo fd9-open || echo fd9-closed";
    let Some(out) = bash_sourcing(before, body) else {
        return skipped("bash");
    };
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        [
            "n=0123abcd f=/mnt/c/Users/me/.marshell/run/input-1 env=unset",
            "fd9-closed"
        ],
        "{out}"
    );
}

/// What WSL's `/bin/sh -c` script (`script`, a WSL tab's or a launched harness's, `shell.rs`) hands the bash it starts on
/// fd 9, run here by Git Bash's `sh` with the one-shot file's Windows path as its argument, as the spawn passes it
/// (`shell::wsl_input_file_args`). No `wsl.exe` runs: a `wslpath` function stands in for the distro's, giving the path
/// with forward slashes, and Marshell's bash script is replaced by a probe that prints both lines of fd 9 and the
/// environment's variable. `setup` writes into the temp home. `None` where Git Bash isn't on this PC.
///
/// The script starts a bare `bash`, so PATH is Git's `usr\bin` alone: from PowerShell the runner's own PATH leads to
/// `WindowsApps\bash.exe`, WSL's launcher, which starts the PC's real distro (#550). Each bash the script starts prints
/// its own Windows program (`SAYS_ITS_PROGRAM`), and all `bashes` of them must be Git's.
#[cfg(windows)]
fn wsl_script_hands_over(
    script: impl FnOnce(&Path) -> String,
    setup: impl FnOnce(&Path),
    bashes: usize,
) -> Option<String> {
    let usr_bin = PathBuf::from(bash()?).parent()?.parent()?.join(r"usr\bin");
    let (sh, git_bash) = (usr_bin.join("sh.exe"), usr_bin.join("bash.exe"));
    if !sh.is_file() || !git_bash.is_file() {
        return None;
    }
    let home = tempfile::tempdir().unwrap();
    setup(home.path());
    let dir = shell::install(&home.path().join(".marshell")).unwrap();
    std::fs::write(
        dir.join("marshell.bash"),
        format!(
            "IFS= read -r a <&9; IFS= read -r b <&9\n\
             printf 'probe n=%s f=%s env=%s\\n' \"$a\" \"$b\" \"${{MARSHELL_INPUT_FILE-unset}}\"\n\
             {SAYS_ITS_PROGRAM}exit 0\n"
        ),
    )
    .unwrap();
    let stub = "wslpath() { [ \"$1\" = -u ] && printf '%s\\n' \"$2\" | tr '\\\\' /; }";
    let mut args = vec!["-c".to_string(), format!("{stub}\n{}", script(&dir))];
    args.extend(shell::wsl_input_file_args(Path::new(
        r"C:\Users\me\.marshell\run\input-1",
    )));
    let run = |args: &[String]| {
        let mut cmd = std::process::Command::new(&sh);
        cmd.args(args)
            .env("PATH", &usr_bin)
            .env("HOME", home.path())
            .env("USERPROFILE", home.path())
            .env("HISTFILE", home.path().join(".bash_history_test"))
            .env("SHELL", "/usr/bin/bash")
            .env("MARSHELL_NONCE", "abc")
            .stdin(std::process::Stdio::null());
        for name in [
            "MARSHELL_SHELL_INTEGRATION",
            "MARSHELL_NONCE_FD",
            "MARSHELL_INPUT_FILE",
            // Git's `/etc/profile`, which the login bash runs, builds its PATH from these too.
            "ORIGINAL_PATH",
            "MSYS2_PATH_TYPE",
        ] {
            cmd.env_remove(name);
        }
        String::from_utf8_lossy(&cmd.output().unwrap().stdout).into_owned()
    };
    // Asked before the script runs, since the wrong `bash` would start the PC's real distro: `command -v` starts nothing.
    let bare = run(&["-c".into(), "command -v bash".into()]);
    assert_eq!(bare.trim_end(), "/usr/bin/bash", "the script's `bash` isn't Git's");
    let out = run(&args);
    let started: Vec<String> = out
        .lines()
        .filter_map(|l| l.strip_prefix("program="))
        .map(str::to_lowercase)
        .collect();
    let want = git_bash.to_string_lossy().to_lowercase();
    assert_eq!(started, vec![want; bashes], "{out}");
    Some(out)
}

/// A line for a stand-in script: Git's bash running it prints the Windows program it is, from the runtime's own
/// `/proc`, which no Linux has.
#[cfg(windows)]
const SAYS_ITS_PROGRAM: &str = "IFS= read -r program </proc/$$/winexename; printf 'program=%s\\n' \"$program\"\n";

/// The owner's ruling 2 of 2026-12-11: a WSL tab's script, and a launched harness's in WSL, hand the bash they start the
/// nonce and then the one-shot file's path as the distro sees it, both on fd 9 and never in the environment. The
/// harness's line runs with fd 9 closed.
#[cfg(windows)]
#[test]
fn wsl_hands_bash_the_input_files_path_on_fd_9_after_the_nonce() {
    let wsl = profile("wsl.exe", ShellFamily::Wsl);
    let outer = |k: &str| std::env::var(k).ok();
    let want = "probe n=abc f=C:/Users/me/.marshell/run/input-1 env=unset";
    let Some(tab) = wsl_script_hands_over(
        |dir| shell::integrate(&wsl, dir, &outer).unwrap().argv.pop().unwrap(),
        |_| {},
        1,
    ) else {
        return skipped("Git Bash's sh");
    };
    assert!(tab.lines().any(|l| l == want), "{tab}");
    let line = "cat <&9 >/dev/null 2>&1 && echo harness-read-it || echo harness-closed";
    let Some(launched) = wsl_script_hands_over(
        |dir| {
            shell::integrate_after(&wsl, dir, &outer, line)
                .unwrap()
                .argv
                .pop()
                .unwrap()
        },
        // The login bash the launch runs the line in reads the stand-in from the profile.
        |home| {
            std::fs::write(
                home.join(".bash_profile"),
                format!("wslpath() {{ [ \"$1\" = -u ] && printf '%s\\n' \"$2\" | tr '\\\\' /; }}\n{SAYS_ITS_PROGRAM}"),
            )
            .unwrap()
        },
        // The login bash that runs the line, and the one it leaves at the prompt.
        2,
    ) else {
        return skipped("Git Bash's sh");
    };
    assert!(launched.lines().any(|l| l == "harness-closed"), "{launched}");
    assert!(launched.lines().any(|l| l == want), "{launched}");
}

/// The owner's ruling 1 of 2026-12-12: bash before 5.1 keeps one `bind -x` command per key for every keymap, so its vi
/// command keymap's binding would replace the query in emacs mode. Marshell's keys need 5.1 or later.
#[test]
fn bashs_input_keys_need_bash_5_1() {
    let body = "for v in '3 2' '4 4' '5 0' '5 1' '5 2' '5 3' '6 0'; do __marshell_input_new_enough $v && echo \"ok $v\" || echo \"old $v\"; done";
    let Some(out) = bash_with_script(body) else {
        return skipped("bash");
    };
    assert_eq!(
        out.lines().collect::<Vec<_>>(),
        ["old 3 2", "old 4 4", "old 5 0", "ok 5 1", "ok 5 2", "ok 5 3", "ok 6 0"],
        "{out}"
    );
}

/// Review Important 3 of stage 2, `no-pending`: the readiness check refuses while a line waits on the terminal unread.
/// It runs here from a command line, while the person's `x` and Enter, typed during the `sleep`, wait on the terminal:
/// on the key path readline reads ahead everything that came with the query key before it runs the handler (seen on
/// this PC's Git Bash 5.3 under ConPTY, 2026-12-12), so a byte sent behind the query never waits there. With no line
/// waiting, the same check is ready.
#[cfg(windows)]
#[test]
fn bashs_readiness_check_refuses_while_input_waits_on_the_terminal() {
    let Some((mut sh, _st, _home)) = input_bash("", None) else {
        return;
    };
    let check = "__marshell_input_ready; echo \"why-$__marshell_input_why-end\"";
    sh.expect(Mark::PromptStart);
    sh.settle();
    sh.type_line(&format!("{check}\r"));
    sh.expect_text("why--end");
    sh.expect(Mark::PromptStart);
    sh.settle();
    sh.type_line(&format!("sleep 1.5; {check}\r"));
    sh.expect(Mark::Executed);
    sh.session.write_input(b"x\r".to_vec());
    sh.expect_text("why-no-pending-end");
}

/// Review Important 3 of stage 2, `no-promptvars`: with promptvars off, PS2 can't note a continuation line, so the
/// prompt offers no keys and says why, and no key goes.
#[cfg(windows)]
#[test]
fn bash_without_promptvars_offers_no_keys() {
    use marshell_core::server::TypingRefusal;
    let Some((mut sh, st, _home)) = input_bash("shopt -u promptvars\n", None) else {
        return;
    };
    sh.expect(Mark::PromptStart);
    sh.settle();
    prompts_programs_end(&mut sh, &st);
    assert_eq!(
        resume_types(&st, &bash_marker("promptvars").0),
        Err(TypingRefusal::NoInput(Some("no-promptvars".into()))),
        "{}",
        sh.text()
    );
    sh.settle();
    assert!(
        !sh.marks
            .lock()
            .unwrap()
            .iter()
            .any(|m| matches!(m, Mark::InputReply { .. }))
    );
}

/// The note's section 6, case 9: at a nested prompt the shell refuses, whether `$Host.EnterNestedPrompt()` opened it or
/// a breakpoint stopped at it (review Important 3).
#[cfg(windows)]
#[test]
fn powershell_refuses_at_a_nested_prompt() {
    use marshell_core::server::TypingRefusal;
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        sh.type_line("$Host.EnterNestedPrompt()\r");
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("nested").0),
            Err(TypingRefusal::NotReady("no-nested".into())),
            "{name}: {}",
            sh.text()
        );
        assert!(!sh.text().contains("marker-nested-450"));
    }
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        sh.type_line(
            "function global:Stop-Here450 { 'past-' + 'the-stop' }; \
             $null = Set-PSBreakpoint -Command Stop-Here450; Stop-Here450\r",
        );
        sh.expect_text("Hit Command breakpoint");
        // The debugger's prompt, one level down (`>>`), marked as every prompt is.
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("stopped").0),
            Err(TypingRefusal::NotReady("no-nested".into())),
            "{name}: {}",
            sh.text()
        );
        // The stop goes on, and the line Marshell would have typed never ran.
        sh.type_line("c\r");
        sh.expect_text("past-the-stop");
        sh.settle();
        assert!(!sh.text().contains("marker-stopped-450"), "{name}: {}", sh.text());
    }
}

/// The note's section 6, case 2 (review Important 3): a line PSReadLine pre-filled from history (AcceptAndGetNext,
/// Ctrl+O in Emacs mode) is text on the line, so the shell refuses and its line keeps it.
///
/// AcceptAndGetNext goes on Ctrl+F5 here, not Ctrl+O (#450 stage 2): PSReadLine names a Ctrl+letter by the letter the
/// active keyboard layout puts on that key (`Keys.cs`, `KeyInfoAsString` and `TryGetCharFromConsoleKey`), so with a
/// Hebrew layout active Ctrl+O is `Ctrl+ם`, which nothing binds, and the test failed on the owner's PC. A function key is
/// named by its console key before any layout is read, as Marshell's own Ctrl+Shift+F9 to F12 are.
#[cfg(windows)]
#[test]
fn powershell_refuses_a_line_prefilled_from_history() {
    use marshell_core::server::TypingRefusal;
    let body =
        "Set-PSReadLineOption -EditMode Emacs\nSet-PSReadLineKeyHandler -Chord 'Ctrl+F5' -Function AcceptAndGetNext\n";
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, body, None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        sh.type_line("Write-Output ('pre-' + 'one')\r");
        sh.expect(Mark::PromptStart);
        sh.type_line("Write-Output ('pre-' + 'two')\r");
        sh.expect(Mark::PromptStart);
        sh.settle();
        // Up twice recalls the first line; AcceptAndGetNext runs it and pre-fills the next prompt with the line after it.
        sh.session.write_input(b"\x1b[A".to_vec());
        sh.settle();
        sh.session.write_input(b"\x1b[A".to_vec());
        sh.settle();
        let before = sh.output.len();
        sh.session.write_input(b"\x1b[15;5~".to_vec());
        sh.expect(Mark::PromptStart);
        sh.settle();
        // The recalled line ran: the pre-fill came from AcceptAndGetNext, not from a key left on the line.
        let ran = String::from_utf8_lossy(&sh.output[before..]).into_owned();
        assert!(ran.contains("pre-one"), "{name}: {ran}");
        assert_eq!(
            resume_types(&st, &marker_line("prefilled").0),
            Err(TypingRefusal::Typed),
            "{name}: {}",
            sh.text()
        );
        sh.settle();
        assert!(!sh.text().contains("marker-prefilled-450"), "{name}: {}", sh.text());
    }
}

/// The note's section 6, case 9, and the criterion's "no pushed runspace" (review Important 3): entered into another
/// PowerShell of the same kind (Enter-PSHostProcess, no WinRM), the shell isn't at its own prompt, so Marshell refuses
/// before it sends any key; and its query key, sent there anyway, answers `no-pushed`. The other PowerShell is started
/// with -NoNewWindow, on this test's own console, so no window opens, and is stopped by its pid.
#[cfg(windows)]
#[test]
fn powershell_refuses_in_a_pushed_runspace() {
    use marshell_core::server::TypingRefusal;
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        sh.type_line(
            "$p = Start-Process (Get-Process -Id $PID).Path -ArgumentList '-NoProfile','-NonInteractive','-Command',\
             'Start-Sleep 60' -PassThru -NoNewWindow; $t = [Diagnostics.Stopwatch]::StartNew(); \
             while (-not (Get-PSHostProcessInfo -Id $p.Id -ErrorAction Ignore) -and $t.Elapsed.TotalSeconds -lt 15) \
             { Start-Sleep -Milliseconds 100 }; Enter-PSHostProcess -Id $p.Id\r",
        );
        sh.expect(Mark::Executed);
        sh.expect_text("[Process:");
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("pushed").0),
            Err(TypingRefusal::NotAtPrompt),
            "{name}: {}",
            sh.text()
        );
        // No key went before this one: the first answer at this tab.
        sh.session.write_input(b"\x1b[20;6~".to_vec());
        sh.expect(Mark::InputReply {
            seq: 1,
            state: "no-pushed".into(),
        });
        sh.type_line("exit\r");
        sh.expect(Mark::PromptStart);
        sh.type_line("Stop-Process -Id $p.Id\r");
        sh.expect(Mark::PromptStart);
        assert!(!sh.text().contains("marker-pushed-450"), "{name}: {}", sh.text());
    }
}

/// The owner's ruling 2 of 2026-12-10 (review Important 2): Marshell binds Ctrl+Shift+F9 to F12 only while each is
/// unbound or already its own. A chord the person's profile binds stays theirs at every prompt, and the prompt says
/// Marshell's keys aren't there; one they bind at a later prompt turns the next prompt's offer off, and stays theirs.
#[cfg(windows)]
#[test]
fn powershell_leaves_the_persons_own_chords_and_offers_no_keys() {
    use marshell_core::server::TypingRefusal;
    let taken = || Err::<(), _>(TypingRefusal::NoInput(Some("no-taken".into())));
    let mine =
        "Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F12' -ScriptBlock { [Console]::Write('<mine-' + 'F12>') }\n";
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, mine, None);
        sh.expect(Mark::PromptStart);
        sh.type_line("Write-Output ('second-' + 'prompt')\r");
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("taken").0),
            taken(),
            "{name}: {}",
            sh.text()
        );
        sh.session.write_input(b"\x1b[24;6~".to_vec());
        sh.expect_text("<mine-F12>");
    }
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        let (line, out) = marker_line("free");
        assert_eq!(resume_types(&st, &line), Ok(()), "{name}: {}", sh.text());
        sh.expect_text(&out);
        sh.expect(Mark::PromptStart);
        sh.type_line(
            "Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F9' -ScriptBlock { [Console]::Write('<mine-' + 'F9>') }\r",
        );
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("later").0),
            taken(),
            "{name}: {}",
            sh.text()
        );
        sh.session.write_input(b"\x1b[20;6~".to_vec());
        sh.expect_text("<mine-F9>");
    }
    // Review round 2, finding 1: a chord of two keys whose first is one of Marshell's (`Shift+Ctrl+F12,x`, as
    // PSReadLine lists it) is the person's too. Marshell binds nothing over its first key, and the chord still fires.
    let chord = "Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F12,x' \
                 -ScriptBlock { [Console]::Write('<mine-' + 'chord>') }\n";
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, chord, None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("chord").0),
            taken(),
            "{name}: {}",
            sh.text()
        );
        sh.session.write_input(b"\x1b[24;6~".to_vec());
        sh.session.write_input(b"x".to_vec());
        sh.expect_text("<mine-chord>");
    }
}

/// The note's section 6, case 8: once something replaces PSReadLine's `PSConsoleHostReadLine`, the next prompt says
/// Marshell's keys are gone, and Marshell sends no key.
#[cfg(windows)]
#[test]
fn powershell_without_its_line_editor_gets_no_key() {
    use marshell_core::server::TypingRefusal;
    for name in powershells() {
        let (mut sh, st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        sh.type_line("function global:PSConsoleHostReadLine { [Console]::ReadLine() }\r");
        sh.expect(Mark::PromptStart);
        sh.settle();
        let replies = sh
            .marks
            .lock()
            .unwrap()
            .iter()
            .filter(|m| matches!(m, Mark::InputReply { .. }))
            .count();
        assert_eq!(
            resume_types(&st, &marker_line("lost").0),
            Err(TypingRefusal::NoInput(Some("no-readline".into()))),
            "{name}: {}",
            sh.text()
        );
        sh.settle();
        let after = sh
            .marks
            .lock()
            .unwrap()
            .iter()
            .filter(|m| matches!(m, Mark::InputReply { .. }))
            .count();
        assert_eq!(replies, after, "{name}: no key went");
    }
}

/// A tab started while "Allow Marshell to Input" was off got no one-shot file: its prompt offers no keys, and the
/// refusal says to restart it.
#[cfg(windows)]
#[test]
fn powershell_started_with_the_toggle_off_is_refused() {
    use marshell_core::server::TypingRefusal;
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "");
        let home = tempfile::tempdir().unwrap();
        let st = typing_state(&sh, profile(name, ShellFamily::PowerShell), home.path());
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(
            resume_types(&st, &marker_line("off").0),
            Err(TypingRefusal::StartedOff),
            "{name}"
        );
    }
}

/// The note's section 6, case 10, on the handlers themselves: a stray accept key with nothing armed does nothing; an
/// armed line that changed is not run, and the accept takes it out, since no abort key follows an accept (the owner's
/// ruling 5, review Minor 4); abort with nothing armed does nothing; a one-shot file whose seq isn't the answer's own is
/// deleted and never inserted.
#[cfg(windows)]
#[test]
fn powershells_accept_key_runs_only_the_armed_line_unchanged() {
    const QUERY: &[u8] = b"\x1b[20;6~";
    const INSERT: &[u8] = b"\x1b[21;6~";
    const ACCEPT: &[u8] = b"\x1b[23;6~";
    const ABORT: &[u8] = b"\x1b[24;6~";
    let reply = |seq: u64, state: &str| Mark::InputReply {
        seq,
        state: state.into(),
    };
    for name in powershells() {
        let (mut sh, _st, _home) = input_pwsh(name, "", None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        let file = sh.input_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let armed = "Write-Output ('armed-' + (400+50))";
        sh.session.write_input(ACCEPT.to_vec());
        sh.expect(reply(1, "no-armed"));
        sh.session.write_input(QUERY.to_vec());
        sh.expect(reply(2, "ready"));
        // A file left for another answer: deleted unread.
        std::fs::write(&file, format!("9\n{armed}")).unwrap();
        sh.session.write_input(INSERT.to_vec());
        sh.expect(reply(3, "no-file"));
        assert!(!file.exists(), "{name}: a stale file is deleted unread");
        // The seq the insert's answer will carry, as Marshell writes it.
        std::fs::write(&file, format!("4\n{armed}")).unwrap();
        sh.session.write_input(INSERT.to_vec());
        sh.expect(reply(4, "inserted"));
        assert!(!file.exists(), "{name}: the file is deleted as it is read");
        // Something changes the armed line: accept runs nothing, takes the line out, and nothing stays armed.
        sh.session.write_input(b"x".to_vec());
        sh.session.write_input(ACCEPT.to_vec());
        sh.expect(reply(5, "no-changed"));
        sh.session.write_input(QUERY.to_vec());
        sh.expect(reply(6, "ready"));
        sh.session.write_input(ABORT.to_vec());
        sh.expect(reply(7, "no-armed"));
        sh.settle();
        assert!(!sh.text().contains("armed-450"), "{name}: {}", sh.text());
    }
}

/// Review round 3, Minor 1: a prompt drawn again inside the same ReadLine (`InvokePrompt`, as a profile's clock prompt
/// does on `OnIdle`) between Marshell's insert and its accept or abort keeps the armed line: the accept runs it, and the
/// abort takes it out. Dropping it there left Marshell's line on the prompt for the person's held keys to join. The
/// redraw is bound to Ctrl+Shift+F8 here, so it comes exactly between the keys.
#[cfg(windows)]
#[test]
fn powershell_keeps_the_armed_line_when_its_prompt_is_drawn_again() {
    const INSERT: &[u8] = b"\x1b[21;6~";
    const ACCEPT: &[u8] = b"\x1b[23;6~";
    const ABORT: &[u8] = b"\x1b[24;6~";
    const REDRAW: &[u8] = b"\x1b[19;6~";
    let reply = |seq: u64, state: &str| Mark::InputReply {
        seq,
        state: state.into(),
    };
    let redraw = "Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F8' \
                  -ScriptBlock { [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt() }\n";
    for name in powershells() {
        let (mut sh, _st, _home) = input_pwsh(name, redraw, None);
        sh.expect(Mark::PromptStart);
        sh.settle();
        let file = sh.input_file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Insert, the prompt drawn again, then abort: the line is taken out.
        let (line, out) = marker_line("aborted");
        std::fs::write(&file, format!("1\n{line}")).unwrap();
        sh.session.write_input(INSERT.to_vec());
        sh.expect(reply(1, "inserted"));
        sh.session.write_input(REDRAW.to_vec());
        sh.expect(Mark::PromptStart);
        sh.session.write_input(ABORT.to_vec());
        sh.expect(reply(2, "aborted"));
        // Insert, the prompt drawn again, then accept: the line runs.
        let (line, ran) = marker_line("redrawn");
        std::fs::write(&file, format!("3\n{line}")).unwrap();
        sh.session.write_input(INSERT.to_vec());
        sh.expect(reply(3, "inserted"));
        sh.session.write_input(REDRAW.to_vec());
        sh.expect(Mark::PromptStart);
        sh.session.write_input(ACCEPT.to_vec());
        sh.expect(reply(4, "accepted"));
        sh.expect_text(&ran);
        sh.settle();
        assert!(!sh.text().contains(&out), "{name}: {}", sh.text());
    }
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

/// The numbers of the prompts the window hears of (`CommandState::Prompt`, #554) as a tab's row folds `marks`: one for
/// each frame that shows a prompt.
#[cfg(windows)]
fn prompts_heard(marks: &[Mark]) -> Vec<u32> {
    let reg = marshell_core::registry::Registry::new();
    reg.reserve(
        "t",
        marshell_core::registry::Relaunch {
            profile_id: "test".into(),
            agent: None,
            cwd: String::new(),
            mode: None,
            name: "Test".into(),
            preset: None,
            elevated: false,
        },
    );
    let view = marshell_protocol::api::UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
    };
    let mut frames = reg.subscribe();
    frames.borrow_and_update();
    let mut heard = Vec::new();
    for mark in marks {
        reg.mark("t", mark.clone(), &view);
        if frames.has_changed().unwrap()
            && let marshell_protocol::api::CommandState::Prompt { number, .. } =
                &frames.borrow_and_update().sessions[0].command
        {
            heard.push(number.expect("a prompt has its number"));
        }
    }
    heard
}

/// Types `text` at the prompt as a person does, and waits until the shell has drawn it on its line and is quiet again.
/// Read off the screen, since ConPTY may put escape sequences between the characters.
#[cfg(windows)]
fn type_and_see(sh: &mut Shell, text: &str) {
    sh.session.write_input(text.as_bytes().to_vec());
    let deadline = Instant::now() + TIMEOUT;
    let drawn = |sh: &Shell| {
        let rows = sh.session.peek(30);
        rows.iter()
            .rfind(|row| !row.trim().is_empty())
            .is_some_and(|row| row.trim_end().ends_with(text))
    };
    while !drawn(sh) {
        assert!(Instant::now() < deadline, "{text:?} was never drawn: {}", sh.text());
        sh.read_some();
    }
    sh.settle();
}

/// Every entry of `prompts` (key presses or a line) brings `sh` to one new prompt, which the window hears of once, and
/// those of `redraws` and a resize bring none (#554). An entry is what is written, in one write or in several: each but
/// the last is on the shell's line before the next goes. `sh` has just started.
#[cfg(windows)]
fn hears_each_prompt_once(name: &str, sh: &mut Shell, prompts: &[&[&str]], redraws: &[&str]) {
    sh.expect(Mark::PromptStart);
    sh.settle();
    let mut want: Vec<u32> = vec![1];
    assert_eq!(prompts_heard(&shape_marks(sh)), want, "{name}: the first prompt");
    for keys in prompts {
        let (last, typed) = keys.split_last().unwrap();
        for text in typed {
            type_and_see(sh, text);
        }
        sh.session.write_input(last.as_bytes().to_vec());
        sh.expect(Mark::PromptStart);
        sh.settle();
        want.push(want.len() as u32 + 1);
        let marks = shape_marks(sh);
        assert_eq!(prompts_heard(&marks), want, "{name}: {keys:?} in {marks:?}");
    }
    for keys in redraws {
        let before = sh.output.len();
        sh.session.write_input(keys.as_bytes().to_vec());
        let deadline = Instant::now() + TIMEOUT;
        while sh.output.len() == before {
            assert!(Instant::now() < deadline, "{name}: {keys:?} drew nothing");
            sh.read_some();
        }
        sh.settle();
        let marks = shape_marks(sh);
        assert_eq!(prompts_heard(&marks), want, "{name}: {keys:?} in {marks:?}");
    }
    sh.session.resize(60, 20).unwrap();
    sh.settle();
    sh.session.resize(120, 40).unwrap();
    sh.settle();
    let marks = shape_marks(sh);
    assert_eq!(prompts_heard(&marks), want, "{name}: a resize in {marks:?}");
}

/// #554: an empty Enter, a Ctrl+C at an empty prompt and on a half-typed line, a command that ends at once and one that
/// clears the screen each bring Git Bash and cmd to one new prompt. Ctrl+L in bash draws the prompt again: its PS1's
/// plain A comes with no D. In cmd Ctrl+L is a character on the line.
#[cfg(windows)]
#[test]
fn git_bash_and_cmd_reach_a_new_prompt_for_each_enter_and_ctrl_c() {
    if let Some(bash) = bash() {
        let mut sh = Shell::start(profile(&bash, ShellFamily::Posix), |_| {});
        // "abc" and Ctrl+C are two writes on purpose: never join them. Git for Windows 2.56.1 (MSYS2 runtime 3.6.12, a
        // console-input regression since MSYS2's 3.6.10-4) half loses a Ctrl+C that comes within about 10 ms of a typed
        // key: bash prints `^C` and no new prompt comes. 2.55.0 (runtime 3.6.9) doesn't, and no person types that fast
        // (#583).
        let half_typed = ["abc", "\x03"];
        let prompts: [&[&str]; 6] = [&["\r"], &["\x03"], &half_typed, &["true\r"], &["true\r"], &["clear\r"]];
        hears_each_prompt_once("bash", &mut sh, &prompts, &["\x0c"]);
    } else {
        skipped("bash");
    }
    let mut sh = Shell::start(profile("cmd.exe", ShellFamily::Cmd), |_| {});
    let prompts: [&[&str]; 5] = [&["\r"], &["\x03"], &["abc\x03"], &["rem\r"], &["cls\r"]];
    hears_each_prompt_once("cmd", &mut sh, &prompts, &[]);
}

/// #554: the same in PowerShell 7 and Windows PowerShell 5.1. A prompt drawn again inside the same ReadLine runs the
/// `prompt` function too (Ctrl+L, and `InvokePrompt`, as a clock prompt calls it on `OnIdle`): it is the same line's,
/// so it sends its A with no D, and the window hears of no new prompt.
#[cfg(windows)]
#[test]
fn powershell_reaches_a_new_prompt_for_each_enter_and_ctrl_c_and_none_when_it_is_drawn_again() {
    let redraw = "Set-PSReadLineKeyHandler -Chord 'Ctrl+Shift+F8' \
                  -ScriptBlock { [Microsoft.PowerShell.PSConsoleReadLine]::InvokePrompt() }\n";
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, redraw);
        let prompts: [&[&str]; 6] = [
            &["\r"],
            &["\x03"],
            &["abc\x03"],
            &["$null\r"],
            &["$null\r"],
            &["clear\r"],
        ];
        hears_each_prompt_once(name, &mut sh, &prompts, &["\x0c", "\x1b[19;6~"]);
        // The line after a redraw is a new prompt again.
        let before = prompts_heard(&shape_marks(&sh)).len();
        sh.settle();
        sh.seen = sh.marks.lock().unwrap().len();
        sh.session.write_input(b"\r".to_vec());
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert_eq!(prompts_heard(&shape_marks(&sh)).len(), before + 1, "{name}");
    }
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

/// #538: a shell that marks its commands says so at its first prompt, before it has run any, and one that may send no
/// mark (bash on the DEBUG trap or whose PS0 isn't Marshell's, PowerShell without PSReadLine or with its reader replaced,
/// zsh or fish with Marshell's hook gone) doesn't: a program that runs in it would else never be shown.
#[test]
fn a_shell_says_at_its_first_prompt_whether_it_marks_its_commands() {
    let mut wrong = Vec::new();
    let mut check = |sh: &mut Shell, marks: bool, case: String| {
        sh.expect(Mark::PromptStart);
        assert!(!sh.session.ever_executed(), "{case}: {}", sh.text());
        if sh.session.marks_commands() != marks {
            wrong.push(format!("{case}: said {}", !marks));
        }
        if marks {
            // No command ends with an empty Enter, a Ctrl+C at the prompt or a prompt drawn again (Ctrl+L): the shell is
            // still believed after each, before its first command. Each key goes in once the prompt is drawn, which its
            // plain A says: bash prints that only once its prompt text's own programs are done.
            let drawn = |sh: &mut Shell, from: usize| {
                let deadline = Instant::now() + TIMEOUT;
                while !String::from_utf8_lossy(&sh.output[from..]).contains("\x1b]133;A") {
                    assert!(Instant::now() < deadline, "no prompt drawn: {}", sh.text());
                    sh.read_some();
                }
                sh.settle();
            };
            drawn(sh, 0);
            for (keys, new_prompt) in [("\r", true), ("\x03", true), ("\x0c", false)] {
                let from = sh.output.len();
                sh.type_line(keys);
                // Not its attested A: the shell whose PROMPT_COMMAND is gone sends no second one.
                if new_prompt {
                    drawn(sh, from);
                }
                sh.settle();
                if !sh.session.marks_commands() {
                    wrong.push(format!("{case}: no longer believed after {keys:?}"));
                }
            }
            // And its promise is kept.
            sh.type_line("echo kept\r");
            sh.expect(Mark::Executed);
        }
    };
    for (rc, marks) in [
        ("", true),
        // PROMPT_COMMAND as an array, which Marshell's hook ends as an element of its own.
        ("PROMPT_COMMAND=(:)\nPROMPT_COMMAND+=(:)\n", true),
        ("shopt -u promptvars\n", false),
        ("shopt -u promptvars\ntrap ':' DEBUG\n", false),
        ("PROMPT_COMMAND='shopt -u promptvars'\n", false),
        // A PS0 of the person's that Marshell can't write its part into.
        ("readonly PS0='mine '\n", false),
        // A hook that puts another after Marshell's at the first prompt, as bash-preexec does, and one that runs once and
        // takes PROMPT_COMMAND away, under `set -u`: PS0 still marks.
        ("PROMPT_COMMAND=('PROMPT_COMMAND+=(:)')\n", true),
        ("set -u\nPROMPT_COMMAND='unset PROMPT_COMMAND'\n", true),
        // bash prints PS0 to its stderr, and the prompt's marks to its stdout.
        ("exec 2>/dev/null\n", false),
    ] {
        let Some(mut sh) = bash_with_rc(rc) else {
            break;
        };
        check(&mut sh, marks, format!("bash, {rc:?}"));
    }
    for name in powershells() {
        for (profile, marks) in [
            ("", true),
            ("Remove-Module PSReadLine\n", false),
            // A restricted language mode set after Marshell's script loaded: its functions keep their own mode, C included.
            // Set once: a prompt that sets it again as Ctrl+L draws it would do so inside Marshell's own reader, and the C
            // of that one line never comes.
            (
                "function global:prompt { if (-not $global:limited) { $global:limited = 1; \
                 $ExecutionContext.SessionState.LanguageMode = 'ConstrainedLanguage' }; '> ' }\n",
                true,
            ),
            // A prompt whose own text replaces the reader, as a late theme or tool does: the very prompt it is drawn at.
            (
                "function global:prompt { function global:PSConsoleHostReadLine { [Console]::ReadLine() }; '> ' }\n",
                false,
            ),
        ] {
            let mut sh = pwsh_with_profile(name, profile);
            check(&mut sh, marks, format!("{name}, {profile:?}"));
        }
    }
    // zsh and fish, as they come and with a hook of the person's that takes Marshell's off (skipped where not installed).
    for (name, rc, text, marks) in [
        ("zsh", ".zshrc", "", true),
        (
            "zsh",
            ".zshrc",
            "unhook() { preexec_functions=(); }\nprecmd_functions+=(unhook)\n",
            false,
        ),
        // A hook of the person's beside Marshell's changes nothing.
        ("zsh", ".zshrc", "mine() { :; }\npreexec_functions+=(mine)\n", true),
        ("fish", ".config/fish/config.fish", "", true),
        (
            "fish",
            ".config/fish/config.fish",
            "function unhook --on-event fish_prompt; functions -e __marshell_preexec; end\n",
            false,
        ),
    ] {
        if !command_on_path(name) {
            skipped(name);
            continue;
        }
        let mut sh = Shell::start(profile(name, ShellFamily::Posix), |home| {
            let rc = home.join(rc);
            std::fs::create_dir_all(rc.parent().unwrap()).unwrap();
            std::fs::write(rc, text).unwrap();
        });
        check(&mut sh, marks, format!("{name}, {text:?}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// #538, review round 2: when the reader fails, PowerShell reads the line itself, past Marshell's wrapper, and no mark
/// comes. The shell takes its promise back at that prompt, before the first command runs, and makes none at the next.
#[test]
fn a_powershell_whose_reader_fails_takes_its_promise_back() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "function global:PSConsoleHostReadLine { throw 'no reader' }\n");
        sh.expect(Mark::PromptStart);
        // The reader fails only once the prompt is drawn, which can be a while after it on a busy PC. Nothing is typed yet.
        let deadline = Instant::now() + TIMEOUT;
        while sh.session.marks_commands() {
            assert!(
                Instant::now() < deadline,
                "{name} never took its first prompt's promise back: {}",
                sh.text()
            );
            sh.read_some();
        }
        sh.settle();
        sh.type_line("'ran-' + 'it'\r");
        sh.expect_text("ran-it");
        sh.settle();
        let text = sh.text();
        assert!(
            !sh.session.ever_executed(),
            "{name} marked it, so this tests nothing: {text}"
        );
        assert!(!sh.session.marks_commands(), "{name}, after a command: {text}");
    }
}

/// #538, the owner's answer of 2026-12-25: a PowerShell whose profile sends `[Console]::Out` elsewhere promises a mark that
/// never comes, at every prompt. Its first command's end, with no start seen, ends the belief for the shell's life: no
/// later prompt's promise, an empty Enter's included, brings it back.
#[test]
fn a_powershell_whose_marks_never_come_is_no_longer_believed_once_a_command_ends() {
    for name in powershells() {
        let mut sh = pwsh_with_profile(name, "[Console]::SetOut([IO.TextWriter]::Null)\n");
        sh.expect(Mark::PromptStart);
        sh.settle();
        assert!(
            sh.session.marks_commands(),
            "{name}: it promised nothing: {}",
            sh.text()
        );
        let mut believed = Vec::new();
        for (keys, code) in [("$null\r", Some(0)), ("\r", None), ("$null\r", Some(0))] {
            sh.type_line(keys);
            sh.expect(Mark::Finished(code));
            sh.expect(Mark::PromptStart);
            sh.settle();
            if sh.session.marks_commands() {
                believed.push(keys);
            }
        }
        assert!(
            !sh.session.ever_executed(),
            "{name} marked a command, so this tests nothing: {}",
            sh.text()
        );
        assert_eq!(believed, [""; 0], "{name}: still believed after these: {}", sh.text());
    }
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
