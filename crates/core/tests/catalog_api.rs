//! `GET /v1/agents/catalog`, `GET /v1/agents/own` and `PUT /v1/agents/own`. Everything runs in a temp Marshell home.
//! No program is started: the PATH lookup and the `--version` reader are injected, and the only file that "resolves"
//! is an empty `grok-marshell-test.exe` in the temp folder.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::agents::identify::VersionCache;
use marshell_core::paths;
use marshell_core::server::{AppState, router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5557;

/// Where the injected PATH lookup says `grok` is. An empty file made by `build`, never run.
fn grok_stand_in() -> PathBuf {
    std::env::temp_dir()
        .join(format!("marshell-catalog-api-{}", std::process::id()))
        .join("grok-marshell-test.exe")
}

fn only_grok(command: &str) -> Option<PathBuf> {
    (command == "grok").then(grok_stand_in)
}

struct Env {
    _dir: tempfile::TempDir,
    app: axum::Router,
    agents_file: PathBuf,
}

fn build() -> Env {
    build_with_key(|| None)
}

fn build_with_key(key: fn() -> Option<String>) -> Env {
    let stand_in = grok_stand_in();
    std::fs::create_dir_all(stand_in.parent().unwrap()).unwrap();
    std::fs::write(&stand_in, "").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home.clone(),
        Vec::new(),
    )
    .with_agent_path(only_grok)
    .with_deepseek_key(key)
    .with_agent_versions(VersionCache::with_reader(|_| Some("grok 1.2.3 (abc1234)\n".into())));
    Env {
        agents_file: paths::agents_file(&home),
        _dir: dir,
        app: router(st),
    }
}

fn base(method: &str, uri: &str) -> axum::http::request::Builder {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
}

async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 22).await.unwrap();
    let body = serde_json::from_slice(&bytes).unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into()));
    (status, body)
}

async fn get(app: &axum::Router, uri: &str) -> (StatusCode, Value) {
    send(app, base("GET", uri).body(Body::empty()).unwrap()).await
}

async fn put(app: &axum::Router, uri: &str, body: Value) -> (StatusCode, Value) {
    let req = base("PUT", uri)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    send(app, req).await
}

fn own_agent(id: &str, name: &str) -> Value {
    json!({
        "id": id, "name": name, "cli": name, "mark": "copilot",
        "commands": [format!("{id}-marshell-test")],
        "prompt": {"style": "flag", "flag": "--prompt"},
        "continue": null,
        "modes": {"manual": [], "bypass": ["--yolo"]},
    })
}

fn sha(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

fn entry<'a>(catalog: &'a Value, id: &str) -> &'a Value {
    catalog["agents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == id)
        .unwrap_or_else(|| panic!("no {id} in {catalog}"))
}

