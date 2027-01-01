//! #687: a harness process whose events StackADE can't read stays on Status Limited until another process of a harness
//! takes its place. Through the hook route, as its later events come in, for each supported harness.
//!
//! #690: which version's process that is. One newer than the recorded ones has full status until an event of it lacks a
//! field the status needs.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use stackade_core::pty::Mark;
use stackade_core::registry::{Relaunch, Reporter};
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{Activity, LiveState, Profile, SessionInfo, SessionMode, ShellFamily, UiView};
use std::time::Duration;
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const AGENTS: [&str; 3] = ["claude", "codex", "antigravity"];
const NOTE: &str = "This version sends events StackADE can't read";

/// A state with the open tab "a" in `C:/work`, launched as `launched` or a shell tab, with no process behind it. Each
/// harness's version is a recorded one, so its events drive the row.
fn state(home: &std::path::Path, launched: Option<&str>) -> AppState {
    let profile = Profile {
        id: "test".into(),
        name: "Test".into(),
        command: vec!["no-shell-stackade-test".into()],
        family: ShellFamily::Posix,
        cwd: None,
        env: Vec::new(),
        shell_integration: true,
        terminal_theme: None,
        detected: true,
    };
    let st = AppState::new(TOKEN.into(), PORT, vec![], home.into(), vec![profile])
        .with_claude_version(Some("2.1.302".into()))
        .with_codex_version(Some("0.163.0".into()))
        .with_agy_version(Some("1.4.7".into()))
        .with_agent_check(|_| true)
        .with_agent_path(|_| None)
        .with_tab_path(|| None)
        .with_context_budget(Duration::from_secs(30))
        .with_done_settle(Duration::from_millis(20))
        .with_subagent_wait(Duration::from_millis(20))
        .with_claude_compact_paths(home.join("user"), vec![]);
    let generation = st.registry().reserve(
        "a",
        Relaunch {
            elevated: false,
            profile_id: "test".into(),
            agent: launched.map(str::to_string),
            cwd: "C:/work".into(),
            mode: launched.map(|_| SessionMode::Manual),
            name: "A".into(),
            preset: None,
        },
    );
    st.registry().process_started("a", generation);
    st
}

fn row(st: &AppState) -> SessionInfo {
    st.registry().row("a").unwrap()
}

fn generation(st: &AppState) -> u64 {
    st.registry().generation("a").unwrap()
}

/// Posts what `agent`'s bridge sends from tab "a", from its process `generation`.
async fn post(st: &AppState, agent: &str, generation: u64, (role, body): (&str, Value)) {
    let request = Request::builder()
        .method("POST")
        .uri("/v1/hook")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header("x-stackade-role", role)
        .header("x-stackade-agent", agent)
        .header("x-stackade-tab", "a")
        .header("x-stackade-version", "0.0.0")
        .header("x-stackade-generation", generation.to_string())
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = router(st.clone()).oneshot(request).await.unwrap();
    assert_eq!(res.status(), StatusCode::NO_CONTENT);
}

/// An event `name` of `agent`'s session `session`, which works in `C:/work/<session>`.
fn event(agent: &str, session: &str, name: &str, more: Value) -> (&'static str, Value) {
    let mut body = json!({ "hook_event_name": name });
    let object = body.as_object_mut().unwrap();
    if agent == "antigravity" {
        object.insert("conversationId".into(), session.into());
    } else {
        object.insert("session_id".into(), session.into());
        object.insert("cwd".into(), format!("C:/work/{session}").into());
    }
    object.extend(more.as_object().unwrap().clone());
    ("event", body)
}

fn start(agent: &str, session: &str) -> (&'static str, Value) {
    event(agent, session, "SessionStart", json!({ "source": "clear" }))
}

fn prompt(agent: &str, session: &str) -> (&'static str, Value) {
    match agent {
        "antigravity" => event(agent, session, "PreInvocation", json!({ "invocationNum": 0 })),
        _ => event(agent, session, "UserPromptSubmit", json!({})),
    }
}

fn stop(agent: &str, session: &str) -> (&'static str, Value) {
    event(
        agent,
        session,
        "Stop",
        json!({ "last_assistant_message": "All done.", "error": "" }),
    )
}

/// Everything a harness sends in a turn that asks, runs a subagent and ends, and its status line.
fn whole_turn(agent: &str, session: &str) -> Vec<(&'static str, Value)> {
    let tool = json!({
        "tool_name": "Bash", "tool_input": { "command": "ls" }, "permission_mode": "plan",
        "toolCall": { "name": "run_command", "args": { "CommandLine": "ls" } },
    });
    let mut calls = vec![
        prompt(agent, session),
        event(agent, session, "PreToolUse", tool.clone()),
        event(agent, session, "PostToolUse", tool),
        event(
            agent,
            session,
            "Notification",
            json!({ "notification_type": "permission_prompt" }),
        ),
        event(agent, session, "SubagentStart", json!({ "agent_id": "x" })),
        event(agent, session, "SubagentStop", json!({ "agent_id": "x" })),
    ];
    if agent != "codex" {
        let line = json!({
            "session_id": session, "cwd": format!("C:/work/{session}"), "tool_confirmation_pending": true,
            "model": { "id": "m", "display_name": "M" }, "agent_state": "working",
        });
        calls.push(("statusline", line));
    }
    calls.push(stop(agent, session));
    calls
}

