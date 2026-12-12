//! The sidebar shell panel runs in its own pty: not a tab, not saved, until "Open in a pane" adopts it.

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

fn state_in(home: &Path) -> AppState {
    state_with(home, None, None)
}

/// A state whose profile starts in `profile_cwd` and whose core has `default_folder` (None: no default folder).
/// Tests name scratch folders only; none reads or makes the real `~/Marshell`.
fn state_with(home: &Path, profile_cwd: Option<&Path>, default_folder: Option<&Path>) -> AppState {
    common::tie_children_to_test();
    let profile = Profile {
        id: "sleeper".into(),
        name: "Sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: ShellFamily::Posix,
        cwd: profile_cwd.map(|p| p.to_string_lossy().into_owned()),
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    };
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![profile],
    );
    match default_folder {
        Some(dir) => state.with_default_folder(dir.to_path_buf()),
        None => state,
    }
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
    let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn sessions(app: &axum::Router) -> serde_json::Value {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    json_of(res).await
}

/// POST /v1/shell-panel in `cwd` (none: the request names no folder); returns the tab id and the folder it answers.
async fn open_panel_as(app: &axum::Router, cwd: Option<&Path>) -> (String, String) {
    let mut body = serde_json::json!({ "cols": 80, "rows": 24 });
    if let Some(cwd) = cwd {
        body["cwd"] = cwd.to_string_lossy().into_owned().into();
    }
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/shell-panel", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let answer = json_of(res).await;
    (
        answer["tab_id"].as_str().unwrap().to_string(),
        answer["cwd"].as_str().unwrap().to_string(),
    )
}

/// POST /v1/shell-panel in `cwd`; returns the tab id.
async fn open_panel(app: &axum::Router, cwd: &Path) -> String {
    open_panel_as(app, Some(cwd)).await.0
}

/// The paths GET /v1/projects lists.
async fn project_paths(app: &axum::Router) -> Vec<String> {
    let res = app.clone().oneshot(api("GET", "/v1/projects", None)).await.unwrap();
    json_of(res)
        .await
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["path"].as_str().unwrap().to_string())
        .collect()
}

async fn adopt(app: &axum::Router) -> axum::response::Response {
    app.clone()
        .oneshot(api("POST", "/v1/shell-panel/adopt", None))
        .await
        .unwrap()
}

/// The ids in layout.json's `tabs`, or none when the file is not there yet.
fn saved_ids(home: &Path) -> Vec<String> {
    std::fs::read(home.join("layout.json"))
        .ok()
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|doc| doc["tabs"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t["tab_id"].as_str().map(String::from))
        .collect()
}

async fn wait_for_saved(home: &Path, count: usize) {
    let start = Instant::now();
    while saved_ids(home).len() != count {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "layout.json never listed {count} tabs"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn listed(snapshot: &serde_json::Value, tab: &str) -> Option<serde_json::Value> {
    snapshot["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["tab_id"] == tab)
        .cloned()
}

#[tokio::test]
async fn panel_shell_is_not_listed() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let panel = open_panel(&app, home.path()).await;
    assert!(listed(&sessions(&app).await, &panel).is_none());
    // It runs, so the pty route can find it.
    assert!(state.session(&panel).is_some());
    state.session(&panel).unwrap().force_kill();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_panel_requests_at_once_share_one_shell() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let app = app.clone();
        let cwd = home.path().to_path_buf();
        tasks.push(tokio::spawn(async move { open_panel_as(&app, Some(&cwd)).await }));
    }
    let (first, first_cwd) = tasks.remove(0).await.unwrap();
    let (second, second_cwd) = tasks.remove(0).await.unwrap();
    assert_eq!(first, second);
    assert_eq!(first_cwd, second_cwd);
    // The loser's extra pty is gone from the map.
    assert_eq!(state.live_session_count(), 1);
    state.session(&first).unwrap().force_kill();
}

#[tokio::test]
async fn panel_shell_is_reused() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let first = open_panel(&app, home.path()).await;
    let second = open_panel(&app, home.path()).await;
    assert_eq!(first, second);
    state.session(&first).unwrap().force_kill();
}

