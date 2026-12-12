//! The attachments API: a region's PNG saved under the session, and the reference the agent is told.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::pty::Session;
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{AttachmentSaved, Profile, ShellFamily};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const ORIGIN: &str = "http://tauri.localhost";
const SIGNATURE: [u8; 8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];

fn profile(id: &str, command: Vec<String>) -> Profile {
    common::family_profile(id, command, ShellFamily::Posix)
}

fn state_in(home: &Path) -> AppState {
    let fake = env!("CARGO_BIN_EXE_fake-agent");
    let profiles = vec![profile("sleeper", vec![fake.into(), "sleep".into()])];
    AppState::new(TOKEN.into(), PORT, vec![ORIGIN.into()], home.to_path_buf(), profiles)
}

fn request(method: &str, path: &str, body: Option<serde_json::Value>) -> Request<Body> {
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

async fn call(
    app: &axum::Router,
    method: &str,
    path: &str,
    body: Option<serde_json::Value>,
) -> axum::response::Response {
    app.clone().oneshot(request(method, path, body)).await.unwrap()
}

async fn post_png(app: &axum::Router, tab: &str, bytes: Vec<u8>) -> axum::response::Response {
    let req = Request::builder()
        .method("POST")
        .uri(format!("/v1/sessions/{tab}/attachments"))
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "image/png")
        .body(Body::from(bytes))
        .unwrap();
    app.clone().oneshot(req).await.unwrap()
}

async fn saved(res: axum::response::Response) -> AttachmentSaved {
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

async fn session(app: &axum::Router, cwd: &Path) -> String {
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "sleeper", "cwd": cwd.to_string_lossy(), "agent": null,
    });
    let res = call(app, "POST", "/v1/sessions", Some(body)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    json["tab_id"].as_str().unwrap().to_string()
}

fn png_body(rest: &[u8]) -> Vec<u8> {
    let mut body = SIGNATURE.to_vec();
    body.extend_from_slice(rest);
    body
}

struct Setup {
    _home: tempfile::TempDir,
    dir: tempfile::TempDir,
    app: axum::Router,
}

fn setup() -> Setup {
    let home = tempfile::tempdir().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let app = router(state_in(home.path()));
    Setup { _home: home, dir, app }
}

#[tokio::test]
async fn saves_a_png_under_the_tab_and_returns_its_reference() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let body = png_body(b"rest");
    let res = post_png(&s.app, &tab, body.clone()).await;
    assert_eq!(res.status(), StatusCode::OK);
    let out = saved(res).await;
    let path = Path::new(&out.path);
    assert!(path.exists());
    let tail = format!("attachments/{tab}/{}", out.name);
    assert!(
        out.path.replace('\\', "/").ends_with(&tail),
        "{} should end with {tail}",
        out.path
    );
    let stem = out.name.strip_suffix(".png").expect("a .png name");
    let mut parts = stem.splitn(2, '-');
    assert!(parts.next().unwrap().chars().all(|c| c.is_ascii_digit()));
    assert!(parts.next().is_none_or(|n| n.chars().all(|c| c.is_ascii_digit())));
    assert_eq!(std::fs::read(path).unwrap(), body);
    assert_eq!(out.reference, format!("\"{}\"", out.path));
}

#[tokio::test]
async fn two_saves_in_the_same_millisecond_get_two_names() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let a = saved(post_png(&s.app, &tab, png_body(b"one")).await).await;
    let b = saved(post_png(&s.app, &tab, png_body(b"two")).await).await;
    assert_ne!(a.name, b.name);
    assert_eq!(std::fs::read(&a.path).unwrap(), png_body(b"one"));
    assert_eq!(std::fs::read(&b.path).unwrap(), png_body(b"two"));
}

