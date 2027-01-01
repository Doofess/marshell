//! Folds Antigravity CLI's hook events and status line into a session's live status.
//!
//! agy's hook bodies carry no `hook_event_name` (1.6 names its event in `hookEventName`, 1.4 nowhere): the bridge adds
//! it from its `--event` flag. A body's `lastUserInput` and a status line's `email` and `conversation_title` are
//! personal: `strip_personal` takes them out at the door, and nothing here reads or copies any of them.

use crate::agents::common::{DETAIL_MAX, Needed, NeededFields, TurnEnd, WAITING_PHRASE, WORKING, blank};
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus};

/// The fields the status needs of each hook event (`common::NeededFields`).
///
/// Left out: a `Stop`'s `error`, though each recording has it (`""` in a good one) and it alone tells a failed turn.
/// Antigravity's own hook docs, inside its binary, say "Present if stopped due to error" (as #690's review read them), so
/// a version that keeps to them would lose its status at the first good turn; a `Stop` without it reads as a good one. `terminationReason` is needed in
/// its place, which nothing reads: every recording has it, and a `Stop` without it is not the event StackADE knows. Its
/// `fullyIdle` is left out too: without it a `Stop` reads Done, as before #813.
pub const NEEDED: NeededFields = &[
    ("SessionStart", &[SESSION]),
    ("PreInvocation", &[SESSION]),
    ("PostInvocation", &[SESSION]),
    ("PreToolUse", &[SESSION, Needed::Value("/toolCall/name")]),
    ("PostToolUse", &[SESSION]),
    ("Stop", &[SESSION, Needed::Value("/terminationReason")]),
];

/// The session an event came from, by either name the hook route reads it by (`server::hook`'s `session_of`).
const SESSION: Needed = Needed::Either("/conversationId", "/session_id");

/// The first non-empty line, trimmed, cut at `max` characters with an ellipsis.
fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    if line.chars().count() > max {
        format!("{}…", line.chars().take(max).collect::<String>())
    } else {
        line.to_string()
    }
}

fn str_at<'a>(body: &'a Value, pointer: &str) -> Option<&'a str> {
    body.pointer(pointer)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

