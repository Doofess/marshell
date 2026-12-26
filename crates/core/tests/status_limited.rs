//! #687: a harness process whose events Marshell can't read stays on Status Limited until another process of a harness
//! takes its place. Through the hook route, as its later events come in, for each supported harness.

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use marshell_core::pty::Mark;
use marshell_core::registry::{Relaunch, Reporter};
use marshell_core::server::{AppState, router};
use marshell_protocol::api::{Activity, LiveState, Profile, SessionInfo, SessionMode, ShellFamily, UiView};
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

const TOKEN: &str = "test-token";
const PORT: u16 = 5555;
const AGENTS: [&str; 3] = ["claude", "codex", "antigravity"];
const NOTE: &str = "This version sends events Marshell can't read";

/// A state with the open tab "a" in `C:/work`, launched as `launched` or a shell tab, with no process behind it. Each
/// harness's version is a recorded one, so its events drive the row.
fn state(home: &std::path::Path, launched: Option<&str>) -> AppState {
    let profile = Profile {
        id: "test".into(),
        name: "Test".into(),
        command: vec!["no-shell-marshell-test".into()],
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
        .header("x-marshell-role", role)
        .header("x-marshell-agent", agent)
        .header("x-marshell-tab", "a")
        .header("x-marshell-version", "0.0.0")
        .header("x-marshell-generation", generation.to_string())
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

/// The row falls back to what it shows for a version Marshell doesn't know: Working and Idle from its output, in the same
/// words but for the sentence.
#[tokio::test]
async fn a_marked_row_shows_what_an_unknown_versions_row_shows() {
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path(), Some("codex"));
    let process = marked(&st, "codex").await;
    let other = tempfile::tempdir().unwrap();
    let unknown = state(other.path(), Some("codex")).with_codex_version(Some("0.999.0".into()));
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
        assert_eq!(marked, expected);
    }
}

/// What goes on for a version Marshell doesn't know goes on: the tab follows the conversation in front and its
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

/// The mark in the middle of a held approval request: the request stays held, its answer still reaches the harness, and
/// neither changes the row.
#[tokio::test]
async fn a_held_request_stays_answerable_and_leaves_a_marked_row_alone() {
    let home = tempfile::tempdir().unwrap();
    let st = state(home.path(), Some("claude")).with_permission_hold(Duration::from_secs(30));
    let process = generation(&st);
    post(&st, "claude", process, prompt("claude", "s1")).await;
    let request = |method: &str, path: &str, body: Value| {
        Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-marshell-role", "permission")
            .header("x-marshell-agent", "claude")
            .header("x-marshell-tab", "a")
            .header("x-marshell-generation", process.to_string())
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let asks = json!({
        "hook_event_name": "PermissionRequest", "session_id": "s1",
        "tool_name": "Bash", "tool_input": { "command": "ls" },
    });
    let hook = tokio::spawn(router(st.clone()).oneshot(request("POST", "/v1/hook", asks)));
    let asked = std::time::Instant::now();
    while st.holds().pending().is_empty() {
        assert!(asked.elapsed() < Duration::from_secs(10), "never held");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(row(&st).live.map(|l| l.state), Some(LiveState::NeedsPermission));

    assert!(st.registry().set_unreadable(reporter("claude", "s1", process), NOTE));
    let marked = row(&st);
    assert_eq!(
        (marked.live.as_ref(), marked.status_note.as_deref()),
        (None, Some(NOTE))
    );
    let pending = st.holds().pending();
    assert_eq!(pending.len(), 1, "still held");
    let path = format!("/v1/permissions/{}/decision", pending[0].rid);
    let answered = router(st.clone())
        .oneshot(request("POST", &path, json!({ "behavior": "allow" })))
        .await
        .unwrap();
    assert_eq!(answered.status(), StatusCode::NO_CONTENT);
    assert_eq!(hook.await.unwrap().unwrap().status(), StatusCode::OK);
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
