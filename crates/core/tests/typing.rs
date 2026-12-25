//! "Allow Marshell to Input" (ADR 0007, #411, #450): Marshell types a line and runs it only at a plain shell's own
//! attested prompt that offers Marshell's input keys, with the toggle on, for a listed feature, and never through a token
//! route.
//!
//! The shell is a stand-in: the fake agent's `attested-prompt` mode prints the attested D mark, the offer and the A with
//! the tab's nonce, answers Marshell's input keys as Marshell's script does, and logs every other byte typed to it and
//! each line it runs. Windows only: the gate reads the shell's process tree, which it can read only there (elsewhere it
//! refuses).
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::pty::{Pull, Session, ShellState, SpawnNonce, SpawnSpec, TypingFault};
use marshell_core::registry::Relaunch;
use marshell_core::server::{AppState, TypingRefusal, router};
use marshell_protocol::api::{InputFeature, LiveState, LiveStatus, Profile, ShellFamily, TypedNotice};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const NONCE: &str = "0123456789abcdef0123456789abcdef";
/// The `ssh` stand-in's name, and the program name the gate is told is `ssh`: never `ssh.exe`.
const SSH: &str = "ssh-marshell-test";
/// The stand-in shell's program name, which the gate is told is an integrated shell's (`AppState::with_test_shell`):
/// never `bash.exe` or `pwsh.exe`. The gate takes only a shell of the integration's program file.
const SHELL: &str = "shell-marshell-test";
const LINE: &str = "cd 'C:\\a b'";

struct Tab {
    st: AppState,
    session: Arc<Session>,
    typed: PathBuf,
    _home: tempfile::TempDir,
    _folder: tempfile::TempDir,
}

impl Drop for Tab {
    fn drop(&mut self) {
        // Stops the stand-in and what it started, by the session's own process tree.
        self.session.force_kill();
    }
}

impl Tab {
    /// What reached the shell's input after `wait`.
    fn typed_after(&self, wait: Duration) -> Vec<u8> {
        std::thread::sleep(wait);
        std::fs::read(&self.typed).unwrap_or_default()
    }

