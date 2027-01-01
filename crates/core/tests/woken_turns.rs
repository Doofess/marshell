//! Whether a Done on a tab's row is the end of a turn the person started, or one that background work brought (#813): the
//! turns recorded from Claude Code 2.1.358 on 2027-01-01, through the local API. Antigravity's are in `joined_status.rs`,
//! where its reports are played too.

mod common;

use axum::body::Body;
use axum::http::{Request, header};
use serde_json::{Value, json};
use stackade_core::registry::Relaunch;
use stackade_core::server::{AppState, router};
use stackade_protocol::api::{LiveState, LiveStatus, ShellFamily};
use std::time::Duration;
use tower::ServiceExt;

const PORT: u16 = 5576;
/// How long a Done is held here, and how long the wait for a subagent that has ended goes on.
const SETTLE: Duration = Duration::from_millis(10);
const SUBAGENT_WAIT: Duration = Duration::from_millis(150);

/// A tab launched as Claude Code. It has no process.
struct Tab {
    st: AppState,
    app: axum::Router,
}

impl Tab {
    fn open() -> Self {
        let home = tempfile::tempdir().unwrap().keep();
        let shell = common::family_profile("shell", vec!["none".into()], ShellFamily::Posix);
        let st = AppState::new("test-token".into(), PORT, vec![], home.clone(), vec![shell])
            .with_claude_version(Some("2.1.358".into()))
            .with_claude_compact_paths(home.join("user"), Vec::new())
            .with_done_settle(SETTLE)
            .with_subagent_wait(SUBAGENT_WAIT);
        let claude = Relaunch {
            elevated: false,
            profile_id: "shell".into(),
            agent: Some("claude".into()),
            cwd: "C:/work".into(),
            mode: None,
            name: "A".into(),
            preset: None,
        };
        let generation = st.registry().reserve("a", claude);
        st.registry().process_started("a", generation);
        let app = router(st.clone());
        Self { st, app }
    }

    async fn sends(&self, body: &Value) {
        let role = match body["hook_event_name"].as_str() {
            Some("PermissionRequest") => "permission",
            _ => "event",
        };
        let req = Request::builder()
            .method("POST")
            .uri("/v1/hook")
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::AUTHORIZATION, "Bearer test-token")
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-stackade-role", role)
            .header("x-stackade-agent", "claude")
            .header("x-stackade-tab", "a")
            .header("x-stackade-version", "0.0.0")
            .body(Body::from(body.to_string()))
            .unwrap();
        let status = self.app.clone().oneshot(req).await.unwrap().status();
        assert!(status.is_success(), "{status}: {body}");
    }

    /// Sends `bodies`, and says for each main `Stop` whether the Done it gave is woken; None where it gave no Done.
    async fn ends(&self, bodies: &[Value]) -> Vec<Option<bool>> {
        let mut ends = Vec::new();
        for body in bodies {
            self.sends(body).await;
            if body["hook_event_name"] == "Stop" {
                // Its timer comes first.
                tokio::time::sleep(SETTLE * 3).await;
                let live = self.live();
                ends.push((live.state == LiveState::Done).then_some(live.woken));
            }
        }
        ends
    }

    fn live(&self) -> LiveStatus {
        self.st.registry().row("a").unwrap().live.expect("a live status")
    }
}

