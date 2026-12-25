//! The notifier end to end: hooks and the UI's view in, requests for the app shell out.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::notify::{self, NotifyRequest, NotifySink, SoundKind};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{NotifyChannel, Settings, UiView};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5556;

type Got = Arc<Mutex<Vec<NotifyRequest>>>;

/// A core with two open Claude rows (`t1`, `t2`, named after their tabs) and a notifier collecting into `Got`.
fn core() -> (axum::Router, AppState, Got, tokio::task::JoinHandle<()>) {
    let home = tempfile::tempdir().unwrap().keep();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_claude_version(Some("2.1.302".into()))
    .with_permission_hold(Duration::from_secs(30));
    for tab in ["t1", "t2"] {
        st.registry().reserve(
            tab,
            marshell_core::registry::Relaunch {
                elevated: false,
                profile_id: "none".into(),
                agent: None,
                cwd: String::new(),
                mode: None,
                name: tab.into(),
                preset: None,
            },
        );
        // Claude Code runs in the row's foreground: a request is held only in a tab that runs the requesting agent.
        assert!(st.registry().mark_hook_agent(tab, "claude", None));
    }
    let got: Got = Arc::default();
    let sink: NotifySink = {
        let got = got.clone();
        Arc::new(move |req| got.lock().unwrap().push(req))
    };
    let notifier = notify::spawn(st.clone(), sink);
    (router(st.clone()), st, got, notifier)
}

fn base(method: &str, path: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

async fn send(app: &axum::Router, req: Request<Body>) -> StatusCode {
    app.clone().oneshot(req).await.unwrap().status()
}

async fn put_view(app: &axum::Router, focused: bool) {
    let view = UiView {
        window_focused: focused,
        visible_tabs: vec!["t1".into()],
        main_tab: None,
    };
    let req = base("PUT", "/v1/ui/view")
        .body(Body::from(serde_json::to_vec(&view).unwrap()))
        .unwrap();
    assert_eq!(send(app, req).await, StatusCode::NO_CONTENT);
}

/// A permission request for `tab`, held until the test ends.
fn ask(app: &axum::Router, tab: &str) -> tokio::task::JoinHandle<StatusCode> {
    let body = serde_json::json!({
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "npm test" },
    });
    let req = base("POST", "/v1/hook")
        .header("x-marshell-role", "permission")
        .header("x-marshell-agent", "claude")
        .header("x-marshell-version", "0.0.0")
        .header("x-marshell-tab", tab)
        .body(Body::from(body.to_string()))
        .unwrap();
    let app = app.clone();
    tokio::spawn(async move { send(&app, req).await })
}

