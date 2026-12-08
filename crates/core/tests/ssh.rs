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
        command: ["cmd.exe", "/d", "/k", &format!(r".\{SSH}.exe -p 2200 me@box.example")]
            .map(String::from)
            .to_vec(),
        family: ShellFamily::Cmd,
        cwd: None,
        env,
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    }
}

/// A Marshell home, the folder the tab runs in (holding the stand-in), and the home whose `.ssh/config` is `config`.
struct Scratch {
    home: tempfile::TempDir,
    folder: tempfile::TempDir,
    ssh_home: tempfile::TempDir,
}

fn scratch(config: &str) -> Scratch {
    common::tie_children_to_test();
    let scratch = Scratch {
        home: tempfile::tempdir().unwrap(),
        folder: tempfile::tempdir().unwrap(),
        ssh_home: tempfile::tempdir().unwrap(),
    };
    std::fs::copy(
        env!("CARGO_BIN_EXE_fake-agent"),
        scratch.folder.path().join(format!("{SSH}.exe")),
    )
    .unwrap();
    std::fs::create_dir(scratch.ssh_home.path().join(".ssh")).unwrap();
    std::fs::write(scratch.ssh_home.path().join(".ssh").join("config"), config).unwrap();
    scratch
}

/// The state, its tab's stand-in waiting for `release` (`gated`) before it reports.
fn state_in(scratch: &Scratch, reports: &str, stays_ms: u64, gated: bool) -> AppState {
    let go = gated.then(|| go_file(scratch));
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        scratch.home.path().to_path_buf(),
        vec![profile(reports, stays_ms, go.as_deref())],
    )
    .with_ssh(SSH, scratch.ssh_home.path().to_path_buf())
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

/// Polls the tab's row until `done` holds; every list on the way carries no line of `ssh -G` but the target's.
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
    // `ssh -G` ran on the config Marshell scanned, with its home.
    let ran = std::fs::read_to_string(scratch.ssh_home.path().join(".ssh").join("g-ran")).unwrap();
    assert_eq!(ran, scratch.ssh_home.path().to_string_lossy());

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
    assert!(!scratch.ssh_home.path().join(".ssh").join("g-ran").exists());
    stop(&st, &tab);
}
