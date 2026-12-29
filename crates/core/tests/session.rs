mod common;

#[cfg(windows)]
use stackade_core::pty::same_console_for_tests;
use stackade_core::pty::{FreezeError, MAX_UNACKED, Mark, Pull, RemoteReport, RemoteSource, Session, SpawnSpec};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn fake(args: &[&str]) -> SpawnSpec {
    common::tie_children_to_test();
    let mut argv = vec![env!("CARGO_BIN_EXE_fake-agent").to_string()];
    argv.extend(args.iter().map(|s| s.to_string()));
    SpawnSpec {
        argv,
        cwd: None,
        env: vec![],
        env_remove: vec![],
        env_strip: None,
        cols: 80,
        rows: 24,
        on_exit: None,
        on_mark: None,
        classify: None,
        initial_command: None,
        nonce: None,
        wslenv: vec![],
    }
}

#[cfg(windows)]
#[test]
fn sessions_die_when_the_test_process_exits() {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
    };
    const PROBE: &str = "STACKADE_TEST_CHILD_PID_FILE";
    if let Some(path) = std::env::var_os(PROBE) {
        let _session = Session::spawn("test-exit".into(), fake(&["sleep"])).unwrap();
        // A child outside ConPTY also has to die; closing a console alone cannot protect it.
        #[allow(clippy::zombie_processes)] // The parent verifies job cleanup after this process exits.
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_fake-agent"))
            .arg("sleep")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let path = std::path::PathBuf::from(path);
        std::fs::write(&path, child.id().to_string()).unwrap();
        assert!(wait_until(Duration::from_secs(10), || path
            .with_extension("ready")
            .exists()));
        if std::env::var_os("STACKADE_TEST_CHILD_PANIC").is_some() {
            panic!("deliberate test panic");
        }
        return;
    }

    for panics in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pid");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", "sessions_die_when_the_test_process_exits"])
            .env(PROBE, &path)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        if panics {
            child.env("STACKADE_TEST_CHILD_PANIC", "1");
        }
        let child = child.spawn().unwrap();
        let mut pid = None;
        assert!(wait_until(Duration::from_secs(10), || {
            pid = std::fs::read_to_string(&path).ok().and_then(|s| s.parse::<u32>().ok());
            pid.is_some()
        }));
        let pid = pid.unwrap();
        // SAFETY: this PID belongs to the child our probe just started; the handle is checked.
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid) };
        assert!(
            !process.is_null(),
            "could not open probe child: {}",
            std::io::Error::last_os_error()
        );
        std::fs::write(path.with_extension("ready"), b"").unwrap();
        let output = child.wait_with_output().unwrap();
        // SAFETY: the handle stays open through the wait and cleanup, then is closed exactly once.
        let gone = unsafe {
            let gone = WaitForSingleObject(process, 5000) == WAIT_OBJECT_0;
            if !gone {
                TerminateProcess(process, 1);
                WaitForSingleObject(process, 5000);
            }
            CloseHandle(process);
            gone
        };
        assert_eq!(output.status.success(), !panics, "{output:?}");
        assert!(gone, "fake-agent outlived its test process (panics={panics})");
    }
}