async fn wait_for(got: &Got, count: usize, within: Duration) -> Vec<NotifyRequest> {
    let deadline = Instant::now() + within;
    loop {
        let now = got.lock().unwrap().clone();
        if now.len() >= count || Instant::now() >= deadline {
            return now;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_request_in_a_background_window_asks_for_a_banner_a_sound_and_a_flash() {
    let (app, _st, got, notifier) = core();
    put_view(&app, false).await;
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let hook = ask(&app, "t1");
    let seen = wait_for(&got, 1, Duration::from_secs(1)).await;
    assert_eq!(seen.len(), 1, "got {seen:?}");
    let banner = seen[0].banner.as_ref().expect("a banner");
    assert_eq!(banner.title, "t1 needs you");
    // The banner says the row's phrase, which names the tool, never the command (#460).
    assert_eq!(banner.body, "Wants to Run Bash");
    assert_eq!(banner.tab_id.as_deref(), Some("t1"));
    assert_eq!(seen[0].sound, Some(SoundKind::NeedsYou));
    assert!(seen[0].flash);

    // The window comes to the front: the next tab needing you says nothing.
    put_view(&app, true).await;
    let second = ask(&app, "t2");
    let seen = wait_for(&got, 2, Duration::from_millis(800)).await;
    assert_eq!(seen.len(), 1, "got {seen:?}");
    hook.abort();
    second.abort();
    notifier.abort();
}

#[tokio::test]
async fn stop_failure_raises_the_error_banner() {
    let (app, _st, got, notifier) = core();
    put_view(&app, false).await;
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let body = std::fs::read(format!(
        "{}/tests/fixtures/claude/2.1.309/StopFailure.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let req = base("POST", "/v1/hook")
        .header("x-marshell-role", "event")
        .header("x-marshell-agent", "claude")
        .header("x-marshell-version", "0.0.0")
        .header("x-marshell-tab", "t1")
        .body(Body::from(body))
        .unwrap();
    assert_eq!(send(&app, req).await, StatusCode::NO_CONTENT);
    let seen = wait_for(&got, 1, Duration::from_secs(1)).await;
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert_eq!(seen[0].sound, Some(SoundKind::Error));
    let banner = seen[0].banner.as_ref().expect("a banner");
    assert_eq!(banner.title, "t1 stopped");
    // The row's "Sign-In Failed" reads in sentence case inside the banner's sentence (the owner's ruling on #460).
    assert_eq!(banner.body, "Stopped: sign-in failed.");
    notifier.abort();
}

/// #478, the owner's rule 1 of 2026-12-10: Claude Code started in the background of a shell tab at its prompt
/// (`claude -p … &`) raises no notice: neither the error banner of its failed turn, a Needs you for its permission
/// prompt, nor its Done.
#[tokio::test]
async fn a_harness_in_the_background_of_a_shell_at_its_prompt_raises_no_notice() {
    let (app, st, got, notifier) = core();
    st.registry().reserve(
        "bg",
        marshell_core::registry::Relaunch {
            elevated: false,
            profile_id: "none".into(),
            agent: None,
            cwd: String::new(),
            mode: None,
            name: "bg".into(),
            preset: None,
        },
    );
    let away = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
    };
    st.registry().mark("bg", marshell_core::pty::Mark::Executed, &away);
    st.registry()
        .mark("bg", marshell_core::pty::Mark::Finished(Some(0)), &away);
    put_view(&app, false).await;
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let failed = std::fs::read_to_string(format!(
        "{}/tests/fixtures/claude/2.1.309/StopFailure.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for body in [
        serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": "bg"}),
        serde_json::json!({"hook_event_name": "Notification", "session_id": "bg", "notification_type": "permission_prompt"}),
        serde_json::json!({"hook_event_name": "Stop", "session_id": "bg"}),
        serde_json::from_str(&failed).unwrap(),
    ] {
        let req = base("POST", "/v1/hook")
            .header("x-marshell-role", "event")
            .header("x-marshell-agent", "claude")
            .header("x-marshell-version", "0.0.0")
            .header("x-marshell-tab", "bg")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(send(&app, req).await, StatusCode::NO_CONTENT);
    }
    let seen = wait_for(&got, 1, Duration::from_secs(2)).await;
    let row = st.registry().row("bg").unwrap();
    notifier.abort();
    assert!(seen.is_empty(), "got {seen:?}");
    assert_eq!(row.live, None);
    assert_eq!(row.attention, None);
}

/// #478, the owner's ruling 6 of 2026-12-10: a second session of the harness in front of the row (Claude Code running
/// `claude -p` through its own Bash tool) raises no notice, no sound and no card: neither a Needs you for its permission
/// prompt or request, its Done, nor the error banner of its failed turn. The front session's own failed turn still
/// raises the banner.
#[tokio::test]
async fn a_second_session_of_the_harness_in_front_raises_no_notice() {
    let (app, st, got, notifier) = core();
    let post = async |role: &str, body: serde_json::Value| {
        let req = base("POST", "/v1/hook")
            .header("x-marshell-role", role)
            .header("x-marshell-agent", "claude")
            .header("x-marshell-version", "0.0.0")
            .header("x-marshell-tab", "t1")
            .body(Body::from(body.to_string()))
            .unwrap();
        // Within a second: a request the row held for a card would wait for its hold.
        tokio::time::timeout(Duration::from_secs(1), send(&app, req))
            .await
            .expect("answered at once")
    };
    let prompt = serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": "front"});
    assert_eq!(post("event", prompt).await, StatusCode::NO_CONTENT);
    put_view(&app, false).await;
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let failed = |session: &str| {
        let mut body: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(format!(
                "{}/tests/fixtures/claude/2.1.309/StopFailure.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap(),
        )
        .unwrap();
        body["session_id"] = session.into();
        body
    };
    let inner = [
        (
            "event",
            serde_json::json!({"hook_event_name": "SessionStart", "session_id": "inner"}),
        ),
        (
            "event",
            serde_json::json!({"hook_event_name": "UserPromptSubmit", "session_id": "inner"}),
        ),
        (
            "event",
            serde_json::json!({"hook_event_name": "Notification", "session_id": "inner", "notification_type": "permission_prompt"}),
        ),
        (
            "permission",
            serde_json::json!({"hook_event_name": "PermissionRequest", "session_id": "inner", "tool_name": "Bash", "tool_input": {"command": "npm test"}}),
        ),
        (
            "event",
            serde_json::json!({"hook_event_name": "Stop", "session_id": "inner"}),
        ),
        ("event", failed("inner")),
    ];
    for (role, body) in inner {
        assert_eq!(post(role, body).await, StatusCode::NO_CONTENT);
    }
    let seen = wait_for(&got, 1, Duration::from_secs(1)).await;
    assert!(seen.is_empty(), "got {seen:?}");
    assert!(st.holds().pending().is_empty());
    assert_eq!(post("event", failed("front")).await, StatusCode::NO_CONTENT);
    let seen = wait_for(&got, 1, Duration::from_secs(1)).await;
    notifier.abort();
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert_eq!(seen[0].sound, Some(SoundKind::Error));
}

/// A row that runs a recognised harness, as a launch of one makes it, and the generation of its process.
fn reserve_recognised(st: &AppState, tab: &str) -> u64 {
    st.registry().reserve(
        tab,
        marshell_core::registry::Relaunch {
            elevated: false,
            profile_id: "none".into(),
            agent: Some("grok".into()),
            cwd: String::new(),
            mode: None,
            name: tab.into(),
            preset: None,
        },
    );
    st.registry().generation(tab).expect("the row has a process")
}

#[tokio::test]
async fn a_recognised_harness_that_exits_raises_one_stopped_notice() {
    let (app, st, got, notifier) = core();
    put_view(&app, false).await;
    let generation = reserve_recognised(&st, "g1");
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    st.registry().mark_exited("g1", generation, 1);
    let seen = wait_for(&got, 1, Duration::from_secs(1)).await;
    assert_eq!(seen.len(), 1, "got {seen:?}");
    assert_eq!(seen[0].sound, Some(SoundKind::Done));
    let banner = seen[0].banner.as_ref().expect("a banner");
    assert_eq!(banner.title, "g1 stopped");
    assert_eq!(banner.tab_id.as_deref(), Some("g1"));
    // Nothing more comes of it.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(got.lock().unwrap().len(), 1);
    notifier.abort();
}

#[tokio::test]
async fn a_recognised_harness_that_exits_in_a_focused_window_raises_none() {
    let (app, st, got, notifier) = core();
    put_view(&app, true).await;
    let generation = reserve_recognised(&st, "g1");
    tokio::time::sleep(Duration::from_millis(300)).await;
    st.registry().mark_exited("g1", generation, 0);
    let seen = wait_for(&got, 1, Duration::from_millis(800)).await;
    assert!(seen.is_empty(), "got {seen:?}");
    notifier.abort();
}

/// Ending a core (Quit, or the supervisor starting another) kills every session, and each exit reaches the registry.
/// None of those exits is the harness stopping on its own, so the notifier must not have a look at them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ending_the_core_kills_its_harnesses_without_a_stopped_notice() {
    let home = tempfile::tempdir().unwrap();
    let got: Got = Arc::default();
    let sink: NotifySink = {
        let got = got.clone();
        Arc::new(move |req| got.lock().unwrap().push(req))
    };
    let core = marshell_core::server::start(marshell_core::server::CoreConfig {
        home: home.path().to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: Some(sink),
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
    .unwrap();
    let st = core.state.clone();
    let generation = reserve_recognised(&st, "g1");
    let argv: &[&str] = if cfg!(windows) {
        &["cmd", "/c", "ping -n 30 127.0.0.1 > nul"]
    } else {
        &["sh", "-c", "sleep 30"]
    };
    let exits = st.clone();
    let session = marshell_core::pty::Session::spawn(
        "g1".into(),
        marshell_core::pty::SpawnSpec {
            argv: argv.iter().map(|s| s.to_string()).collect(),
            cwd: None,
            env: vec![],
            env_remove: vec![],
            env_strip: None,
            cols: 80,
            rows: 24,
            on_exit: Some(Box::new(move |code| {
                exits.registry().mark_exited("g1", generation, code)
            })),
            on_mark: None,
            record: None,
            classify: None,
            initial_command: None,
            nonce: None,
            wslenv: vec![],
        },
    )
    .unwrap();
    st.insert_session(session);
    st.report_view(UiView {
        window_focused: false,
        visible_tabs: vec![],
        main_tab: None,
    });
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(400)).await;
    core.shutdown();
    // The exit is told to the registry by the process's wait thread, a moment after the kill.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(matches!(
        st.registry().row("g1").map(|r| r.state),
        Some(marshell_protocol::api::SessionState::Exited { .. })
    ));
    assert!(got.lock().unwrap().is_empty(), "got {:?}", got.lock().unwrap());
}

#[tokio::test]
async fn a_focus_reported_after_the_first_look_silences_the_next_request() {
    let (app, _st, got, notifier) = core();
    put_view(&app, false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    // The notifier is idle between looks, so this report is what wakes it.
    put_view(&app, true).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let hook = ask(&app, "t1");
    let seen = wait_for(&got, 1, Duration::from_millis(800)).await;
    assert!(seen.is_empty(), "got {seen:?}");
    hook.abort();
    notifier.abort();
}

#[tokio::test]
async fn the_switches_are_read_from_memory_on_every_look() {
    let (app, _st, got, notifier) = core();
    put_view(&app, false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut settings = Settings::default();
    settings.notifications.needs_you = NotifyChannel {
        banner: false,
        sound: false,
    };
    let put = base("PUT", "/v1/settings")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::to_vec(&settings).unwrap()))
        .unwrap();
    assert_eq!(send(&app, put).await, StatusCode::OK);
    let hook = ask(&app, "t1");
    let seen = wait_for(&got, 1, Duration::from_millis(800)).await;
    assert!(seen.is_empty(), "got {seen:?}");
    hook.abort();
    notifier.abort();
}