fn reporter<'a>(agent: &'a str, session: &'a str, generation: u64) -> Reporter<'a> {
    Reporter {
        tab_id: "a",
        generation: Some(generation),
        agent: Some(agent),
        session: Some(session),
    }
}

/// The timers that show a held Done and end a wait for subagents have run.
async fn settle() {
    tokio::time::sleep(Duration::from_millis(150)).await;
}

/// Tab "a" with `agent` in a turn of its session "s1", which shows Working, and then the mark.
async fn marked(st: &AppState, agent: &str) -> u64 {
    let process = generation(st);
    post(st, agent, process, start(agent, "s1")).await;
    post(st, agent, process, prompt(agent, "s1")).await;
    assert_eq!(row(st).live.map(|l| l.state), Some(LiveState::Working), "{agent}");
    assert!(
        st.registry().set_unreadable(reporter(agent, "s1", process), NOTE),
        "{agent}"
    );
    let marked = row(st);
    assert_eq!(
        (marked.live, marked.status_note.as_deref()),
        (None, Some(NOTE)),
        "{agent}"
    );
    process
}

/// The same process's later events, a whole turn, its status line and the next conversation's among them, leave the row
/// as the mark left it: the sentence, no status, no turn, no "needs you" and the mode it had.
#[tokio::test]
async fn a_marked_processs_later_events_change_no_status_and_keep_the_sentence() {
    for agent in AGENTS {
        let home = tempfile::tempdir().unwrap();
        let st = state(home.path(), Some(agent));
        let process = marked(&st, agent).await;
        let turns = row(&st).turns;
        let mut calls = whole_turn(agent, "s1");
        calls.push(start(agent, "s2"));
        calls.extend(whole_turn(agent, "s2"));
        for call in calls {
            let name = call.1["hook_event_name"].as_str().unwrap_or(call.0).to_string();
            post(&st, agent, process, call).await;
            let row = row(&st);
            assert_eq!(row.live, None, "{agent}, {name}");
            assert_eq!(row.status_note.as_deref(), Some(NOTE), "{agent}, {name}");
            assert_eq!(row.attention, None, "{agent}, {name}");
            assert_eq!(row.stuck, None, "{agent}, {name}");
            assert_eq!(row.mode, Some(SessionMode::Manual), "{agent}, {name}");
        }
        settle().await;
        let row = row(&st);
        assert_eq!((row.live, row.status_note.as_deref()), (None, Some(NOTE)), "{agent}");
        assert_eq!(row.turns, turns, "{agent}");
    }
}

/// The mark in the moment a finished turn is held back (Claude Code), or while the harness's own prompt shows
/// (Antigravity): neither the Done nor the prompt is left on the row.
#[tokio::test]
async fn the_mark_takes_a_held_done_and_the_harnesss_own_prompt() {
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path(), Some("claude"));
    let process = generation(&st);
    post(&st, "claude", process, prompt("claude", "s1")).await;
    post(&st, "claude", process, stop("claude", "s1")).await;
    assert!(st.registry().set_unreadable(reporter("claude", "s1", process), NOTE));
    settle().await;
    assert_eq!(row(&st).live, None);
    assert_eq!(row(&st).turns.finished, 0);

    let home = tempfile::tempdir().unwrap();
    let st = state(home.path(), Some("antigravity"));
    let process = generation(&st);
    post(&st, "antigravity", process, prompt("antigravity", "s1")).await;
    let asks = json!({ "session_id": "s1", "tool_confirmation_pending": true, "agent_state": "working" });
    post(&st, "antigravity", process, ("statusline", asks)).await;
    assert!(row(&st).attention.is_some());
    assert!(
        st.registry()
            .set_unreadable(reporter("antigravity", "s1", process), NOTE)
    );
    assert_eq!(row(&st).attention, None);
}

/// #423: after a Restart the new process is judged by its own events: it starts without the mark, and an event of the
/// process it replaced, which comes late, doesn't put the mark on it.
#[tokio::test]
async fn a_restarted_harness_starts_unmarked_and_a_late_event_of_the_old_one_marks_nothing() {
    for agent in AGENTS {
        let home = tempfile::tempdir().unwrap();
        let st = state(home.path(), Some(agent));
        let old = marked(&st, agent).await;
        let (_, new) = st.registry().begin_restart("a", SessionMode::Manual).unwrap();
        st.registry().process_started("a", new);
        assert_eq!(row(&st).status_note, None, "{agent}");

        assert!(
            !st.registry().set_unreadable(reporter(agent, "s1", old), NOTE),
            "{agent}"
        );
        assert_eq!(row(&st).status_note, None, "{agent}, the late event");
        post(&st, agent, new, prompt(agent, "s1")).await;
        assert!(
            !st.registry().set_unreadable(reporter(agent, "s1", old), NOTE),
            "{agent}"
        );
        let row = row(&st);
        assert_eq!(row.live.map(|l| l.state), Some(LiveState::Working), "{agent}");
        assert_eq!(row.status_note, None, "{agent}");
    }
}