/// Reads everything until Exit (or the timeout), acking as it goes. Returns (bytes, exit code).
fn drain(s: &Arc<Session>, timeout: Duration) -> (Vec<u8>, Option<i32>) {
    let (generation, _) = s.attach();
    s.resume(0);
    let deadline = Instant::now() + timeout;
    let (mut cursor, mut all) = (0u64, Vec::new());
    while Instant::now() < deadline {
        match s.pull(cursor, 64 * 1024) {
            Pull::Data { seq, bytes } => {
                cursor = seq + bytes.len() as u64;
                all.extend(bytes);
                s.ack(cursor);
            }
            Pull::Reset { seq, screen } => {
                cursor = seq;
                all.extend(screen);
                s.ack(cursor);
            }
            Pull::Exit(code) => {
                s.detach(generation);
                return (all, Some(code));
            }
            Pull::Idle => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    s.detach(generation);
    (all, None)
}

#[test]
fn prints_and_exits_zero() {
    let s = Session::spawn("t1".into(), fake(&["print", "hello stackade"])).unwrap();
    let (out, code) = drain(&s, Duration::from_secs(10));
    assert!(String::from_utf8_lossy(&out).contains("hello stackade"));
    assert_eq!(code, Some(0));
}

#[test]
fn reports_nonzero_exit() {
    let s = Session::spawn("t2".into(), fake(&["exit", "3"])).unwrap();
    assert_eq!(drain(&s, Duration::from_secs(10)).1, Some(3));
}

#[test]
fn input_reaches_the_child() {
    let s = Session::spawn("t3".into(), fake(&["echo"])).unwrap();
    s.write_input(b"ping\r".to_vec());
    s.write_input(b"exit\r".to_vec());
    let (out, code) = drain(&s, Duration::from_secs(10));
    assert!(String::from_utf8_lossy(&out).contains("got:ping"));
    assert_eq!(code, Some(0));
}

/// #740: more than the ring holds has been written on the alternate screen, so a reader from 0 gets a reset; the program
/// then leaves, and its drawing goes with it.
#[test]
fn a_reset_on_the_alternate_screen_lets_the_program_take_its_drawing_with_it() {
    let s = Session::spawn("t-alt".into(), fake(&["full-screen", "9437184"])).unwrap();
    // Nobody is attached, so nothing holds the flood back.
    assert!(
        wait_until(Duration::from_secs(20), || s.peek(24) == ["drawn by the program"]),
        "the program never drew: {:?}",
        s.peek(24)
    );
    let Pull::Reset { mut seq, screen } = s.pull(0, 64 * 1024) else {
        panic!("offset 0 is still in the ring")
    };
    let mut term = vt100::Parser::new(24, 80, 0);
    term.process(&screen);
    // Asked here, since a ConPTY that repaints as the program leaves would hide a snapshot that forgot it.
    assert!(term.screen().alternate_screen());
    assert_eq!(term.screen().contents(), "drawn by the program");

    s.write_input(b"\r".to_vec());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        assert!(Instant::now() < deadline, "the program never ended");
        match s.pull(seq, 64 * 1024) {
            Pull::Data { seq: at, bytes } => {
                seq = at + bytes.len() as u64;
                term.process(&bytes);
            }
            Pull::Exit(code) => break assert_eq!(code, 0),
            Pull::Idle => std::thread::sleep(Duration::from_millis(5)),
            Pull::Reset { .. } => panic!("a second reset"),
        }
    }
    assert_eq!(term.screen().contents(), "from before\nresume line");
}

/// #750: the panel grew while a command ran and was folded before it printed. With no window left to ask, the program and
/// ConPTY hear from the core where the cursor is. Windows's own ConPTY may not ask and count for itself, which comes to the
/// same row here.
#[cfg(windows)]
#[test]
fn a_program_hears_the_cursors_place_after_a_resize_with_no_window() {
    let mut spec = fake(&[]);
    // `-Command` starts no line editor, so nothing goes into the person's command history.
    let line = r#"1..20 | % { "old $_" }; [void][Console]::ReadKey($true); "row $([Console]::CursorTop)""#;
    spec.argv = ["powershell.exe", "-NoLogo", "-NoProfile", "-Command", line]
        .map(String::from)
        .into();
    (spec.cols, spec.rows) = (36, 8);
    let s = Session::spawn("t-asked".into(), spec).unwrap();
    let seen = |s: &Session, last: &str| {
        wait_until(Duration::from_secs(20), || {
            s.peek(14).last().is_some_and(|row| row.starts_with(last))
        })
    };
    assert!(seen(&s, "old 20"), "{:?}", s.peek(14));
    let (window, live) = s.attach();
    s.resume(live);
    s.resize(36, 14).unwrap();
    s.detach(window);
    s.write_input(b"x".to_vec());
    assert!(seen(&s, "row "), "{:?}", s.peek(14));
    let rows = "old 14,old 15,old 16,old 17,old 18,old 19,old 20,row 7";
    assert_eq!(s.peek(14).join(","), rows);
}

#[test]
fn backpressure_bounds_unacked_output() {
    let s = Session::spawn("t4".into(), fake(&["flood", "8000000"])).unwrap();
    let (generation, _) = s.attach();
    s.resume(0);
    // Never ack. First prove output flowed, so a slow machine cannot pass vacuously.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let (end, acked) = s.counters();
        if end - acked >= MAX_UNACKED / 2 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "output never reached {} bytes",
            MAX_UNACKED / 2
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(500));
    let (end, acked) = s.counters();
    assert!(
        end - acked <= MAX_UNACKED + 64 * 1024,
        "unacked {} exceeds the limit",
        end - acked
    );
    s.detach(generation);
    s.kill();
}

