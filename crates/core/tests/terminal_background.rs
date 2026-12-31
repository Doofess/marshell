//! Every shell StackADE starts has `TERMINAL_BACKGROUND`, its terminal's background as `#rrggbb` (#344), with
//! `COLORFGBG` beside it: one test per way a shell starts. The shells are the fake agent, which prints what it was given.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Profile, ShellFamily};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5571;

/// The default palettes' backgrounds (`src/features/terminal/palettes.ts`).
const DARK: &str = "#242424";
const LIGHT: &str = "#f6f5f3";
/// What `COLORFGBG` says beside each.
const DARK_PAIR: (&str, &str) = (DARK, "15;0");
const LIGHT_PAIR: (&str, &str) = (LIGHT, "0;15");

/// The profile `shell`, whose program prints the values of `names` (`env-value`), or whether each is there
/// (`env-present`).
fn profile(mode: &str, names: &[&str]) -> Profile {
    let mut command = vec![env!("CARGO_BIN_EXE_fake-agent").to_string(), mode.to_string()];
    command.extend(names.iter().map(|n| n.to_string()));
    common::family_profile("shell", command, ShellFamily::Posix)
}

/// The usual shell: it prints both variables and stays.
fn values() -> Profile {
    profile("env-value", &["TERMINAL_BACKGROUND", "COLORFGBG"])
}

/// A shell that prints whether each variable is there. Absent and empty differ here.
fn presence() -> Profile {
    profile("env-present", &["TERMINAL_BACKGROUND", "COLORFGBG"])
}

fn state_of(home: &Path, shell: Profile) -> AppState {
    // As if StackADE itself was started from a terminal that sets the variable, one of its own tabs say: no shell may
    // take that terminal's background for its own. Every test here runs under it.
    static STARTED_FROM_A_TAB: std::sync::Once = std::sync::Once::new();
    STARTED_FROM_A_TAB.call_once(|| unsafe {
        std::env::set_var("TERMINAL_BACKGROUND", "#abcdef");
        std::env::remove_var("COLORFGBG");
    });
    AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home.to_path_buf(),
        vec![shell],
    )
    .with_agent_check(|_| true)
}

async fn call(app: &axum::Router, method: &str, path: &str, body: Option<Value>) -> Value {
    let builder = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
    let req = match body {
        Some(json) => builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json.to_string())),
        None => builder.body(Body::empty()),
    };
    let res = app.clone().oneshot(req.unwrap()).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    assert!(status.is_success(), "{method} {path}: {status} {text}");
    serde_json::from_str(&text).unwrap_or(Value::Null)
}

fn tab_of(started: &Value) -> String {
    started["tab_id"].as_str().unwrap().to_string()
}