/// The row falls back to what it shows for a version StackADE doesn't know: Working and Idle from its output, in the same
/// words but for the sentence.
#[tokio::test]
async fn a_marked_row_shows_what_an_unknown_versions_row_shows() {
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path(), Some("codex"));
    let process = marked(&st, "codex").await;
    let other = tempfile::tempdir().unwrap();
    let unknown = state(other.path(), Some("codex")).with_codex_version(Some("0.162.9".into()));
    for call in [start("codex", "s1"), prompt("codex", "s1")] {
        post(&unknown, "codex", generation(&unknown), call).await;
    }
    for activity in [Activity::Working, Activity::Idle] {
        for st in [&st, &unknown] {
            assert_eq!(st.registry().activity_candidates(), [("a".to_string(), generation(st))]);
            st.registry().set_activity("a", generation(st), Some(activity));
        }
        post(&st, "codex", process, prompt("codex", "s1")).await;
        let (marked, mut expected) = (row(&st), row(&unknown));
        assert_eq!(marked.activity, Some(activity));
        assert!(expected.status_note.is_some());
        expected.status_note = Some(NOTE.into());
        // Two processes, so two numbers.
        assert_ne!(marked.generation, expected.generation);
        expected.generation = marked.generation;
        assert_eq!(marked, expected);
    }
}

/// What goes on for a version StackADE doesn't know goes on: the tab follows the conversation in front and its
/// directory, session history records it, and "Copy resume command" names it.
#[tokio::test]
async fn a_marked_processs_conversations_are_still_followed_recorded_and_copied() {
    const NEXT: &str = "11111111-2222-3333-4444-555555555555";
    for (agent, resume, file) in [
        ("claude", "claude --resume", format!("{NEXT}.jsonl")),
        (
            "codex",
            "codex resume",
            format!("rollout-2026-01-01T00-00-00-{NEXT}.jsonl"),
        ),
        (
            "antigravity",
            "agy --conversation",
            format!("antigravity-cli/brain/{NEXT}/.system_generated/logs/transcript_full.jsonl"),
        ),
    ] {
        let home = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        let transcript = files.path().join(file);
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(&transcript, "{}\n").unwrap();
        let st = state(home.path(), Some(agent));
        let process = marked(&st, agent).await;
        post(&st, agent, process, stop(agent, "s1")).await;
        for (role, mut body) in [start(agent, NEXT), prompt(agent, NEXT), stop(agent, NEXT)] {
            body["transcript_path"] = transcript.to_string_lossy().into();
            body["transcriptPath"] = transcript.to_string_lossy().into();
            post(&st, agent, process, (role, body)).await;
        }
        assert_eq!(row(&st).status_note.as_deref(), Some(NOTE), "{agent}");
        assert!(!st.registry().runs_below("a", agent, Some(NEXT)), "{agent}");
        assert!(st.registry().runs_below("a", agent, Some("s1")), "{agent}");
        if agent != "antigravity" {
            assert_eq!(row(&st).current_dir, Some(format!("C:/work/{NEXT}")), "{agent}");
        }
        assert!(st.history().get(agent, NEXT).unwrap().is_some(), "{agent}");
        let request = Request::builder()
            .uri("/v1/sessions/a/resume-command")
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap();
        let res = router(st.clone()).oneshot(request).await.unwrap();
        let bytes = axum::body::to_bytes(res.into_body(), 64 * 1024).await.unwrap();
        let answer = String::from_utf8_lossy(&bytes);
        assert!(answer.contains(resume) && answer.contains(NEXT), "{agent}: {answer}");
    }
}

/// `st`, where `agent` is at `version`.
fn at(st: AppState, agent: &str, version: &str) -> AppState {
    let version = Some(version.to_string());
    match agent {
        "claude" => st.with_claude_version(version),
        "codex" => st.with_codex_version(version),
        _ => st.with_agy_version(version),
    }
}

/// A recorded event of `agent`, by its path under `tests/fixtures/<agent>/`, as its bridge sends it from the session
/// "s1". Its files and folders are nowhere, so no test reads a real one through them.
fn recorded(agent: &str, path: &str) -> (&'static str, Value) {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(agent)
        .join(format!("{path}.json"));
    let mut body: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let object = body.as_object_mut().unwrap();
    for key in ["transcript_path", "transcriptPath", "workspace", "cwd"] {
        object.remove(key);
    }
    if path.contains("statusline") {
        object.insert("session_id".into(), "s1".into());
        return ("statusline", body);
    }
    if agent == "antigravity" {
        // The bridge adds the name from its `--event` flag.
        let name = path.rsplit('/').next().unwrap().split('-').next().unwrap();
        object.insert("hook_event_name".into(), name.into());
        object.insert("conversationId".into(), "s1".into());
    } else {
        object.insert("session_id".into(), "s1".into());
    }
    let asks = object["hook_event_name"] == "PermissionRequest";
    (if asks { "permission" } else { "event" }, body)
}