/// S6 raw ConPTY baseline: the same flood as `s6_throughput_50mb`, through `Session` only (no WebSocket).
/// Run with: cargo test -p stackade-core --release --test session -- --ignored --nocapture s6_raw_conpty_50mb
#[test]
#[ignore]
fn s6_raw_conpty_50mb() {
    let s = Session::spawn("s6".into(), fake(&["flood", "52428800"])).unwrap();
    let started = Instant::now();
    let (out, code) = drain(&s, Duration::from_secs(120));
    let secs = started.elapsed().as_secs_f64();
    println!(
        "S6 raw: {} bytes in {secs:.2}s = {:.1} MB/s, exit {:?}",
        out.len(),
        out.len() as f64 / secs / 1e6,
        code
    );
    assert_eq!(code, Some(0));
    assert!(out.len() >= 50 * 1024 * 1024 - 1024);
}

#[test]
fn kill_after_exit_is_a_noop() {
    let s = Session::spawn("t7".into(), fake(&["exit", "0"])).unwrap();
    assert_eq!(drain(&s, Duration::from_secs(10)).1, Some(0));
    s.kill();
    s.force_kill();
}

#[test]
fn zero_resize_is_ignored() {
    let s = Session::spawn("t5".into(), fake(&["sleep"])).unwrap();
    s.resize(0, 0).unwrap();
    s.resize(100, 30).unwrap();
    s.kill();
}

#[test]
fn kill_takes_the_tree() {
    let s = Session::spawn("t6".into(), fake(&["spawn-child"])).unwrap();
    let (generation, _) = s.attach();
    s.resume(0);
    let deadline = Instant::now() + Duration::from_secs(10);
    let (mut cursor, mut text) = (0u64, String::new());
    let child_pid: u32 = loop {
        assert!(Instant::now() < deadline, "no child pid printed");
        if let Pull::Data { seq, bytes } = s.pull(cursor, 65536) {
            cursor = seq + bytes.len() as u64;
            text.push_str(&String::from_utf8_lossy(&bytes));
            s.ack(cursor);
            if let Some(rest) = text.split("child:").nth(1) {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if !digits.is_empty() && rest.len() > digits.len() {
                    break digits.parse().unwrap();
                }
            }
        } else {
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    s.detach(generation);
    s.kill();
    std::thread::sleep(Duration::from_millis(2500));
    assert!(!process_alive(child_pid), "grandchild {child_pid} survived kill");
}

#[cfg(windows)]
fn process_alive(pid: u32) -> bool {
    let out = std::process::Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
}

#[cfg(unix)]
fn process_alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

#[test]
fn on_exit_callback_gets_the_code() {
    common::tie_children_to_test();
    let argv: &[&str] = if cfg!(windows) {
        &["cmd", "/c", "exit 3"]
    } else {
        &["sh", "-c", "exit 3"]
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let spec = SpawnSpec {
        argv: argv.iter().map(|s| s.to_string()).collect(),
        cwd: None,
        env: vec![],
        env_remove: vec![],
        env_strip: None,
        cols: 80,
        rows: 24,
        on_exit: Some(Box::new(move |code| {
            let _ = tx.send(code);
        })),
        on_mark: None,
        classify: None,
        initial_command: None,
        nonce: None,
        wslenv: vec![],
    };
    let _session = Session::spawn("t-exit-cb".into(), spec).unwrap();
    assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Ok(3));
}

#[test]
fn marks_reach_the_callback() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut spec = fake(&["osc133"]);
    spec.on_mark = Some(Box::new(move |mark| {
        let _ = tx.send(mark);
    }));
    let _session = Session::spawn("t-marks".into(), spec).unwrap();
    let mut got = Vec::new();
    while let Ok(mark) = rx.recv_timeout(Duration::from_secs(10)) {
        got.push(mark);
        if got.len() == 3 {
            break;
        }
    }
    assert_eq!(got, [Mark::PromptStart, Mark::Executed, Mark::Finished(Some(7))]);
}

#[test]
fn command_line_is_tracked_from_the_shell_marks() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut spec = fake(&["cmdline", "docker compose up"]);
    spec.on_mark = Some(Box::new(move |mark| {
        let _ = tx.send(mark);
    }));
    let session = Session::spawn("t-cmdline".into(), spec).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !(session.command_running() && session.command_line().is_some()) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(session.command_running());
    assert!(session.ever_executed());
    assert_eq!(session.command_line().as_deref(), Some("docker compose up"));
    // The session updates its tracking before the callback sees the mark.
    while let Ok(mark) = rx.recv_timeout(Duration::from_secs(10)) {
        if matches!(mark, Mark::Finished(_)) {
            break;
        }
    }
    assert!(!session.command_running());
    assert!(session.ever_executed());
    assert_eq!(session.command_line(), None);
}