/// POST /v1/shell-panel in `cwd`; the whole answer.
async fn panel_answer(app: &axum::Router, cwd: &Path) -> serde_json::Value {
    let body = serde_json::json!({ "cols": 80, "rows": 24, "cwd": cwd.to_string_lossy() });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/shell-panel", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await
}

#[tokio::test]
async fn the_panel_answer_names_the_profile_it_runs_on_a_start_and_a_reattach() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let fresh = panel_answer(&app, home.path()).await;
    assert_eq!(fresh["profile_id"], "sleeper");
    assert_eq!(fresh["profile_name"], "Sleeper");
    let again = panel_answer(&app, home.path()).await;
    assert_eq!(again["tab_id"], fresh["tab_id"]);
    assert_eq!(again["profile_id"], "sleeper");
    assert_eq!(again["profile_name"], "Sleeper");
    state.session(fresh["tab_id"].as_str().unwrap()).unwrap().force_kill();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_panel_requests_at_once_both_name_the_profile() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let app = app.clone();
        let cwd = home.path().to_path_buf();
        tasks.push(tokio::spawn(async move { panel_answer(&app, &cwd).await }));
    }
    let mut tab = String::new();
    for task in tasks {
        let answer = task.await.unwrap();
        assert_eq!(answer["profile_id"], "sleeper");
        assert_eq!(answer["profile_name"], "Sleeper");
        tab = answer["tab_id"].as_str().unwrap().to_string();
    }
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn a_panel_shell_that_exited_is_replaced() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let first = open_panel(&app, home.path()).await;
    state.session(&first).unwrap().force_kill();
    let start = Instant::now();
    while !state.session(&first).unwrap().has_exited() {
        assert!(start.elapsed() < Duration::from_secs(5), "the panel shell never exited");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    // Nothing to adopt, and the dead one is not handed out again.
    assert_eq!(adopt(&app).await.status(), StatusCode::NOT_FOUND);
    let second = open_panel(&app, home.path()).await;
    assert_ne!(first, second);
    state.session(&second).unwrap().force_kill();
}

#[tokio::test]
async fn adopt_without_a_panel_shell_is_404() {
    let home = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path()));
    assert_eq!(adopt(&app).await.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn adopt_lists_it_and_frees_the_panel() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let panel = open_panel(&app, home.path()).await;

    let res = adopt(&app).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_of(res).await["tab_id"], panel.as_str());

    let row = listed(&sessions(&app).await, &panel).expect("the adopted shell is a tab");
    assert_eq!(row["state"]["kind"], "running");
    assert_eq!(row["name"], "Sleeper");
    assert_eq!(row["profile_id"], "sleeper");

    // The panel is free again: the next one is a new shell, and the tab keeps running.
    let next = open_panel(&app, home.path()).await;
    assert_ne!(next, panel);
    assert!(state.session(&panel).is_some());
    state.session(&panel).unwrap().force_kill();
    state.session(&next).unwrap().force_kill();
}

#[tokio::test]
async fn panel_shell_is_not_saved_to_layout() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    // A real tab makes the saver write layout.json.
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "sleeper", "cwd": home.path().to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let tab = json_of(res).await["tab_id"].as_str().unwrap().to_string();
    wait_for_saved(home.path(), 1).await;

    let panel = open_panel(&app, home.path()).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(saved_ids(home.path()), vec![tab.clone()]);

    // Once adopted it is a tab like any other, and is saved.
    assert_eq!(adopt(&app).await.status(), StatusCode::OK);
    wait_for_saved(home.path(), 2).await;
    assert_eq!(saved_ids(home.path()), vec![tab.clone(), panel.clone()]);
    state.session(&tab).unwrap().force_kill();
    state.session(&panel).unwrap().force_kill();
}

