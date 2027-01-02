//! A harness's hooks and what it reports in its output, joined on its tab's row (#796): the orders recorded from the three
//! supported harnesses (`docs/research/2026-12-31-*`), each beside its reverse, through the local API. The notifier's
//! engine looks at the list after every step, so a wait that shows for a moment only is told here too.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use stackade_core::agents::codex::status::fold_event;
use stackade_core::notify::engine::Engine;
use stackade_core::notify::{NotifyRequest, SoundKind};
use stackade_core::pty::{BlockedKind, Mark, ReportedState, StatusReport};
use stackade_core::registry::{HarnessReport, Registry, Relaunch, Reporter, Typed};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Foreground, LiveState, LiveStatus, NotifySettings, SessionInfo, ShellFamily, UiView};
use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5575;
/// Noon, outside any quiet hours.
const NOON: u16 = 720;
/// How long a Done is held here. Antigravity's is over at its report, which a busy PC must not make too late.
fn settle(agent: &str) -> Duration {
    Duration::from_millis(if agent == "antigravity" { 500 } else { 50 })
}

fn state(hold: Duration) -> AppState {
    common::tie_children_to_test();
    let home = tempfile::tempdir().unwrap().keep();
    let user_home = home.join("user");
    let sleeps = vec![env!("CARGO_BIN_EXE_fake-agent").into(), "sleep".into()];
    // No tab of it has a process.
    let wsl = vec!["wsl.exe".into(), "-d".into(), "Ubuntu".into()];
    let st = AppState::new(
        TOKEN.into(),
        PORT,
        vec!["http://tauri.localhost".into()],
        home,
        vec![
            common::family_profile("sleeper", sleeps, ShellFamily::Posix),
            common::family_profile("wsl", wsl, ShellFamily::Wsl),
        ],
    )
    .with_agent_check(|_| true)
    .with_context_budget(Duration::from_secs(30))
    .with_tab_path(|| None)
    .with_claude_version(Some("2.1.302".into()))
    .with_claude_compact_paths(user_home.clone(), Vec::new())
    .with_codex_version(Some("0.174.0".into()))
    .with_agy_home(user_home)
    .with_agy_version(Some("1.6.4".into()))
    .with_done_settle(hold)
    .with_subagent_wait(Duration::from_millis(100));
    st.history().set_settle(Duration::from_millis(10));
    st
}

async fn call(app: &axum::Router, req: axum::http::request::Builder, body: &Value) -> (StatusCode, Value) {
    let req = req
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

/// The report `words` writes: `blocked permission`, `clear id=agent-1`.
fn report(words: &str) -> StatusReport {
    let mut words = words.split(' ');
    let state = match words.next().unwrap() {
        "idle" => ReportedState::Idle,
        "working" => ReportedState::Working,
        "done" => ReportedState::Done,
        "blocked" => ReportedState::Blocked,
        "error" => ReportedState::Error,
        "clear" => ReportedState::Clear,
        other => panic!("no state {other}"),
    };
    let mut report = StatusReport {
        state,
        kind: None,
        id: None,
        app: None,
    };
    for word in words {
        match word {
            "permission" => report.kind = Some(BlockedKind::Permission),
            "question" => report.kind = Some(BlockedKind::Question),
            word => report.id = Some(word.strip_prefix("id=").expect("an id").into()),
        }
    }
    report
}

/// The body recorded at `path` (#797), of the tests' own session.
fn recorded(path: &str) -> Value {
    let file = format!("{}/tests/fixtures/{path}.json", env!("CARGO_MANIFEST_DIR"));
    let mut body: Value = serde_json::from_str(&std::fs::read_to_string(&file).expect(&file)).unwrap();
    body["session_id"] = json!("s1");
    body
}

/// An event of Claude Code 2.1.358 beside its plan panel (#798), as recorded, of `session`: its id is in the paths too, and
/// the plan's own file is told by it. `about` names the fixture; with `-sub` behind it a subagent sent the event.
fn beside_the_panel(name: &str, about: &str, session: &str) -> Value {
    let kind = about.strip_suffix("-sub").unwrap_or(about);
    let file = format!(
        "{}/tests/fixtures/claude/2.1.358/{name}-{kind}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&file).expect(&file);
    let text = text
        .replace("00000000-0000-4000-8000-000000000001", session)
        .replace("00000000-0000-4000-8000-000000000005", session);
    let mut body: Value = serde_json::from_str(&text).unwrap();
    if kind != about {
        body["agent_id"] = json!("a1");
        body["agent_type"] = json!("general-purpose");
    }
    body
}

/// Whether a short name is of an event `beside_the_panel` has.
fn is_beside_the_panel(about: &str) -> bool {
    about.starts_with("panel") || about.starts_with("plan-mode-file")
}

/// A hook event's body as `agent` sends it, by the short names the tests use: `PreToolUse`, `PreToolUse:question` (Claude
/// Code's question tool), `PermissionRequest:sub` (a subagent's), `Notification` (Claude Code's `permission_prompt`). As
/// recorded: `:plan` (Claude Code 2.1.358's plan to approve), `:panel` and the like (`beside_the_panel`), and Codex CLI
/// 0.180.0's `:asks` (its question that holds the turn), `:queued` and `:queued2` (the one it goes on beside) and
/// `:recorded` (a message, an end or an interrupt).
fn event(agent: &str, short: &str) -> Value {
    let (name, about) = short.split_once(':').unwrap_or((short, ""));
    if is_beside_the_panel(about) {
        return beside_the_panel(name, about, "s1");
    }
    match about {
        "plan" => return recorded(&format!("claude/2.1.358/{name}-plan")),
        "asks" => return recorded(&format!("codex/hooks/0.180.0/{name}-request_user_input")),
        "queued" => return recorded(&format!("codex/hooks/0.180.0/{name}-request_user_input_async")),
        "queued2" => {
            let mut body = recorded(&format!("codex/hooks/0.180.0/{name}-request_user_input_async"));
            body["tool_use_id"] = json!("call_2");
            return body;
        }
        "queued-sub" => {
            let mut body = recorded(&format!("codex/hooks/0.180.0/{name}-request_user_input_async"));
            body["agent_id"] = json!("a1");
            return body;
        }
        "recorded" => return recorded(&format!("codex/hooks/0.180.0/{name}")),
        _ => {}
    }
    if name == "SessionStart" && !about.is_empty() {
        let mut body = event(agent, name);
        body["source"] = json!(about);
        return body;
    }
    if agent == "antigravity" {
        let session = CONVERSATION;
        return json!({
            "hook_event_name": name, "hookEventName": name, "conversationId": session, "rootConversationId": session,
            "invocationNum": if about == "next" { 1 } else { 0 }, "fullyIdle": true, "terminationReason": "NO_TOOL_CALL",
            "toolCall": {"name": "run_command", "args": {"CommandLine": "npm test"}}, "stepIdx": 2, "error": "",
        });
    }
    let mut body = json!({
        "hook_event_name": name, "session_id": "s1", "source": "startup", "cwd": "C:/work", "prompt": "go",
        "tool_name": "Bash", "tool_input": {"command": "npm test"}, "tool_use_id": "t1",
        "stop_hook_active": false, "last_assistant_message": "Done.", "background_tasks": [],
    });
    match about {
        "" | "next" => {}
        "question" => {
            body["tool_name"] = json!("AskUserQuestion");
            body["tool_input"] = json!({"questions": []});
        }
        "build" => {
            body["tool_input"] = json!({"command": "npm run build"});
            body["tool_use_id"] = json!("t2");
        }
        "sub" => {
            body["agent_id"] = json!("a1");
            body["agent_type"] = json!("general-purpose");
            body["tool_use_id"] = json!("t3");
        }
        "sub2" => {
            body["agent_id"] = json!("a2");
            body["agent_type"] = json!("general-purpose");
            body["tool_input"] = json!({"command": "npm run lint"});
            body["tool_use_id"] = json!("t4");
        }
        other => panic!("no {other}"),
    }
    if name == "Notification" {
        body["notification_type"] = json!("permission_prompt");
        body["message"] = json!("Claude needs your permission");
    }
    body
}

/// The conversation of the events and status lines of Antigravity that aren't recorded ones.
const CONVERSATION: &str = "00000000-0000-4000-8000-000000000001";

/// The hook bodies Antigravity sent in one recorded case (`docs/research/2026-12-31-antigravity-reports-live-check.md`), in
/// the order they came. Its reports of that case are in the test's own steps, by the note.
fn recorded_case(case: &str) -> VecDeque<Value> {
    let file = format!(
        "{}/tests/fixtures/antigravity/waits/{case}.jsonl",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&file).expect(&file);
    text.lines()
        .map(|line| {
            let mut body: Value = serde_json::from_str(line).unwrap();
            // The bridge adds it.
            body["hook_event_name"] = body["hookEventName"].clone();
            body
        })
        .collect()
}

/// Antigravity's status line of `conversation`: `pending` with its flag, `authenticating` and `initializing` as recorded on
/// its first screens, `reviewing` the recorded `idle` one with the state the note gives (no such line was kept), and any
/// other with no flag.
fn agy_line(line: &str, conversation: &str) -> Value {
    let recorded = |name: &str| -> Value {
        let file = format!(
            "{}/tests/fixtures/antigravity/statusline/1.6.4/{name}.json",
            env!("CARGO_MANIFEST_DIR")
        );
        serde_json::from_str(&std::fs::read_to_string(&file).expect(&file)).unwrap()
    };
    let mut body = match line {
        "authenticating" | "initializing" => return recorded(line),
        "reviewing" => recorded("idle"),
        _ => json!({"model": {"id": "m"}}),
    };
    match line {
        "reviewing" => {
            body["agent_state"] = json!("reviewing");
            body["artifact_count"] = json!(1);
        }
        "pending" => body["tool_confirmation_pending"] = json!(true),
        "pending further" => {
            body["tool_confirmation_pending"] = json!(true);
            body["context_window"] = json!({"used_percentage": 42});
        }
        _ => {}
    }
    body["session_id"] = json!(conversation);
    body
}

/// The person looks at another window.
fn away() -> UiView {
    UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    }
}

/// A tab of one harness, with the notifier that watches it.
struct Tab {
    st: AppState,
    app: axum::Router,
    id: String,
    agent: &'static str,
    /// How long a Done is held here.
    hold: Duration,
    engine: Engine,
    clock: Instant,
    told: Vec<NotifyRequest>,
    /// The messages sent of those recorded beside the plan panel: each event of a turn has its message's `prompt_id`.
    messages: usize,
    /// What is left of the recorded case that `rec` steps take their events from.
    case: VecDeque<Value>,
    /// The conversation Antigravity's status lines are of.
    conversation: String,
}

impl Tab {
    async fn open(agent: &'static str) -> Self {
        Self::holding(agent, settle(agent)).await
    }

    /// Where a Done is held for `hold`, longer than the steps in it take on a busy PC.
    async fn holding(agent: &'static str, hold: Duration) -> Self {
        let (st, app) = Self::core(hold);
        let body = json!({"cols": 80, "rows": 24, "profile_id": "sleeper", "agent": agent});
        let post = Request::builder().method("POST").uri("/v1/sessions");
        let (status, info) = call(&app, post, &body).await;
        assert_eq!(status, StatusCode::OK, "{info}");
        let id = info["tab_id"].as_str().unwrap().into();
        Self::watched(agent, hold, st, app, id)
    }

    /// A shell tab whose command runs, in which the watcher has read `agent`. It has no process: the watcher would look at
    /// that one about a second later, find no `agent` in front and take it off the row.
    async fn typed(agent: &'static str) -> Self {
        let tab = Self::shell(agent, "sleeper", Self::core(settle(agent)));
        let foreground = Foreground {
            program: "front".into(),
            command_line: None,
            agent: Some(agent.into()),
        };
        let generation = tab.row().generation.unwrap();
        tab.st.registry().set_foreground(&tab.id, generation, Some(foreground));
        tab
    }

    /// As `typed`, in a WSL shell, whose processes the watcher can't read: the harness's hooks alone name it.
    async fn in_wsl(agent: &'static str) -> Self {
        let version = if agent == "claude" { "2.1.302" } else { "0.174.0" };
        let st = state(settle(agent)).with_wsl_version(Some(version.into()));
        Self::shell(agent, "wsl", (st.clone(), router(st)))
    }

    /// A tab of the shell `profile`, whose command runs.
    fn shell(agent: &'static str, profile: &str, (st, app): (AppState, axum::Router)) -> Self {
        let shell = Relaunch {
            elevated: false,
            profile_id: profile.into(),
            agent: None,
            cwd: "C:/work".into(),
            mode: None,
            name: "sleeper".into(),
            preset: None,
        };
        let generation = st.registry().reserve("typed", shell);
        st.registry().process_started("typed", generation);
        let tab = Self::watched(agent, settle(agent), st, app, "typed".into());
        tab.st.registry().mark(&tab.id, Mark::Executed, &away());
        tab
    }

    fn core(hold: Duration) -> (AppState, axum::Router) {
        let st = state(hold);
        (st.clone(), router(st))
    }

    /// Tab `id` of `st`, from here on with the notifier.
    fn watched(agent: &'static str, hold: Duration, st: AppState, app: axum::Router, id: String) -> Self {
        let clock = Instant::now();
        let mut engine = Engine::starting_at(clock - Duration::from_secs(600));
        engine.set_view(away(), clock - Duration::from_secs(600));
        let mut tab = Self {
            st,
            app,
            id,
            agent,
            hold,
            engine,
            clock,
            told: Vec::new(),
            messages: 0,
            case: VecDeque::new(),
            conversation: CONVERSATION.into(),
        };
        // The first look only records.
        tab.look();
        tab
    }

    /// The notifier looks, some seconds after it last did, so nothing is told together with anything else.
    fn look(&mut self) {
        self.looks_after(Duration::from_secs(4));
    }

    fn looks_after(&mut self, time: Duration) {
        self.clock += time;
        let (snapshot, waits) = self.st.registry().snapshot_to_tell();
        let told = self.engine.observe(
            &snapshot,
            &waits,
            &[],
            &HashSet::new(),
            &HashMap::new(),
            &NotifySettings::default(),
            NOON,
            self.clock,
        );
        self.told.extend(told);
    }

    /// Its next `rec` events are those of `case` (`recorded_case`).
    fn plays(&mut self, case: &str) -> &mut Self {
        assert!(self.case.is_empty(), "{case}: events of the last case are left");
        self.case = recorded_case(case);
        self
    }

    /// Runs `steps`: `> working` is a report, `key Esc` a key, `line pending` Antigravity's status line with its flag (`line
    /// idle` without; `agy_line`), `rec Stop` the next event of the recorded case, `settled` the time a Done is held,
    /// `later` some time in which nothing comes, and any other a hook event, `s2 Stop` one of another session than the tab's
    /// first.
    async fn run(&mut self, steps: &[&str]) -> &mut Self {
        for step in steps {
            // A wait is known by its millisecond, and each hook is a program of its own that has to start: no two came
            // within one.
            tokio::time::sleep(Duration::from_millis(2)).await;
            if let Some(said) = step.strip_prefix("> ") {
                self.report(said);
            } else if let Some(key) = step.strip_prefix("key ") {
                let key: &[u8] = match key {
                    "Enter" => b"\r",
                    "Esc" => b"\x1b",
                    "Down" => b"\x1b[B",
                    "1" | "y" => key.as_bytes(),
                    other => panic!("no key {other}"),
                };
                self.st.typed_in_terminal(&self.id, key);
            } else if let Some(line) = step.strip_prefix("line ") {
                self.post("statusline", agy_line(line, &self.conversation)).await;
            } else if let Some(name) = step.strip_prefix("rec ") {
                let body = self.case.pop_front().expect("an event of the case");
                assert_eq!(body["hookEventName"], name, "the case's next event");
                self.conversation = body["rootConversationId"].as_str().unwrap().into();
                self.post("event", body).await;
            } else if *step == "later" {
                // Only the look below.
            } else if *step == "settled" {
                tokio::time::sleep(self.hold + Duration::from_millis(250)).await;
            } else {
                let other = step.strip_prefix("s2 ");
                let hook = other.unwrap_or(step);
                let role = if hook.starts_with("PermissionRequest") {
                    "permission"
                } else {
                    "event"
                };
                let mut body = event(self.agent, hook);
                if other.is_some() {
                    body["session_id"] = json!("s2");
                }
                if let Some((name, about)) = hook.split_once(':').filter(|(_, about)| is_beside_the_panel(about)) {
                    body = beside_the_panel(name, about, if other.is_some() { "s2" } else { "s1" });
                    self.messages += usize::from(name == "UserPromptSubmit");
                    // A line run with `!` has a turn of its own with no message.
                    if body.get("prompt_id").is_some() && about != "panel-shell" {
                        body["prompt_id"] = json!(format!("p{}", self.messages));
                    }
                }
                self.post(role, body).await;
            }
            self.look();
        }
        self
    }

    /// Conversation `conversation` of Antigravity sends the hook event `short` names.
    async fn sends(&mut self, conversation: &str, short: &str) {
        tokio::time::sleep(Duration::from_millis(2)).await;
        let mut body = event("antigravity", short);
        body["conversationId"] = json!(conversation);
        body["rootConversationId"] = json!(conversation);
        self.post("event", body).await;
        self.look();
    }

    fn report(&self, said: &str) {
        let generation = self.row().generation.unwrap();
        let app = match self.agent {
            "claude" => "claude-code",
            agent => agent,
        };
        let mut report = report(said);
        // Claude Code's and Codex CLI's clear name no app.
        report.app = (report.state != ReportedState::Clear).then(|| app.into());
        self.st.registry().status_reported(&self.id, generation, report);
    }

    async fn post(&self, role: &str, body: Value) {
        let req = Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header("x-stackade-role", role)
            .header("x-stackade-agent", self.agent)
            .header("x-stackade-tab", &self.id)
            .header("x-stackade-version", "0.0.0");
        let (status, answer) = call(&self.app, req, &body).await;
        assert!(status.is_success(), "{status} {answer}: {body}");
    }

    fn row(&self) -> SessionInfo {
        self.st.registry().row(&self.id).unwrap()
    }

    fn live(&self) -> LiveStatus {
        self.row().live.expect("a live status")
    }

    fn says(&self) -> (LiveState, String) {
        let live = self.live();
        (live.state, live.phrase)
    }

    /// Whether StackADE must type nothing into it.
    fn closed(&self) -> bool {
        self.st.registry().awaits_answer(&self.id)
    }

    fn unread(&self) -> u32 {
        let turns = self.row().turns;
        turns.finished - turns.seen
    }

    /// How many times a wait was told, reminders not counted, and how many times a finished turn.
    fn told(&mut self) -> (usize, usize) {
        // The last wait's words had their time to come.
        self.look();
        self.clock += Duration::from_secs(10);
        let late = self.engine.tick(&NotifySettings::default(), NOON, self.clock);
        self.told.extend(late);
        let of = |sound| self.told.iter().filter(|t| t.sound == Some(sound)).count();
        (of(SoundKind::NeedsYou), of(SoundKind::Done))
    }

    /// The words of each notification that a wait was told with.
    fn banners(&self) -> Vec<&str> {
        let waits = self.told.iter().filter(|t| t.sound == Some(SoundKind::NeedsYou));
        waits.map(|t| t.banner.as_ref().unwrap().body.as_str()).collect()
    }

    /// Whether a minute and more brings a reminder.
    fn reminds(&mut self) -> bool {
        self.clock += Duration::from_secs(70);
        let late = self.engine.tick(&NotifySettings::default(), NOON, self.clock);
        late.iter().any(|t| t.sound == Some(SoundKind::Escalation))
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        if let Some(session) = self.st.remove_session(&self.id) {
            session.force_kill();
        }
    }
}

/// A turn that got as far as a tool's start, as each harness sends it.
fn turn(agent: &str) -> Vec<&'static str> {
    match agent {
        "claude" => vec!["SessionStart", "> working", "UserPromptSubmit", "PreToolUse"],
        "codex" => vec!["> working", "SessionStart", "UserPromptSubmit", "PreToolUse"],
        _ => vec!["> working", "PreInvocation", "PreToolUse"],
    }
}

