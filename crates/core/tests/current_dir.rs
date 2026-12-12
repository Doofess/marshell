//! A tab's current directory (#405): the tab's info carries it beside its launch directory (`cwd`), it follows the
//! shell's directory reports, every change is pushed on `/v1/events`, and it is saved with the tab, so a restart lists
//! the tab where it was, after a clean quit or a killed process alike.
//!
//! The stand-in shell is the fake agent: `emit` prints the reports a real shell prints, then stays up.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use futures_util::StreamExt;
use marshell_core::server::{AppState, CoreConfig, RunningCore, router, start};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";

/// A profile whose program is the fake agent with `args`. No integration script applies to it.
fn profile(id: &str, args: &[&str]) -> Profile {
    let mut command = vec![env!("CARGO_BIN_EXE_fake-agent").to_string()];
    command.extend(args.iter().map(|a| a.to_string()));
    Profile {
        id: id.into(),
        name: id.into(),
        command,
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn state_in(home: &Path, profiles: Vec<Profile>) -> AppState {
    common::tie_children_to_test();
    AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.to_path_buf(), profiles)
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

async fn json_of(res: axum::response::Response) -> serde_json::Value {
    let bytes = axum::body::to_bytes(res.into_body(), 256 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

/// Opens a tab of `profile_id` launched in `cwd`, and returns its id.
async fn open(app: &axum::Router, profile_id: &str, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile_id, "cwd": cwd.to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await["tab_id"].as_str().unwrap().to_string()
}

async fn row(app: &axum::Router, tab: &str) -> serde_json::Value {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    json_of(res).await["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap_or_else(|| panic!("{tab} is not listed"))
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The OSC 7 report a shell prints for `dir` on `host`, its path percent-encoded as Marshell's scripts encode it.
fn osc7(host: &str, dir: &str) -> String {
    let mut path = String::new();
    for byte in dir.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                path.push(byte as char)
            }
            _ => path.push_str(&format!("%{byte:02X}")),
        }
    }
    let slash = if path.starts_with('/') { "" } else { "/" };
    format!("\x1b]7;file://{host}{slash}{path}\x1b\\")
}

/// Polls the tab's row until `done` holds, or fails with `what` and the last row.
async fn until_row(
    app: &axum::Router,
    tab: &str,
    what: &str,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let start = Instant::now();
    loop {
        let info = row(app, tab).await;
        if done(&info) {
            return info;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "never: {what}: {info}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

#[tokio::test]
async fn a_tab_that_has_reported_nothing_is_in_its_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let st = state_in(home.path(), vec![profile("quiet", &["sleep"])]);
    let app = router(st.clone());
    let tab = open(&app, "quiet", launch.path()).await;

    let info = row(&app, &tab).await;
    assert_eq!(info["cwd"], text(launch.path()), "{info}");
    assert_eq!(info["current_dir"], text(launch.path()), "{info}");
    stop(&st, &tab);
}

/// A shell Marshell has no integration script for still reports its directory (a prompt theme's own OSC 7), and the
/// tab follows it as it follows one of Marshell's own shells.
#[tokio::test]
async fn the_shells_report_moves_the_current_directory_and_the_launch_directory_stays() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = launch.path().join("100% sür");
    let report = osc7("localhost", &text(&moved));
    let st = state_in(home.path(), vec![profile("reporter", &["emit", &report])]);
    let app = router(st.clone());
    let tab = open(&app, "reporter", launch.path()).await;

    let info = until_row(&app, &tab, "the tab follows the report", |r| {
        r["current_dir"] == text(&moved)
    })
    .await;
    assert_eq!(info["cwd"], text(launch.path()), "{info}");
    assert_eq!(info["subfolder"], "100% sür", "{info}");
    stop(&st, &tab);
}

/// Over `ssh`, the remote shell reports a directory on another machine: OSC 7 naming another host, or OSC 3008. Neither
/// is a directory on this PC, so the tab stays where its own shell last said.
#[tokio::test]
async fn a_remote_report_leaves_the_current_directory_unchanged() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let here = launch.path().join("here");
    let reports = [
        osc7("localhost", &text(&here)),
        osc7("build-box.example", "/home/me/elsewhere"),
        "\x1b]3008;start=1;user=me;hostname=build-box.example;cwd=/home/me/other\x1b\\".to_string(),
        // Read after the reports before it: once the row shows it, they have all been folded.
        "\x1b]9;synced\x1b\\".to_string(),
    ]
    .concat();
    let st = state_in(home.path(), vec![profile("ssh", &["emit", &reports])]);
    let app = router(st.clone());
    let tab = open(&app, "ssh", launch.path()).await;

    // Each report waits for the foreground watcher's next reading, which finds no `ssh`: the local one is the shell's.
    until_row(&app, &tab, "the reports are folded and placed", |r| {
        !r["attention"].is_null() && r["current_dir"] == text(&here)
    })
    .await;
    // A later reading places the remote ones too, as nobody's.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let info = row(&app, &tab).await;
    assert_eq!(info["current_dir"], text(&here), "{info}");
    stop(&st, &tab);
}

/// The window never polls for the current directory: the change comes to it on `/v1/events`.
#[tokio::test]
async fn a_change_of_directory_is_pushed_on_the_events_socket() {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = launch.path().join("moved");
    let core = start_core(home.path()).await;
    let mut ws = events(&core).await;
    let report = osc7("localhost", &text(&moved));
    let tab = open_over_http(&core, &launch, &["emit", &report]).await;

    let start = Instant::now();
    loop {
        let event = next_event(&mut ws).await;
        let row = event["data"]["sessions"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["tab_id"] == tab.as_str()).cloned());
        if event["type"] == "sessions"
            && let Some(row) = row
            && row["current_dir"] == text(&moved)
        {
            assert_eq!(row["cwd"], text(launch.path()), "{row}");
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no event moved the tab: {event}"
        );
    }
    core.shutdown();
}

/// layout.json keeps each tab's current directory as it changes, so a core started after this one was killed lists the
/// tab where it was.
#[tokio::test]
async fn the_current_directory_comes_back_after_the_process_was_killed() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = launch.path().join("moved");
    let report = osc7("localhost", &text(&moved));
    let first = state_in(home.path(), vec![profile("reporter", &["emit", &report])]);
    let app = router(first.clone());
    let tab = open(&app, "reporter", launch.path()).await;
    until_saved(home.path(), &tab, &text(&moved)).await;
    // The power goes: the process is killed and nothing is closed.
    stop(&first, &tab);
    drop(app);
    drop(first);

    let second = state_in(home.path(), vec![profile("reporter", &["sleep"])]);
    let app = router(second.clone());
    let info = row(&app, &tab).await;
    assert_eq!(info["state"]["kind"], "ended", "{info}");
    assert_eq!(info["cwd"], text(launch.path()), "{info}");
    assert_eq!(info["current_dir"], text(&moved), "{info}");
    assert_eq!(info["subfolder"], "moved", "{info}");
}

/// The same after a clean quit, which ends every tab's process first.
#[tokio::test]
async fn the_current_directory_comes_back_after_a_clean_quit() {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = launch.path().join("moved");
    let core = start_core(home.path()).await;
    let report = osc7("localhost", &text(&moved));
    let tab = open_over_http(&core, &launch, &["emit", &report]).await;
    until_saved(home.path(), &tab, &text(&moved)).await;
    core.shutdown();

    let second = state_in(home.path(), Vec::new());
    let app = router(second.clone());
    let info = row(&app, &tab).await;
    assert_eq!(info["state"]["kind"], "ended", "{info}");
    assert_eq!(info["cwd"], text(launch.path()), "{info}");
    assert_eq!(info["current_dir"], text(&moved), "{info}");
}

/// A layout.json written before the current directory was saved lists its tabs in their launch directory.
#[tokio::test]
async fn a_tab_saved_before_the_current_directory_was_kept_comes_back_in_its_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let doc = serde_json::json!({
        "version": 1,
        "tabs": [{ "tab_id": "told", "number": 1, "name": "old", "agent": null, "profile_id": "reporter", "cwd": text(launch.path()) }],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), doc.to_string()).unwrap();

    let st = state_in(home.path(), vec![profile("reporter", &["sleep"])]);
    let app = router(st.clone());
    let info = row(&app, "told").await;
    assert_eq!(info["current_dir"], text(launch.path()), "{info}");
}