/// The recorded prompt, tool call and end of a turn of `agent`, and what the row says after each.
fn recorded_turn(agent: &str) -> [(&'static str, LiveState, &'static str); 3] {
    let working = LiveState::Working;
    match agent {
        "claude" => [
            ("2.1.302/UserPromptSubmit", working, "Thinking"),
            ("2.1.302/PreToolUse", working, "Running Bash"),
            ("2.1.302/Stop", LiveState::Done, "Done"),
        ],
        "codex" => [
            ("hooks/0.174.0/UserPromptSubmit", working, "Thinking"),
            ("hooks/0.174.0/PreToolUse-shell", working, "Running Command"),
            ("hooks/0.174.0/Stop-recap", LiveState::Done, "Done"),
        ],
        _ => [
            ("hooks/1.6.4/PreInvocation", working, "Thinking"),
            ("hooks/1.6.4/PreToolUse-run_command", working, "Running Command"),
            ("hooks/1.6.4/Stop", LiveState::Done, "Done"),
        ],
    }
}

/// #690: a version newer than the oldest recorded one, one between two recorded lines included, has full status as long
/// as its events have the fields StackADE reads.
#[tokio::test]
async fn a_newer_version_has_full_status_while_its_events_can_be_read() {
    for (agent, version) in [
        ("claude", "2.2.0"),
        ("claude", "3.0.0"),
        ("codex", "0.170.0"),
        ("codex", "0.180.0"),
        ("codex", "0.180.1+build.7"),
        ("antigravity", "1.5.0"),
        ("antigravity", "1.7.0"),
        ("antigravity", "2.0.0"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        let process = generation(&st);
        for (event, state, phrase) in recorded_turn(agent) {
            post(&st, agent, process, recorded(agent, event)).await;
            settle().await;
            let row = row(&st);
            let shown = row.live.map(|l| (l.state, l.phrase));
            assert_eq!(shown, Some((state, phrase.to_string())), "{agent} {version}, {event}");
            assert_eq!(row.status_note, None, "{agent} {version}, {event}");
        }
        assert_eq!(row(&st).turns.finished, 1, "{agent} {version}");
    }
}

/// Each harness at a newer version, and the sentence its row shows once an event can't be read.
const NEWER: [(&str, &str, &str); 3] = [
    ("claude", "2.2.0", "Claude Code 2.2.0 sends events StackADE can't read"),
    ("codex", "0.180.0", "Codex 0.180.0 sends events StackADE can't read"),
    (
        "antigravity",
        "1.7.0",
        "Antigravity 1.7.0 sends events StackADE can't read",
    ),
];

/// Each field the status needs, with a recorded event that has it: the ticket's rule, read off the recordings.
fn needed_fields(agent: &str) -> &'static [(&'static str, &'static str)] {
    match agent {
        "claude" => &[
            ("2.1.302/SessionStart", "/session_id"),
            ("2.1.302/UserPromptSubmit", "/session_id"),
            ("2.1.302/PreToolUse", "/session_id"),
            ("2.1.302/PermissionRequest", "/session_id"),
            ("2.1.302/PostToolUse", "/session_id"),
            ("2.1.302/PostToolBatch", "/session_id"),
            ("2.1.302/Notification", "/session_id"),
            ("2.1.302/Stop", "/session_id"),
            ("2.1.309/StopFailure", "/session_id"),
            ("2.1.305/SubagentStart", "/session_id"),
            ("2.1.305/SubagentStop", "/session_id"),
            ("2.1.302/SessionEnd", "/session_id"),
            ("2.1.302/UserPromptSubmit", "/hook_event_name"),
            ("2.1.302/PreToolUse", "/tool_name"),
            ("2.1.302/PreToolUse", "/tool_input"),
            ("2.1.302/PermissionRequest", "/tool_name"),
            ("2.1.302/Notification", "/notification_type"),
            ("2.1.302/Stop", "/background_tasks"),
            ("2.1.305/Stop-background", "/background_tasks"),
            ("2.1.309/StopFailure", "/error"),
            ("2.1.305/SubagentStart", "/agent_id"),
            ("2.1.305/SubagentStop", "/agent_id"),
        ],
        "codex" => &[
            ("hooks/0.174.0/SessionStart", "/session_id"),
            ("hooks/0.174.0/UserPromptSubmit", "/session_id"),
            ("hooks/0.174.0/PreToolUse-shell", "/session_id"),
            ("hooks/0.174.0/PermissionRequest-shell", "/session_id"),
            ("hooks/0.174.0/PostToolUse", "/session_id"),
            ("hooks/0.174.0/Stop-recap", "/session_id"),
            ("hooks/0.174.0/Interrupt", "/session_id"),
            ("hooks/0.174.0/SessionEnd", "/session_id"),
            ("hooks/0.174.0/UserPromptSubmit", "/hook_event_name"),
            ("hooks/0.174.0/PreToolUse-apply_patch", "/tool_name"),
            ("hooks/0.174.0/PermissionRequest-shell", "/tool_name"),
            ("hooks/0.163.0/Stop", "/last_assistant_message"),
            ("hooks/0.174.0/Stop-recap", "/last_assistant_message"),
        ],
        _ => &[
            ("hooks/1.6.4/SessionStart", "/conversationId"),
            ("hooks/1.6.4/PreInvocation", "/conversationId"),
            ("hooks/1.6.4/PostInvocation", "/conversationId"),
            ("hooks/1.6.4/PreToolUse-run_command", "/conversationId"),
            ("hooks/1.6.4/PostToolUse", "/conversationId"),
            ("hooks/1.6.4/Stop", "/conversationId"),
            ("hooks/1.6.4/PreToolUse-run_command", "/toolCall"),
            ("hooks/1.6.4/PreToolUse-read_file", "/toolCall/name"),
            ("hooks/1.6.4/Stop", "/terminationReason"),
        ],
    }
}