    /// Waits until the file holds `len` bytes, for up to five seconds.
    fn typed(&self, len: usize) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let got = std::fs::read(&self.typed).unwrap_or_default();
            if got.len() >= len || Instant::now() > deadline {
                return got;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// A tab running the stand-in shell, at its attested prompt, with `extra` after its nonce (`before` or `after` and a
/// program to start). `elevated` marks it an administrator tab. The toggle is on, and the tab's profile is a POSIX
/// shell's.
fn tab_with(extra: impl FnOnce(&Path) -> Vec<String>, elevated: bool) -> Tab {
    tab_spawned(extra, elevated, None, Some(ShellFamily::Posix))
}

/// The tab's profile, which names the shell's family: the stand-in's own program file is no shell's.
const PROFILE: &str = "stand-in";

/// `tab_with`, the nonce carried into WSL by `wslenv` as a WSL tab's is (`SpawnNonce::wslenv`), and the tab's profile
/// (`PROFILE`) of `family`: none at all with `None`.
fn tab_spawned(
    extra: impl FnOnce(&Path) -> Vec<String>,
    elevated: bool,
    wslenv: Option<&str>,
    family: Option<ShellFamily>,
) -> Tab {
    tab_answering_within(extra, elevated, wslenv, family, None)
}

/// `tab_spawned`, and with `answer_timeout` the shell has that long to answer each input key, not the core's own time.
fn tab_answering_within(
    extra: impl FnOnce(&Path) -> Vec<String>,
    elevated: bool,
    wslenv: Option<&str>,
    family: Option<ShellFamily>,
    answer_timeout: Option<Duration>,
) -> Tab {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let folder = tempfile::tempdir().unwrap();
    std::fs::copy(
        env!("CARGO_BIN_EXE_fake-agent"),
        folder.path().join(format!("{SSH}.exe")),
    )
    .unwrap();
    let shell = folder.path().join(format!("{SHELL}.exe"));
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), &shell).unwrap();
    let profiles = family
        .map(|family| Profile {
            id: PROFILE.into(),
            name: "Stand-in".into(),
            command: vec![shell.to_string_lossy().into_owned()],
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: true,
        })
        .into_iter()
        .collect();
    let st = AppState::new(
        common::TOKEN.into(),
        common::PORT,
        vec![common::ORIGIN.into()],
        home.path().to_path_buf(),
        profiles,
    )
    .with_ssh(SSH)
    .with_test_shell(SHELL);
    let st = match answer_timeout {
        Some(timeout) => st.with_answer_timeout(timeout),
        None => st,
    };
    st.typist_for_tests().set_allow_input(true).unwrap();
    let typed = folder.path().join("typed.log");
    let mut argv = vec![
        shell.to_string_lossy().into_owned(),
        "attested-prompt".into(),
        typed.to_string_lossy().into_owned(),
        NONCE.into(),
    ];
    argv.extend(extra(folder.path()));
    // The one-shot file under the scratch home's `run`, as the core names one for a tab started with the toggle on.
    let input_file = home.path().join("run").join("input-t1");
    let spec = SpawnSpec {
        argv,
        cwd: Some(folder.path().to_path_buf()),
        env: vec![("MARSHELL_INPUT_FILE".into(), input_file.to_string_lossy().into_owned())],
        env_remove: vec![],
        env_strip: None,
        cols: 80,
        rows: 24,
        on_exit: None,
        on_mark: None,
        record: None,
        classify: None,
        initial_command: None,
        nonce: Some(SpawnNonce {
            value: NONCE.into(),
            wslenv: wslenv.map(str::to_string),
            input_file: Some(input_file),
        }),
        wslenv: vec![],
    };
    let session = if elevated {
        Session::spawn_marked_elevated_for_tests("t1".into(), spec).unwrap()
    } else {
        Session::spawn("t1".into(), spec).unwrap()
    };
    session.attach();
    // A row, as every tab has: the gate refuses a terminal without one, and reads its state, pause, harness and holds.
    st.registry().reserve(
        "t1",
        Relaunch {
            profile_id: PROFILE.into(),
            agent: None,
            cwd: folder.path().to_string_lossy().into_owned(),
            mode: None,
            name: "Shell".into(),
            preset: None,
            elevated,
        },
    );
    st.insert_session(session.clone());
    let tab = Tab {
        st,
        session,
        typed,
        _home: home,
        _folder: folder,
    };
    // The prompt is read, and the stand-in reads its input.
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut cursor = 0;
    let mut text = String::new();
    loop {
        if let Pull::Data { seq, bytes } = tab.session.pull(cursor, 64 * 1024) {
            cursor = seq + bytes.len() as u64;
            tab.session.ack(cursor);
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
        if text.contains("prompt-ready") && tab.session.shell_state() == Some(ShellState::Prompt) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the stand-in never came to its prompt: {text:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    tab
}

fn tab() -> Tab {
    tab_with(|_| Vec::new(), false)
}

fn sleeper() -> Vec<String> {
    vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()]
}

fn api(method: &str, path: &str, body: serde_json::Value) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{}", common::PORT))
        .header(header::AUTHORIZATION, format!("Bearer {}", common::TOKEN))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap()
}

/// What the stand-in logs when it runs `LINE`.
fn ran() -> Vec<u8> {
    format!("ran:{LINE}\n").into_bytes()
}

/// #450: the shell answers ready, takes the line from the one-shot file through its own editor, and runs it on
/// Marshell's accept key; the file is gone once read.
#[test]
fn a_shell_at_its_attested_prompt_takes_the_line_through_its_input_keys() {
    let tab = tab();
    let mut notices = tab.st.typed_notices();
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Ok(())
    );
    assert_eq!(tab.typed(ran().len()), ran());
    assert!(!tab._home.path().join("run").join("input-t1").exists());
    assert_eq!(
        notices.try_recv().unwrap(),
        TypedNotice {
            tab_id: "t1".into(),
            feature: InputFeature::ResumeHarness,
            line: LINE.into(),
        }
    );
}

