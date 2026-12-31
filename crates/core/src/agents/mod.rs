//! One module per agent CLI. Each holds that agent's own JSON; the code around it stays vendor-neutral.

pub mod account;
pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod common;
pub mod distro;
pub mod identify;
pub mod install;
pub mod manifest;
pub mod own;
pub mod presets;
pub mod recognised;
pub mod settings_view;
pub mod skill;

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A row phrase of `harness`'s as it reads inside a sentence ("Stopped: sign-in failed."): StackADE's own lines in
/// sentence case, a name keeping its capitals. Any other text, the harness's own included, is never recased. Only Claude
/// Code's error lines are StackADE's own among the phrases a sentence holds: Codex sends no error, and Antigravity's is
/// its own text, even one that reads like Claude Code's lines ("Server Error").
pub fn phrase_in_sentence<'a>(harness: Option<&str>, phrase: &'a str) -> &'a str {
    match harness {
        Some("claude") => claude::status::error_in_sentence(phrase).unwrap_or(phrase),
        _ => phrase,
    }
}

/// The supported harness that calls itself `app` in its status reports (OSC 7501, `pty::status`), by its exact name. As
/// each sent it on 2026-12-31: Claude Code 2.1.358 and Codex CLI 0.180.0
/// (`docs/research/2026-12-31-claude-code-waits.md`, `2026-12-31-codex-waits.md`), and Antigravity
/// (`2026-12-31-antigravity-reports-live-check.md`).
pub fn of_status_app(app: &str) -> Option<&'static str> {
    match app {
        "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "antigravity" => Some("antigravity"),
        _ => None,
    }
}

/// What a row says of the permission wait that `harness` reports in its output under `id`, where the harness's own ids tell
/// more than the report's kind: only Codex CLI's do. Claude Code asks to trust a folder on its root record, which has none.
pub fn permission_words(harness: &str, id: Option<&str>) -> Option<&'static str> {
    match harness {
        "codex" => codex::status::startup_words(id?),
        _ => None,
    }
}

/// Whether hook event `body` of `harness` says that it queues a question for the person while its turn goes on. Only Codex
/// CLI does: Claude Code's question holds the turn, and Antigravity's hooks tell of none.
pub fn queues_question(harness: &str, body: &serde_json::Value) -> bool {
    harness == "codex" && codex::status::queues_question(body)
}

/// Whether only the reports of `harness` say how its turn ended (`registry::reported_end`). Antigravity's do: a turn cut
/// short has no hook, and its `Stop` comes while a subagent still works, or right before it asks for a review.
pub fn reports_its_ends(harness: Option<&str>) -> bool {
    harness == Some("antigravity")
}

/// What hook event `body` of `harness` says of a plan that its turn may leave in the harness's own side panel, and of which
/// turn it is (`registry::plan`). Only Claude Code has such a panel with nothing that tells of its wait: Codex CLI has none,
/// and Antigravity reports its plan's review.
pub fn plan_panel(
    harness: &str,
    body: &serde_json::Value,
) -> Option<(claude::panel::Wrote, Option<claude::panel::Turn>)> {
    let wrote = (harness == "claude").then(|| claude::panel::wrote(body)).flatten()?;
    Some((wrote, claude::panel::Turn::of(body)))
}

/// Runs `<exe> --version` and returns stdout. The process is killed after `timeout`.
pub fn run_version_text(exe: &Path, timeout: Duration) -> Option<String> {
    let mut cmd = Command::new(exe);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // Read on its own thread, so a full pipe cannot hold the child past the deadline.
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut out);
        out
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    // After a kill the reader is left alone: a grandchild may still hold the pipe open.
    if !status?.success() {
        return None;
    }
    let out = reader.join().ok()?;
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// Runs `<exe> <args>` with no stdin and returns its exit code and its stdout then stderr, joined. The process and
/// whatever it started are ended after `timeout`, which gives `None`, as does a program that can't start.
pub fn run_capture(exe: &Path, args: &[&str], timeout: Duration) -> Option<(i32, String)> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    let (code, stdout, stderr) = run_bounded(cmd, timeout)?;
    let mut text = String::from_utf8_lossy(&stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&stderr));
    Some((code, text))
}

