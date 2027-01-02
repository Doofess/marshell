//! Whether a Done on a tab's row is the end of a turn the person started, or one that background work brought (#813): the
//! turns recorded from Claude Code 2.1.358 on 2027-01-01, through the local API. Antigravity's are in `joined_status.rs`,
//! where its reports are played too.

mod common;

use axum::body::Body;
use axum::http::{Request, header};
use serde_json::{Value, json};
use stackade_core::pty::{ReportedState, StatusReport};
use stackade_core::registry::{Relaunch, Reporter};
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
        Self::holding(SETTLE)
    }

    /// Where a Done is held for `hold`.
    fn holding(hold: Duration) -> Self {
        let home = tempfile::tempdir().unwrap().keep();
        let shell = common::family_profile("shell", vec!["none".into()], ShellFamily::Posix);
        let st = AppState::new("test-token".into(), PORT, vec![], home.clone(), vec![shell])
            .with_claude_version(Some("2.1.358".into()))
            .with_claude_compact_paths(home.join("user"), Vec::new())
            .with_done_settle(hold)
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

    /// Claude Code's own report of its status.
    fn reports(&self, state: ReportedState) {
        let registry = self.st.registry();
        let generation = registry.row("a").unwrap().generation.unwrap();
        let report = StatusReport {
            state,
            kind: None,
            id: None,
            app: Some("claude-code".into()),
        };
        registry.status_reported("a", generation, report);
    }

    /// Its status once it is Done, or after ten seconds.
    async fn done(&self) -> LiveStatus {
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while self.live().state != LiveState::Done && std::time::Instant::now() < deadline {
            tokio::time::sleep(SETTLE).await;
        }
        self.live()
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
    // What the `Stop` of its turn lists: one that comes again has its next time.
    let then_lists = |due: u64| {
        let mut stop = recorded("Stop-one-shot-scheduled", 3);
        stop["session_crons"][0]["next_fire_at"] = json!(due);
        [&once[..3], &[stop], &woken_by("scheduled", 4)].concat()
    };
    let due = one_shot["session_crons"][0]["next_fire_at"].as_u64().unwrap();
    let recurring = then_lists(due + 60_000);
    check("one that comes again", &recurring, &[PERSONS, WOKEN, WOKEN]).await;
    check("one that fired", &then_lists(due), &[PERSONS, WOKEN, PERSONS]).await;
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
        vec![asked, without(one_shot.clone(), "session_crons")],
        woken_by("scheduled", 3).to_vec(),
    ];
    check("no list", &none.concat(), &[PERSONS, PERSONS]).await;
    let typed_into = [&once[..3], &typed(3)].concat();
    check("a message typed into it", &typed_into, &[PERSONS, PERSONS]).await;

    // It fires once. The same words later are a message, also where its turn had no `Stop` to list what is left.
    let failed = json!({
        "hook_event_name": "StopFailure", "session_id": one_shot["session_id"], "prompt_id": once[2]["prompt_id"],
        "error": "rate_limit",
    });
    for cut_short in [recorded("Interrupt-woken", 3), failed] {
        let why = format!("typed after {}", cut_short["hook_event_name"]);
        let typed_again = [&once[..3], &[cut_short], &woken_by("scheduled", 4)].concat();
        check(&why, &typed_again, &[PERSONS, PERSONS]).await;
    }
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
    let live = tab.done().await;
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

/// That end comes a while after the wait it is of began to end, and the time of one that went on ends no later one.
#[tokio::test(start_paused = true)]
async fn the_time_of_a_wait_that_is_over_ends_no_later_one() {
    let tab = Tab::open();
    let waits = hands_over(2);
    let [wakes, again] = [
        recorded("UserPromptSubmit-woken-subagent", 3),
        recorded("Stop-woken-subagent-runs", 3),
    ];
    for body in [&waits[0], &waits[1], &subagent_ends(&waits[1])] {
        tab.sends(body).await;
    }
    tokio::time::sleep(SUBAGENT_WAIT * 2 / 3).await;
    for body in [&wakes, &again, &subagent_ends(&again)] {
        tab.sends(body).await;
    }
    tokio::time::sleep(SUBAGENT_WAIT * 2 / 3).await;
    assert_eq!(tab.live().state, LiveState::Working, "the first one's time");
    tokio::time::sleep(SUBAGENT_WAIT / 2).await;
    assert_eq!(tab.live().state, LiveState::Done, "its own");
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

/// A subagent's end that Claude Code says nothing after: StackADE ends the wait itself.
fn subagent_ends(stop: &Value) -> Value {
    json!({
        "hook_event_name": "SubagentStop", "session_id": stop["session_id"],
        "agent_id": stop["background_tasks"][0]["id"],
    })
}

/// What a woken turn asked and the person answered: they wait for what comes next. The turn keeps the id that background work
/// gave it.
#[tokio::test]
async fn an_answer_in_a_woken_turn_makes_its_done_the_persons() {
    for name in ["PostToolUse-woken-question", "PostToolUse-plan"] {
        let answered = recorded(name, 3);
        let other_tool = with(answered.clone(), "tool_name", json!("Bash"));
        let subagents = with(answered.clone(), "agent_id", json!("a1"));
        for (case, event, done) in [
            ("answered", &answered, PERSONS),
            ("another tool", &other_tool, WOKEN),
            ("a subagent's", &subagents, WOKEN),
        ] {
            let [start, stop] = woken_by("woken-subagent", 3);
            let turn = [start, event.clone(), stop];
            let next = woken_by("woken-shell", 4);
            let turns = [&hands_over(2)[..], &turn, &next].concat();
            check(&format!("{name}, {case}"), &turns, &[None, done, WOKEN]).await;
        }
        // Nothing but the wait before it said whose turn it was.
        let unknown = [recorded(name, 9), recorded("Stop-woken-last", 9)];
        let turns = [&hands_over(2)[..], &unknown].concat();
        check(&format!("{name}, no prompt"), &turns, &[None, PERSONS]).await;
    }
}

/// What ends the wait for a subagent without a `Stop` leaves nothing of it: a turn that nothing is known of, a line run with
/// `!`, is the person's. A notification still marks its own.
#[tokio::test]
async fn a_wait_that_ended_with_no_stop_marks_no_later_done() {
    let mut failed = recorded("Interrupt-woken", 3);
    failed["hook_event_name"] = json!("StopFailure");
    failed["error"] = json!("rate_limit");
    let waits = hands_over(2);
    let wakes = recorded("UserPromptSubmit-woken-subagent", 3);
    let silent = recorded("Stop-woken-last", 9);
    for (case, ends) in [
        ("Esc", vec![wakes.clone(), recorded("Interrupt-woken", 3)]),
        ("an API error", vec![wakes, failed]),
        ("StackADE's own end", vec![subagent_ends(&waits[1])]),
    ] {
        for (next, done) in [
            (vec![silent.clone()], PERSONS),
            (woken_by("woken-shell", 4).to_vec(), WOKEN),
        ] {
            let tab = Tab::open();
            tab.ends(&waits).await;
            tab.ends(&ends).await;
            if case == "StackADE's own end" {
                let live = tab.done().await;
                assert_eq!((live.state, live.woken), (LiveState::Done, true), "{case}");
            }
            assert_eq!(tab.ends(&next).await, [done], "{case}");
        }
    }
}

/// The app installs no `Interrupt` hook for Claude Code: an Esc is its report `idle` alone. One in a turn leaves nothing of
/// the wait before it, and one while the row waits for the subagent cut no turn short, so the Done to come stays its.
#[tokio::test]
async fn an_esc_that_only_a_report_tells_of_leaves_nothing_of_the_wait_before_it() {
    let wakes = recorded("UserPromptSubmit-woken-subagent", 3);
    let silent = recorded("Stop-woken-last", 9);
    for (case, turn, next, done) in [
        ("in the woken turn", vec![wakes.clone()], vec![silent.clone()], PERSONS),
        (
            "and a notification after it",
            vec![wakes],
            woken_by("woken-shell", 4).to_vec(),
            WOKEN,
        ),
        ("while it waits", vec![], vec![silent], WOKEN),
    ] {
        let tab = Tab::open();
        tab.reports(ReportedState::Working);
        assert_eq!(tab.ends(&hands_over(2)).await, [None], "{case}");
        tab.ends(&turn).await;
        tab.reports(ReportedState::Idle);
        let cut = tab.live().state == LiveState::Idle;
        assert_eq!(cut, !turn.is_empty(), "{case}");
        tab.reports(ReportedState::Working);
        assert_eq!(tab.ends(&next).await, [done], "{case}");
    }
}

/// Claude Code lists a long scheduled prompt by its first 1000 characters and how many more it had, and sends the whole of
/// it.
#[tokio::test]
async fn a_scheduled_prompt_that_its_list_cut_short_is_known_by_its_beginning_and_its_length() {
    let beginning = "é".repeat(1000);
    let whole = format!("{beginning}{}", "and so on ".repeat(5));
    let cut = format!("{beginning}… [+50 chars]");
    let (short, as_long) = ("… [+15 chars]".to_string(), "reply only tick".to_string());
    let sends = |listed: &str, sent: &str| {
        let mut stop = recorded("Stop-one-shot-scheduled", 2);
        stop["session_crons"][0]["prompt"] = json!(listed);
        let [start, end] = woken_by("scheduled", 3);
        let start = with(start, "prompt", json!(sent));
        vec![recorded("UserPromptSubmit-typed", 2), stop, start, end]
    };
    for (case, listed, sent, done) in [
        ("the whole of it", &cut, &whole, WOKEN),
        ("longer", &cut, &format!("{whole}."), PERSONS),
        ("only its beginning", &cut, &beginning, PERSONS),
        ("another beginning", &cut, &whole.replacen('é', "e", 1), PERSONS),
        ("one that ends like a cut one", &cut, &cut, WOKEN),
        ("no number", &format!("{beginning}… [+ chars]"), &whole, PERSONS),
        ("a whole one that ends like that", &short, &as_long, PERSONS),
    ] {
        check(case, &sends(listed, sent), &[PERSONS, done]).await;
    }
}

/// A one-shot due on a full or a half hour may be sent up to 90 seconds early, as Claude Code's docs say; no other prompt is.
#[test]
fn a_one_shot_due_on_a_full_or_half_hour_may_come_early() {
    const MIN: u64 = 60_000;
    /// A full hour, in each time zone but those a quarter of an hour off.
    const HOUR: u64 = 1_798_837_200_000;
    let [_, stop] = typed(2);
    let words = "reply only tick";
    let (once, again) = (json!(false), json!(true));
    for (schedule, due_ms, recurring, early_ms, woken) in [
        ("0 23 1 1 *", HOUR, &once, 90_000, true),
        ("30 23 1 1 *", HOUR + 30 * MIN, &once, 90_000, true),
        ("0 23 1 1 *", HOUR, &once, 90_001, false),
        ("0 23 * * *", HOUR, &again, 90_000, false),
        ("0 23 1 1 *", HOUR, &Value::Null, 90_000, false),
        ("1 23 1 1 *", HOUR + MIN, &once, 1, false),
        // In Nepal's time.
        ("0 4 2 1 *", HOUR + 15 * MIN, &once, 90_000, true),
        ("15 23 1 1 *", HOUR + 15 * MIN, &once, 90_000, false),
        // The shift is in the time already.
        ("0 23 1 1 *", HOUR - 70_000, &once, 1, false),
    ] {
        let case = format!("{schedule} {due_ms} {recurring} {early_ms}");
        let tab = Tab::open();
        let session = stop["session_id"].as_str();
        let by = Reporter {
            agent: Some("claude"),
            session,
            ..Reporter::from("a")
        };
        let ends = |turn: u8, prompt: &str, at_ms: u64| {
            let [start, _] = typed(turn);
            let mut stop = recorded("Stop-one-shot-scheduled", turn);
            let cron = &mut stop["session_crons"][0];
            cron["schedule"] = json!(schedule);
            cron["recurring"] = recurring.clone();
            cron["next_fire_at"] = json!(due_ms);
            let registry = tab.st.registry();
            registry.turn_end(by, &start, Some(prompt), at_ms);
            registry.turn_end(by, &stop, None, at_ms).woken
        };
        assert!(!ends(2, "tick at eleven", due_ms - 10 * MIN), "{case}");
        assert_eq!(ends(3, words, due_ms - early_ms), woken, "{case}");
        if woken {
            assert!(!ends(4, words, due_ms), "{case}: used up");
        }
    }
}

/// More than one message may wait behind a turn. Each runs as a turn of its own with no prompt's event, and the Done of each
/// is the person's, whichever of the turns hands over to a subagent and whoever ends that wait.
#[tokio::test]
async fn each_message_that_waited_behind_a_turn_has_the_persons_done() {
    let behind = |stop: &str| {
        let message = recorded("UserPromptSubmit-typed", 3);
        let start = recorded("UserPromptSubmit-woken-subagent", 3);
        [start, message.clone(), message, recorded(stop, 3)]
    };
    let hands_over = recorded("Stop-typed-subagent-runs", 8);
    let last = recorded("Stop-woken-last", 9);
    for (stop, first) in [("Stop-woken-subagent-runs", None), ("Stop-woken-last", PERSONS)] {
        let turns = [&behind(stop)[..], &[hands_over.clone(), last.clone()]].concat();
        check(stop, &turns, &[first, None, PERSONS]).await;
    }

    let woken = behind("Stop-woken-subagent-runs");
    let one_ran = [&woken[..], &[hands_over]].concat();
    let none_waits = [&one_ran[..], &[recorded("Stop-typed-subagent-runs", 9)]].concat();
    for (case, turns, done) in [
        ("both wait", woken.to_vec(), PERSONS),
        ("one waits", one_ran, PERSONS),
        ("none does", none_waits, WOKEN),
    ] {
        let tab = Tab::open();
        tab.ends(&turns).await;
        tab.sends(&subagent_ends(turns.last().unwrap())).await;
        let live = tab.done().await;
        assert_eq!((live.state, Some(live.woken)), (LiveState::Done, done), "{case}");
    }
}

/// A Done is held for a moment, and background work may start the next turn inside it. The person's own never showed then,
/// so the one that follows is theirs.
#[tokio::test]
async fn a_done_of_the_persons_that_background_work_cut_off_goes_to_the_next_one() {
    /// Longer than any run: each Done shows where the test says so, and no timer does it.
    const HOLD: Duration = Duration::from_secs(3600);
    async fn shown(tab: &Tab, bodies: &[Value]) -> Option<bool> {
        for body in bodies {
            tab.sends(body).await;
        }
        tab.st.registry().settle_done("a");
        let live = tab.live();
        (live.state == LiveState::Done).then_some(live.woken)
    }
    let chained = || {
        let wakes = recorded("UserPromptSubmit-woken-subagent", 3);
        [wakes, recorded("Stop-woken-subagent-runs", 3)]
    };

    let tab = Tab::holding(HOLD);
    let cut_off = [typed(2), woken_by("woken-shell", 3)].concat();
    assert_eq!(shown(&tab, &cut_off).await, PERSONS, "the one that follows");
    assert_eq!(shown(&tab, &woken_by("woken-shell", 4)).await, WOKEN, "and no other");
    let again = [typed(5), woken_by("woken-shell", 6), woken_by("woken-shell", 7)].concat();
    assert_eq!(shown(&tab, &again).await, PERSONS, "that one cut off too");
    let woken = [woken_by("woken-shell", 8), woken_by("woken-shell", 9)].concat();
    assert_eq!(shown(&tab, &woken).await, WOKEN, "a woken one cut off");

    let tab = Tab::holding(HOLD);
    assert_eq!(shown(&tab, &[typed(2), chained()].concat()).await, None);
    assert_eq!(
        shown(&tab, &woken_by("woken-subagent", 4)).await,
        PERSONS,
        "over a wait"
    );
    let tab = Tab::holding(HOLD);
    let waits = chained();
    assert_eq!(shown(&tab, &[typed(2), waits.clone()].concat()).await, None);
    tab.sends(&subagent_ends(&waits[1])).await;
    let live = tab.done().await;
    assert_eq!(
        (live.state, live.woken),
        (LiveState::Done, false),
        "StackADE's own end of it"
    );

    // A message has a Done of its own.
    let tab = Tab::holding(HOLD);
    let message = [typed(2), hands_over(3)].concat();
    assert_eq!(shown(&tab, &message).await, None);
    assert_eq!(
        shown(&tab, &woken_by("woken-subagent", 4)).await,
        WOKEN,
        "a message inside the hold"
    );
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