/// Collects what a `tracing` subscriber writes, as `diagnostics.rs` does.
#[derive(Clone, Default)]
struct Capture(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
    type Writer = Self;

    fn make_writer(&'a self) -> Self {
        self.clone()
    }
}

/// Fix round 2, finding 6: each write logs a line naming the tab and the feature, beside its event. Never the typed line:
/// it holds a folder, and a log carries no user name.
#[test]
fn each_write_logs_a_line_without_the_typed_text() {
    let tab = tab();
    let (capture, _subscriber) = capture_logs();
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Ok(())
    );
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    let lines: Vec<&str> = text.lines().filter(|l| l.contains("Marshell typed a line")).collect();
    assert_eq!(lines.len(), 1, "{text}");
    assert!(lines[0].contains("t1") && lines[0].contains("ResumeHarness"), "{text}");
    assert!(!text.contains("a b"), "{text}");
}

/// What this thread logs from now until the guard drops.
fn capture_logs() -> (Capture, tracing::subscriber::DefaultGuard) {
    // A process-wide subscriber that drops everything, so a log call's cached "disabled" answer from another test's
    // thread can't hide the line from this thread's own (`diagnostics.rs`, `keep_log_calls_enabled`).
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let global = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(std::io::sink)
            .finish();
        let _ = tracing::subscriber::set_global_default(global);
    });
    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .without_time()
        .with_max_level(tracing::Level::DEBUG)
        .with_writer(capture.clone())
        .finish();
    (capture, tracing::subscriber::set_default(subscriber))
}

/// The owner's ruling 5 (2026-12-10, review Important 1): the shell ran Marshell's line on the accept key and never
/// answered it. The write says the line may have run, and is logged and noticed all the same; no abort key follows the
/// accept, so nothing of Marshell's reaches what that line started.
#[test]
fn an_unanswered_accept_may_have_run_and_is_still_logged_and_noticed() {
    let tab = tab_answering_within(
        |_| vec!["accept-silent".to_string()],
        false,
        None,
        Some(ShellFamily::Posix),
        Some(Duration::from_millis(1500)),
    );
    let mut notices = tab.st.typed_notices();
    let (capture, _subscriber) = capture_logs();
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::MayHaveRun)
    );
    assert_eq!(
        TypingRefusal::MayHaveRun.text(),
        "The shell didn't answer; the line may have run."
    );
    assert_eq!(notices.try_recv().unwrap().line, LINE);
    let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
    assert!(text.contains("may have run") && text.contains("t1"), "{text}");
    // The stand-in logs `abort` for an abort key: none came.
    assert_eq!(tab.typed_after(Duration::from_millis(500)), ran());
}

/// #443, review round 2, Important: a write that panics once its keys went (here just after the accept key, by a test's
/// fault) may have run the line, so the window gets `MayHaveRun` and the tab its notice, once, as ruling 5's unanswered
/// accept does (ADR 0007, "Always visible"). The tab recovers: the person's next key reaches the shell, and the next
/// write at that prompt is refused with its sentence, since Marshell's line may still be running.
#[test]
fn a_write_that_panics_after_its_keys_went_may_have_run_and_is_noticed_once() {
    let tab = tab_with(|_| vec!["no-run".to_string()], false);
    let mut notices = tab.st.typed_notices();
    tab.session.fail_typing_for_tests(TypingFault::AfterAccept);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::MayHaveRun)
    );
    assert_eq!(notices.try_recv().unwrap().line, LINE);
    assert!(notices.try_recv().is_err(), "one notice");
    assert_eq!(tab.typed(ran().len()), ran());
    tab.session.write_input(b"x".to_vec());
    let want = [ran(), b"x".to_vec()].concat();
    assert_eq!(tab.typed(want.len()), want);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Pending)
    );
}

/// #443, review round 2, Important: a write that panics before any key went (a poisoned lock, a failed step) typed
/// nothing, so the window gets a plain refusal and the tab no notice. The tab recovers: the next write goes in.
#[test]
fn a_write_that_panics_before_any_key_types_nothing_and_is_not_noticed() {
    let tab = tab();
    let mut notices = tab.st.typed_notices();
    tab.session.fail_typing_for_tests(TypingFault::BeforeKeys);
    let refused = tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE);
    assert_eq!(refused, Err(TypingRefusal::Failed));
    assert!(notices.try_recv().is_err(), "no notice");
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Ok(())
    );
    assert_eq!(tab.typed(ran().len()), ran());
    assert_eq!(notices.try_recv().unwrap().line, LINE);
}