/// Runs `cmd` with no stdin and no console window, and returns its exit code, stdout and stderr. `timeout` bounds the
/// whole call: the wait for the child, and then the wait for its pipes, which a grandchild that outlives the child may
/// keep open. When it passes, the child and the processes it started are ended and the result is `None`, not the
/// bytes read so far: a half-read answer is not one the callers can use. `None` too when the program can't start.
pub(crate) fn run_bounded(cmd: Command, timeout: Duration) -> Option<(i32, Vec<u8>, Vec<u8>)> {
    match run_bounded_with(cmd, timeout, None, usize::MAX) {
        Bounded::Done(code, stdout, stderr) => Some((code, stdout, stderr)),
        Bounded::NotStarted | Bounded::Deadline | Bounded::TooMuch => None,
    }
}

/// How `run_bounded_with` ended.
#[derive(Debug)]
pub(crate) enum Bounded {
    /// The program couldn't start.
    NotStarted,
    /// The deadline passed. The child and what it started are ended.
    Deadline,
    /// Standard output and standard error together went over `max_bytes`. The child and what it started are ended.
    TooMuch,
    /// The exit code, standard output and standard error.
    Done(i32, Vec<u8>, Vec<u8>),
}

/// `run_bounded`, with `input` for standard input and a cap on the output. `input` is written on its own thread and
/// standard input is then closed; with `None` it is the null device. Past `max_bytes` of standard output and standard
/// error together, nothing more is read and the child and what it started are ended, as at the deadline.
pub(crate) fn run_bounded_with(
    mut cmd: Command,
    timeout: Duration,
    input: Option<Vec<u8>>,
    max_bytes: usize,
) -> Bounded {
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    cmd.stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let Ok(mut child) = cmd.spawn() else {
        return Bounded::NotStarted;
    };
    let tree = crate::job::ProcessTree::adopt(&child);
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        tree.kill(&mut child);
        let _ = child.wait();
        return Bounded::NotStarted;
    };
    if let Some(input) = input {
        let Some(mut stdin) = child.stdin.take() else {
            tree.kill(&mut child);
            let _ = child.wait();
            return Bounded::NotStarted;
        };
        // On its own thread, so a child that doesn't read can't hold the caller past the deadline. The pipe is
        // closed when the thread ends, which tells the child its input is complete. A child that stops reading (or
        // is killed) ends the write with an error, which is not the caller's concern.
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
            let _ = stdin.flush();
        });
    }
    // Each pipe is read on its own thread, so a full pipe cannot hold the child past the deadline. The thread sends
    // its bytes when the pipe closes, which lets the caller wait for them with a deadline. The two threads share one
    // count of the bytes read: past `max_bytes` both stop and `over` is set, which the caller sees within a poll.
    let total = Arc::new(AtomicUsize::new(0));
    let over = Arc::new(AtomicBool::new(false));
    let read = |mut pipe: Box<dyn Read + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        let (total, over) = (Arc::clone(&total), Arc::clone(&over));
        std::thread::spawn(move || {
            let mut out = Vec::new();
            let mut buf = [0u8; 8192];
            loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                    Ok(n) => {
                        if total.fetch_add(n, Ordering::SeqCst).saturating_add(n) > max_bytes {
                            over.store(true, Ordering::SeqCst);
                            break;
                        }
                        out.extend_from_slice(&buf[..n]);
                    }
                }
            }
            let _ = tx.send(out);
        });
        rx
    };
    let out_rx = read(Box::new(stdout));
    let err_rx = read(Box::new(stderr));
    let deadline = Instant::now() + timeout;
    let status = loop {
        if over.load(Ordering::SeqCst) {
            tree.kill(&mut child);
            let _ = child.wait();
            return Bounded::TooMuch;
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                tree.kill(&mut child);
                let _ = child.wait();
                // The readers are left alone: they end once the killed processes have closed the pipes.
                return Bounded::Deadline;
            }
        }
    };
    // The child is gone, but a grandchild may still hold a pipe open. Past the deadline, end it, so the readers end too.
    let take = |rx: &std::sync::mpsc::Receiver<Vec<u8>>| {
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()
    };
    let stdout = take(&out_rx);
    let stderr = take(&err_rx);
    if over.load(Ordering::SeqCst) {
        tree.kill(&mut child);
        return Bounded::TooMuch;
    }
    let (Some(stdout), Some(stderr)) = (stdout, stderr) else {
        tree.kill(&mut child);
        return Bounded::Deadline;
    };
    Bounded::Done(status.code().unwrap_or(-1), stdout, stderr)
}