/// `{cols, rows}` with `extra`'s fields.
fn sized(extra: Value) -> Value {
    let mut body = json!({ "cols": 120, "rows": 24 });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

async fn create(app: &axum::Router, extra: Value) -> String {
    tab_of(&call(app, "POST", "/v1/sessions", Some(sized(extra))).await)
}

async fn again(app: &axum::Router, tab: &str, action: &str, extra: Value) {
    call(app, "POST", &format!("/v1/sessions/{tab}/{action}"), Some(sized(extra))).await;
}

/// The value the tab's program printed for `name`, once it printed one.
async fn printed(state: &AppState, tab: &str, name: &str) -> String {
    let start = Instant::now();
    loop {
        let screen = state.session(tab).map(|s| s.peek(24)).unwrap_or_default();
        if let Some(value) = screen.iter().find_map(|l| l.strip_prefix(&format!("{name}="))) {
            return value.trim_end().to_string();
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "the shell never printed {name}: {screen:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// What the tab's shell has for `TERMINAL_BACKGROUND` and `COLORFGBG`. The tab's process is new: the caller took the
/// old one away, or the start did.
async fn pair(state: &AppState, tab: &str) -> (String, String) {
    // `COLORFGBG` is printed last, so the other is there once it is.
    let fgbg = printed(state, tab, "COLORFGBG").await;
    (printed(state, tab, "TERMINAL_BACKGROUND").await, fgbg)
}

fn owned(pair: (&str, &str)) -> (String, String) {
    (pair.0.to_string(), pair.1.to_string())
}

fn stop(state: &AppState, tab: &str) {
    if let Some(session) = state.remove_session(tab) {
        session.force_kill();
    }
}

/// Waits until layout.json keeps `background` for `tab`.
async fn saved(home: &Path, tab: &str, background: &str) {
    let start = Instant::now();
    loop {
        let doc = std::fs::read(home.join("layout.json"))
            .ok()
            .and_then(|text| serde_json::from_slice::<Value>(&text).ok())
            .unwrap_or_default();
        let kept = doc["tabs"]
            .as_array()
            .and_then(|tabs| tabs.iter().find(|t| t["tab_id"] == tab))
            .map(|t| t["terminal_background"].clone());
        if kept == Some(background.into()) {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "layout.json keeps {kept:?} for the tab, not {background}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn a_new_tab() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    let cases = [
        (
            json!({ "terminal_background": DARK, "color_scheme": "dark" }),
            DARK_PAIR,
        ),
        (
            json!({ "terminal_background": LIGHT, "color_scheme": "light" }),
            LIGHT_PAIR,
        ),
        // An imported theme may spell its colours in capitals; the variable never does.
        (
            json!({ "terminal_background": "#FDF6E3", "color_scheme": "light" }),
            ("#fdf6e3", "0;15"),
        ),
    ];
    for (body, want) in cases {
        let tab = create(&app, body).await;
        assert_eq!(pair(&state, &tab).await, owned(want));
        stop(&state, &tab);
    }
}

#[tokio::test]
async fn a_launched_harness() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    let tab = create(
        &app,
        json!({ "agent": "claude", "terminal_background": LIGHT, "color_scheme": "light" }),
    )
    .await;
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    stop(&state, &tab);
}

/// The window knows the colour at the click, so what it sends wins; a caller that sends none gets the tab's last.
#[tokio::test]
async fn a_restart_takes_the_windows_colour_and_else_the_tabs_last() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    let tab = create(
        &app,
        json!({ "agent": "claude", "terminal_background": DARK, "color_scheme": "dark" }),
    )
    .await;
    pair(&state, &tab).await;
    again(&app, &tab, "restart", json!({ "mode": "plan" })).await;
    assert_eq!(pair(&state, &tab).await, owned(DARK_PAIR));
    again(
        &app,
        &tab,
        "restart",
        json!({ "mode": "plan", "terminal_background": LIGHT }),
    )
    .await;
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    // The new one is the tab's last from now on.
    again(&app, &tab, "restart", json!({ "mode": "plan" })).await;
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    stop(&state, &tab);
}

#[tokio::test]
async fn a_resume_after_an_app_restart() {
    let home = tempfile::tempdir().unwrap();
    let first = state_of(home.path(), values());
    let app = router(first.clone());
    let tab = create(&app, json!({ "terminal_background": DARK, "color_scheme": "dark" })).await;
    saved(home.path(), &tab, DARK).await;
    stop(&first, &tab);
    drop((app, first));

    // The saved value, for a click that sends none.
    let second = state_of(home.path(), values());
    let app = router(second.clone());
    again(&app, &tab, "resume", json!({})).await;
    assert_eq!(pair(&second, &tab).await, owned(DARK_PAIR));
    stop(&second, &tab);
    drop((app, second));

    // The theme changed since: the window's wins, and is what the next run finds.
    let third = state_of(home.path(), values());
    let app = router(third.clone());
    again(&app, &tab, "resume", json!({ "terminal_background": LIGHT })).await;
    assert_eq!(pair(&third, &tab).await, owned(LIGHT_PAIR));
    saved(home.path(), &tab, LIGHT).await;
    stop(&third, &tab);
}

fn layout_with(tab: Value) -> String {
    json!({
        "version": 1,
        "tabs": [tab],
        "view": { "panes": [null], "arrangement": null, "ratios": [], "active": 0, "zoomed": null,
                  "sidebar": "expanded", "sidebar_width": 280, "shell_hidden": false, "grouped": false },
        "launcher": {}
    })
    .to_string()
}

/// A tab saved before the colour was: nothing is known of it, so its shell gets no guess; the window's click tells it.
#[tokio::test]
async fn a_tab_saved_without_a_colour_has_none_until_the_window_says_it() {
    let work = tempfile::tempdir().unwrap();
    let old = json!({ "tab_id": "t_old", "name": "old", "agent": null, "profile_id": "shell",
                      "cwd": work.path().to_string_lossy() });
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("layout.json"), layout_with(old.clone())).unwrap();
    let state = state_of(home.path(), presence());
    let app = router(state.clone());
    again(&app, "t_old", "resume", json!({})).await;
    assert_eq!(pair(&state, "t_old").await, owned(("absent", "absent")));
    stop(&state, "t_old");

    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("layout.json"), layout_with(old)).unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    again(&app, "t_old", "resume", json!({ "terminal_background": DARK })).await;
    assert_eq!(pair(&state, "t_old").await, owned(DARK_PAIR));
    stop(&state, "t_old");
}

#[tokio::test]
async fn a_reopened_tab() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    let tab = create(&app, json!({ "terminal_background": DARK, "color_scheme": "dark" })).await;
    pair(&state, &tab).await;
    call(&app, "DELETE", &format!("/v1/sessions/{tab}"), None).await;
    // Ctrl+Shift+T's empty body: the tab's last.
    let tab = tab_of(&call(&app, "POST", "/v1/sessions/reopen", None).await);
    assert_eq!(pair(&state, &tab).await, owned(DARK_PAIR));
    call(&app, "DELETE", &format!("/v1/sessions/{tab}"), None).await;
    let body = json!({ "tab_id": tab, "terminal_background": LIGHT });
    let tab = tab_of(&call(&app, "POST", "/v1/sessions/reopen", Some(body)).await);
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    stop(&state, &tab);
}