/// A Resume whose process can't start (here a missing program; a declined UAC prompt is the same) leaves the tab where
/// it was, in the list and in layout.json: the next Resume still knows the directory.
#[tokio::test]
async fn a_resume_that_cannot_start_keeps_the_saved_current_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = launch.path().join("moved");
    let doc = serde_json::json!({
        "version": 1,
        "tabs": [{ "tab_id": "tgone", "number": 1, "name": "gone", "agent": null, "profile_id": "gone",
                   "cwd": text(launch.path()), "current_dir": text(&moved) }],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), doc.to_string()).unwrap();
    let missing = Profile {
        command: vec![text(&home.path().join("no-such-shell-marshell-test.exe"))],
        ..profile("gone", &[])
    };
    let st = state_in(home.path(), vec![missing]);
    let app = router(st.clone());

    let res = app
        .clone()
        .oneshot(api(
            "POST",
            "/v1/sessions/tgone/resume",
            Some(serde_json::json!({ "cols": 80, "rows": 24 })),
        ))
        .await
        .unwrap();
    assert!(!res.status().is_success(), "the missing program started");
    let info = row(&app, "tgone").await;
    assert_eq!(info["current_dir"], text(&moved), "{info}");
    // A rename is saved after the failed start's own change, so once layout.json has it, it has that change too.
    let res = app
        .clone()
        .oneshot(api(
            "PATCH",
            "/v1/sessions/tgone",
            Some(serde_json::json!({ "name": "renamed" })),
        ))
        .await
        .unwrap();
    assert!(res.status().is_success(), "rename refused: {}", res.status());
    let start = Instant::now();
    let saved = loop {
        let doc: serde_json::Value =
            serde_json::from_slice(&std::fs::read(home.path().join("layout.json")).unwrap()).unwrap_or_default();
        let tab = doc["tabs"][0].clone();
        if tab["name"] == "renamed" {
            break tab;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the rename was never saved: {tab}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(saved["current_dir"], text(&moved), "{saved}");
}

/// The path as the core spells a checkout: canonical, without the `\\?\` prefix.
fn canon(path: &Path) -> String {
    let real = std::fs::canonicalize(path).unwrap();
    let text = real.to_string_lossy().into_owned();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// A folder with a `.git` folder and a `src\deep` folder in it, so the walk up finds a checkout. Nothing runs git there.
fn checkout(base: &Path, name: &str) -> std::path::PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("src").join("deep")).unwrap();
    dir
}