/// `body` without the field at `pointer`.
fn without(mut body: Value, pointer: &str) -> Value {
    let (parent, key) = pointer.rsplit_once('/').unwrap();
    let object = body.pointer_mut(parent).and_then(Value::as_object_mut).unwrap();
    assert!(object.remove(key).is_some(), "{pointer} is not in the recording");
    body
}

/// #690: the first event of a newer version without a field the status needs puts the tab on Status Limited, and a turn
/// of good events after it doesn't lift it.
#[tokio::test]
async fn a_newer_versions_event_without_a_needed_field_limits_the_tab_for_good() {
    for (agent, version, note) in NEWER {
        for (event, field) in needed_fields(agent) {
            let case = format!("{agent}, {event} without {field}");
            let home = tempfile::tempdir().unwrap();
            let st = at(state(home.path(), Some(agent)), agent, version);
            let process = generation(&st);
            let (prompt, ..) = recorded_turn(agent)[0];
            post(&st, agent, process, recorded(agent, prompt)).await;
            // As recorded it can be read.
            post(&st, agent, process, recorded(agent, event)).await;
            assert_eq!(row(&st).status_note, None, "{case}");

            let (role, body) = recorded(agent, event);
            post(&st, agent, process, (role, without(body, field))).await;
            let limited = || {
                let row = row(&st);
                assert_eq!((row.live, row.status_note.as_deref()), (None, Some(note)), "{case}");
            };
            limited();
            for (event, ..) in recorded_turn(agent) {
                post(&st, agent, process, recorded(agent, event)).await;
                settle().await;
                limited();
            }
        }
    }
}

/// An event of `agent` that lacks a field the status needs, from its session `session`.
fn unreadable(agent: &str, session: &str) -> (&'static str, Value) {
    event(agent, session, "PreToolUse", json!({}))
}

fn limited_by(st: &AppState) -> Option<String> {
    let row = row(st);
    assert!(row.live.is_none() || row.status_note.is_none(), "{row:?}");
    row.status_note
}

fn state_of(st: &AppState) -> Option<LiveState> {
    row(st).live.map(|l| l.state)
}

/// #690: a field that is there with nothing in it, where every recording has a value, can't be read either.
#[tokio::test]
async fn a_null_in_a_needed_field_limits_the_tab_where_no_recording_has_one() {
    for (agent, version, note) in NEWER {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        let nothing = json!({ "tool_name": null, "tool_input": {}, "toolCall": { "name": null } });
        post(&st, agent, generation(&st), event(agent, "s1", "PreToolUse", nothing)).await;
        assert_eq!(limited_by(&st).as_deref(), Some(note), "{agent}");
    }
}

/// #690: an event StackADE doesn't know is ignored whatever it holds, without a session's id too, and one it takes no
/// status from changes none. So is what a status line leaves out ignored, which is unknown on the row.
#[tokio::test]
async fn a_newer_versions_unknown_events_and_status_lines_are_no_reason_to_limit_the_tab() {
    for (agent, version, _) in NEWER {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        let process = generation(&st);
        post(&st, agent, process, prompt(agent, "s1")).await;
        let mut others = vec![
            event(agent, "s1", "SomethingNew", json!({})),
            ("event", json!({ "hook_event_name": "SomethingNew" })),
        ];
        let known: &[&str] = match agent {
            "claude" => &["2.1.302/InstructionsLoaded", "2.1.302/MessageDisplay"],
            "codex" => &[
                "hooks/0.174.0/PreCompact",
                "hooks/0.174.0/PostCompact",
                "hooks/0.174.0/PreModelRequest",
                "hooks/0.174.0/PostModelRequest",
            ],
            _ => &["hooks/1.6.4/SessionStart", "hooks/1.6.4/PostInvocation"],
        };
        others.extend(known.iter().map(|path| recorded(agent, path)));
        if agent != "codex" {
            others.push(("statusline", json!({ "session_id": "s1" })));
        }
        for call in others {
            let case = format!("{agent}, {}", call.1);
            post(&st, agent, process, call).await;
            assert_eq!(limited_by(&st), None, "{case}");
            let live = row(&st).live.unwrap();
            assert_eq!(
                (live.state, live.phrase.as_str()),
                (LiveState::Working, "Thinking"),
                "{case}"
            );
        }
    }
}

/// A recorded version's events are not checked: an event without a field folds as far as it can.
#[tokio::test]
async fn a_recorded_versions_events_are_never_checked() {
    for (agent, version) in [
        ("claude", "2.1.302"),
        ("claude", "2.1.358"),
        ("codex", "0.163.0"),
        ("codex", "0.174.2"),
        ("antigravity", "1.4.7"),
        ("antigravity", "1.6.4"),
    ] {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        for call in [unreadable(agent, "s1"), event(agent, "s1", "Stop", json!({}))] {
            post(&st, agent, generation(&st), call).await;
            settle().await;
            assert_eq!(limited_by(&st), None, "{agent} {version}");
        }
        assert_eq!(state_of(&st), Some(LiveState::Done), "{agent} {version}");
    }
}