fn read(path: &str) -> String {
    let file = format!("{}/tests/fixtures/claude/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&file).expect(&file)
}

/// The body recorded as `name`, as one of turn `turn`.
fn recorded(name: &str, turn: u8) -> Value {
    let mut body: Value = serde_json::from_str(&read(&format!("2.1.358/{name}.json"))).unwrap();
    body["prompt_id"] = json!(format!("00000000-0000-4000-8000-{turn:012}"));
    body
}

/// The bodies recorded one after the other as `name`, with the turns they had.
fn sequence(name: &str) -> Vec<Value> {
    let text = read(&format!("turns/2.1.358/{name}.jsonl"));
    text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// A recorded message, and the `Stop` of its turn with nothing left at work.
fn typed(turn: u8) -> [Value; 2] {
    [
        recorded("UserPromptSubmit-typed", turn),
        recorded("Stop-woken-last", turn),
    ]
}

/// A turn that the recorded event `name` started, and its `Stop` with nothing left at work.
fn woken_by(name: &str, turn: u8) -> [Value; 2] {
    [
        recorded(&format!("UserPromptSubmit-{name}"), turn),
        recorded("Stop-woken-last", turn),
    ]
}

/// What is asked of a subagent in the background: the turn ends while it works.
fn hands_over(turn: u8) -> [Value; 2] {
    [
        recorded("UserPromptSubmit-typed", turn),
        recorded("Stop-typed-subagent-runs", turn),
    ]
}

const PERSONS: Option<bool> = Some(false);
const WOKEN: Option<bool> = Some(true);

async fn check(case: &str, bodies: &[Value], ends: &[Option<bool>]) {
    assert_eq!(Tab::open().ends(bodies).await, ends, "{case}");
}

/// The turns a message started, and those a notification of background work did.
#[tokio::test]
async fn a_done_is_woken_where_a_notification_started_its_turn() {
    check("typed, no subagent", &typed(2), &[PERSONS]).await;
    let [asked, ends] = typed(2);
    let subagent = recorded("SubagentStop-panel", 2);
    let start = with(subagent.clone(), "hook_event_name", json!("SubagentStart"));
    let in_front = [asked, start, subagent, ends];
    check("typed, a subagent in the foreground", &in_front, &[PERSONS]).await;
    let shell = [typed(2), woken_by("woken-shell", 3)].concat();
    check("a background command ends", &shell, &[PERSONS, WOKEN]).await;
    let monitor = [
        typed(4),
        woken_by("woken-monitor-event", 5),
        woken_by("woken-monitor-end", 6),
    ];
    check("a Monitor", &monitor.concat(), &[PERSONS, WOKEN, WOKEN]).await;
    check(
        "a notification inside a typed turn",
        &sequence("notification-into-typed-turn"),
        &[PERSONS],
    )
    .await;
    check(
        "two notifications share a turn",
        &sequence("two-notifications-one-turn"),
        &[WOKEN],
    )
    .await;
    let both = [woken_by("woken-shell", 3), typed(4), woken_by("woken-shell", 5)];
    check("both waited", &both.concat(), &[WOKEN, PERSONS, WOKEN]).await;
    let next = [typed(2), woken_by("woken-shell", 3), typed(4)].concat();
    check("the next message", &next, &[PERSONS, WOKEN, PERSONS]).await;
}

/// `body` with `key` set to `value`.
fn with(mut body: Value, key: &str, value: Value) -> Value {
    body[key] = value;
    body
}

/// `body` without `key`.
fn without(mut body: Value, key: &str) -> Value {
    body.as_object_mut().unwrap().remove(key).expect(key);
    body
}

/// A prompt Claude Code scheduled starts its turn with the words it was given, like a message: the last `Stop` had them,
/// and when they were due.
#[tokio::test]
async fn a_done_is_woken_where_a_scheduled_prompt_that_was_due_started_its_turn() {
    let asked = recorded("UserPromptSubmit-typed", 2);
    let one_shot = recorded("Stop-one-shot-scheduled", 2);
    let once = [vec![asked.clone(), one_shot.clone()], woken_by("scheduled", 3).to_vec()].concat();
    check("a one-shot", &once, &[PERSONS, WOKEN]).await;
    let again = [
        vec![recorded("Stop-one-shot-scheduled", 3)],
        woken_by("scheduled", 4).to_vec(),
    ]
    .concat();
    let recurring = [&once[..3], &again].concat();
    check("one that comes again", &recurring, &[PERSONS, WOKEN, WOKEN]).await;
    let wakeup = [
        vec![asked.clone(), recorded("Stop-loop-scheduled", 2)],
        woken_by("loop-wakeup", 3).to_vec(),
    ];
    check("a /loop", &wakeup.concat(), &[PERSONS, WOKEN]).await;

    let crons = |change: &dyn Fn(&mut Value)| {
        let mut stop = one_shot.clone();
        change(&mut stop["session_crons"][0]);
        [vec![asked.clone(), stop], woken_by("scheduled", 3).to_vec()].concat()
    };
    let later = crons(&|cron| cron["next_fire_at"] = json!(32_503_680_000_000_u64));
    check(
        "the same words, typed before they were due",
        &later,
        &[PERSONS, PERSONS],
    )
    .await;
    let other = crons(&|cron| cron["prompt"] = json!("reply only tock"));
    check("other words", &other, &[PERSONS, PERSONS]).await;
    let no_time = crons(&|cron| cron["next_fire_at"] = Value::Null);
    check("no time", &no_time, &[PERSONS, PERSONS]).await;
    let none = [
        vec![asked, without(one_shot, "session_crons")],
        woken_by("scheduled", 3).to_vec(),
    ];
    check("no list", &none.concat(), &[PERSONS, PERSONS]).await;
    let typed_into = [&once[..3], &typed(3)].concat();
    check("a message typed into it", &typed_into, &[PERSONS, PERSONS]).await;
}

/// The turns a background subagent brings: each `Stop` while one runs gives no Done, and the last one's is woken.
#[tokio::test]
async fn a_done_after_a_wait_for_subagents_is_woken_unless_a_message_came_since() {
    let chain = |first: [Value; 2]| {
        let second = [
            recorded("UserPromptSubmit-woken-subagent", 3),
            recorded("Stop-woken-subagent-runs", 3),
        ];
        [first, second, woken_by("woken-subagent", 4)].concat()
    };
    check(
        "one subagent",
        &[hands_over(2), woken_by("woken-subagent", 3)].concat(),
        &[None, WOKEN],
    )
    .await;
    check("one at a time", &chain(hands_over(2)), &[None, None, WOKEN]).await;
    check("the first brought its Done", &chain(typed(2)), &[PERSONS, None, WOKEN]).await;

    // A turn with no prompt's event, which no recording has after a wait.
    let silent = recorded("Stop-woken-last", 9);
    check(
        "a turn nothing started",
        &[hands_over(2).to_vec(), vec![silent.clone()]].concat(),
        &[None, WOKEN],
    )
    .await;
    let gave = [hands_over(2), woken_by("woken-subagent", 3)].concat();
    check(
        "one after that Done",
        &[gave, vec![silent.clone()]].concat(),
        &[None, WOKEN, PERSONS],
    )
    .await;
    let message = [hands_over(2), typed(3)].concat();
    check("a message since", &message, &[None, PERSONS]).await;
    // It waited behind the turn that then handed over, and runs as a turn of its own, whose tool says so or only its end.
    let queued = [
        vec![
            recorded("UserPromptSubmit-woken-subagent", 3),
            recorded("UserPromptSubmit-typed", 3),
        ],
        vec![recorded("Stop-woken-subagent-runs", 3)],
    ]
    .concat();
    check(
        "a message behind it",
        &[queued.clone(), vec![silent.clone()]].concat(),
        &[None, PERSONS],
    )
    .await;
    let call = json!({
        "hook_event_name": "PreToolUse", "session_id": silent["session_id"], "prompt_id": silent["prompt_id"],
        "tool_name": "Read", "tool_input": {},
    });
    let notified = vec![call, recorded("UserPromptSubmit-woken-shell", 9), silent.clone()];
    let tools = [queued, notified.clone()].concat();
    check("a notification inside that one", &tools, &[None, PERSONS]).await;
    check(
        "and with no wait before",
        &[typed(2).to_vec(), notified].concat(),
        &[PERSONS, PERSONS],
    )
    .await;

    // Another session's turns have nothing of this one's.
    let start =
        |source: &str| json!({"hook_event_name": "SessionStart", "session_id": silent["session_id"], "source": source});
    let after = |source| [hands_over(2).to_vec(), vec![start(source), silent.clone()]].concat();
    check("after /clear", &after("clear"), &[None, PERSONS]).await;
    check("after a compaction", &after("compact"), &[None, WOKEN]).await;
}

/// StackADE's own end of that wait, where the last subagent ended and Claude Code went no further.
#[tokio::test]
async fn the_done_of_a_subagent_that_ended_without_a_word_is_woken() {
    let tab = Tab::open();
    let ends = tab.ends(&hands_over(2)).await;
    assert_eq!(ends, [None]);
    let task = recorded("Stop-typed-subagent-runs", 2)["background_tasks"][0].clone();
    tab.sends(&json!({
        "hook_event_name": "SubagentStop", "session_id": "00000000-0000-4000-8000-000000000001", "agent_id": task["id"],
    }))
    .await;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while tab.live().state != LiveState::Done && std::time::Instant::now() < deadline {
        tokio::time::sleep(SETTLE).await;
    }
    let live = tab.live();
    assert_eq!((live.state, live.woken), (LiveState::Done, true));
    // What comes a minute after each end keeps it, and the next turn has none.
    tab.sends(
        &json!({"hook_event_name": "Notification", "session_id": "00000000-0000-4000-8000-000000000001",
        "notification_type": "idle_prompt"}),
    )
    .await;
    assert!(tab.live().woken);
    tab.sends(&recorded("UserPromptSubmit-typed", 5)).await;
    assert!(!tab.live().woken);
}

/// A message typed while a woken turn runs is one the person waits for.
#[tokio::test]
async fn a_message_typed_into_a_woken_turn_makes_its_done_the_persons() {
    check("into the turn", &sequence("typed-into-woken-turn"), &[PERSONS]).await;
    // No tool ran to take it in, so it ran next, with an id of its own and no event.
    check(
        "behind the turn",
        &sequence("typed-behind-woken-turn"),
        &[PERSONS, PERSONS],
    )
    .await;
    let esc = [
        recorded("UserPromptSubmit-woken-shell", 3),
        recorded("UserPromptSubmit-typed", 3),
        recorded("Interrupt-woken", 3),
        recorded("Stop-woken-last", 4),
    ];
    check("Esc while it waited", &esc, &[PERSONS]).await;
}

/// What gives no Done is as it was, and what can't be told is the person's.
#[tokio::test]
async fn a_done_whose_turn_isnt_known_is_the_persons() {
    let notified = recorded("UserPromptSubmit-woken-shell", 3);
    let stop = recorded("Stop-woken-last", 3);
    let check_both = async |case: &str, prompt: Value, stop: Value| check(case, &[prompt, stop], &[PERSONS]).await;
    check_both(
        "no id",
        without(notified.clone(), "prompt_id"),
        without(stop.clone(), "prompt_id"),
    )
    .await;
    check_both(
        "no id on the Stop",
        notified.clone(),
        without(stop.clone(), "prompt_id"),
    )
    .await;
    check_both("no prompt", without(notified.clone(), "prompt"), stop.clone()).await;
    check_both(
        "a prompt that is no text",
        with(notified.clone(), "prompt", json!([1])),
        stop.clone(),
    )
    .await;
    let inside = json!("see <task-notification>");
    check_both(
        "the tag further in",
        with(notified.clone(), "prompt", inside),
        stop.clone(),
    )
    .await;
    // A subagent's event of the same session says nothing of the main turn.
    let subagents = with(notified.clone(), "agent_id", json!("a1"));
    check_both("a subagent's", subagents, stop.clone()).await;

    let tab = Tab::open();
    tab.sends(&notified).await;
    tab.sends(&recorded("Interrupt-woken", 3)).await;
    assert_ne!(tab.live().state, LiveState::Done, "Esc in a woken turn");
    let tab = Tab::open();
    tab.sends(&notified).await;
    tab.sends(&json!({
        "hook_event_name": "StopFailure", "session_id": stop["session_id"], "prompt_id": stop["prompt_id"],
        "error": "rate_limit",
    }))
    .await;
    let live = tab.live();
    assert_eq!((live.state, live.woken), (LiveState::Error, false), "an API error");
}
