//! Its own test binary, because the panic hook is process-global. The hook is installed once for
//! one home, and the tests take turns (a panic in one would otherwise land in the other's log).

use stackade_core::pty::elevated::PtyControl;
use stackade_core::pty::{PtyParts, Pull, Session, SpawnSpec};
use stackade_core::{crash, diagnostics, paths};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

fn home() -> &'static Path {
    static HOME: OnceLock<PathBuf> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = tempfile::tempdir().unwrap().keep();
        crash::install_panic_hook(&home);
        home
    })
}

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn panic_in_thread(name: &str, message: &'static str) {
    let joined = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || panic!("{message}"))
        .unwrap()
        .join();
    assert!(joined.is_err());
}

#[test]
fn panics_are_appended_to_crash_log() {
    let _turn = one_at_a_time();
    let log = paths::crash_log(home());
    let _ = std::fs::remove_file(&log);
    panic_in_thread("probe", "boom 42");
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("thread=probe"), "{text}");
    assert!(text.contains("boom 42"), "{text}");
    assert_eq!(text.lines().count(), 1, "{text}");
}

/// Its caller logs it, with no word of what the panic says.
#[test]
fn a_contained_panic_gives_its_place_and_no_line() {
    let _turn = one_at_a_time();
    let log = paths::crash_log(home());
    let _ = std::fs::remove_file(&log);
    for _ in 0..3 {
        let place = crash::contain(|| panic!("the terminal's text")).unwrap_err();
        assert!(place.contains("crash_log.rs:"), "{place}");
    }
    assert_eq!(crash::contain(|| 42), Ok(42));
    assert!(!log.exists());
    // One that nobody contains is logged as ever, also on a thread that contained one, and beside one that does.
    let place = crash::contain(|| panic_in_thread("beside", "boom beside"));
    assert_eq!(place, Ok(()));
    assert!(std::panic::catch_unwind(|| panic!("boom after")).is_err());
    let text = std::fs::read_to_string(&log).unwrap();
    assert!(text.contains("boom beside") && text.contains("boom after"), "{text}");
    assert_eq!(text.lines().count(), 2, "{text}");
}

struct NoControl;

impl PtyControl for NoControl {
    fn resize(&self, _: u16, _: u16) -> anyhow::Result<()> {
        Ok(())
    }
    fn close(&self) {}
}

/// #748: output that panics can come without end, and it is the person's. The panics here are vt100's own, which has no room for
/// the Khmer sign U+17D8 on two columns, and one in what takes the terminal's marks.
#[test]
fn a_terminals_faults_are_logged_once_and_without_its_text() {
    let _turn = one_at_a_time();
    diagnostics::log::init(home()).unwrap();
    let crashes = paths::crash_log(home());
    let _ = std::fs::remove_file(&crashes);
    let (reader, mut prints) = std::io::pipe().unwrap();
    let (exits, code) = std::sync::mpsc::channel();
    let spec = SpawnSpec {
        argv: vec![],
        cwd: None,
        env: vec![],
        env_remove: vec![],
        env_strip: None,
        cols: 2,
        rows: 5,
        on_exit: None,
        on_mark: Some(Box::new(|mark| panic!("{mark:?}"))),
        classify: Some(std::sync::Arc::new(|line| panic!("{line}"))),
        initial_command: None,
        nonce: None,
        wslenv: vec![],
    };
    let parts = PtyParts {
        reader: Box::new(reader),
        writer: Box::new(std::io::sink()),
        control: Box::new(NoControl),
        wait: Box::new(move || code.recv().unwrap_or(-1)),
        pid: None,
        elevated: false,
    };
    let session = Session::over_for_tests("t-khmer".into(), spec, parts).unwrap();
    let text = "hunter2\u{17d8}\x1b]633;E;login hunter2\x1b\\\x1b]9;hunter2\x07".repeat(200);
    let (one, two) = text.split_at(text.len() / 2);
    let deadline = Instant::now() + Duration::from_secs(5);
    let (mut at, mut printed) = (0, vec![]);
    for part in [one, two] {
        prints.write_all(part.as_bytes()).unwrap();
        let end = at + part.len() as u64;
        while at < end {
            assert!(Instant::now() < deadline, "the output stopped at {at}");
            if let Pull::Data { seq, bytes } = session.pull(at, 4096) {
                at = seq + bytes.len() as u64;
                printed.extend(bytes);
            }
        }
    }
    assert!(printed == text.as_bytes(), "the output isn't what was printed");
    drop(prints);
    exits.send(0).unwrap();
    while !matches!(session.pull(at, 4096), Pull::Exit(0)) {
        assert!(Instant::now() < deadline, "no exit");
        std::thread::sleep(Duration::from_millis(5));
    }

    let log = std::fs::read_to_string(paths::stackade_log(home())).unwrap();
    let faults: Vec<_> = log.lines().filter(|line| line.contains("t-khmer")).collect();
    assert_eq!(faults.len(), 2, "{log}");
    assert!(
        faults[0].contains("terminal's screen at ") && faults[0].contains("vt100"),
        "{log}"
    );
    assert!(
        faults[1].contains("terminal's marks at ") && faults[1].contains("crash_log.rs:"),
        "{log}"
    );
    assert!(!log.contains("hunter2"), "{log}");
    assert!(!crashes.exists(), "{}", std::fs::read_to_string(&crashes).unwrap());
}

#[test]
fn rotates_past_one_mebibyte() {
    let _turn = one_at_a_time();
    let log = paths::crash_log(home());
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, vec![b'x'; 1024 * 1024 + 1]).unwrap();
    panic_in_thread("rotate", "boom again");
    assert!(log.with_file_name("crash.log.1").exists());
    let text = std::fs::read_to_string(&log).unwrap();
    assert_eq!(text.lines().count(), 1, "{text}");
}