#[tokio::test]
async fn catalog_lists_adapters_shipped_and_own_with_found_flags() {
    let e = build();
    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("mine", "Mine")], "version": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    let (status, catalog) = get(&e.app, "/v1/agents/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let ids: Vec<&str> = catalog["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        ids,
        [
            "claude",
            "codex",
            "antigravity",
            "qwen",
            "copilot",
            "cursor",
            "opencode",
            "amp",
            "grok",
            "kimi",
            "aider",
            "crush",
            "mine"
        ]
    );
    // The one preset, with the reason it can't start while the key is unset.
    assert_eq!(
        catalog["presets"],
        json!([{
            "id": "deepseek",
            "name": "DeepSeek",
            "agent": "claude",
            "mark": "deepseek",
            "problem": "Set DEEPSEEK_API_KEY, then restart Marshell to start DeepSeek."
        }])
    );

    // The supported harnesses: nothing on the injected PATH, so not found; the five modes the launcher offers, Codex's
    // Plan included, a first prompt and a way to continue.
    let claude = entry(&catalog, "claude");
    assert_eq!(claude["harness"], "supported");
    assert_eq!(claude["adapter"], true);
    assert_eq!(claude["own"], false);
    assert_eq!(claude["found"], false);
    assert_eq!(claude["version"], Value::Null);
    assert_eq!(claude["can_continue"], true);
    assert_eq!(claude["prompt"], json!({"style": "positional"}));
    assert_eq!(
        claude["modes"],
        json!(["manual", "plan", "auto-edit", "full-auto", "bypass"])
    );
    for supported in ["codex", "antigravity"] {
        let e = entry(&catalog, supported);
        assert_eq!(
            (e["harness"].clone(), e["adapter"].clone(), e["can_continue"].clone()),
            (json!("supported"), json!(true), json!(true)),
            "{supported}"
        );
        assert_eq!(e["modes"], claude["modes"], "{supported}");
    }
    assert_eq!(
        entry(&catalog, "antigravity")["prompt"],
        json!({"style": "flag", "flag": "-i"})
    );

    // The recognised harnesses: launch only, so no mode, no first prompt and no way to continue.
    for (id, name, cli, mark) in [
        ("qwen", "Qwen", "Qwen Code", "qwen"),
        ("copilot", "GitHub Copilot", "Copilot CLI", "copilot"),
        ("cursor", "Cursor", "Cursor CLI", "cursor"),
        ("opencode", "opencode", "opencode", "opencode"),
        ("amp", "Amp", "Amp", "amp"),
        ("grok", "Grok", "Grok Build", "grok"),
        ("kimi", "Kimi", "Kimi Code CLI", "kimi"),
        ("aider", "Aider", "Aider", "generic"),
        ("crush", "Crush", "Crush", "generic"),
    ] {
        let e = entry(&catalog, id);
        assert_eq!(e["harness"], "recognised", "{id}");
        assert_eq!(
            (e["adapter"].clone(), e["own"].clone()),
            (json!(false), json!(false)),
            "{id}"
        );
        assert_eq!(
            (e["name"].as_str(), e["cli"].as_str(), e["mark"].as_str()),
            (Some(name), Some(cli), Some(mark)),
            "{id}"
        );
        assert_eq!(e["modes"], json!([]), "{id}");
        assert_eq!(e["prompt"], json!({"style": "none"}), "{id}");
        assert_eq!(e["can_continue"], false, "{id}");
        // Only Grok is on the injected PATH.
        assert_eq!(e["found"], id == "grok", "{id}");
    }
    // Grok is found through its injected command and its version shape.
    assert_eq!(entry(&catalog, "grok")["version"], "1.2.3");

    // An own agent: not found, marked generic, its modes as saved, no continue, and neither kind of harness.
    let mine = entry(&catalog, "mine");
    assert!(mine.get("harness").is_none(), "{mine}");
    assert_eq!(mine["adapter"], false);
    assert_eq!(mine["own"], true);
    assert_eq!(mine["found"], false);
    assert_eq!(mine["mark"], "generic");
    assert_eq!(mine["can_continue"], false);
    assert_eq!(mine["modes"], json!(["manual", "bypass"]));
    assert_eq!(mine["prompt"], json!({"style": "flag", "flag": "--prompt"}));
}

/// The PATH of `copilot_is_found_past_the_shim`'s first app: VS Code's `copilot-shim` folder, then a real one.
static SHIM_FIRST: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
/// The PATH of its second app: the shim's folder alone.
static SHIM_ONLY: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// Grok Build's `--version` line on this PC for any file in a `.grok\bin` folder, where its installer puts `grok.exe` and
/// an `agent.exe` copy of it (`docs/research/2026-12-07-recognised-official-install.md`, the 2026-12-07 addendum).
/// Nothing else answers, and nothing is run.
fn grok_build_version(path: &std::path::Path) -> Option<String> {
    path.parent()?
        .ends_with(std::path::Path::new(".grok").join("bin"))
        .then(|| "grok 1.0.70 (f50904eaee6c) [stable]\n".into())
}