/// The `.cast` files in the home's recordings folder that belong to `tab`.
fn casts_of(home: &Path, tab: &str) -> Vec<String> {
    std::fs::read_dir(home.join("history").join("recordings"))
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(&format!("{tab}-")) && n.ends_with(".cast"))
        .collect()
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn a_panel_shell_that_ends_unadopted_leaves_no_recording() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let first = open_panel(&app, home.path()).await;
    assert_eq!(
        casts_of(home.path(), &first).len(),
        1,
        "the panel records from the start"
    );
    state.session(&first).unwrap().force_kill();
    wait_until("the panel shell never exited", || {
        state.session(&first).unwrap().has_exited()
    })
    .await;
    // The next open finds the dead shell and drops it, and its recording with it.
    let second = open_panel(&app, home.path()).await;
    wait_until("the recording stayed", || casts_of(home.path(), &first).is_empty()).await;
    assert_eq!(casts_of(home.path(), &second).len(), 1);
    state.session(&second).unwrap().force_kill();
}

#[tokio::test]
async fn an_adopted_panel_shell_keeps_its_recording() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let panel = open_panel(&app, home.path()).await;
    assert_eq!(adopt(&app).await.status(), StatusCode::OK);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(casts_of(home.path(), &panel).len(), 1);
    state.session(&panel).unwrap().force_kill();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_duplicate_loser_panel_recording_goes() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let app = app.clone();
        let cwd = home.path().to_path_buf();
        tasks.push(tokio::spawn(async move { open_panel(&app, &cwd).await }));
    }
    let first = tasks.remove(0).await.unwrap();
    let _ = tasks.remove(0).await.unwrap();
    wait_until("the loser's recording stayed", || {
        std::fs::read_dir(home.path().join("history").join("recordings"))
            .map(|d| d.filter_map(|e| e.ok()).count())
            .unwrap_or(0)
            == 1
    })
    .await;
    assert_eq!(casts_of(home.path(), &first).len(), 1);
    state.session(&first).unwrap().force_kill();
}

#[tokio::test]
async fn a_panel_with_no_folder_starts_in_the_default_folder() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (panel, cwd) = open_panel_as(&app, None).await;
    assert_eq!(Path::new(&cwd), default.path());
    state.session(&panel).unwrap().force_kill();
}

#[tokio::test]
async fn the_profile_folder_wins_for_the_panel() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let profile_folder = tempfile::tempdir().unwrap();
    let state = state_with(home.path(), Some(profile_folder.path()), Some(default.path()));
    let app = router(state.clone());
    let (panel, cwd) = open_panel_as(&app, None).await;
    assert_eq!(Path::new(&cwd), profile_folder.path());
    state.session(&panel).unwrap().force_kill();
}

#[tokio::test]
async fn a_panel_with_a_folder_starts_there() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let named = tempfile::tempdir().unwrap();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (panel, cwd) = open_panel_as(&app, Some(named.path())).await;
    assert_eq!(Path::new(&cwd), named.path());
    state.session(&panel).unwrap().force_kill();
}

#[tokio::test]
async fn a_running_panel_answers_its_own_folder() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (first, first_cwd) = open_panel_as(&app, Some(a.path())).await;
    let (second, second_cwd) = open_panel_as(&app, Some(b.path())).await;
    assert_eq!(first, second);
    assert_eq!(Path::new(&first_cwd), a.path());
    assert_eq!(Path::new(&second_cwd), a.path());
    state.session(&first).unwrap().force_kill();
}

#[tokio::test]
async fn a_panel_in_the_default_folder_records_no_project() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (panel, _) = open_panel_as(&app, None).await;
    assert_eq!(project_paths(&app).await, Vec::<String>::new());
    state.session(&panel).unwrap().force_kill();
}

#[tokio::test]
async fn a_panel_asked_for_an_empty_folder_records_no_project() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let body = serde_json::json!({ "cwd": "", "cols": 80, "rows": 24 });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/shell-panel", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let answer = json_of(res).await;
    assert_eq!(Path::new(answer["cwd"].as_str().unwrap()), default.path());
    assert_eq!(project_paths(&app).await, Vec::<String>::new());
    state.session(answer["tab_id"].as_str().unwrap()).unwrap().force_kill();
}