/// #524: a `cd` deep into another checkout names that checkout's root as the tab's current project, the same rule as
/// the Files tree (#407), while `project` stays the launch folder's.
#[tokio::test]
async fn a_cd_into_another_checkouts_subfolder_names_its_root_as_the_current_project() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = checkout(scratch.path(), "launch");
    let other = checkout(scratch.path(), "other");
    let deep = other.join("src").join("deep");
    let report = osc7("localhost", &text(&deep));
    let st = state_in(home.path(), vec![profile("reporter", &["emit", &report])]);
    let app = router(st.clone());
    let tab = open(&app, "reporter", &launch).await;
    let launched = row(&app, &tab).await;

    let info = until_row(&app, &tab, "the tab names the other checkout", |r| {
        r["current_dir"] == text(&deep) && r["current_project"] == canon(&other)
    })
    .await;
    assert_eq!(info["project"], launched["project"], "{info}");
    assert_eq!(info["cwd"], text(&launch), "{info}");
    stop(&st, &tab);
}

/// The current project comes to the window on `/v1/events` with the move that changed it.
#[tokio::test]
async fn the_current_project_is_pushed_on_the_events_socket() {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let other = checkout(scratch.path(), "other");
    let core = start_core(home.path()).await;
    let mut ws = events(&core).await;
    let report = osc7("localhost", &text(&other));
    let tab = open_over_http(&core, &launch, &["emit", &report]).await;

    let start = Instant::now();
    loop {
        let event = next_event(&mut ws).await;
        let row = event["data"]["sessions"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["tab_id"] == tab.as_str()).cloned());
        if event["type"] == "sessions"
            && let Some(row) = row
            && row["current_project"] == canon(&other)
        {
            assert_eq!(row["current_dir"], text(&other), "{row}");
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "no event named the other checkout: {event}"
        );
    }
    core.shutdown();
}

