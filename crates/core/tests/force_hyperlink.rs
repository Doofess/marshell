//! Every shell StackADE starts has `FORCE_HYPERLINK=1` (#704), so a program that doesn't know StackADE draws a link as its
//! label; the person's own value wins. The shells are the fake agent, which prints what it was given. The person's
//! Windows environment is `pty::session`'s to test: a test here would change the whole process's.

mod common;

use axum::body::Body;
use axum::http::{Request, header};
use serde_json::{Value, json};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Profile, ShellFamily};
use std::path::Path;
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5572;

/// The profile `shell`, whose program prints the values of `names` and stays, with the variables `env` of its own.
fn profile(family: ShellFamily, names: &[&str], env: &[(&str, &str)]) -> Profile {
    let mut command = vec![env!("CARGO_BIN_EXE_fake-agent").to_string(), "env-value".to_string()];
    command.extend(names.iter().map(|n| n.to_string()));
    let mut shell = common::family_profile("shell", command, family);
    shell.env = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    shell
}

fn plain() -> Profile {
    profile(ShellFamily::Posix, &["FORCE_HYPERLINK"], &[])
}

fn state_of(home: &Path, shell: Profile) -> AppState {
    // The tests may run in a terminal that sets it, a StackADE tab among them.
    static UNSET: std::sync::Once = std::sync::Once::new();
    UNSET.call_once(|| unsafe { std::env::remove_var("FORCE_HYPERLINK") });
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

/// `{cols, rows}` with `extra`'s fields. No request here says a colour: this variable doesn't wait for the window's.
fn sized(extra: Value) -> Value {
    let mut body = json!({ "cols": 120, "rows": 24 });
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

/// The tab that a POST to `path` starts.
async fn started(app: &axum::Router, path: &str, extra: Value) -> String {
    let started = call(app, "POST", path, Some(sized(extra))).await;
    started["tab_id"].as_str().unwrap().to_string()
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

async fn value(state: &AppState, tab: &str) -> String {
    printed(state, tab, "FORCE_HYPERLINK").await
}

fn stop(state: &AppState, tab: &str) {
    if let Some(session) = state.remove_session(tab) {
        session.force_kill();
    }
}

/// The token's route, as the CLI and the window use it, and each way the tab's shell starts again.
#[tokio::test]
async fn a_tab_from_its_first_shell_to_its_last() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), plain());
    let app = router(state.clone());
    let shell = started(&app, "/v1/sessions", json!({})).await;
    assert_eq!(value(&state, &shell).await, "1", "a shell");
    stop(&state, &shell);

    let tab = started(&app, "/v1/sessions", json!({ "agent": "claude" })).await;
    assert_eq!(value(&state, &tab).await, "1", "a launched harness");
    let restart = Some(sized(json!({ "mode": "plan" })));
    call(&app, "POST", &format!("/v1/sessions/{tab}/restart"), restart).await;
    assert_eq!(value(&state, &tab).await, "1", "a Restart");
    call(&app, "DELETE", &format!("/v1/sessions/{tab}"), None).await;
    let tab = started(&app, "/v1/sessions/reopen", json!({ "tab_id": tab })).await;
    assert_eq!(value(&state, &tab).await, "1", "a reopened tab");
    stop(&state, &tab);
}

#[tokio::test]
async fn a_resume_after_an_app_restart() {
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let layout = json!({
        "version": 1,
        "tabs": [{ "tab_id": "t_old", "name": "old", "agent": null, "profile_id": "shell",
                   "cwd": work.path().to_string_lossy() }],
        "view": { "panes": [null], "arrangement": null, "ratios": [], "active": 0, "zoomed": null,
                  "sidebar": "expanded", "sidebar_width": 280, "shell_hidden": false, "grouped": false },
        "launcher": {}
    });
    std::fs::write(home.path().join("layout.json"), layout.to_string()).unwrap();
    let state = state_of(home.path(), plain());
    let app = router(state.clone());
    call(&app, "POST", "/v1/sessions/t_old/resume", Some(sized(json!({})))).await;
    assert_eq!(value(&state, "t_old").await, "1");
    stop(&state, "t_old");
}

#[tokio::test]
async fn the_sidebar_shell() {
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), plain());
    let app = router(state.clone());
    let body = json!({ "cwd": home.path().to_string_lossy() });
    let tab = started(&app, "/v1/shell-panel", body).await;
    assert_eq!(value(&state, &tab).await, "1");
    stop(&state, &tab);
}