#[tokio::test]
async fn a_panel_in_a_named_folder_records_it() {
    let home = tempfile::tempdir().unwrap();
    let default = tempfile::tempdir().unwrap();
    let named = tempfile::tempdir().unwrap();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (panel, _) = open_panel_as(&app, Some(named.path())).await;
    assert_eq!(
        project_paths(&app).await,
        vec![named.path().to_string_lossy().into_owned()]
    );
    state.session(&panel).unwrap().force_kill();
}

/// A default folder with `a.txt` in it, as the panel's routes read it.
fn default_with_a_file() -> tempfile::TempDir {
    let default = tempfile::tempdir().unwrap();
    std::fs::write(default.path().join("a.txt"), "hello").unwrap();
    default
}

async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> axum::response::Response {
    app.clone().oneshot(api(method, path, body)).await.unwrap()
}

#[tokio::test]
async fn the_panel_shell_lists_its_folders_files() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (tab, _) = open_panel_as(&app, None).await;
    let res = call(&app, "GET", &format!("/v1/sessions/{tab}/files"), None).await;
    assert_eq!(res.status(), StatusCode::OK);
    let answer = json_of(res).await;
    // The core answers the long form of a folder the temp dir names in its short 8.3 form.
    let root = std::fs::canonicalize(answer["root"].as_str().unwrap()).unwrap();
    assert_eq!(root, std::fs::canonicalize(default.path()).unwrap());
    assert!(answer["files"].to_string().contains("a.txt"), "{answer}");
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn the_panel_shell_has_a_tree() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (tab, _) = open_panel_as(&app, None).await;
    let body = serde_json::json!({ "dirs": [{ "dir": "", "stamp": null }] });
    let res = call(&app, "POST", &format!("/v1/sessions/{tab}/tree"), Some(body)).await;
    assert_eq!(res.status(), StatusCode::OK);
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn the_panel_shell_has_changes() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (tab, _) = open_panel_as(&app, None).await;
    let body = serde_json::json!({ "stamp": null, "hide_whitespace": false });
    let res = call(&app, "POST", &format!("/v1/sessions/{tab}/changes"), Some(body)).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(json_of(res).await["kind"], "no_repo");
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn the_panel_shell_takes_no_review() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (tab, _) = open_panel_as(&app, None).await;
    let body = serde_json::json!({ "base": null });
    let res = call(&app, "POST", &format!("/v1/sessions/{tab}/review"), Some(body)).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(json_of(res).await["reason"], "no_agent");
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn the_panel_shell_takes_no_comments() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (tab, _) = open_panel_as(&app, None).await;
    let body = serde_json::json!({ "text": "x" });
    let res = call(&app, "POST", &format!("/v1/sessions/{tab}/comments"), Some(body)).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    assert_eq!(json_of(res).await["reason"], "no_agent");
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn an_adopted_panel_resolves_as_its_row() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state.clone());
    let (tab, _) = open_panel_as(&app, None).await;
    assert_eq!(adopt(&app).await.status(), StatusCode::OK);
    let res = call(&app, "GET", &format!("/v1/sessions/{tab}/files"), None).await;
    assert_eq!(res.status(), StatusCode::OK);
    let listed = listed(&sessions(&app).await, &tab).expect("the adopted tab is listed");
    assert_eq!(listed["tab_id"], tab.as_str(), "{listed}");
    state.session(&tab).unwrap().force_kill();
}