/// Review round 3, Minor 1: the shell draws its prompt again between Marshell's insert and its accept (a clock prompt's
/// `InvokePrompt`). An accept it then answers `accepted` ran the line: done, logged and noticed. One it refuses, other than
/// for a changed line, can't say where Marshell's line went: it may have run, and is logged and noticed all the same,
/// never "the shell isn't at its prompt" with nothing in the log. No abort key follows either.
#[test]
fn an_accept_after_the_prompt_was_drawn_again_is_logged_and_noticed() {
    for (state, want) in [("accepted", Ok(())), ("no-armed", Err(TypingRefusal::PromptMoved))] {
        let tab = tab_answering_within(
            |_| vec!["accept-redrawn".to_string(), state.to_string()],
            false,
            None,
            Some(ShellFamily::Posix),
            None,
        );
        let mut notices = tab.st.typed_notices();
        let (capture, _subscriber) = capture_logs();
        assert_eq!(
            tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
            want,
            "{state}"
        );
        assert_eq!(notices.try_recv().unwrap().line, LINE, "{state}");
        let text = String::from_utf8(capture.0.lock().unwrap().clone()).unwrap();
        let logged = if state == "accepted" { "ran it" } else { "may have run" };
        assert!(text.contains(logged) && text.contains("t1"), "{state}: {text}");
        // The stand-in logs `abort` for an abort key: none came.
        let typed = tab.typed_after(Duration::from_millis(500));
        assert!(!String::from_utf8_lossy(&typed).contains("abort"), "{state}: {typed:?}");
    }
}

/// Review finding 1 of #411: a line that already holds text (a token holder's `/input`, or the person's own half-typed
/// command) would run with Marshell's line. Input to the tab since the shell's prompt refuses before any key goes (the
/// owner's ruling 2 of 2026-12-12), and nothing goes in; text typed ahead of the prompt is the shell's own answer's
/// (`no-buffer`, `shell_integration.rs`).
#[tokio::test]
async fn text_typed_at_the_prompt_since_the_last_command_is_refused() {
    let tab = tokio::task::spawn_blocking(tab).await.unwrap();
    let app = router(tab.st.clone());
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions/t1/input", serde_json::json!({ "text": "x" })))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    assert_eq!(tab.typed(1), b"x");
    let st = tab.st.clone();
    let refused = tokio::task::spawn_blocking(move || st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE))
        .await
        .unwrap();
    assert_eq!(refused, Err(TypingRefusal::TypedSince));
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"x");
}

/// Marshell's own line counts too: until the shell's next attested prompt says it ran, a second line would join it. The
/// refusal says it is Marshell's line (review Minor 6), not text the person typed.
#[test]
fn a_second_line_before_the_shell_runs_the_first_is_refused() {
    let tab = tab_with(|_| vec!["no-run".to_string()], false);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Ok(())
    );
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Pending)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), ran());
}