/// ADR 0008: a network directory is no project Marshell opens, so a tab there names none, not the share's text. A
/// tab beside it in a checkout shows the lookups have run.
#[tokio::test]
async fn a_tab_in_a_network_directory_has_no_current_project() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = checkout(scratch.path(), "launch");
    let other = checkout(scratch.path(), "other");
    let share = r"\\192.0.2.1\share\proj";
    let tab = |id: &str, current: &str| {
        serde_json::json!({ "tab_id": id, "number": 1, "name": id, "agent": null, "profile_id": "reporter",
                            "cwd": text(&launch), "current_dir": current })
    };
    let doc = serde_json::json!({
        "version": 1,
        "tabs": [tab("tshare", share), tab("tlocal", &text(&other.join("src")))],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), doc.to_string()).unwrap();
    let st = state_in(home.path(), vec![profile("reporter", &["sleep"])]);
    let app = router(st.clone());

    until_row(&app, "tlocal", "the restored tab names its checkout", |r| {
        r["current_project"] == canon(&other)
    })
    .await;
    let info = row(&app, "tshare").await;
    assert_eq!(info["current_dir"], share, "{info}");
    assert!(info.get("current_project").is_none(), "{info}");
}

/// How many times the WSL tab tests below were asked which distros run.
#[cfg(windows)]
static RUNNING_ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// A running WSL tab that moved into a checkout through its drive (`/mnt/<drive>/…`), with `running` as what `wsl.exe`
/// says runs. Its distro is one no PC has, so nothing is ever read in one. The folders stay while the returned pair
/// lives.
#[cfg(windows)]
#[allow(clippy::type_complexity)]
async fn wsl_tab_in_a_checkout(
    running: fn() -> Vec<String>,
) -> (
    AppState,
    axum::Router,
    String,
    String,
    (tempfile::TempDir, tempfile::TempDir),
) {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let repo = checkout(scratch.path(), "repo");
    let real = canon(&repo.join("src"));
    let (drive, rest) = real.split_at(2);
    let linux = format!("/mnt/{}{}", drive[..1].to_lowercase(), rest.replace('\\', "/"));
    let report = osc7("localhost", &linux);
    let wsl = Profile {
        family: ShellFamily::Wsl,
        ..profile("wsl", &["emit", &report, "-d", "MarshellNoSuchDistro"])
    };
    let st = state_in(home.path(), vec![wsl])
        .with_running_distros(running)
        .with_default_distro(|| None);
    let app = router(st.clone());
    let tab = open(&app, "wsl", scratch.path()).await;
    until_row(&app, &tab, "the report is folded", |r| {
        r["current_dir"] == linux.as_str()
    })
    .await;
    let repo = canon(&repo);
    (st, app, tab, repo, (home, scratch))
}

/// Fix round 1, Important 1 (#437's ruling 4: background work never starts a distro): a WSL tab is looked up only while
/// its distro runs, as `wsl.exe` says right before the lookup. While it says the distro is stopped the tab names no
/// project, though its folder is on this PC's drive; once it says the distro runs, the tab names its checkout.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tab_names_a_current_project_only_while_its_distro_runs() {
    use std::sync::atomic::Ordering;
    let (st, app, tab, _, _dirs) = wsl_tab_in_a_checkout(|| {
        RUNNING_ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Vec::new()
    })
    .await;
    let start = Instant::now();
    while RUNNING_ASKED.load(Ordering::SeqCst) == 0 {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "WSL was never asked which distros run"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let info = row(&app, &tab).await;
    assert!(info.get("current_project").is_none(), "{info}");
    stop(&st, &tab);

    let (st, app, tab, repo, _dirs) = wsl_tab_in_a_checkout(|| vec!["MarshellNoSuchDistro".into()]).await;
    until_row(&app, &tab, "the tab names its checkout", |r| {
        r["current_project"] == repo.as_str()
    })
    .await;
    stop(&st, &tab);
}

