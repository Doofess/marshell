//! #771: the pty socket says which process it reached, by the number a view was given before it connected. A tab keeps its id over a
//! Restart and a Resume, so nothing else tells the window whether it is back at the shell a key was typed into (#754).

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::{ORIGIN, TOKEN, family_profile};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::ShellFamily;
use std::future::IntoFuture;
use std::path::Path;
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tower::ServiceExt;

/// A core of its own on a port of its own, whose one profile only sleeps and whose agents are all installed.
struct Core {
    state: AppState,
    app: axum::Router,
    port: u16,
}

impl Core {
    async fn start(home: &Path) -> Core {
        Core::start_with(home, |state| state).await
    }

    async fn start_with(home: &Path, adjust: impl FnOnce(AppState) -> AppState) -> Core {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let sleeps = vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()];
        let profile = family_profile("sleeper", sleeps, ShellFamily::Posix);
        let state = AppState::new(
            TOKEN.into(),
            port,
            vec![ORIGIN.into()],
            home.to_path_buf(),
            vec![profile],
        )
        .with_agent_check(|_| true)
        .with_agent_path(|command| Some(command.into()))
        .with_claude_version(Some("2.1.302".into()));
        let state = adjust(state);
        let app = router(state.clone());
        tokio::spawn(axum::serve(listener, app.clone()).into_future());
        Core { state, app, port }
    }

    async fn ask(&self, method: &'static str, path: &str, body: Option<Value>) -> Value {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{}", self.port))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let answer = self.app.clone().oneshot(request).await.unwrap();
        let status = answer.status();
        let bytes = axum::body::to_bytes(answer.into_body(), 1 << 20).await.unwrap();
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&bytes));
        serde_json::from_slice(&bytes).unwrap()
    }

    /// The number the tab's row gives in the list, or None when it gives none.
    async fn row_says(&self, tab: &str) -> Option<u64> {
        let list = self.ask("GET", "/v1/sessions", None).await;
        let rows = list["sessions"].as_array().unwrap();
        number_in(rows.iter().find(|row| row["tab_id"] == tab).expect("the tab is listed"))
    }

    /// Connects to the tab as the window does, and answers the number in the first frame and whether that process has ended.
    async fn reached(&self, tab: &str) -> (u64, bool) {
        reached(self.port, tab).await
    }

    fn end(&self, tab: &str) {
        self.state.remove_session(tab).unwrap().force_kill();
    }
}

fn number_in(answer: &Value) -> Option<u64> {
    answer.get("generation").map(|number| number.as_u64().unwrap())
}

async fn reached(port: u16, tab: &str) -> (u64, bool) {
    let mut request = format!("ws://127.0.0.1:{port}/v1/pty/{tab}")
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{TOKEN}").parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(request).await.unwrap();
    ws.send(Message::Binary([&[0x13][..], &[0; 8]].concat().into()))
        .await
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(10), ws.next()).await;
    let Ok(Some(Ok(Message::Binary(frame)))) = frame else {
        panic!("no first frame: {frame:?}")
    };
    assert_eq!((frame[0], frame.len()), (0x06, 10), "not a PROCESS frame: {frame:?}");
    (u64::from_be_bytes(frame[1..9].try_into().unwrap()), frame[9] == 1)
}

fn started_as(answer: &Value) -> (String, u64) {
    let number = number_in(answer).expect("the answer names the process");
    (answer["tab_id"].as_str().unwrap().to_string(), number)
}

#[tokio::test]
async fn a_new_tab_and_its_restart_each_answer_the_number_their_connection_hears() {
    let home = tempfile::tempdir().unwrap();
    let core = Core::start(home.path()).await;
    let body = json!({ "cols": 80, "rows": 24, "profile_id": "sleeper", "agent": "claude", "mode": "manual" });
    let (tab, first) = started_as(&core.ask("POST", "/v1/sessions", Some(body)).await);
    assert_eq!(core.row_says(&tab).await, Some(first));
    assert_eq!(core.reached(&tab).await, (first, false));

    let body = json!({ "cols": 80, "rows": 24, "mode": "plan" });
    let path = format!("/v1/sessions/{tab}/restart");
    let (same_tab, second) = started_as(&core.ask("POST", &path, Some(body)).await);
    assert_eq!(same_tab, tab);
    assert_ne!(second, first, "the new process has the number of the one it replaced");
    assert_eq!(core.row_says(&tab).await, Some(second));
    assert_eq!(core.reached(&tab).await, (second, false));
    core.end(&tab);
}