#[test]
fn the_command_epoch_moves_on_every_c_d_and_a_mark() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut spec = fake(&["cmdline", "git status"]);
    spec.on_mark = Some(Box::new(move |mark| {
        let _ = tx.send(mark);
    }));
    let session = Session::spawn("t-epoch".into(), spec).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && !session.command_running() {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(session.command_running());
    // A reading taken now is stale once the D mark arrives.
    let during = session.command_epoch();
    assert!(during > 0, "the C mark did not move the epoch");
    // The session updates its tracking before the callback sees the mark.
    while let Ok(mark) = rx.recv_timeout(Duration::from_secs(10)) {
        if matches!(mark, Mark::Finished(_)) {
            break;
        }
    }
    assert!(!session.command_running());
    assert_ne!(session.command_epoch(), during, "the D mark did not move the epoch");
}

/// Starts a stand-in that prints `text` (each report a real shell or a hostile program could print), and collects the
/// directory reports the session takes from it until `last` comes. Returns them with the session's current directory.
fn directory_reports(text: &str, last: &Mark) -> (Vec<Mark>, Option<std::path::PathBuf>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut spec = fake(&["emit", text]);
    spec.on_mark = Some(Box::new(move |mark| {
        let _ = tx.send(mark);
    }));
    let session = Session::spawn("t-reports".into(), spec).unwrap();
    let mut got = Vec::new();
    while let Ok(mark) = rx.recv_timeout(Duration::from_secs(10)) {
        if matches!(mark, Mark::Cwd(_) | Mark::Remote(_)) {
            got.push(mark.clone());
        }
        if mark == *last {
            break;
        }
    }
    let cwd = session.current_cwd();
    session.force_kill();
    (got, cwd)
}

#[test]
fn an_osc_7_report_is_percent_decoded_strictly() {
    let reports = [
        // Spaces, a literal "%20" and Unicode, encoded as the scripts encode them.
        "\x1b]7;file://localhost/home/u/a%20b/100%2520/%C3%A9%E6%97%A5\x1b\\",
        // Escapes that can't be decoded cleanly: not hex, cut short, not UTF-8.
        "\x1b]7;file:///home/u/bad%zz\x07",
        "\x1b]7;file:///home/u/bad%4\x07",
        "\x1b]7;file:///home/u/bad%C3\x07",
        "\x1b]7;file:///home/u/bad%FF%FE\x07",
        // A directory name holding ESC or BEL, encoded so it can't end the sequence: never a directory.
        "\x1b]7;file:///home/u/bad%1B%5D133%3BA\x07",
        "\x1b]7;file:///home/u/bad%07\x1b\\",
        // A Windows path, as PowerShell reports it: its backslashes stay.
        "\x1b]7;file:///C:%5CUsers%5Cme%5Ca%20b\x1b\\",
    ];
    let last = Mark::Cwd(r"C:\Users\me\a b".into());
    let (got, cwd) = directory_reports(&reports.concat(), &last);
    assert_eq!(got, [Mark::Cwd("/home/u/a b/100%20/é日".into()), last]);
    assert_eq!(cwd, Some(r"C:\Users\me\a b".into()));
}

#[test]
fn a_long_unicode_path_is_still_reported() {
    // 1,000 CJK characters are 9,000 bytes once percent-encoded: Windows allows paths far longer than that.
    let name = "日".repeat(1000);
    let encoded = "%E6%97%A5".repeat(1000);
    let report = format!("\x1b]7;file:///C:%5C{encoded}\x1b\\");
    let last = Mark::Cwd(format!(r"C:\{name}"));
    let (got, cwd) = directory_reports(&report, &last);
    assert_eq!(got, [last]);
    assert_eq!(cwd, Some(format!(r"C:\{name}").into()));
}

fn remote(source: RemoteSource, user: Option<&str>, host: Option<&str>, directory: Option<&str>) -> Mark {
    Mark::Remote(RemoteReport {
        source,
        user: user.map(Into::into),
        host: host.map(Into::into),
        directory: directory.map(Into::into),
    })
}