/// `dir` as a WSL tab names it: `/mnt/<drive>/…`.
#[cfg(windows)]
fn on_mnt(dir: &Path) -> String {
    let real = canon(dir);
    let (drive, rest) = real.split_at(2);
    format!("/mnt/{}{}", drive[..1].to_lowercase(), rest.replace('\\', "/"))
}

/// Fix round 2, Important 1: a restored WSL tab is Running before its process is in place (Resume broadcasts it first),
/// so its first lookup has to wait; once the process has started it is looked up again, though neither its directory
/// nor anything else on its row moved, and with its distro running it names its checkout.
#[cfg(windows)]
#[tokio::test]
async fn a_resumed_wsl_tab_names_its_current_project_once_its_process_starts() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = scratch.path().join("launch");
    std::fs::create_dir_all(&launch).unwrap();
    let repo = checkout(scratch.path(), "repo");
    let linux = on_mnt(&repo.join("src"));
    let doc = serde_json::json!({
        "version": 1,
        "tabs": [{ "tab_id": "twsl", "number": 1, "name": "wsl", "agent": null, "profile_id": "wsl",
                   "cwd": text(&launch), "current_dir": linux }],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), doc.to_string()).unwrap();
    let wsl = Profile {
        family: ShellFamily::Wsl,
        ..profile("wsl", &["sleep", "-d", "MarshellNoSuchDistro"])
    };
    let st = state_in(home.path(), vec![wsl])
        .with_running_distros(|| vec!["MarshellNoSuchDistro".into()])
        .with_default_distro(|| None);
    let app = router(st.clone());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(row(&app, "twsl").await.get("current_project").is_none());

    let res = app
        .clone()
        .oneshot(api(
            "POST",
            "/v1/sessions/twsl/resume",
            Some(serde_json::json!({ "cols": 80, "rows": 24 })),
        ))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let info = until_row(&app, "twsl", "the resumed tab names its checkout", |r| {
        r["current_project"] == canon(&repo)
    })
    .await;
    assert_eq!(info["current_dir"], linux.as_str(), "{info}");
    stop(&st, "twsl");
}