/// How each harness tells of a permission wait beside its report, and the words that has for it.
fn told_by(agent: &str) -> &'static str {
    match agent {
        "antigravity" => "line pending",
        _ => "PermissionRequest",
    }
}

const HARNESSES: [&str; 3] = ["claude", "codex", "antigravity"];

#[tokio::test]
async fn a_report_and_a_hook_of_one_wait_are_one_wait_and_one_notification_in_either_order() {
    for agent in HARNESSES {
        let hook = told_by(agent);
        for order in [["> blocked permission", hook], [hook, "> blocked permission"]] {
            let mut tab = Tab::open(agent).await;
            tab.run(&turn(agent)).await.run(&order[..1]).await;
            let first = match tab.row().live {
                Some(live) if live.state == LiveState::NeedsPermission => live.since_ms,
                _ => tab.row().attention.expect("a wait").since_ms,
            };
            tokio::time::sleep(Duration::from_millis(40)).await;
            tab.run(&order[1..]).await;
            let live = tab.live();
            assert_eq!(live.state, LiveState::NeedsPermission, "{agent} {order:?}");
            assert_eq!(live.since_ms, first, "{agent} {order:?}: the earlier time");
            // The hook's words; Antigravity's status line has none.
            let (phrase, detail) = match agent {
                "claude" => ("Wants to Run Bash", Some("npm test")),
                "codex" => ("Wants to Run Command", Some("npm test")),
                _ => ("Needs Permission", None),
            };
            assert_eq!(live.phrase, phrase, "{agent} {order:?}");
            assert_eq!(live.detail.as_deref(), detail, "{agent} {order:?}");
            assert!(tab.row().attention.is_none(), "{agent} {order:?}: said once");
            // Claude Code's notification of the same prompt, six seconds later.
            if agent == "claude" {
                tab.run(&["Notification"]).await;
            }
            assert_eq!(tab.told(), (1, 0), "{agent} {order:?}");
            assert!(tab.closed(), "{agent} {order:?}");
        }
    }
}

/// #796: at the same moment, from different threads.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_report_and_a_hook_that_arrive_at_the_same_moment_are_one_wait() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await;
    for round in 1..=60 {
        let (st, id) = (tab.st.clone(), tab.id.clone());
        let generation = tab.row().generation.unwrap();
        let start = std::sync::Arc::new(std::sync::Barrier::new(2));
        let reports = {
            let start = start.clone();
            std::thread::spawn(move || {
                let mut asks = report("blocked permission");
                asks.app = Some("codex".into());
                start.wait();
                st.registry().status_reported(&id, generation, asks);
            })
        };
        // The hook's route goes through other threads itself, so both orders come up.
        tokio::task::block_in_place(|| start.wait());
        tab.post("permission", event("codex", "PermissionRequest")).await;
        reports.join().unwrap();
        tab.look();
        assert_eq!(
            tab.says(),
            (LiveState::NeedsPermission, "Wants to Run Command".into()),
            "{round}"
        );
        tab.run(&["> working", "PostToolUse", "PreToolUse"]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{round}");
        assert_eq!(tab.told(), (round, 0), "{round}");
    }
}

/// The wait's end, as the harness reports it, with no key StackADE reads: Codex CLI's `y` and `p`, a key bound to another
/// answer, and a no. The guard on StackADE's typing stays closed.
#[tokio::test]
async fn a_reported_end_takes_the_row_out_of_needs_you_with_no_reminder() {
    for agent in ["claude", "codex"] {
        for order in [
            ["> blocked permission", "PermissionRequest"],
            ["PermissionRequest", "> blocked permission"],
        ] {
            for (over, says) in [("> working", LiveState::Working), ("> idle", LiveState::Idle)] {
                let why = format!("{agent} {order:?} {over}");
                let mut tab = Tab::open(agent).await;
                tab.run(&turn(agent)).await.run(&order).await.run(&[over]).await;
                assert_eq!(tab.live().state, says, "{why}");
                assert!(tab.closed(), "{why}: a report's word opens nothing");
                assert!(!tab.reminds(), "{why}");
                assert_eq!(tab.told(), (1, 0), "{why}");
                assert_eq!(tab.unread(), 0, "{why}");
            }
        }
    }
}

/// A wait that a hook told of by the row's status alone, with no request that StackADE keeps: Claude Code's
/// `permission_prompt` notification, and the start of its question tool. A report's end of it opens the guard no more than
/// one of a request does, in whichever order the two arrived; what opened it before does.
#[tokio::test]
async fn a_reported_end_opens_nothing_for_a_wait_only_the_status_tells() {
    for (hook, blocked) in [
        ("Notification", "> blocked permission"),
        ("PreToolUse:question", "> blocked question"),
    ] {
        for order in [
            vec![hook, blocked],
            vec![blocked, hook],
            vec![blocked, "later", "> working", hook],
        ] {
            for over in ["> working", "> idle", "> done", "> error", "> clear"] {
                let why = format!("{order:?} {over}");
                let mut tab = Tab::open("claude").await;
                tab.run(&turn("claude")).await.run(&order).await.run(&[over]).await;
                assert!(tab.closed(), "{why}");
                assert!(
                    !matches!(tab.live().state, LiveState::NeedsPermission | LiveState::NeedsQuestion),
                    "{why}"
                );
                assert_eq!(tab.told(), (1, 0), "{why}");
                tab.run(&["PostToolUse:question"]).await;
                assert!(!tab.closed(), "{why}: its own next event");
            }
        }
    }
}

/// Antigravity's flag that its prompt waits is taken back by its next status line or hook event, never by a report.
#[tokio::test]
async fn a_reported_end_opens_nothing_while_antigravitys_status_line_says_it_waits() {
    for order in [
        vec!["line pending", "> blocked permission"],
        vec!["> blocked permission", "line pending"],
        vec!["> blocked permission", "> working", "line pending"],
    ] {
        for over in ["> working", "> idle", "> done", "> error", "> clear"] {
            for opens in ["line idle", "PostToolUse"] {
                let why = format!("{order:?} {over} {opens}");
                let mut tab = Tab::open("antigravity").await;
                tab.run(&turn("antigravity")).await.run(&order).await.run(&[over]).await;
                assert!(tab.closed(), "{why}");
                assert!(tab.row().attention.is_none(), "{why}");
                tab.run(&[opens]).await;
                assert!(!tab.closed(), "{why}");
            }
        }
    }
}