/// The Sidebar Shell, and the tab it becomes: its colour goes with it into the list, layout.json and a reopen.
#[tokio::test]
async fn the_sidebar_shell_and_the_tab_it_becomes() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    let body = sized(json!({ "cwd": home.path().to_string_lossy(), "terminal_background": LIGHT }));
    let tab = tab_of(&call(&app, "POST", "/v1/shell-panel", Some(body)).await);
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    call(&app, "POST", "/v1/shell-panel/adopt", None).await;
    saved(home.path(), &tab, LIGHT).await;
    call(&app, "DELETE", &format!("/v1/sessions/{tab}"), None).await;
    let tab = tab_of(&call(&app, "POST", "/v1/sessions/reopen", None).await);
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    stop(&state, &tab);
}

/// History's Resume, and its Fork, start a new tab, so only the window knows its colour.
#[tokio::test]
async fn a_conversation_resumed_or_forked_from_history() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let transcript = work.path().join("old1.jsonl");
    std::fs::write(&transcript, "{}\n").unwrap();
    let event = json!({
        "hook_event_name": "SessionStart", "session_id": "old1",
        "transcript_path": transcript.to_string_lossy(), "cwd": work.path().to_string_lossy(),
    });
    let state = state_of(home.path(), values());
    state.history().note_event("claude", "t_gone", &event, 1000, None);
    let app = router(state.clone());
    for action in ["resume", "fork"] {
        let body = sized(json!({ "terminal_background": DARK }));
        let started = call(&app, "POST", &format!("/v1/history/claude/old1/{action}"), Some(body)).await;
        let tab = tab_of(&started);
        assert_eq!(pair(&state, &tab).await, owned(DARK_PAIR), "{action}");
        stop(&state, &tab);
    }
}

/// A repo's `run` script.
#[cfg(windows)]
#[tokio::test]
async fn a_repos_script() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    let script = r#"Write-Output "TERMINAL_BACKGROUND=$env:TERMINAL_BACKGROUND" "COLORFGBG=$env:COLORFGBG""#;
    std::fs::write(repo.path().join("stackade.json"), json!({ "run": script }).to_string()).unwrap();
    let state = state_of(home.path(), values());
    let app = router(state.clone());
    let cwd = repo.path().to_string_lossy().into_owned();
    let query: String = cwd.bytes().map(|b| format!("%{b:02X}")).collect();
    let scripts = call(&app, "GET", &format!("/v1/scripts?cwd={query}"), None).await;
    let hash = scripts["hash"].clone();
    call(
        &app,
        "POST",
        "/v1/scripts/allow",
        Some(json!({ "cwd": cwd, "hash": hash })),
    )
    .await;
    let body = sized(json!({ "cwd": cwd, "script": "run", "hash": hash, "terminal_background": LIGHT }));
    let tab = tab_of(&call(&app, "POST", "/v1/scripts/run", Some(body)).await);
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));
    stop(&state, &tab);
}