/// How many times the test below asked what a drive is.
static DRIVE_ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Fix round 2, Minor 2 (the owner's ruling 44 on #410, ADR 0008): a directory on a mapped network drive is a network
/// location, judged by its drive's type alone, so the tab names no current project, not even its launch folder's,
/// which the Files tree falls back to for a folder it can't find. A tab beside it on a local drive is named.
#[tokio::test]
async fn a_tab_on_a_mapped_network_drive_has_no_current_project() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = checkout(scratch.path(), "launch");
    let other = checkout(scratch.path(), "other");
    let tab = |id: &str, current: &str| {
        serde_json::json!({ "tab_id": id, "number": 1, "name": id, "agent": null, "profile_id": "reporter",
                            "cwd": text(&launch), "current_dir": current })
    };
    let doc = serde_json::json!({
        "version": 1,
        "tabs": [tab("tmapped", r"Y:\proj"), tab("tlocal", &text(&other.join("src")))],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), doc.to_string()).unwrap();
    let st = state_in(home.path(), vec![profile("reporter", &["sleep"])]).with_drive_is_remote(|drive| {
        DRIVE_ASKED.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drive == 'Y'
    });
    let app = router(st.clone());

    until_row(&app, "tlocal", "the tab on a local drive names its checkout", |r| {
        r["current_project"] == canon(&other)
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let info = row(&app, "tmapped").await;
    assert!(info.get("current_project").is_none(), "{info}");
    assert!(DRIVE_ASKED.load(std::sync::atomic::Ordering::SeqCst) >= 1);
}

/// How many times the test below asked for the default WSL distro.
#[cfg(windows)]
static DEFAULT_ASKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Fix round 2, Minor 5 (#437's ruling 4): a WSL tab whose profile names no distro is in its default distro, and
/// finding its current project never asks `wsl.exe` which that is, even while it runs: its Linux directory has no place
/// and the tab names no project.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tab_of_the_default_distro_never_has_it_asked() {
    use std::sync::atomic::Ordering;
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let report = osc7("localhost", "/home/me/proj");
    let wsl = Profile {
        family: ShellFamily::Wsl,
        ..profile("wsl", &["emit", &report])
    };
    let st = state_in(home.path(), vec![wsl])
        .with_running_distros(Vec::new)
        .with_default_distro(|| {
            DEFAULT_ASKED.fetch_add(1, Ordering::SeqCst);
            Some("MarshellNoSuchDistro".into())
        });
    let app = router(st.clone());
    let tab = open(&app, "wsl", launch.path()).await;
    until_row(&app, &tab, "the report is folded", |r| {
        r["current_dir"] == "/home/me/proj"
    })
    .await;
    tokio::time::sleep(Duration::from_millis(1000)).await;
    let info = row(&app, &tab).await;
    stop(&st, &tab);
    assert!(info.get("current_project").is_none(), "{info}");
    assert_eq!(DEFAULT_ASKED.load(Ordering::SeqCst), 0, "the default distro was asked");
}

/// Polls layout.json until it saves `tab` in `dir`.
async fn until_saved(home: &Path, tab: &str, dir: &str) {
    let saved = || -> Option<serde_json::Value> {
        let doc: serde_json::Value = serde_json::from_slice(&std::fs::read(home.join("layout.json")).ok()?).ok()?;
        doc["tabs"].as_array()?.iter().find(|t| t["tab_id"] == tab).cloned()
    };
    let start = Instant::now();
    loop {
        let tab = saved();
        if tab.as_ref().is_some_and(|t| t["current_dir"] == dir) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "layout.json never saved the tab in {dir}: {tab:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn start_core(home: &Path) -> RunningCore {
    start(CoreConfig {
        home: home.to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: None,
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
        doctor_on_start: false,
        default_folder: None,
        dev_build: false,
        dev_scratch_home: false,
    })
    .await
    .unwrap()
}

/// Opens a tab over the core's own port that runs the fake agent with `args`, launched in `cwd`.
async fn open_over_http(core: &RunningCore, cwd: &tempfile::TempDir, args: &[&str]) -> String {
    let url = format!("http://127.0.0.1:{}/v1/sessions", core.endpoint.port);
    let token = core.endpoint.token.clone();
    let mut shell = vec![env!("CARGO_BIN_EXE_fake-agent").to_string()];
    shell.extend(args.iter().map(|a| a.to_string()));
    let body = serde_json::json!({ "cols": 80, "rows": 24, "shell": shell, "cwd": text(cwd.path()) });
    tokio::task::spawn_blocking(move || {
        let mut res = ureq::post(&url)
            .header("Authorization", &format!("Bearer {token}"))
            .send_json(&body)
            .unwrap();
        let created: serde_json::Value = res.body_mut().read_json().unwrap();
        created["tab_id"].as_str().unwrap().to_string()
    })
    .await
    .unwrap()
}

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn events(core: &RunningCore) -> Ws {
    let mut req = format!("ws://127.0.0.1:{}/v1/events", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("marshell.v1, token.{}", core.endpoint.token).parse().unwrap(),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    ws
}

async fn next_event(ws: &mut Ws) -> serde_json::Value {
    let msg = tokio::time::timeout(Duration::from_secs(10), ws.next())
        .await
        .expect("no event within 10 s")
        .expect("socket ended")
        .expect("socket error");
    match msg {
        Message::Text(t) => serde_json::from_str(t.as_str()).unwrap(),
        other => panic!("expected a text frame, got {other:?}"),
    }
}