/// Once the shell ran Marshell's line and came back to its prompt, the next line goes in: the offer belongs to each
/// prompt, and #411's typed-since flag, which refused until the shell exited, is gone.
#[test]
fn the_next_prompt_takes_the_next_line() {
    let tab = tab();
    for n in 1..=2 {
        assert_eq!(
            tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
            Ok(()),
            "{n}"
        );
        let want = ran().repeat(n);
        assert_eq!(tab.typed(want.len()), want);
        // The stand-in's next prompt is read before the next write.
        let deadline = Instant::now() + Duration::from_secs(5);
        while tab.session.shell_state() != Some(ShellState::Prompt) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A reply to a query the shell or ConPTY sent (a cursor position, device attributes) goes to the one who asked: it
/// leaves the line as it was, and is never held behind Marshell's keys.
#[tokio::test]
async fn a_reply_to_the_shells_own_query_does_not_block() {
    let tab = tokio::task::spawn_blocking(tab).await.unwrap();
    tab.session.write_input(b"\x1b[1;1R\x1b[?1;2c".to_vec());
    let st = tab.st.clone();
    let typed = tokio::task::spawn_blocking(move || st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE))
        .await
        .unwrap();
    assert_eq!(typed, Ok(()));
}

/// #450: a shell whose prompt doesn't offer Marshell's input keys (cmd, a shell whose integration lost its binding)
/// gets no key at all: an unbound key would leave junk on its line.
#[test]
fn a_shell_whose_prompt_offers_no_keys_gets_none() {
    let tab = tab_with(|_| vec!["unoffered".to_string()], false);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::NoInput(None))
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// #450: a shell's program file must be one Marshell's integration loads into, whatever its profile's family: a tab
/// whose profile can't be found, or names PowerShell or cmd, is judged by its program and its own answer alone.
#[test]
fn a_tab_is_judged_by_its_program_and_its_answer_not_its_profile() {
    for family in [Some(ShellFamily::PowerShell), Some(ShellFamily::Cmd), None] {
        let tab = tab_spawned(|_| Vec::new(), false, None, family);
        assert_eq!(
            tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
            Ok(()),
            "{family:?}"
        );
        assert_eq!(tab.typed(ran().len()), ran(), "{family:?}");
    }
}

#[test]
fn nothing_is_typed_with_the_toggle_off() {
    let tab = tab();
    tab.st.typist_for_tests().set_allow_input(false).unwrap();
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Off)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// A lost C: the shell stays at its attested prompt while a program it started since runs.
#[test]
fn a_program_started_after_the_prompt_is_refused() {
    let tab = tab_with(
        |_| {
            let mut extra = vec!["after".to_string()];
            extra.extend(sleeper());
            extra
        },
        false,
    );
    // The program is in the tree before the check reads it.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Started)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// The owner's ruling 16 (2026-12-09): any program the shell started that still runs refuses, however long before the
/// prompt it started: a REPL or a harness left in the background (`&`, `Start-Process -NoNewWindow`) competes for the
/// console's input.
#[test]
fn a_program_started_before_the_prompt_that_still_runs_is_refused() {
    let tab = tab_with(
        |_| {
            let mut extra = vec!["before".to_string()];
            extra.extend(sleeper());
            extra
        },
        false,
    );
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Started)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// An interactive `ssh` started in the background before the prompt reads the same console input.
#[test]
fn an_interactive_ssh_in_the_background_is_refused() {
    let tab = tab_with(
        |folder| {
            vec![
                "before".to_string(),
                folder.join(format!("{SSH}.exe")).to_string_lossy().into_owned(),
                "me@box.example".into(),
            ]
        },
        false,
    );
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Ssh)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// Review finding 2: Windows sees none of a WSL tab's Linux processes, only `wsl.exe`, so neither a program started
/// since the prompt nor an ssh can be ruled out there.
#[test]
fn a_wsl_tab_is_refused() {
    let tab = tab_spawned(
        |_| Vec::new(),
        false,
        Some("MARSHELL_NONCE/u"),
        Some(ShellFamily::Posix),
    );
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Unreadable)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// Review finding 5: a program whose parent has exited (`cmd /c start /b ssh box`, `(ssh.exe box &)`) drops out of the
/// shell's tree, but still reads the tab's console: any process on that console outside the tree refuses.
#[test]
fn a_program_left_on_the_console_by_a_parent_that_exited_is_refused() {
    let tab = tab_with(
        |_| {
            let mut extra = vec![
                "before".to_string(),
                "cmd.exe".into(),
                "/d".into(),
                "/c".into(),
                "start".into(),
                String::new(),
                "/b".into(),
            ];
            extra.extend(sleeper());
            extra
        },
        false,
    );
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Unreadable)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

#[test]
fn an_administrator_tab_is_refused() {
    let tab = tab_with(|_| Vec::new(), true);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Elevated)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// A permission request held for the tab waits on the person: typing would answer it.
#[test]
fn a_held_tab_is_refused() {
    let tab = tab();
    let (hold, _answer) = tab
        .st
        .holds()
        .open(Some("t1".into()), "claude".into(), serde_json::json!({}));
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Held)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
    // The refusal leaves the request held: nothing answered it.
    assert!(tab.st.holds().has_tab("t1"));
    drop(hold);
}

/// Fix round 2, finding 5: a harness's own prompt its status line reported, and a permission or question pending on the
/// row's live status, wait on the person as a held request does: typing would answer them.
#[test]
fn a_tab_whose_harness_waits_on_the_person_is_refused() {
    let tab = tab();
    tab.st.registry().agent_prompt("t1", true);
    assert!(tab.st.registry().agent_prompt_showing("t1"));
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Held)
    );
    tab.st.registry().agent_prompt("t1", false);
    for state in [LiveState::NeedsPermission, LiveState::NeedsQuestion] {
        tab.st.registry().update_live("t1", |_| {
            Some(LiveStatus {
                state,
                phrase: String::new(),
                detail: None,
                since_ms: 1,
                recap: None,
                model: None,
                effort: None,
                context_pct: None,
                five_hour_pct: None,
                five_hour_resets_at: None,
                seven_day_pct: None,
                subagents: 0,
                subagents_finished: 0,
            })
        });
        assert_eq!(tab.st.registry().row("t1").unwrap().live.unwrap().state, state);
        assert_eq!(
            tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
            Err(TypingRefusal::Held),
            "{state:?}"
        );
    }
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// Fix round 2, finding 5: with a row, its state is read: a paused tab is refused.
#[test]
fn a_paused_tab_is_refused() {
    let tab = tab();
    let registry = tab.st.registry();
    registry.set_paused("t1", registry.generation("t1").unwrap(), true);
    assert!(registry.row("t1").unwrap().paused);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Paused)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// Fix round 2, finding 5: a terminal with no row (the shell panel's) is no tab to type into.
