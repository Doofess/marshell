//! The Doctor's removal, end to end (#571): a core started on a home an older StackADE left deletes the Doctor's data,
//! answers nothing about it, and does everything beside it as before.
//!
//! This file holds one test and no other: it sets this process's environment, so that the core finds the harnesses'
//! folders in a temp folder and never reads the real ones.

mod common;

use futures_util::StreamExt;
use serde_json::{Value, json};
use stackade_core::config::hash::hash_bytes;
use stackade_core::projects::{canonical, record};
use stackade_core::pty::Mark;
use stackade_core::server::{CoreConfig, RunningCore, start};
use stackade_protocol::api::{Alias, ReferencesUpdate, UiView};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

/// How long a slow machine may take over a step.
const SLOW: Duration = Duration::from_secs(30);

fn write(path: &Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// A copy of a doc whose text was "Be careful.", byte for byte as an older StackADE wrote it.
const COPY: &str = "<!-- stackade:doc security 82e0757e52fd from .stackade/instructions/security.md; edit it in \
                    StackADE -->\nBe careful.\n";
const SNAPSHOT: &str = "s0123456789ab";
/// Claude Code's settings in the project before and after the change the snapshot is of.
const BEFORE: &str = "{\n  \"cleanupPeriodDays\": 30\n}\n";
const AFTER: &str = "{\n  \"cleanupPeriodDays\": 90\n}\n";

/// What an older StackADE left: its home, with the Doctor's data beside a person's, and one project.
struct Older {
    home: PathBuf,
    repo: PathBuf,
    /// The project's own folder in the home.
    kept: PathBuf,
}

impl Older {
    fn under(root: &Path) -> Older {
        let (home, repo) = (root.join("home"), root.join("repo"));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        record(&home, &repo, 1).unwrap();
        // Live status off for Claude Code: with it on, a prompt's hook asks the harness on this PC for its version.
        write(&home.join("settings.json"), r#"{"version":1,"status_off":["claude"]}"#);

        // The Doctor's: its two files, each with the copy kept of it before a change, and nothing else.
        for name in ["last-fix.json", "last-fix.json.bak", "usage.json", "usage.json.bak"] {
            write(&home.join("doctor").join(name), r#"{"version":1}"#);
        }

        // The project's references, with the count of their notes beside them.
        write(&repo.join("src").join("login.rs"), "fn login() {}\n");
        let references = ReferencesUpdate {
            root: repo.to_string_lossy().into_owned(),
            enabled: true,
            aliases: vec![Alias {
                name: "login button".into(),
                path: "src/login.rs".into(),
            }],
        };
        stackade_core::references::save(&home, &references).unwrap();
        let projects: Vec<PathBuf> = std::fs::read_dir(home.join("projects"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        let [kept] = projects.as_slice() else {
            panic!("one project has a folder: {projects:?}");
        };
        let count = json!({ "version": 1, "root": references.root, "days": [
            { "day": 20_000, "notes": 3, "chars": 240, "aliases": { "login button": 3 } }
        ] });
        write(&kept.join("reference-notes.json"), &count.to_string());
        write(&kept.join("reference-notes.json.bak"), &count.to_string());

        // A doc of the instruction library, changed since its copy was written.
        write(
            &repo.join(".stackade").join("instructions").join("security.md"),
            "---\nclis: [claude]\n---\nBe careful.\nAsk first.\n",
        );
        write(&repo.join(".claude").join("rules").join("stackade-security.md"), COPY);

        // A change of a harness's settings, with the snapshot that undoes it.
        let settings = repo.join(".claude").join("settings.json");
        write(&settings, AFTER);
        let snapshots = home.join("snapshots");
        write(&snapshots.join(SNAPSHOT).join("0.bin"), BEFORE);
        let index = json!({ "version": 1, "snapshots": [{
            "id": SNAPSHOT,
            "created_ms": 1_762_300_000_000_u64,
            "changeset_id": "c0123456789ab",
            "title": "Change cleanupPeriodDays",
            "files": [{
                "path": settings.to_string_lossy(),
                "before_hash": hash_bytes(BEFORE.as_bytes()),
                "after_hash": hash_bytes(AFTER.as_bytes()),
                "scope": "project",
                "applies": "newSessions",
                "blob": 0,
                "managed": [],
            }],
        }] });
        write(&snapshots.join("index.json"), &index.to_string());
        Older {
            home,
            repo,
            kept: kept.clone(),
        }
    }

    /// What is left of the Doctor's data.
    fn doctors_data(&self) -> Vec<PathBuf> {
        [
            self.home.join("doctor"),
            self.kept.join("reference-notes.json"),
            self.kept.join("reference-notes.json.bak"),
        ]
        .into_iter()
        .filter(|path| std::fs::symlink_metadata(path).is_ok())
        .collect()
    }
}

/// The core's API as a client on this PC calls it.
struct Client {
    agent: ureq::Agent,
    base: String,
    bearer: String,
}

impl Client {
    fn of(core: &RunningCore) -> Client {
        Client {
            agent: ureq::Agent::config_builder().http_status_as_error(false).build().into(),
            base: format!("http://127.0.0.1:{}", core.endpoint.port),
            bearer: format!("Bearer {}", core.endpoint.token),
        }
    }

    /// The status and the body of the answer. A POST sends `body`, with `headers` beside the token.
    fn call(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &Value) -> (u16, String) {
        let url = format!("{}{path}", self.base);
        let res = if method == "POST" {
            let mut req = self.agent.post(&url).header("Authorization", &self.bearer);
            for (name, value) in headers {
                req = req.header(*name, *value);
            }
            req.send_json(body)
        } else {
            let req = match method {
                "GET" => self.agent.get(&url),
                "DELETE" => self.agent.delete(&url),
                other => panic!("no {other} here"),
            };
            req.header("Authorization", &self.bearer).call()
        };
        let mut res = res.unwrap_or_else(|e| panic!("{method} {path}: {e}"));
        (res.status().as_u16(), res.body_mut().read_to_string().unwrap())
    }

    /// The JSON an answered call gives.
    #[track_caller]
    fn json(&self, method: &str, path: &str, body: &Value) -> Value {
        let (status, text) = self.call(method, path, &[], body);
        assert_eq!(status, 200, "{method} {path}: {text}");
        serde_json::from_str(&text).unwrap()
    }
}

/// The text as one part of a query.
fn encoded(text: &str) -> String {
    text.bytes().map(|b| format!("%{b:02X}")).collect()
}

/// Every event's type that a client of the stream is sent from its connection on, as it comes.
async fn listen(core: &RunningCore) -> Arc<Mutex<Vec<String>>> {
    let mut req = format!("ws://127.0.0.1:{}/v1/events", core.endpoint.port)
        .into_client_request()
        .unwrap();
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        format!("stackade.v1, token.{}", core.endpoint.token).parse().unwrap(),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let heard = Arc::new(Mutex::new(Vec::new()));
    let types = heard.clone();
    tokio::spawn(async move {
        while let Some(Ok(msg)) = ws.next().await {
            if let Message::Text(text) = msg {
                let event: Value = serde_json::from_str(text.as_str()).unwrap();
                types.lock().unwrap().push(event["type"].as_str().unwrap().to_string());
            }
        }
    });
    heard
}

#[test]
fn a_home_an_older_version_left_loses_the_doctors_data_and_all_else_works() {
    let dir = tempfile::tempdir().unwrap();
    let root = canonical(dir.path());
    let user = root.join("user");
    std::fs::create_dir_all(&user).unwrap();
    // SAFETY: this is the only test in this process, and nothing else has started a thread that reads the environment.
    unsafe {
        for name in ["USERPROFILE", "HOME"] {
            std::env::set_var(name, &user);
        }
        for name in ["CLAUDE_CONFIG_DIR", "CODEX_HOME", "STACKADE_CLAUDE_SETTINGS"] {
            std::env::remove_var(name);
        }
    }
    let older = Older::under(&root);
    assert_eq!(older.doctors_data().len(), 3, "the older version's data");

    common::tie_children_to_test();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let core = runtime
        .block_on(start(CoreConfig {
            home: older.home.clone(),
            allowed_origins: vec![],
            programs_dir: None,
            notify: None,
            focus: None,
            notify_paused: Default::default(),
            window_hidden: Default::default(),
            in_front: None,
            import: None,
            default_folder: None,
            dev_build: false,
            dev_scratch_home: false,
        }))
        .expect("the core starts");
    let heard = runtime.block_on(listen(&core));
    let api = Client::of(&core);

    // The data is gone.
    assert_eq!(older.doctors_data(), Vec::<PathBuf>::new());

    // The old routes answer as unknown ones. A DELETE comes first: no route of the Doctor's ever took one, so a core
    // that still had them would answer 405 here and end the test before a request started a check of this PC.
    let old = ["run", "cli", "measure", "report", "fix", "fix/apply", "undo"];
    for method in ["DELETE", "GET", "POST"] {
        let unknown = api.call(method, "/v1/no-such-route", &[], &json!({}));
        assert_eq!(unknown.0, 404);
        for route in old {
            let path = format!("/v1/doctor/{route}");
            assert_eq!(api.call(method, &path, &[], &json!({})), unknown, "{method} {path}");
        }
    }

    // A prompt that names a reference gets its note.
    let tab = json!({
        "shell": [env!("CARGO_BIN_EXE_fake-agent"), "sleep"],
        "cwd": older.repo.to_string_lossy(),
        "cols": 80,
        "rows": 24,
    });
    let tab = api.json("POST", "/v1/sessions", &tab)["tab_id"]
        .as_str()
        .unwrap()
        .to_string();
    // The shell runs a command, as where a person typed `claude`: only then does a hook name the harness of a shell tab.
    let away = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    core.state.registry().mark(&tab, Mark::Executed, &away);
    let prompt =
        json!({ "hook_event_name": "UserPromptSubmit", "session_id": "one", "prompt": "fix the login button" });
    let headers = [
        ("x-stackade-role", "event"),
        ("x-stackade-agent", "claude"),
        ("x-stackade-tab", tab.as_str()),
        ("x-stackade-version", "0.0.0"),
    ];
    // A note that takes longer than a harness waits (350 ms) is left out of that prompt, which a busy machine can do:
    // the next prompt asks again.
    let deadline = Instant::now() + SLOW;
    let answer = loop {
        let (status, text) = api.call("POST", "/v1/hook", &headers, &prompt);
        if status == 200 {
            break serde_json::from_str::<Value>(&text).unwrap();
        }
        assert_eq!(status, 204, "{text}");
        assert!(
            Instant::now() < deadline,
            "no prompt got its note: {:?}",
            core.state.registry().row(&tab)
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        answer["hookSpecificOutput"]["additionalContext"],
        format!(
            "References: 'login button' = {}.",
            older.repo.join("src").join("login.rs").display()
        )
    );

    // The instruction library lists the copy as older than its doc, and previews what an update would write.
    let project = older.repo.to_string_lossy().into_owned();
    let view = api.json(
        "GET",
        &format!("/v1/instructions?project={}", encoded(&project)),
        &json!({}),
    );
    let doc = &view["project_docs"][0];
    assert_eq!(doc["doc"]["name"], "security", "{view}");
    let copy = &doc["rows"][0];
    assert_eq!(
        (&copy["cli"], &copy["path"], &copy["state"]),
        (
            &json!("claude"),
            &json!(".claude/rules/stackade-security.md"),
            &json!("out_of_date")
        ),
        "{view}"
    );
    let preview = api.json("POST", "/v1/instructions/review", &json!({ "project": project }));
    assert_eq!(preview["can_apply"], true, "{preview}");
    let files = preview["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "{preview}");
    let copy_file = older.repo.join(".claude").join("rules").join("stackade-security.md");
    assert_eq!(files[0]["path"], json!(copy_file.to_string_lossy()));
    let diff = files[0]["diff"].as_str().unwrap();
    assert!(diff.contains("\n+Ask first."), "{diff}");
    assert_eq!(read(&copy_file), COPY, "a preview writes nothing");

    // The snapshot's undo puts the settings back.
    let snapshots = api.json("GET", "/v1/snapshots", &json!({}));
    assert_eq!(snapshots[0]["id"], SNAPSHOT, "{snapshots}");
    let settings = older.repo.join(".claude").join("settings.json");
    assert_eq!(read(&settings), AFTER);
    api.json("POST", &format!("/v1/snapshots/{SNAPSHOT}/undo"), &json!({}));
    assert_eq!(read(&settings), BEFORE);

    // The stream said nothing of the Doctor, from its first event to the tab's last.
    let (status, text) = api.call("DELETE", &format!("/v1/sessions/{tab}"), &[], &json!({}));
    assert!((200..300).contains(&status), "{status} {text}");
    let deadline = Instant::now() + SLOW;
    while heard.lock().unwrap().iter().filter(|kind| *kind == "sessions").count() < 3 {
        assert!(
            Instant::now() < deadline,
            "the stream stopped: {:?}",
            heard.lock().unwrap()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let heard = heard.lock().unwrap().clone();
    assert_eq!(heard[..3], ["sessions", "permissions", "opens"], "{heard:?}");
    assert!(!heard.iter().any(|kind| kind == "doctor"), "{heard:?}");

    // And nothing of it came back.
    assert_eq!(older.doctors_data(), Vec::<PathBuf>::new());
    core.shutdown();
}