#[tokio::test]
async fn refuses_what_isnt_a_png() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let res = post_png(&s.app, &tab, b"GIF89a..".to_vec()).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn refuses_an_unknown_tab() {
    let s = setup();
    let res = post_png(&s.app, "nope", png_body(b"rest")).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn refuses_a_body_over_20_mb() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let mut body = SIGNATURE.to_vec();
    body.resize(20 * 1024 * 1024 + 1, 0);
    let res = post_png(&s.app, &tab, body).await;
    assert_eq!(res.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

async fn paste(app: &axum::Router, tab: &str, attachment: &str, text: &str) -> axum::response::Response {
    let body = serde_json::json!({ "attachment": attachment, "text": text });
    call(app, "POST", &format!("/v1/sessions/{tab}/paste"), Some(body)).await
}

#[tokio::test]
async fn paste_refuses_a_name_that_isnt_a_saved_attachment() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    for name in ["../x.png", "a.txt", "1.png"] {
        let res = paste(&s.app, &tab, name, "hi").await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{name}");
    }
}

#[tokio::test]
async fn paste_refuses_a_comment_with_a_line_break() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let out = saved(post_png(&s.app, &tab, png_body(b"rest")).await).await;
    let res = paste(&s.app, &tab, &out.name, "a\nb").await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn paste_of_a_saved_attachment_is_accepted() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let out = saved(post_png(&s.app, &tab, png_body(b"rest")).await).await;
    let res = paste(&s.app, &tab, &out.name, "x.pdf, page 1: is this right?").await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = paste(&s.app, &tab, &out.name, "").await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn paste_into_a_paused_session_is_refused() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let out = saved(post_png(&s.app, &tab, png_body(b"rest")).await).await;
    let res = call(&s.app, "POST", &format!("/v1/sessions/{tab}/pause"), None).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = paste(&s.app, &tab, &out.name, "hi").await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn paste_to_an_unknown_tab_is_refused() {
    let s = setup();
    let res = paste(&s.app, "nope", "1.png", "hi").await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

/// Whether the fresh reading below finds Grok Build in front of the tab's shell, as one does right after the person
/// typed `grok`, before the watcher's next reading. Each route's test has its own, since tests run side by side.
static GROK_IN_FRONT_OF_PASTE: AtomicBool = AtomicBool::new(true);
static GROK_IN_FRONT_OF_PATHS: AtomicBool = AtomicBool::new(true);

fn grok_when_paste(_: &marshell_core::agents::manifest::Agents, _: &Session) -> Option<Option<String>> {
    Some(GROK_IN_FRONT_OF_PASTE.load(Ordering::SeqCst).then(|| "grok".into()))
}

fn grok_when_paths(_: &marshell_core::agents::manifest::Agents, _: &Session) -> Option<Option<String>> {
    Some(GROK_IN_FRONT_OF_PATHS.load(Ordering::SeqCst).then(|| "grok".into()))
}

/// What #464's seam answers a request to type into a recognised harness: its sentence, named by its program.
const GROK_REFUSAL: &str = "Marshell can't tell when it is safe to type into Grok Build, so it types nothing there.";

/// Whether the capturing program got no byte, after a pause long enough for a write to have reached it.
async fn nothing_typed(log: &Path) -> bool {
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    std::fs::read(log).unwrap_or_default().is_empty()
}

/// A refusal carries its reason as `{"reason": ...}`, with 409.
async fn refused_as_grok(res: axum::response::Response) {
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let body: serde_json::Value = serde_json::from_str(&body_text(res).await).unwrap();
    assert_eq!(body["reason"], GROK_REFUSAL);
}

/// #508: a tab whose shell has Grok Build in front, read fresh right before the write, is never typed into by a paste:
/// Grok's permission card takes any digit as its answer. With Grok gone, the same request types as it always did.
#[tokio::test]
async fn paste_never_types_into_a_recognised_harness_a_fresh_read_finds_in_front() {
    let s = setup();
    GROK_IN_FRONT_OF_PASTE.store(true, Ordering::SeqCst);
    let (app, tab, log) = common::capturing_with(s.dir.path(), s._home.path(), ShellFamily::Posix, |st| {
        st.with_foreground_reader(grok_when_paste)
    })
    .await;
    let out = saved(post_png(&app, &tab, png_body(b"rest")).await).await;
    refused_as_grok(paste(&app, &tab, &out.name, "1").await).await;
    assert!(nothing_typed(&log).await, "the paste reached the program");
    // The same request with nothing recognised in front is typed, so the log and the route both work.
    GROK_IN_FRONT_OF_PASTE.store(false, Ordering::SeqCst);
    assert_eq!(paste(&app, &tab, &out.name, "1").await.status(), StatusCode::NO_CONTENT);
    let typed = common::typed(&log, 1).await;
    assert!(String::from_utf8_lossy(&typed).contains(&out.path));
}

/// #508, as above for dropped files and folders.
#[tokio::test]
async fn paste_paths_never_types_into_a_recognised_harness_a_fresh_read_finds_in_front() {
    let s = setup();
    GROK_IN_FRONT_OF_PATHS.store(true, Ordering::SeqCst);
    let (app, tab, log) = common::capturing_with(s.dir.path(), s._home.path(), ShellFamily::Posix, |st| {
        st.with_foreground_reader(grok_when_paths)
    })
    .await;
    let a = file_in(s.dir.path(), "a.txt");
    refused_as_grok(paste_paths(&app, &tab, std::slice::from_ref(&a)).await).await;
    assert!(nothing_typed(&log).await, "the paths reached the program");
    GROK_IN_FRONT_OF_PATHS.store(false, Ordering::SeqCst);
    let res = paste_paths(&app, &tab, std::slice::from_ref(&a)).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let typed = common::typed(&log, 1).await;
    assert!(String::from_utf8_lossy(&typed).contains(&a));
}

async fn paste_paths(app: &axum::Router, tab: &str, paths: &[String]) -> axum::response::Response {
    let body = serde_json::json!({ "paths": paths });
    call(app, "POST", &format!("/v1/sessions/{tab}/paste-paths"), Some(body)).await
}

fn file_in(dir: &Path, name: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, b"x").unwrap();
    path.to_string_lossy().into_owned()
}

/// A session whose program turns bracketed paste on and appends every byte typed to it to a file.
/// Returns the router, the tab and that file.
async fn capturing(s: &Setup) -> (axum::Router, String, std::path::PathBuf) {
    common::capturing_in(s.dir.path(), s._home.path(), ShellFamily::Posix).await
}

#[tokio::test]
async fn pastes_each_path_as_its_own_bracketed_paste() {
    let s = setup();
    let (app, tab, log) = capturing(&s).await;
    let a = file_in(s.dir.path(), "my file.txt");
    let b = file_in(s.dir.path(), "r\u{e9}sum\u{e9} \u{65e5}\u{672c}.txt");
    let res = paste_paths(&app, &tab, &[a.clone(), b.clone()]).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    // The last space keeps the next drop apart from this one.
    let expected = format!("\x1b[200~\"{a}\"\x1b[201~\x1b[200~ \x1b[201~\x1b[200~\"{b}\"\x1b[201~\x1b[200~ \x1b[201~")
        .into_bytes();
    let got = common::typed(&log, expected.len()).await;
    assert_eq!(String::from_utf8_lossy(&got), String::from_utf8_lossy(&expected));
    assert!(!got.contains(&b'\r') && !got.contains(&b'\n'));
}

#[tokio::test]
async fn pastes_a_name_powershell_would_expand_in_single_quotes() {
    let s = setup();
    let (app, tab, log) = common::capturing_in(s.dir.path(), s._home.path(), ShellFamily::PowerShell).await;
    let a = file_in(s.dir.path(), "a$(calc)'b.txt");
    let res = paste_paths(&app, &tab, std::slice::from_ref(&a)).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let quoted = format!("'{}'", a.replace('\'', "''"));
    let expected = format!("\x1b[200~{quoted}\x1b[201~\x1b[200~ \x1b[201~").into_bytes();
    let got = common::typed(&log, expected.len()).await;
    assert_eq!(String::from_utf8_lossy(&got), String::from_utf8_lossy(&expected));
}

#[cfg(windows)]
#[tokio::test]
async fn pastes_a_unc_path() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let unc = format!(r"\\?\{}", file_in(s.dir.path(), "x.txt"));
    let res = paste_paths(&s.app, &tab, &[unc]).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}