#[test]
fn a_terminal_without_a_row_is_refused() {
    let tab = tab();
    tab.st.registry().close("t1");
    assert!(tab.st.registry().row("t1").is_none());
    assert!(tab.st.session("t1").is_some());
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::NoTerminal)
    );
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

#[test]
fn a_line_with_a_control_character_is_refused() {
    let tab = tab();
    for line in ["echo a\r", "echo a\x1b[201~; calc"] {
        assert_eq!(
            tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, line),
            Err(TypingRefusal::Text)
        );
    }
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
}

/// ADR 0007: with the toggle on, whoever holds the token still can't press Enter, nor turn the toggle on through the
/// settings route: `/input`, `/fill` and `/send` (which the CLI and the skill call) refuse a line break as before.
#[tokio::test]
async fn the_token_routes_never_press_enter_with_the_toggle_on() {
    let tab = tokio::task::spawn_blocking(tab).await.unwrap();
    let app = router(tab.st.clone());
    for (path, body) in [
        ("/v1/sessions/t1/input", serde_json::json!({ "text": "x\r" })),
        ("/v1/sessions/t1/input", serde_json::json!({ "text": "x\n" })),
        ("/v1/sessions/t1/input", serde_json::json!({ "text": "x\u{1b}[13u" })),
        ("/v1/sessions/t1/fill", serde_json::json!({ "text": "x\r" })),
        (
            "/v1/sessions/t1/send",
            serde_json::json!({ "text": "x\r", "wait": false }),
        ),
    ] {
        let res = app.clone().oneshot(api("POST", path, body.clone())).await.unwrap();
        assert!(res.status().is_client_error(), "{path} {body}: {}", res.status());
    }
    assert_eq!(tab.typed_after(Duration::from_millis(300)), b"");
    // The settings route keeps the saved toggle: off stays off.
    tab.st.typist_for_tests().set_allow_input(false).unwrap();
    let mut settings = serde_json::to_value(marshell_protocol::api::Settings::default()).unwrap();
    settings["allow_input"] = serde_json::Value::Bool(true);
    let res = app.clone().oneshot(api("PUT", "/v1/settings", settings)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(
        tab.st.type_line_for_tests("t1", InputFeature::ResumeHarness, LINE),
        Err(TypingRefusal::Off)
    );
}