/// An app that looks programs up on the PATH `tab_path` reads, with an empty `%LOCALAPPDATA%`. Nothing is run: a
/// `--version` is answered by `grok_build_version`.
fn copilot_app(tab_path: fn() -> Option<std::ffi::OsString>) -> (tempfile::TempDir, axum::Router) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        Vec::new(),
    )
    .with_tab_path(tab_path)
    .with_local_app_data(dir.path().join("local"))
    .with_agent_versions(VersionCache::with_reader(grok_build_version));
    (dir, router(st))
}

/// A folder under `root` holding an empty `file`, which is never run.
fn folder_with(root: &std::path::Path, segments: &[&str], file: &str) -> PathBuf {
    let dir = segments.iter().fold(root.to_path_buf(), |dir, s| dir.join(s));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(file), "").unwrap();
    dir
}

/// The PATH of `qwen_is_found_by_the_recognised_table`: one folder holding a `qwen.cmd`.
static QWEN_PATH: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// #360: Qwen Code has no adapter. Its row is the recognised table's, found on the PATH like any recognised harness,
/// with no version read (its row has no version shape) and nothing run.
#[tokio::test]
async fn qwen_is_found_by_the_recognised_table() {
    let root = tempfile::tempdir().unwrap();
    let npm = folder_with(root.path(), &["npm"], "qwen.cmd");
    QWEN_PATH.set(std::env::join_paths([&npm]).unwrap()).unwrap();

    let (_keep, app) = copilot_app(|| QWEN_PATH.get().cloned());
    let (status, catalog) = get(&app, "/v1/agents/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let qwen = entry(&catalog, "qwen");
    assert_eq!(
        (
            qwen["harness"].clone(),
            qwen["adapter"].clone(),
            qwen["found"].clone(),
            qwen["version"].clone(),
            qwen["modes"].clone(),
        ),
        (json!("recognised"), json!(false), json!(true), Value::Null, json!([])),
        "{catalog}"
    );
    // And the agent routes know no Qwen Code: its setup is a 404, like any agent without an adapter.
    let (status, _) = get(&app, "/v1/agents/qwen/setup").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// The PATH of `a_standalone_qwen_is_found_in_its_install_folder`: one empty folder.
static EMPTY_PATH: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// #360: Qwen Code's standalone install puts `%LOCALAPPDATA%\qwen-code\bin\qwen.cmd`, which may not be on the PATH a
/// tab gets (`docs/research/2026-10-25-agent-and-tool-cli-manifests.md`). The recognised row finds it there, as Copilot
/// CLI's finds its winget folder.
#[tokio::test]
async fn a_standalone_qwen_is_found_in_its_install_folder() {
    let root = tempfile::tempdir().unwrap();
    let empty = root.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    EMPTY_PATH.set(std::env::join_paths([&empty]).unwrap()).unwrap();

    let (keep, app) = copilot_app(|| EMPTY_PATH.get().cloned());
    let (_, catalog) = get(&app, "/v1/agents/catalog").await;
    assert_eq!(entry(&catalog, "qwen")["found"], json!(false), "{catalog}");

    folder_with(&keep.path().join("local"), &["qwen-code", "bin"], "qwen.cmd");
    let (status, catalog) = get(&app, "/v1/agents/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let qwen = entry(&catalog, "qwen");
    assert_eq!(
        (qwen["found"].clone(), qwen["version"].clone()),
        (json!(true), Value::Null),
        "{catalog}"
    );
}

/// The PATH of `cursor_is_not_looked_for_past_grok`: Grok Build's `.grok\bin`, then an unrelated `agent`.
static GROK_FIRST: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// Only Copilot CLI's row looks past a rejected folder (#359). Cursor's `agent` with Grok Build's folder first on PATH
/// stays not found, as before, even when some other program named `agent` comes later.
#[tokio::test]
async fn cursor_is_not_looked_for_past_grok() {
    let root = tempfile::tempdir().unwrap();
    let grok = folder_with(root.path(), &["u", ".grok", "bin"], "agent.exe");
    let other = folder_with(root.path(), &["tools"], "agent.exe");
    GROK_FIRST.set(std::env::join_paths([&grok, &other]).unwrap()).unwrap();

    let (_keep, app) = copilot_app(|| GROK_FIRST.get().cloned());
    let (status, catalog) = get(&app, "/v1/agents/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(entry(&catalog, "cursor")["found"], json!(false), "{catalog}");
}

/// The PATHs of `cursor_and_grok_are_each_found_by_their_own_install`: Cursor's install alone, Grok Build's alone, and
/// both with Grok Build's first.
static CURSOR_ALONE: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
static GROK_ALONE: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();
static GROK_THEN_CURSOR: std::sync::OnceLock<std::ffi::OsString> = std::sync::OnceLock::new();

/// #383: Cursor's installer puts `cursor-agent.exe` and an `agent.exe` copy in `%LOCALAPPDATA%\cursor-agent`; Grok
/// Build's puts `grok.exe` and an `agent.exe` copy of it in `.grok\bin` (`docs/research/2026-12-07-recognised-official-install.md`).
/// Each harness is found by its own install, alone or beside the other: Grok Build's `agent` is never Cursor.
#[tokio::test]
async fn cursor_and_grok_are_each_found_by_their_own_install() {
    let root = tempfile::tempdir().unwrap();
    let cursor = folder_with(root.path(), &["local", "cursor-agent"], "cursor-agent.exe");
    folder_with(root.path(), &["local", "cursor-agent"], "agent.exe");
    let grok = folder_with(root.path(), &["u", ".grok", "bin"], "grok.exe");
    folder_with(root.path(), &["u", ".grok", "bin"], "agent.exe");
    CURSOR_ALONE.set(std::env::join_paths([&cursor]).unwrap()).unwrap();
    GROK_ALONE.set(std::env::join_paths([&grok]).unwrap()).unwrap();
    GROK_THEN_CURSOR
        .set(std::env::join_paths([&grok, &cursor]).unwrap())
        .unwrap();

    let found = |catalog: &Value, id: &str| {
        (
            entry(catalog, id)["found"].clone(),
            entry(catalog, id)["version"].clone(),
        )
    };
    type TabPath = fn() -> Option<std::ffi::OsString>;
    let cases: [(TabPath, bool, bool); 3] = [
        (|| CURSOR_ALONE.get().cloned(), true, false),
        (|| GROK_ALONE.get().cloned(), false, true),
        (|| GROK_THEN_CURSOR.get().cloned(), true, true),
    ];
    for (path, cursor_found, grok_found) in cases {
        let (_keep, app) = copilot_app(path);
        let (status, catalog) = get(&app, "/v1/agents/catalog").await;
        assert_eq!(status, StatusCode::OK, "{catalog}");
        // Cursor's row has no version shape, so it reads no version; Grok's reads its own.
        assert_eq!(
            found(&catalog, "cursor"),
            (json!(cursor_found), Value::Null),
            "{catalog}"
        );
        let grok_version = if grok_found { json!("1.0.70") } else { Value::Null };
        assert_eq!(found(&catalog, "grok"), (json!(grok_found), grok_version), "{catalog}");
    }
}

#[tokio::test]
async fn copilot_is_found_past_the_shim() {
    let root = tempfile::tempdir().unwrap();
    let shim = folder_with(root.path(), &["VS Code", "bin", "copilot-shim"], "copilot.exe");
    let real = folder_with(root.path(), &["npm"], "copilot.cmd");

    SHIM_FIRST.set(std::env::join_paths([&shim, &real]).unwrap()).unwrap();
    SHIM_ONLY.set(std::env::join_paths([&shim]).unwrap()).unwrap();

    let (_keep, app) = copilot_app(|| SHIM_FIRST.get().cloned());
    let (status, catalog) = get(&app, "/v1/agents/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    let copilot = entry(&catalog, "copilot");
    assert_eq!(
        (
            copilot["harness"].clone(),
            copilot["own"].clone(),
            copilot["found"].clone()
        ),
        (json!("recognised"), json!(false), json!(true))
    );
    // A recognised harness reads a version only through a version shape, and Copilot CLI's row has none (#359): its
    // `--version` unpacks the program on a first run, which can outlast the version check.
    assert_eq!(copilot["version"], Value::Null);

    // With only the shim, Copilot is not found: it is never launched.
    let (_keep, app) = copilot_app(|| SHIM_ONLY.get().cloned());
    let (_, catalog) = get(&app, "/v1/agents/catalog").await;
    let copilot = entry(&catalog, "copilot");
    assert_eq!(
        (copilot["found"].clone(), copilot["version"].clone()),
        (json!(false), Value::Null)
    );
}

/// The pinned `which` of a WSL distro that has only Grok and Qwen Code on its PATH. Every recognised harness is asked for.
fn grok_and_qwen_in_ubuntu(distro: &str, words: &[String]) -> Option<Vec<String>> {
    assert_eq!(distro, "Ubuntu");
    for word in [
        "qwen",
        "copilot",
        "cursor-agent",
        "opencode",
        "amp",
        "grok",
        "kimi",
        "aider",
        "crush",
    ] {
        assert!(words.iter().any(|w| w == word), "{word} was not asked for: {words:?}");
    }
    Some(vec!["grok".into(), "qwen".into()])
}

#[tokio::test]
async fn a_recognised_harness_is_offered_in_a_wsl_distro_only_where_it_is_found() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let ubuntu = serde_json::from_value(json!({
        "id": "wsl-ubuntu", "name": "Ubuntu", "command": ["wsl.exe", "-d", "Ubuntu"], "family": "wsl",
        "cwd": null, "env": [], "shell_integration": false, "terminal_theme": null, "detected": true,
    }))
    .unwrap();
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        vec![ubuntu],
    )
    .with_distro_which(grok_and_qwen_in_ubuntu);
    let app = router(st);

    let (status, offered) = get(&app, "/v1/profiles/wsl-ubuntu/agents").await;
    assert_eq!(status, StatusCode::OK, "{offered}");
    assert_eq!(offered["reached"], true);
    let problem = |id: &str| {
        offered["agents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["id"] == id)
            .unwrap_or_else(|| panic!("no {id} in {offered}"))["problem"]
            .clone()
    };
    for id in ["grok", "qwen"] {
        assert_eq!(problem(id), Value::Null, "{id}");
    }
    for id in ["copilot", "cursor", "opencode", "amp", "kimi", "aider", "crush"] {
        assert_eq!(problem(id), "not_installed", "{id}");
    }
}

#[tokio::test]
async fn the_deepseek_preset_has_no_problem_with_a_key_and_never_shows_it() {
    let e = build_with_key(|| Some("sk-marshell-test-0000".into()));
    let (status, catalog) = get(&e.app, "/v1/agents/catalog").await;
    assert_eq!(status, StatusCode::OK, "{catalog}");
    assert_eq!(catalog["presets"][0]["id"], "deepseek");
    assert_eq!(catalog["presets"][0]["problem"], Value::Null);
    assert!(!catalog.to_string().contains("sk-marshell-test-0000"));
}

#[tokio::test]
async fn own_save_round_trips_and_reloads_on_change() {
    let e = build();
    let (status, before) = get(&e.app, "/v1/agents/own").await;
    assert_eq!(status, StatusCode::OK, "{before}");
    assert_eq!(before, json!({"agents": [], "problems": [], "version": ""}));

    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("mine", "Mine")], "version": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let bytes = std::fs::read(&e.agents_file).unwrap();
    assert_eq!(saved["version"], sha(&bytes));
    assert_eq!(saved["problems"], json!([]));
    assert_eq!(saved["agents"][0]["mark"], "generic");
    let file: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(file["version"], 1);
    assert_eq!(file["agents"][0]["id"], "mine");

    let (_, again) = get(&e.app, "/v1/agents/own").await;
    assert_eq!(again, saved);

    // A hand edit, with a modified time that is certainly new.
    let edited = String::from_utf8(bytes).unwrap().replace("\"Mine\"", "\"Hand edited\"");
    std::fs::write(&e.agents_file, &edited).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(&e.agents_file).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(30)).unwrap();
    drop(file);

    let (_, own) = get(&e.app, "/v1/agents/own").await;
    assert_eq!(own["agents"][0]["name"], "Hand edited");
    assert_eq!(own["version"], sha(edited.as_bytes()));
    let (_, catalog) = get(&e.app, "/v1/agents/catalog").await;
    assert_eq!(entry(&catalog, "mine")["name"], "Hand edited");
}

#[tokio::test]
async fn an_own_agent_may_not_take_a_recognised_harness_id() {
    let e = build();
    let ids = [
        "qwen", "copilot", "cursor", "opencode", "amp", "grok", "kimi", "aider", "crush",
    ];
    let agents: Vec<Value> = ids.iter().map(|id| own_agent(id, "Impostor")).collect();
    let (status, body) = put(&e.app, "/v1/agents/own", json!({"agents": agents, "version": ""})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    let refused: Vec<Value> = ids
        .iter()
        .enumerate()
        .map(|(index, id)| json!({"index": index, "id": id, "reason": format!("The id \"{id}\" is taken by a built-in agent.")}))
        .collect();
    assert_eq!(body, json!(refused));
    assert!(!e.agents_file.exists());
}

#[tokio::test]
async fn own_save_refuses_a_stale_version() {
    let e = build();
    let (status, first) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("one", "One")], "version": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let before = std::fs::read(&e.agents_file).unwrap();

    let (status, body) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("two", "Two")], "version": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(body, "agents.json changed since you opened it.");
    assert_eq!(std::fs::read(&e.agents_file).unwrap(), before);
}

#[tokio::test]
async fn own_save_refuses_invalid_entries() {
    let e = build();
    let (_, first) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("one", "One")], "version": ""}),
    )
    .await;
    let before = std::fs::read(&e.agents_file).unwrap();

    let (status, body) = put(
        &e.app,
        "/v1/agents/own",
        json!({
            "agents": [own_agent("claude", "Impostor"), own_agent("two", "Two"), own_agent("docker", "Tool")],
            "version": first["version"],
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body,
        json!([
            {"index": 0, "id": "claude", "reason": "The id \"claude\" is taken by a built-in agent."},
            {"index": 2, "id": "docker", "reason": "The id \"docker\" is taken by a built-in tool."},
        ])
    );
    assert_eq!(std::fs::read(&e.agents_file).unwrap(), before);

    // With no file yet, a refusal creates none.
    let fresh = build();
    let (status, _) = put(
        &fresh.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("claude", "Impostor")], "version": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!fresh.agents_file.exists());
}