/// Switches live status off for `off`.
async fn switch_off(st: &AppState, off: &[&str]) {
    let request = Request::builder()
        .method("PUT")
        .uri("/v1/settings")
        .header(header::HOST, format!("127.0.0.1:{PORT}"))
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(json!({ "appearance": {}, "status_off": off }).to_string()))
        .unwrap();
    let res = router(st.clone()).oneshot(request).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
}

/// An older version, a pre-release and one that can't be read keep their own sentences, whatever their events hold. The
/// switched-off sentence takes its place.
#[tokio::test]
async fn older_pre_release_and_unreadable_versions_read_as_before() {
    let names = [
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("antigravity", "Antigravity"),
    ];
    let older = "is older than the versions StackADE knows";
    let unrecorded = "is not one StackADE has recorded yet";
    for (agent, version, why) in [
        ("claude", "2.1.301", older),
        ("claude", "2.2.0-beta.1", unrecorded),
        ("codex", "0.162.9", older),
        ("codex", "0.170.0-alpha.1", unrecorded),
        ("codex", "0.181.0-alpha.1", unrecorded),
        ("antigravity", "1.4.6", older),
        // A recorded line, before the patch that was recorded.
        ("antigravity", "1.6.3", older),
        ("antigravity", "1.7.0-rc.1", unrecorded),
        ("claude", "", ""),
        ("codex", "", ""),
        ("antigravity", "", ""),
    ] {
        let name = names.iter().find(|(id, _)| *id == agent).unwrap().1;
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        let note = match version {
            "" => format!("{name}'s version could not be read"),
            version => format!("{name} {version} {why}"),
        };
        let process = generation(&st);
        for call in [prompt(agent, "s1"), unreadable(agent, "s1"), stop(agent, "s1")] {
            post(&st, agent, process, call).await;
            assert_eq!(limited_by(&st), Some(note.clone()), "{agent} {version}");
        }
        switch_off(&st, &[agent]).await;
        post(&st, agent, process, prompt(agent, "s1")).await;
        assert_eq!(limited_by(&st), Some(format!("Live status is off for {name}")));
    }
}

/// With live status off a newer version's events are not judged: the switched-off sentence shows, and once it is on again
/// the next event that can be read has the status.
#[tokio::test]
async fn a_newer_version_with_live_status_off_reads_off_and_is_not_judged() {
    for (agent, version, note) in NEWER {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        let process = generation(&st);
        switch_off(&st, &[agent]).await;
        for call in [prompt(agent, "s1"), unreadable(agent, "s1")] {
            post(&st, agent, process, call).await;
            let off = limited_by(&st).unwrap();
            assert!(off.starts_with("Live status is off for "), "{agent}: {off}");
        }
        switch_off(&st, &[]).await;
        post(&st, agent, process, prompt(agent, "s1")).await;
        assert_eq!(
            (state_of(&st), limited_by(&st)),
            (Some(LiveState::Working), None),
            "{agent}"
        );
        post(&st, agent, process, unreadable(agent, "s1")).await;
        assert_eq!(limited_by(&st).as_deref(), Some(note));
    }
}

/// Live status switched off on a tab that is marked already: the row says that it is off, whatever the process sends.
/// Switched on again, the process's next event brings its own sentence back, whether it can be read or not, and a
/// process started since has its status.
#[tokio::test]
async fn live_status_switched_off_on_a_marked_tab_reads_off_until_it_is_on_again() {
    for (agent, version, note) in NEWER {
        let mut next = vec![
            prompt(agent, "s1"),
            unreadable(agent, "s1"),
            event(agent, "s1", "SomethingNew", json!({})),
        ];
        if agent != "codex" {
            next.push(("statusline", json!({ "session_id": "s1" })));
        }
        for on_again in next.clone() {
            let case = format!("{agent}, on again at {}", on_again.1);
            let home = tempfile::tempdir().unwrap();
            let st = at(state(home.path(), Some(agent)), agent, version);
            let process = generation(&st);
            for call in [prompt(agent, "s1"), unreadable(agent, "s1")] {
                post(&st, agent, process, call).await;
            }
            assert_eq!(limited_by(&st).as_deref(), Some(note), "{case}");
            switch_off(&st, &[agent]).await;
            let another = [stop(agent, "s1"), start(agent, "s2"), prompt(agent, "s2")];
            for call in next.iter().chain(&another) {
                post(&st, agent, process, call.clone()).await;
                let off = limited_by(&st).unwrap();
                assert!(off.starts_with("Live status is off for "), "{case}: {off}");
            }
            switch_off(&st, &[]).await;
            let (role, mut body) = on_again;
            for key in ["session_id", "conversationId"] {
                if body.get(key).is_some() {
                    body[key] = "s2".into();
                }
            }
            post(&st, agent, process, (role, body)).await;
            assert_eq!(limited_by(&st).as_deref(), Some(note), "{case}");

            switch_off(&st, &[agent]).await;
            post(&st, agent, process, prompt(agent, "s2")).await;
            let (_, new) = st.registry().begin_restart("a", SessionMode::Manual).unwrap();
            st.registry().process_started("a", new);
            switch_off(&st, &[]).await;
            post(&st, agent, new, prompt(agent, "s2")).await;
            assert_eq!(
                (state_of(&st), limited_by(&st)),
                (Some(LiveState::Working), None),
                "{case}"
            );
        }
    }
}

