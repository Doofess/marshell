//! #607: Marshell writes no command line and Enter of its own into a running shell. `SCOPE.md` and ADR 0007 say why: a
//! line typed for the person runs in whatever is at the prompt by then, and whoever holds the API's token could run one.
//!
//! The first test holds the list of every place that writes to a terminal, by its line of source: a new one, or a changed
//! one, fails it until someone has read it against the rule. The second presses the token's own routes.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_protocol::api::ShellFamily;
use std::path::{Path, PathBuf};
use tower::ServiceExt;

/// Every line outside the tests that writes to a terminal, with its file: what each one writes, and whose it is.
const WRITERS: [(&str, &str); 9] = [
    // The core's own answer to a program that asks where the cursor is: a fixed reply with no line break.
    ("core/src/pty/session.rs", "self.write_input(DSR_REPLY.to_vec());"),
    // A picture's or a file's reference and the person's comment, and the paths of dropped files: control characters are
    // refused, and there is no Enter.
    (
        "core/src/server/attachments.rs",
        "session.write_input(paste_pieces(&parts, session.bracketed_paste()));",
    ),
    (
        "core/src/server/attachments.rs",
        "session.write_input(paste_pieces(&pieces, session.bracketed_paste()));",
    ),
    // `type_in`: the review request, the review's comments and a question about a pull request, into a harness, no Enter.
    (
        "core/src/server/changes.rs",
        "let typed = st.holds().unless_held(tab, || session.write_input(bytes)).is_some();",
    ),
    // `/fill` and `/send`: the token's text, with no control character.
    (
        "core/src/server/fill.rs",
        ".unless_held(tab, || session.write_input(text.as_bytes().to_vec()))?;",
    ),
    // The person's own keys in an administrator terminal, from Marshell's window.
    ("core/src/server/mod.rs", "session.write_input(bytes);"),
    // The person's own keys, from Marshell's window.
    ("core/src/server/pty_ws.rs", "session.write_input(bytes);"),
    // `/input`: the token's text, with no control character.
    (
        "core/src/server/sessions.rs",
        "session.write_input(req.text.into_bytes());",
    ),
    // The one send all of them go through.
    ("core/src/pty/session.rs", "let _ = self.input.send(bytes);"),
];

/// Every `.rs` file under `dir`.
fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn every_write_to_a_terminal_is_one_of_the_known_ones() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    for dir in ["core/src", "cli/src", "host/src", "../src-tauri/src"] {
        sources(&crates.join(dir), &mut files);
    }
    let mut found = Vec::new();
    for file in &files {
        let name = file.strip_prefix(crates).unwrap().to_string_lossy().replace('\\', "/");
        let text = std::fs::read_to_string(file).unwrap().replace("\r\n", "\n");
        let (code, tests) = text
            .split_once("#[cfg(test)]\nmod tests {")
            .unwrap_or((text.as_str(), ""));
        // A file's tests are its last item, so no code hides behind them.
        let after = tests.split_once("\n}\n").map_or("", |(_, after)| after);
        assert_eq!(after.trim(), "", "{name}: code after its tests");
        for line in code.lines().map(str::trim).filter(|line| !line.starts_with("//")) {
            let writes = line.contains("write_input(") && !line.starts_with("pub fn write_input(");
            // `Session::input` is private to its file.
            if writes || (name.ends_with("pty/session.rs") && line.contains("self.input")) {
                found.push((name.clone(), line.to_string()));
            }
            // The script's own keys (Ctrl+Shift+F9 to F12) put a line on a shell's prompt and run it.
            for key in ["[20;6~", "[21;6~", "[23;6~", "[24;6~"] {
                assert!(!line.contains(key), "{name} sends a shell script's input key: {line}");
            }
        }
    }
    let mut known: Vec<_> = WRITERS.map(|(f, l)| (f.to_string(), l.to_string())).into();
    known.sort();
    found.sort();
    assert_eq!(
        found, known,
        "a new or changed write to a terminal: it must never be a command line and an Enter (ADR 0007)"
    );
}

/// Whoever holds the token can't press Enter: `/input`, `/fill` and `/send` (which the CLI and the skill call) refuse a
/// line break and every key sequence, and nothing of the text reaches the terminal.
#[tokio::test]
async fn the_token_routes_never_press_enter() {
    let (cwd, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (app, tab, log) = common::capturing_in(cwd.path(), home.path(), ShellFamily::Posix).await;
    let post = |path: &str, body: serde_json::Value| {
        let req = Request::builder()
            .method("POST")
            .uri(format!("/v1/sessions/{tab}/{path}"))
            .header(header::HOST, format!("127.0.0.1:{}", common::PORT))
            .header(header::AUTHORIZATION, format!("Bearer {}", common::TOKEN))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let app = app.clone();
        async move { app.oneshot(req).await.unwrap().status() }
    };
    for (path, body) in [
        ("input", serde_json::json!({ "text": "x\r" })),
        ("input", serde_json::json!({ "text": "x\n" })),
        ("input", serde_json::json!({ "text": "x\u{1b}[13u" })),
        ("fill", serde_json::json!({ "text": "x\r", "wait": false })),
        ("fill", serde_json::json!({ "text": "x\n", "wait": false })),
        ("send", serde_json::json!({ "text": "x\r", "wait": false })),
    ] {
        assert_eq!(post(path, body.clone()).await, StatusCode::BAD_REQUEST, "{path} {body}");
    }
    // What the terminal gets next is the first thing it got.
    assert_eq!(
        post("input", serde_json::json!({ "text": "ok" })).await,
        StatusCode::NO_CONTENT
    );
    assert_eq!(common::typed(&log, 2).await, b"ok");
}