/// Codex CLI: a letter that answers, then what each harness sends after a yes.
#[tokio::test]
async fn a_yes_by_a_letter_goes_on_to_done() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await;
    tab.run(&["PermissionRequest", "> blocked permission", "key y", "> working"])
        .await;
    assert_eq!(tab.live().state, LiveState::Working);
    tab.run(&["PostToolUse", "Stop", "> done"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert!(!tab.closed());
    assert_eq!((tab.told(), tab.unread()), ((1, 1), 1));
}

/// Codex CLI's no and Esc: it works on for a moment, and its Interrupt, the hook that ends the wait for the guard as it did
/// before, comes before its `idle` or after it.
#[tokio::test]
async fn codexs_no_ends_the_turn_in_either_order() {
    for asks in [
        ["PermissionRequest", "> blocked permission"],
        ["> blocked permission", "PermissionRequest"],
    ] {
        for ends in [["Interrupt", "> idle"], ["> idle", "Interrupt"]] {
            let why = format!("{asks:?} {ends:?}");
            let mut tab = Tab::open("codex").await;
            tab.run(&turn("codex")).await.run(&asks).await.run(&["> working"]).await;
            assert!(tab.closed(), "{why}");
            tab.run(&ends).await;
            assert_eq!(tab.live().state, LiveState::Idle, "{why}");
            assert!(!tab.closed(), "{why}");
            assert!(!tab.reminds(), "{why}");
            assert_eq!((tab.told(), tab.unread()), ((1, 0), 0), "{why}");
            tab.run(&["> idle", "> working", "UserPromptSubmit"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
        }
    }
}

/// Antigravity's no and Esc come with no hook at all: `idle` alone.
#[tokio::test]
async fn antigravitys_no_is_heard_from_its_report_alone() {
    for order in [
        ["> blocked permission", "line pending"],
        ["line pending", "> blocked permission"],
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.run(&turn("antigravity"))
            .await
            .run(&order)
            .await
            .run(&["> idle"])
            .await;
        assert_eq!(tab.live().state, LiveState::Idle, "{order:?}");
        assert!(tab.row().attention.is_none(), "{order:?}");
        assert!(tab.closed(), "{order:?}: until its status line says so");
        // The line that was on its way still has the flag; the next one doesn't.
        tab.run(&["line pending"]).await;
        assert!(tab.row().attention.is_none(), "{order:?}");
        tab.run(&["line idle"]).await;
        assert!(!tab.closed(), "{order:?}");
        assert_eq!((tab.told(), tab.unread()), ((1, 0), 0), "{order:?}");
    }
}

/// The notifier looks between a report and its hook, as it does within milliseconds of each change: the banner still names
/// the tool.
#[tokio::test]
async fn a_reported_waits_banner_has_the_words_of_the_hook_that_comes_after_it() {
    let (soon, bound) = (Duration::from_millis(60), Duration::from_millis(500));
    for (agent, words) in [("claude", "Wants to Run Bash"), ("codex", "Wants to Run Command")] {
        let mut tab = Tab::open(agent).await;
        tab.run(&turn(agent)).await;
        tab.report("blocked permission");
        assert_eq!(tab.says(), (LiveState::NeedsPermission, "Needs Permission".into()));
        tab.looks_after(soon);
        tokio::time::sleep(Duration::from_millis(2)).await;
        tab.post("permission", event(agent, "PermissionRequest")).await;
        tab.looks_after(soon);
        assert_eq!(tab.banners(), [words], "{agent}");
        tab.looks_after(bound);
        assert_eq!(tab.told(), (1, 0), "{agent}");
        assert!(tab.reminds(), "{agent}");

        // Answered before its hook came: there is nothing left to tell.
        tab.run(&["> working", "PostToolUse", "later"]).await;
        tab.report("blocked permission");
        tab.looks_after(soon);
        tab.report("working");
        tab.looks_after(soon);
        tab.looks_after(bound);
        assert_eq!(tab.told(), (1, 0), "{agent}");

        // One with no hook of its own is told without a tool's name.
        tab.run(&["later"]).await;
        tab.report("blocked permission");
        tab.looks_after(soon);
        assert_eq!(tab.banners().len(), 1, "{agent}");
        tab.looks_after(bound);
        assert_eq!(tab.banners(), [words, "Needs Permission"], "{agent}");
    }
    // Before any hook spoke, as with the question whether to trust the folder, no hook is waited for.
    let mut tab = Tab::open("claude").await;
    tab.report("blocked permission");
    tab.looks_after(soon);
    assert_eq!(tab.banners(), ["Needs Permission"]);
}

/// A hook that comes only after its wait was answered, and a new request after that one.
#[tokio::test]
async fn a_hook_after_its_waits_end_opens_nothing_and_a_new_request_does() {
    for agent in ["claude", "codex"] {
        for over in ["> working", "> idle"] {
            let why = format!("{agent} {over}");
            let mut tab = Tab::open(agent).await;
            tab.run(&turn(agent)).await;
            tab.run(&["> blocked permission", "later", over, "PermissionRequest"])
                .await;
            let state = tab.live().state;
            assert!(
                matches!(state, LiveState::Working | LiveState::Idle),
                "{why}: it opened again as {state:?}"
            );
            // What the hook told of keeps StackADE from typing, as it does with no reports.
            assert!(tab.closed(), "{why}");
            assert_eq!(tab.told(), (1, 0), "{why}");
            if over == "> idle" {
                tab.run(&["> working", "UserPromptSubmit"]).await;
            }
            for order in [
                ["PreToolUse:build", "> blocked permission", "PermissionRequest:build"],
                ["PreToolUse:build", "PermissionRequest:build", "> blocked permission"],
            ] {
                let before = tab.told().0;
                tab.run(&order).await;
                let live = tab.live();
                assert_eq!(live.state, LiveState::NeedsPermission, "{why} {order:?}");
                assert_eq!(live.detail.as_deref(), Some("npm run build"), "{why} {order:?}");
                assert_eq!(tab.told().0, before + 1, "{why} {order:?}");
                tab.run(&["> working", "PostToolUse:build"]).await;
                assert_eq!(tab.live().state, LiveState::Working, "{why} {order:?}");
            }
        }
    }
}

/// #713: Claude Code's `permission_prompt` notification comes seconds after the request, also after its answer.
#[tokio::test]
async fn the_notification_of_an_answered_prompt_is_no_wait() {
    let mut tab = Tab::open("claude").await;
    tab.run(&turn("claude")).await;
    tab.run(&["> blocked permission", "PermissionRequest", "> working", "Notification"])
        .await;
    assert_eq!(tab.live().state, LiveState::Working);
    tab.run(&["PostToolUse", "Notification"]).await;
    assert_eq!(tab.live().state, LiveState::Working);
    assert_eq!(tab.told(), (1, 0));
}

/// Claude Code's question to the person: the tool's start is a hook that tells of the wait, and so is its request.
#[tokio::test]
async fn a_question_is_one_wait_and_its_dismissal_ends_the_turn() {
    for order in [
        [
            "PreToolUse:question",
            "> blocked question",
            "PermissionRequest:question",
        ],
        [
            "> blocked question",
            "PreToolUse:question",
            "PermissionRequest:question",
        ],
    ] {
        for (over, says) in [("> working", LiveState::Working), ("> idle", LiveState::Idle)] {
            let mut tab = Tab::open("claude").await;
            tab.run(&turn("claude")).await.run(&order).await;
            assert_eq!(tab.live().state, LiveState::NeedsQuestion, "{order:?}");
            tab.run(&[over]).await;
            assert_eq!(tab.live().state, says, "{order:?} {over}");
            assert!(tab.closed(), "{order:?} {over}");
            assert_eq!(tab.told(), (1, 0), "{order:?} {over}");
        }
    }
}

/// Esc in a turn: `idle`, in both orders with Codex CLI's Interrupt. What is still on its way starts nothing.
#[tokio::test]
async fn idle_in_a_turn_ends_it_as_interrupted() {
    for (agent, cut, late) in [
        (
            "claude",
            vec!["> idle"],
            vec!["PostToolUse", "PreToolUse", "PostToolBatch"],
        ),
        ("codex", vec!["> idle"], vec!["PostToolUse", "PreToolUse"]),
        ("codex", vec!["Interrupt", "> idle"], vec!["PostToolUse"]),
        ("codex", vec!["> idle", "Interrupt"], vec!["PostToolUse"]),
        (
            "antigravity",
            vec!["> idle"],
            vec!["PostToolUse", "PreInvocation:next", "PreToolUse"],
        ),
    ] {
        let why = format!("{agent} {cut:?}");
        let mut tab = Tab::open(agent).await;
        tab.run(&turn(agent)).await.run(&cut).await;
        assert_eq!(tab.says(), (LiveState::Idle, String::new()), "{why}");
        for event in late {
            tab.run(&[event]).await;
            assert_eq!(tab.live().state, LiveState::Idle, "{why} {event}");
        }
        assert!(!tab.closed(), "{why}");
        assert_eq!((tab.told(), tab.unread()), ((0, 0), 0), "{why}");
        // The next message starts one, whichever comes first.
        tab.run(&turn(agent)[usize::from(agent == "claude")..]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{why}");
    }
}

/// Thinking is a turn too: Esc mid-reply, before any tool.
#[tokio::test]
async fn idle_while_it_thinks_ends_the_turn_too() {
    let mut tab = Tab::open("claude").await;
    tab.run(&["SessionStart", "> working", "UserPromptSubmit"]).await;
    assert_eq!(tab.says(), (LiveState::Working, "Thinking".into()));
    tab.run(&["> idle"]).await;
    assert_eq!(tab.live().state, LiveState::Idle);
    assert_eq!((tab.told(), tab.unread()), ((0, 0), 0));
}

/// Esc right after sending: Claude Code's hook of the message comes after the `idle` that ended its turn.
#[tokio::test]
async fn esc_right_after_sending_leaves_no_turn_behind() {
    let mut tab = Tab::open("claude").await;
    tab.run(&["SessionStart", "> working", "> idle", "UserPromptSubmit"])
        .await;
    assert_eq!(tab.live().state, LiveState::Idle);
    // The next message, which is a turn.
    tab.run(&["> working", "UserPromptSubmit", "PreToolUse"]).await;
    assert_eq!(tab.live().state, LiveState::Working);
    tab.run(&["PostToolUse", "Stop", "settled", "> done"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
    // The same after a turn that ended, whose Done the person has read.
    tab.run(&["> working", "> idle", "UserPromptSubmit"]).await;
    assert_ne!(tab.live().state, LiveState::Working);
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
}

/// Two messages sent at once with Esc between them: the first one's hook, refused as late, is followed by the second's.
#[tokio::test]
async fn a_message_right_after_an_esc_starts_its_turn_whichever_hook_comes_first() {
    for order in [
        ["> working", "UserPromptSubmit", "UserPromptSubmit"],
        ["UserPromptSubmit", "> working", "UserPromptSubmit"],
        ["UserPromptSubmit", "UserPromptSubmit", "> working"],
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&["SessionStart", "> working", "> idle"])
            .await
            .run(&order)
            .await;
        assert_eq!(tab.live().state, LiveState::Working, "{order:?}");
    }
    // The first one's hook never came, or was the second's after all.
    let mut tab = Tab::open("claude").await;
    tab.run(&["SessionStart", "> working", "> idle", "UserPromptSubmit", "> working"])
        .await;
    assert_eq!(tab.live().state, LiveState::Working);
}

/// Codex CLI and Antigravity send `idle` once the person types, and each harness may send `working` after its Stop.
#[tokio::test]
async fn idle_and_working_change_nothing_on_a_done_row() {
    for agent in HARNESSES {
        for after in [
            vec!["> done", "> idle"],
            vec!["> idle"],
            vec!["> working"],
            vec!["> done", "> working"],
            vec!["> working", "> done", "> idle"],
        ] {
            let mut tab = Tab::open(agent).await;
            tab.run(&turn(agent))
                .await
                .run(&["PostToolUse", "Stop", "settled"])
                .await;
            let done = tab.live();
            assert_eq!(done.state, LiveState::Done, "{agent}");
            tab.run(&after).await;
            assert_eq!(tab.live(), done, "{agent} {after:?}");
            assert_eq!((tab.told(), tab.unread()), ((0, 1), 1), "{agent} {after:?}");
            // And the next message is a turn as ever, also where its hook comes before its report.
            let message = match agent {
                "antigravity" => "PreInvocation",
                _ => "UserPromptSubmit",
            };
            tab.run(&[message]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{agent} {after:?}");
            tab.run(&["> working", "PreToolUse"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{agent} {after:?}");
        }
    }
}

/// `done` before the Stop, and Claude Code's `idle` while its Stop is held, take nothing from the turn.
#[tokio::test]
async fn a_done_reported_before_the_stop_waits_for_it() {
    for steps in [
        vec!["> done", "Stop", "settled"],
        vec!["Stop", "> done", "> idle", "settled"],
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&turn("claude")).await.run(&["PostToolUse"]).await;
        let sent = Instant::now();
        tab.run(&steps[..1]).await;
        let state = tab.live().state;
        // Working until the hold of a `Stop` is over, which it may be by now on a busy PC. A `done` alone never ends the turn.
        let held = steps[0] == "> done" || sent.elapsed() < settle("claude");
        let over = !held && state == LiveState::Done;
        assert!(state == LiveState::Working || over, "{steps:?}: {state:?}");
        tab.run(&steps[1..]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{steps:?}");
        assert_eq!((tab.told(), tab.unread()), ((0, 1), 1), "{steps:?}");
    }
}

/// Antigravity's plan review reports `blocked` right after its Stop: one wait, in the place of Done, in either order.
#[tokio::test]
async fn a_plan_review_after_the_stop_takes_the_place_of_done() {
    for order in [["Stop", "> blocked permission"], ["> blocked permission", "Stop"]] {
        let mut tab = Tab::open("antigravity").await;
        tab.run(&turn("antigravity")).await.run(&["PostToolUse"]).await;
        tab.run(&order).await;
        assert_eq!(tab.live().state, LiveState::NeedsPermission, "{order:?}");
        assert_eq!(tab.told().0, 1, "{order:?}");
        assert!(tab.closed(), "{order:?}");
        tab.run(&["> working"]).await;
        assert_ne!(tab.live().state, LiveState::NeedsPermission, "{order:?}");
        tab.run(&["PreInvocation"]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{order:?}");
        assert_eq!(tab.told().0, 1, "{order:?}");
        // No hook ever told of it, so its end is the guard's too.
        assert!(!tab.closed(), "{order:?}");
    }
}

/// A subagent's request, with the turn in front still going and after its Stop. A no ends only the subagent's.
#[tokio::test]
async fn a_subagents_wait_shows_on_the_row_and_its_no_doesnt_end_the_turn_in_front() {
    let root = |blocked: &'static str, over: &'static str| [blocked, over];
    for [blocked, over] in [
        root("> blocked permission", "> working"),
        root("> blocked permission id=a1", "> clear id=a1"),
        root("> blocked permission id=a1", "> idle id=a1"),
    ] {
        for hook_first in [true, false] {
            let why = format!("{blocked}, hook first {hook_first}");
            let mut tab = Tab::open("claude").await;
            tab.run(&["SessionStart", "> working", "UserPromptSubmit", "SubagentStart:sub"])
                .await;
            let asks = if hook_first {
                ["PermissionRequest:sub", blocked]
            } else {
                [blocked, "PermissionRequest:sub"]
            };
            tab.run(&asks).await;
            assert_eq!(tab.live().state, LiveState::NeedsPermission, "{why}");
            tab.run(&[over]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
            assert!(tab.closed(), "{why}");
            assert_eq!((tab.told(), tab.unread()), ((1, 0), 0), "{why}");
            tab.run(&["PostToolUse", "Stop"]).await;
        }
    }
}

/// Codex CLI's subagent after the parent's Stop, as recorded: its own tool's start turns the row to Working, the no is a
/// `done` with no hook (`idle` once the person has typed), and the row says the Done it said before.
#[tokio::test]
async fn a_subagents_no_after_the_parents_stop_brings_the_done_back() {
    for order in [
        ["PermissionRequest:sub", "> blocked permission"],
        ["> blocked permission", "PermissionRequest:sub"],
    ] {
        for no in ["key y", "key Esc"] {
            for over in ["> done", "> idle"] {
                let why = format!("{order:?} {no} {over}");
                let mut tab = Tab::open("codex").await;
                tab.run(&turn("codex")).await;
                tab.run(&["PostToolUse", "Stop", "> done"]).await;
                let done = tab.live();
                assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
                tab.run(&["PreToolUse:sub"]).await;
                assert_eq!(tab.live().state, LiveState::Working, "{why}");
                tab.run(&order).await;
                assert_eq!(tab.live().state, LiveState::NeedsPermission, "{why}");
                tab.run(&[no, over]).await;
                assert_eq!(tab.live(), done, "{why}: the first Done, with its time");
                // The Done was told and counted before the wait.
                assert_eq!((tab.told(), tab.unread()), ((1, 1), 1), "{why}");
                // A subagent that works on says so, and the next message is a turn.
                tab.run(&["PreToolUse:sub"]).await;
                assert_eq!(tab.live().state, LiveState::Working, "{why}");
                tab.run(&["PostToolUse:sub", "> working", "UserPromptSubmit"]).await;
                assert_eq!(tab.live().state, LiveState::Working, "{why}");
            }
        }
    }
}

/// The other subagent still runs its command when the first one's request is refused.
#[tokio::test]
async fn a_subagents_no_after_the_parents_stop_leaves_another_ones_work_on_the_row() {
    for over in ["> done", "> idle"] {
        let mut tab = Tab::open("codex").await;
        tab.run(&turn("codex")).await;
        tab.run(&["PostToolUse", "Stop", "> done", "PreToolUse:sub2", "PreToolUse:sub"])
            .await;
        tab.run(&["PermissionRequest:sub", "> blocked permission", "key y", over])
            .await;
        assert_eq!(tab.live().state, LiveState::Working, "{over}");
        assert_eq!((tab.told(), tab.unread()), ((1, 1), 1), "{over}");
        // Its command ran, and nothing says that it still works once the next request is refused.
        tab.run(&["PostToolUse:sub2", "PreToolUse:sub", "PermissionRequest:sub"])
            .await;
        tab.run(&["> blocked permission", "key y", over]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{over}");
    }
}

/// Esc in the main turn, and a background subagent that asks right after: its hook looks like one of the turn that was cut
/// short, until its report comes.
#[tokio::test]
async fn a_subagents_request_right_after_an_esc_keeps_its_words() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await;
    tab.run(&["> idle", "PreToolUse:sub", "PermissionRequest:sub"]).await;
    assert_eq!(tab.live().state, LiveState::Idle, "it may be the cut turn's");
    assert!(tab.closed());
    tab.run(&["> blocked permission"]).await;
    assert_eq!(tab.says(), (LiveState::NeedsPermission, "Wants to Run Command".into()));
    assert_eq!(tab.told(), (1, 0));
    // Its end is an end.
    tab.run(&["> idle"]).await;
    assert_eq!(tab.live().state, LiveState::Idle);
    assert!(tab.closed());
}

/// Two requests open at once: each was told by its hook, and the harness reports the second one's prompt once the first is
/// answered. It is the wait the second hook told of, with that one's words and time.
#[tokio::test]
async fn a_queued_request_that_shows_after_the_first_ones_end_is_told_once_in_its_own_words() {
    for (agent, order) in [
        (
            "claude",
            vec!["> blocked permission", "PermissionRequest", "PermissionRequest:build"],
        ),
        (
            "codex",
            vec!["PermissionRequest", "> blocked permission", "PermissionRequest:build"],
        ),
        (
            "codex",
            vec!["PermissionRequest", "PermissionRequest:build", "> blocked permission"],
        ),
    ] {
        for answer in [vec![], vec!["key Enter"], vec!["key y"]] {
            let why = format!("{agent} {order:?} {answer:?}");
            let mut tab = Tab::open(agent).await;
            tab.run(&turn(agent)).await.run(&order).await;
            let second = tab.live();
            assert_eq!(second.detail.as_deref(), Some("npm run build"), "{why}");
            assert_eq!(tab.told(), (2, 0), "{why}");
            tab.run(&answer).await.run(&["> working"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
            tab.run(&["> blocked permission"]).await;
            assert_eq!(tab.live(), second, "{why}");
            assert_eq!(tab.told(), (2, 0), "{why}: it was told");
            assert!(tab.banners().iter().all(|b| b.starts_with("Wants to Run")), "{why}");
            assert!(tab.reminds(), "{why}: it still waits");
            tab.run(&["PostToolUse", "> working", "PostToolUse:build"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
            // Nothing of them is left for the next one, whose report comes first.
            tab.run(&["> blocked permission"]).await;
            assert_eq!(tab.live().detail, None, "{why}");
        }
    }
}

/// Of several that are left StackADE doesn't know which one shows, so it says no more than the report does.
#[tokio::test]
async fn of_two_queued_requests_the_row_names_neither() {
    let mut tab = Tab::open("claude").await;
    tab.run(&turn("claude")).await;
    tab.run(&[
        "> blocked permission",
        "PermissionRequest",
        "PermissionRequest:build",
        "PermissionRequest:sub",
    ])
    .await;
    assert_eq!(tab.told(), (3, 0));
    tab.run(&["> working", "> blocked permission"]).await;
    let live = tab.live();
    assert_eq!((live.phrase.as_str(), live.detail), ("Needs Permission", None));
    assert_eq!(tab.told(), (3, 0));
}

/// Claude Code's hook of a first request comes only after the second one's report.
#[tokio::test]
async fn a_first_waits_hook_after_the_second_ones_report_is_the_first_ones() {
    let mut tab = Tab::open("claude").await;
    tab.run(&turn("claude")).await;
    tab.run(&["> blocked permission", "later", "> working", "> blocked permission"])
        .await;
    let second = tab.live().since_ms;
    for (hook, says) in [
        ("PermissionRequest", None),
        ("PermissionRequest:build", Some("npm run build")),
    ] {
        // As in `run`.
        tokio::time::sleep(Duration::from_millis(2)).await;
        tab.post("permission", event("claude", hook)).await;
        assert_eq!(tab.live().detail.as_deref(), says, "{hook}: another one's words");
        tab.looks_after(Duration::from_millis(60));
    }
    let live = tab.live();
    assert_eq!((live.detail.as_deref(), live.since_ms), (Some("npm run build"), second));
    // The two waits, each once, and the second in its own words.
    assert_eq!(tab.told(), (2, 0));
    assert_eq!(tab.banners(), ["Needs Permission", "Wants to Run Bash"]);
    // So with the first one's notification.
    let mut tab = Tab::open("claude").await;
    tab.run(&turn("claude")).await;
    tab.run(&["> blocked permission", "PermissionRequest", "> working", "PostToolUse"])
        .await;
    tab.run(&["> blocked permission", "Notification", "PermissionRequest:build"])
        .await;
    assert_eq!(tab.live().detail.as_deref(), Some("npm run build"));
    assert_eq!(tab.told(), (2, 0));
}

/// The question a harness starts with has no hook, and the first one of its session is no late word of it.
#[tokio::test]
async fn a_request_soon_after_the_trust_question_is_not_taken_for_it() {
    let mut tab = Tab::open("claude").await;
    tab.run(&["> blocked permission", "> clear"]).await;
    tab.run(&turn("claude")).await;
    tab.run(&["> blocked permission", "PermissionRequest"]).await;
    assert_eq!(tab.live().detail.as_deref(), Some("npm test"));
}

/// A no by a key bound to it in Claude Code: the hooks' status still waits, for StackADE's typing alone. The next Enter, on
/// `/model`, opens that as before, and starts no turn on the row.
#[tokio::test]
async fn an_answer_key_after_the_reported_end_leaves_the_row_as_the_harness_said() {
    for (agent, asked) in [("claude", vec![]), ("codex", vec!["Stop", "> done", "PreToolUse:sub"])] {
        for key in ["key Enter", "key Esc", "key 1"] {
            let why = format!("{agent} {key}");
            let mut tab = Tab::open(agent).await;
            tab.run(&turn(agent)).await.run(&asked).await;
            let ask = if asked.is_empty() {
                "PermissionRequest"
            } else {
                "PermissionRequest:sub"
            };
            tab.run(&["> blocked permission", ask, "> idle"]).await;
            let before = tab.live();
            assert!(matches!(before.state, LiveState::Idle | LiveState::Done), "{why}");
            assert!(tab.closed(), "{why}");
            tab.run(&[key]).await;
            assert_eq!(tab.live(), before, "{why}");
            assert!(!tab.closed(), "{why}: as an answer key opened it before");
            tab.run(&["> working", "UserPromptSubmit"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
        }
    }
}

/// #719: a harness that reports nothing keeps its answer keys.
#[tokio::test]
async fn the_answer_keys_stay_with_no_reports() {
    for agent in ["claude", "codex"] {
        for key in ["key Enter", "key Esc"] {
            let mut tab = Tab::open(agent).await;
            tab.run(&["SessionStart", "UserPromptSubmit", "PreToolUse", "PermissionRequest"])
                .await;
            assert_eq!(tab.live().state, LiveState::NeedsPermission, "{agent}");
            tab.run(&[key]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{agent} {key}");
            assert!(!tab.closed(), "{agent} {key}");
        }
    }
}

/// A key opens the guard as it did, and only the harness's own word ends a wait it still reports.
#[tokio::test]
async fn an_answer_key_opens_nothing_while_the_wait_is_reported() {
    for order in [
        ["PermissionRequest", "> blocked permission"],
        ["> blocked permission", "PermissionRequest"],
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&turn("claude"))
            .await
            .run(&order)
            .await
            .run(&["key Enter"])
            .await;
        assert!(tab.closed(), "{order:?}");
        assert_eq!(tab.live().state, LiveState::NeedsPermission, "{order:?}");
        tab.run(&["> working"]).await;
        assert!(!tab.closed(), "{order:?}: the key and the report, both");
        assert_eq!(tab.live().state, LiveState::Working, "{order:?}");
        assert_eq!(tab.told(), (1, 0), "{order:?}");
    }
}

fn has_a_question() -> (LiveState, String) {
    (LiveState::NeedsQuestion, "Has a Question".into())
}

/// #797: the question Codex CLI queues while it works, with its reports and without. Nothing that goes on beside it ends
/// it, and what the turn does meanwhile isn't told.
#[tokio::test]
async fn a_queued_question_waits_until_the_next_message_the_turns_end_or_an_interrupt() {
    for reports in [true, false] {
        for (end, state, dones) in [
            (vec!["UserPromptSubmit:recorded"], LiveState::Working, 0),
            (vec!["Stop:recorded", "> done"], LiveState::Done, 1),
            (vec!["> idle", "Interrupt:recorded"], LiveState::Idle, 0),
            (vec!["SessionEnd"], LiveState::Ended, 0),
        ] {
            let steps = |steps: &[&'static str]| -> Vec<&'static str> {
                let kept = steps.iter().filter(|step| reports || !step.starts_with("> "));
                kept.copied().collect()
            };
            let why = format!("{end:?}, reports: {reports}");
            let mut tab = Tab::open("codex").await;
            tab.run(&steps(&turn("codex"))).await;
            tab.run(&["PostToolUse", "PreToolUse:queued"]).await;
            let asked = tab.live();
            assert_eq!(
                (asked.state, asked.phrase.as_str()),
                (LiveState::NeedsQuestion, "Has a Question")
            );
            assert_eq!(asked.detail, None, "{why}");
            for beside in [
                "PostToolUse:queued",
                "PreToolUse:queued",
                "> working",
                "PreToolUse",
                "PostToolUse",
                "PreToolUse:sub",
                "PostToolUse:sub",
                "UserPromptSubmit:sub",
                "key y",
                "key 1",
                "key Enter",
                "key Esc",
            ] {
                tab.run(&steps(&[beside])).await;
                assert_eq!(tab.says(), has_a_question(), "{why}: {beside}");
                assert_eq!(tab.live().since_ms, asked.since_ms, "{why}: {beside}");
                assert!(tab.closed(), "{why}: {beside}");
            }
            assert_eq!(tab.told(), (1, 0), "{why}");
            tab.run(&steps(&end)).await;
            assert_eq!(tab.live().state, state, "{why}");
            assert!(!tab.closed(), "{why}");
            assert_eq!(tab.told(), (1, dones), "{why}");
            assert_eq!(tab.unread(), dones as u32, "{why}");
            assert!(!tab.reminds(), "{why}");
            // Nothing of it is left.
            tab.run(&steps(&["> working", "UserPromptSubmit:recorded", "PreToolUse"]))
                .await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
        }
    }
}

/// A permission that Codex CLI asks for while a question is queued, as recorded (`async-a`): it shows first, and the
/// question comes back after it as the wait it was, told once and reminded of again.
#[tokio::test]
async fn a_permission_shows_before_a_queued_question_which_comes_back_after_it() {
    for reports in [true, false] {
        for order in [
            ["PermissionRequest", "> blocked permission"],
            ["> blocked permission", "PermissionRequest"],
        ] {
            let why = format!("{order:?}, reports: {reports}");
            let steps = |steps: &[&'static str]| -> Vec<&'static str> {
                let kept = steps.iter().filter(|step| reports || !step.starts_with("> "));
                kept.copied().collect()
            };
            let mut tab = Tab::open("codex").await;
            tab.run(&steps(&["> working", "SessionStart", "UserPromptSubmit"]))
                .await;
            tab.run(&["PreToolUse:queued", "PostToolUse:queued"]).await;
            let asked = tab.live();
            tab.run(&["PreToolUse"]).await.run(&steps(&order)).await;
            assert_eq!(
                tab.says(),
                (LiveState::NeedsPermission, "Wants to Run Command".into()),
                "{why}"
            );
            assert_eq!(tab.told(), (2, 0), "{why}");
            tab.run(&steps(&["key Enter", "> working"])).await;
            assert_eq!(tab.live(), asked, "{why}");
            assert!(tab.closed(), "{why}: the question is still there");
            assert_eq!(tab.told(), (2, 0), "{why}: it was told");
            assert_eq!(tab.banners(), ["Has a Question", "Wants to Run Command"], "{why}");
            assert!(tab.reminds(), "{why}: it still waits");
            tab.run(&["PostToolUse"]).await;
            assert_eq!(tab.live(), asked, "{why}");
            tab.run(&steps(&["Stop:recorded", "> done"])).await;
            assert_eq!(tab.says(), (LiveState::Done, "Done".into()), "{why}");
            assert!(!tab.closed(), "{why}");
            assert_eq!((tab.told(), tab.unread()), ((2, 1), 1), "{why}");
        }
    }
}

/// The question first shows only once a permission is answered: it was not told before.
#[tokio::test]
async fn a_question_queued_behind_an_open_permission_is_told_once_it_shows() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await;
    tab.run(&["PermissionRequest:sub", "> blocked permission", "PreToolUse:queued"])
        .await;
    assert_eq!(tab.live().state, LiveState::NeedsPermission);
    assert_eq!(tab.told(), (1, 0));
    tab.run(&["> working"]).await;
    assert_eq!(tab.says(), has_a_question());
    assert_eq!(tab.told(), (2, 0));
    assert!(tab.reminds());
}

/// Another question is another wait, and the message ends both.
#[tokio::test]
async fn a_second_queued_question_is_told_and_one_message_ends_them() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await;
    tab.run(&["PreToolUse:queued", "PostToolUse:queued", "PreToolUse:queued2"])
        .await;
    assert_eq!(tab.says(), has_a_question());
    assert_eq!(tab.told(), (2, 0));
    tab.run(&["UserPromptSubmit:recorded"]).await;
    assert_eq!(tab.live().state, LiveState::Working);
    assert!(!tab.closed());
}

/// Codex CLI reports the turn's end or its interrupt before the hook that says so comes, and after an error none may come.
/// The row follows the report; StackADE's typing waits for the hook, or for a key.
#[tokio::test]
async fn a_reported_end_of_the_turn_takes_a_queued_question_off_the_row_and_opens_nothing() {
    for over in ["> idle", "> done", "> error", "> clear"] {
        for opens in [
            "Stop:recorded",
            "Interrupt:recorded",
            "UserPromptSubmit:recorded",
            "key y",
        ] {
            let why = format!("{over} {opens}");
            let mut tab = Tab::open("codex").await;
            tab.run(&turn("codex")).await;
            tab.run(&["PreToolUse:queued", "PostToolUse:queued", "key y", over])
                .await;
            let state = if over == "> idle" {
                LiveState::Idle
            } else {
                LiveState::Working
            };
            assert_eq!(tab.live().state, state, "{why}");
            assert!(tab.closed(), "{why}: a report's word opens nothing");
            assert!(!tab.reminds(), "{why}");
            tab.run(&[opens]).await;
            assert!(!tab.closed(), "{why}");
            assert_ne!(tab.live().state, LiveState::NeedsQuestion, "{why}");
            assert_eq!(tab.told().0, 1, "{why}");
        }
    }
}

/// Esc while the hook of the question is on its way: the turn that asked is over.
#[tokio::test]
async fn a_queued_questions_hook_after_the_interrupt_raises_none() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await;
    tab.run(&["> idle", "PreToolUse:queued", "Interrupt:recorded"]).await;
    assert_eq!(tab.live().state, LiveState::Idle);
    assert!(!tab.closed());
    assert_eq!(tab.told(), (0, 0));
    tab.run(&["> working", "UserPromptSubmit:recorded", "PreToolUse:queued"])
        .await;
    assert_eq!(tab.says(), has_a_question(), "the next turn's own");
}

/// Codex CLI's compaction goes on with the same turn; a new session drops the question.
#[tokio::test]
async fn a_compaction_keeps_a_queued_question_and_a_new_session_drops_it() {
    for (source, stays) in [
        ("compact", true),
        ("clear", false),
        ("startup", false),
        ("resume", false),
        ("fork", false),
    ] {
        let mut tab = Tab::open("codex").await;
        tab.run(&["SessionStart", "UserPromptSubmit", "PreToolUse:queued"])
            .await;
        let mut start = event("codex", "SessionStart");
        start["source"] = json!(source);
        tab.post("event", start).await;
        assert_eq!(tab.closed(), stays, "{source}");
        assert_eq!(tab.live().state == LiveState::NeedsQuestion, stays, "{source}");
    }
}

/// Claude Code and Codex CLI compact by themselves in the middle of a session, also while a prompt is open, and send a
/// `SessionStart` for it. In a tab where hooks alone name the harness that is no start of another process either: the wait
/// keeps its time and words, is told once, and its reported end takes it off the row, as where the watcher names it.
#[tokio::test]
async fn a_compaction_leaves_an_open_wait_as_it_is_where_hooks_alone_name_the_harness() {
    for agent in ["claude", "codex"] {
        for (waits, dones, hook_told) in [
            (vec!["> blocked permission", "PermissionRequest"], 0, true),
            (vec!["PermissionRequest", "> blocked permission"], 0, true),
            (vec!["> blocked permission"], 0, false),
            // A background subagent's, after its parent's turn.
            (
                vec![
                    "Stop",
                    "> done",
                    "settled",
                    "> blocked permission",
                    "PermissionRequest:sub",
                ],
                1,
                true,
            ),
        ] {
            let mut ends = Vec::new();
            for in_wsl in [true, false] {
                let why = format!("{agent} {waits:?}, in wsl: {in_wsl}");
                let mut tab = if in_wsl {
                    Tab::in_wsl(agent).await
                } else {
                    Tab::typed(agent).await
                };
                tab.run(&["SessionStart", "> working", "UserPromptSubmit", "PreToolUse"])
                    .await
                    .run(&waits)
                    .await;
                let asks = tab.live();
                assert_eq!(asks.state, LiveState::NeedsPermission, "{why}");
                tab.run(&["SessionStart:compact"]).await;
                assert_eq!(tab.told(), (1, dones), "{why}");
                assert_eq!(tab.live(), asks, "{why}");
                assert!(tab.closed(), "{why}");
                tab.run(&["> working"]).await;
                assert_ne!(tab.live().state, LiveState::NeedsPermission, "{why}: its end");
                // No report opens the guard for a wait that a hook told of.
                assert_eq!(tab.closed(), hook_told, "{why}: its end");
                assert_eq!(tab.told(), (1, dones), "{why}: its end");
                assert!(!tab.reminds(), "{why}: its end");
                ends.push((tab.says(), tab.row().attention));
            }
            assert_eq!(ends[0], ends[1], "{agent} {waits:?}");
        }
        // Any other start may be another process's, with what was printed since the last one was killed.
        for source in ["startup", "resume", "clear", "fork"] {
            let mut tab = Tab::in_wsl(agent).await;
            tab.run(&["SessionStart", "> blocked permission"]).await;
            assert!(tab.closed(), "{agent} {source}");
            tab.run(&[&format!("SessionStart:{source}")]).await;
            assert!(!tab.closed(), "{agent} {source}");
        }
    }
}

/// A turn that fails sends no hook, and a version that reports nothing says nothing at all. The conversation the person
/// starts or picks next in the same Codex CLI, or in one started again after a crash, ends the question with its first
/// message at the latest, though the row doesn't follow it: it began in a turn that never ended.
#[tokio::test]
async fn a_queued_question_of_a_failed_turn_ends_with_the_next_conversation() {
    for failed in [None, Some("> error")] {
        // The last one's start is lost.
        for start in ["startup", "clear", "resume", "fork", ""] {
            let why = format!("{failed:?} {start:?}");
            let mut tab = Tab::open("codex").await;
            tab.run(&[
                "SessionStart",
                "UserPromptSubmit",
                "PreToolUse:queued",
                "PostToolUse:queued",
            ])
            .await;
            tab.run(failed.as_slice()).await;
            assert!(tab.closed(), "{why}");
            if !start.is_empty() {
                tab.run(&[&format!("s2 SessionStart:{start}")]).await;
            }
            tab.run(&["s2 UserPromptSubmit"]).await;
            assert!(!tab.closed(), "{why}");
            assert_eq!(tab.says(), (LiveState::Working, "Working".into()), "{why}");
            assert_eq!(tab.told(), (1, 0), "{why}");
            assert!(!tab.reminds(), "{why}");
            tab.run(&["s2 PreToolUse", "s2 PostToolUse", "s2 Stop"]).await;
            assert!(!tab.closed(), "{why}");
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
        }
    }
}

/// A Codex CLI that a tool of the asking turn runs looks the same as the next conversation, until the turn it runs in goes
/// on: the question is then back as the wait it was, told once.
#[tokio::test]
async fn a_queued_question_is_back_once_the_turn_a_nested_session_ran_in_goes_on() {
    for reports in [true, false] {
        for goes_on in ["PostToolUse", "PreToolUse", "SessionStart:compact"] {
            let why = format!("{goes_on}, reports: {reports}");
            let mut tab = Tab::open("codex").await;
            if reports {
                tab.run(&["> working"]).await;
            }
            tab.run(&["SessionStart", "UserPromptSubmit", "PreToolUse:queued", "PreToolUse"])
                .await;
            let asked = tab.live();
            tab.run(&["s2 SessionStart", "s2 UserPromptSubmit", "s2 PreToolUse", "s2 Stop"])
                .await;
            // A subagent may outlive the turn, so its word is none of that.
            tab.run(&["PostToolUse:sub"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}");
            assert!(!tab.closed(), "{why}");
            tab.run(&[goes_on]).await;
            assert_eq!(tab.says(), has_a_question(), "{why}");
            assert_eq!(tab.live().since_ms, asked.since_ms, "{why}");
            assert!(tab.closed(), "{why}");
            assert_eq!(tab.told(), (1, 0), "{why}");
            assert!(tab.reminds(), "{why}");
            tab.run(&["Stop:recorded"]).await;
            assert!(!tab.closed(), "{why}");
            assert_eq!(tab.live().state, LiveState::Done, "{why}");
        }
    }
}

/// The asking turn's own permission request is its word too: the question is back behind that prompt, and shows once it is
/// answered. A subagent's request says nothing of the turn, nor does another session's.
#[tokio::test]
async fn a_queued_question_is_back_behind_the_next_permission_its_turn_asks_for() {
    for (asks, back) in [
        ("PermissionRequest", true),
        ("PermissionRequest:sub", false),
        ("s2 PermissionRequest", false),
    ] {
        let mut tab = Tab::open("codex").await;
        tab.run(&["SessionStart", "UserPromptSubmit", "PreToolUse:queued", "PreToolUse"])
            .await;
        let asked = tab.live();
        tab.run(&["s2 SessionStart", "s2 UserPromptSubmit"]).await;
        assert!(!tab.closed(), "{asks}");
        tab.run(&[asks]).await;
        if !asks.starts_with("s2") {
            assert_eq!(tab.live().state, LiveState::NeedsPermission, "{asks}");
        }
        tab.run(&["key Enter"]).await;
        assert_eq!(tab.closed(), back, "{asks}");
        assert_eq!(tab.live().state == LiveState::NeedsQuestion, back, "{asks}");
        if back {
            assert_eq!(tab.live(), asked, "{asks}");
            assert_eq!(tab.told(), (2, 0), "{asks}: the question was told before");
            assert!(tab.reminds(), "{asks}");
        }
    }
}

/// The turn's own prompt keeps its rules beside another session: nothing of that one opens it.
#[tokio::test]
async fn another_session_ends_no_request_of_the_first_one() {
    let mut tab = Tab::open("codex").await;
    tab.run(&[
        "SessionStart",
        "UserPromptSubmit",
        "PreToolUse:queued",
        "PermissionRequest",
    ])
    .await;
    let asks = tab.live();
    tab.run(&[
        "s2 SessionStart",
        "s2 UserPromptSubmit",
        "s2 PermissionRequest",
        "s2 Stop",
    ])
    .await;
    assert_eq!(tab.live(), asks);
    assert!(tab.closed());
    tab.run(&["key Enter"]).await;
    assert!(!tab.closed());
}

/// Codex CLI asks in the Sidebar Shell, where the watcher can't always see it (WSL), and the person moves that shell to a
/// tab: the question it queued goes with it, with its time, and is told once.
#[test]
fn a_queued_question_of_the_sidebar_shell_goes_with_it_to_its_tab() {
    let shell = || Relaunch {
        elevated: false,
        profile_id: "wsl".into(),
        agent: None,
        cwd: "C:/work".into(),
        mode: None,
        name: "WSL".into(),
        preset: None,
    };
    let now_ms = || {
        let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
        since.unwrap().as_millis() as u64
    };
    let by = Reporter {
        agent: Some("codex"),
        session: Some("s1"),
        ..Reporter::from("a")
    };
    let reg = Registry::new();
    let mut clock = Instant::now();
    let mut engine = Engine::starting_at(clock - Duration::from_secs(600));
    engine.set_view(away(), clock - Duration::from_secs(600));
    let mut looks = || {
        clock += Duration::from_secs(4);
        let (rows, waits) = reg.snapshot_to_tell();
        let settings = NotifySettings::default();
        let none = (HashSet::new(), HashMap::new());
        engine.observe(&rows, &waits, &[], &none.0, &none.1, &settings, NOON, clock)
    };
    looks();
    reg.open_panel("a", shell(), "C:/work".into(), 7, || None);
    for step in ["UserPromptSubmit", "PreToolUse:queued"] {
        let body = event("codex", step);
        reg.question_followed(by, &body);
        reg.update_live_event(by, &body, step == "UserPromptSubmit", |prev| {
            fold_event(prev, &body, now_ms())
        });
    }
    assert!(looks().is_empty(), "the Sidebar Shell has no row");
    std::thread::sleep(Duration::from_millis(5));
    let moved_ms = now_ms();
    reg.adopt("a", shell(), "C:/work".into(), 7, || None);
    let live = reg.row("a").unwrap().live.expect("a live status");
    assert_eq!((live.state, live.phrase), has_a_question());
    assert!(live.since_ms < moved_ms, "it waits since it was asked");
    assert!(reg.awaits_answer("a"));
    assert_eq!(reg.type_unless_asking("a", || ()), None);
    let told = looks();
    assert_eq!(told.len(), 1);
    assert_eq!(told[0].banner.as_ref().unwrap().body, "Has a Question");
    assert!(looks().is_empty(), "told once");
    // Its first hook in the tab names the harness there, and the next message ends the question.
    let turn = HarnessReport::Turn {
        agent: "codex",
        session_id: Some("s1"),
        dir: None,
        starts: true,
    };
    reg.report_harness(by, turn);
    assert!(reg.awaits_answer("a"));
    reg.question_followed(by, &event("codex", "UserPromptSubmit"));
    assert!(!reg.awaits_answer("a"));
}

/// No subagent's queued question is recorded, so its event says no more than any other tool's.
#[tokio::test]
async fn a_subagents_queued_question_raises_none() {
    let mut tab = Tab::open("codex").await;
    tab.run(&turn("codex")).await.run(&["PreToolUse:queued-sub"]).await;
    assert_eq!(tab.live().state, LiveState::Working);
    assert!(!tab.closed());
}

/// The question that holds Codex CLI's turn: its tool event comes also where no question is shown, so the wait is the one
/// it reports, in whichever order the two come. A version that reports nothing shows none, as before.
#[tokio::test]
async fn codexs_blocking_question_is_the_one_it_reports_and_no_hooks() {
    for (steps, waits) in [
        (vec!["PreToolUse:asks", "> blocked question"], true),
        (vec!["> blocked question", "PreToolUse:asks"], true),
        (vec!["PreToolUse:asks"], false),
        (vec!["PreToolUse:asks", "> working"], false),
    ] {
        let mut tab = Tab::open("codex").await;
        tab.run(&["> working", "SessionStart", "UserPromptSubmit:recorded"])
            .await;
        tab.run(&steps).await;
        let why = format!("{steps:?}");
        let says = if waits {
            has_a_question()
        } else {
            (LiveState::Working, "Working".into())
        };
        assert_eq!(tab.says(), says, "{why}");
        assert_eq!(tab.closed(), waits, "{why}");
        assert_eq!(tab.told(), (usize::from(waits), 0), "{why}");
        assert_eq!(tab.reminds(), waits, "{why}");
        // Answered, and the turn's end.
        tab.run(&["key Enter", "> working"]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{why}");
        assert!(!tab.closed(), "{why}");
        tab.run(&["PostToolUse:asks", "Stop:recorded", "> done"]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{why}");
        assert_eq!(tab.told(), (usize::from(waits), 1), "{why}");
    }
    let mut tab = Tab::open("codex").await;
    tab.run(&["SessionStart", "UserPromptSubmit:recorded", "PreToolUse:asks"])
        .await;
    assert_eq!(tab.says(), (LiveState::Working, "Working".into()), "no reports");
    assert!(!tab.closed());
    assert_eq!(tab.told(), (0, 0));
    // Esc, as recorded.
    let mut tab = Tab::open("codex").await;
    tab.run(&[
        "> working",
        "SessionStart",
        "UserPromptSubmit:recorded",
        "PreToolUse:asks",
    ])
    .await;
    tab.run(&[
        "> blocked question",
        "key Esc",
        "> working",
        "Interrupt:recorded",
        "> idle",
    ])
    .await;
    assert_eq!(tab.live().state, LiveState::Idle);
    assert!(!tab.closed());
    assert_eq!(tab.told(), (1, 0));
}

/// Claude Code's plan to approve, as recorded (`plan-a`): one wait of its report, its request and its notification.
#[tokio::test]
async fn claude_codes_plan_to_approve_is_one_wait_in_its_own_words() {
    for order in [
        ["> blocked permission", "PermissionRequest:plan"],
        ["PermissionRequest:plan", "> blocked permission"],
    ] {
        for (over, state) in [
            (vec!["> working", "PostToolUse:plan"], LiveState::Working),
            (vec!["key Esc", "> idle"], LiveState::Idle),
        ] {
            let why = format!("{order:?} {over:?}");
            let mut tab = Tab::open("claude").await;
            tab.run(&["SessionStart", "> working", "UserPromptSubmit", "PreToolUse:plan"])
                .await;
            assert_eq!(tab.live().state, LiveState::Working, "{why}: it is still being written");
            tab.run(&order).await.run(&["Notification:plan"]).await;
            let plan = (LiveState::NeedsPermission, "Has a Plan to Approve".to_string());
            assert_eq!(tab.says(), plan, "{why}");
            assert!(tab.closed(), "{why}");
            assert_eq!(tab.told(), (1, 0), "{why}");
            assert_eq!(tab.banners(), ["Has a Plan to Approve"], "{why}");
            tab.run(&over).await;
            assert_eq!(tab.live().state, state, "{why}");
            assert!(!tab.closed(), "{why}");
        }
    }
}

fn has_a_plan() -> (LiveState, String) {
    (LiveState::NeedsPermission, "Has a Plan to Start".into())
}

/// A turn of Claude Code that wrote the plan of its side panel, up to its end.
const WROTE_THE_PLAN: [&str; 5] = [
    "SessionStart",
    "> working",
    "UserPromptSubmit:panel",
    "PreToolUse:panel",
    "PostToolUse:panel",
];

/// #798: the plan in Claude Code's side panel has no event of its own. The turn that wrote it last, and no other file, ends
/// as a wait in place of Done, however it ended and whichever of the hook and the report tells of that first: told once,
/// and never as a finished turn.
#[tokio::test]
async fn a_turn_that_leaves_a_plan_in_the_panel_waits_for_its_start() {
    for (end, reports) in [
        (vec!["Stop:panel", "> done", "settled"], true),
        (vec!["> done", "Stop:panel", "settled"], true),
        (vec!["Stop:panel", "settled", "> done"], true),
        (vec!["Stop:panel", "settled"], false),
        // Esc after the write: no hook says it.
        (vec!["key Esc", "> idle"], true),
        // And just before the end: both come, in either order.
        (vec!["key Esc", "Stop:panel", "> idle", "settled"], true),
        (vec!["key Esc", "> idle", "Stop:panel", "settled"], true),
    ] {
        let why = format!("{end:?}");
        let mut tab = Tab::open("claude").await;
        let kept = WROTE_THE_PLAN
            .into_iter()
            .filter(|step| reports || !step.starts_with("> "));
        tab.run(&kept.collect::<Vec<_>>()).await;
        assert_eq!(tab.live().state, LiveState::Working, "{why}: its turn goes on");
        assert_eq!(tab.told(), (0, 0), "{why}");
        tab.run(&end).await;
        assert_eq!(tab.says(), has_a_plan(), "{why}");
        let since_ms = tab.live().since_ms;
        // What comes after such an end, as recorded.
        tab.run(&["SubagentStop:panel", "Notification:panel-idle", "later"])
            .await;
        assert_eq!(tab.says(), has_a_plan(), "{why}");
        assert_eq!(tab.live().since_ms, since_ms, "{why}");
        assert_eq!(tab.live().detail, None, "{why}");
        assert_eq!(tab.told(), (1, 0), "{why}");
        assert_eq!(tab.banners(), ["Has a Plan to Start"], "{why}");
        assert!(!tab.closed(), "{why}: StackADE's typing stays as after a Done");
        assert!(tab.reminds(), "{why}");
    }
}

/// #798: only what the turn wrote decides, and what isn't known to be a plan left alone is Done, or Idle after an Esc.
#[tokio::test]
async fn a_turn_waits_by_what_it_wrote_and_every_other_one_is_done() {
    let plan = ["PreToolUse:panel", "PostToolUse:panel"];
    let edit = "PostToolUse:panel-edit";
    let ticks = "PostToolUse:panel-ticks";
    let file = "PostToolUse:panel-file";
    let bash = ["PreToolUse:panel-bash", "PostToolUse:panel-bash"];
    for (wrote, waits) in [
        (plan.to_vec(), true),
        // A look around first, as recorded for a plan asked for in plain words, and a second thought.
        ([&bash[..], &plan[..]].concat(), true),
        ([&plan[..], &[edit]].concat(), true),
        (vec![edit], true),
        // Carried out in the same turn, and its steps ticked off after that.
        ([&plan[..], &[file]].concat(), false),
        (vec![file, ticks], false),
        ([&plan[..], &[file, ticks]].concat(), false),
        ([&[file], &plan[..]].concat(), false),
        // A command's events don't say what it wrote: one after the plan's last write may have carried it out, and one
        // before that counts for nothing.
        ([&plan[..], &bash[..]].concat(), false),
        ([&plan[..], &bash[..1]].concat(), false),
        ([&[edit], &bash[..]].concat(), false),
        ([&bash[..], &[edit], &bash[..]].concat(), false),
        ([&bash[..], &[edit]].concat(), true),
        ([&plan[..], &bash[..], &[edit]].concat(), true),
        // A known limit: work done by commands alone, and then ticked off.
        ([&bash[..], &[ticks]].concat(), true),
        ([&plan[..], &bash[..], &[ticks]].concat(), true),
        // Another file counts wherever it is written.
        ([&bash[..], &[file, edit]].concat(), false),
        ([&[edit, file], &bash[..], &[edit]].concat(), false),
        // Regular plan mode's own file, and nothing at all.
        (vec!["PostToolUse:plan-mode-file"], false),
        (vec![], false),
        // A subagent's look around says nothing; its files, the plan among them, and a command after the plan do.
        (
            [&["PreToolUse:panel-bash-sub", "PostToolUse:panel-bash-sub"], &plan[..]].concat(),
            true,
        ),
        ([&["PostToolUse:panel-file-sub"], &plan[..]].concat(), false),
        ([&plan[..], &["PostToolUse:panel-file-sub"]].concat(), false),
        (
            [&plan[..], &["PreToolUse:panel-bash-sub", "PostToolUse:panel-bash-sub"]].concat(),
            false,
        ),
        (vec!["PostToolUse:panel-sub"], false),
    ] {
        for (end, state, dones) in [
            (&["Stop:panel", "> done", "settled"][..], LiveState::Done, 1),
            (&["key Esc", "> idle"][..], LiveState::Idle, 0),
        ] {
            let why = format!("{wrote:?} {end:?}");
            let mut tab = Tab::open("claude").await;
            tab.run(&["SessionStart", "> working", "UserPromptSubmit:panel"]).await;
            tab.run(&wrote).await.run(end).await;
            if waits {
                assert_eq!(tab.says(), has_a_plan(), "{why}");
                assert_eq!(tab.told(), (1, 0), "{why}");
            } else {
                assert_eq!(tab.live().state, state, "{why}");
                assert_eq!(tab.told(), (0, dones), "{why}");
                assert_eq!(tab.unread() as usize, dones, "{why}");
            }
        }
    }
}

/// #798: each thing that ends the wait, after a turn that ended and after one that was cut short. What the row says then is
/// what it says without a plan, and the plan's turn isn't told as Done as well.
#[tokio::test]
async fn a_plan_to_start_ends_with_the_next_message_esc_and_the_session() {
    for cut in [false, true] {
        let over = if cut { LiveState::Idle } else { LiveState::Done };
        for (ends, state) in [
            // The start, a comment, and any other message.
            (vec!["UserPromptSubmit:panel"], LiveState::Working),
            (
                vec!["key y", "key Enter", "> working", "UserPromptSubmit:panel"],
                LiveState::Working,
            ),
            // Esc closes the panel, and no event says it.
            (vec!["key Esc"], over),
            (vec!["key Esc", "Notification:panel-idle", "SubagentStop:panel"], over),
            // A line run with `!` is a turn with no message.
            (vec!["Stop:panel-shell", "settled"], LiveState::Done),
            (vec!["SessionEnd"], LiveState::Ended),
            // `/clear`, as recorded, `/new`, and `/resume` of another conversation.
            (
                vec!["SessionEnd:panel-clear", "s2 SessionStart:panel-clear"],
                LiveState::Idle,
            ),
            (vec!["SessionEnd", "s2 SessionStart:startup"], LiveState::Idle),
            (vec!["SessionEnd", "s2 SessionStart:resume"], LiveState::Idle),
            // The same conversation again.
            (vec!["SessionEnd", "SessionStart:resume"], LiveState::Idle),
            // Compacted between two turns.
            (vec!["SessionStart:compact"], LiveState::Idle),
        ] {
            let why = format!("{ends:?}, cut short: {cut}");
            let mut tab = Tab::open("claude").await;
            tab.run(&WROTE_THE_PLAN).await;
            tab.run(if cut {
                &["key Esc", "> idle"]
            } else {
                &["Stop:panel", "> done", "settled"]
            })
            .await;
            assert_eq!(tab.says(), has_a_plan(), "{why}");
            tab.run(&ends).await;
            assert_eq!(tab.live().state, state, "{why}");
            // A line run with `!` after a cut one is a finished turn of its own.
            let another = usize::from(cut && ends[0] == "Stop:panel-shell");
            assert_eq!(tab.told(), (1, another), "{why}");
            assert!(!tab.reminds(), "{why}");
            // The turn counts once, as every finished one.
            let finished = !cut || another == 1;
            assert_eq!(tab.unread(), u32::from(finished), "{why}");
            if state == LiveState::Ended {
                continue;
            }
            // Nothing of it is left: the next end in the tab is a plain one.
            let next: &[&str] = if ends.last().unwrap().starts_with("s2") {
                &[
                    "s2 UserPromptSubmit:panel",
                    "s2 PostToolUse:panel-bash",
                    "s2 Stop:panel",
                ]
            } else {
                &["UserPromptSubmit:panel", "PostToolUse:panel-bash", "Stop:panel"]
            };
            tab.run(next).await.run(&["> done", "settled"]).await;
            assert_eq!(tab.live().state, LiveState::Done, "{why}");
            assert_eq!(tab.told(), (1, another + 1), "{why}");
        }
    }
}

/// #798: a turn told as the plan it left is not told as Done as well, whatever the row says between, and the Done of every
/// other turn after it is told as it always was.
#[tokio::test]
async fn only_the_end_that_was_told_as_a_plan_is_not_told_as_done() {
    let ended = &["Stop:panel", "> done", "settled"][..];
    let cut = &["key Esc", "> idle"][..];
    for (what, end, then, told) in [
        (
            "/clear, then a line run with !",
            ended,
            &[
                "SessionEnd:panel-clear",
                "s2 SessionStart:panel-clear",
                "s2 Stop:panel-shell",
                "settled",
            ][..],
            (1, 1),
        ),
        (
            "compacted between two turns, then a line run with !",
            ended,
            &["SessionStart:compact", "Stop:panel-shell", "settled"],
            (1, 1),
        ),
        (
            "cut short, then a line run with !",
            cut,
            &["Stop:panel-shell", "settled"],
            (1, 1),
        ),
        // The row says Done all along, and one that goes on is never told again.
        (
            "a line run with ! at once",
            ended,
            &["Stop:panel-shell", "settled"],
            (1, 0),
        ),
        (
            "a background subagent asks, and gets a no",
            ended,
            &[
                "PreToolUse:panel-bash-sub",
                "PermissionRequest:sub",
                "> blocked permission",
                "key Esc",
                "> done",
            ],
            (2, 0),
        ),
        // The wait has the time of the Esc, and the Done behind it that of the `Stop`.
        (
            "cut short, its own late Stop, then the plan closed",
            cut,
            &["Stop:panel", "settled", "key Esc"],
            (1, 0),
        ),
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&WROTE_THE_PLAN).await.run(end).await;
        assert_eq!(tab.says(), has_a_plan(), "{what}");
        tab.run(then).await;
        assert_eq!(tab.says(), (LiveState::Done, "Done".into()), "{what}");
        assert_eq!(tab.told(), told, "{what}");
    }
}

/// #798: another session in the tab, with no word that the first one ended: a harness killed and started again where the
/// shell marks no prompt, or one the shell runs beside it. Which of them it is isn't known, so the wait goes, and no
/// other session's plan is this one's.
#[tokio::test]
async fn another_session_in_the_tab_ends_a_plan_to_start() {
    for end in [&["key Esc", "> idle"][..], &["Stop:panel", "> done", "settled"]] {
        for speaks in [
            "s2 SessionStart:startup",
            "s2 SessionStart:clear",
            "s2 UserPromptSubmit:panel",
        ] {
            let why = format!("{end:?} {speaks}");
            let mut tab = Tab::open("claude").await;
            tab.run(&WROTE_THE_PLAN).await.run(end).await;
            assert_eq!(tab.says(), has_a_plan(), "{why}");
            // What it does in the middle of its life is no word of the first one.
            tab.run(&["s2 PreToolUse:panel-bash", "s2 PostToolUse:panel-file", "s2 Stop:panel"])
                .await;
            assert_eq!(tab.says(), has_a_plan(), "{why}");
            tab.run(&[speaks]).await;
            assert_ne!(tab.says(), has_a_plan(), "{why}");
            assert_eq!(tab.told(), (1, 0), "{why}");
            assert!(!tab.reminds(), "{why}");
        }
    }
    // One that a tool of the turn runs, or that starts as the turn ends.
    for steps in [
        &[
            "PreToolUse:panel",
            "s2 SessionStart:startup",
            "PostToolUse:panel",
            "Stop:panel",
            "settled",
        ][..],
        &["PostToolUse:panel", "Stop:panel", "s2 SessionStart:startup", "settled"],
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&["SessionStart", "UserPromptSubmit:panel"])
            .await
            .run(steps)
            .await;
        assert_ne!(tab.says(), has_a_plan(), "{steps:?}");
    }
}

/// #798: a comment that changes the plan is a turn of its own, and the plan waits again after it, also where Claude looks
/// around with a command first.
#[tokio::test]
async fn a_comment_that_changes_the_plan_makes_it_wait_again() {
    for look in [&[][..], &["PreToolUse:panel-bash", "PostToolUse:panel-bash"]] {
        let mut tab = Tab::open("claude").await;
        tab.run(&WROTE_THE_PLAN)
            .await
            .run(&["Stop:panel", "> done", "settled"])
            .await;
        let first = tab.live().since_ms;
        tab.run(&["> working", "UserPromptSubmit:panel"]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{look:?}");
        tab.run(look)
            .await
            .run(&["PostToolUse:panel-edit", "Stop:panel", "> done", "settled"])
            .await;
        assert_eq!(tab.says(), has_a_plan(), "{look:?}");
        assert!(tab.live().since_ms > first, "{look:?}");
        assert_eq!(tab.told(), (2, 0), "{look:?}");
        // Started: it writes, ticks the plan off, and is done.
        tab.run(&[
            "> working",
            "UserPromptSubmit:panel",
            "PostToolUse:panel-file",
            "PostToolUse:panel-ticks",
        ])
        .await;
        tab.run(&["Stop:panel", "> done", "settled"]).await;
        assert_eq!(tab.says(), (LiveState::Done, "Done".into()), "{look:?}");
        assert_eq!(tab.told(), (2, 1), "{look:?}");
    }
}

/// #798: what a plan's turn may still go through: Esc before the row says Done, a `Stop` hook that has the turn go on, a
/// compaction in it, and a background subagent that asks something after it.
#[tokio::test]
async fn a_plan_waits_only_where_its_turn_is_over_and_its_panel_open() {
    // The panel was closed before the held Done showed.
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN).await;
    tab.run(&["Stop:panel", "> done", "key Esc", "settled"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    // Closed by a second Esc, before a late `Stop`; and a message cut short before its hook came. Neither is told as Done.
    for steps in [
        &["key Esc", "> idle", "key Esc", "Stop:panel", "settled"][..],
        &[
            "Stop:panel",
            "> done",
            "settled",
            "> working",
            "> idle",
            "UserPromptSubmit:panel",
        ],
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&WROTE_THE_PLAN).await.run(steps).await;
        assert_eq!(tab.live().state, LiveState::Done, "{steps:?}");
        assert_eq!(tab.told(), (1, 0), "{steps:?}");
        assert!(!tab.reminds(), "{steps:?}");
    }
    // The turn goes on after its end, and ends again: with the plan alone, or not.
    for (more, waits) in [(vec![], true), (vec!["PostToolUse:panel-file"], false)] {
        let mut tab = Tab::open("claude").await;
        tab.run(&WROTE_THE_PLAN).await.run(&["Stop:panel", "settled"]).await;
        assert_eq!(tab.says(), has_a_plan());
        tab.run(&["PreToolUse:panel"]).await;
        assert_eq!(tab.live().state, LiveState::Working);
        tab.run(&more).await.run(&["Stop:panel", "settled"]).await;
        assert_eq!(tab.says() == has_a_plan(), waits, "{more:?}");
        assert_eq!(tab.told(), if waits { (2, 0) } else { (1, 1) }, "{more:?}");
    }
    // Compacted in the turn that wrote it.
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN).await;
    tab.run(&["SessionStart:compact", "Stop:panel", "settled"]).await;
    assert_eq!(tab.says(), has_a_plan());
    // A subagent's request shows first, closes the tab to StackADE's typing, and the plan comes back after it, told once.
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN)
        .await
        .run(&["Stop:panel", "> done", "settled"])
        .await;
    let plan = tab.live();
    tab.run(&["PermissionRequest:sub", "> blocked permission"]).await;
    assert_eq!(tab.says().1, "Wants to Run Bash");
    assert!(tab.closed());
    tab.run(&["key Esc", "> done"]).await;
    assert_eq!((tab.says(), tab.live().since_ms), (has_a_plan(), plan.since_ms));
    assert!(!tab.closed());
    assert_eq!(tab.told(), (2, 0));
    assert!(tab.reminds());
}

/// #798: Esc closes the plan at once, also while Claude Code reports that it works: a command that runs in its background
/// has it say so, and its `done` may still be on its way.
#[tokio::test]
async fn esc_closes_a_plan_whatever_claude_code_reports() {
    for steps in [
        &["Stop:panel", "> done", "settled", "> working", "key Esc"][..],
        &["Stop:panel", "settled", "key Esc", "> done"],
        &["Stop:panel", "settled", "key Esc", "> done", "> idle"],
        &["Stop:panel", "settled", "key Esc"],
    ] {
        let mut tab = Tab::open("claude").await;
        tab.run(&WROTE_THE_PLAN).await.run(steps).await;
        assert_eq!(tab.says(), (LiveState::Done, "Done".into()), "{steps:?}");
        assert_eq!(tab.told(), (1, 0), "{steps:?}");
        assert_eq!(tab.unread(), 1, "{steps:?}");
        assert!(!tab.reminds(), "{steps:?}");
    }
}

/// #813: a plan that a turn left which background work started waits like any other, and the Done behind it stays woken.
#[tokio::test]
async fn a_plan_left_by_a_woken_turn_waits_all_the_same() {
    for (prompt, woken) in [("<task-notification>\n</task-notification>", true), ("go", false)] {
        let mut tab = Tab::open("claude").await;
        let mut first = beside_the_panel("UserPromptSubmit", "panel", "s1");
        first["prompt"] = json!(prompt);
        first["prompt_id"] = json!("p1");
        tab.messages = 1;
        tab.run(&["> working"]).await.post("event", first).await;
        tab.run(&["PostToolUse:panel", "Stop:panel", "> done", "settled"]).await;
        assert_eq!((tab.says(), tab.live().woken), (has_a_plan(), false), "{prompt}");
        assert_eq!(tab.told(), (1, 0), "{prompt}");
        tab.run(&["key Esc"]).await;
        let live = tab.live();
        assert_eq!((live.state, live.woken), (LiveState::Done, woken), "{prompt}");
    }
}

/// #798: an Esc that cut the turn's end short leaves the panel open, and Claude Code's `idle` right after it says so, also
/// where the row said the plan already (another `Stop` hook still runs, or the PC is busy). It is the same wait, told once.
#[tokio::test]
async fn an_idle_right_after_the_esc_brings_the_plan_back() {
    // The `Stop` is held until after the report.
    let mut tab = Tab::holding("claude", Duration::from_secs(2)).await;
    tab.run(&WROTE_THE_PLAN).await;
    tab.run(&["Stop:panel", "key Esc", "> idle", "settled"]).await;
    assert_eq!(tab.says(), has_a_plan());
    assert_eq!((tab.told(), tab.unread()), ((1, 0), 1));
    tab.run(&["key Esc"]).await;
    assert_eq!(tab.says(), (LiveState::Done, "Done".into()));
    assert_eq!((tab.told(), tab.unread()), ((1, 0), 1));
    // The row said the plan before the key.
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN).await.run(&["Stop:panel", "settled"]).await;
    let plan = tab.live();
    tab.run(&["key Esc", "> idle"]).await;
    assert_eq!(tab.says(), has_a_plan());
    assert_eq!(tab.live().since_ms, plan.since_ms);
    assert_eq!((tab.told(), tab.unread()), ((1, 0), 1));
    tab.run(&["key Esc", "> idle"]).await;
    assert_eq!(tab.says(), (LiveState::Done, "Done".into()));
    assert_eq!((tab.told(), tab.unread()), ((1, 0), 1));
    // A known limit: where the hold ends between the two, a Done may be told first. None is after the plan.
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN).await;
    tab.run(&["Stop:panel", "key Esc", "settled", "> idle"]).await;
    assert_eq!(tab.says(), has_a_plan());
    let (plans, dones) = tab.told();
    assert_eq!(plans, 1);
    tab.run(&["key Esc"]).await;
    assert_eq!(tab.says(), (LiveState::Done, "Done".into()));
    assert_eq!((tab.told(), tab.unread()), ((1, dones), 1));
}

/// #798: the plan that is back has the one reminder it had from the start.
#[tokio::test]
async fn a_plan_that_is_back_after_an_esc_is_reminded_of_once() {
    for reminded in [false, true] {
        let mut tab = Tab::open("claude").await;
        tab.run(&WROTE_THE_PLAN).await.run(&["Stop:panel", "settled"]).await;
        assert!(!reminded || tab.reminds());
        tab.run(&["key Esc"]).await;
        assert!(!tab.reminds(), "none while it is closed");
        tab.run(&["> idle"]).await;
        assert_eq!(tab.says(), has_a_plan());
        assert_eq!(tab.reminds(), !reminded, "reminded before: {reminded}");
        assert!(!tab.reminds());
    }
}

/// #798: only the next report after the Esc, of the harness itself, tells that the plan is still there, and nothing does
/// once something else ended the wait.
#[tokio::test]
async fn nothing_else_brings_a_plan_back_that_esc_closed() {
    for between in [
        // A second Esc, and another report.
        "key Esc",
        "> done",
        "> working",
        "> idle id=agent-1",
        "> clear id=agent-1",
        // What ends the wait: a message, a line run with `!`, the turn that goes on, a file a subagent wrote, `/clear`, a
        // compaction and another session.
        "UserPromptSubmit:panel",
        "Stop:panel-shell",
        "PreToolUse:panel",
        "PostToolUse:panel",
        "PostToolUse:panel-file-sub",
        "SessionEnd:panel-clear",
        "SessionStart:compact",
        "s2 SessionStart:startup",
    ] {
        for held in [false, true] {
            let why = format!("{between}, the Stop held: {held}");
            let mut tab = Tab::open("claude").await;
            tab.run(&WROTE_THE_PLAN).await.run(&["Stop:panel"]).await;
            if !held {
                tab.run(&["settled"]).await;
            }
            tab.run(&["key Esc", between, "> idle", "settled"]).await;
            assert_ne!(tab.says(), has_a_plan(), "{why}");
        }
    }
    // A subagent's `idle`, with no other after it.
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN).await;
    tab.run(&["Stop:panel", "settled", "key Esc", "> idle id=agent-1"])
        .await;
    assert_eq!(tab.says(), (LiveState::Done, "Done".into()));
    assert_eq!(tab.told(), (1, 0));
}

/// #798: the same events of a turn that failed, and of the other harnesses, say nothing of a plan.
#[tokio::test]
async fn no_other_turns_end_is_a_plan_to_start() {
    let mut tab = Tab::open("claude").await;
    tab.run(&WROTE_THE_PLAN).await.run(&["StopFailure"]).await;
    assert_eq!(tab.live().state, LiveState::Error);
    // The turn's start was missed, so another file may have been written before.
    let mut tab = Tab::open("claude").await;
    tab.run(&[
        "SessionStart",
        "PreToolUse:panel",
        "PostToolUse:panel",
        "Stop:panel",
        "settled",
    ])
    .await;
    assert_eq!(tab.live().state, LiveState::Done);
    let mut tab = Tab::open("codex").await;
    tab.run(&[
        "> working",
        "SessionStart",
        "UserPromptSubmit:panel",
        "PostToolUse:panel",
    ])
    .await;
    tab.run(&["Stop:panel", "> done"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!(tab.told(), (0, 1));
}

/// A bell and a terminal notification say nothing in a tab whose harness reports, and raise a wait as before in one whose
/// harness doesn't.
#[tokio::test]
async fn a_bell_raises_no_wait_where_the_harness_reports() {
    for mark in [Mark::Bell, Mark::Notify(Some("Codex wants to run a command".into()))] {
        for reports in [true, false] {
            let mut tab = Tab::open("codex").await;
            if reports {
                tab.run(&["> working", "> done", "> clear"]).await;
            }
            tab.st.registry().mark(&tab.id, mark.clone(), &away());
            tab.look();
            assert_eq!(tab.row().attention.is_none(), reports, "{mark:?}");
            assert_eq!(tab.told().0, usize::from(!reports), "{mark:?}");
        }
    }
}

fn needs_permission() -> (LiveState, String) {
    (LiveState::NeedsPermission, "Needs Permission".into())
}

fn idle() -> (LiveState, String) {
    (LiveState::Idle, String::new())
}

/// #799: Antigravity's permission as recorded, with a yes, a no and Esc. A no and an Esc have no hook at all: the report's
/// `idle` ends the wait and the turn at once, with no Done.
#[tokio::test]
async fn antigravitys_recorded_permission_is_one_wait_that_its_report_ends() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/permission-yes");
    tab.run(&["> working", "rec PreInvocation", "rec PreToolUse"]).await;
    tab.run(&["> blocked permission", "line pending"]).await;
    assert_eq!(tab.says(), needs_permission());
    assert!(tab.closed());
    tab.run(&["> working"]).await;
    assert_eq!(tab.live().state, LiveState::Working);
    assert!(tab.closed(), "until its status line or a hook says so");
    tab.run(&["line idle", "rec PostToolUse", "rec PostInvocation"]).await;
    assert!(!tab.closed());
    tab.run(&["rec PreInvocation", "rec PostInvocation", "rec Stop", "> done"])
        .await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((1, 1), 1));

    for (case, start) in [
        ("1.6.6/permission-no", vec!["> idle"]),
        ("1.6.6/permission-esc", vec!["rec SessionStart"]),
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.plays(case).run(&start).await;
        tab.run(&["> working", "rec PreInvocation", "rec PreToolUse"]).await;
        tab.run(&["> blocked permission", "line pending"]).await;
        assert_eq!(tab.says(), needs_permission(), "{case}");
        tab.run(&["> idle"]).await;
        assert_eq!(tab.says(), idle(), "{case}");
        assert!(tab.closed(), "{case}: until its status line says so");
        tab.run(&["line idle"]).await;
        assert!(!tab.closed(), "{case}");
        assert!(!tab.reminds(), "{case}");
        assert_eq!((tab.told(), tab.unread()), ((1, 0), 0), "{case}");
    }
}

/// #799: Antigravity's own question as recorded, answered and with Esc, which skips it there: the turn goes on either way.
#[tokio::test]
async fn antigravitys_recorded_question_is_one_wait_and_esc_skips_it() {
    for (case, key) in [
        ("1.6.6/question-answered", "key Enter"),
        ("1.6.6/question-esc", "key Esc"),
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.plays(case);
        tab.run(&["> working", "rec PreInvocation", "rec PreToolUse"]).await;
        assert_eq!(
            tab.live().state,
            LiveState::Working,
            "{case}: its report says when it asks"
        );
        tab.run(&["> blocked question", "line idle"]).await;
        assert_eq!(tab.says(), has_a_question(), "{case}");
        assert!(tab.closed(), "{case}");
        tab.run(&[key]).await;
        assert_eq!(tab.says(), has_a_question(), "{case}: a key ends no reported wait");
        tab.run(&["> working"]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{case}");
        assert!(!tab.closed(), "{case}");
        tab.run(&["rec PostToolUse", "rec PostInvocation", "rec PreInvocation"])
            .await;
        assert_eq!(tab.live().state, LiveState::Working, "{case}");
        tab.run(&["rec PostInvocation", "rec Stop", "> done"]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{case}");
        assert_eq!((tab.told(), tab.unread()), ((1, 1), 1), "{case}");
        assert_eq!(tab.banners(), ["Has a Question"], "{case}");
    }
}

/// #799: Esc in each part of a turn, as recorded: the row is Idle at once, with no Done.
#[tokio::test]
async fn esc_in_antigravitys_recorded_turns_leaves_the_row_idle() {
    let in_command = vec![
        "> working",
        "rec PreInvocation",
        "rec PreToolUse",
        "> blocked permission",
        "line pending",
        "> working",
        "line idle",
        "> idle",
    ];
    for (case, steps, waits) in [
        (
            "1.6.6/esc-after-send",
            vec!["> idle", "> working", "rec PreInvocation", "> idle"],
            0,
        ),
        (
            "1.6.6/esc-after-send",
            vec!["> idle", "> working", "> idle", "rec PreInvocation"],
            0,
        ),
        (
            "1.6.6/esc-mid-reply",
            vec!["> working", "rec PreInvocation", "> idle"],
            0,
        ),
        ("1.6.6/esc-in-command", in_command, 1),
    ] {
        let mut tab = Tab::open("antigravity").await;
        // A turn before it, whose Done the row shows.
        tab.plays("1.6.6/normal-turn");
        tab.run(&[
            "> working",
            "rec PreInvocation",
            "rec PostInvocation",
            "rec Stop",
            "> done",
        ])
        .await;
        tab.plays(case).run(&steps).await;
        assert_eq!(tab.says(), idle(), "{case} {steps:?}");
        assert!(!tab.closed(), "{case}");
        assert_eq!((tab.told(), tab.unread()), ((waits, 1), 1), "{case}");
    }
}

/// #799: the questions Antigravity starts with, before any hook: its colours and the folder to trust. Neither report says
/// which question it is, so neither do the words.
#[tokio::test]
async fn antigravitys_first_screens_wait_in_the_reports_own_words() {
    let mut tab = Tab::open("antigravity").await;
    let words = |tab: &Tab| match (tab.row().live, tab.row().attention) {
        (Some(live), None) => live.phrase,
        (None, attention) => attention.and_then(|a| a.message).unwrap_or_default(),
        both => panic!("said twice: {both:?}"),
    };
    tab.run(&["line authenticating", "> working", "> blocked question"])
        .await;
    assert_eq!(words(&tab), "Has a Question");
    tab.run(&["line initializing"]).await;
    assert_eq!(words(&tab), "Has a Question");
    // Each has a sound of its own once the last one's gap is over.
    tab.looks_after(Duration::from_secs(60));
    tab.run(&["> blocked permission", "later"]).await;
    assert_eq!(words(&tab), "Needs Permission");
    assert!(tab.closed());
    tab.run(&["> idle"]).await;
    assert_eq!(words(&tab), "");
    assert!(!tab.closed());
    assert_eq!((tab.told(), tab.unread()), ((2, 0), 0));
    // The first message is a turn as ever.
    tab.plays("1.6.6/permission-esc");
    tab.run(&["> working", "rec SessionStart", "rec PreInvocation"]).await;
    assert_eq!(tab.says(), (LiveState::Working, "Thinking".into()));
}

/// #713: the flag of Antigravity's status line and its report are one wait, from the first of the two on, also where the
/// line comes again with another context.
#[tokio::test]
async fn antigravitys_flag_and_report_are_one_wait_with_the_first_ones_time() {
    for order in [
        ["line pending", "> blocked permission", "line pending further"],
        ["> blocked permission", "line pending", "line pending further"],
        ["line pending", "line pending further", "> blocked permission"],
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.run(&turn("antigravity")).await.run(&order[..1]).await;
        let since = |tab: &Tab| match tab.row().attention {
            Some(prompt) => prompt.since_ms,
            None => tab.live().since_ms,
        };
        let first = since(&tab);
        for step in &order[1..] {
            tokio::time::sleep(Duration::from_millis(5)).await;
            tab.run(&[step]).await;
            assert_eq!(since(&tab), first, "{order:?} {step}");
        }
        assert_eq!(tab.says(), needs_permission(), "{order:?}");
        assert_eq!(tab.told(), (1, 0), "{order:?}");
        assert!(tab.closed(), "{order:?}");
    }
    // A version that reports nothing: its status line alone, as before.
    let mut tab = Tab::open("antigravity").await;
    tab.run(&["PreInvocation", "PreToolUse", "line pending", "line pending further"])
        .await;
    let prompt = tab.row().attention.expect("the prompt");
    assert_eq!(prompt.message.as_deref(), Some("Waiting for You in the Terminal"));
    assert_eq!(tab.live().state, LiveState::Working);
    assert_eq!(tab.told(), (1, 0));
    assert!(tab.closed());
    tab.run(&["PostToolUse"]).await;
    assert_eq!(tab.row().attention, None);
    tab.run(&["Stop"]).await;
    assert_eq!(tab.live().state, LiveState::Done, "at once");
}

/// #799: after an Esc, which has no hook, the conversation that `/clear` starts is the tab's, whichever of its first hooks
/// and its report comes first, and whatever of the cut turn is still on its way. It was taken for one that runs inside the
/// turn that was cut short, so the row stood still through its whole turn.
#[tokio::test]
async fn the_conversation_after_an_esc_and_clear_is_the_rows() {
    let cut = [
        "> working",
        "rec PreInvocation",
        "rec PreToolUse",
        "> blocked permission",
        "line pending",
        "> working",
        "line idle",
        "> idle",
    ];
    for late in [vec![], vec!["PostToolUse"], vec!["PreInvocation:next"]] {
        for first in [
            ["> working", "rec SessionStart", "rec PreInvocation"],
            ["rec SessionStart", "> working", "rec PreInvocation"],
            ["rec SessionStart", "rec PreInvocation", "> working"],
        ] {
            let why = format!("{late:?} {first:?}");
            let mut tab = Tab::open("antigravity").await;
            tab.plays("1.6.6/esc-in-command").run(&cut).await;
            let session = tab.conversation.clone();
            for short in &late {
                tab.sends(&session, short).await;
            }
            assert_eq!(tab.says(), idle(), "{why}");
            tab.run(&["> idle"]).await;
            tab.plays("1.6.7/subagent-permission").run(&first).await;
            assert_eq!(tab.says(), (LiveState::Working, "Thinking".into()), "{why}");
            // And it is followed: its next hooks move the row, to its end.
            let next = tab.conversation.clone();
            tab.case.clear();
            tab.sends(&next, "PreToolUse").await;
            assert_eq!(tab.says(), (LiveState::Working, "Running Command".into()), "{why}");
            tab.sends(&next, "Stop").await;
            tab.run(&["> done"]).await;
            assert_eq!(tab.live().state, LiveState::Done, "{why}");
            assert_eq!((tab.told(), tab.unread()), ((1, 1), 1), "{why}");
        }
    }
    // With the status line's flag still up at the Esc, and a line from before it that comes late: the keys end it, as they
    // did before, and the new conversation doesn't.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/esc-in-command").run(&cut[..5]).await;
    for (step, closed) in [
        ("key Esc", true),
        ("> idle", false),
        ("line pending", true),
        ("> idle", true),
        ("key Enter", false),
    ] {
        tab.run(&[step]).await;
        assert_eq!(tab.closed(), closed, "{step}");
    }
    tab.plays("1.6.7/subagent-permission");
    tab.run(&["rec SessionStart", "> working", "rec PreInvocation"]).await;
    assert_eq!(tab.says(), (LiveState::Working, "Thinking".into()));
    tab.case.clear();
    // Esc right after sending, whose message comes late, and `/resume`, which announces no start.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/esc-after-send");
    tab.run(&["> working", "> idle", "rec PreInvocation"]).await;
    tab.plays("1.6.6/normal-turn");
    tab.run(&["> working", "rec PreInvocation"]).await;
    assert_eq!(tab.says(), (LiveState::Working, "Thinking".into()));
    tab.run(&["rec PostInvocation", "rec Stop", "> done"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
}

/// Another conversation than the tab's: one that `/clear` starts, or a run in the background.
const OTHER: &str = "00000000-0000-4000-8000-000000000099";

/// The review of #799: a run in the background has no terminal, so it reports nothing. After an Esc its first model call
/// doesn't take the row, and the tab's next turn is told and counted as ever, also where that run starts moments before the
/// message.
#[tokio::test]
async fn a_background_runs_start_after_an_esc_doesnt_take_the_row() {
    for starts in [
        vec!["PreInvocation"],
        vec!["SessionStart", "PreInvocation"],
        vec!["PreInvocation", "Stop"],
        vec!["SessionStart", "PreInvocation", "Stop"],
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.run(&["> working", "PreInvocation", "PreToolUse", "> idle"]).await;
        for short in &starts {
            tab.sends(OTHER, short).await;
            assert_eq!(tab.says(), idle(), "{starts:?} {short}");
        }
        tab.run(&["> working", "PreInvocation"]).await;
        assert_eq!(tab.says(), thinking(), "{starts:?}");
        // The turn is the tab's again, so nothing in the background takes the row in it either.
        tab.sends(OTHER, "PreInvocation").await;
        tab.sends(OTHER, "PreToolUse").await;
        assert_eq!(tab.says(), thinking(), "{starts:?}");
        tab.run(&["Stop", "> done"]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{starts:?}");
        assert_eq!((tab.told(), tab.unread()), ((0, 1), 1), "{starts:?}");
    }
    // Typed into a shell, a new conversation takes the old one's status along: the row still says its turn at once.
    for first in [["PreInvocation", "> working"], ["> working", "PreInvocation"]] {
        let mut tab = Tab::typed("antigravity").await;
        tab.run(&["> working", "PreInvocation", "PreToolUse", "> idle"]).await;
        for step in first {
            match step.strip_prefix("> ") {
                Some(_) => tab.run(&[step]).await,
                None => {
                    tab.sends(OTHER, step).await;
                    &mut tab
                }
            };
        }
        assert_eq!(tab.says(), thinking(), "{first:?}");
        tab.sends(OTHER, "Stop").await;
        assert_eq!(tab.live().state, LiveState::Done, "{first:?}");
        assert_eq!((tab.told(), tab.unread()), ((0, 1), 1), "{first:?}");
    }
    // The message's own hook comes before its report: that `working` is this turn's, and frees nothing.
    let mut tab = Tab::open("antigravity").await;
    tab.run(&["> working", "PreInvocation", "PreToolUse", "> idle"]).await;
    tab.run(&["PreInvocation", "> working"]).await;
    tab.sends(OTHER, "PreInvocation").await;
    tab.run(&["Stop", "> done"]).await;
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
}

fn thinking() -> (LiveState, String) {
    (LiveState::Working, "Thinking".into())
}

fn a_plan_to_approve() -> (LiveState, String) {
    (LiveState::NeedsPermission, "Has a Plan to Approve".into())
}

/// The recorded turn that writes a plan, up to its `Stop`.
const PLANS: [&str; 17] = [
    "> working",
    "rec SessionStart",
    "rec PreInvocation",
    "rec PreToolUse",
    "rec PostToolUse",
    "rec PostInvocation",
    "rec PreInvocation",
    "rec PreToolUse",
    "rec PostToolUse",
    "rec PostInvocation",
    "rec PreInvocation",
    "rec PreToolUse",
    "rec PostToolUse",
    "rec PostInvocation",
    "rec PreInvocation",
    "rec PostInvocation",
    "line idle",
];

/// #799: a plan to review, approved, as recorded: `blocked` comes right after the turn's `Stop`, so the row never says
/// Done, and the finished turn is counted once and told as the plan. The walkthrough at the end asks for no feedback, and
/// waits all the same: nothing names that one.
#[tokio::test]
async fn antigravitys_recorded_plan_review_is_told_in_place_of_its_done() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-approved");
    let tool = [
        "rec PreToolUse",
        "> blocked permission",
        "line pending",
        "> working",
        "line idle",
        "rec PostToolUse",
        "rec PostInvocation",
        "rec PreInvocation",
    ];
    tab.run(&["> working", "rec PreInvocation"]).await.run(&tool).await;
    tab.run(&[
        "rec PreToolUse",
        "rec PostToolUse",
        "rec PostInvocation",
        "rec PreInvocation",
    ])
    .await;
    tab.run(&["rec PostInvocation", "rec Stop"]).await;
    assert_eq!(
        tab.live().state,
        LiveState::Working,
        "its report says how the turn ended"
    );
    tab.run(&["> blocked permission"]).await;
    assert_eq!(tab.says(), a_plan_to_approve());
    assert!(tab.closed());
    assert_eq!(tab.unread(), 1, "the turn has finished");
    tab.run(&["line reviewing", "settled"]).await;
    assert_eq!(tab.says(), a_plan_to_approve());
    assert_eq!(tab.unread(), 1);
    tab.run(&["> working"]).await;
    assert_eq!(tab.says(), thinking());
    assert!(!tab.closed());
    tab.run(&["line idle", "rec PreInvocation"]).await;
    assert_eq!((tab.told().1, tab.unread()), (0, 1));
    assert_eq!(tab.banners().last(), Some(&"Has a Plan to Approve"));
    tab.run(&tool).await.run(&tool).await;
    tab.run(&[
        "rec PreToolUse",
        "rec PostToolUse",
        "rec PostInvocation",
        "rec PreInvocation",
    ])
    .await;
    tab.run(&[
        "rec PostInvocation",
        "rec Stop",
        "> blocked permission",
        "line reviewing",
    ])
    .await;
    assert_eq!(tab.says(), needs_permission());
    // Three commands, the plan and the walkthrough.
    assert_eq!((tab.told(), tab.unread()), ((5, 0), 2));
}

/// #799: a rejected plan, as recorded, whose next turn ends as any other; with the `Stop` before the report and after it.
#[tokio::test]
async fn antigravitys_rejected_plan_goes_on_with_a_turn_of_its_own() {
    for order in [
        ["rec Stop", "> blocked permission"],
        ["> blocked permission", "rec Stop"],
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.6/plan-rejected").run(&PLANS).await.run(&order).await;
        assert_eq!(tab.says(), a_plan_to_approve(), "{order:?}");
        assert!(tab.closed(), "{order:?}");
        assert_eq!((tab.told(), tab.unread()), ((1, 0), 1), "{order:?}");
        assert_eq!(tab.banners(), ["Has a Plan to Approve"], "{order:?}");
        tab.run(&["> working", "rec PreInvocation"]).await;
        assert_eq!(tab.says(), thinking(), "{order:?}");
        tab.run(&["rec PostInvocation", "rec Stop", "> done"]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{order:?}");
        assert_eq!((tab.told(), tab.unread()), ((1, 1), 2), "{order:?}");
    }
}

/// #799: the other ways a turn that wrote a plan goes on: what it finished is counted once, and told once.
#[tokio::test]
async fn a_turn_of_antigravity_that_wrote_a_plan_is_counted_once() {
    // A tool's permission after the plan was written, in the same turn, is no review of it.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected").run(&PLANS).await;
    tab.run(&["PreToolUse", "> blocked permission", "line pending"]).await;
    assert_eq!(tab.says(), needs_permission());

    // Left with no answer: the turn before it had finished, which was told as the plan.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected").run(&PLANS).await;
    tab.run(&["rec Stop", "> blocked permission", "> idle", "settled"])
        .await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((1, 0), 1));

    // A report that comes late: Done until then, as before.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected").run(&PLANS).await;
    tab.run(&["rec Stop", "settled"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    tab.run(&["> blocked permission"]).await;
    assert_eq!(tab.says(), a_plan_to_approve());
    assert_eq!((tab.told(), tab.unread()), ((1, 1), 1));

    // It says at once that nothing waits.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected").run(&PLANS).await;
    tab.run(&["rec Stop", "> done"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));

    // The next message comes before it says anything.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected").run(&PLANS).await;
    tab.run(&["rec Stop", "rec PreInvocation", "settled"]).await;
    assert_eq!(tab.says(), thinking());
    assert_eq!(tab.unread(), 1);

    // A version that reports nothing, whose status line says what it says today.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected").run(&PLANS[1..]).await;
    tab.run(&["rec Stop"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    tab.run(&["line reviewing"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
}

/// #799: a turn that wrote no artifact and left nothing at work reads Done at its `Stop`, with no wait for the report.
#[tokio::test]
async fn an_ordinary_stop_of_antigravity_is_done_at_once() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/normal-turn");
    tab.run(&["> working", "rec PreInvocation", "rec PostInvocation", "rec Stop"])
        .await;
    assert_eq!(tab.live().state, LiveState::Done);
    tab.run(&["> done", "> idle", "settled"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
}

/// #799: Antigravity's status line names a review too, where no hook told of the plan. Only between turns: a permission in
/// one is a tool's, whatever the last line said.
#[tokio::test]
async fn antigravitys_status_line_names_a_plan_review() {
    for order in [
        ["line reviewing", "> blocked permission"],
        ["> blocked permission", "line reviewing"],
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.run(&["> idle"]).await.run(&order).await;
        assert_eq!(tab.says(), a_plan_to_approve(), "{order:?}");
        assert_eq!(tab.told(), (1, 0), "{order:?}");
        tab.run(&["> working", "PreInvocation", "PreToolUse"]).await;
        tab.run(&["> blocked permission"]).await;
        assert_eq!(tab.says(), needs_permission(), "{order:?}");
    }
}

/// What the recorded subagent does up to its parent's `Stop`, which comes while it still works.
const SUBAGENT_RUNS: [&str; 12] = [
    "> working",
    "rec SessionStart",
    "rec PreInvocation",
    "rec PreToolUse",
    "rec PostToolUse",
    "rec SessionStart",
    "rec PreInvocation",
    "rec PostInvocation",
    "rec PreInvocation",
    "rec PreToolUse",
    "rec PostInvocation",
    "rec Stop",
];

fn waiting_for_subagents() -> (LiveState, String) {
    (LiveState::Working, "Waiting for Subagents".into())
}

/// #799: a subagent's permission, as recorded: its parent's `Stop` comes first and says that not all of it is over, so the
/// row never says Done before the wait, or after the yes while the subagent works on.
#[tokio::test]
async fn a_subagents_permission_of_antigravity_shows_no_done_before_its_turn_is_over() {
    for after_an_esc in [false, true] {
        let mut tab = Tab::open("antigravity").await;
        if after_an_esc {
            tab.plays("1.6.6/esc-in-command");
            tab.run(&["> working", "rec PreInvocation", "rec PreToolUse", "> idle", "> idle"])
                .await;
        }
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
        assert_eq!(tab.live().state, LiveState::Working, "{after_an_esc}");
        tab.run(&["> blocked permission", "line pending"]).await;
        assert_eq!(tab.says(), needs_permission(), "{after_an_esc}");
        assert!(tab.closed(), "{after_an_esc}");
        tab.run(&["settled", "> working", "line idle"]).await;
        assert_eq!(tab.says(), waiting_for_subagents(), "{after_an_esc}");
        assert_eq!(tab.unread(), 0, "{after_an_esc}");
        for event in [
            "rec PostToolUse",
            "rec PostInvocation",
            "rec PreInvocation",
            "rec PreToolUse",
            "rec PostToolUse",
            "rec PreInvocation",
            "rec PostInvocation",
            "rec PreInvocation",
            "rec PostInvocation",
            "rec Stop",
            "rec PostInvocation",
        ] {
            tab.run(&[event]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{after_an_esc} {event}");
        }
        tab.run(&["rec Stop", "> done"]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{after_an_esc}");
        // Background work brought it: unread, and not told (#472).
        assert_eq!((tab.told(), tab.unread()), ((1, 0), 1), "{after_an_esc}");
    }
}

/// #799: the row leaves what the reports alone put on it once they say how it ended, though no hook comes any more. A no or
/// an Esc gives the row the Done of its parent's turn, which the wait stood in place of. Only a yes to a subagent's
/// permission is recorded; that a no reports `idle`, as one to the parent's own does (`permission-no`), is taken from there.
#[tokio::test]
async fn a_subagents_wait_of_antigravity_ends_by_its_reports_alone() {
    let twice = vec!["> working", "> blocked permission", "later", "> idle"];
    let after_a_no = vec!["> idle", "> blocked permission", "later", "> idle"];
    for (end, state, told, unread) in [
        (vec!["> working", "> done"], LiveState::Done, (1, 0), 1),
        (vec!["> done"], LiveState::Done, (1, 1), 1),
        (vec!["> working", "> idle"], LiveState::Idle, (1, 0), 0),
        (vec!["> idle"], LiveState::Done, (1, 1), 1),
        (twice, LiveState::Done, (2, 1), 1),
        (after_a_no, LiveState::Done, (2, 1), 1),
    ] {
        for order in [
            ["rec Stop", "> blocked permission"],
            ["> blocked permission", "rec Stop"],
        ] {
            let why = format!("{order:?} {end:?}");
            let mut tab = Tab::open("antigravity").await;
            tab.plays("1.6.7/subagent-permission")
                .run(&SUBAGENT_RUNS[..11])
                .await
                .run(&order)
                .await;
            assert_eq!(tab.says(), needs_permission(), "{why}");
            tab.run(&["settled"]).await.run(&end).await;
            assert_eq!(tab.live().state, state, "{why}");
            // The Done that a no gives the row is the parent's own, told as ever. After a yes it is the subagent's, and
            // isn't told (#472).
            let woken = end == ["> working", "> done"];
            assert_eq!(tab.live().woken, woken, "{why}");
            assert_eq!((tab.told(), tab.unread()), (told, unread), "{why}");
        }
    }
    // After a yes the subagent's work ended in a Done of its own, and that one is what a later no brings back.
    let and_a_yes = vec!["> blocked permission", "later", "> working"];
    for (between, told) in [(vec![], (2, 0)), (and_a_yes, (3, 0))] {
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
        tab.run(&["> blocked permission", "later", "> working", "> done"]).await;
        let done = tab.live();
        assert_eq!((done.state, tab.told(), tab.unread()), (LiveState::Done, (1, 0), 1));
        tab.run(&between).await;
        tab.run(&["> blocked permission", "later", "> idle"]).await;
        assert_eq!(tab.live(), done, "{between:?}");
        assert_eq!((tab.told(), tab.unread()), (told, 1), "{between:?}");
    }
    // Nothing waits, and no hook comes any more: Done once the report says so.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    tab.run(&["settled"]).await;
    assert_eq!(tab.says(), waiting_for_subagents());
    assert_eq!((tab.told(), tab.unread()), ((0, 0), 0));
    tab.run(&["> done"]).await;
    let done = tab.live();
    assert_eq!((done.state, done.woken), (LiveState::Done, true));
    assert_eq!((tab.told(), tab.unread()), ((0, 0), 1));
    // It asks later than that, and once more after a yes: the no brings back the Done that was handled and counted.
    tab.run(&["> blocked permission", "later"]).await;
    assert_eq!(tab.says(), needs_permission());
    tab.run(&["> idle"]).await;
    assert_eq!(tab.live(), done);
    assert_eq!((tab.told(), tab.unread()), ((1, 0), 1));
    tab.run(&["> blocked permission", "later", "> working"]).await;
    assert_eq!(tab.says(), waiting_for_subagents());
    tab.run(&["> blocked permission", "later", "> idle"]).await;
    assert_eq!(tab.live(), done);
    assert_eq!((tab.told(), tab.unread()), ((3, 0), 1));
}

/// What the recorded subagent and its parent do from that `Stop` to the end of both.
const SUBAGENT_ENDS: [&str; 12] = [
    "rec PostToolUse",
    "rec PostInvocation",
    "rec PreInvocation",
    "rec PreToolUse",
    "rec PostToolUse",
    "rec PreInvocation",
    "rec PostInvocation",
    "rec PreInvocation",
    "rec PostInvocation",
    "rec Stop",
    "rec PostInvocation",
    "rec Stop",
];

/// #813 (#806): a `Stop` while a subagent works, as recorded, is no Done: one comes, at the real end, and background work
/// brought it. With the report of the end before that `Stop`, after it, and in a version that reports nothing.
#[tokio::test]
async fn antigravity_is_done_once_its_subagent_is() {
    for (reports, end) in [
        (true, vec!["rec Stop", "> done"]),
        (true, vec!["> done", "rec Stop"]),
        (false, vec!["rec Stop"]),
    ] {
        let why = format!("{reports} {end:?}");
        let mut tab = Tab::open("antigravity").await;
        let from = usize::from(!reports);
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS[from..]).await;
        tab.run(&["settled"]).await;
        assert_eq!(tab.says(), waiting_for_subagents(), "{why}");
        tab.run(&SUBAGENT_ENDS[..11]).await;
        assert_eq!(tab.live().state, LiveState::Working, "{why}");
        assert_eq!((tab.told(), tab.unread()), ((0, 0), 0), "{why}");
        tab.run(&end).await.run(&["settled"]).await;
        let live = tab.live();
        assert_eq!((live.state, live.woken), (LiveState::Done, true), "{why}");
        assert_eq!((tab.told(), tab.unread()), ((0, 0), 1), "{why}");
        // The next turn is the person's again, and told.
        let conversation = tab.conversation.clone();
        tab.sends(&conversation, "PreInvocation").await;
        assert_eq!((tab.says(), tab.live().woken), (thinking(), false), "{why}");
        tab.sends(&conversation, "Stop").await;
        let live = tab.live();
        assert_eq!((live.state, live.woken), (LiveState::Done, false), "{why}");
        assert_eq!(tab.told(), (0, 1), "{why}");
    }
    // One that says nothing of what still works, or that failed, ends as before.
    for (key, value, state) in [
        ("fullyIdle", Value::Null, LiveState::Done),
        ("error", json!("quota"), LiveState::Error),
    ] {
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS[..11]).await;
        let mut stop = tab.case.pop_front().unwrap();
        stop[key] = value;
        tab.post("event", stop).await;
        let live = tab.live();
        assert_eq!((live.state, live.woken), (state, false), "{key}");
    }
}

/// Antigravity's next turn, whose `Stop` is `stop` with `all_over` in it. A message's starts like one that background work
/// woke, and each has the words of the last message.
async fn next_turn(tab: &mut Tab, stop: &Value, all_over: bool) {
    let mut start = stop.clone();
    start["hook_event_name"] = json!("PreInvocation");
    start["invocationNum"] = json!(0);
    tab.post("event", start).await;
    assert_eq!(tab.says(), thinking());
    let mut stop = stop.clone();
    stop["fullyIdle"] = json!(all_over);
    tab.post("event", stop).await;
    tab.look();
}

/// #813: a command in the background, a dev server say, may run for good, and `fullyIdle` is false all that time. The row
/// waits for a subagent alone, whose own events tell of it: beside a command the turn is Done at once, and the person's. A
/// Done that follows without a message is background work's.
#[tokio::test]
async fn antigravity_is_done_beside_a_command_that_still_runs() {
    let mut tab = Tab::open("antigravity").await;
    let stop = recorded_case("1.6.6/normal-turn").pop_back().unwrap();
    tab.run(&["> working"]).await;
    let mut done = Vec::new();
    for all_over in [false, false, true, true] {
        next_turn(&mut tab, &stop, all_over).await;
        let live = tab.live();
        done.push((live.state, live.woken));
    }
    let [persons, woken] = [false, true].map(|woken| (LiveState::Done, woken));
    assert_eq!(done, [persons, woken, woken, persons]);
    assert_eq!(tab.told().1, 2, "the person's alone (#472)");

    // A subagent that has ended is none that works, with the command it left or the parent's own.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    assert_eq!(tab.says(), waiting_for_subagents());
    tab.run(&SUBAGENT_ENDS[..11]).await;
    let mut stop = tab.case.pop_front().unwrap();
    stop["fullyIdle"] = json!(false);
    tab.post("event", stop.clone()).await;
    let live = tab.live();
    assert_eq!((live.state, live.woken), (LiveState::Done, true));
    // And so is one that the report of a no ended. Where no report does, the next message has to
    // (`a_message_forgets_a_subagent_of_antigravity_that_is_gone`).
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    tab.run(&["> blocked permission", "later", "> idle", "> working"]).await;
    next_turn(&mut tab, &stop, false).await;
    assert_eq!(tab.live().state, LiveState::Done);
}

/// #813: a report that ends the wait leaves nothing of it. What comes after is a turn of its own, and the person's.
#[tokio::test]
async fn nothing_is_left_of_a_wait_for_antigravitys_subagent_that_a_report_ended() {
    for end in [
        &["> idle"][..],
        &["> error"],
        &["> done"],
        &["> blocked permission", "later", "> idle"],
        &["> blocked permission", "later", "> done"],
    ] {
        for all_over in [true, false] {
            let why = format!("{end:?} {all_over}");
            let mut tab = Tab::open("antigravity").await;
            tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS[..11]).await;
            let stop = tab.case.pop_front().unwrap();
            tab.post("event", stop.clone()).await;
            assert_eq!(tab.says(), waiting_for_subagents(), "{why}");
            tab.run(end).await.run(&["> working"]).await;
            next_turn(&mut tab, &stop, all_over).await;
            let live = tab.live();
            assert_eq!((live.state, live.woken), (LiveState::Done, false), "{why}");
        }
    }
}

/// #813: a subagent may be gone with no `Stop`: the person said no to what it asked, or its hook was lost. Beside a command
/// that runs for good it takes the Done of no later turn: the next message forgets it, by its Enter or by its words alone.
/// One that works on all the same is back with its next event.
#[tokio::test]
async fn a_message_forgets_a_subagent_of_antigravity_that_is_gone() {
    for message in ["an Enter", "other words", "none", "an Enter at its prompt"] {
        for works_on in [false, true] {
            let why = format!("{message} {works_on}");
            let mut tab = Tab::open("antigravity").await;
            tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS[..11]).await;
            let mut stop = tab.case.pop_front().unwrap();
            // Its command is over.
            let subagents = tab.case[0].clone();
            assert_eq!(subagents["hookEventName"], "PostToolUse");
            tab.post("event", stop.clone()).await;
            tab.run(&["> blocked permission"]).await;
            if message == "an Enter at its prompt" {
                // An answer, as far as anything tells.
                tab.run(&["key Enter"]).await;
            }
            tab.run(&["> working"]).await;
            assert_eq!(tab.says(), waiting_for_subagents(), "{why}");
            match message {
                "an Enter" => drop(tab.run(&["key Enter"]).await),
                "other words" => stop["lastUserInput"] = json!("And the tests?"),
                _ => {}
            }
            let mut start = stop.clone();
            start["hook_event_name"] = json!("PreInvocation");
            start["invocationNum"] = json!(0);
            tab.post("event", start).await;
            if works_on {
                tab.post("event", subagents).await;
            }
            tab.post("event", stop).await;
            let forgotten = matches!(message, "an Enter" | "other words") && !works_on;
            let live = tab.live();
            if forgotten {
                assert_eq!((live.state, live.woken), (LiveState::Done, false), "{why}");
            } else {
                assert_eq!(tab.says(), waiting_for_subagents(), "{why}");
            }
        }
    }
}

/// Nothing comes for well past the time after which StackADE ends the wait for subagents here.
async fn goes_on(tab: &mut Tab) {
    tokio::time::sleep(Duration::from_millis(600)).await;
    tab.look();
}

/// The body with which a recorded subagent ended, in what is left of the case.
fn subagents_end(tab: &Tab) -> Value {
    let ends = |body: &&Value| body["hookEventName"] == "Stop" && body["conversationId"] != body["rootConversationId"];
    tab.case.iter().find(ends).expect("the subagent's end").clone()
}

/// The event `name` of another subagent than the recorded one, whose end is `ended`.
fn another_subagents(ended: &Value, name: &str) -> Value {
    let mut body = ended.clone();
    body["conversationId"] = json!("00000000-0000-4000-8000-000000000009");
    body["hook_event_name"] = json!(name);
    body
}

/// #813: the time after which that wait ends is its own: one that an earlier wait left behind ends no later one.
#[tokio::test]
async fn the_time_of_a_wait_for_antigravitys_subagent_ends_no_later_one() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    let (ended, mut stop) = (subagents_end(&tab), tab.case.back().unwrap().clone());
    stop["fullyIdle"] = json!(false);
    let mut woken = stop.clone();
    woken["hook_event_name"] = json!("PreInvocation");
    woken["invocationNum"] = json!(0);
    tokio::time::pause();
    tab.post("event", ended.clone()).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    tab.post("event", woken).await;
    tab.post("event", another_subagents(&ended, "SessionStart")).await;
    tab.post("event", stop).await;
    tab.post("event", another_subagents(&ended, "Stop")).await;
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(tab.says(), waiting_for_subagents(), "the first one's time");
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(tab.live().state, LiveState::Done, "its own");
}

/// #813: a subagent that the person said no to may send nothing more, and its parent isn't woken: recorded beside a command
/// that runs on, where the report says `working` again
/// (`docs/research/2027-01-02-subagent-sounds-live-check.md`). After an answer in which nothing more comes the row is Done,
/// and that one is its parent's, told as ever. A yes looks the same while the subagent's command says nothing, so the row
/// waits again with its next event.
#[tokio::test]
async fn a_refused_subagent_of_antigravity_leaves_its_parents_done() {
    for (reports, key) in [
        (true, "key Enter"),
        (true, "key Esc"),
        (true, "key 1"),
        (true, "key y"),
        (false, "key Enter"),
    ] {
        let why = format!("{reports} {key}");
        let (asks, answered) = if reports {
            ("> blocked permission", "> working")
        } else {
            ("line pending", "line idle")
        };
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.7/subagent-permission")
            .run(&SUBAGENT_RUNS[usize::from(!reports)..])
            .await
            .run(&[asks, "key Down"])
            .await;
        goes_on(&mut tab).await;
        assert!(tab.closed() && tab.live().state != LiveState::Done, "{why}: unanswered");
        tab.run(&[key, answered]).await;
        goes_on(&mut tab).await;
        let done = tab.live();
        assert_eq!((done.state, done.woken), (LiveState::Done, false), "{why}");
        assert_eq!((tab.told().1, tab.unread()), (1, 1), "{why}");
        // It asks once more, and the no gives the row the Done that was told.
        if reports {
            tab.run(&[asks, "later", "> idle"]).await;
            assert_eq!((tab.live(), tab.told().1, tab.unread()), (done, 1, 1), "{why}");
            continue;
        }
        // It was a yes, and its command is over.
        for event in &SUBAGENT_ENDS[..5] {
            tab.run(&[event]).await;
            assert_eq!(tab.says(), waiting_for_subagents(), "{why} {event}");
        }
        goes_on(&mut tab).await;
        assert_eq!(tab.says(), waiting_for_subagents(), "{why}: it works");
        tab.run(&SUBAGENT_ENDS[5..]).await;
        assert_eq!(tab.live().state, LiveState::Done, "{why}");
    }
}

/// #813: which subagent an answer was for nothing tells. One that goes on says so, and once it has ended too, the one that
/// was refused keeps the row waiting no more.
#[tokio::test]
async fn a_refused_subagent_of_antigravity_ends_the_wait_once_the_other_one_has() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    let ended = subagents_end(&tab);
    tab.post("event", another_subagents(&ended, "SessionStart")).await;
    tab.run(&["> blocked permission", "key Enter"]).await;
    tab.post("event", another_subagents(&ended, "PostToolUse")).await;
    tab.run(&["> working"]).await;
    goes_on(&mut tab).await;
    assert_eq!(tab.says(), waiting_for_subagents(), "the other one works");
    tab.post("event", another_subagents(&ended, "Stop")).await;
    goes_on(&mut tab).await;
    let done = tab.live();
    assert_eq!((done.state, done.woken), (LiveState::Done, false));
    assert_eq!((tab.told().1, tab.unread()), (1, 1));
}

/// #813: the same where the no comes before the parent's `Stop`, which counts the refused one as at work.
#[tokio::test]
async fn a_subagent_of_antigravity_refused_in_its_parents_turn_ends_the_wait_too() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS[..11]).await;
    tab.run(&["> blocked permission", "key Esc", "> working", "rec Stop"])
        .await;
    goes_on(&mut tab).await;
    let done = tab.live();
    assert_eq!((done.state, done.woken), (LiveState::Done, false));
    assert_eq!((tab.told().1, tab.unread()), (1, 1));
}

/// #813: the parent's Done was told after a first no. A second one, beside a command that runs on, gives the row that Done
/// again and tells nothing.
#[tokio::test]
async fn a_second_no_to_antigravitys_subagent_tells_its_parents_done_no_second_time() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    tab.run(&["> blocked permission", "later", "> idle"]).await;
    let done = tab.live();
    assert_eq!((done.state, tab.told().1), (LiveState::Done, 1));
    let works = tab.case[0].clone();
    tab.run(&["> blocked permission"]).await;
    tab.post("event", works).await;
    tab.run(&["key Enter", "> working"]).await;
    assert_eq!(tab.says(), waiting_for_subagents());
    goes_on(&mut tab).await;
    assert_eq!((tab.live(), tab.told().1, tab.unread()), (done, 1, 1));
}

/// #813: a message forgot the subagent, and that turn was Done beside a command that runs on. The subagent asks then, and after
/// the answer the report says `working`, with nothing behind it after a no: the row says that Done again, and tells it no
/// second time. After a yes the subagent's next event has the row work again, until it has ended.
#[tokio::test]
async fn an_answer_to_a_forgotten_subagent_of_antigravity_starts_the_end_of_its_wait() {
    for (key, known) in [
        ("key Enter", true),
        ("key Esc", true),
        ("key 1", true),
        ("key Enter", false),
    ] {
        let why = format!("{key} {known}");
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
        let (works, ended) = (tab.case[0].clone(), subagents_end(&tab));
        let stop = tab.case.back().unwrap().clone();
        tab.run(&["key Enter"]).await;
        next_turn(&mut tab, &stop, false).await;
        let done = tab.live();
        assert_eq!((done.state, done.woken), (LiveState::Done, false), "{why}");
        assert_eq!((tab.told().1, tab.unread()), (1, 1), "{why}");
        if known {
            tab.post("event", works.clone()).await;
        }
        tab.run(&["> blocked permission", key, "> working"]).await;
        assert_eq!(tab.says(), thinking(), "{why}");
        goes_on(&mut tab).await;
        if !known {
            // Its hook was lost, so nothing says whose prompt it was.
            assert_eq!(tab.live().state, LiveState::Done, "{why}");
            continue;
        }
        assert_eq!((tab.live(), tab.told().1, tab.unread()), (done, 1, 1), "{why}");
        tab.post("event", works).await;
        goes_on(&mut tab).await;
        assert_eq!(tab.says(), thinking(), "{why}: it works");
        tab.post("event", ended).await;
        goes_on(&mut tab).await;
        assert_eq!(tab.live().state, LiveState::Done, "{why}");
    }
    // The parent's own prompt, in its turn: it is known to work, however long its command says nothing.
    let mut tab = Tab::open("antigravity").await;
    tab.run(&["> working", "PreInvocation", "PreToolUse"]).await;
    tab.run(&["> blocked permission", "key Enter", "> working"]).await;
    goes_on(&mut tab).await;
    assert_eq!(tab.live().state, LiveState::Working);
}

/// #813: an Enter with nothing asked, as far as anything tells, forgets the subagents, and the time starts then too. What one
/// of them does after that Done has the row wait again.
#[tokio::test]
async fn an_enter_that_forgets_antigravitys_subagents_starts_the_end_of_their_wait() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    tab.run(&["key y"]).await;
    goes_on(&mut tab).await;
    assert_eq!(tab.says(), waiting_for_subagents(), "text");
    tab.run(&["key Enter"]).await;
    goes_on(&mut tab).await;
    let done = tab.live();
    assert_eq!((done.state, done.woken), (LiveState::Done, false));
    tab.run(&SUBAGENT_ENDS[..1]).await;
    assert_eq!(tab.says(), waiting_for_subagents());
}

/// #813: the last subagent has ended, and its parent isn't woken. As for Claude Code, StackADE ends the wait after a while.
/// That Done is the subagent's, unless the person sent a message since.
#[tokio::test]
async fn a_wait_for_antigravitys_subagent_ends_a_while_after_the_last_one() {
    for (keys, another, woken) in [
        (&[][..], false, Some(true)),
        (&["key Enter"], false, Some(false)),
        (&[], true, None),
    ] {
        let why = format!("{keys:?} {another}");
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
        let parents = tab.conversation.clone();
        let ends = |body: &&Value| body["hookEventName"] == "Stop" && body["conversationId"] != json!(parents);
        let mut ended = tab.case.iter().find(ends).expect("the subagent's end").clone();
        if another {
            let mut other = ended.clone();
            other["conversationId"] = json!("00000000-0000-4000-8000-000000000009");
            other["hook_event_name"] = json!("SessionStart");
            tab.post("event", other).await;
        }
        goes_on(&mut tab).await;
        assert_eq!(tab.says(), waiting_for_subagents(), "{why}: it works");
        tab.run(keys).await;
        tab.post("event", ended.clone()).await;
        goes_on(&mut tab).await;
        let Some(woken) = woken else {
            assert_eq!(tab.says(), waiting_for_subagents(), "{why}");
            // The other one's end is the last.
            ended["conversationId"] = json!("00000000-0000-4000-8000-000000000009");
            tab.post("event", ended).await;
            goes_on(&mut tab).await;
            assert_eq!(tab.live().state, LiveState::Done, "{why}");
            continue;
        };
        let done = tab.live();
        assert_eq!((done.state, done.woken), (LiveState::Done, woken), "{why}");
        let told = usize::from(!woken);
        assert_eq!((tab.told(), tab.unread()), ((0, told), 1), "{why}");
        // The report of it is no second one.
        tab.run(&["> done"]).await;
        assert_eq!((tab.live(), tab.told().1), (done, told), "{why}");
    }
    // Woken in time, its turn ends as ever.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    tab.run(&SUBAGENT_ENDS[..11]).await;
    goes_on(&mut tab).await;
    assert_eq!(tab.live().state, LiveState::Working);
    // It is woken after that Done, which said nothing of a message.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
    let stop = tab.case.back().unwrap().clone();
    let parents = tab.conversation.clone();
    let ends = |body: &&Value| body["hookEventName"] == "Stop" && body["conversationId"] != json!(parents);
    let ended = tab.case.iter().find(ends).unwrap().clone();
    tab.post("event", ended).await;
    goes_on(&mut tab).await;
    next_turn(&mut tab, &stop, true).await;
    let live = tab.live();
    assert_eq!((live.state, live.woken), (LiveState::Done, true));
}

/// #813: an Enter typed in the tab since the `Stop`, or in the turn that it ended, is a message, also one with the words of
/// the last. The one that sent that turn comes before its first hook, and another key sends nothing.
#[tokio::test]
async fn an_enter_since_antigravitys_turn_began_makes_the_next_done_the_persons() {
    for (in_turn, after, woken) in [
        (None, "key Enter", false),
        (None, "key y", true),
        (None, "key Esc", true),
        (Some("key Enter"), "key y", false),
        (Some("key y"), "key y", true),
    ] {
        for waits in [true, false] {
            let why = format!("{in_turn:?} {after} {waits}");
            let mut tab = Tab::open("antigravity").await;
            tab.plays("1.6.7/subagent-permission");
            let mut stop = tab.case[10].clone();
            tab.run(&["key Enter"]).await;
            if waits {
                tab.run(&SUBAGENT_RUNS[..3]).await;
                tab.run(in_turn.as_slice()).await;
                tab.run(&SUBAGENT_RUNS[3..11]).await;
            } else {
                // The same with a command alone.
                tab.case.clear();
                stop["conversationId"] = json!(CONVERSATION);
                stop["rootConversationId"] = json!(CONVERSATION);
                let mut start = stop.clone();
                start["hook_event_name"] = json!("PreInvocation");
                start["invocationNum"] = json!(0);
                tab.run(&["> working"]).await.post("event", start).await;
                tab.run(in_turn.as_slice()).await;
            }
            tab.post("event", stop.clone()).await;
            let state = if waits { LiveState::Working } else { LiveState::Done };
            assert_eq!(tab.live().state, state, "{why}");
            tab.run(&[after]).await;
            next_turn(&mut tab, &stop, true).await;
            let live = tab.live();
            assert_eq!((live.state, live.woken), (LiveState::Done, woken), "{why}");
        }
    }
}

/// The same in the Sidebar Shell, which is no row and whose harness no key answers, but may become one.
#[test]
fn an_enter_in_the_sidebar_shell_makes_antigravitys_next_done_the_persons() {
    let shell = Relaunch {
        elevated: false,
        profile_id: "sleeper".into(),
        agent: None,
        cwd: "C:/work".into(),
        mode: None,
        name: "sleeper".into(),
        preset: None,
    };
    let mut stop = recorded_case("1.6.6/normal-turn").pop_back().unwrap();
    stop["fullyIdle"] = json!(false);
    let by = Reporter {
        agent: Some("antigravity"),
        session: Some(CONVERSATION),
        ..Reporter::from("a")
    };
    let reg = Registry::new();
    reg.open_panel("a", shell, "C:/work".into(), 7, || None);
    let ends = || reg.turn_end(by, &stop, None, 1).woken;
    assert_eq!((ends(), ends()), (false, true));
    reg.note_typed("a", Typed::Answer);
    assert!(!ends());
}

/// #813: a message the person sent while the subagent worked makes the Done that follows theirs, however it is told. Its
/// words tell one that no Enter in the tab sent.
#[tokio::test]
async fn antigravitys_done_is_the_persons_after_a_message_of_theirs() {
    for (words, all_over, woken) in [
        ("And the tests?", true, false),
        // Its turn ended while the subagent worked on, whose end comes after.
        ("And the tests?", false, true),
        ("", true, true),
    ] {
        let why = format!("{words} {all_over}");
        let mut tab = Tab::open("antigravity").await;
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS[..11]).await;
        let left = tab.case.pop_front().unwrap();
        let of_the_next = |mut body: Value| {
            if !words.is_empty() {
                body["lastUserInput"] = json!(words);
            }
            body
        };
        let mut start = of_the_next(left.clone());
        start["hook_event_name"] = json!("PreInvocation");
        start["invocationNum"] = json!(0);
        let mut stop = of_the_next(left.clone());
        stop["fullyIdle"] = json!(all_over);
        tab.post("event", left).await;
        tab.post("event", start).await;
        assert_eq!(tab.says(), thinking(), "{why}");
        // The subagent's tool is over, and it goes on.
        let goes_on = tab.case.pop_front().unwrap();
        tab.post("event", goes_on).await;
        tab.post("event", stop).await;
        tab.run(&["> done"]).await;
        let live = tab.live();
        assert_eq!((live.state, live.woken), (LiveState::Done, woken), "{why}");
    }
}

/// #813: a held Done that something took off the row before it showed says by itself whether background work brought it, for
/// the notifier, which tells it by its time.
#[tokio::test]
async fn a_held_done_that_passed_says_whether_it_was_woken() {
    let plan = recorded_case("1.6.6/plan-rejected");
    let is_plan = |body: &&Value| {
        body["hookEventName"] == "PostToolUse"
            && body["toolCall"]["args"]["ArtifactMetadata"]["RequestFeedback"] == true
    };
    let plan = plan.iter().find(is_plan).expect("the plan's write");
    for ends in ["a message", "live status off"] {
        for woken in [true, false] {
            let mut tab = Tab::typed("antigravity").await;
            tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
            if woken {
                tab.run(&SUBAGENT_ENDS[..11]).await;
            } else {
                let conversation = tab.conversation.clone();
                tab.case.drain(..11);
                tab.sends(&conversation, "Stop").await;
                tab.sends(&conversation, "PreInvocation").await;
            }
            let mut wrote = plan.clone();
            wrote["conversationId"] = json!(tab.conversation);
            wrote["rootConversationId"] = json!(tab.conversation);
            wrote["lastUserInput"] = tab.case[0]["lastUserInput"].clone();
            tab.post("event", wrote).await;
            tab.run(&["rec Stop"]).await;
            assert_eq!(tab.live().state, LiveState::Working, "{ends} {woken}: held");
            ends_by(&mut tab, ends).await;
            let (_, waits) = tab.st.registry().snapshot_to_tell();
            assert!(waits.passed.contains_key(&tab.id), "{ends} {woken}");
            assert_eq!(waits.passed_woken.contains(&tab.id), woken, "{ends} {woken}");
        }
    }
}

/// #813: nothing of the message is kept to tell it by.
#[tokio::test]
async fn the_hook_log_keeps_no_text_of_antigravitys_messages() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.7/subagent-permission");
    let words = tab.case[0]["lastUserInput"].as_str().unwrap().to_string();
    tab.run(&SUBAGENT_RUNS).await.run(&SUBAGENT_ENDS).await;
    let kept = serde_json::to_string(&tab.st.hook_log().recent(Some(&tab.id))).unwrap();
    assert!(!words.is_empty() && !kept.contains(&words));
    let row = serde_json::to_string(&tab.row()).unwrap();
    assert!(tab.live().woken && !row.contains("woken"), "{row}");
}

/// #813: where the real end never comes, the next message, another conversation, live status off and the end of Antigravity
/// each take the wait off the row, and none of them is a Done. (Its own reports:
/// `a_subagents_wait_of_antigravity_ends_by_its_reports_alone`.)
#[tokio::test]
async fn a_wait_for_antigravitys_subagent_ends_without_its_end() {
    for ends in [
        "a message",
        "a new conversation",
        "live status off",
        "an event it can't read",
        "the harness's exit",
        "the process's exit",
        "a Restart",
    ] {
        let mut tab = Tab::typed("antigravity").await;
        tab.plays("1.6.7/subagent-permission").run(&SUBAGENT_RUNS).await;
        assert_eq!(tab.says(), waiting_for_subagents(), "{ends}");
        ends_by(&mut tab, ends).await;
        tab.run(&["settled", "later"]).await;
        let live = tab.row().live;
        let says = live.as_ref().map(|live| (live.state, live.phrase.as_str()));
        assert_ne!(says, Some((LiveState::Working, "Waiting for Subagents")), "{ends}");
        assert!(live.is_none_or(|live| live.state != LiveState::Done), "{ends}");
        assert_eq!((tab.told(), tab.unread()), ((0, 0), 0), "{ends}");
    }
}

/// Has `ends`, something other than the harness's report, end what the row of `tab`, a `Tab::typed` of Antigravity, says.
async fn ends_by(tab: &mut Tab, ends: &str) {
    let (id, conversation) = (tab.id.clone(), tab.conversation.clone());
    let generation = tab.row().generation.unwrap();
    let by = Reporter {
        tab_id: &id,
        generation: Some(generation),
        agent: Some("antigravity"),
        session: Some(&conversation),
    };
    let registry = tab.st.registry();
    match ends {
        "a message" => tab.sends(&conversation, "PreInvocation").await,
        "a new conversation" => tab.sends(OTHER, "SessionStart").await,
        "live status off" => registry.set_status_off(by, "off".into()),
        "an event it can't read" => assert!(registry.set_unreadable(by, "unreadable")),
        "the harness's exit" => registry.mark(&id, Mark::Finished(Some(0)), &away()),
        "the process's exit" => registry.mark_exited(&id, generation, 0),
        _ => drop(registry.begin_restart(&id, None).unwrap()),
    }
}

/// The review of #799: the hook log keeps nothing of a plan's text, as it keeps none of Claude Code's (#798), whether or not
/// the write failed. What the plan turn writes beside it stays, and so does a subagent's task, as in every harness's log.
#[tokio::test]
async fn the_hook_log_keeps_no_text_of_antigravitys_plan() {
    let tab = Tab::open("antigravity").await;
    let (id, st) = (tab.id.clone(), tab.st.clone());
    let kept = |name: &str| {
        let events = st.hook_log().recent(Some(&id));
        let bodies = events.into_iter().map(|event| event.body);
        bodies
            .filter(|body| body["hook_event_name"] == name)
            .collect::<Vec<Value>>()
    };
    let case = recorded_case("1.6.6/plan-approved");
    let plan = |body: &Value| body["toolCall"]["args"]["ArtifactMetadata"]["RequestFeedback"] == true;
    for name in ["PreToolUse", "PostToolUse"] {
        let write = case.iter().find(|body| body["hookEventName"] == name && plan(body));
        let write = write.expect("the plan's write");
        let mut failed = write.clone();
        failed["error"] = json!("no");
        for body in [write.clone(), failed] {
            tab.post("event", body).await;
            let kept = kept(name).pop().expect("the event");
            let text = kept.to_string();
            assert!(
                !text.contains("Goal Description") && !text.contains("Implementation plan"),
                "{text}"
            );
            let args = &kept["toolCall"]["args"];
            assert_eq!(args["Path"], write["toolCall"]["args"]["Path"]);
            assert!(plan(&kept));
        }
        let other = case.iter().find(|body| {
            let args = &body["toolCall"]["args"];
            body["hookEventName"] == name && args["Content"].is_string() && !plan(body)
        });
        let other = other.expect("another file's write");
        tab.post("event", other.clone()).await;
        let kept = kept(name).pop().expect("the event");
        assert_eq!(kept["toolCall"], other["toolCall"]);
    }
    let asked = recorded_case("1.6.7/subagent-permission");
    let task = asked
        .iter()
        .find(|body| body["toolCall"].to_string().contains("echo sub2"));
    let task = task.expect("the subagent's task");
    tab.post("event", task.clone()).await;
    let name = task["hookEventName"].as_str().unwrap();
    assert_eq!(kept(name).pop().expect("the event")["toolCall"], task["toolCall"]);
}

/// The review of #799: a held Done that something else than a wait, an `idle` or its time ends is counted and told all the
/// same, as one that was never held.
#[tokio::test]
async fn a_held_done_is_counted_and_told_whatever_ends_it() {
    for why in [
        "a message",
        "a new conversation",
        "live status off",
        "an event it can't read",
        "the harness's exit",
        "the process's exit",
        "a Restart",
    ] {
        let mut tab = Tab::typed("antigravity").await;
        tab.plays("1.6.6/plan-rejected").run(&PLANS).await;
        tab.run(&["rec Stop"]).await;
        assert_eq!((tab.live().state, tab.unread()), (LiveState::Working, 0), "{why}");
        let title = format!("{} is done", tab.row().name);
        ends_by(&mut tab, why).await;
        tab.look();
        assert_eq!(tab.told(), (0, 1), "{why}");
        // In the name the row had then, though it may be the shell's again by now.
        let banner = tab.told.last().and_then(|told| told.banner.as_ref()).expect(why);
        assert_eq!((&banner.title, banner.body.as_str()), (&title, "Done"), "{why}");
        // A new process has no turns.
        let unread = u32::from(why != "a Restart");
        assert_eq!(tab.unread(), unread, "{why}");
        tab.run(&["settled", "later"]).await;
        assert_eq!((tab.told(), tab.unread()), ((0, 1), unread), "{why}: once");
    }
    // In a tab launched as Antigravity a new conversation keeps the old one's status until its first turn.
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected")
        .run(&PLANS)
        .await
        .run(&["rec Stop"])
        .await;
    tab.sends(OTHER, "SessionStart").await;
    tab.sends(OTHER, "PreInvocation").await;
    assert_eq!(tab.says(), thinking());
    assert_eq!((tab.told(), tab.unread()), ((0, 1), 1));
}

/// The review of #799: the time of a hold that a message ended is not the next one's.
#[tokio::test]
async fn a_held_done_waits_its_own_time() {
    let mut tab = Tab::open("antigravity").await;
    tab.plays("1.6.6/plan-rejected");
    let is_plan = |body: &&Value| {
        body["hookEventName"] == "PostToolUse"
            && body["toolCall"]["args"]["ArtifactMetadata"]["RequestFeedback"] == true
    };
    let plan = tab.case.iter().find(is_plan).expect("the plan's write").clone();
    tab.run(&PLANS).await;
    let stop = tab.case[0].clone();
    tab.run(&["rec Stop"]).await;
    let conversation = tab.conversation.clone();
    tokio::time::sleep(settle("antigravity") * 3 / 5).await;
    tab.sends(&conversation, "PreInvocation").await;
    tab.post("event", plan).await;
    let held = Instant::now();
    tab.post("event", stop).await;
    while tab.live().state != LiveState::Done {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(held.elapsed() >= settle("antigravity"), "after {:?}", held.elapsed());
}

/// A subagent of Antigravity is a conversation of its own. One that starts after its parent's `Stop` doesn't take the row
/// from that one.
#[tokio::test]
async fn a_subagents_start_after_its_parents_stop_is_no_new_conversation() {
    let mut tab = Tab::open("antigravity").await;
    tab.run(&["> working", "PreInvocation", "Stop"]).await;
    for body in recorded_case("1.6.7/subagent-permission")
        .into_iter()
        .filter(|body| body["conversationId"] != body["rootConversationId"])
        .take(2)
    {
        let mut body = body;
        body["rootConversationId"] = json!(CONVERSATION);
        tab.post("event", body).await;
    }
    tab.run(&["PreInvocation"]).await;
    assert_eq!(tab.says(), thinking());
    tab.run(&["Stop", "> done"]).await;
    assert_eq!(tab.live().state, LiveState::Done);
}