#[test]
fn a_report_from_another_machine_is_remote_and_never_the_current_directory() {
    let reports = [
        "\x1b]9;9;C:\\work\x1b\\",
        // OSC 7 from another host, as a shell over ssh sends it.
        "\x1b]7;file://build-box/home/me/a%20b\x1b\\",
        // OSC 3008 as systemd's prompt sends it, `\` and `;` escaped as \xHH. Even a local-looking host is remote.
        "\x1b]3008;start=1f2e;machineid=ab;user=me;hostname=build-box;bootid=cd;pid=42;type=shell;cwd=/srv/a\\x3bb\\x5cc\x1b\\",
        "\x1b]3008;start=2a;user=me;hostname=localhost;type=command;cwd=/srv\x07",
        "\x1b]3008;start=3b;type=shell;cwd=/tmp/%20\x07",
        // The end of a context, one that names nothing, and ones that can't be decoded cleanly say nothing.
        "\x1b]3008;end=1f2e;exit=success\x1b\\",
        "\x1b]3008;start=4c;type=shell\x07",
        "\x1b]3008;start=5d;hostname=box;cwd=/srv/\\x1b]133;A\x07",
        "\x1b]3008;start=6e;hostname=box;cwd=/srv/\\q\x07",
        "\x1b]3008;start=7f;hostname=box;cwd=/srv/\\xC3\x07",
        "\x1b]7;file://bad%zzhost/srv\x07",
        "\x1b]9;9;C:\\done\x1b\\",
    ];
    let last = Mark::Cwd(r"C:\done".into());
    let (got, cwd) = directory_reports(&reports.concat(), &last);
    assert_eq!(
        got,
        [
            Mark::Cwd(r"C:\work".into()),
            // Each says which sequence it came in: a WSL distro's own host name makes only an OSC 7 local.
            remote(RemoteSource::FileUri, None, Some("build-box"), Some("/home/me/a b")),
            remote(
                RemoteSource::Context,
                Some("me"),
                Some("build-box"),
                Some(r"/srv/a;b\c")
            ),
            remote(RemoteSource::Context, Some("me"), Some("localhost"), Some("/srv")),
            remote(RemoteSource::Context, None, None, Some("/tmp/%20")),
            last,
        ]
    );
    assert_eq!(cwd, Some(r"C:\done".into()));
}

#[test]
fn command_line_keeps_only_the_first_line_capped_at_200_chars() {
    let text = format!("{}\\nsecond", "x".repeat(300));
    let session = Session::spawn("t-cmdline-cap".into(), fake(&["cmdline", &text])).unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && session.command_line().is_none() {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(session.command_line(), Some("x".repeat(200)));
}

fn printer(nested: bool) -> SpawnSpec {
    common::tie_children_to_test();
    let argv: Vec<String> = match (cfg!(windows), nested) {
        (true, false) => vec!["ping".into(), "-t".into(), "127.0.0.1".into()],
        (true, true) => vec!["cmd".into(), "/c".into(), "cmd /c ping -t 127.0.0.1".into()],
        (false, false) => vec!["sh".into(), "-c".into(), "while :; do echo x; sleep 0.1; done".into()],
        (false, true) => vec![
            "sh".into(),
            "-c".into(),
            "sh -c 'while :; do echo x; sleep 0.1; done'".into(),
        ],
    };
    SpawnSpec {
        argv,
        cwd: None,
        env: vec![],
        env_remove: vec![],
        env_strip: None,
        cols: 80,
        rows: 24,
        on_exit: None,
        on_mark: None,
        classify: None,
        initial_command: None,
        nonce: None,
        wslenv: vec![],
    }
}

fn wait_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    done()
}

fn freeze_then_thaw_a_printer(nested: bool) {
    let s = Session::spawn("t-freeze".into(), printer(nested)).unwrap();
    assert!(wait_until(Duration::from_secs(10), || s.counters().0 > 0), "no output");
    s.freeze().unwrap();
    assert!(s.is_frozen());
    std::thread::sleep(Duration::from_millis(300));
    let frozen_at = s.counters().0;
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(s.counters().0, frozen_at, "output grew while frozen");
    s.thaw();
    assert!(!s.is_frozen());
    assert!(
        wait_until(Duration::from_secs(3), || s.counters().0 > frozen_at),
        "no output after thaw"
    );
    s.force_kill();
}

#[test]
fn freeze_stops_output() {
    freeze_then_thaw_a_printer(false);
}