/// A sign-in tab runs the harness's own command, here a script that prints what it was given.
#[cfg(windows)]
#[tokio::test]
async fn a_sign_in_tab() {
    static CLI: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let home = tempfile::tempdir().unwrap();
    let cli = home.path().join("fake-signin.cmd");
    let script = "@echo TERMINAL_BACKGROUND=%TERMINAL_BACKGROUND%\r\n@echo COLORFGBG=%COLORFGBG%\r\n";
    std::fs::write(&cli, script).unwrap();
    CLI.set(cli).unwrap();
    let state = state_of(home.path(), values()).with_agent_path(|_| CLI.get().cloned());
    let app = router(state.clone());
    let task = json!({ "agent": "codex", "kind": "sign_in" });
    let tab = create(
        &app,
        json!({ "cli_task": task, "terminal_background": DARK, "color_scheme": "dark" }),
    )
    .await;
    assert_eq!(pair(&state, &tab).await, owned(DARK_PAIR));
    stop(&state, &tab);
}

/// An administrator tab starts through the window's own door and the helper, which runs exactly the environment the core
/// hands it (`child_env`); here the same spec runs on the local pty.
#[cfg(windows)]
#[tokio::test]
async fn an_administrator_tab_started_restarted_resumed_and_reopened() {
    use stackade_core::pty::Session;
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values()).with_elevated_spawner(std::sync::Arc::new(|id, spec| {
        Session::spawn_marked_elevated_for_tests(id, spec)
    }));
    let app = router(state.clone());
    let door = state.trusted_for_tests();
    let body = sized(
        json!({ "elevated": true, "agent": "claude", "terminal_background": DARK,
                             "color_scheme": "dark" }),
    );
    let tab = door.create(serde_json::from_value(body).unwrap()).await.unwrap().tab_id;
    assert_eq!(pair(&state, &tab).await, owned(DARK_PAIR));

    let body = sized(json!({ "mode": "manual", "terminal_background": LIGHT }));
    door.restart(&tab, serde_json::from_value(body).unwrap()).await.unwrap();
    assert_eq!(pair(&state, &tab).await, owned(LIGHT_PAIR));

    // Without the window's value the tab's last, and with it the window's.
    for (sent, want) in [(None, LIGHT_PAIR), (Some(DARK.to_string()), DARK_PAIR)] {
        stop(&state, &tab);
        let generation = state.registry().generation(&tab).unwrap();
        state.registry().mark_exited(&tab, generation, 0);
        let plan = call(&app, "GET", &format!("/v1/sessions/{tab}/resume-plan"), None).await;
        let plan = serde_json::from_value(plan).unwrap();
        door.resume(&tab, 120, 24, Some(plan), sent).await.unwrap();
        assert_eq!(pair(&state, &tab).await, owned(want));
    }
    let mut tab = tab;
    for (sent, want) in [(None, DARK_PAIR), (Some(LIGHT.to_string()), LIGHT_PAIR)] {
        call(&app, "DELETE", &format!("/v1/sessions/{tab}"), None).await;
        tab = door.reopen(Some(tab), sent).await.unwrap().tab_id;
        assert_eq!(pair(&state, &tab).await, owned(want));
    }
    stop(&state, &tab);
}

/// What a tab keeps is the colour of the last shell it had, so a start that fails doesn't change it. An administrator
/// start is the one a test can make fail.
#[cfg(windows)]
#[tokio::test]
async fn a_start_that_fails_leaves_the_tabs_last_colour() {
    use stackade_core::pty::Session;
    use std::sync::atomic::{AtomicBool, Ordering};
    static REFUSED: AtomicBool = AtomicBool::new(false);
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values()).with_elevated_spawner(std::sync::Arc::new(|id, spec| {
        if REFUSED.load(Ordering::SeqCst) {
            anyhow::bail!("the person said No");
        }
        Session::spawn_marked_elevated_for_tests(id, spec)
    }));
    let door = state.trusted_for_tests();
    let body = sized(json!({ "elevated": true, "agent": "claude", "terminal_background": DARK }));
    let tab = door.create(serde_json::from_value(body).unwrap()).await.unwrap().tab_id;
    pair(&state, &tab).await;
    REFUSED.store(true, Ordering::SeqCst);
    let body = sized(json!({ "mode": "manual", "terminal_background": LIGHT }));
    door.restart(&tab, serde_json::from_value(body).unwrap())
        .await
        .unwrap_err();
    REFUSED.store(false, Ordering::SeqCst);
    let body = sized(json!({ "mode": "manual" }));
    door.restart(&tab, serde_json::from_value(body).unwrap()).await.unwrap();
    assert_eq!(pair(&state, &tab).await, owned(DARK_PAIR));
    stop(&state, &tab);
}

