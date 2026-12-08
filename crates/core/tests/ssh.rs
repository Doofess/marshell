//! An SSH tab (#409): the foreground watcher finds the `ssh` in front of a tab's shell, the row names the machine it
//! reaches (`ssh -G`'s answer, or the command line's where the SSH config runs a command to decide) and the remote
//! shell's directory, and both go when the `ssh` does. The tab's own current directory stays where its shell was.
//!
//! The `ssh` is a stand-in: a copy of the fake agent named `ssh-marshell-test.exe`, never `ssh.exe`, under a scratch home
//! whose `.ssh/config` the test writes. Windows only: it runs under `cmd.exe`, so the process chain has a shell to read.
#![cfg(windows)]

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
/// The stand-in's name, and the program name the watcher is told is `ssh`.
const SSH: &str = "ssh-marshell-test";

/// A `cmd /k` tab that runs the stand-in from the tab's folder (`cmd` here doesn't search the current folder, so
/// `.\`), as `ssh -p 2200 me@box.example`. It "logs in" until the file `go` exists (`release`), or at once with none,
/// prints `reports`, and stays `stays_ms`, so the shell is then left with nothing in front.
fn profile(reports: &str, stays_ms: u64, go: Option<&Path>) -> Profile {
    let line = format!(r".\{SSH}.exe -p 2200 me@box.example");
    let command = ["cmd.exe", "/d", "/k", &line].map(String::from).to_vec();
    profile_running(command, reports, stays_ms, go)
}

/// A tab whose own program is `command`, the stand-in told as `profile` says.
fn profile_running(command: Vec<String>, reports: &str, stays_ms: u64, go: Option<&Path>) -> Profile {
    let mut env: Vec<(String, String)> = vec![
        ("FAKE_SSH_EMIT".into(), reports.into()),
        ("FAKE_SSH_FOR_MS".into(), stays_ms.to_string()),
    ];
    if let Some(go) = go {
        env.push(("FAKE_SSH_GO".into(), go.to_string_lossy().into_owned()));
    }
    Profile {
        id: "ssh".into(),
        name: "ssh".into(),
        command,
        family: ShellFamily::Cmd,
        cwd: None,
        env,
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    }
}

/// A Marshell home, the folder the tab runs in (holding the stand-in), the home whose `.ssh/config` is `config`, and
/// a ProgramData folder standing in for the machine's, with no `ssh\ssh_config` unless a test writes one.
struct Scratch {
    home: tempfile::TempDir,
    folder: tempfile::TempDir,
    ssh_home: tempfile::TempDir,
    program_data: tempfile::TempDir,
}

impl Scratch {
    fn stand_in(&self) -> String {
        self.folder
            .path()
            .join(format!("{SSH}.exe"))
            .to_string_lossy()
            .into_owned()
    }

    /// Writes the system-wide config the stand-in, a Windows OpenSSH by its folder, reads.
    fn system_config(&self, text: &str) {
        let ssh = self.program_data.path().join("ssh");
        std::fs::create_dir_all(&ssh).unwrap();
        std::fs::write(ssh.join("ssh_config"), text).unwrap();
    }

    fn g_ran(&self) -> std::path::PathBuf {
        self.ssh_home.path().join(".ssh").join("g-ran")
    }
}

fn scratch(config: &str) -> Scratch {
    common::tie_children_to_test();
    let scratch = Scratch {
        home: tempfile::tempdir().unwrap(),
        folder: tempfile::tempdir().unwrap(),
        ssh_home: tempfile::tempdir().unwrap(),
        program_data: tempfile::tempdir().unwrap(),
    };
    std::fs::copy(env!("CARGO_BIN_EXE_fake-agent"), scratch.stand_in()).unwrap();
    std::fs::create_dir(scratch.ssh_home.path().join(".ssh")).unwrap();
    std::fs::write(scratch.ssh_home.path().join(".ssh").join("config"), config).unwrap();
    scratch
}

/// The state, its tab's stand-in waiting for `release` (`gated`) before it reports.
fn state_in(scratch: &Scratch, reports: &str, stays_ms: u64, gated: bool) -> AppState {
    let go = gated.then(|| go_file(scratch));
    state_with(scratch, profile(reports, stays_ms, go.as_deref()))
}

fn state_with(scratch: &Scratch, profile: Profile) -> AppState {
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        scratch.home.path().to_path_buf(),
        vec![profile],
    )
    .with_ssh(
        SSH,
        scratch.ssh_home.path().to_path_buf(),
        scratch.program_data.path().to_path_buf(),
    )
}

