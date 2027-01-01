//! The notifier end to end: hooks and the UI's view in, requests for the app shell out.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use stackade_core::notify::engine::Engine;
use stackade_core::notify::{self, NotifyRequest, NotifySink, SoundKind};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{LiveState, NotifyChannel, NotifySettings, SessionsSnapshot, Settings, UiView};
use std::collections::{HashMap, HashSet};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};
use tokio::sync::watch;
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
    .with_claude_version(Some("2.1.302".into()));
    for tab in ["t1", "t2"] {
        st.registry().reserve(
            tab,
            stackade_core::registry::Relaunch {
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
        selected_tab: None,
    };
    let req = base("PUT", "/v1/ui/view")
        .body(Body::from(serde_json::to_vec(&view).unwrap()))
        .unwrap();
    assert_eq!(send(app, req).await, StatusCode::NO_CONTENT);
}

/// Posts a permission request for `tab`, which is passed on at once.
async fn ask(app: &axum::Router, tab: &str) {
    let body = serde_json::json!({
        "hook_event_name": "PermissionRequest",
        "tool_name": "Bash",
        "tool_input": { "command": "npm test" },
    });
    let req = base("POST", "/v1/hook")
        .header("x-stackade-role", "permission")
        .header("x-stackade-agent", "claude")
        .header("x-stackade-version", "0.0.0")
        .header("x-stackade-tab", tab)
        .body(Body::from(body.to_string()))
        .unwrap();
    assert_eq!(send(app, req).await, StatusCode::NO_CONTENT);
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
    ask(&app, "t1").await;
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
    ask(&app, "t2").await;
    let seen = wait_for(&got, 2, Duration::from_millis(800)).await;
    assert_eq!(seen.len(), 1, "got {seen:?}");
    notifier.abort();
}

/// One request is one notification (#715), whatever runs beside it: a parallel tool's result leaves the wait as it is, so
/// the `permission_prompt` Claude Code sends about six seconds later tells of nothing new.
#[tokio::test]
async fn a_request_with_a_tool_beside_it_is_told_once() {
    let (app, _st, got, notifier) = core();
    put_view(&app, false).await;
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    ask(&app, "t1").await;
    assert_eq!(wait_for(&got, 1, Duration::from_secs(1)).await.len(), 1);
    for body in [
        serde_json::json!({"hook_event_name": "PostToolUse", "tool_name": "Read", "tool_input": {"file_path": "a.rs"}}),
        serde_json::json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"}),
    ] {
        let req = base("POST", "/v1/hook")
            .header("x-stackade-role", "event")
            .header("x-stackade-agent", "claude")
            .header("x-stackade-version", "0.0.0")
            .header("x-stackade-tab", "t1")
            .body(Body::from(body.to_string()))
            .unwrap();
        assert_eq!(send(&app, req).await, StatusCode::NO_CONTENT);
        // Time for the notifier to look at each state.
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    // Past the end of the batch window, which holds a second banner back.
    let seen = wait_for(&got, 2, Duration::from_secs(4)).await;
    notifier.abort();
    assert_eq!(seen.len(), 1, "got {seen:?}");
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
        .header("x-stackade-role", "event")
        .header("x-stackade-agent", "claude")
        .header("x-stackade-version", "0.0.0")
        .header("x-stackade-tab", "t1")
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
        stackade_core::registry::Relaunch {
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
        selected_tab: None,
    };
    // The selected tab, where a command that ends says nothing itself (#800).
    st.registry().apply_view(&UiView {
        main_tab: Some("bg".into()),
        ..away.clone()
    });
    st.registry().mark("bg", stackade_core::pty::Mark::Executed, &away);
    st.registry()
        .mark("bg", stackade_core::pty::Mark::Finished(Some(0)), &away);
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
            .header("x-stackade-role", "event")
            .header("x-stackade-agent", "claude")
            .header("x-stackade-version", "0.0.0")
            .header("x-stackade-tab", "bg")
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

/// #800: which tab is selected, as the window reports it, decides what a command's end says, also while something covers
/// the main area and `main_tab` is null. A report without `selected_tab` leaves that to `main_tab`.
#[tokio::test]
async fn a_tab_selected_under_a_cover_is_the_selected_one_for_a_commands_end() {
    use serde_json::json;
    use stackade_core::pty::Mark;

    async fn report(app: &axum::Router, main: Option<&str>, selected: Option<&str>) {
        let mut view = json!({ "window_focused": true, "visible_tabs": [], "main_tab": main });
        if let Some(selected) = selected {
            view["selected_tab"] = json!(selected);
        }
        let req = base("PUT", "/v1/ui/view").body(Body::from(view.to_string())).unwrap();
        assert_eq!(send(app, req).await, StatusCode::NO_CONTENT);
    }
    // The shell tabs "a" and "b", with "a" selected and then covered.
    async fn covered() -> (axum::Router, AppState) {
        let (app, st, _, notifier) = core();
        notifier.abort();
        for tab in ["a", "b"] {
            st.registry().reserve(
                tab,
                stackade_core::registry::Relaunch {
                    elevated: false,
                    profile_id: "none".into(),
                    agent: None,
                    cwd: String::new(),
                    mode: None,
                    name: tab.into(),
                    preset: None,
                },
            );
        }
        report(&app, Some("a"), Some("a")).await;
        report(&app, None, Some("a")).await;
        (app, st)
    }
    let ends = |st: &AppState, tab: &str| {
        for mark in [Mark::Executed, Mark::Finished(Some(0)), Mark::PromptStart] {
            st.registry().mark(tab, mark, &st.view().borrow());
        }
    };
    let says = |st: &AppState, tab: &str| st.registry().row(tab).unwrap().attention.is_some_and(|a| a.ended);

    let (app, st) = covered().await;
    ends(&st, "a");
    assert!(!says(&st, "a"), "the selected one, covered");
    ends(&st, "b");
    assert!(says(&st, "b"));
    report(&app, None, Some("b")).await;
    assert!(!says(&st, "b"), "selected under the cover");
    ends(&st, "b");
    assert!(!says(&st, "b"), "the selected one now");
    ends(&st, "a");
    assert!(says(&st, "a"), "no longer the selected one");
    // The report's own word wins over `main_tab`.
    report(&app, Some("a"), Some("b")).await;
    assert!(says(&st, "a"));
    // Hidden to the tray, the window still has a selected tab.
    st.set_window_hidden(true);
    report(&app, None, Some("a")).await;
    assert!(!says(&st, "a"));

    // An app that says nothing of it: the last tab the main area drew.
    let (app, st) = covered().await;
    ends(&st, "b");
    report(&app, None, None).await;
    assert!(says(&st, "b"));
    ends(&st, "a");
    assert!(!says(&st, "a"), "covered");
    report(&app, Some("b"), None).await;
    assert!(!says(&st, "b"), "drawn");
    ends(&st, "a");
    assert!(says(&st, "a"));
}

/// #800: that a command ended in a shell tab the person left is on its row alone. A bell that the command rang as its last
/// act is told as it was, though the end took its place on the row before the notifier could look.
#[tokio::test]
async fn a_command_that_ends_in_a_shell_tab_tells_nothing_but_the_bell_it_rang() {
    use stackade_core::pty::Mark;
    let (app, st, got, notifier) = core();
    let shell = |name: &str| stackade_core::registry::Relaunch {
        elevated: false,
        profile_id: "none".into(),
        agent: None,
        cwd: String::new(),
        mode: None,
        name: name.into(),
        preset: None,
    };
    st.registry().reserve("sh", shell("sh"));
    put_view(&app, false).await;
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let away = UiView {
        window_focused: false,
        visible_tabs: vec!["t1".into()],
        main_tab: Some("t1".into()),
        selected_tab: None,
    };
    let says = || st.registry().row("sh").unwrap().attention.and_then(|a| a.message);
    let ends = Some("Command Finished".to_string());

    st.registry().mark("sh", Mark::Executed, &away);
    st.registry().mark("sh", Mark::Finished(Some(1)), &away);
    st.registry().mark("sh", Mark::PromptStart, &away);
    assert_eq!(says(), ends);
    let seen = wait_for(&got, 1, Duration::from_millis(800)).await;
    assert!(seen.is_empty(), "got {seen:?}");

    for mark in [Mark::Executed, Mark::Bell, Mark::Finished(Some(0)), Mark::PromptStart] {
        st.registry().mark("sh", mark, &away);
    }
    assert_eq!(says(), ends);
    let seen = wait_for(&got, 1, Duration::from_secs(4)).await;
    assert_eq!(seen.len(), 1, "got {seen:?}");
    let banner = seen[0].banner.as_ref().expect("a banner");
    assert_eq!(
        (banner.title.as_str(), banner.body.as_str()),
        ("sh needs you", "Wants your attention")
    );
    assert!(seen[0].flash);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(got.lock().unwrap().len(), 1);
    notifier.abort();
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
            .header("x-stackade-role", role)
            .header("x-stackade-agent", "claude")
            .header("x-stackade-version", "0.0.0")
            .header("x-stackade-tab", "t1")
            .body(Body::from(body.to_string()))
            .unwrap();
        // Within a second: a permission request is passed on at once.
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

/// A core with one row, `t1`, launched as a harness, and the notifier's engine on a clock the test moves: what the
/// notifier would tell from what the harness sends.
struct Looks {
    app: axum::Router,
    st: AppState,
    agent: &'static str,
    engine: Engine,
    settings: NotifySettings,
    base: Instant,
}

impl Looks {
    fn new(agent: &'static str, version: &str) -> Looks {
        let home = tempfile::tempdir().unwrap().keep();
        let version = Some(version.to_string());
        let st = AppState::new(
            TOKEN.into(),
            PORT,
            vec!["http://tauri.localhost".into()],
            home,
            Vec::new(),
        )
        .with_claude_version(version.clone())
        .with_codex_version(version.clone())
        .with_agy_version(version)
        .with_agent_path(|_| None);
        st.registry().reserve(
            "t1",
            stackade_core::registry::Relaunch {
                elevated: false,
                profile_id: "none".into(),
                agent: Some(agent.into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "t1".into(),
                preset: None,
            },
        );
        let base = Instant::now();
        Looks {
            app: router(st.clone()),
            st,
            agent,
            engine: Engine::starting_at(base),
            settings: NotifySettings::default(),
            base,
        }
    }

    /// Posts what the harness's bridge would.
    fn request(&self, role: &str, body: &serde_json::Value) -> Request<Body> {
        base("POST", "/v1/hook")
            .header("x-stackade-role", role)
            .header("x-stackade-agent", self.agent)
            .header("x-stackade-version", "0.0.0")
            .header("x-stackade-tab", "t1")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn post(&self, role: &str, body: &serde_json::Value) {
        assert_eq!(send(&self.app, self.request(role, body)).await, StatusCode::NO_CONTENT);
    }

    /// The notifier's look, `secs` after its first.
    fn at(&mut self, secs: u64) -> Vec<NotifyRequest> {
        let snapshot = self.st.registry().snapshot();
        self.sees(&snapshot, secs)
    }

    /// `at`, where the notifier sees `snapshot`.
    fn sees(&mut self, snapshot: &SessionsSnapshot, secs: u64) -> Vec<NotifyRequest> {
        let now = self.base + Duration::from_secs(secs);
        let mut told = self.engine.observe(
            snapshot,
            &Default::default(),
            &self.st.holds().views(),
            &HashSet::new(),
            &HashMap::new(),
            &self.settings,
            12 * 60,
            now,
        );
        told.extend(self.engine.tick(&self.settings, 12 * 60, now));
        told
    }

    fn row(&self) -> stackade_protocol::api::SessionInfo {
        self.st.registry().row("t1").unwrap()
    }
}

/// A recorded hook body or status line, by its path under `tests/fixtures/`. Its paths name a folder that is nowhere:
/// no test reads a real file through them.
fn recorded(path: &str) -> serde_json::Value {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(path);
    let text = std::fs::read_to_string(file).unwrap();
    serde_json::from_str(&text.replace("lc-675", "nowhere-stackade-test")).unwrap()
}

/// A recorded Antigravity hook body, with the event's name the bridge puts in it.
fn agy_hook(version: &str, name: &str) -> serde_json::Value {
    let mut body = recorded(&format!("antigravity/hooks/{version}/{name}.json"));
    body["hook_event_name"] = name.split('-').next().unwrap().into();
    body
}

fn one_needs_you(told: Vec<NotifyRequest>, case: &str) {
    assert_eq!(told.len(), 1, "{case}: got {told:?}");
    let banner = told[0].banner.as_ref().expect("a banner");
    assert_eq!(banner.title, "t1 needs you", "{case}");
    assert_eq!(banner.body, "Waiting for You in the Terminal", "{case}");
    assert_eq!(banner.tab_id.as_deref(), Some("t1"), "{case}");
    assert_eq!(told[0].sound, Some(SoundKind::NeedsYou), "{case}");
    assert!(told[0].flash, "{case}");
}

// #711: agy says that it waits in its status line alone, beside the live status its hooks keep.
#[tokio::test]
async fn antigravitys_own_prompt_is_one_needs_you_until_it_is_answered() {
    for version in ["1.4.7", "1.6.4"] {
        let line = |name: &str| recorded(&format!("antigravity/statusline/{version}/{name}.json"));
        let mut t = Looks::new("antigravity", version);
        t.post("event", &agy_hook(version, "PreInvocation")).await;
        assert!(t.at(0).is_empty());
        t.post("event", &agy_hook(version, "PreToolUse-run_command")).await;
        t.post("statusline", &line("pending")).await;
        assert!(t.row().live.is_some(), "{version}: the row has a live status");
        one_needs_you(t.at(1), version);

        // The status line runs again while the prompt shows, as it was and with more of the context used: it is the
        // same prompt.
        t.post("statusline", &line("pending")).await;
        assert!(t.at(2).is_empty(), "{version}: the same line");
        tokio::time::sleep(Duration::from_millis(5)).await;
        let mut more = line("pending");
        more["context_window"]["used_percentage"] = 40.0.into();
        t.post("statusline", &more).await;
        assert!(t.at(10).is_empty(), "{version}: more context");
        // So its one reminder comes a minute after it was first told.
        let reminder = t.at(61);
        assert_eq!(reminder.len(), 1, "{version}: got {reminder:?}");
        assert_eq!(reminder[0].sound, Some(SoundKind::Escalation), "{version}");

        // Answered: the next status line has no flag.
        t.post("statusline", &line("working")).await;
        assert!(t.at(62).is_empty(), "{version}: answered");

        // A later prompt is a new one, and an answer before a minute is up leaves no reminder.
        t.post("statusline", &line("pending")).await;
        one_needs_you(t.at(70), version);
        t.post("event", &agy_hook(version, "PostToolUse")).await;
        assert!(t.at(131).is_empty(), "{version}: no reminder once answered");

        t.post("event", &agy_hook(version, "PostInvocation")).await;
        t.post("event", &agy_hook(version, "Stop")).await;
        let done = t.at(140);
        assert_eq!(done.len(), 1, "{version}: got {done:?}");
        assert_eq!(done[0].sound, Some(SoundKind::Done), "{version}");
    }
}

/// Every list the registry broadcasts, in order. A `watch` receiver keeps the latest alone, so this one is no task: the
/// broadcast itself wakes it, and it reads that list before the registry can send another.
struct EveryBroadcast {
    next: Mutex<NextBroadcast>,
    seen: Mutex<Vec<SessionsSnapshot>>,
}

type NextBroadcast = Pin<Box<dyn Future<Output = watch::Receiver<SessionsSnapshot>> + Send>>;

fn next_broadcast(mut rx: watch::Receiver<SessionsSnapshot>) -> NextBroadcast {
    // Unconstrained: tokio would put off a poll within a task that used up its budget, and a broadcast would be missed.
    Box::pin(tokio::task::unconstrained(async move {
        // The registry is gone, with the test's end.
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
        rx
    }))
}

impl Wake for EveryBroadcast {
    fn wake(self: Arc<Self>) {
        self.look();
    }
}

impl EveryBroadcast {
    fn of(st: &AppState) -> Arc<EveryBroadcast> {
        let mut rx = st.registry().subscribe();
        rx.borrow_and_update();
        let every = Arc::new(EveryBroadcast {
            next: Mutex::new(next_broadcast(rx)),
            seen: Mutex::default(),
        });
        every.look();
        every
    }

    fn look(self: &Arc<Self>) {
        let waker = Waker::from(self.clone());
        let mut next = self.next.lock().unwrap();
        while let Poll::Ready(mut rx) = next.as_mut().poll(&mut Context::from_waker(&waker)) {
            self.seen.lock().unwrap().push(rx.borrow_and_update().clone());
            *next = next_broadcast(rx);
        }
    }

    /// The lists broadcast since the last call.
    fn take(&self) -> Vec<SessionsSnapshot> {
        std::mem::take(&mut *self.seen.lock().unwrap())
    }
}

/// agy's status line says the status and its own prompt at once, and so does the row: one broadcast, in which a prompt that
/// still shows keeps the attention it raised, and its time. A notifier that looks at each one tells the prompt once.
#[tokio::test]
async fn antigravitys_status_line_is_one_broadcast_that_keeps_a_prompt_that_still_shows() {
    let version = "1.6.4";
    let line = |name: &str, used: f64| {
        let mut line = recorded(&format!("antigravity/statusline/{version}/{name}.json"));
        line["context_window"]["used_percentage"] = used.into();
        line
    };
    let mut t = Looks::new("antigravity", version);
    t.post("event", &agy_hook(version, "PreInvocation")).await;
    t.post("event", &agy_hook(version, "PreToolUse-run_command")).await;
    assert!(t.at(0).is_empty());
    let every = EveryBroadcast::of(&t.st);

    t.post("statusline", &line("pending", 10.0)).await;
    let asked = every.take();
    assert_eq!(asked.len(), 1, "the prompt comes: {asked:?}");
    let attention = asked[0].sessions[0].attention.clone().expect("the prompt's attention");
    one_needs_you(t.sees(&asked[0], 1), "the prompt comes");

    for (secs, used) in [(2, 20.0), (3, 30.0)] {
        // A time of its own, had it been raised anew.
        tokio::time::sleep(Duration::from_millis(5)).await;
        t.post("statusline", &line("pending", used)).await;
        let still = every.take();
        assert_eq!(still.len(), 1, "{used}: {still:?}");
        let row = &still[0].sessions[0];
        assert_eq!(row.live.as_ref().unwrap().context_pct, Some(used as u8));
        assert_eq!(row.attention.as_ref(), Some(&attention), "{used}");
        assert!(t.sees(&still[0], secs).is_empty(), "{used}: told again");
        assert!(t.st.registry().awaits_answer("t1"), "{used}");
    }

    t.post("statusline", &line("working", 40.0)).await;
    let answered = every.take();
    assert_eq!(answered.len(), 1, "answered: {answered:?}");
    assert_eq!(answered[0].sessions[0].attention, None);
    assert!(!t.st.registry().awaits_answer("t1"));
}

/// An arrow, Tab, a page key or a click only moves in agy's prompt, so it stays open: its attention and its time stay,
/// StackADE types nothing there, and the next status line tells nothing new. Any other key may have answered it.
#[tokio::test]
async fn antigravitys_own_prompt_stays_open_while_the_person_moves_in_it() {
    let version = "1.6.4";
    let mut pending = recorded(&format!("antigravity/statusline/{version}/pending.json"));
    let mut t = Looks::new("antigravity", version);
    t.post("event", &agy_hook(version, "PreToolUse-run_command")).await;
    assert!(t.at(0).is_empty());
    t.post("statusline", &pending).await;
    one_needs_you(t.at(1), "the prompt comes");
    let asked = t.row().attention;
    let steps = [
        &b"\x1b[A"[..],
        b"\x1bOB",
        b"\x1b[1;5C",
        b"\t",
        b"\x1b[5~",
        b"\x1b[6~",
        b"\x1b[<0;10;5M",
    ];
    for (step, used) in steps.into_iter().zip(10u32..) {
        // A time of its own, had the prompt been raised anew.
        tokio::time::sleep(Duration::from_millis(5)).await;
        t.st.typed_in_terminal("t1", step);
        assert!(t.st.registry().awaits_answer("t1"), "{step:?}: StackADE would type");
        assert_eq!(t.row().attention, asked, "{step:?}");
        assert!(t.at(2).is_empty(), "{step:?}");
        pending["context_window"]["used_percentage"] = used.into();
        t.post("statusline", &pending).await;
        assert_eq!(t.row().attention, asked, "{step:?}, and the next status line");
        assert!(t.at(3).is_empty(), "{step:?}: told again");
    }
    for key in [&b"\r"[..], b"\x1b", b"1", b"y"] {
        t.post("statusline", &pending).await;
        assert!(t.st.registry().awaits_answer("t1"), "{key:?}");
        t.st.typed_in_terminal("t1", key);
        assert!(!t.st.registry().awaits_answer("t1"), "{key:?}");
        assert_eq!(t.row().attention, None, "{key:?}");
    }
}

/// A terminal program's own attention is no prompt that StackADE knows to stay: any key says that the person saw it.
#[tokio::test]
async fn an_arrow_takes_a_terminal_programs_attention() {
    let away = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    let t = Looks::new("antigravity", "1.6.4");
    let note = stackade_core::pty::Mark::Notify(Some("Build done".into()));
    t.st.registry().mark("t1", note, &away);
    assert!(t.row().attention.is_some());
    t.st.typed_in_terminal("t1", b"\x1b[A");
    assert_eq!(t.row().attention, None);
}

/// #715: Codex's own reviewer (Full auto) can refuse a request with no event, so the turn's `Stop` ends the question: the
/// row says Done and tells it, with no reminder of the question after. In another mode the approval may still be open.
#[tokio::test]
async fn a_codex_turn_that_ends_with_its_request_reviewed_is_done_only_in_full_auto() {
    use stackade_protocol::api::SessionMode;
    for (mode, reviewed) in [(SessionMode::FullAuto, true), (SessionMode::AutoEdit, false)] {
        let mut t = Looks::new("codex", "0.174.0");
        t.st.registry().set_mode("t1", Some(mode));
        assert!(t.at(0).is_empty());
        t.post(
            "permission",
            &recorded("codex/hooks/0.174.0/PermissionRequest-shell.json"),
        )
        .await;
        let told = t.at(1);
        assert_eq!(told.len(), 1, "{mode:?}: got {told:?}");
        assert_eq!(told[0].sound, Some(SoundKind::NeedsYou), "{mode:?}");

        let mut stop = recorded("codex/hooks/0.174.0/Stop-recap.json");
        stop["session_id"] = "00000000-0000-4000-8000-000000000002".into();
        t.post("event", &stop).await;
        let live = t.row().live.unwrap();
        assert_eq!(t.st.registry().awaits_answer("t1"), !reviewed, "{mode:?}");
        let told: Vec<_> = t.at(40).into_iter().chain(t.at(120)).map(|told| told.sound).collect();
        if reviewed {
            assert_eq!((live.state, live.phrase.as_str()), (LiveState::Done, "Done"));
            assert_eq!(told, [Some(SoundKind::Done)]);
        } else {
            assert_eq!(live.state, LiveState::NeedsPermission);
            assert!(!told.contains(&Some(SoundKind::Done)), "got {told:?}");
        }
    }
}

/// #719: once the person answered, no reminder of the request follows, and the `permission_prompt` Claude Code sends
/// seconds after it tells of nothing new. A new request is told, and the turn's end is one Done.
#[tokio::test]
async fn an_answered_request_is_told_once_and_the_next_one_on_its_own() {
    let sounds = |told: Vec<NotifyRequest>| told.into_iter().map(|told| told.sound).collect::<Vec<_>>();
    for agent in ["claude", "codex"] {
        let version = if agent == "claude" { "2.1.302" } else { "0.174.0" };
        let mut t = Looks::new(agent, version);
        let request = serde_json::json!({
            "hook_event_name": "PermissionRequest", "session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": "npm test"},
        });
        let event = |name: &str| serde_json::json!({"hook_event_name": name, "session_id": "s1"});
        t.post("event", &event("UserPromptSubmit")).await;
        assert!(t.at(0).is_empty());
        t.post("permission", &request).await;
        assert_eq!(sounds(t.at(1)), [Some(SoundKind::NeedsYou)], "{agent}");
        t.st.typed_in_terminal("t1", b"\r");
        assert_eq!(t.row().live.unwrap().phrase, "Working", "{agent}");
        if agent == "claude" {
            let mut late = event("Notification");
            late["notification_type"] = "permission_prompt".into();
            t.post("event", &late).await;
        }
        for secs in [7, 30, 62, 130] {
            assert!(t.at(secs).is_empty(), "{agent}: {secs} s after the first look");
        }

        t.post("permission", &request).await;
        assert_eq!(sounds(t.at(200)), [Some(SoundKind::NeedsYou)], "{agent}: the second");
        t.st.typed_in_terminal("t1", b"1");
        assert!(t.at(210).is_empty(), "{agent}");
        t.post("event", &event("Stop")).await;
        // Claude Code's Done shows once its `Stop` settled.
        let deadline = Instant::now() + Duration::from_secs(20);
        while t.row().live.unwrap().state != LiveState::Done && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(sounds(t.at(280)), [Some(SoundKind::Done)], "{agent}");
        assert!(t.at(400).is_empty(), "{agent}");
    }
}

/// With two requests open, an answer ends both, and Claude Code's notification of the next prompt is told as a wait of
/// its own.
#[tokio::test]
async fn a_prompt_queued_behind_an_answered_one_is_told_by_its_notification() {
    let mut t = Looks::new("claude", "2.1.302");
    assert!(t.at(0).is_empty());
    for command in ["npm test", "cargo check"] {
        let request = serde_json::json!({
            "hook_event_name": "PermissionRequest", "session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": command},
        });
        t.post("permission", &request).await;
    }
    assert_eq!(t.at(1).len(), 1);
    t.st.typed_in_terminal("t1", b"\r");
    assert!(t.at(4).is_empty());
    let notice = serde_json::json!({
        "hook_event_name": "Notification", "session_id": "s1", "notification_type": "permission_prompt",
    });
    t.post("event", &notice).await;
    let told: Vec<_> = t.at(70).into_iter().map(|told| told.sound).collect();
    assert_eq!(told, [Some(SoundKind::NeedsYou)]);
}

// #711: Claude Code and Codex CLI tell a prompt in their hooks, so the bell or notification their terminal sends for it
// is not a second one.
#[tokio::test]
async fn a_claude_code_or_codex_cli_prompt_is_one_notification_beside_its_terminal_signals() {
    let away = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    let claude = |name: &str| recorded(&format!("claude/2.1.302/{name}.json"));
    // The recordings come from two Codex sessions: here they are one turn of one.
    let codex = |name: &str| {
        let mut body = recorded(&format!("codex/hooks/0.174.0/{name}.json"));
        body["session_id"] = "00000000-0000-4000-8000-000000000008".into();
        body
    };
    let mut permission_prompt = claude("Notification");
    permission_prompt["notification_type"] = "permission_prompt".into();
    for (agent, version, before, request, after) in [
        (
            "claude",
            "2.1.302",
            vec![("event", claude("UserPromptSubmit")), ("event", claude("PreToolUse"))],
            claude("PermissionRequest"),
            vec![("event", permission_prompt), ("statusline", claude("statusline"))],
        ),
        (
            "codex",
            "0.174.0",
            vec![
                ("event", codex("SessionStart")),
                ("event", codex("UserPromptSubmit")),
                ("event", codex("PreToolUse-shell")),
            ],
            codex("PermissionRequest-shell"),
            Vec::new(),
        ),
    ] {
        let mut t = Looks::new(agent, version);
        for (role, body) in &before {
            t.post(role, body).await;
        }
        assert!(t.at(0).is_empty());
        // Passed on, and told at the notifier's next look.
        t.post("permission", &request).await;
        let mut told = t.at(1);
        assert_eq!(told.len(), 1, "{agent}: got {told:?}");
        for (role, body) in &after {
            t.post(role, body).await;
        }
        told.extend(t.at(1));
        t.st.registry().mark("t1", stackade_core::pty::Mark::Bell, &away);
        t.st.registry().mark(
            "t1",
            stackade_core::pty::Mark::Notify(Some("Approval needed".into())),
            &away,
        );
        let row = t.row();
        assert_eq!(row.live.map(|l| l.state), Some(LiveState::NeedsPermission), "{agent}");
        assert_eq!(row.attention, None, "{agent}: the hooks tell it");
        told.extend(t.at(2));
        told.extend(t.at(10));
        assert_eq!(told.len(), 1, "{agent}: got {told:?}");
        assert_eq!(told[0].sound, Some(SoundKind::NeedsYou), "{agent}");
    }
}

/// A row that runs a recognised harness, as a launch of one makes it, and the generation of its process.
fn reserve_recognised(st: &AppState, tab: &str) -> u64 {
    st.registry().reserve(
        tab,
        stackade_core::registry::Relaunch {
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
    let core = stackade_core::server::start(stackade_core::server::CoreConfig {
        home: home.path().to_path_buf(),
        allowed_origins: vec![],
        programs_dir: None,
        notify: Some(sink),
        focus: None,
        notify_paused: Default::default(),
        window_hidden: Default::default(),
        in_front: None,
        import: None,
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
    let session = stackade_core::pty::Session::spawn(
        "g1".into(),
        stackade_core::pty::SpawnSpec {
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
        selected_tab: None,
    });
    // Let the notifier take its first look, which only records.
    tokio::time::sleep(Duration::from_millis(400)).await;
    core.shutdown();
    // The exit is told to the registry by the process's wait thread, a moment after the kill.
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert!(matches!(
        st.registry().row("g1").map(|r| r.state),
        Some(stackade_protocol::api::SessionState::Exited { .. })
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
    ask(&app, "t1").await;
    let seen = wait_for(&got, 1, Duration::from_millis(800)).await;
    assert!(seen.is_empty(), "got {seen:?}");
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
    ask(&app, "t1").await;
    let seen = wait_for(&got, 1, Duration::from_millis(800)).await;
    assert!(seen.is_empty(), "got {seen:?}");
    notifier.abort();
}