#[test]
fn freeze_stops_a_grandchild() {
    freeze_then_thaw_a_printer(true);
}

#[test]
fn kill_ends_a_frozen_session() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut spec = printer(false);
    spec.on_exit = Some(Box::new(move |code| {
        let _ = tx.send(code);
    }));
    let s = Session::spawn("t-freeze-kill".into(), spec).unwrap();
    assert!(wait_until(Duration::from_secs(10), || s.counters().0 > 0), "no output");
    s.freeze().unwrap();
    s.kill();
    assert!(
        rx.recv_timeout(Duration::from_secs(5)).is_ok(),
        "frozen session did not end"
    );
}

#[test]
fn freeze_after_exit_is_refused() {
    let s = Session::spawn("t-freeze-exited".into(), fake(&["exit", "0"])).unwrap();
    assert!(wait_until(Duration::from_secs(10), || s.has_exited()));
    assert_eq!(s.freeze(), Err(FreezeError::NotRunning));
    assert!(!s.is_frozen());
}

/// Windows only: killing just the root of a frozen tree must not leave its descendants suspended.
#[cfg(windows)]
#[test]
fn a_root_that_exits_while_paused_does_not_leave_descendants_suspended() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.txt");
    let mut spec = printer(true);
    // A payload size no other test uses, so the grandchild can be found by its command line.
    // `start` gives the grandchild a console of its own, so closing the session's pseudoconsole
    // does not end it; only a resume can unfreeze it. The root itself waits on a second ping.
    std::fs::write(dir.path().join("inner.cmd"), "ping -t -l 1234 127.0.0.1 > out.txt\r\n").unwrap();
    spec.argv = vec![
        "cmd".into(),
        "/c".into(),
        "start /min inner.cmd & ping -n 1000 -l 1235 127.0.0.1 > nul".into(),
    ];
    spec.cwd = Some(dir.path().to_path_buf());
    let s = Session::spawn("t-freeze-root-exit".into(), spec).unwrap();
    let size = || std::fs::metadata(&out).map_or(0, |m| m.len());
    assert!(
        wait_until(Duration::from_secs(10), || size() > 0),
        "grandchild wrote nothing"
    );
    s.freeze().unwrap();
    let root = s.pid().unwrap();
    // Kill the root only, not its tree.
    let status = std::process::Command::new("taskkill")
        .args(["/PID", &root.to_string(), "/F"])
        .output()
        .unwrap();
    assert!(status.status.success(), "taskkill failed");
    assert!(
        wait_until(Duration::from_secs(10), || s.has_exited()),
        "root did not exit"
    );
    let at_exit = size();
    // Closing the pseudoconsole may end the grandchild, which is fine. What must not happen is
    // that it lingers suspended: it either keeps writing or is gone.
    let find = |pat: &str| {
        format!(
            "Get-CimInstance Win32_Process -Filter \"Name='ping.exe'\" | Where-Object {{ $_.CommandLine -like '{pat}' }}"
        )
    };
    let alive = || {
        let out = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &format!("@({}).Count", find("*-l 1234*"))])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).trim() != "0"
    };
    let settled = wait_until(Duration::from_secs(8), || size() > at_exit || !alive());
    // Clean up the grandchild whatever happened.
    let _ = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-Command",
            &format!(
                "{} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force }}",
                find("*-l 123*")
            ),
        ])
        .output();
    assert!(settled, "the grandchild lingered suspended after the root exited");
}