fn go_file(scratch: &Scratch) -> std::path::PathBuf {
    scratch.home.path().join("ssh-go")
}

/// Lets a gated stand-in print its reports: once the row shows its `ssh`, so they come while it does.
fn release(scratch: &Scratch) {
    std::fs::write(go_file(scratch), "").unwrap();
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

async fn open(app: &axum::Router, cwd: &Path) -> String {
    let body = serde_json::json!({"cols": 80, "rows": 24, "profile_id": "ssh", "cwd": cwd.to_string_lossy()});
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The whole list's JSON, as the UI gets it, and the tab's row in it.
async fn listed(app: &axum::Router, tab: &str) -> (String, serde_json::Value) {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    let bytes = axum::body::to_bytes(res.into_body(), 256 * 1024).await.unwrap();
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    let list: serde_json::Value = serde_json::from_str(&text).unwrap();
    let row = list["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap();
    (text, row)
}

/// Polls the tab's row until `done` holds. On every poll on the way the list carries no line of `ssh -G` but the
/// target's, and the tab's current directory is its launch directory: no report from the remote shell ever moves it,
/// not even for a moment before the watcher sees the `ssh`.
async fn until_row(
    app: &axum::Router,
    tab: &str,
    what: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let start = Instant::now();
    loop {
        let (text, row) = listed(app, tab).await;
        for secret in ["identityfile", "id_marshell_test", "forwardagent"] {
            assert!(!text.contains(secret), "the list carries {secret}: {text}");
        }
        assert_eq!(row["current_dir"], row["cwd"], "{what}: {row}");
        if done(&row) {
            return row;
        }
        assert!(start.elapsed() < Duration::from_secs(15), "never: {what}: {row}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

/// The remote shell's reports as a real one sends them: an OSC 7 from its host, an OSC 9;9 that looks like a path on
/// this PC, and OSC 3008 last.
fn remote_reports() -> String {
    [
        "\x1b]7;file://box.example/home/gee\x1b\\",
        "\x1b]9;9;\"C:\\Users\\gee\"\x1b\\",
        "\x1b]3008;start=1;user=gee;hostname=box.example;cwd=/srv/app\x1b\\",
    ]
    .concat()
}

/// Story 27: the row names the machine `ssh -G` resolves, run on the config Marshell read and found clean, with the
/// scratch home; the remote shell's directory follows its reports, and the tab's own directory never does. Both go
/// when the `ssh` ends.
#[tokio::test]
async fn an_ssh_tab_shows_the_machine_ssh_g_resolves_and_the_remote_directory() {
    let scratch = scratch("Host box.example\n  User gee\n  Port 2222\n");
    let st = state_in(&scratch, &remote_reports(), 4000, true);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let launch = scratch.folder.path().to_string_lossy().into_owned();

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    let row = until_row(&app, &tab, "the target and the remote directory", |r| {
        !r["ssh"]["target"].is_null() && r["ssh"]["directory"] == "/srv/app"
    })
    .await;
    assert_eq!(
        row["ssh"]["target"],
        serde_json::json!({"user": "gee", "host": "192.0.2.7", "port": 2222}),
        "{row}"
    );
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    // `ssh -G` ran with the home Marshell scanned, reading its configs itself as the login does: no `-F`, the
    // destination and its options in the order given.
    let ran = std::fs::read_to_string(scratch.g_ran()).unwrap();
    assert_eq!(ran, scratch.ssh_home.path().to_string_lossy());
    let args = std::fs::read_to_string(scratch.g_ran().with_file_name("g-args")).unwrap();
    assert_eq!(args.lines().collect::<Vec<_>>(), ["-G", "-p", "2200", "me@box.example"]);

    let row = until_row(&app, &tab, "the ssh goes when it ends", |r| r.get("ssh").is_none()).await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    stop(&st, &tab);
}

/// A remote shell's last report can come just before `ssh` exits, with no reading of the watcher between: a path that
/// looks like this PC's (OSC 9;9) is still the remote shell's, and never becomes the tab's directory once `ssh` is gone.
#[tokio::test]
async fn a_remote_report_just_before_ssh_exits_never_moves_the_tab() {
    let scratch = scratch("");
    let report = "\x1b]9;9;\"C:\\Users\\gee\"\x1b\\";
    let st = state_in(&scratch, report, 50, true);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let launch = scratch.folder.path().to_string_lossy().into_owned();

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    until_row(&app, &tab, "the ssh goes", |r| r.get("ssh").is_none()).await;
    // A second reading after it went.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let (_, row) = listed(&app, &tab).await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    stop(&st, &tab);
}

/// The remote shell can report before the watcher first sees the `ssh` (it reads once a second), in a shell with no
/// prompt marks to say a command started: that report is the remote shell's too, and never the tab's directory.
#[tokio::test]
async fn a_remote_report_before_the_first_sighting_never_moves_the_tab() {
    let scratch = scratch("");
    let reports = [
        "\x1b]9;9;\"C:\\Users\\gee\"\x1b\\",
        "\x1b]7;file://box.example/home/gee\x1b\\",
    ]
    .concat();
    let st = state_in(&scratch, &reports, 4000, false);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;
    let launch = scratch.folder.path().to_string_lossy().into_owned();

    let row = until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    let row = until_row(&app, &tab, "the remote directory", |r| {
        r["ssh"]["directory"] == "/home/gee"
    })
    .await;
    assert_eq!(row["current_dir"], launch.as_str(), "{row}");
    stop(&st, &tab);
}

/// Where the SSH config decides by running a command (`Match exec`), Marshell runs nothing: `ssh -G` would run it. The
/// command line's `user@host` and `-p` are the target.
#[tokio::test]
async fn a_config_with_match_exec_names_the_command_lines_target_and_runs_nothing() {
    let scratch = scratch("Match exec \"marshell-test-never-run\"\n  User other\n");
    let st = state_in(&scratch, "", 4000, false);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    let row = until_row(&app, &tab, "the command line's target", |r| {
        !r["ssh"]["target"].is_null()
    })
    .await;
    assert_eq!(
        row["ssh"]["target"],
        serde_json::json!({"user": "me", "host": "box.example", "port": 2200}),
        "{row}"
    );
    assert!(row["ssh"].get("directory").is_none(), "{row}");
    assert!(!scratch.g_ran().exists());
    stop(&st, &tab);
}

/// The owner's ruling of 2026-12-08: ssh reads the system-wide config too, so a `Match exec` there, or in a file it
/// includes, counts as one in the person's own: Marshell runs nothing, and the command line names the target.
#[tokio::test]
async fn a_system_wide_config_with_match_exec_names_the_command_lines_target_and_runs_nothing() {
    let scratch = scratch("Host box.example\n  User gee\n");
    scratch.system_config("Include 'conf.d/*.conf'\n");
    let conf_d = scratch.program_data.path().join("ssh").join("conf.d");
    std::fs::create_dir_all(&conf_d).unwrap();
    std::fs::write(conf_d.join("a.conf"), "Match exec \"marshell-test-never-run\"\n").unwrap();
    let st = state_in(&scratch, "", 4000, false);
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    let row = until_row(&app, &tab, "the command line's target", |r| {
        !r["ssh"]["target"].is_null()
    })
    .await;
    assert_eq!(
        row["ssh"]["target"],
        serde_json::json!({"user": "me", "host": "box.example", "port": 2200}),
        "{row}"
    );
    assert!(!scratch.g_ran().exists());
    stop(&st, &tab);
}

/// The owner's ruling of 2026-12-08: a tab whose own program is `ssh` (a profile with the command `ssh me@box`) is an
/// SSH tab like one whose shell runs it: the same `ssh -G` target, the same remote directory, and both go when it ends.
#[tokio::test]
async fn a_tab_whose_own_program_is_ssh_is_an_ssh_tab() {
    let scratch = scratch("");
    let command = [scratch.stand_in(), "-p".into(), "2200".into(), "me@box.example".into()].to_vec();
    let go = go_file(&scratch);
    let st = state_with(&scratch, profile_running(command, &remote_reports(), 1500, Some(&go)));
    let app = router(st.clone());
    let tab = open(&app, scratch.folder.path()).await;

    until_row(&app, &tab, "the ssh is seen", |r| r.get("ssh").is_some()).await;
    release(&scratch);
    let row = until_row(&app, &tab, "the target and the remote directory", |r| {
        !r["ssh"]["target"].is_null() && r["ssh"]["directory"] == "/srv/app"
    })
    .await;
    assert_eq!(
        row["ssh"]["target"],
        serde_json::json!({"user": "gee", "host": "192.0.2.7", "port": 2222}),
        "{row}"
    );
    let row = until_row(&app, &tab, "the ssh goes with the tab's program", |r| {
        r.get("ssh").is_none()
    })
    .await;
    assert_ne!(row["state"], "running", "{row}");
    stop(&st, &tab);
}
