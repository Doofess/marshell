//! Folds Codex CLI's hook events into a session's live status.

use crate::agents::common::{DETAIL_MAX, Needed, NeededFields, WORKING, blank, wants};
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus, Recap, SessionMode};

/// The fields the status needs of each event (`common::NeededFields`). A `Stop` whose turn ended without a reply has a
/// null `last_assistant_message`.
pub const NEEDED: NeededFields = &[
    ("SessionStart", &[SESSION]),
    ("UserPromptSubmit", &[SESSION]),
    ("PreToolUse", &[SESSION, Needed::Value("/tool_name")]),
    ("PermissionRequest", &[SESSION, Needed::Value("/tool_name")]),
    ("PostToolUse", &[SESSION]),
    ("Stop", &[SESSION, Needed::Nullable("/last_assistant_message")]),
    ("Interrupt", &[SESSION]),
    ("SessionEnd", &[SESSION]),
];

/// The session an event came from.
const SESSION: Needed = Needed::Value("/session_id");

/// The permission mode a hook body reports (`permission_mode`, one of the five Codex documents).
/// None for a missing field (`SessionEnd` has none), a non-string or a value this build does not
/// know, so the row keeps the mode it has. A subagent's own events (they carry `agent_id`) report
/// the subagent's mode, not the session's: None too.
pub fn mode_of(body: &Value) -> Option<SessionMode> {
    if body.get("agent_id").is_some() {
        return None;
    }
    Some(match body.get("permission_mode")?.as_str()? {
        "default" => SessionMode::Manual,
        "acceptEdits" => SessionMode::AutoEdit,
        "plan" => SessionMode::Plan,
        "dontAsk" => SessionMode::DontAsk,
        "bypassPermissions" => SessionMode::Bypass,
        _ => return None,
    })
}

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

/// The path on a patch's first `*** Add File:`, `*** Update File:` or `*** Delete File:` line.
pub(crate) fn first_patch_file(patch: &str) -> Option<&str> {
    patch.lines().find_map(|line| {
        let path = ["*** Add File:", "*** Update File:", "*** Delete File:"]
            .iter()
            .find_map(|prefix| line.trim().strip_prefix(prefix))?
            .trim();
        (!path.is_empty()).then_some(path)
    })
}

/// Every path a patch writes, in order: its files and the targets they move to.
pub(crate) fn patch_files(patch: &str) -> impl Iterator<Item = &str> {
    patch.lines().filter_map(|line| {
        let path = ["*** Add File:", "*** Update File:", "*** Delete File:", "*** Move to:"]
            .iter()
            .find_map(|prefix| line.trim().strip_prefix(prefix))?
            .trim();
        (!path.is_empty()).then_some(path)
    })
}

/// What a tool is doing, as line 2 says it, with no command or file name. Codex calls its shell tool `Bash` on
/// Windows too, where it runs PowerShell, and reports no shell, so the row names none.
fn tool_phrase(body: &Value) -> String {
    match str_at(body, "/tool_name") {
        Some("Bash") => "Running Command",
        Some("apply_patch") => "Editing File",
        _ => WORKING,
    }
    .to_string()
}

/// The command the shell runs, or the file `apply_patch` touches first (its command is the patch): the `detail`
/// the row leaves out.
fn tool_detail(body: &Value) -> Option<String> {
    let command = str_at(body, "/tool_input/command")?;
    let text = match str_at(body, "/tool_name")? {
        "Bash" => command,
        "apply_patch" => first_patch_file(command)?,
        _ => return None,
    };
    Some(first_line(text, DETAIL_MAX))
}

/// Whether hook event `body` says that Codex CLI queues a question beside the turn that goes on: the start of the call that
/// asks it, whose result comes at once and says nothing of an answer. Recorded from 0.180.0. Its other question,
/// `request_user_input`, holds the turn, and the same event of that one comes also where no question is shown: its wait is
/// the one Codex CLI reports in its output, and no hook's. A subagent's isn't recorded, so it says nothing.
pub fn queues_question(body: &Value) -> bool {
    body["hook_event_name"] == "PreToolUse"
        && body["tool_name"] == "request_user_input_async"
        && body.get("agent_id").is_none()
}

/// What a row says of the permission wait that Codex CLI reports in its output under `id`: the two questions it may start
/// with, before any hook runs, as 0.180.0 names them (`docs/research/2026-12-31-codex-waits.md`). None for any other.
pub fn startup_words(id: &str) -> Option<&'static str> {
    match id {
        "startup/trust" => Some("Asks to Trust This Folder"),
        "startup/hooks" => Some("Hooks Need Review"),
        _ => None,
    }
}