async fn body_text(res: axum::response::Response) -> String {
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn pastes_a_folder_path() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let folder = s.dir.path().to_string_lossy().into_owned();
    let res = paste_paths(&s.app, &tab, &[folder]).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn refuses_a_relative_path() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    for relative in ["notes/todo.txt", r"\notes\todo.txt", r"C:notes\todo.txt"] {
        let res = paste_paths(&s.app, &tab, &[relative.into()]).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{relative}");
        assert_eq!(body_text(res).await, format!("{relative} can't be pasted."));
    }
}

#[tokio::test]
async fn refuses_a_missing_path() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let missing = s.dir.path().join("nope.txt").to_string_lossy().into_owned();
    let res = paste_paths(&s.app, &tab, &[missing]).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    assert_eq!(&bytes[..], b"That path doesn't exist.");
}

#[tokio::test]
async fn refuses_an_empty_list() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let res = paste_paths(&s.app, &tab, &[]).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn refuses_33_paths() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let one = s.dir.path().to_string_lossy().into_owned();
    let res = paste_paths(&s.app, &tab, &vec![one.clone(); 32]).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = paste_paths(&s.app, &tab, &vec![one; 33]).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn refuses_a_path_with_a_quote_or_control_char() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let base = s.dir.path().to_string_lossy().into_owned();
    for bad in ["a\"b", "a\nb", "a\rb", "a\x1b[201~b", "a\x7fb", "a\u{9b}b"] {
        let path = format!("{base}{}{bad}", std::path::MAIN_SEPARATOR);
        let res = paste_paths(&s.app, &tab, std::slice::from_ref(&path)).await;
        assert_eq!(res.status(), StatusCode::BAD_REQUEST, "{bad:?}");
        assert_eq!(body_text(res).await, format!("{path} can't be pasted."), "{bad:?}");
    }
}

