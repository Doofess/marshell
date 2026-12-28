//! #607: StackADE writes no command line and Enter of its own into a running shell. `SCOPE.md` and ADR 0009 say why: a
//! line typed for the person runs in whatever is at the prompt by then.
//!
//! The first test holds the list of every place that writes to a terminal, by its line of source: a new one, or a changed
//! one, fails it until someone has read it against the rule. It reads that line alone, so it can't see a line break put
//! into the bytes before a listed call, or a writer imported under another name. The second sends the token's text routes
//! an Enter, and the third sends the settings route the switch that once allowed such a line.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use stackade_protocol::api::ShellFamily;
use std::path::{Path, PathBuf};
use tower::ServiceExt;

/// Every line outside the tests that writes to a terminal, with its file: what each one writes, and whose it is.
/// A function that takes any bytes and writes them (`type_in`, `Trusted::input`) is here with each of its callers.
const WRITERS: [(&str, &str); 17] = [
    // The core's own answer to a program that asks where the cursor is: a fixed reply with no line break.
    ("core/src/pty/session.rs", "self.write_input(DSR_REPLY.to_vec());"),
    // `paste_unless_asking`, and its two callers: a picture's or a file's reference and the person's comment, and the paths
    // of dropped files. Control characters are refused, and there is no Enter.
    (
        "core/src/server/attachments.rs",
        "match st.registry().unless_asking(tab, || session.write_input(pieces)) {",
    ),
    (
        "core/src/server/attachments.rs",
        "if let Some(refused) = paste_unless_asking(&st, &tab, &session, &parts) {",
    ),
    (
        "core/src/server/attachments.rs",
        "if let Some(refused) = paste_unless_asking(&st, &tab, &session, &pieces) {",
    ),
    // `type_in`, which types only into a harness that is ready for text (`agent_ready`), and its four callers.
    (
        "core/src/server/changes.rs",
        ".type_unless_asking(tab, || session.write_input(bytes))",
    ),
    // The review: the harness's own review command, or a request in words with the branch's name. No Enter.
    (
        "core/src/server/changes.rs",
        "if !type_in(&st, &tab, &session, typed.clone().into_bytes()) {",
    ),
    // The review's comments, as one bracketed paste, only to a harness that asked for bracketed paste. A line break in
    // them is a CR inside the paste, which is text there and no Enter; none follows the paste.
    (
        "core/src/server/changes.rs",
        "if !type_in(&st, &tab, &session, bytes) {",
    ),
    // Or one line that names the file they were written to. No Enter.
    (
        "core/src/server/changes.rs",
        "if !type_in(&st, &tab, &session, paste_pieces(&[&line], bracketed)) {",
    ),
    // A question about a pull request, which `typed_text` keeps free of control characters. No Enter.
    (
        "core/src/server/github.rs",
        "if !type_in(&st, &tab, &session, text.clone().into_bytes()) {",
    ),
    // `/fill` and `/send`: the token's text, with no control character.
    (
        "core/src/server/fill.rs",
        ".type_unless_asking(tab, || session.write_input(text.as_bytes().to_vec()))?;",
    ),
    // `type_own_text`, which writes through the line above, and its callers. `/input`: the token's text, with no control
    // character.
    (
        "core/src/server/sessions.rs",
        "match super::fill::type_own_text(&st, &tab, &session, &req.text).await {",
    ),
    // `Trusted::type_own_text`, the window's: a request to an administrator terminal's harness the person asked for, which
    // the window refuses with a line break (`typeText`). And its one caller.
    (
        "core/src/server/mod.rs",
        "fill::type_own_text(&self.0, tab, &session, text).await",
    ),
    (
        "../src-tauri/src/main.rs",
        "return trusted.type_own_text(&tab_id, &text).await;",
    ),
    // `Trusted::input`, the window's: the person's own keys in an administrator terminal. And its one caller.
    ("core/src/server/mod.rs", "session.write_input(bytes);"),
    (
        "../src-tauri/src/main.rs",
        "tauri::async_runtime::spawn_blocking(move || trusted.input(&tab_id, text.into_bytes()))",
    ),
    // The person's own keys, from StackADE's window.
    ("core/src/server/pty_ws.rs", "session.write_input(bytes);"),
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
            // `.input(` is `Trusted::input` in the core and the window; the host's is the pipe the core writes to. The
            // names count without their bracket too, since a writer handed over as a function writes all the same.
            let named = [
                "write_input",
                "type_in",
                "type_own_text",
                "paste_unless_asking",
                ".input(",
                "Trusted::input",
            ]
            .iter()
            .any(|f| line.contains(*f));
            let declared = line.contains("fn ") || line.starts_with("use ");
            let writes = named && !declared && !name.starts_with("host/");
            // `Session::input` is private to its file.
            if writes || (name.ends_with("pty/session.rs") && line.contains("self.input")) {
                found.push((name.clone(), line.to_string()));
            }
            // The keys by which a development build's shell scripts put a line on the prompt and ran it (#450,
            // Ctrl+Shift+F9 to F12). No script answers them now (#608), and nothing sends them.
            for key in ["[20;6~", "[21;6~", "[23;6~", "[24;6~"] {
                assert!(!line.contains(key), "{name} sends an input key: {line}");
            }
        }
    }
    let mut known: Vec<_> = WRITERS.map(|(f, l)| (f.to_string(), l.to_string())).into();
    known.sort();
    found.sort();
    assert_eq!(
        found, known,
        "a new or changed write to a terminal: it must never be a command line and an Enter (ADR 0009)"
    );
}

/// The token's text routes press no Enter: `/input`, `/fill` and `/send` (which the CLI and the skill call) refuse a line
/// break and every key sequence, and nothing of the text reaches the terminal. The token's holder can still press one:
/// the pty WebSocket takes the same token and carries the person's own keys, Enter among them, into any terminal but an
/// administrator's (`pty_ws.rs`). That is a person's key from the window, never a line of StackADE's own.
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

/// Older windows sent "Allow StackADE to Input" (`allow_input`) with the settings. The route takes such a body, keeps the
/// rest of it, and neither saves nor answers the switch.
#[tokio::test]
async fn the_settings_route_keeps_nothing_of_the_old_input_switch() {
    let home = tempfile::tempdir().unwrap();
    let app = stackade_core::server::router(stackade_core::server::AppState::new(
        common::TOKEN.into(),
        common::PORT,
        vec![common::ORIGIN.into()],
        home.path().to_path_buf(),
        Vec::new(),
    ));
    let call = |method: &str, body: Body| {
        let req = Request::builder()
            .method(method)
            .uri("/v1/settings")
            .header(header::HOST, format!("127.0.0.1:{}", common::PORT))
            .header(header::AUTHORIZATION, format!("Bearer {}", common::TOKEN))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        let app = app.clone();
        async move {
            let res = app.oneshot(req).await.unwrap();
            let status = res.status();
            let bytes = axum::body::to_bytes(res.into_body(), usize::MAX).await.unwrap();
            (status, String::from_utf8_lossy(&bytes).into_owned())
        }
    };
    let mut settings = serde_json::to_value(stackade_protocol::api::Settings::default()).unwrap();
    settings["allow_input"] = true.into();
    settings["pause_warned"] = true.into();
    let (status, body) = call("PUT", Body::from(settings.to_string())).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (_, now) = call("GET", Body::empty()).await;
    let saved = std::fs::read_to_string(stackade_core::paths::settings_file(home.path())).unwrap();
    for text in [&now, &saved] {
        assert!(!text.contains("allow_input"), "{text}");
        let kept: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(kept["pause_warned"], true, "{text}");
    }
}