#[tokio::test]
async fn a_broken_agents_file_is_reported_and_kept() {
    for (text, why) in [
        ("{ not json", "it isn't valid JSON (line 1)"),
        (r#"{"version": 2, "agents": []}"#, "it was written by a newer Marshell"),
    ] {
        let e = build();
        std::fs::write(&e.agents_file, text).unwrap();

        let (status, own) = get(&e.app, "/v1/agents/own").await;
        assert_eq!(status, StatusCode::OK, "{own}");
        assert_eq!(
            own,
            json!({
                "agents": [],
                "problems": [{"index": 0, "id": null, "reason": format!("agents.json can't be read: {why}.")}],
                "version": sha(text.as_bytes()),
            })
        );
        // The catalog still answers, with no own agents.
        let (status, catalog) = get(&e.app, "/v1/agents/catalog").await;
        assert_eq!(status, StatusCode::OK, "{catalog}");
        assert_eq!(catalog["agents"].as_array().unwrap().len(), 12);

        // A save against it is refused with that problem, and the file stays as it was.
        let (status, body) = put(
            &e.app,
            "/v1/agents/own",
            json!({"agents": [own_agent("mine", "Mine")], "version": own["version"]}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert_eq!(body, own["problems"]);
        assert_eq!(std::fs::read_to_string(&e.agents_file).unwrap(), text);
        assert!(!marshell_core::store::bak_path(&e.agents_file).exists());
    }
}

#[tokio::test]
async fn one_bad_entry_is_one_problem_and_the_other_agents_still_load() {
    let e = build();
    // A typo in one field of the second entry, and a missing `cli` in the fourth.
    let mut typo = own_agent("typo", "Typo");
    typo["continue_args"] = json!(["--continue"]);
    let mut no_cli = own_agent("nocli", "No cli");
    no_cli.as_object_mut().unwrap().remove("cli");
    let text = json!({"version": 1, "agents": [own_agent("good", "Good"), typo, own_agent("fine", "Fine"), no_cli]})
        .to_string();
    std::fs::write(&e.agents_file, &text).unwrap();

    let (status, own) = get(&e.app, "/v1/agents/own").await;
    assert_eq!(status, StatusCode::OK, "{own}");
    // One problem for each bad entry, at its place in the file, with the reason in words.
    let problems = own["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 2, "{own}");
    assert_eq!(
        (problems[0]["index"].as_u64(), problems[0]["id"].as_str()),
        (Some(1), Some("typo"))
    );
    let reason = problems[0]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("It has an unexpected shape (unknown field `continue_args`"),
        "{reason}"
    );
    assert_eq!(
        (problems[1]["index"].as_u64(), problems[1]["id"].as_str()),
        (Some(3), Some("nocli"))
    );
    let reason = problems[1]["reason"].as_str().unwrap();
    assert!(
        reason.starts_with("It has an unexpected shape (missing field `cli`"),
        "{reason}"
    );
    // Every entry stays in the list at its place, so an index names the entry the editor shows.
    let ids: Vec<&str> = own["agents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["good", "typo", "fine", "nocli"]);

    // The two good ones work; the bad ones are not offered.
    let (_, catalog) = get(&e.app, "/v1/agents/catalog").await;
    assert_eq!(entry(&catalog, "good")["own"], true);
    assert_eq!(entry(&catalog, "fine")["own"], true);
    for id in ["typo", "nocli"] {
        assert!(
            !catalog["agents"].as_array().unwrap().iter().any(|a| a["id"] == id),
            "{id}"
        );
    }
    // Reading never rewrites the file.
    assert_eq!(std::fs::read_to_string(&e.agents_file).unwrap(), text);

    // A file that is not JSON, or has no list of agents, is still one problem for the file.
    for (text, why) in [
        (
            r#"{"version": 1}"#,
            "it has an unexpected shape (missing field `agents`)",
        ),
        (
            r#"{"version": 1, "agents": {}}"#,
            "it has an unexpected shape (`agents` isn't a list)",
        ),
    ] {
        std::fs::write(&e.agents_file, text).unwrap();
        let (_, own) = get(&e.app, "/v1/agents/own").await;
        assert_eq!(own["agents"], json!([]), "{text}");
        assert_eq!(
            own["problems"],
            json!([{"index": 0, "id": null, "reason": format!("agents.json can't be read: {why}.")}]),
            "{text}"
        );
    }
}

#[tokio::test]
async fn a_save_still_validates_every_entry_it_is_sent() {
    let e = build();
    let mut typo = own_agent("typo", "Typo");
    typo["continue_args"] = json!(["--continue"]);
    let text = json!({"version": 1, "agents": [own_agent("good", "Good"), typo]}).to_string();
    std::fs::write(&e.agents_file, &text).unwrap();
    let (_, own) = get(&e.app, "/v1/agents/own").await;

    // The editor sends back what it was shown, plus a new entry that takes a built-in's id: the save is refused with that
    // entry's problem, at its place, and the file stays as it was.
    let (status, body) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("good", "Good"), own_agent("claude", "Impostor")], "version": own["version"]}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        body,
        json!([{"index": 1, "id": "claude", "reason": "The id \"claude\" is taken by a built-in agent."}])
    );
    assert_eq!(std::fs::read_to_string(&e.agents_file).unwrap(), text);

    // Saved valid entries replace the file, and the typo is gone with the entry that held it.
    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("good", "Good")], "version": own["version"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["problems"], json!([]));
    assert_eq!(saved["agents"].as_array().unwrap().len(), 1);
}