#[tokio::test]
async fn a_tab_that_is_neither_is_not_found() {
    let home = tempfile::tempdir().unwrap();
    let default = default_with_a_file();
    let state = state_with(home.path(), None, Some(default.path()));
    let app = router(state);
    let res = call(&app, "GET", "/v1/sessions/tnope/files", None).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// What the screen of `tab`'s session shows, as one string.
fn screen_of(state: &AppState, tab: &str) -> String {
    state
        .session(tab)
        .map(|s| {
            s.peek(24).join(
                "
",
            )
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn the_panel_shell_keeps_its_id_when_adopted() {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap();
    let profile = Profile {
        id: "echoer".into(),
        name: "Echoer".into(),
        command: vec![
            env!("CARGO_BIN_EXE_fake-agent").into(),
            "env-value".into(),
            "MARSHELL_TERMINAL_ID".into(),
        ],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    };
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![profile],
    );
    let app = router(state.clone());
    let panel = open_panel(&app, home.path()).await;

    // The shell is not listed, and it already knows the id it will keep: its tab id.
    let start = Instant::now();
    let want = format!("MARSHELL_TERMINAL_ID={panel}");
    while !screen_of(&state, &panel).contains(&want) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the panel shell's environment: {}",
            screen_of(&state, &panel)
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(adopt(&app).await.status(), StatusCode::OK);
    let row = listed(&sessions(&app).await, &panel).expect("the adopted shell is a tab");
    assert_eq!(row["tab_id"], panel.as_str());

    // The next shell in the panel has its own tab id, so the two never share one.
    let next = open_panel(&app, home.path()).await;
    assert_ne!(next, panel);
    assert_eq!(adopt(&app).await.status(), StatusCode::OK);
    let row = listed(&sessions(&app).await, &next).unwrap();
    assert_eq!(row["tab_id"], next.as_str());
    state.session(&panel).unwrap().force_kill();
    state.session(&next).unwrap().force_kill();
}

/// The folder the panel's shell reported before it moved to the list is its row's folder from the start. An agent that
/// takes the panel over is moved at once, and it never prompts, so no later report would put the folder right.
#[tokio::test]
async fn an_adopted_panel_shell_keeps_the_folder_it_reported() {
    let home = tempfile::tempdir().unwrap();
    let scratch = tempfile::tempdir().unwrap();
    // The core's own spelling of the folders, so an 8.3 temp path can't make the two differ.
    let real = std::fs::canonicalize(scratch.path()).unwrap();
    let text = real.to_string_lossy().into_owned();
    let project = std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
    let api = project.join("src").join("api");
    std::fs::create_dir_all(&api).unwrap();
    let profile = common::family_profile(
        "reporter",
        vec![
            env!("CARGO_BIN_EXE_fake-agent").into(),
            "folder".into(),
            api.to_string_lossy().into_owned(),
        ],
        ShellFamily::Posix,
    );
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.path().to_path_buf(),
        vec![profile],
    );
    let app = router(state.clone());
    let panel = open_panel(&app, &project).await;

    let start = Instant::now();
    while state.session(&panel).and_then(|s| s.current_cwd()).is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "the panel shell never reported its folder"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(adopt(&app).await.status(), StatusCode::OK);
    let row = listed(&sessions(&app).await, &panel).expect("the adopted shell is a tab");
    let below = std::path::Path::new("src").join("api");
    assert_eq!(row["subfolder"], below.to_string_lossy().as_ref(), "{row}");
    state.session(&panel).unwrap().force_kill();
}

/// Opens a tab of the test profile launched in `launch`; returns its id.
async fn open_tab(app: &axum::Router, launch: &Path) -> String {
    open_tab_of(app, "sleeper", launch).await
}

/// Opens a tab of the profile `profile_id` launched in `launch`; returns its id.
async fn open_tab_of(app: &axum::Router, profile_id: &str, launch: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": profile_id, "cwd": launch.to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await["tab_id"].as_str().unwrap().to_string()
}

/// Moves the running tab's current directory to `dir`, as its shell's report does, and waits until the list says so.
async fn move_tab(state: &AppState, tab: &str, dir: &Path) {
    let text = dir.to_string_lossy().into_owned();
    let generation = state.registry().generation(tab).unwrap();
    state.registry().report_dir(tab, generation, &text);
    wait_until("the tab is in its new directory", || {
        state.registry().current_dir(tab).as_deref() == Some(text.as_str())
    })
    .await;
}

/// POST /v1/shell-panel for the focused tab `tab`, whose launch directory is `launch`; returns the tab id and the
/// directory it answers.
async fn open_panel_for(app: &axum::Router, tab: &str, launch: &Path) -> (String, String) {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "tab_id": tab, "cwd": launch.to_string_lossy(),
    });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/shell-panel", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let answer = json_of(res).await;
    (
        answer["tab_id"].as_str().unwrap().to_string(),
        answer["cwd"].as_str().unwrap().to_string(),
    )
}