/// The CLI and a skill start a tab through the token's route and know no colour: neither variable, never a guess.
#[tokio::test]
async fn a_start_without_a_window_has_neither() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), presence());
    let app = router(state.clone());
    let tab = create(&app, json!({})).await;
    assert_eq!(pair(&state, &tab).await, owned(("absent", "absent")));
    stop(&state, &tab);
}

#[tokio::test]
async fn a_value_that_is_no_colour_sets_nothing() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), presence());
    let app = router(state.clone());
    let wrong = [
        "",
        "242424",
        "#24242",
        "#2424244",
        "#242424ff",
        "#24242g",
        " #242424",
        "#242424\n",
        "dark",
        "rgb(36, 36, 36)",
        // Six characters after the `#`, and seven bytes in all: neither may pass for six hex digits.
        "#２４２４２４",
        "#éé24",
        "#+24242",
    ];
    for value in wrong {
        let tab = create(&app, json!({ "terminal_background": value })).await;
        assert_eq!(pair(&state, &tab).await, owned(("absent", "absent")), "{value:?}");
        stop(&state, &tab);
    }
    // Nor does a tab's last colour stand in for one: the window said something else, and it isn't known what.
    let tab = create(&app, json!({ "terminal_background": DARK })).await;
    call(&app, "DELETE", &format!("/v1/sessions/{tab}"), None).await;
    let body = json!({ "tab_id": tab, "terminal_background": "dark" });
    let tab = tab_of(&call(&app, "POST", "/v1/sessions/reopen", Some(body)).await);
    assert_eq!(pair(&state, &tab).await, owned(("absent", "absent")));
    stop(&state, &tab);
}

/// layout.json is a file a person can edit: what it keeps is checked as what the window sends is.
#[tokio::test]
async fn a_saved_value_that_is_no_colour_sets_nothing() {
    let work = tempfile::tempdir().unwrap();
    let home = tempfile::tempdir().unwrap();
    let tab = json!({ "tab_id": "t1", "name": "t1", "agent": null, "profile_id": "shell",
                      "cwd": work.path().to_string_lossy(), "terminal_background": "#24242" });
    std::fs::write(home.path().join("layout.json"), layout_with(tab)).unwrap();
    let state = state_of(home.path(), presence());
    let app = router(state.clone());
    again(&app, "t1", "resume", json!({})).await;
    assert_eq!(pair(&state, "t1").await, owned(("absent", "absent")));
    stop(&state, "t1");
}

/// The person's own value stays, whatever the case of its name on Windows, where the names are one variable.
#[tokio::test]
async fn the_profiles_own_value_wins() {
    let spellings: &[&str] = if cfg!(windows) {
        &["TERMINAL_BACKGROUND", "Terminal_Background", "terminal_background"]
    } else {
        &["TERMINAL_BACKGROUND"]
    };
    for name in spellings {
        let home = tempfile::tempdir().unwrap();
        let mut shell = values();
        shell.env = vec![(name.to_string(), "mine".into())];
        let state = state_of(home.path(), shell);
        let app = router(state.clone());
        let tab = create(&app, json!({ "terminal_background": DARK, "color_scheme": "dark" })).await;
        assert_eq!(pair(&state, &tab).await, owned(("mine", "15;0")), "{name}");
        stop(&state, &tab);
    }
}