/// The person's own value stays, whatever the case of its name on Windows, where the names are one variable.
#[tokio::test]
async fn the_profiles_own_value_wins() {
    let spellings: &[&str] = if cfg!(windows) {
        &["FORCE_HYPERLINK", "Force_Hyperlink", "force_hyperlink"]
    } else {
        &["FORCE_HYPERLINK"]
    };
    for name in spellings {
        let home = tempfile::tempdir().unwrap();
        let shell = profile(ShellFamily::Posix, &["FORCE_HYPERLINK"], &[(name, "0")]);
        let state = state_of(home.path(), shell);
        let app = router(state.clone());
        let tab = started(&app, "/v1/sessions", json!({})).await;
        assert_eq!(value(&state, &tab).await, "0", "{name}");
        stop(&state, &tab);
    }
}

/// A WSL profile that runs the fake agent, so no distro starts: `wsl.exe` hands a distro only what `WSLENV` names, by
/// its exact spelling.
#[tokio::test]
async fn a_wsl_tab_names_it_after_the_persons_own_wslenv() {
    type Env = &'static [(&'static str, &'static str)];
    let cases: [(Env, &str, &str); 4] = [
        (&[("WSLENV", "MINE/p")], "1", "MINE/p:FORCE_HYPERLINK/u"),
        // Their own value goes in too.
        (
            &[("WSLENV", "MINE/p"), ("FORCE_HYPERLINK", "0")],
            "0",
            "MINE/p:FORCE_HYPERLINK/u",
        ),
        // They pass it in already.
        (
            &[("WSLENV", "FORCE_HYPERLINK:MINE"), ("FORCE_HYPERLINK", "0")],
            "0",
            "FORCE_HYPERLINK:MINE",
        ),
        // Named only for the way out of the distro, so it still needs the way in.
        (
            &[("WSLENV", "FORCE_HYPERLINK/w")],
            "1",
            "FORCE_HYPERLINK/w:FORCE_HYPERLINK/u",
        ),
    ];
    for (env, want, wslenv) in cases {
        let home = tempfile::tempdir().unwrap();
        let shell = profile(ShellFamily::Wsl, &["FORCE_HYPERLINK", "WSLENV"], env);
        let state = state_of(home.path(), shell)
            .with_default_distro(|| None)
            .with_default_distro_now(|| None)
            .with_running_distros(Vec::new);
        let app = router(state.clone());
        let tab = started(&app, "/v1/sessions", json!({})).await;
        // Antigravity's switch follows (`program_status.rs`).
        let reports = "AGY_CLI_OSC7501/u:AGY_CLI_OSC7501_MESSAGES/u";
        assert_eq!(printed(&state, &tab, "WSLENV").await, format!("{wslenv}:{reports}"));
        assert_eq!(value(&state, &tab).await, want, "{wslenv}");
        stop(&state, &tab);
    }
}

/// An administrator tab: the helper runs exactly the environment the core hands it (`child_env`), which has the same
/// steps as the local pty, where the spec runs here.
#[cfg(windows)]
#[tokio::test]
async fn an_administrator_tab() {
    use stackade_core::pty::Session;
    let home = tempfile::tempdir().unwrap();
    let state = state_of(home.path(), plain()).with_elevated_spawner(std::sync::Arc::new(|id, spec| {
        Session::spawn_marked_elevated_for_tests(id, spec)
    }));
    let body = sized(json!({ "elevated": true }));
    let door = state.trusted_for_tests();
    let tab = door.create(serde_json::from_value(body).unwrap()).await.unwrap().tab_id;
    assert_eq!(value(&state, &tab).await, "1");
    stop(&state, &tab);
}

/// A repo's `run` script.
#[cfg(windows)]
#[tokio::test]
async fn a_repos_script() {
    let home = tempfile::tempdir().unwrap();
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    let script = r#"Write-Output "FORCE_HYPERLINK=$env:FORCE_HYPERLINK""#;
    std::fs::write(repo.path().join("stackade.json"), json!({ "run": script }).to_string()).unwrap();
    let state = state_of(home.path(), plain());
    let app = router(state.clone());
    let cwd = repo.path().to_string_lossy().into_owned();
    let query: String = cwd.bytes().map(|b| format!("%{b:02X}")).collect();
    let hash = call(&app, "GET", &format!("/v1/scripts?cwd={query}"), None).await["hash"].clone();
    let allow = Some(json!({ "cwd": cwd, "hash": hash }));
    call(&app, "POST", "/v1/scripts/allow", allow).await;
    let body = json!({ "cwd": cwd, "script": "run", "hash": hash });
    let tab = started(&app, "/v1/scripts/run", body).await;
    assert_eq!(value(&state, &tab).await, "1");
    stop(&state, &tab);
}