/// The session's id says whose event it is. Another run of the harness below the tab's (its shell tool's `claude -p`)
/// ends its turn and its session without a word on the row; with the ids gone StackADE can't tell the two apart, so the
/// tab is limited and never shows the other run's Done.
#[tokio::test]
async fn an_event_that_doesnt_say_whose_it_is_limits_the_tab_and_shows_no_done() {
    for (agent, version, note) in NEWER {
        let mut ends = vec!["Stop"];
        if agent != "antigravity" {
            ends.push("SessionEnd");
        }
        for name in ends {
            let case = format!("{agent}, {name}");
            let (role, mut below) = stop_readable(agent, "s2");
            below["hook_event_name"] = name.into();
            let home = tempfile::tempdir().unwrap();
            let st = at(state(home.path(), Some(agent)), agent, version);
            let process = generation(&st);
            post(&st, agent, process, prompt(agent, "s1")).await;
            post(&st, agent, process, (role, below.clone())).await;
            settle().await;
            assert_eq!(state_of(&st), Some(LiveState::Working), "{case}");

            let id = if agent == "antigravity" {
                "/conversationId"
            } else {
                "/session_id"
            };
            post(&st, agent, process, (role, without(below, id))).await;
            settle().await;
            assert_eq!(limited_by(&st).as_deref(), Some(note), "{case}");
            assert_eq!(row(&st).turns.finished, 0, "{case}");
        }
    }
}

/// Antigravity's id is read by either of its names, as its status line has the second.
#[tokio::test]
async fn an_antigravity_event_that_names_its_session_as_the_status_line_does_can_be_read() {
    let home = tempfile::tempdir().unwrap();
    let st = at(state(home.path(), Some("antigravity")), "antigravity", "1.7.0");
    let (role, body) = recorded("antigravity", "hooks/1.6.4/PreInvocation");
    let mut body = without(body, "/conversationId");
    body["session_id"] = "s1".into();
    post(&st, "antigravity", generation(&st), (role, body)).await;
    assert_eq!((state_of(&st), limited_by(&st)), (Some(LiveState::Working), None));
}

/// Antigravity's `Stop` may leave `error` out where nothing failed: that is a good stop.
#[tokio::test]
async fn an_antigravity_stop_without_an_error_reads_done() {
    let home = tempfile::tempdir().unwrap();
    let st = at(state(home.path(), Some("antigravity")), "antigravity", "1.7.0");
    let (role, body) = recorded("antigravity", "hooks/1.6.4/Stop");
    post(&st, "antigravity", generation(&st), prompt("antigravity", "s1")).await;
    let stop = (role, without(body, "/error"));
    post(&st, "antigravity", generation(&st), stop).await;
    assert_eq!((state_of(&st), limited_by(&st)), (Some(LiveState::Done), None));
}

/// The harness started again in the tab is judged by its own events, and an unreadable one of the process it replaced,
/// which comes late, says nothing of it (#423).
#[tokio::test]
async fn a_newer_harness_started_again_is_judged_afresh() {
    for (agent, version, note) in NEWER {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), Some(agent)), agent, version);
        let old = generation(&st);
        post(&st, agent, old, prompt(agent, "s1")).await;
        post(&st, agent, old, unreadable(agent, "s1")).await;
        assert_eq!(limited_by(&st).as_deref(), Some(note));
        let (_, new) = st.registry().begin_restart("a", SessionMode::Manual).unwrap();
        st.registry().process_started("a", new);
        post(&st, agent, old, unreadable(agent, "s1")).await;
        post(&st, agent, new, prompt(agent, "s1")).await;
        post(&st, agent, old, unreadable(agent, "s1")).await;
        assert_eq!(
            (state_of(&st), limited_by(&st)),
            (Some(LiveState::Working), None),
            "{agent}"
        );
    }
}

/// In a shell, where one process id covers them all, the late word of a harness that was quit says nothing of the one
/// started after it. The registry is told of each call before the call is judged, and one that starts a turn tells it that
/// the old harness runs again: such an event needs its session's id alone, so with it it can't put the sentence on the
/// new one.
#[tokio::test]
async fn the_late_events_of_a_harness_that_was_quit_dont_limit_the_next_one() {
    let nobody = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    for (agent, version, _) in NEWER {
        for late in [
            unreadable(agent, "s1"),
            event(agent, "s1", "Stop", json!({})),
            prompt(agent, "s1"),
        ] {
            // They come before the next one said anything, once it has started, in its turn and after it.
            let next = [start(agent, "s2"), prompt(agent, "s2"), stop_readable(agent, "s2")];
            for said in 0..=next.len() {
                let case = format!("{agent}, {} after {said} of the next one's", late.1);
                let home = tempfile::tempdir().unwrap();
                let st = at(state(home.path(), None), agent, version);
                let shell = generation(&st);
                st.registry().mark("a", Mark::Executed, &nobody);
                for call in [start(agent, "s1"), prompt(agent, "s1"), stop_readable(agent, "s1")] {
                    post(&st, agent, shell, call).await;
                }
                st.registry().mark("a", Mark::Finished(Some(0)), &nobody);
                st.registry().mark("a", Mark::Executed, &nobody);
                for call in next[..said].iter().chain([&late]) {
                    post(&st, agent, shell, call.clone()).await;
                }
                assert_eq!(limited_by(&st), None, "{case}");
                for call in next[said..].iter().take(2) {
                    post(&st, agent, shell, call.clone()).await;
                }
                assert_eq!(limited_by(&st), None, "{case}, then its own");
            }
        }
    }
}