/// The `agents` list of the file as it is on disk now.
fn raw_agents(e: &Env) -> Vec<Value> {
    let doc: Value = serde_json::from_slice(&std::fs::read(&e.agents_file).unwrap()).unwrap();
    doc["agents"].as_array().unwrap().clone()
}

#[tokio::test]
async fn a_save_writes_a_broken_entry_back_exactly_as_it_was_unless_it_was_edited_or_removed() {
    let e = build();
    // An entry whose only fault is a typo'd field, with modes, a prompt style and flags that the form must not lose.
    let mut broken = own_agent("broken", "Broken");
    broken["continue_args"] = json!(["--continue"]);
    broken["modes"] = json!({"manual": [], "plan": ["--plan"], "bypass": ["--yolo"]});
    broken["reject_paths"] = json!(["C:\\Shim"]);
    broken["version_shape"] = json!("^broken ");
    let seed = json!({"version": 1, "agents": [own_agent("good", "Good"), broken.clone()]}).to_string();
    std::fs::write(&e.agents_file, &seed).unwrap();
    let (_, own) = get(&e.app, "/v1/agents/own").await;
    let loaded = own["agents"].as_array().unwrap().clone();
    assert_eq!(loaded.len(), 2);

    // The person adds another agent from the form: every listed entry goes back, the broken one as it was shown.
    let mut sent = loaded.clone();
    sent.push(own_agent("added", "Added"));
    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": sent, "version": own["version"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let written = raw_agents(&e);
    assert_eq!(written.len(), 3);
    assert_eq!(written[1], broken, "the broken entry was rewritten");
    assert_eq!(written[2]["id"], "added");

    // An entry the person edited is written as sent: a repair through the form.
    let (_, own) = get(&e.app, "/v1/agents/own").await;
    let mut sent = own["agents"].as_array().unwrap().clone();
    sent[1]["name"] = json!("Fixed");
    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": sent, "version": own["version"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let written = raw_agents(&e);
    assert_eq!(written[1]["name"], "Fixed");
    assert!(written[1].get("continue_args").is_none());

    // One left out is a Remove.
    std::fs::write(&e.agents_file, &seed).unwrap();
    let (_, own) = get(&e.app, "/v1/agents/own").await;
    let sent = vec![own["agents"][0].clone()];
    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": sent, "version": own["version"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let written = raw_agents(&e);
    assert_eq!(written.len(), 1);
    assert_eq!(written[0]["id"], "good");
}

#[tokio::test]
async fn catalog_routes_refuse_without_the_bearer() {
    let e = build();
    for (method, uri) in [
        ("GET", "/v1/agents/catalog"),
        ("GET", "/v1/agents/own"),
        ("PUT", "/v1/agents/own"),
    ] {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({"agents": [], "version": ""}).to_string()))
            .unwrap();
        let (status, _) = send(&e.app, req).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
    }
    assert!(!e.agents_file.exists());
}

/// A saved own agent reaches launching without a restart. No profile is detected, so a known agent still can't start;
/// what matters is that the refusal is no longer "Unknown agent".
#[tokio::test]
async fn a_saved_own_agent_is_known_to_session_create() {
    let e = build();
    let start = || {
        base("POST", "/v1/sessions")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(json!({"cols": 80, "rows": 24, "agent": "mine"}).to_string()))
            .unwrap()
    };
    let (status, body) = send(&e.app, start()).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body, "Unknown agent: mine.");

    let (status, saved) = put(
        &e.app,
        "/v1/agents/own",
        json!({"agents": [own_agent("mine", "Mine")], "version": ""}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (_, body) = send(&e.app, start()).await;
    assert_ne!(body, "Unknown agent: mine.");
}