#[tokio::test]
async fn refuses_paths_for_a_paused_session() {
    let s = setup();
    let tab = session(&s.app, s.dir.path()).await;
    let res = call(&s.app, "POST", &format!("/v1/sessions/{tab}/pause"), None).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let res = paste_paths(&s.app, &tab, &[s.dir.path().to_string_lossy().into_owned()]).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn refuses_paths_for_an_unknown_tab() {
    let s = setup();
    let res = paste_paths(&s.app, "nope", &[s.dir.path().to_string_lossy().into_owned()]).await;
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
}

// ---- A WSL tab: the references name the distro's paths (#467) ----

/// A distro that mounts the Windows drives under `/windir`.
fn windir_conf(_distro: &str) -> std::io::Result<String> {
    Ok("[boot]\nsystemd = true\n[automount]\nroot = /windir/\n".into())
}

/// A WSL tab whose program is `capture-input`: the router, the tab and the file its input lands in. The profile
/// names its distro (`-d Ubuntu`) and `wsl.conf` is read through `conf`, so no test asks `wsl.exe`.
async fn wsl_tab(s: &Setup, conf: fn(&str) -> std::io::Result<String>) -> (axum::Router, String, std::path::PathBuf) {
    wsl_tab_of(s, conf, &["-d", "Ubuntu"], |_| false).await
}

/// `wsl_tab` with `more` after the program's own arguments, and `remote` telling which drives are network drives. A
/// profile that names no distro (`more` empty) has the default distro looked up, which here finds none, and the distro's
/// own host name is never asked: no test asks `wsl.exe`, and none needs a real mapped drive.
async fn wsl_tab_of(
    s: &Setup,
    conf: fn(&str) -> std::io::Result<String>,
    more: &[&str],
    remote: fn(char) -> bool,
) -> (axum::Router, String, std::path::PathBuf) {
    let (_state, app, tab, log) = wsl_tab_in(s, conf, more, remote, std::time::Duration::from_secs(8)).await;
    (app, tab, log)
}

/// `wsl_tab_of` that also gives the state, and takes how long a `wsl.conf` read may take.
async fn wsl_tab_in(
    s: &Setup,
    conf: fn(&str) -> std::io::Result<String>,
    more: &[&str],
    remote: fn(char) -> bool,
    conf_timeout: std::time::Duration,
) -> (AppState, axum::Router, String, std::path::PathBuf) {
    let log = s.dir.path().join("typed.log");
    let mut command = vec![
        env!("CARGO_BIN_EXE_fake-agent").into(),
        "capture-input".into(),
        log.to_string_lossy().into_owned(),
    ];
    command.extend(more.iter().map(|m| m.to_string()));
    let state = AppState::new(
        TOKEN.into(),
        PORT,
        vec![ORIGIN.into()],
        s._home.path().to_path_buf(),
        vec![common::family_profile("wsl", command, ShellFamily::Wsl)],
    )
    .with_wsl_conf(conf)
    .with_wsl_conf_timeout(conf_timeout)
    .with_default_distro(|| None)
    .with_drive_is_remote(remote)
    .with_wsl_host(|_| None);
    let app = router(state.clone());
    let body = serde_json::json!({
        "cols": 80, "rows": 24, "profile_id": "wsl", "cwd": s.dir.path().to_string_lossy(), "agent": null,
    });
    let res = call(&app, "POST", "/v1/sessions", Some(body)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let tab = json["tab_id"].as_str().unwrap().to_string();
    let session = state.session(&tab).unwrap();
    for _ in 0..200 {
        if session.bracketed_paste() {
            return (state, app, tab, log);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the program never turned bracketed paste on");
}

/// `windows` (a path on a drive) as a distro that mounts drives under `root` sees it.
#[cfg(windows)]
fn under(root: &str, windows: &str) -> String {
    let (drive, rest) = windows.split_at(2);
    format!("{root}/{}{}", drive[..1].to_lowercase(), rest.replace('\\', "/"))
}

#[cfg(windows)]
#[tokio::test]
async fn a_dropped_file_is_typed_into_a_wsl_tab_as_the_distro_sees_it() {
    let s = setup();
    let (app, tab, log) = wsl_tab(&s, windir_conf).await;
    let a = file_in(s.dir.path(), "my file.txt");
    let res = paste_paths(&app, &tab, std::slice::from_ref(&a)).await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let want = format!("\x1b[200~\"{}\"\x1b[201~\x1b[200~ \x1b[201~", under("/windir", &a));
    let got = common::typed(&log, want.len()).await;
    assert_eq!(String::from_utf8_lossy(&got), want);
}

#[cfg(windows)]
#[tokio::test]
async fn a_region_is_saved_with_a_reference_in_the_distros_path_and_pasted_with_it() {
    let s = setup();
    let (app, tab, log) = wsl_tab(&s, windir_conf).await;
    let out = saved(post_png(&app, &tab, png_body(b"rest")).await).await;
    // The file is where Windows has it; what the agent is told is where the distro has it.
    assert!(Path::new(&out.path).exists());
    assert_eq!(out.reference, format!("\"{}\"", under("/windir", &out.path)));
    let res = paste(&app, &tab, &out.name, "x.pdf, page 1").await;
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
    let want = format!("\x1b[200~{}\x1b[201~\x1b[200~ x.pdf, page 1\x1b[201~", out.reference);
    let got = common::typed(&log, want.len()).await;
    assert_eq!(String::from_utf8_lossy(&got), want);
}

#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tab_without_a_wsl_conf_mounts_drives_under_mnt() {
    let s = setup();
    let (app, tab, _log) = wsl_tab(&s, |_| Err(std::io::ErrorKind::NotFound.into())).await;
    let out = saved(post_png(&app, &tab, png_body(b"rest")).await).await;
    assert_eq!(out.reference, format!("\"{}\"", under("/mnt", &out.path)));
}

#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tab_reads_its_wsl_conf_once() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let s = setup();
    let (app, tab, _log) = wsl_tab(&s, |distro| {
        assert_eq!(distro, "Ubuntu");
        READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        windir_conf(distro)
    })
    .await;
    for _ in 0..3 {
        saved(post_png(&app, &tab, png_body(b"rest")).await).await;
    }
    assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[cfg(windows)]
#[tokio::test]
async fn a_file_the_distro_cant_open_is_skipped_with_its_reason_and_the_rest_is_typed() {
    let s = setup();
    let (app, tab, log) = wsl_tab(&s, windir_conf).await;
    let ok = file_in(s.dir.path(), "ok.txt");
    let other = r"\\wsl.localhost\Debian\home\me\a.txt".to_string();
    let net = r"\\server\share\b.txt".to_string();
    let res = paste_paths(&app, &tab, &[other.clone(), ok.clone(), net.clone()]).await;
    assert_eq!(res.status(), StatusCode::OK);
    let reply: marshell_protocol::api::PastePathsSkipped = serde_json::from_str(&body_text(res).await).unwrap();
    let skipped: Vec<(String, String)> = reply.skipped.into_iter().map(|s| (s.path, s.reason)).collect();
    assert_eq!(
        skipped,
        [
            (
                other.clone(),
                format!("{other} is in the WSL distro Debian, which Ubuntu can't open.")
            ),
            (
                net.clone(),
                format!("{net} is on a network share, which Ubuntu can't open.")
            ),
        ]
    );
    let want = format!("\x1b[200~\"{}\"\x1b[201~\x1b[200~ \x1b[201~", under("/windir", &ok));
    let got = common::typed(&log, want.len()).await;
    assert_eq!(String::from_utf8_lossy(&got), want);
}

#[cfg(windows)]
#[tokio::test]
async fn a_drop_of_only_files_the_distro_cant_open_types_nothing_and_says_why() {
    let s = setup();
    let (app, tab, log) = wsl_tab(&s, windir_conf).await;
    let net = r"\\server\share\b.txt".to_string();
    let res = paste_paths(&app, &tab, std::slice::from_ref(&net)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body_text(res).await,
        format!("{net} is on a network share, which Ubuntu can't open.")
    );
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(std::fs::read(&log).unwrap_or_default().is_empty());
}

const NO_DISTRO: &str = "Marshell can't tell which WSL distro this terminal runs, so it can't write a file's path the way the terminal sees it.";

/// A WSL tab whose distro can't be named refuses a drop once, as a whole, not once per file.
#[cfg(windows)]
#[tokio::test]
async fn a_drop_into_a_wsl_tab_with_no_distro_is_refused_once() {
    let s = setup();
    let (app, tab, log) = wsl_tab_of(&s, windir_conf, &[], |_| false).await;
    let a = file_in(s.dir.path(), "a.txt");
    let b = file_in(s.dir.path(), "b.txt");
    let res = paste_paths(&app, &tab, &[a, b]).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body_text(res).await, NO_DISTRO);
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(std::fs::read(&log).unwrap_or_default().is_empty());
}

#[cfg(windows)]
#[tokio::test]
async fn a_region_for_a_wsl_tab_with_no_distro_is_refused_and_nothing_is_saved() {
    let s = setup();
    let (app, tab, _log) = wsl_tab_of(&s, windir_conf, &[], |_| false).await;
    let res = post_png(&app, &tab, png_body(b"rest")).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body_text(res).await, NO_DISTRO);
    assert!(!s._home.path().join("attachments").exists());
}

/// A mount root with a tab, an escape, a quote or a `$` in it would reach the prompt: refused with the reason.
#[cfg(windows)]
#[tokio::test]
async fn a_mount_root_that_cant_be_typed_refuses_every_route() {
    let s = setup();
    let (app, tab, log) = wsl_tab(&s, |_| {
        Ok("[automount]\nroot = /windir\t# drives here\x1b[201~$(id)\n".into())
    })
    .await;
    let a = file_in(s.dir.path(), "a.txt");
    for res in [
        post_png(&app, &tab, png_body(b"rest")).await,
        paste_paths(&app, &tab, &[a]).await,
    ] {
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert!(
            body_text(res)
                .await
                .starts_with("Marshell can't use the drive mount root")
        );
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(std::fs::read(&log).unwrap_or_default().is_empty());
}

/// A `wsl.conf` that can't be read is not "unset": the tab is refused with the reason, and the share is not asked again.
#[cfg(windows)]
#[tokio::test]
async fn an_unreadable_wsl_conf_refuses_with_its_reason_and_is_read_once() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let s = setup();
    let (app, tab, _log) = wsl_tab(&s, |_| {
        READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Err(std::io::ErrorKind::PermissionDenied.into())
    })
    .await;
    for _ in 0..2 {
        let res = post_png(&app, &tab, png_body(b"rest")).await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            body_text(res).await,
            "Marshell couldn't read Ubuntu's wsl.conf, so it can't tell where Ubuntu mounts the Windows drives."
        );
    }
    assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// A file on a mapped network drive is skipped with its reason, not typed as `/mnt/<drive>/...` (the owner's ruling on
/// #467). The drive check is faked: every drive is a network drive here, so the test needs no real mapped one.
#[cfg(windows)]
#[tokio::test]
async fn a_file_on_a_network_drive_is_skipped_in_a_wsl_tab() {
    let s = setup();
    let (app, tab, log) = wsl_tab_of(&s, windir_conf, &["-d", "Ubuntu"], |_| true).await;
    let a = file_in(s.dir.path(), "a.txt");
    let letter = a[..1].to_uppercase();
    let res = paste_paths(&app, &tab, std::slice::from_ref(&a)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        body_text(res).await,
        format!("{a} is on the network drive {letter}:, which Ubuntu can't open.")
    );
    // A region's folder is on that drive too: nothing is saved.
    let res = post_png(&app, &tab, png_body(b"rest")).await;
    assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!s._home.path().join("attachments").exists());
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(std::fs::read(&log).unwrap_or_default().is_empty());
}