/// `stop`, with the fields a newer version's needs.
fn stop_readable(agent: &str, session: &str) -> (&'static str, Value) {
    let (role, mut body) = stop(agent, session);
    body["background_tasks"] = json!([]);
    body["terminationReason"] = "NO_TOOL_CALL".into();
    (role, body)
}

/// Where StackADE sees neither the prompt nor the harness, a new conversation takes the sentence off, since it may be
/// another process's. Its next event that can't be read puts it back.
#[tokio::test]
async fn a_sentence_a_new_conversation_took_off_comes_back_with_its_next_unreadable_event() {
    let nobody = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    for (agent, version, note) in NEWER {
        let home = tempfile::tempdir().unwrap();
        let st = at(state(home.path(), None), agent, version);
        let shell = generation(&st);
        st.registry().mark("a", Mark::Executed, &nobody);
        for call in [start(agent, "s1"), prompt(agent, "s1"), unreadable(agent, "s1")] {
            post(&st, agent, shell, call).await;
        }
        assert_eq!(limited_by(&st).as_deref(), Some(note));
        post(&st, agent, shell, stop_readable(agent, "s1")).await;
        assert_eq!(limited_by(&st).as_deref(), Some(note));
        post(&st, agent, shell, start(agent, "s2")).await;
        assert_eq!(limited_by(&st), None, "{agent}");
        post(&st, agent, shell, prompt(agent, "s2")).await;
        assert_eq!(state_of(&st), Some(LiveState::Working), "{agent}");
        post(&st, agent, shell, unreadable(agent, "s2")).await;
        assert_eq!(limited_by(&st).as_deref(), Some(note), "{agent}");
    }
}

/// The mark while the harness asks for a permission: the question still waits in the terminal, though the row has no
/// status to say so, and the answer of a held request changes nothing on the row.
#[tokio::test]
async fn a_question_still_waits_in_a_marked_row_and_an_answer_leaves_the_row_alone() {
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path(), Some("claude"));
    let process = generation(&st);
    post(&st, "claude", process, prompt("claude", "s1")).await;
    let request = |method: &str, path: &str, body: Value| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-stackade-role", "permission")
            .header("x-stackade-agent", "claude")
            .header("x-stackade-tab", "a")
            .header("x-stackade-generation", process.to_string())
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let asks = json!({
        "hook_event_name": "PermissionRequest", "session_id": "s1",
        "tool_name": "Bash", "tool_input": { "command": "ls" },
    });
    let passed = router(st.clone())
        .oneshot(request("POST", "/v1/hook", asks.clone()))
        .await
        .unwrap();
    assert_eq!(passed.status(), StatusCode::NO_CONTENT);
    assert_eq!(row(&st).live.map(|l| l.state), Some(LiveState::NeedsPermission));
    let (_held, answer) = st.holds().open(Some("a".into()), "claude".into(), asks);

    assert!(st.registry().set_unreadable(reporter("claude", "s1", process), NOTE));
    let marked = row(&st);
    assert_eq!(
        (marked.live.as_ref(), marked.status_note.as_deref()),
        (None, Some(NOTE))
    );
    assert!(st.registry().awaits_answer("a"), "the question still waits");
    let pending = st.holds().pending();
    assert_eq!(pending.len(), 1, "still held");
    let path = format!("/v1/permissions/{}/decision", pending[0].rid);
    let answered = router(st.clone())
        .oneshot(request("POST", &path, json!({ "behavior": "allow" })))
        .await
        .unwrap();
    assert_eq!(answered.status(), StatusCode::NO_CONTENT);
    assert!(matches!(
        answer.await.unwrap(),
        stackade_core::hooks::holds::Outcome::Decided(_)
    ));
    assert_eq!(row(&st), marked);
}

/// A harness typed into a shell: the mark goes with it at the shell's prompt, and the next one is judged by its own
/// events, whichever session the old one's late word names.
#[tokio::test]
async fn a_harness_started_afresh_in_a_shell_starts_unmarked() {
    let nobody = UiView {
        window_focused: false,
        visible_tabs: Vec::new(),
        main_tab: None,
        selected_tab: None,
    };
    for agent in AGENTS {
        let home = tempfile::tempdir().unwrap();
        let st = state(home.path(), None);
        st.registry().mark("a", Mark::Executed, &nobody);
        let process = marked(&st, agent).await;
        st.registry().mark("a", Mark::Finished(Some(0)), &nobody);
        assert_eq!(row(&st).status_note, None, "{agent}");
        st.registry().mark("a", Mark::Executed, &nobody);
        post(&st, agent, process, start(agent, "s2")).await;
        post(&st, agent, process, prompt(agent, "s2")).await;
        assert!(
            !st.registry().set_unreadable(reporter(agent, "s1", process), NOTE),
            "{agent}"
        );
        let row = row(&st);
        assert_eq!(row.live.map(|l| l.state), Some(LiveState::Working), "{agent}");
        assert_eq!(row.status_note, None, "{agent}");
    }
}