/// Polls `foreground_chain` until it equals `want` or 3 s pass. Returns the last chain read.
#[cfg(windows)]
fn chain_settles(s: &Session, want: &[&str]) -> Option<Vec<String>> {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let chain = s.foreground_chain();
        if chain.as_deref().is_some_and(|c| c == want) || Instant::now() >= deadline {
            return chain;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(windows)]
#[test]
fn foreground_chain_names_the_running_child() {
    let mut spec = fake(&[]);
    spec.argv = vec![
        "cmd.exe".into(),
        "/d".into(),
        "/c".into(),
        format!("{} sleep", env!("CARGO_BIN_EXE_fake-agent")),
    ];
    let s = Session::spawn("t-chain".into(), spec).unwrap();
    assert_eq!(chain_settles(&s, &["fake-agent"]), Some(vec!["fake-agent".to_string()]));
    s.kill();
    std::thread::sleep(Duration::from_millis(500));
    assert!(s.foreground_chain().is_none_or(|c| c.is_empty()));
}

#[cfg(windows)]
#[test]
fn a_renamed_agent_binary_is_found() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(
        env!("CARGO_BIN_EXE_fake-agent"),
        dir.path().join("codex-stackade-test.exe"),
    )
    .unwrap();
    let mut spec = fake(&[]);
    spec.argv = vec![
        "cmd.exe".into(),
        "/d".into(),
        "/c".into(),
        // A path, not a bare name: with NoDefaultCurrentDirectoryInExePath set, cmd would find a
        // real `codex` on PATH instead. The name is one no real program uses, so nothing else is hit.
        r".\codex-stackade-test.exe sleep".into(),
    ];
    spec.cwd = Some(dir.path().to_path_buf());
    let s = Session::spawn("t-renamed".into(), spec).unwrap();
    let chain = chain_settles(&s, &["codex-stackade-test"]).unwrap_or_default();
    s.kill();
    assert_eq!(
        stackade_core::profiles::detect::agent_in(&stackade_core::agents::manifest::Agents::shipped(), &chain, |_| {
            None
        })
        .as_deref(),
        Some("codex"),
        "chain was {chain:?}"
    );
    std::thread::sleep(Duration::from_millis(500));
    std::fs::remove_dir_all(dir.path()).ok();
}

/// A GUI program the test starts outside any session (`gui-stackade-test`), ended when dropped.
#[cfg(windows)]
struct Gui {
    child: std::process::Child,
    answers: std::io::BufReader<std::process::ChildStdout>,
}

#[cfg(windows)]
impl Gui {
    fn start() -> Gui {
        common::tie_children_to_test();
        let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_gui-stackade-test"))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let answers = std::io::BufReader::new(child.stdout.take().unwrap());
        Gui { child, answers }
    }

    /// Sends one command and returns the pids then on the program's console, as the console lists them.
    fn ask(&mut self, command: &str) -> Vec<u32> {
        use std::io::{BufRead, Write};
        writeln!(self.child.stdin.as_mut().unwrap(), "{command}").unwrap();
        let mut answer = String::new();
        self.answers.read_line(&mut answer).unwrap();
        answer
            .split_whitespace()
            .map(|pid| pid.parse().unwrap_or_else(|_| panic!("{command}: {answer}")))
            .collect()
    }
}

