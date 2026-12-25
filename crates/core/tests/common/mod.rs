use std::sync::Once;

#[cfg(windows)]
#[allow(dead_code)]
pub mod stand_in;

/// Keep test children in a kill-on-close job, including when a test panics.
/// On other platforms the app's job helper does nothing.
pub fn tie_children_to_test() {
    static INIT: Once = Once::new();
    INIT.call_once(|| marshell_core::job::tie_children_to_app().expect("could not tie children to the test process"));
}

/// A process started in a new process group ignores Ctrl+C, and so do its children: a test run under such a parent
/// (a wrapper that starts cargo) would see no Ctrl+C in its shells. The app is started without one.
#[allow(dead_code)]
pub fn allow_ctrl_c_in_children() {
    #[cfg(windows)]
    {
        unsafe extern "system" {
            fn SetConsoleCtrlHandler(handler: *const std::ffi::c_void, add: i32) -> i32;
        }
        // SAFETY: a null handler with FALSE only clears this process's ignore-Ctrl+C flag, which children inherit.
        unsafe { SetConsoleCtrlHandler(std::ptr::null(), 0) };
    }
}

/// Waits until the programs Git Bash's prompt itself runs are gone, as the core reads them for "A program runs in the
/// terminal." (`AppState::shell_check_for_tests`, which types nothing). Call it at a fresh prompt, before the one time
/// the test has Marshell type: the prompt's mark comes before bash runs the `git` of its PS1, for up to about a second,
/// and until that ends the core refuses rightly (#588). `step` runs between two readings. `Err` says what still ran.
#[cfg(windows)]
#[allow(dead_code)]
pub fn prompts_programs_end(
    state: &marshell_core::server::AppState,
    tab: &str,
    mut step: impl FnMut(),
) -> Result<(), String> {
    use std::time::{Duration, Instant};
    const BOUND: Duration = Duration::from_secs(20);
    // One reading isn't enough: right after the mark the `git` may not have started yet.
    const STEADY: Duration = Duration::from_millis(300);
    let deadline = Instant::now() + BOUND;
    let mut clear_since = None;
    loop {
        match state.shell_check_for_tests(tab) {
            Ok(()) if clear_since.get_or_insert_with(Instant::now).elapsed() >= STEADY => return Ok(()),
            Ok(()) => {}
            Err(_) if Instant::now() < deadline => clear_since = None,
            Err(refusal) => {
                let session = state.session(tab);
                return Err(format!(
                    "the prompt's own programs didn't end in {BOUND:?}, so the core still refuses to type: {refusal:?} \
                     ({})\nunder the shell: {:#?}\nscreen: {:#?}",
                    refusal.text(),
                    session.as_ref().and_then(|s| s.shell_tree()),
                    session.map(|s| s.peek(30)),
                ));
            }
        }
        step();
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A stand-in for the fresh read of a tab's processes (`ForegroundReader`) that, on its `nth` call once armed, has a
/// permission request held for the tab while it runs, as a `PermissionRequest` that comes in during the read would be.
/// It finds no harness in front. A test keeps one in a `static` of its own (tests run side by side) and hands the
/// state a plain `fn` that calls `read`.
#[allow(dead_code)]
pub struct HoldOnRead {
    calls: std::sync::atomic::AtomicUsize,
    armed: std::sync::Mutex<Option<(marshell_core::server::AppState, String, usize)>>,
    /// Kept alive: a dropped `Hold` takes its request away.
    held: std::sync::Mutex<
        Vec<(
            marshell_core::hooks::holds::Hold,
            tokio::sync::oneshot::Receiver<marshell_core::hooks::holds::Outcome>,
        )>,
    >,
}

#[allow(dead_code)]
impl HoldOnRead {
    pub const fn new() -> Self {
        Self {
            calls: std::sync::atomic::AtomicUsize::new(0),
            armed: std::sync::Mutex::new(None),
            held: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// From now on, the `nth` read (1 for the next) holds a request for `tab`.
    pub fn arm(&self, state: &marshell_core::server::AppState, tab: &str, nth: usize) {
        self.calls.store(0, std::sync::atomic::Ordering::SeqCst);
        *self.armed.lock().unwrap() = Some((state.clone(), tab.to_string(), nth));
    }

    pub fn read(&self) -> Option<Option<String>> {
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        if let Some((state, tab, nth)) = self.armed.lock().unwrap().as_ref()
            && call == *nth
        {
            let held = state
                .holds()
                .open(Some(tab.clone()), "claude".into(), serde_json::json!({}));
            self.held.lock().unwrap().push(held);
        }
        Some(None)
    }

    /// Whether a request was held and is held still: none was released or answered.
    pub fn still_held(&self) -> bool {
        let Some((state, tab, _)) = self.armed.lock().unwrap().clone() else {
            return false;
        };
        let mut held = self.held.lock().unwrap();
        !held.is_empty()
            && state.holds().has_tab(&tab)
            && held
                .iter_mut()
                .all(|(_, answer)| matches!(answer.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)))
    }

    /// How many times the tab's processes were read since `arm`.
    pub fn reads(&self) -> usize {
        self.calls.load(std::sync::atomic::Ordering::SeqCst)
    }
}

#[allow(dead_code)]
pub const TOKEN: &str = "test-token";
#[allow(dead_code)]
pub const PORT: u16 = 5555;
#[allow(dead_code)]
pub const ORIGIN: &str = "http://tauri.localhost";

/// A profile of the shell `family` running `command`.
#[allow(dead_code)]
pub fn family_profile(
    id: &str,
    command: Vec<String>,
    family: marshell_protocol::api::ShellFamily,
) -> marshell_protocol::api::Profile {
    tie_children_to_test();
    marshell_protocol::api::Profile {
        id: id.into(),
        name: id.into(),
        command,
        family,
        cwd: None,
        env: Vec::new(),
        shell_integration: false,
        terminal_theme: None,
        detected: true,
    }
}

/// A session whose program turns bracketed paste on and appends every byte typed to it to a file, started in
/// `cwd` with `home` as the Marshell home and a profile of the shell `family`. Returns the router, the tab and
/// that file (`typed.log` in `cwd`).
#[allow(dead_code)]
pub async fn capturing_in(
    cwd: &std::path::Path,
    home: &std::path::Path,
    family: marshell_protocol::api::ShellFamily,
) -> (axum::Router, String, std::path::PathBuf) {
    capturing_with(cwd, home, family, |state| state).await
}

/// `capturing_in` with the state changed by `adjust` before the router is built (a test swaps a reader in it).
#[allow(dead_code)]
pub async fn capturing_with(
    cwd: &std::path::Path,
    home: &std::path::Path,
    family: marshell_protocol::api::ShellFamily,
    adjust: impl FnOnce(marshell_core::server::AppState) -> marshell_core::server::AppState,
) -> (axum::Router, String, std::path::PathBuf) {
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use tower::ServiceExt;

    let log = cwd.join("typed.log");
    let fake = env!("CARGO_BIN_EXE_fake-agent");
    let command = vec![fake.into(), "capture-input".into(), log.to_string_lossy().into_owned()];
    let state = adjust(marshell_core::server::AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        home.to_path_buf(),
        vec![family_profile("capture", command, family)],
    ));
    let app = marshell_core::server::router(state.clone());
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "capture", "cwd": cwd.to_string_lossy(), "agent": null,
    });
    let req = Request::builder()
        .method("POST")
        .uri("/v1/sessions")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let tab = json["tab_id"].as_str().unwrap().to_string();
    let session = state.session(&tab).unwrap();
    // The program sets raw input before it asks for bracketed paste, so this also means it is ready.
    for _ in 0..200 {
        if session.bracketed_paste() {
            return (app, tab, log);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the program never turned bracketed paste on");
}

/// What the program of `capturing_in` was typed, once at least `at_least` bytes came or the wait ran out.
#[allow(dead_code)]
pub async fn typed(log: &std::path::Path, at_least: usize) -> Vec<u8> {
    for _ in 0..200 {
        let bytes = std::fs::read(log).unwrap_or_default();
        if bytes.len() >= at_least {
            // Give a stray extra write the chance to show up.
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            return std::fs::read(log).unwrap_or_default();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    std::fs::read(log).unwrap_or_default()
}
