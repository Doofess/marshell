//! Tabs are saved to layout.json as they change, and a new core on the same home lists them as Ended.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::server::{AppState, router};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";

fn sleeper_profile() -> marshell_protocol::api::Profile {
    marshell_protocol::api::Profile {
        id: "sleeper".into(),
        name: "Sleeper".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()],
        family: marshell_protocol::api::ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    }
}

/// Prints the line it was given (`print -c <line>`) and exits, so the screen shows what a start ran.
fn printer_profile() -> marshell_protocol::api::Profile {
    marshell_protocol::api::Profile {
        id: "printer".into(),
        name: "Printer".into(),
        command: vec![env!("CARGO_BIN_EXE_fake-agent").into(), "print".into()],
        ..sleeper_profile()
    }
}

fn state_in(home: &Path) -> AppState {
    common::tie_children_to_test();
    AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![sleeper_profile(), printer_profile()],
    )
    // Every program is "found" by name; nothing is run but the profile's own program.
    .with_agent_path(|command| Some(std::path::PathBuf::from(command)))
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

async fn create(app: &axum::Router, name: &str) -> String {
    let body = serde_json::json!({ "cols": 80, "rows": 24, "profile_id": "sleeper", "name": name });
    let res = app
        .clone()
        .oneshot(api("POST", "/v1/sessions", Some(body)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    json_of(res).await["tab_id"].as_str().unwrap().to_string()
}

async fn sessions(app: &axum::Router) -> serde_json::Value {
    let res = app.clone().oneshot(api("GET", "/v1/sessions", None)).await.unwrap();
    json_of(res).await
}

/// The tab names in layout.json, or None while the file is missing or half-read.
fn saved_names(home: &Path) -> Option<Vec<String>> {
    let text = std::fs::read(home.join("layout.json")).ok()?;
    let doc: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let names = doc["tabs"]
        .as_array()?
        .iter()
        .map(|t| t["name"].as_str().unwrap_or_default().to_string())
        .collect();
    Some(names)
}

/// Polls (the save waits out a short delay) until layout.json lists exactly these tab names.
async fn wait_for_saved(home: &Path, want: &[&str]) {
    let want: Vec<String> = want.iter().map(|s| s.to_string()).collect();
    let start = Instant::now();
    loop {
        let got = saved_names(home);
        if got.as_ref() == Some(&want) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "layout.json never listed {want:?}; last read: {got:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn restart_restores_tabs_as_ended() {
    let home = tempfile::tempdir().unwrap();
    let first = state_in(home.path());
    let app = router(first.clone());
    let a = create(&app, "alpha").await;
    let b = create(&app, "beta").await;
    wait_for_saved(home.path(), &["alpha", "beta"]).await;
    let before = sessions(&app).await;

    // Stop the first core's processes and drop it, then start another on the same home.
    for id in [&a, &b] {
        if let Some(session) = first.remove_session(id) {
            session.force_kill();
        }
    }
    drop(app);
    drop(first);
    let second = state_in(home.path());
    let app = router(second.clone());
    let after = sessions(&app).await;

    let rows = after["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (row, old) in rows.iter().zip(before["sessions"].as_array().unwrap()) {
        assert_eq!(row["state"]["kind"], "ended");
        assert_eq!(row["tab_id"], old["tab_id"]);
        assert_eq!(row["name"], old["name"]);
        assert_eq!(row["profile_id"], "sleeper");
    }
    assert_eq!(rows[0]["name"], "alpha");
    assert_eq!(rows[1]["name"], "beta");
    // Nothing was started for them.
    assert_eq!(second.live_session_count(), 0);
}

/// A layout.json in the shape the app wrote before terminal ids (tabs with `number`, no other id) still restores its
/// tabs, with the same tab ids, in saved order.
#[tokio::test]
async fn a_layout_in_the_shape_of_before_restores_its_tabs() {
    let home = tempfile::tempdir().unwrap();
    let tab = |id: &str, n: u32| serde_json::json!({ "tab_id": id, "number": n, "name": id, "agent": null, "profile_id": "sleeper", "cwd": "C:/work" });
    let saved = serde_json::json!({
        "version": 1,
        "tabs": [tab("ta", 3), tab("tb", 1)],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), saved.to_string()).unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let rows = sessions(&app).await;
    let tabs: Vec<&str> = rows["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["tab_id"].as_str().unwrap())
        .collect();
    assert_eq!(tabs, ["ta", "tb"]);
    for row in rows["sessions"].as_array().unwrap() {
        assert_eq!(row["state"]["kind"], "ended");
    }
}

#[tokio::test]
async fn closed_tabs_are_not_saved() {
    let home = tempfile::tempdir().unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let a = create(&app, "alpha").await;
    create(&app, "beta").await;
    wait_for_saved(home.path(), &["alpha", "beta"]).await;

    let res = app
        .clone()
        .oneshot(api("DELETE", &format!("/v1/sessions/{a}"), None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    wait_for_saved(home.path(), &["beta"]).await;
    for row in sessions(&app).await["sessions"].as_array().unwrap() {
        if let Some(session) = state.remove_session(row["tab_id"].as_str().unwrap()) {
            session.force_kill();
        }
    }
}

#[tokio::test]
async fn a_saved_split_reopens_on_its_focused_session() {
    let home = tempfile::tempdir().unwrap();
    let tab = |id: &str| {
        serde_json::json!({
            "tab_id": id, "name": id, "agent": null,
            "profile_id": "sleeper", "cwd": "C:/work"
        })
    };
    let saved = serde_json::json!({
        "version": 1,
        "tabs": [tab("t1"), tab("t2"), tab("t3")],
        "view": {
            "panes": ["t1", "t2", "t3"], "active": 2,
            "sidebar": "expanded", "sidebar_width": 288,
            "shell_hidden": false, "grouped": false
        },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), saved.to_string()).unwrap();

    let app = router(state_in(home.path()));
    let res = app.oneshot(api("GET", "/v1/layout", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let doc = json_of(res).await;
    assert_eq!(doc["view"]["panes"], serde_json::json!(["t3"]));
    assert_eq!(doc["view"]["active"], 0);
}

/// Waits until `tab`'s screen holds `needle`.
async fn wait_for_screen(state: &AppState, tab: &str, needle: &str) {
    let start = Instant::now();
    loop {
        let screen = state.session(tab).map(|s| s.peek(24).join("\n")).unwrap_or_default();
        if screen.contains(needle) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{needle:?} never showed; screen: {screen:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// An "Ended last time" tab of a recognised harness, saved by the old launcher with a mode, lists with no mode before
/// anything starts it; a supported harness's tab keeps its own.
#[tokio::test]
async fn an_ended_recognised_harness_tab_lists_with_no_mode() {
    let home = tempfile::tempdir().unwrap();
    let tab = |id: &str, agent: &str| {
        serde_json::json!({
            "tab_id": id, "name": id, "agent": agent, "mode": "manual", "profile_id": "printer", "cwd": "",
        })
    };
    let saved = serde_json::json!({
        "version": 1,
        "tabs": [tab("tq", "qwen"), tab("tc", "copilot"), tab("tu", "cursor"), tab("tk", "claude")],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), saved.to_string()).unwrap();
    let state = state_in(home.path());
    let app = router(state);
    let rows = sessions(&app).await;
    let mode_of = |id: &str| {
        rows["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["tab_id"] == id)
            .unwrap_or_else(|| panic!("{id} is not listed: {rows}"))["mode"]
            .clone()
    };
    for id in ["tq", "tc", "tu"] {
        assert!(mode_of(id).is_null(), "{id}: {rows}");
    }
    assert_eq!(mode_of("tk"), "manual");
}

/// Tabs of recognised harnesses saved by the old launcher with a mode ("Ended last time" after a restart of Marshell)
/// come back with the mode dropped, in their folder: Resume as the tab's shell (#410), Reopen once closed as their
/// plain command.
#[tokio::test]
async fn an_ended_recognised_harness_tab_resumes_as_its_shell_and_reopens_as_its_plain_command() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let cwd = work.path().to_string_lossy().into_owned();
    let tab = |id: &str, agent: &str, mode: &str| {
        serde_json::json!({
            "tab_id": id, "name": id, "agent": agent, "mode": mode, "profile_id": "printer", "cwd": cwd,
        })
    };
    let saved = serde_json::json!({
        "version": 1,
        "tabs": [tab("tq", "qwen", "manual"), tab("tc", "copilot", "plan"), tab("tu", "cursor", "manual")],
        "view": { "panes": [null], "active": 0, "sidebar": "expanded", "sidebar_width": 288, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), saved.to_string()).unwrap();
    let state = state_in(home.path());
    let app = router(state.clone());
    let rows = sessions(&app).await;
    assert_eq!(rows["sessions"][0]["state"]["kind"], "ended");

    // #410: Marshell keeps no conversation of a recognised harness, so Resume offers its shell, in its last current
    // directory, never the harness's command (spec #400, Resume); the mode the old launcher saved goes with it.
    for (id, program) in [("tq", "qwen"), ("tc", "copilot"), ("tu", "cursor-agent")] {
        let plan = json_of(
            app.clone()
                .oneshot(api("GET", &format!("/v1/sessions/{id}/resume-plan"), None))
                .await
                .unwrap(),
        )
        .await;
        assert_eq!(plan["start"]["kind"], "shell", "{id}: {plan}");
        assert_eq!(plan["directory"], cwd.as_str(), "{id}: {plan}");
        let res = app
            .clone()
            .oneshot(api(
                "POST",
                &format!("/v1/sessions/{id}/resume"),
                Some(serde_json::json!({ "cols": 80, "rows": 24 })),
            ))
            .await
            .unwrap();
        let status = res.status();
        assert_eq!(status, StatusCode::OK, "{id}: {}", json_of(res).await);
        // A process started and ran to its end: the printer prints the line it is given, and a shell start gives none.
        let started = Instant::now();
        while !state.session(id).is_some_and(|s| s.has_exited()) {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "{id}: the printer never ran to its end"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        let screen = state.session(id).map(|s| s.peek(24).join("\n")).unwrap_or_default();
        assert!(!screen.contains(&format!("-c {program}")), "{id}: {screen:?}");
        let rows = sessions(&app).await;
        let row = rows["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["tab_id"] == id)
            .unwrap();
        assert!(row["mode"].is_null(), "{id}: {row}");
        assert!(row["harness"].is_null(), "{id}: {row}");
        assert_eq!(row["cwd"], cwd.as_str());
    }

    // Closed, then reopened: a new row of the same harness, its plain command again, no mode.
    state
        .registry()
        .set_mode("tu", Some(marshell_protocol::api::SessionMode::Manual));
    let res = app
        .clone()
        .oneshot(api("DELETE", "/v1/sessions/tu", None))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = app
        .clone()
        .oneshot(api(
            "POST",
            "/v1/sessions/reopen",
            Some(serde_json::json!({ "tab_id": "tu" })),
        ))
        .await
        .unwrap();
    let status = res.status();
    let reopened = json_of(res).await;
    assert_eq!(status, StatusCode::OK, "{reopened}");
    let new_tab = reopened["tab_id"].as_str().unwrap();
    wait_for_screen(&state, new_tab, "-c cursor-agent; printf").await;
    let rows = sessions(&app).await;
    let row = rows["sessions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["tab_id"] == new_tab)
        .unwrap();
    assert_eq!(row["agent"], "cursor");
    assert!(row["mode"].is_null(), "{row}");
    for row in sessions(&app).await["sessions"].as_array().unwrap() {
        if let Some(session) = state.remove_session(row["tab_id"].as_str().unwrap()) {
            session.force_kill();
        }
    }
}

#[tokio::test]
async fn a_file_from_before_6q_2_loads_with_an_empty_pane() {
    let home = tempfile::tempdir().unwrap();
    let saved = serde_json::json!({
        "version": 1,
        "tabs": [{ "tab_id": "t1", "number": 1, "name": "t1", "agent": null, "profile_id": "sleeper", "cwd": "C:/work" }],
        "view": {
            "panes": ["t1"], "arrangement": null, "ratios": [], "active": 0, "zoomed": null,
            "sidebar": "rail", "sidebar_width": 300, "shell_hidden": false, "grouped": false
        },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), saved.to_string()).unwrap();

    let app = router(state_in(home.path()));
    let res = app.oneshot(api("GET", "/v1/layout", None)).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let doc = json_of(res).await;
    let pane: marshell_protocol::api::PaneView = serde_json::from_value(doc["view"]["pane"].clone()).unwrap();
    assert_eq!(pane, marshell_protocol::api::PaneView::default());
    assert_eq!(doc["view"]["panes"], serde_json::json!(["t1"]));
    assert_eq!(doc["view"]["sidebar"], "rail");
    assert_eq!(doc["view"]["sidebar_width"], 300);
}