/// #412: a new panel opens in the focused tab's current directory, not the one the tab started in.
#[tokio::test]
async fn a_fresh_panel_opens_in_the_tabs_current_directory() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    move_tab(&state, &tab, moved.path()).await;

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), moved.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// A directory the tab reported that has since gone: the panel opens where it does without this, in the folder the tab
/// started in, and says nothing more.
#[tokio::test]
async fn a_fresh_panel_opens_in_the_launch_directory_when_the_current_one_is_gone() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let gone = moved.path().to_path_buf();
    let state = state_in(home.path());
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    move_tab(&state, &tab, &gone).await;
    moved.close().unwrap();
    assert!(!gone.exists());

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), launch.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// ADR 0008: a directory a shell reported on a network drive is never opened, whatever the disk says of it. Every drive
/// is faked as a network drive, so the folder the tab moved to is a local one that exists and would open if it were
/// read. The panel starts in the folder the tab started in, which is the person's choice and is never judged.
#[tokio::test]
async fn a_fresh_panel_never_opens_a_current_directory_on_a_network_drive() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let state = state_in(home.path()).with_drive_is_remote(|_| true);
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    move_tab(&state, &tab, moved.path()).await;

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), launch.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// ADR 0008: a share a shell reported is never opened. The path names no real host, and the place refuses its text
/// before any disk read, so the test reaches no network.
#[tokio::test]
async fn a_fresh_panel_never_opens_a_current_directory_on_a_share() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    move_tab(&state, &tab, Path::new(r"\\server.invalid\share\work")).await;

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), launch.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// A panel that is running stays where it started, however its asker has moved since, and a second request for the
/// tab it follows answers the same shell in the same folder.
#[tokio::test]
async fn a_panel_that_is_running_stays_where_it_is() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    let (panel, first) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&first), launch.path());

    move_tab(&state, &tab, moved.path()).await;
    let (again, second) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(again, panel);
    assert_eq!(Path::new(&second), launch.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// The recent projects are what the person chose: a panel that starts in the tab's reported directory records no
/// project of its own, and the one the request named is the folder the tab started in, which the list already has.
#[tokio::test]
async fn a_panel_started_in_a_reported_directory_adds_no_recent_project() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let deep = launch.path().join("src").join("deep");
    std::fs::create_dir_all(&deep).unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    move_tab(&state, &tab, &deep).await;
    let before = project_paths(&app).await;
    assert_eq!(before.len(), 1, "{before:?}");

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), deep, "the panel starts in the reported directory");
    assert_eq!(project_paths(&app).await, before);
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// What a panel records is the folder the request named, whichever folder it started in: a folder not listed yet joins
/// the recent projects, and the tab's reported directory, where the panel started, does not.
#[tokio::test]
async fn a_panel_started_in_a_reported_directory_records_the_folder_the_request_named() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let named = tempfile::tempdir().unwrap();
    let deep = launch.path().join("src").join("deep");
    std::fs::create_dir_all(&deep).unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let tab = open_tab(&app, launch.path()).await;
    move_tab(&state, &tab, &deep).await;
    assert!(!project_paths(&app).await.iter().any(|p| Path::new(p) == named.path()));

    let (panel, cwd) = open_panel_for(&app, &tab, named.path()).await;
    assert_eq!(Path::new(&cwd), deep, "the panel starts in the reported directory");
    let after = project_paths(&app).await;
    assert!(after.iter().any(|p| Path::new(p) == named.path()), "{after:?}");
    assert!(!after.iter().any(|p| Path::new(p) == deep), "{after:?}");
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// A request that names a tab the core doesn't list is no error: the panel starts in the folder the request names.
#[tokio::test]
async fn a_fresh_panel_for_an_unknown_tab_opens_in_the_folder_the_request_names() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());

    let (panel, cwd) = open_panel_for(&app, "t-not-listed", launch.path()).await;
    assert_eq!(Path::new(&cwd), launch.path());
    state.session(&panel).unwrap().force_kill();
}