/// The status after one hook event. None for an event that says nothing about status. Any event can
/// be the first (`SessionStart` comes with the first prompt), so `prev` may be None for all of them.
pub fn fold_event(prev: Option<&LiveStatus>, body: &Value, now_ms: u64) -> Option<LiveStatus> {
    let mut next = prev.cloned().unwrap_or_else(|| blank(now_ms));
    // The detail goes with the tool phrase it belongs to: kept while that phrase is, gone with it.
    let kept = next.detail.clone();
    let (state, phrase, detail) = match body.get("hook_event_name").and_then(Value::as_str)? {
        "SessionStart" => (LiveState::Idle, String::new(), None),
        "UserPromptSubmit" => (LiveState::Working, "Thinking".to_string(), None),
        // A retried command sends this twice: the second changes nothing.
        "PreToolUse" => (LiveState::Working, tool_phrase(body), tool_detail(body)),
        "PermissionRequest" => (LiveState::NeedsPermission, wants(&tool_phrase(body)), tool_detail(body)),
        // A denied request has no PostToolUse: its Stop ends the turn.
        "PostToolUse" => match next.state {
            LiveState::Working if !next.phrase.is_empty() => (LiveState::Working, next.phrase.clone(), kept),
            _ => (LiveState::Working, "Thinking".to_string(), None),
        },
        "Stop" => {
            // `last_assistant_message` is null when the turn ended without a reply: an earlier
            // turn's recap does not stand for this one.
            next.recap = str_at(body, "/last_assistant_message").map(|text| Recap {
                text: first_line(text, 200),
                at_ms: now_ms,
            });
            (LiveState::Done, "Done".to_string(), None)
        }
        // Codex sends no Stop after an interrupt.
        "Interrupt" => (LiveState::Idle, String::new(), None),
        "SessionEnd" => (LiveState::Ended, "Ended".to_string(), None),
        _ => return None,
    };
    // A second permission request is a wait of its own: nothing says that the first was answered, so the row still shows it.
    let asks_again = str_at(body, "/hook_event_name") == Some("PermissionRequest");
    if prev.is_some() && (state != next.state || asks_again) {
        next.since_ms = now_ms;
    }
    next.state = state;
    next.phrase = phrase;
    next.detail = detail;
    Some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    macro_rules! fixture {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/codex/hooks/0.163.0/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    fn fold(prev: Option<&LiveStatus>, body: &Value, at: u64) -> LiveStatus {
        fold_event(prev, body, at).expect("the event folds")
    }

    fn phrase_of(body: &Value) -> (LiveState, String) {
        let s = fold(None, body, 1);
        (s.state, s.phrase)
    }

    #[test]
    fn session_start_is_idle() {
        assert_eq!(phrase_of(&fixture!("SessionStart")), (LiveState::Idle, String::new()));
    }

    #[test]
    fn prompt_is_thinking() {
        assert_eq!(
            phrase_of(&fixture!("UserPromptSubmit")),
            (LiveState::Working, "Thinking".to_string())
        );
    }

    // Codex names its shell tool `Bash` on Windows too, where it ran PowerShell (docs/research/2026-10-24-codex-hooks.md),
    // and reports no shell: the row says Command, never a guessed shell, and never the command.
    #[test]
    fn shell_tool_is_running_a_command_never_its_text() {
        assert_eq!(
            phrase_of(&fixture!("PreToolUse-shell")),
            (LiveState::Working, "Running Command".to_string())
        );
        let bare = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash"});
        assert_eq!(phrase_of(&bare).1, "Running Command");
    }

    #[test]
    fn apply_patch_is_editing_a_file_never_its_name() {
        assert_eq!(
            phrase_of(&fixture!("PreToolUse-apply_patch")),
            (LiveState::Working, "Editing File".to_string())
        );
        for command in [
            json!("*** Begin Patch\n*** Update File: src/a.rs\n-x\n*** End Patch"),
            json!("*** Begin Patch\n*** End Patch"),
            Value::Null,
        ] {
            let body = json!({"hook_event_name": "PreToolUse", "tool_name": "apply_patch",
                "tool_input": {"command": command}});
            assert_eq!(phrase_of(&body), (LiveState::Working, "Editing File".to_string()));
        }
    }

    // The row leaves the command and the file out; `detail` keeps them for the permission lane.
    #[test]
    fn the_command_or_file_goes_in_detail_never_the_phrase() {
        let shell = fold(None, &fixture!("PreToolUse-shell"), 1);
        assert_eq!(shell.detail.as_deref(), Some("Set-Content out.txt hi"));
        let asked = fold(None, &fixture!("PermissionRequest-shell"), 1);
        assert_eq!(asked.detail.as_deref(), Some("Set-Content out.txt hi"));
        assert!(!asked.phrase.contains("Set-Content"), "{}", asked.phrase);
        // The patch is the command of apply_patch: detail names its first file, not the patch.
        let patch = fold(None, &fixture!("PermissionRequest-apply_patch"), 1);
        assert_eq!(patch.detail.as_deref(), Some("notes.md"));
        let empty = json!({"hook_event_name": "PreToolUse", "tool_name": "apply_patch",
            "tool_input": {"command": "*** Begin Patch\n*** End Patch"}});
        assert_eq!(fold(None, &empty, 1).detail, None);
        let other = json!({"hook_event_name": "PreToolUse", "tool_name": "web_search", "tool_input": {"command": "x"}});
        assert_eq!(fold(None, &other, 1).detail, None);
        assert_eq!(fold(Some(&shell), &fixture!("PostToolUse"), 2).detail, shell.detail);
        assert_eq!(fold(Some(&asked), &fixture!("PostToolUse"), 2).detail, None);
        assert_eq!(fold(Some(&shell), &fixture!("Stop"), 2).detail, None);
    }

    // No live check recorded the tool name Codex gives an MCP tool (docs/research/2026-10-24-codex-hooks.md), so no
    // server is read out of it.
    #[test]
    fn another_tool_is_working() {
        for tool in ["mcp__docs__search", "web_search"] {
            let body = json!({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {}});
            assert_eq!(phrase_of(&body).1, "Working", "{tool}");
        }
        assert_eq!(phrase_of(&json!({"hook_event_name": "PreToolUse"})).1, "Working");
    }

    #[test]
    fn permission_request_needs_permission() {
        assert_eq!(
            phrase_of(&fixture!("PermissionRequest-shell")),
            (LiveState::NeedsPermission, "Wants to Run Command".to_string())
        );
        assert_eq!(
            phrase_of(&fixture!("PermissionRequest-apply_patch")),
            (LiveState::NeedsPermission, "Wants to Edit File".to_string())
        );
        let other = json!({"hook_event_name": "PermissionRequest", "tool_name": "mcp__docs__search"});
        assert_eq!(phrase_of(&other).1, "Wants to Use a Tool");
    }

    /// Codex sends no event for the person's yes, so a second request finds the row still asking the first.
    #[test]
    fn a_second_permission_request_is_a_new_wait() {
        let first = fold(None, &fixture!("PermissionRequest-shell"), 10);
        let second = fold(Some(&first), &fixture!("PermissionRequest-apply_patch"), 20);
        assert_eq!((second.state, second.since_ms), (LiveState::NeedsPermission, 20));
    }

    #[test]
    fn post_tool_after_a_permission_is_thinking() {
        let asked = fold(None, &fixture!("PermissionRequest-shell"), 10);
        let after = fold(Some(&asked), &fixture!("PostToolUse"), 20);
        assert_eq!((after.state, after.phrase.as_str()), (LiveState::Working, "Thinking"));
        assert_eq!(after.since_ms, 20);
    }

    #[test]
    fn post_tool_keeps_the_running_phrase() {
        let running = fold(None, &fixture!("PreToolUse-shell"), 10);
        let after = fold(Some(&running), &fixture!("PostToolUse"), 20);
        assert_eq!(after.phrase, "Running Command");
        assert_eq!(after.since_ms, 10);
        // With nothing before it, there is no phrase to keep.
        assert_eq!(
            phrase_of(&fixture!("PostToolUse")),
            (LiveState::Working, "Thinking".to_string())
        );
    }

    #[test]
    fn stop_is_done_with_its_recap() {
        let s = fold(None, &fixture!("Stop-recap"), 5);
        assert_eq!((s.state, s.phrase.as_str()), (LiveState::Done, "Done"));
        let recap = s.recap.unwrap();
        assert_eq!(
            recap.text,
            "Approval was denied, so `Set-Content denied.txt no` did not run."
        );
        assert_eq!(recap.at_ms, 5);
        let long = json!({"hook_event_name": "Stop",
            "last_assistant_message": format!("Line one\nline two {}", "z".repeat(300))});
        assert_eq!(fold(None, &long, 1).recap.unwrap().text, "Line one");
        let wide = json!({"hook_event_name": "Stop", "last_assistant_message": "w".repeat(300)});
        assert_eq!(
            fold(None, &wide, 1).recap.unwrap().text,
            format!("{}…", "w".repeat(200))
        );
    }

    #[test]
    fn stop_without_a_reply_has_no_recap() {
        let s = fold(None, &fixture!("Stop"), 5);
        assert_eq!((s.state, s.recap), (LiveState::Done, None));
        // An earlier turn's recap does not stand for this turn.
        let earlier = fold(None, &fixture!("Stop-recap"), 1);
        let s = fold(Some(&earlier), &fixture!("Stop"), 5);
        assert_eq!(s.recap, None);
    }

    #[test]
    fn interrupt_is_idle() {
        let running = fold(None, &fixture!("PreToolUse-shell"), 10);
        let s = fold(Some(&running), &fixture!("Interrupt"), 20);
        assert_eq!((s.state, s.phrase.as_str(), s.since_ms), (LiveState::Idle, "", 20));
    }

    #[test]
    fn session_end_is_ended() {
        let running = fold(None, &fixture!("UserPromptSubmit"), 10);
        let s = fold(Some(&running), &fixture!("SessionEnd"), 20);
        assert_eq!((s.state, s.phrase.as_str()), (LiveState::Ended, "Ended"));
    }

    #[test]
    fn session_start_after_session_end_is_idle_again() {
        let ended = fold(None, &fixture!("SessionEnd"), 10);
        assert_eq!(ended.state, LiveState::Ended);
        let s = fold(Some(&ended), &json!({"hook_event_name": "SessionStart"}), 20);
        assert_eq!((s.state, s.phrase.as_str(), s.since_ms), (LiveState::Idle, "", 20));
    }

    #[test]
    fn an_unknown_event_is_none() {
        for body in [
            json!({"hook_event_name": "PreCompact"}),
            json!({"hook_event_name": "SubagentStart"}),
            json!({"hook_event_name": 7}),
            json!({}),
        ] {
            assert_eq!(fold_event(None, &body, 1), None, "{body}");
        }
    }

    #[test]
    fn session_end_with_no_earlier_event_is_ended() {
        let s = fold(None, &fixture!("SessionEnd"), 7);
        assert_eq!((s.state, s.phrase.as_str(), s.since_ms), (LiveState::Ended, "Ended", 7));
    }

    #[test]
    fn a_denied_request_then_stop_is_done() {
        let asked = fold(None, &fixture!("PermissionRequest-shell"), 10);
        assert_eq!(asked.state, LiveState::NeedsPermission);
        let stopped = fold(Some(&asked), &fixture!("Stop"), 20);
        assert_eq!((stopped.state, stopped.phrase.as_str()), (LiveState::Done, "Done"));
        assert_eq!(stopped.since_ms, 20);
    }

    #[test]
    fn a_retried_tool_keeps_running() {
        let first = fold(None, &fixture!("PreToolUse-shell"), 10);
        let retry = fold(Some(&first), &fixture!("PreToolUse-shell"), 20);
        assert_eq!(retry, first);
        let asked = fold(Some(&retry), &fixture!("PermissionRequest-shell"), 30);
        let again = fold(Some(&asked), &fixture!("PreToolUse-shell"), 40);
        assert_eq!(again.state, LiveState::Working);
        let done = fold(Some(&again), &fixture!("PostToolUse"), 50);
        assert_eq!((done.state, done.since_ms), (LiveState::Working, 40));
    }

    #[test]
    fn since_changes_only_when_the_state_does() {
        let a = fold(None, &fixture!("UserPromptSubmit"), 10);
        let b = fold(Some(&a), &fixture!("PreToolUse-shell"), 20);
        assert_eq!(b.since_ms, 10);
        let c = fold(Some(&b), &fixture!("Stop"), 30);
        assert_eq!(c.since_ms, 30);
    }

    #[test]
    fn mode_of_reads_the_five_documented_values() {
        for (value, mode) in [
            ("default", SessionMode::Manual),
            ("acceptEdits", SessionMode::AutoEdit),
            ("plan", SessionMode::Plan),
            ("dontAsk", SessionMode::DontAsk),
            ("bypassPermissions", SessionMode::Bypass),
        ] {
            assert_eq!(mode_of(&json!({"permission_mode": value})), Some(mode), "{value}");
        }
        assert_eq!(mode_of(&fixture!("UserPromptSubmit")), Some(SessionMode::Manual));
        assert_eq!(mode_of(&json!({"permission_mode": "something new"})), None);
        assert_eq!(mode_of(&json!({"permission_mode": 3})), None);
        // A subagent reports its own mode.
        assert_eq!(mode_of(&json!({"permission_mode": "plan", "agent_id": "sub"})), None);
    }

    #[test]
    fn session_end_leaves_the_mode_alone() {
        assert_eq!(mode_of(&fixture!("SessionEnd")), None);
    }
}
