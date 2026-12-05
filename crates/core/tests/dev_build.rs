//! A dev build refuses to write the real CLI configs (#307). The app tells the core it is a dev build when it starts
//! it (`CoreConfig::dev_build`); these tests switch dev mode on and off themselves, since every test is a debug build.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::config::guard::DevFence;
use marshell_core::config::preview::DEV_BUILD_DETAIL;
use marshell_core::projects::canonical;
use marshell_core::server::{AppState, router};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5557;

/// A Marshell home and a stand-in profile with Claude Code's settings file in it, the state pointed at that file.
fn state(root: &Path) -> (AppState, PathBuf) {
    let home = root.join("home");
    let settings = root.join("me").join(".claude").join("settings.json");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(&settings, "{\n  \"model\": \"opus\"\n}\n").unwrap();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_claude_settings(settings.clone());
    (st, settings)
}

async fn post(app: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let req = Request::builder()
        .method("POST")
        .uri(uri)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 22).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// Set up for Claude Code in a dev build: the settings file is refused with the reason the card shows, and nothing is
/// written. The same Set up without dev mode plans the file.
#[tokio::test]
async fn set_up_in_a_dev_build_names_why_it_wont_write_the_real_settings() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let want = json!({"status": true, "statusline": true});

    let (release, _) = state(&root.join("release"));
    let (status, preview) = post(&router(release), "/v1/agents/claude/hooks/plan", want.clone()).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["can_apply"], true, "{preview}");

    let (dev, settings) = state(&root.join("dev"));
    let before = std::fs::read(&settings).unwrap();
    let dev = dev.with_dev_fence(DevFence {
        profile: Some(root.join("dev").join("me")),
        scratch_profile: None,
        claude_settings: None,
        real_named: Vec::new(),
    });
    let (status, preview) = post(&router(dev), "/v1/agents/claude/hooks/plan", want).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["can_apply"], false, "{preview}");
    let file = &preview["files"][0];
    assert_eq!(file["status"]["kind"], "refused", "{preview}");
    assert_eq!(file["status"]["detail"], DEV_BUILD_DETAIL, "{preview}");
    assert_eq!(std::fs::read(&settings).unwrap(), before);
}

async fn start_core(home: &Path, dev_build: bool) -> marshell_core::server::RunningCore {
    marshell_core::server::start(marshell_core::server::CoreConfig {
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
        dev_build,
        dev_scratch_home: false,
    })
    .await
    .unwrap()
}

/// Calls the running core's API on its own port, off the async threads: a POST of `body`, or a GET without one.
async fn call(core: &marshell_core::server::RunningCore, path: &str, body: Option<Value>) -> Value {
    let url = format!("http://127.0.0.1:{}{path}", core.endpoint.port);
    let token = core.endpoint.token.clone();
    tokio::task::spawn_blocking(move || {
        let auth = format!("Bearer {token}");
        let mut res = match body {
            Some(body) => ureq::post(&url).header("Authorization", &auth).send_json(body).unwrap(),
            None => ureq::get(&url).header("Authorization", &auth).call().unwrap(),
        };
        res.body_mut().read_json::<Value>().unwrap()
    })
    .await
    .unwrap()
}

/// The real profile, as the core of each build sees it. Nothing under it is read or written: every file asked about
/// doesn't exist.
#[tokio::test]
async fn the_core_is_fenced_only_when_the_app_starts_it_as_a_dev_build() {
    let Some(profile) = dirs::home_dir() else {
        return;
    };
    let absent = profile
        .join(format!("marshell-307-absent-{}", std::process::id()))
        .join("x.json");
    assert!(!absent.exists());
    let query = format!("/v1/config/file?path={}", urlencode(&absent.to_string_lossy()));

    let home = tempfile::tempdir().unwrap();
    let release = start_core(home.path(), false).await;
    let file = call(&release, &query, None).await;
    assert_eq!(file["exists"], false, "{file}");
    assert_eq!(
        file.get("refused"),
        None,
        "a release build writes the profile as before: {file}"
    );
    release.shutdown();

    let home = tempfile::tempdir().unwrap();
    let dev = start_core(home.path(), true).await;
    let file = call(&dev, &query, None).await;
    assert_eq!(file["refused"], "outsideAllowed", "{file}");
    // A file in the real `.claude` that doesn't exist, so a regression never reads or prints the real settings.
    let settings = profile
        .join(".claude")
        .join(format!("marshell-307-absent-{}", std::process::id()))
        .join("settings.json");
    assert!(!settings.exists());
    let change = json!({
        "title": "t",
        "reason": "r",
        "edits": [{
            "path": settings.to_string_lossy(),
            "scope": "user",
            "op": {"kind": "jsonSet", "pointer": "/x", "value": "1"},
            "applies": "newSessions",
        }],
    });
    let preview = call(&dev, "/v1/config/preview", Some(change)).await;
    assert_eq!(preview["files"][0]["status"]["kind"], "refused", "{preview}");
    assert_eq!(preview["files"][0]["status"]["detail"], DEV_BUILD_DETAIL, "{preview}");
    dev.shutdown();
}

fn urlencode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}