/// A WSL tab and a plain default profile, with `running` the distros that run now (no test runs `wsl.exe`). The WSL
/// profile names its distro, so nothing asks for the default one.
#[cfg(windows)]
fn wsl_state(home: &Path, wsl_args: &[&str], running: fn() -> Vec<String>) -> AppState {
    common::tie_children_to_test();
    let sleeper = Profile {
        id: "sleeper".into(),
        name: "Sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    };
    let mut command = vec![env!("CARGO_BIN_EXE_fake-agent").to_string(), "sleep".to_string()];
    command.extend(wsl_args.iter().map(|a| a.to_string()));
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![sleeper, common::family_profile("wsl", command, ShellFamily::Wsl)],
    )
    .with_running_distros(running)
}

/// `dir` as a WSL tab reports it: through its drive, `/mnt/<drive>/…`.
#[cfg(windows)]
fn mnt_form(dir: &Path) -> String {
    let text = dir.to_string_lossy().replace('\\', "/");
    format!("/mnt/{}{}", text[..1].to_lowercase(), &text[2..])
}

/// Ruling 53 on #412: the panel starts on its own, so it never starts a distro. A WSL tab's directory is read only
/// while its distro runs, and the panel then starts in the folder the request names. `/mnt/<drive>/…` names a folder
/// that opens with no distro, which makes the stopped distro the only thing that holds the panel back.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tabs_directory_is_not_read_while_its_distro_is_stopped() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let state = wsl_state(home.path(), &["-d", "Ubuntu"], Vec::new);
    let app = router(state.clone());
    let tab = open_tab_of(&app, "wsl", launch.path()).await;
    let reported = mnt_form(moved.path());
    state
        .registry()
        .report_dir(&tab, state.registry().generation(&tab).unwrap(), &reported);
    wait_until("the tab is in its new directory", || {
        state.registry().current_dir(&tab).as_deref() == Some(reported.as_str())
    })
    .await;

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), launch.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// The same WSL tab with its distro running: the panel starts in the directory the tab is in.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tabs_directory_is_read_while_its_distro_runs() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let state = wsl_state(home.path(), &["-d", "Ubuntu"], || vec!["ubuntu".to_string()]);
    let app = router(state.clone());
    let tab = open_tab_of(&app, "wsl", launch.path()).await;
    let reported = mnt_form(moved.path());
    state
        .registry()
        .report_dir(&tab, state.registry().generation(&tab).unwrap(), &reported);
    wait_until("the tab is in its new directory", || {
        state.registry().current_dir(&tab).as_deref() == Some(reported.as_str())
    })
    .await;

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), moved.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}

/// A WSL tab whose profile names no distro would need the default one asked, which starts it: the panel doesn't ask.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tab_that_names_no_distro_is_never_asked_which_it_is() {
    let home = tempfile::tempdir().unwrap();
    let launch = tempfile::tempdir().unwrap();
    let moved = tempfile::tempdir().unwrap();
    let state = wsl_state(home.path(), &[], || vec!["Ubuntu".to_string()]);
    let app = router(state.clone());
    let tab = open_tab_of(&app, "wsl", launch.path()).await;
    let reported = mnt_form(moved.path());
    state
        .registry()
        .report_dir(&tab, state.registry().generation(&tab).unwrap(), &reported);
    wait_until("the tab is in its new directory", || {
        state.registry().current_dir(&tab).as_deref() == Some(reported.as_str())
    })
    .await;

    let (panel, cwd) = open_panel_for(&app, &tab, launch.path()).await;
    assert_eq!(Path::new(&cwd), launch.path());
    state.session(&panel).unwrap().force_kill();
    state.session(&tab).unwrap().force_kill();
}