/// The first version-shaped token, with an optional leading `v` removed and a suffix kept.
pub fn parse_any_version(stdout: &str) -> Option<String> {
    use std::sync::LazyLock;
    static VERSION: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[0-9]+\.[0-9]+\.[0-9]+").expect("valid version pattern"));
    stdout.split_whitespace().find_map(|token| {
        let token = token.strip_prefix('v').unwrap_or(token);
        VERSION.is_match(token).then(|| token.to_string())
    })
}

/// Variables that identify the Claude Code session StackADE itself may have been started from;
/// user settings such as `CLAUDE_CODE_GIT_BASH_PATH` are not in it.
pub const INHERITED_MARKERS: &[&str] = &[
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_SSE_PORT",
    "CLAUDE_PID",
];

use crate::hooks::holds::PendingPermission;
use serde_json::Value;
use stackade_protocol::hook::{PermissionDecision, PermissionView};

/// Whether StackADE can show and answer this agent's permission requests.
pub fn supports_permissions(agent: &str) -> bool {
    matches!(agent, "claude" | "codex" | "antigravity")
}

/// A held request's card, when its agent is known and it belongs to a tab.
pub fn permission_view(p: &PendingPermission) -> Option<PermissionView> {
    p.tab.as_ref()?;
    if !supports_permissions(&p.agent) {
        return None;
    }
    match p.agent.as_str() {
        "claude" => claude::request::view(p),
        "codex" => codex::request::view(p),
        "antigravity" => antigravity::request::view(p),
        _ => None,
    }
}

/// The hook output that carries `decision` back to `agent`, or why it can't.
pub fn permission_output(agent: &str, decision: &PermissionDecision, request: &Value) -> Result<Value, &'static str> {
    match agent {
        "claude" => claude::permission_output(decision, request),
        "codex" => codex::request::permission_output(decision, request),
        "antigravity" => antigravity::request::permission_output(decision, request),
        _ => Err("This agent can't take a decision yet."),
    }
}