/// A share that never answers is refused at the state's timeout, once, not after the share's own time.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_conf_that_never_answers_is_refused_at_the_timeout() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let s = setup();
    let (_state, app, tab, _log) = wsl_tab_in(
        &s,
        |distro| {
            READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_secs(6));
            windir_conf(distro)
        },
        &["-d", "Ubuntu"],
        |_| false,
        std::time::Duration::from_millis(100),
    )
    .await;
    let started = std::time::Instant::now();
    for _ in 0..2 {
        let res = post_png(&app, &tab, png_body(b"rest")).await;
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            body_text(res).await,
            "Marshell couldn't read Ubuntu's wsl.conf, so it can't tell where Ubuntu mounts the Windows drives."
        );
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(4));
    assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// What a tab typed may need Windows to say what a drive is, and a drive that was disconnected may make that wait: it
/// never happens on an async thread. `Handle::block_on` panics in async code and runs on a blocking thread.
#[cfg(windows)]
#[tokio::test]
async fn the_drive_check_runs_off_the_async_threads() {
    static CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static ON_ASYNC: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    fn remote(_: char) -> bool {
        CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if std::panic::catch_unwind(|| tokio::runtime::Handle::current().block_on(async {})).is_err() {
            ON_ASYNC.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        false
    }
    let s = setup();
    let (app, tab, _log) = wsl_tab_of(&s, windir_conf, &["-d", "Ubuntu"], remote).await;
    let a = file_in(s.dir.path(), "a.txt");
    assert_eq!(
        paste_paths(&app, &tab, std::slice::from_ref(&a)).await.status(),
        StatusCode::NO_CONTENT
    );
    let out = saved(post_png(&app, &tab, png_body(b"rest")).await).await;
    assert_eq!(paste(&app, &tab, &out.name, "x").await.status(), StatusCode::NO_CONTENT);
    assert!(CALLS.load(std::sync::atomic::Ordering::SeqCst) >= 4);
    assert_eq!(ON_ASYNC.load(std::sync::atomic::Ordering::SeqCst), 0);
}

const EXITED: &str = "This terminal's program has exited, and Marshell never starts a WSL distro just to ask where it mounts the drives.";

/// Reading `wsl.conf` through the share starts a stopped distro, and a tab whose program has exited may have stopped its
/// distro: such a tab is refused with the reason, and the share is never read (the owner's ruling of 2026-12-08).
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_tab_whose_program_has_exited_is_refused_and_its_wsl_conf_is_not_read() {
    static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let s = setup();
    let (state, app, tab, _log) = wsl_tab_in(
        &s,
        |distro| {
            READS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            windir_conf(distro)
        },
        &["-d", "Ubuntu"],
        |_| false,
        std::time::Duration::from_secs(8),
    )
    .await;
    let session = state.session(&tab).unwrap();
    session.kill();
    for _ in 0..200 {
        if session.has_exited() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(session.has_exited());
    let dir = s._home.path().join("attachments").join(&tab);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("1.png"), b"x").unwrap();
    let a = file_in(s.dir.path(), "a.txt");
    for res in [
        post_png(&app, &tab, png_body(b"rest")).await,
        paste(&app, &tab, "1.png", "x").await,
        paste_paths(&app, &tab, &[a]).await,
    ] {
        assert_eq!(res.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body_text(res).await, EXITED);
    }
    assert_eq!(READS.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// A file without `[automount] root` means `/mnt`, as a missing one does.
#[cfg(windows)]
#[tokio::test]
async fn a_wsl_conf_without_a_root_mounts_drives_under_mnt() {
    let s = setup();
    let (app, tab, _log) = wsl_tab(&s, |_| Ok("[boot]\nsystemd = true\n".into())).await;
    let out = saved(post_png(&app, &tab, png_body(b"rest")).await).await;
    assert_eq!(out.reference, format!("\"{}\"", under("/mnt", &out.path)));
}