/// The second core is what a restarted StackADE is: the same home, and no process of the first.
#[tokio::test]
async fn a_restored_tab_names_no_process_until_its_resume_which_repeats_no_number_of_the_core_before() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let before = Core::start(home.path()).await;
    let body = json!({ "cols": 80, "rows": 24, "profile_id": "sleeper", "cwd": work.path().to_string_lossy() });
    let (tab, old) = started_as(&before.ask("POST", "/v1/sessions", Some(body)).await);
    let saved = || std::fs::read_to_string(home.path().join("layout.json")).is_ok_and(|text| text.contains(&tab));
    let asked = Instant::now();
    while !saved() {
        assert!(
            asked.elapsed() < Duration::from_secs(5),
            "layout.json never listed the tab"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    before.end(&tab);

    let core = Core::start(home.path()).await;
    assert_eq!(core.row_says(&tab).await, None, "nothing runs in it yet");
    let body = json!({ "cols": 80, "rows": 24 });
    let path = format!("/v1/sessions/{tab}/resume");
    let (_, resumed) = started_as(&core.ask("POST", &path, Some(body)).await);
    assert_ne!(resumed, old);
    assert_eq!(core.row_says(&tab).await, Some(resumed));
    assert_eq!(core.reached(&tab).await, (resumed, false));
    core.end(&tab);
}

#[tokio::test]
async fn the_sidebar_shell_keeps_its_number_as_a_terminal_and_the_next_one_has_another() {
    let home = tempfile::tempdir().unwrap();
    let core = Core::start(home.path()).await;
    let open = || core.ask("POST", "/v1/shell-panel", Some(json!({ "cols": 80, "rows": 24 })));
    let (shell, number) = started_as(&open().await);
    assert_eq!(core.reached(&shell).await, (number, false));
    // A window made anew asks again, and gets the shell that runs.
    assert_eq!(started_as(&open().await), (shell.clone(), number));

    core.ask("POST", "/v1/shell-panel/adopt", None).await;
    assert_eq!(core.row_says(&shell).await, Some(number));
    assert_eq!(core.reached(&shell).await, (number, false));

    let (next, another) = started_as(&open().await);
    assert_ne!(another, number, "two shells of the panel share a number");
    assert_eq!(core.reached(&next).await, (another, false));
    core.end(&shell);
    core.end(&next);
}

/// Windows asks before an administrator tab starts, so its socket can wait for a long time. It reaches the new process, by the number
/// the row had while the socket waited.
#[cfg(windows)]
#[tokio::test(flavor = "multi_thread")]
async fn a_socket_that_waited_for_a_restart_reaches_the_new_process_of_an_administrator_tab() {
    use stackade_core::pty::Session;
    use stackade_core::server::ElevatedSpawner;
    use stackade_protocol::api::{RestartRequest, SessionMode};
    use std::sync::Arc;
    let (allow, allowed) = std::sync::mpsc::channel::<()>();
    let (asks, mut asked) = tokio::sync::mpsc::unbounded_channel::<()>();
    let allowed = std::sync::Mutex::new(allowed);
    let spawner: ElevatedSpawner = Arc::new(move |id, spec| {
        asks.send(()).unwrap();
        let answer = allowed.lock().unwrap().recv_timeout(Duration::from_secs(20));
        answer.expect("the test never allowed the start");
        Session::spawn_marked_elevated_for_tests(id, spec)
    });
    let home = tempfile::tempdir().unwrap();
    let core = Core::start_with(home.path(), |state| state.with_elevated_spawner(spawner)).await;
    let door = core.state.trusted_for_tests();

    allow.send(()).unwrap();
    let body = json!({
        "cols": 80, "rows": 24, "profile_id": "sleeper", "agent": "claude", "mode": "manual", "elevated": true,
    });
    let created = door.create(serde_json::from_value(body).unwrap()).await.unwrap();
    asked.recv().await.unwrap();
    let tab = created.tab_id;
    let first = created.generation.expect("the answer names the process");
    assert_eq!(core.reached(&tab).await, (first, false));

    let restarted = tab.clone();
    let restart = tokio::spawn(async move {
        let bypass = RestartRequest {
            mode: Some(SessionMode::Bypass),
            cols: 80,
            rows: 24,
            terminal_background: None,
        };
        door.restart(&restarted, bypass).await.unwrap()
    });
    // The old process is out of the way once Windows asks for the new one.
    asked.recv().await.unwrap();
    let told = core
        .row_says(&tab)
        .await
        .expect("the row names the process that starts");
    assert_ne!(told, first);
    let (port, waits) = (core.port, tab.clone());
    let socket = tokio::spawn(async move { reached(port, &waits).await });
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        !socket.is_finished(),
        "the socket reached something before the process started"
    );
    allow.send(()).unwrap();
    assert_eq!(socket.await.unwrap(), (told, false));
    assert_eq!(restart.await.unwrap().generation, Some(told));
    core.end(&tab);
}