/// A WSL profile that runs the fake agent, so no distro starts: `wsl.exe` hands a distro only what `WSLENV` names, by
/// its exact spelling, and gives it an empty variable for a name that isn't set.
#[tokio::test]
async fn a_wsl_tab_names_the_variable_after_the_persons_own_wslenv() {
    let wsl = |env: &[(&str, &str)]| {
        let mut shell = profile("env-value", &["TERMINAL_BACKGROUND", "WSLENV", "COLORFGBG"]);
        shell.family = ShellFamily::Wsl;
        shell.env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        shell
    };
    let ours = "TERMINAL_BACKGROUND/u";
    let colour = json!({ "terminal_background": DARK });
    let cases = [
        // The person's entries stay, first and as they are.
        (
            wsl(&[("WSLENV", "MINE/p:")]),
            colour.clone(),
            DARK,
            format!("MINE/p:{ours}"),
        ),
        (wsl(&[("WSLENV", "")]), colour.clone(), DARK, ours.to_string()),
        // No colour, nothing to name.
        (wsl(&[("WSLENV", "MINE/p")]), json!({}), "", "MINE/p".to_string()),
        // The person passes it in already.
        (
            wsl(&[("WSLENV", "TERMINAL_BACKGROUND:MINE")]),
            colour.clone(),
            DARK,
            "TERMINAL_BACKGROUND:MINE".to_string(),
        ),
        // Named only for the way out of the distro, so it still needs the way in.
        (
            wsl(&[("WSLENV", "TERMINAL_BACKGROUND/w")]),
            colour.clone(),
            DARK,
            format!("TERMINAL_BACKGROUND/w:{ours}"),
        ),
        // The person's own value goes in too, with no colour from the window.
        (
            wsl(&[("WSLENV", "MINE"), ("TERMINAL_BACKGROUND", "mine")]),
            json!({}),
            "mine",
            format!("MINE:{ours}"),
        ),
    ];
    for (shell, body, background, wslenv) in cases {
        // Every WSL tab's distro gets these too, colour or not (`force_hyperlink.rs`, `program_status.rs`).
        let wslenv = format!("{wslenv}:FORCE_HYPERLINK/u:AGY_CLI_OSC7501/u:AGY_CLI_OSC7501_MESSAGES/u");
        let home = tempfile::tempdir().unwrap();
        let state = state_of(home.path(), shell)
            .with_default_distro(|| None)
            .with_default_distro_now(|| None)
            .with_running_distros(Vec::new);
        let app = router(state.clone());
        let tab = create(&app, body).await;
        let (value, _) = pair(&state, &tab).await;
        assert_eq!(
            (value.as_str(), printed(&state, &tab, "WSLENV").await),
            (background, wslenv)
        );
        stop(&state, &tab);
    }
}

/// `WSLENV` finds a variable by its exact spelling, so the person's other spelling of the name can't stay: the distro
/// would get an empty variable for theirs.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_profiles_other_spelling_reaches_the_distro_under_the_name_it_is_read_by() {
    use stackade_core::pty::Session;
    static NAMES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
    let home = tempfile::tempdir().unwrap();
    let mut shell = values();
    shell.family = ShellFamily::Wsl;
    shell.env = vec![("Terminal_Background".into(), "mine".into())];
    let state = state_of(home.path(), shell)
        .with_default_distro(|| None)
        .with_default_distro_now(|| None)
        .with_running_distros(Vec::new)
        // Only an administrator start shows the test the names as the pty takes them.
        .with_elevated_spawner(std::sync::Arc::new(|id, spec| {
            *NAMES.lock().unwrap() = spec.env.clone();
            Session::spawn_marked_elevated_for_tests(id, spec)
        }));
    let body = sized(json!({ "elevated": true, "terminal_background": DARK }));
    let door = state.trusted_for_tests();
    let tab = door.create(serde_json::from_value(body).unwrap()).await.unwrap().tab_id;
    let env = NAMES.lock().unwrap().clone();
    let last = env
        .iter()
        .rev()
        .find(|(name, _)| name.eq_ignore_ascii_case("TERMINAL_BACKGROUND"));
    assert_eq!(last, Some(&("TERMINAL_BACKGROUND".to_string(), "mine".to_string())));
    stop(&state, &tab);
}

/// A caller without the token starts nothing, whatever colour it sends.
#[tokio::test]
async fn a_start_with_a_colour_still_needs_the_token() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), values());
    let req = Request::builder()
        .method("POST")
        .uri("/v1/sessions")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(sized(json!({ "terminal_background": DARK })).to_string()))
        .unwrap();
    let res = router(state.clone()).oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(state.live_session_count(), 0);
}