/// The file name of a path agy sends with either kind of separator.
fn file_name(path: &str) -> &str {
    let path = path.trim_end_matches(['/', '\\']);
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// What a tool is doing, as line 2 says it, with no command or file name. agy's `run_command` reports no shell,
/// so the row names none.
fn tool_phrase(body: &Value) -> String {
    match str_at(body, "/toolCall/name") {
        Some("run_command") => "Running Command",
        Some("write_file" | "edit_file") => "Editing File",
        Some("read_file") => "Reading File",
        _ => WORKING,
    }
    .to_string()
}

/// The command `run_command` runs, or the name of the file a file tool works on (never its folder): the `detail`
/// the row leaves out.
fn tool_detail(body: &Value) -> Option<String> {
    let text = match str_at(body, "/toolCall/name")? {
        "run_command" => str_at(body, "/toolCall/args/CommandLine")?,
        "write_file" | "edit_file" | "read_file" => file_name(str_at(body, "/toolCall/args/Path")?),
        _ => return None,
    };
    (!text.trim().is_empty()).then(|| first_line(text, DETAIL_MAX))
}

/// The status after one hook event. None for an event that says nothing about status. Any event can be the first, so
/// `prev` may be None for all of them. A `PreToolUse` comes for every call, asked about or not, so it never says that agy
/// asks: the status line does (`confirmation_pending`).
pub fn fold_event(prev: Option<&LiveStatus>, body: &Value, now_ms: u64) -> Option<LiveStatus> {
    fold_event_with(prev, body, TurnEnd::default(), now_ms)
}

/// `fold_event`, where the events before a `Stop` said what it ends (`turns`).
pub fn fold_event_with(prev: Option<&LiveStatus>, body: &Value, end: TurnEnd, now_ms: u64) -> Option<LiveStatus> {
    let mut next = prev.cloned().unwrap_or_else(|| blank(now_ms));
    // The detail goes with the tool phrase it belongs to: kept while that phrase is, gone with it.
    let kept = next.detail.clone();
    let (state, phrase, detail) = match body.get("hook_event_name").and_then(Value::as_str)? {
        "PreInvocation" => (LiveState::Working, "Thinking".to_string(), None),
        "PreToolUse" => (LiveState::Working, tool_phrase(body), tool_detail(body)),
        "PostToolUse" => match next.state {
            LiveState::Working if !next.phrase.is_empty() => (LiveState::Working, next.phrase.clone(), kept),
            _ => (LiveState::Working, "Thinking".to_string(), None),
        },
        "Stop" => {
            // agy sends no reply text: an earlier turn's recap does not stand for this one.
            next.recap = None;
            match str_at(body, "/error") {
                Some(error) => (LiveState::Error, first_line(error, 120), None),
                // The parent's own end comes once they are done (#813).
                None if end.subagents_work => (LiveState::Working, WAITING_PHRASE.to_string(), None),
                None => (LiveState::Done, "Done".to_string(), None),
            }
        }
        _ => return None,
    };
    if prev.is_some() && state != next.state {
        next.since_ms = now_ms;
    }
    next.woken = end.woken && state == LiveState::Done;
    next.state = state;
    next.phrase = phrase;
    next.detail = detail;
    Some(next)
}

fn pct_at(body: &Value, pointer: &str) -> Option<u8> {
    let n = body.pointer(pointer)?.as_f64()?;
    n.is_finite().then(|| n.clamp(0.0, 100.0).round() as u8)
}

/// The status after a status line: the model and the context percentage. The state and phrase stay as the
/// hooks set them, and there is no plan meter (agy's quota is per model and weekly, not a 5-hour window).
/// A status line is a whole snapshot, so a field it leaves out is unknown, not its last value.
pub fn fold_statusline(prev: Option<&LiveStatus>, body: &Value, now_ms: u64) -> LiveStatus {
    let mut next = prev.cloned().unwrap_or_else(|| blank(now_ms));
    next.model = str_at(body, "/model/display_name")
        .or_else(|| str_at(body, "/model/id"))
        .map(str::to_string);
    next.context_pct = pct_at(body, "/context_window/used_percentage");
    next.five_hour_pct = None;
    next.five_hour_resets_at = None;
    next.seven_day_pct = None;
    next
}

/// Whether agy shows its own tool prompt: `Some(true)` when `tool_confirmation_pending` is true, `Some(false)`
/// when the key is absent or false (agy drops the key when no prompt shows), None for a body that is not an
/// object. agy runs the status line on a change, so the flag clears on the next run after the prompt is answered.
pub fn confirmation_pending(body: &Value) -> Option<bool> {
    let object = body.as_object()?;
    Some(object.get("tool_confirmation_pending").and_then(Value::as_bool) == Some(true))
}

/// What a row says while agy waits for the person to review its plan.
pub const PLAN_TO_REVIEW: &str = "Has a Plan to Approve";

/// Whether hook event `body` wrote an artifact that asks for the person's review, as agy's plan does. Its walkthrough asks
/// for none. None for any other event, and for a write that failed. The summary and the text in the body are never read.
pub fn asks_for_review(body: &Value) -> Option<bool> {
    let wrote = body.get("hook_event_name").and_then(Value::as_str) == Some("PostToolUse");
    if !wrote || str_at(body, "/error").is_some() {
        return None;
    }
    let artifact = body.pointer("/toolCall/args/ArtifactMetadata")?.as_object()?;
    Some(artifact.get("RequestFeedback").and_then(Value::as_bool) == Some(true))
}

/// Whether a `Stop` ended only the turn in front, while something it started still works: a subagent, or a command in the
/// background. Which one it is `turns` says. A version that doesn't tell has ended all of it.
pub fn still_works(body: &Value) -> bool {
    body.get("fullyIdle").and_then(Value::as_bool) == Some(false)
}

/// Whether status line `body` says that agy shows an artifact for review, and no tool's prompt.
pub fn reviewing(body: &Value) -> bool {
    str_at(body, "/agent_state") == Some("reviewing") && confirmation_pending(body) != Some(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_written_artifact_says_whether_it_asks_for_a_review() {
        let wrote = |name: &str, error: &str, args: Value| {
            asks_for_review(&json!({
                "hook_event_name": name, "error": error, "toolCall": {"name": "write_file", "args": args},
            }))
        };
        let plan = json!({"ArtifactMetadata": {"RequestFeedback": true}});
        assert_eq!(wrote("PostToolUse", "", plan.clone()), Some(true));
        assert_eq!(wrote("PostToolUse", "denied", plan.clone()), None);
        assert_eq!(wrote("PreToolUse", "", plan), None);
        let walkthrough = json!({"ArtifactMetadata": {"RequestFeedback": false}});
        assert_eq!(wrote("PostToolUse", "", walkthrough), Some(false));
        assert_eq!(wrote("PostToolUse", "", json!({"Path": "a.rs"})), None);
    }

    #[test]
    fn a_status_line_reviews_only_where_no_tools_prompt_shows() {
        assert!(reviewing(&json!({"agent_state": "reviewing"})));
        assert!(!reviewing(
            &json!({"agent_state": "reviewing", "tool_confirmation_pending": true})
        ));
        assert!(!reviewing(&json!({"agent_state": "idle"})));
        assert!(!reviewing(&json!({})));
    }

    macro_rules! hook {
        ($name:literal, $event:literal) => {{
            let mut body = serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/antigravity/hooks/1.4.7/",
                $name,
                ".json"
            )))
            .unwrap();
            body["hook_event_name"] = json!($event);
            body
        }};
    }

    macro_rules! statusline {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/antigravity/statusline/1.4.7/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    fn fold(prev: Option<&LiveStatus>, body: &Value, at: u64) -> LiveStatus {
        fold_event(prev, body, at).expect("the event folds")
    }

    /// `run` while the row says that agy asks about it.
    fn asking(run: &LiveStatus) -> LiveStatus {
        LiveStatus {
            state: LiveState::NeedsPermission,
            phrase: "Wants to Run Command".into(),
            ..run.clone()
        }
    }

    fn phrase_of(body: &Value) -> (LiveState, String) {
        let s = fold(None, body, 1);
        (s.state, s.phrase)
    }

    #[test]
    fn pre_invocation_is_thinking() {
        assert_eq!(
            phrase_of(&hook!("PreInvocation", "PreInvocation")),
            (LiveState::Working, "Thinking".to_string())
        );
    }

    // agy's `run_command` carries `CommandLine`, `WaitMsBeforeAsync` and `toolSummary`, no shell
    // (docs/research/2026-10-26-antigravity-hooks.md): the row says Command, never a guessed shell.
    #[test]
    fn run_command_is_running_a_command_never_its_text() {
        assert_eq!(
            phrase_of(&hook!("PreToolUse-run_command", "PreToolUse")),
            (LiveState::Working, "Running Command".to_string())
        );
        let bare = json!({"hook_event_name": "PreToolUse", "toolCall": {"name": "run_command"}});
        assert_eq!(phrase_of(&bare).1, "Running Command");
    }

    #[test]
    fn file_tools_say_file_never_its_name() {
        for (body, phrase) in [
            (hook!("PreToolUse-write_file", "PreToolUse"), "Editing File"),
            (hook!("PreToolUse-edit_file", "PreToolUse"), "Editing File"),
            (hook!("PreToolUse-read_file", "PreToolUse"), "Reading File"),
            (hook!("PreToolUse-read_file-outside", "PreToolUse"), "Reading File"),
        ] {
            assert_eq!(phrase_of(&body), (LiveState::Working, phrase.to_string()), "{body}");
        }
    }

    // The row leaves the command and the file out; `detail` keeps them for the permission lane, a file by its name only.
    #[test]
    fn the_command_or_file_goes_in_detail_never_the_phrase() {
        let run = fold(None, &hook!("PreToolUse-run_command", "PreToolUse"), 1);
        assert_eq!(run.detail.as_deref(), Some("echo hello-6d"));
        assert!(!run.phrase.contains("hello-6d"), "{}", run.phrase);
        let read = fold(None, &hook!("PreToolUse-read_file-outside", "PreToolUse"), 1);
        assert_eq!(read.detail.as_deref(), Some("outside.txt"));
        for path in ["C:\\work\\src\\a.rs", "/work/src/a.rs", "src/a.rs", "a.rs"] {
            let body =
                json!({"hook_event_name": "PreToolUse", "toolCall": {"name": "edit_file", "args": {"Path": path}}});
            assert_eq!(fold(None, &body, 1).detail.as_deref(), Some("a.rs"), "{path}");
        }
        let other = json!({"hook_event_name": "PreToolUse", "toolCall": {"name": "read_url_content", "args": {}}});
        assert_eq!(fold(None, &other, 1).detail, None);
        assert_eq!(
            fold(Some(&run), &hook!("PostToolUse", "PostToolUse"), 2).detail,
            run.detail
        );
        assert_eq!(
            fold(Some(&asking(&run)), &hook!("PostToolUse", "PostToolUse"), 2).detail,
            None
        );
        assert_eq!(fold(Some(&run), &hook!("Stop", "Stop"), 2).detail, None);
    }

    #[test]
    fn another_tool_is_working() {
        let body = json!({"hook_event_name": "PreToolUse", "toolCall": {"name": "read_url_content", "args": {}}});
        assert_eq!(phrase_of(&body), (LiveState::Working, "Working".to_string()));
        let nameless = json!({"hook_event_name": "PreToolUse"});
        assert_eq!(phrase_of(&nameless).1, "Working");
    }

    #[test]
    fn post_tool_after_a_question_is_thinking() {
        let asked = asking(&fold(None, &hook!("PreToolUse-run_command", "PreToolUse"), 10));
        let after = fold(Some(&asked), &hook!("PostToolUse", "PostToolUse"), 20);
        assert_eq!((after.state, after.phrase.as_str()), (LiveState::Working, "Thinking"));
        assert_eq!(after.since_ms, 20);
    }

    #[test]
    fn post_tool_keeps_the_running_phrase() {
        let running = fold(None, &hook!("PreToolUse-run_command", "PreToolUse"), 10);
        let after = fold(Some(&running), &hook!("PostToolUse", "PostToolUse"), 20);
        assert_eq!(after.phrase, "Running Command");
        assert_eq!(after.since_ms, 10);
        // With nothing before it, there is no phrase to keep.
        assert_eq!(phrase_of(&hook!("PostToolUse", "PostToolUse")).1, "Thinking");
    }

    #[test]
    fn post_invocation_changes_nothing() {
        assert_eq!(fold_event(None, &hook!("PostInvocation", "PostInvocation"), 1), None);
        let running = fold(None, &hook!("PreToolUse-run_command", "PreToolUse"), 10);
        assert_eq!(
            fold_event(Some(&running), &hook!("PostInvocation", "PostInvocation"), 20),
            None
        );
    }

    #[test]
    fn stop_is_done_with_no_recap() {
        let mut working = fold(None, &hook!("PreToolUse-run_command", "PreToolUse"), 10);
        working.recap = Some(stackade_protocol::api::Recap {
            text: "an earlier turn".into(),
            at_ms: 5,
        });
        let done = fold(Some(&working), &hook!("Stop", "Stop"), 30);
        assert_eq!((done.state, done.phrase.as_str()), (LiveState::Done, "Done"));
        assert_eq!(done.recap, None);
        assert_eq!(done.since_ms, 30);
    }

    #[test]
    fn stop_with_an_error_is_error() {
        let mut stop = hook!("Stop", "Stop");
        stop["error"] = json!("quota exhausted\nretry later");
        assert_eq!(phrase_of(&stop), (LiveState::Error, "quota exhausted".to_string()));
        stop["error"] = json!("z".repeat(200));
        assert_eq!(phrase_of(&stop).1, format!("{}…", "z".repeat(120)));
        // Absent or blank is not an error.
        stop.as_object_mut().unwrap().remove("error");
        assert_eq!(phrase_of(&stop), (LiveState::Done, "Done".to_string()));
        stop["error"] = json!("  ");
        assert_eq!(phrase_of(&stop).0, LiveState::Done);
    }

    #[test]
    fn a_first_event_with_no_prev_folds() {
        for (name, body) in [
            ("PreInvocation", hook!("PreInvocation", "PreInvocation")),
            ("PreToolUse", hook!("PreToolUse-read_file", "PreToolUse")),
            ("PostToolUse", hook!("PostToolUse", "PostToolUse")),
            ("Stop", hook!("Stop", "Stop")),
        ] {
            let s = fold_event(None, &body, 77).unwrap_or_else(|| panic!("{name} folds"));
            assert_eq!(s.since_ms, 77, "{name}");
        }
    }

    #[test]
    fn session_start_and_unknown_events_fold_to_nothing() {
        assert_eq!(fold_event(None, &hook!("SessionStart", "SessionStart"), 1), None);
        assert_eq!(fold_event(None, &json!({"hook_event_name": "Whatever"}), 1), None);
        // A body with no event name (the bridge always adds one) says nothing.
        assert_eq!(fold_event(None, &json!({"toolCall": {"name": "run_command"}}), 1), None);
    }

    #[test]
    fn no_fold_carries_the_last_user_input() {
        let marker = "Run the shell command";
        for (name, body) in [
            ("PreInvocation", hook!("PreInvocation", "PreInvocation")),
            ("PreToolUse", hook!("PreToolUse-run_command", "PreToolUse")),
            ("PostToolUse", hook!("PostToolUse", "PostToolUse")),
            ("Stop", hook!("Stop", "Stop")),
        ] {
            let dump = format!("{:?}", fold(None, &body, 1));
            assert!(!dump.contains(marker), "{name}: {dump}");
        }
        // The fixtures that carry the input do fold, so the check above is not vacuous.
        assert!(hook!("Stop", "Stop").to_string().contains(marker));
        let s = fold_statusline(None, &statusline!("working"), 1);
        assert!(!format!("{s:?}").contains("user@example.com"));
    }

    #[test]
    fn the_status_line_sets_model_and_context() {
        let s = fold_statusline(None, &statusline!("working"), 5);
        assert_eq!(s.model.as_deref(), Some("Gemini 3.8 Flash (High)"));
        assert_eq!(s.context_pct, Some(1));
        // The model id answers when there is no display name.
        let by_id = json!({"model": {"id": "gemini-x"}});
        assert_eq!(fold_statusline(None, &by_id, 5).model.as_deref(), Some("gemini-x"));
        // A snapshot that leaves them out says they are unknown.
        let bare = fold_statusline(Some(&s), &json!({}), 6);
        assert_eq!((bare.model, bare.context_pct), (None, None));
    }

    #[test]
    fn the_status_line_leaves_the_state_alone() {
        let running = fold(None, &hook!("PreToolUse-run_command", "PreToolUse"), 10);
        // agent_state says "initializing" or "idle" here: the hooks own the state.
        for body in [statusline!("idle"), statusline!("pending"), statusline!("initializing")] {
            let s = fold_statusline(Some(&running), &body, 99);
            assert_eq!(
                (s.state, s.phrase.as_str(), s.since_ms),
                (LiveState::Working, "Running Command", 10)
            );
        }
        let first = fold_statusline(None, &statusline!("idle"), 42);
        assert_eq!((first.state, first.since_ms), (LiveState::Idle, 42));
    }

    #[test]
    fn the_status_line_sets_no_plan_meter() {
        let s = fold_statusline(None, &statusline!("working"), 1);
        assert_eq!(
            (s.five_hour_pct, s.five_hour_resets_at, s.seven_day_pct),
            (None, None, None)
        );
        let mut earlier = s.clone();
        earlier.five_hour_pct = Some(50);
        earlier.seven_day_pct = Some(10);
        let s = fold_statusline(Some(&earlier), &statusline!("working"), 2);
        assert_eq!((s.five_hour_pct, s.seven_day_pct), (None, None));
    }

    #[test]
    fn pending_is_read_from_pending_json() {
        assert_eq!(confirmation_pending(&statusline!("pending")), Some(true));
    }

    #[test]
    fn a_missing_pending_key_is_false() {
        assert_eq!(confirmation_pending(&statusline!("idle")), Some(false));
        assert_eq!(confirmation_pending(&statusline!("working")), Some(false));
        assert_eq!(
            confirmation_pending(&json!({"tool_confirmation_pending": false})),
            Some(false)
        );
        assert_eq!(
            confirmation_pending(&json!({"tool_confirmation_pending": "yes"})),
            Some(false)
        );
    }

    #[test]
    fn a_body_that_is_not_an_object_has_no_pending_answer() {
        for body in [json!(null), json!("x"), json!([true]), json!(3)] {
            assert_eq!(confirmation_pending(&body), None, "{body}");
        }
    }
}