#[cfg(windows)]
impl Drop for Gui {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// #536: a GUI program is on the tab's console only while it is attached to it (`AttachConsole`), like a console program.
#[cfg(windows)]
#[test]
fn a_gui_program_counts_on_the_console_only_while_attached() {
    let s = Session::spawn("t-gui-attach".into(), fake(&["sleep"])).unwrap();
    let root = s.pid().unwrap();
    let shares = |pid: u32| same_console_for_tests(root, pid);
    assert!(
        wait_until(Duration::from_secs(10), || shares(root) == Some(true)),
        "the tab never joined its console: {:?}",
        shares(root)
    );
    let mut gui = Gui::start();
    let pid = gui.child.id();
    assert_eq!(shares(pid), Some(false), "a GUI program on no console");
    let on_console = gui.ask(&format!("attach {root}"));
    assert!(
        on_console.contains(&root) && on_console.contains(&pid),
        "{on_console:?}"
    );
    assert_eq!(shares(pid), Some(true), "attached");
    assert_eq!(gui.ask("free"), Vec::<u32>::new());
    assert_eq!(shares(pid), Some(false), "after it left");
    s.kill();
}

/// #536: what Windows records for a GUI program that joined no console is the process that created it, never a console
/// they share. Here a tab's own program and another GUI program have one creator, this test: neither is on the other's
/// console.
#[cfg(windows)]
#[test]
fn gui_programs_of_one_creator_share_no_console() {
    let gui = Gui::start();
    let mut spec = fake(&[]);
    spec.argv = vec![env!("CARGO_BIN_EXE_gui-stackade-test").into(), "sleep".into()];
    let s = Session::spawn("t-gui-root".into(), spec).unwrap();
    let shared = same_console_for_tests(s.pid().unwrap(), gui.child.id());
    s.kill();
    assert_eq!(shared, Some(false));
}

/// What `set` (or `env`) prints for a session spawned from `spec`.
fn environment_of(id: &str, mut spec: SpawnSpec) -> String {
    spec.argv = if cfg!(windows) {
        vec!["cmd".into(), "/d".into(), "/c".into(), "set".into()]
    } else {
        vec!["env".into()]
    };
    let s = Session::spawn(id.into(), spec).unwrap();
    let (bytes, _) = drain(&s, Duration::from_secs(10));
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn env_remove_drops_an_inherited_variable() {
    // Names no other test uses, so setting the process environment cannot race one.
    unsafe {
        std::env::set_var("STACKADE_TEST_INHERITED_GONE", "1");
        std::env::set_var("STACKADE_TEST_INHERITED_KEPT", "1");
    }
    let mut spec = fake(&[]);
    spec.env_remove = vec!["STACKADE_TEST_INHERITED_GONE".into()];
    let out = environment_of("t-env-remove", spec);
    assert!(!out.contains("STACKADE_TEST_INHERITED_GONE="), "{out}");
    assert!(out.contains("STACKADE_TEST_INHERITED_KEPT=1"), "{out}");
}

#[test]
fn a_name_in_env_and_env_remove_keeps_the_env_value() {
    unsafe { std::env::set_var("STACKADE_TEST_INHERITED_BOTH", "inherited") };
    let mut spec = fake(&[]);
    spec.env = vec![("STACKADE_TEST_INHERITED_BOTH".into(), "on-purpose".into())];
    spec.env_remove = vec!["STACKADE_TEST_INHERITED_BOTH".into()];
    let out = environment_of("t-env-both", spec);
    assert!(out.contains("STACKADE_TEST_INHERITED_BOTH=on-purpose"), "{out}");
}

fn classify_with_watch_for() -> stackade_core::pty::Classifier {
    Arc::new(stackade_core::watch::watch_for)
}

/// A mark, with whether the watch was on and the command line StackADE showed as it came.
type SeenMark = (Mark, bool, Option<String>);

/// Runs `line` in the fake shell, which prints `output` and then its prompt. Returns what the terminal got, and the marks.
fn run_watched(id: &str, line: &str, output: &str) -> (String, Vec<SeenMark>) {
    let mut spec = fake(&["secret-run", line, output]);
    spec.classify = Some(classify_with_watch_for());
    // The marks can come before `spawn` returns: the callback, on the reader thread, waits for the session.
    let session: Arc<std::sync::OnceLock<std::sync::Weak<Session>>> = Arc::default();
    let seen: Arc<std::sync::Mutex<Vec<SeenMark>>> = Arc::default();
    spec.on_mark = Some(Box::new({
        let (session, seen) = (session.clone(), seen.clone());
        move |mark| {
            wait_until(Duration::from_secs(5), || session.get().is_some());
            if let Some(s) = session.get().and_then(std::sync::Weak::upgrade) {
                seen.lock().unwrap().push((mark, s.secret_now(), s.command_line()));
            }
        }
    }));
    let s = Session::spawn(id.into(), spec).unwrap();
    session.set(Arc::downgrade(&s)).unwrap();
    let (out, code) = drain(&s, Duration::from_secs(10));
    assert_eq!(code, Some(0));
    assert!(!s.secret_now(), "the watch outlived the command");
    let seen = seen.lock().unwrap().clone();
    (String::from_utf8_lossy(&out).into_owned(), seen)
}

/// The watch says a secret command's output is secret from its start to its end, and the terminal gets it all.
#[test]
fn a_secret_command_is_watched_while_it_runs() {
    let (out, seen) = run_watched("t-secret", "gh auth token", "gho_SECRET");
    assert!(out.contains("gho_SECRET") && out.contains("visible after"), "{out}");
    let started = seen.iter().find(|(mark, ..)| *mark == Mark::Executed);
    assert!(started.is_some_and(|(_, secret, _)| *secret), "{seen:?}");
    let prompt = seen.iter().find(|(mark, ..)| *mark == Mark::PromptStart);
    assert!(prompt.is_some_and(|(_, secret, _)| !secret), "{seen:?}");
}

/// The value of a secret flag never reaches the command line StackADE shows, and such a command's output isn't secret.
#[test]
fn a_secret_flag_in_the_command_line_is_never_shown() {
    let (out, seen) = run_watched("t-flag", "docker login -u me -p hunter2", "Login Succeeded");
    assert!(out.contains("Login Succeeded"), "{out}");
    let started = seen.iter().find(|(mark, ..)| *mark == Mark::Executed);
    assert_eq!(
        started.and_then(|(_, _, line)| line.as_deref()),
        Some("docker login …"),
        "{seen:?}"
    );
    assert!(seen.iter().all(|(_, secret, _)| !secret), "{seen:?}");
}
