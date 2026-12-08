//! The side pane reads one directory per tab (#407): the current directory the core keeps (#405). Files (the list, the
//! tree) and Changes answer from it alike, an ended tab included, and never open a directory that is not on this PC
//! or that the core may not touch.
//!
//! The stand-in shell is the fake agent: `emit` prints the reports a real shell prints, then stays up. No test touches
//! a real share: a network path is refused by its text before any disk call, and an installed distro's share is
//! covered by unit tests that inject the distro list (`server::place`, `server::files`).

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5556;
const ORIGIN: &str = "http://tauri.localhost";

/// A profile of `family` whose program is the fake agent with `args`.
fn profile_of(id: &str, family: ShellFamily, args: &[&str]) -> Profile {
    let mut command = vec![env!("CARGO_BIN_EXE_fake-agent").to_string()];
    command.extend(args.iter().map(|a| a.to_string()));
    Profile {
        id: id.into(),
        name: id.into(),
        command,
        family,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

fn profile(id: &str, args: &[&str]) -> Profile {
    profile_of(id, ShellFamily::Posix, args)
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

async fn send(app: &axum::Router, method: &str, path: &str, body: Option<serde_json::Value>) -> (StatusCode, String) {
    let res = app.clone().oneshot(api(method, path, body)).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 4 * 1024 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn json(app: &axum::Router, method: &str, path: &str, body: Option<serde_json::Value>) -> serde_json::Value {
    let (status, text) = send(app, method, path, body).await;
    assert_eq!(status, StatusCode::OK, "{path}: {text}");
    serde_json::from_str(&text).unwrap()
}

/// Opens a tab of `profile_id` launched in `cwd`, and returns its id.
async fn open(app: &axum::Router, profile_id: &str, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile_id, "cwd": cwd.to_string_lossy(),
    });
    json(app, "POST", "/v1/sessions", Some(body)).await["tab_id"]
        .as_str()
        .unwrap()
        .to_string()
}

async fn row(app: &axum::Router, tab: &str) -> serde_json::Value {
    json(app, "GET", "/v1/sessions", None).await["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
        .unwrap_or_else(|| panic!("{tab} is not listed"))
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
        assert!(start.elapsed() < Duration::from_secs(20), "never: {what}: {info}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn stop(st: &AppState, tab: &str) {
    if let Some(session) = st.remove_session(tab) {
        session.force_kill();
    }
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The path as the core spells it: canonical, without the `\\?\` prefix.
fn canon(path: &Path) -> String {
    let real = std::fs::canonicalize(path).unwrap();
    let text = real.to_string_lossy().into_owned();
    text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
}

/// The OSC 7 report a shell prints for `dir` on `host`.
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

/// Ends the reports: once the tab's row carries the attention this prints, every report before it has been folded.
const SYNCED: &str = "\x1b]9;synced\x1b\\";

/// A folder with a `.git` folder in it, so the walk finds a checkout. Nothing runs git there.
fn checkout(base: &Path, name: &str) -> std::path::PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(dir.join(".git")).unwrap();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    dir
}

/// The root the Files list reports for `tab`, or the status when it has none.
async fn files_root(app: &axum::Router, tab: &str) -> Result<String, StatusCode> {
    let (status, body) = send(app, "GET", &format!("/v1/sessions/{tab}/files"), None).await;
    if status != StatusCode::OK {
        return Err(status);
    }
    Ok(serde_json::from_str::<serde_json::Value>(&body).unwrap()["root"]
        .as_str()
        .unwrap()
        .to_string())
}

/// The root the Files tree reports for `tab`, or the status when it has none.
async fn tree_root(app: &axum::Router, tab: &str) -> Result<String, StatusCode> {
    let body = serde_json::json!({ "dirs": [{ "dir": "", "stamp": null }] });
    let (status, body) = send(app, "POST", &format!("/v1/sessions/{tab}/tree"), Some(body)).await;
    if status != StatusCode::OK {
        return Err(status);
    }
    Ok(serde_json::from_str::<serde_json::Value>(&body).unwrap()["root"]
        .as_str()
        .unwrap()
        .to_string())
}

/// The answer of the Changes route for `tab`: its status and, when it answers, its kind and folder.
async fn changes_of(app: &axum::Router, tab: &str) -> (StatusCode, String, String) {
    let body = serde_json::json!({ "stamp": null, "hide_whitespace": false });
    let (status, text) = send(app, "POST", &format!("/v1/sessions/{tab}/changes"), Some(body)).await;
    if status != StatusCode::OK {
        return (status, String::new(), String::new());
    }
    let reply: serde_json::Value = serde_json::from_str(&text).unwrap();
    (
        status,
        reply["kind"].as_str().unwrap_or_default().to_string(),
        reply["folder"].as_str().unwrap_or_default().to_string(),
    )
}

/// A tab that has ended has no process, and its tree reads where it was, as the open tab did: the one current
/// directory the core keeps, not the launch folder its row also carries.
#[tokio::test]
async fn an_ended_tab_is_read_in_its_current_directory_and_not_its_launch_directory() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = scratch.path().join("launch");
    std::fs::create_dir_all(&launch).unwrap();
    let moved = checkout(scratch.path(), "moved");
    let reports = osc7("localhost", &text(&moved.join("sub")));
    let first = state_in(home.path(), vec![profile("reporter", &["emit", &reports])]);
    let app = router(first.clone());
    let tab = open(&app, "reporter", &launch).await;
    let moved_text = text(&moved.join("sub"));
    until_row(&app, &tab, "the report is folded", |r| {
        r["current_dir"] == moved_text.as_str()
    })
    .await;
    assert_eq!(files_root(&app, &tab).await, Ok(canon(&moved)));
    // The tab was saved with its directory once it moved (a layout write follows each change).
    let started = Instant::now();
    loop {
        let saved = std::fs::read_to_string(home.path().join("layout.json")).unwrap_or_default();
        if saved.contains(&tab) && saved.contains("moved") {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(20),
            "the tab was never saved: {saved}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The power goes: the process is killed and nothing is closed, and a core started later lists the tab as ended.
    stop(&first, &tab);
    drop(app);
    drop(first);

    let second = state_in(home.path(), vec![profile("reporter", &["sleep"])]);
    let app = router(second.clone());
    let info = row(&app, &tab).await;
    assert_eq!(info["state"]["kind"], "ended", "{info}");
    assert_eq!(info["cwd"], text(&launch), "{info}");
    assert_eq!(files_root(&app, &tab).await, Ok(canon(&moved)));
    assert_eq!(tree_root(&app, &tab).await, Ok(canon(&moved)));
    let (status, _, folder) = changes_of(&app, &tab).await;
    assert_eq!(status, StatusCode::OK);
    // Changes names the checkout Files is rooted at.
    assert_eq!(folder, canon(&moved));
}

/// Over `ssh` the remote shell reports a directory of another machine. It becomes no current directory (#403), so
/// no side-pane feature opens it here, even when this PC has a folder of the same text.
#[tokio::test]
async fn an_ssh_tabs_remote_directory_is_never_opened_on_this_pc() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = checkout(scratch.path(), "launch");
    // The remote directory's text is a folder that exists here, and a checkout at that.
    let lookalike = checkout(scratch.path(), "lookalike");
    let reports = [
        osc7("build-box.example", &text(&lookalike.join("sub"))),
        format!(
            "\x1b]3008;start=1;user=me;hostname=build-box.example;cwd={}\x1b\\",
            text(&lookalike.join("sub"))
        ),
        SYNCED.to_string(),
    ]
    .concat();
    let st = state_in(home.path(), vec![profile("ssh", &["emit", &reports])]);
    let app = router(st.clone());
    let tab = open(&app, "ssh", &launch).await;
    let info = until_row(&app, &tab, "the reports are folded", |r| !r["attention"].is_null()).await;
    assert_eq!(info["current_dir"], text(&launch), "{info}");

    assert_eq!(files_root(&app, &tab).await, Ok(canon(&launch)));
    assert_eq!(tree_root(&app, &tab).await, Ok(canon(&launch)));
    let (status, _, folder) = changes_of(&app, &tab).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(folder, canon(&launch));
    stop(&st, &tab);
}

/// A shell in a network folder is refused by Files and by Changes alike, and neither falls back to the launch
/// folder or touches the share: the guard reads the text, so no disk call is made for it.
#[tokio::test]
async fn a_reported_network_folder_is_refused_by_files_and_changes_alike() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = checkout(scratch.path(), "launch");
    for share in [r"\\192.0.2.1\share\proj", r"\\wsl.localhost.evil\Ubuntu\home"] {
        let reports = [osc7("localhost", share), SYNCED.to_string()].concat();
        let st = state_in(home.path(), vec![profile("reporter", &["emit", &reports])]);
        let app = router(st.clone());
        let tab = open(&app, "reporter", &launch).await;
        let info = until_row(&app, &tab, "the report is folded", |r| !r["attention"].is_null()).await;
        assert_eq!(info["current_dir"], share, "{info}");

        assert_eq!(files_root(&app, &tab).await, Err(StatusCode::NOT_FOUND), "{share}");
        assert_eq!(tree_root(&app, &tab).await, Err(StatusCode::NOT_FOUND), "{share}");
        let (status, kind, _) = changes_of(&app, &tab).await;
        assert_eq!((status, kind.as_str()), (StatusCode::OK, "refused"), "{share}");
        stop(&st, &tab);
    }
}

/// A WSL tab's `/mnt/<drive>/…` directory opens through its drive, with no distro to ask for.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tabs_mnt_directory_opens_through_its_drive() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    let launch = scratch.path().join("launch");
    std::fs::create_dir_all(&launch).unwrap();
    let repo = checkout(scratch.path(), "repo");
    let real = canon(&repo.join("sub"));
    let (drive, rest) = real.split_at(2);
    let linux = format!("/mnt/{}{}", drive[..1].to_lowercase(), rest.replace('\\', "/"));
    let reports = [osc7("localhost", &linux), SYNCED.to_string()].concat();
    let st = state_in(
        home.path(),
        vec![profile_of("wsl", ShellFamily::Wsl, &["emit", &reports, "-d", "Ubuntu"])],
    );
    let app = router(st.clone());
    let tab = open(&app, "wsl", &launch).await;
    until_row(&app, &tab, "the report is folded", |r| !r["attention"].is_null()).await;

    assert_eq!(files_root(&app, &tab).await, Ok(canon(&repo)));
    assert_eq!(tree_root(&app, &tab).await, Ok(canon(&repo)));
    stop(&st, &tab);
}