/// The files this event says `agent`'s file tool wrote, as that CLI gave them. Empty for any other event, for a call
/// the event says failed, and for an agent that isn't one of the three.
pub fn written(agent: &str, body: &Value) -> Vec<String> {
    match agent {
        "claude" => claude::writes::written(body),
        "codex" => codex::writes::written(body),
        "antigravity" => antigravity::writes::written(body),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::INHERITED_MARKERS;

    #[test]
    fn parse_any_version_reads_common_shapes() {
        for (input, want) in [
            ("codex-cli 0.47.0", Some("0.47.0")),
            ("v1.2.3", Some("1.2.3")),
            ("2.1.302 (Claude Code)", Some("2.1.302")),
            ("0.1.0-alpha.2", Some("0.1.0-alpha.2")),
            ("hello", None),
            ("", None),
            ("tool 1.2 nope v3.4.5 6.7.8", Some("3.4.5")),
        ] {
            assert_eq!(super::parse_any_version(input).as_deref(), want, "{input}");
        }
    }

    #[test]
    fn markers_name_the_session_identity_only() {
        assert_eq!(
            INHERITED_MARKERS,
            [
                "CLAUDECODE",
                "CLAUDE_CODE_ENTRYPOINT",
                "CLAUDE_CODE_CHILD_SESSION",
                "CLAUDE_CODE_SESSION_ID",
                "CLAUDE_CODE_SESSION_ATTENDED",
                "CLAUDE_CODE_MESSAGING_SOCKET",
                "CLAUDE_CODE_MESSAGING_TOKEN",
                "CLAUDE_CODE_EXECPATH",
                "CLAUDE_CODE_SSE_PORT",
                "CLAUDE_PID",
            ]
        );
        assert!(!INHERITED_MARKERS.contains(&"CLAUDE_CODE_GIT_BASH_PATH"));
        assert!(!INHERITED_MARKERS.contains(&"CLAUDE_CODE_USE_BEDROCK"));
    }

    #[cfg(windows)]
    mod tree {
        use std::path::Path;
        use std::time::{Duration, Instant};

        /// Long enough for a cold PowerShell to start and write its PID on a loaded CI runner (5 s wasn't).
        const TREE_TIMEOUT: Duration = Duration::from_secs(20);

        fn pid_alive(pid: u32) -> bool {
            let out = std::process::Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
                .output()
                .expect("tasklist runs");
            String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
        }

        /// Fails unless `pid` has left the process list within 5 s. Ending a process returns before its PID is gone
        /// from the list, so one look right after the timeout can still see it (issue #115).
        fn assert_gone_soon(pid: u32) {
            let started = Instant::now();
            while pid_alive(pid) {
                assert!(
                    started.elapsed() < Duration::from_secs(5),
                    "the grandchild {pid} outlived the timeout: still in the process list {:?} after it",
                    started.elapsed()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        /// The args of a `cmd.exe /c powershell ...` tree: the grandchild writes its PID to `pid_file`, then sleeps 60 s
        /// (so a failed test leaves nothing behind for long).
        fn sleeper_args(pid_file: &Path) -> Vec<String> {
            let script = format!(
                "$PID | Set-Content -LiteralPath '{}'; Start-Sleep 60",
                pid_file.display()
            );
            ["/c", "powershell", "-NoProfile", "-Command"]
                .into_iter()
                .map(String::from)
                .chain([script])
                .collect()
        }

        fn grandchild_pid(pid_file: &Path) -> u32 {
            std::fs::read_to_string(pid_file)
                .expect("the grandchild wrote its PID before the timeout")
                .trim()
                .parse()
                .expect("a PID")
        }

        #[test]
        fn run_capture_gives_up_when_a_grandchild_holds_the_pipe_after_the_child_exits() {
            let started = Instant::now();
            // `start /b` returns at once and leaves ping running with the inherited pipes.
            let got = super::super::run_capture(
                Path::new("cmd.exe"),
                &["/c", "start", "/b", "ping", "-n", "20", "127.0.0.1"],
                Duration::from_secs(2),
            );
            assert!(got.is_none(), "{got:?}");
            assert!(started.elapsed() < Duration::from_secs(8), "{:?}", started.elapsed());
        }

        #[test]
        fn run_capture_timeout_ends_the_whole_process_tree() {
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("pid.txt");
            let args = sleeper_args(&pid_file);
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            let got = super::super::run_capture(Path::new("cmd.exe"), &args, TREE_TIMEOUT);
            assert!(got.is_none(), "{got:?}");
            assert_gone_soon(grandchild_pid(&pid_file));
        }

        #[test]
        fn run_bounded_timeout_ends_the_whole_process_tree() {
            let dir = tempfile::tempdir().unwrap();
            let pid_file = dir.path().join("pid.txt");
            let mut cmd = std::process::Command::new("cmd.exe");
            cmd.args(sleeper_args(&pid_file));
            assert!(super::super::run_bounded(cmd, TREE_TIMEOUT).is_none());
            assert_gone_soon(grandchild_pid(&pid_file));
        }

        #[test]
        fn run_bounded_returns_the_code_and_both_streams() {
            let mut cmd = std::process::Command::new("cmd.exe");
            cmd.args(["/c", "echo out& echo err 1>&2& exit 3"]);
            let (code, out, err) = super::super::run_bounded(cmd, Duration::from_secs(10)).unwrap();
            assert_eq!(code, 3);
            assert!(String::from_utf8_lossy(&out).contains("out"));
            assert!(String::from_utf8_lossy(&err).contains("err"));
        }
    }
}
