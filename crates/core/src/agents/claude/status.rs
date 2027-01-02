//! Folds Claude Code's hook events and status line into a session's live status.

use crate::agents::common::{DETAIL_MAX, Needed, NeededFields, WAITING_PHRASE, WORKING, blank, is_mcp_tool, wants};
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus, Recap, SessionMode};

/// The fields the status needs of each event (`common::NeededFields`): `fold_event`'s, the subagent count's
/// (`fold_subagents`) and the stuck check's, which tells two calls apart by the whole `tool_input`.
///
/// Left out: a `Stop`'s `last_assistant_message`, though each recording has it. Claude Code documents it as optional
/// (`last_assistant_message?`, https://code.claude.com/docs/en/agent-sdk/typescript, read 2026-12-26), and without it the
/// row only keeps the recap it had. A `StopFailure`'s is left out too: it is read where StackADE has no line for the
/// `error`, and without it the row still reads Error, with "API Error" for the words. A `Notification`'s `message` too: it
/// only tells a plan's prompt from a tool's, and without it the row says a tool's. `background_tasks` is documented as
/// optional as well, and stays: without it a turn whose subagents still run would read Done.
pub const NEEDED: NeededFields = &[
    ("SessionStart", &[SESSION]),
    ("UserPromptSubmit", &[SESSION]),
    (
        "PreToolUse",
        &[SESSION, Needed::Value("/tool_name"), Needed::Value("/tool_input")],
    ),
    ("PermissionRequest", &[SESSION, Needed::Value("/tool_name")]),
    ("PostToolUse", &[SESSION]),
    ("PostToolBatch", &[SESSION]),
    ("Notification", &[SESSION, Needed::Value("/notification_type")]),
    ("Stop", &[SESSION, Needed::Value("/background_tasks")]),
    ("StopFailure", &[SESSION, Needed::Value("/error")]),
    ("SubagentStart", &[SESSION, Needed::Value("/agent_id")]),
    ("SubagentStop", &[SESSION, Needed::Value("/agent_id")]),
    ("SessionEnd", &[SESSION]),
];

/// The session an event came from.
const SESSION: Needed = Needed::Value("/session_id");

/// A ring's colour band.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RingLevel {
    Green,
    Yellow,
    Red,
}

/// The permission mode a hook body reports (`permission_mode`). None for a missing field, a
/// non-string or a value this build does not know, so the row keeps the mode it has. A subagent's
/// own events (they carry `agent_id`) report the subagent's mode, not the session's: None too.
pub fn mode_of(body: &Value) -> Option<SessionMode> {
    if body.get("agent_id").is_some() {
        return None;
    }
    Some(match body.get("permission_mode")?.as_str()? {
        "default" | "manual" => SessionMode::Manual,
        "plan" => SessionMode::Plan,
        "acceptEdits" => SessionMode::AutoEdit,
        "auto" => SessionMode::FullAuto,
        "bypassPermissions" => SessionMode::Bypass,
        "dontAsk" => SessionMode::DontAsk,
        _ => return None,
    })
}

/// Green below 70%, yellow from 70%, red from 90%.
pub fn ring_level(pct: f32) -> RingLevel {
    if pct >= 90.0 {
        RingLevel::Red
    } else if pct >= 70.0 {
        RingLevel::Yellow
    } else {
        RingLevel::Green
    }
}

/// Folds a hook body into the set of subagent ids that are running. `SubagentStart` adds its
/// `agent_id` and `SubagentStop` takes it out. The main `Stop` keeps only the subagents its
/// `background_tasks` lists as running (Claude Code runs some in the background, past the turn's
/// end), or empties the set when the list is missing; `SessionEnd` empties it. So a missed
/// SubagentStop never leaves a stale count. Anything else, or a Start or Stop without a string
/// `agent_id`, changes nothing. True when the set changed.
pub fn fold_subagents(running: &mut std::collections::BTreeSet<String>, body: &Value) -> bool {
    let id = body.get("agent_id").and_then(Value::as_str);
    let keep = |set: &mut std::collections::BTreeSet<String>, now: std::collections::BTreeSet<String>| {
        let changed = *set != now;
        *set = now;
        changed
    };
    match body.get("hook_event_name").and_then(Value::as_str) {
        Some("SubagentStart") => id.is_some_and(|id| running.insert(id.to_string())),
        Some("SubagentStop") => id.is_some_and(|id| running.remove(id)),
        Some("Stop") => keep(
            running,
            running_subagents(body)
                .filter_map(|t| t.get("id")?.as_str().map(String::from))
                .collect(),
        ),
        Some("SessionEnd") => keep(running, Default::default()),
        _ => false,
    }
}

/// The background tasks the main turn reports as running subagents.
pub(crate) fn running_subagents(body: &Value) -> impl Iterator<Item = &Value> {
    body.get("background_tasks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|t| {
            t.get("type").and_then(Value::as_str) == Some("subagent")
                && t.get("status").and_then(Value::as_str) == Some("running")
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

/// What a tool is doing, as line 2 says it: Claude Code's own tool name for a shell, never the command, and no
/// file name. `server` is the configured name of the MCP server the tool belongs to, when it was found.
fn tool_phrase(body: &Value, server: Option<&str>) -> String {
    let tool = str_at(body, "/tool_name").unwrap_or_default();
    let phrase = match tool {
        "Bash" | "PowerShell" => return format!("Running {tool}"),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "Editing File",
        "Read" => "Reading File",
        "Grep" | "Glob" => "Searching Files",
        "WebFetch" => "Fetching Web Page",
        "WebSearch" => "Searching the Web",
        "Task" | "Agent" => "Running Subagent",
        // The tool's name holds the server's name with characters lost, so it is never shown.
        _ if is_mcp_tool(tool) => match server {
            Some(server) => return format!("Using {server}"),
            None => "Using a Tool",
        },
        _ => WORKING,
    };
    phrase.to_string()
}

/// Whether `tool`, a call's or a permission request's `tool_name`, is Claude Code's own question to the person. It sends a
/// permission request for it as for any other call.
pub fn is_question_tool(tool: &Value) -> bool {
    tool == "AskUserQuestion"
}

/// The tool that ends plan mode: its permission request asks for a yes to the plan.
const PLAN_TOOL: &str = "ExitPlanMode";

/// Whether `tool` ran only once the person had answered it: the question's tool, or the plan's.
pub(crate) fn asks_the_person(tool: &Value) -> bool {
    is_question_tool(tool) || tool == PLAN_TOOL
}

/// What the row says while a plan waits for its yes.
const PLAN: &str = "Has a Plan to Approve";

/// The message of the `permission_prompt` notification that is of a plan, as 2.1.358 sends it
/// (`docs/research/2026-12-31-claude-code-waits.md`). It names no tool. Any other wording reads as a tool's prompt.
const PLAN_NOTICE: &str = "Claude Code needs your approval for the plan";

/// The MCP tool a tool call or a permission request names, whose server the fold wants by its configured name. None for
/// any other event or tool.
pub fn mcp_tool_of(body: &Value) -> Option<&str> {
    match body.get("hook_event_name").and_then(Value::as_str)? {
        "PreToolUse" | "PermissionRequest" => str_at(body, "/tool_name").filter(|tool| is_mcp_tool(tool)),
        _ => None,
    }
}

/// The command a shell tool runs or the file a file tool works on: the `detail` the row leaves out.
fn tool_detail(body: &Value) -> Option<String> {
    let field = match str_at(body, "/tool_name")? {
        "Bash" | "PowerShell" => "/tool_input/command",
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Read" => "/tool_input/file_path",
        _ => return None,
    };
    str_at(body, field).map(|text| first_line(text, DETAIL_MAX))
}

/// Our line for each known `StopFailure` `error`: as the row says it, in Title Case, and as it reads inside a sentence
/// ("Stopped: sign-in failed."), where a name keeps its capitals.
const ERROR_LINES: [(&str, &str, &str); 11] = [
    ("rate_limit", "Rate Limit Reached", "rate limit reached"),
    ("overloaded", "Claude Is Overloaded", "Claude is overloaded"),
    ("authentication_failed", "Sign-In Failed", "sign-in failed"),
    (
        "oauth_org_not_allowed",
        "Organization Not Allowed",
        "organization not allowed",
    ),
    ("account_on_hold", "Account on Hold", "account on hold"),
    ("billing_error", "Billing Problem", "billing problem"),
    ("invalid_request", "Invalid Request", "invalid request"),
    ("model_not_found", "Model Not Found", "model not found"),
    ("server_error", "Server Error", "server error"),
    (
        "max_output_tokens",
        "Reply Hit the Output Limit",
        "reply hit the output limit",
    ),
    ("cloud_credential_error", "Cloud Sign-In Failed", "cloud sign-in failed"),
];

/// Our line for an unknown `error` that came with no text of Claude's, and the same inside a sentence.
const API_ERROR: (&str, &str) = ("API Error", "API error");

/// Why a turn failed, as the row says it: our line for a known `error`, else Claude's own text.
pub(crate) fn error_phrase(body: &Value) -> String {
    let error = str_at(body, "/error");
    match ERROR_LINES.iter().find(|(name, _, _)| Some(*name) == error) {
        Some((_, line, _)) => line.to_string(),
        None => str_at(body, "/last_assistant_message")
            .map(|text| first_line(text, 120))
            .unwrap_or_else(|| API_ERROR.0.to_string()),
    }
}

/// One of our error lines as it reads inside a sentence; None for any other text, Claude's own included, which is never
/// recased.
pub(crate) fn error_in_sentence(phrase: &str) -> Option<&'static str> {
    ERROR_LINES
        .iter()
        .map(|(_, line, sentence)| (*line, *sentence))
        .chain([API_ERROR])
        .find_map(|(line, sentence)| (line == phrase).then_some(sentence))
}

/// The status after one hook event, with no MCP server's name known: an MCP tool reads "Using a Tool". None for an
/// event that says nothing about status.
pub fn fold_event(prev: Option<&LiveStatus>, body: &Value, now_ms: u64) -> Option<LiveStatus> {
    fold_event_with(prev, body, now_ms, None)
}

/// `fold_event`, where `server` is the configured name of the MCP server the body's tool belongs to
/// (`extensions::McpNames::name`), looked up before the fold: the fold runs under the registry's lock.
pub fn fold_event_with(
    prev: Option<&LiveStatus>,
    body: &Value,
    now_ms: u64,
    server: Option<&str>,
) -> Option<LiveStatus> {
    let mut next = prev.cloned().unwrap_or_else(|| blank(now_ms));
    // The detail goes with the tool phrase it belongs to: kept while that phrase is, gone with it.
    let kept = next.detail.clone();
    let question = is_question_tool(&body["tool_name"]);
    let (state, phrase, detail) = match body.get("hook_event_name").and_then(Value::as_str)? {
        "SessionStart" => (LiveState::Idle, String::new(), None),
        "UserPromptSubmit" => (LiveState::Working, "Thinking".to_string(), None),
        // Claude Code sends a permission request for its own question too, right after the call.
        "PreToolUse" | "PermissionRequest" if question => {
            (LiveState::NeedsQuestion, "Has a Question".to_string(), None)
        }
        "PreToolUse" => (LiveState::Working, tool_phrase(body, server), tool_detail(body)),
        // A question or a permission ends with the tool's result: the question's phrase no longer holds.
        "PostToolUse" | "PostToolBatch" => match next.state {
            LiveState::NeedsPermission | LiveState::NeedsQuestion => (LiveState::Working, "Thinking".to_string(), None),
            _ => (LiveState::Working, next.phrase.clone(), kept),
        },
        // The plan's own approval is a yes or a no like a tool's, so it takes the same answer keys.
        "PermissionRequest" if body["tool_name"] == PLAN_TOOL => (LiveState::NeedsPermission, PLAN.to_string(), None),
        "PermissionRequest" => (
            LiveState::NeedsPermission,
            wants(&tool_phrase(body, server)),
            tool_detail(body),
        ),
        "Notification" => match body.get("notification_type").and_then(Value::as_str) {
            // Claude sends this a minute after every Stop, so a finished turn stays Done. A turn that
            // is still marked busy was interrupted, and Claude sends no Stop for that.
            Some("idle_prompt") => match next.state {
                LiveState::Done | LiveState::Error | LiveState::Idle | LiveState::Ended => {
                    (next.state, next.phrase.clone(), kept)
                }
                // The turn is over but its subagents still run.
                LiveState::Working if next.phrase == WAITING_PHRASE => (next.state, next.phrase.clone(), kept),
                _ => (LiveState::Idle, String::new(), None),
            },
            // A question on the row is what the notification is about.
            Some("permission_prompt") if next.state != LiveState::NeedsQuestion => {
                if next.phrase == PLAN || str_at(body, "/message") == Some(PLAN_NOTICE) {
                    (LiveState::NeedsPermission, PLAN.to_string(), None)
                } else {
                    (LiveState::NeedsPermission, wants(&next.phrase), kept)
                }
            }
            _ => (next.state, next.phrase.clone(), kept),
        },
        "Stop" => {
            if let Some(text) = str_at(body, "/last_assistant_message") {
                next.recap = Some(Recap {
                    text: first_line(text, 200),
                    at_ms: now_ms,
                });
            }
            if running_subagents(body).next().is_some() {
                (LiveState::Working, WAITING_PHRASE.to_string(), None)
            } else {
                (LiveState::Done, "Done".to_string(), None)
            }
        }
        // A turn that ended on an API error: Claude sends this in place of Stop. The recap stays.
        "StopFailure" => (LiveState::Error, error_phrase(body), None),
        "SessionEnd" => (LiveState::Ended, "Ended".to_string(), None),
        _ => return None,
    };
    // A second permission request is a wait of its own: nothing says that the first was answered, so the row still shows it.
    let asks_again = str_at(body, "/hook_event_name") == Some("PermissionRequest") && !question;
    if prev.is_some() && (state != next.state || asks_again) {
        next.since_ms = now_ms;
    }
    // A notification keeps the Done it finds. Of a `Stop`'s own, `claude::turns` says it.
    next.woken &= state == LiveState::Done && str_at(body, "/hook_event_name") == Some("Notification");
    next.state = state;
    next.phrase = phrase;
    next.detail = detail;
    Some(next)
}

/// A whole percentage from a JSON number, clamped to 0..=100. Anything else is unknown.
fn pct_at(body: &Value, pointer: &str) -> Option<u8> {
    let n = body.pointer(pointer)?.as_f64()?;
    n.is_finite().then(|| n.clamp(0.0, 100.0).round() as u8)
}

/// The status after a status line: model, effort and the percentages. State, phrase and recap stay.
/// A status line is a whole snapshot, so a field it leaves out is unknown, not its last value.
pub fn fold_statusline(prev: Option<&LiveStatus>, body: &Value, now_ms: u64) -> LiveStatus {
    let mut next = prev.cloned().unwrap_or_else(|| blank(now_ms));
    next.model = str_at(body, "/model/display_name")
        .or_else(|| str_at(body, "/model/id"))
        .map(str::to_string);
    next.effort = str_at(body, "/effort/level").map(str::to_string);
    next.context_pct = pct_at(body, "/context_window/used_percentage");
    next.five_hour_pct = pct_at(body, "/rate_limits/five_hour/used_percentage");
    next.five_hour_resets_at = body.pointer("/rate_limits/five_hour/resets_at").and_then(Value::as_u64);
    next.seven_day_pct = pct_at(body, "/rate_limits/seven_day/used_percentage");
    next
}

/// Measures current input tokens against the compact window, capped by the model's window.
/// Without a compact window or input count, keeps the status line's own percentage.
pub fn fold_statusline_with_window(
    prev: Option<&LiveStatus>,
    body: &Value,
    now_ms: u64,
    window: Option<u64>,
) -> LiveStatus {
    let mut next = fold_statusline(prev, body, now_ms);
    if let Some(window) = window
        && let Some(tokens) = body
            .pointer("/context_window/total_input_tokens")
            .and_then(Value::as_u64)
    {
        let model_window = body
            .pointer("/context_window/context_window_size")
            .and_then(Value::as_u64);
        let effective = model_window.map_or(window, |size| size.min(window));
        if effective > 0 {
            next.context_pct = Some((tokens as f64 * 100.0 / effective as f64).round().clamp(0.0, 100.0) as u8);
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    macro_rules! fixture {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/claude/2.1.302/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    /// A body recorded from 2.1.358 (#797).
    macro_rules! asked {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/claude/2.1.358/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    /// #797: the plan to approve is a permission request of its own tool, and its notification comes six seconds later.
    #[test]
    fn a_plan_to_approve_says_so_until_its_answer() {
        let fold = |prev: Option<&LiveStatus>, body: Value, at| fold_event(prev, &body, at).unwrap();
        let written = fold(None, asked!("PreToolUse-plan"), 1);
        assert_eq!(
            (written.state, written.phrase.as_str()),
            (LiveState::Working, "Working")
        );
        let plan = fold(Some(&written), asked!("PermissionRequest-plan"), 2);
        let says = |live: &LiveStatus| (live.state, live.phrase.clone(), live.detail.clone(), live.since_ms);
        let waits = (LiveState::NeedsPermission, "Has a Plan to Approve".to_string(), None, 2);
        assert_eq!(says(&plan), waits);
        for notification in [asked!("Notification-plan"), asked!("Notification-permission")] {
            assert_eq!(says(&fold(Some(&plan), notification, 3)), waits);
        }
        let approved = fold(Some(&plan), asked!("PostToolUse-plan"), 4);
        assert_eq!(
            (approved.state, approved.phrase.as_str()),
            (LiveState::Working, "Thinking")
        );
        // The request never reached StackADE: the notification's own words tell of it.
        let told = fold(Some(&written), asked!("Notification-plan"), 3);
        assert_eq!(
            (told.state, told.phrase.as_str()),
            (LiveState::NeedsPermission, "Has a Plan to Approve")
        );
        // Any other prompt's is a tool's, as before.
        let other = fold(Some(&written), asked!("Notification-permission"), 3);
        assert_eq!(other.phrase, "Wants to Use a Tool");
    }

    #[test]
    fn the_question_of_2_1_358_reads_as_a_question() {
        let asks = fold_event(None, &asked!("PreToolUse-question"), 1).unwrap();
        let request = fold_event(Some(&asks), &asked!("PermissionRequest-question"), 2).unwrap();
        let noticed = fold_event(Some(&request), &asked!("Notification-permission"), 3).unwrap();
        for live in [asks, request, noticed] {
            assert_eq!(
                (live.state, live.phrase.as_str(), live.since_ms),
                (LiveState::NeedsQuestion, "Has a Question", 1)
            );
        }
    }

    #[test]
    fn statusline_uses_the_compact_window() {
        let body = fixture!("statusline");
        assert_eq!(
            fold_statusline_with_window(None, &body, 1, Some(300_000)).context_pct,
            Some(19)
        );
        assert_eq!(fold_statusline_with_window(None, &body, 1, None).context_pct, Some(6));
    }

    #[test]
    fn statusline_uses_the_smaller_model_window() {
        let mut body = fixture!("statusline");
        body["context_window"]["context_window_size"] = json!(200000);
        assert_eq!(
            fold_statusline_with_window(None, &body, 1, Some(300_000)).context_pct,
            Some(29)
        );
    }

    #[test]
    fn statusline_without_input_tokens_keeps_used_percentage() {
        let body = json!({"context_window": {"used_percentage": 6}});
        assert_eq!(
            fold_statusline_with_window(None, &body, 1, Some(300_000)).context_pct,
            Some(6)
        );
    }

    #[test]
    fn statusline_rounds_and_clamps_with_no_model_window() {
        for (tokens, want) in [(0, 0), (59500, 20), (400000, 100)] {
            let body = json!({"context_window": {"total_input_tokens": tokens}});
            assert_eq!(
                fold_statusline_with_window(None, &body, 1, Some(300_000)).context_pct,
                Some(want)
            );
        }
    }

    #[test]
    fn mode_of_maps_every_documented_value() {
        let of = |v: Value| mode_of(&json!({ "permission_mode": v }));
        assert_eq!(of(json!("default")), Some(SessionMode::Manual));
        assert_eq!(of(json!("manual")), Some(SessionMode::Manual));
        assert_eq!(of(json!("plan")), Some(SessionMode::Plan));
        assert_eq!(of(json!("acceptEdits")), Some(SessionMode::AutoEdit));
        assert_eq!(of(json!("auto")), Some(SessionMode::FullAuto));
        assert_eq!(of(json!("bypassPermissions")), Some(SessionMode::Bypass));
        assert_eq!(of(json!("dontAsk")), Some(SessionMode::DontAsk));
        assert_eq!(of(json!("somethingNew")), None);
        assert_eq!(of(json!(3)), None);
        assert_eq!(mode_of(&json!({})), None);
    }

    // A subagent's own events report its mode, which a custom agent can set for itself; the row follows the session's.
    #[test]
    fn mode_of_skips_a_subagents_own_events() {
        let sub = json!({ "permission_mode": "plan", "agent_id": "a1", "hook_event_name": "PreToolUse" });
        assert_eq!(mode_of(&sub), None);
    }

    fn fold(prev: Option<&LiveStatus>, body: &Value) -> LiveStatus {
        fold_event(prev, body, 1_000).expect("a status event")
    }

    #[test]
    fn session_start_is_idle() {
        let s = fold(None, &fixture!("SessionStart"));
        assert_eq!(s.state, LiveState::Idle);
        assert_eq!(s.phrase, "");
    }

    #[test]
    fn a_prompt_is_working() {
        let s = fold(None, &fixture!("UserPromptSubmit"));
        assert_eq!(s.state, LiveState::Working);
        assert_eq!(s.phrase, "Thinking");
    }

    fn pre_tool(tool: &str, input: Value) -> Value {
        json!({"hook_event_name":"PreToolUse","tool_name":tool,"tool_input":input})
    }

    #[test]
    fn a_shell_tool_names_the_tool_never_its_command() {
        let s = fold(None, &fixture!("PreToolUse"));
        assert_eq!(s.state, LiveState::Working);
        assert_eq!(s.phrase, "Running Bash");
        let ps = pre_tool("PowerShell", json!({"command":"Get-ChildItem"}));
        assert_eq!(fold(None, &ps).phrase, "Running PowerShell");
        // Without its input it is still the same tool.
        assert_eq!(fold(None, &pre_tool("Bash", json!({}))).phrase, "Running Bash");
    }

    #[test]
    fn file_tools_say_file_never_its_name() {
        for tool in ["Edit", "Write", "MultiEdit", "NotebookEdit"] {
            let edit = pre_tool(tool, json!({"file_path":"src/auth.ts"}));
            assert_eq!(fold(None, &edit).phrase, "Editing File", "{tool}");
        }
        let read = pre_tool("Read", json!({"file_path":"a.rs"}));
        assert_eq!(fold(None, &read).phrase, "Reading File");
        assert_eq!(fold(None, &pre_tool("Read", json!({}))).phrase, "Reading File");
    }

    // The row leaves the command and the file out; `detail` keeps them for the permission lane.
    #[test]
    fn the_command_or_file_goes_in_detail_never_the_phrase() {
        let pre = fold(None, &fixture!("PreToolUse"));
        assert_eq!(pre.detail.as_deref(), Some("echo marshell-spike-s10"));
        assert!(!pre.phrase.contains("marshell-spike"), "{}", pre.phrase);
        let cmd = format!("{}\nsecond", "x".repeat(250));
        let long = fold(None, &pre_tool("PowerShell", json!({ "command": cmd })));
        assert_eq!(long.detail, Some(format!("{}…", "x".repeat(200))));
        let edit = fold(None, &pre_tool("Edit", json!({"file_path":"src/auth.ts"})));
        assert_eq!(edit.detail.as_deref(), Some("src/auth.ts"));
        assert_eq!(
            fold(None, &pre_tool("Read", json!({"file_path":"a.rs"})))
                .detail
                .as_deref(),
            Some("a.rs")
        );
        assert_eq!(
            fold(None, &pre_tool("WebFetch", json!({"url":"https://x"}))).detail,
            None
        );
        // A permission asks about the same command, and keeps it until the phrase moves on.
        let asked = fold(None, &fixture!("PermissionRequest"));
        assert_eq!(asked.detail.as_deref(), Some("python -c \"print(4242)\""));
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
        assert_eq!(fold(Some(&pre), &n).detail, pre.detail);
        let post = json!({"hook_event_name":"PostToolUse","tool_name":"Bash"});
        assert_eq!(fold(Some(&pre), &post).detail, pre.detail);
        assert_eq!(fold(Some(&fold(Some(&pre), &n)), &post).detail, None);
        assert_eq!(fold(Some(&pre), &fixture!("Stop")).detail, None);
        assert_eq!(fold(Some(&pre), &fixture!("UserPromptSubmit")).detail, None);
    }

    #[test]
    fn the_other_known_tools_have_their_own_phrase() {
        for (tool, phrase) in [
            ("Grep", "Searching Files"),
            ("Glob", "Searching Files"),
            ("WebFetch", "Fetching Web Page"),
            ("WebSearch", "Searching the Web"),
            ("Task", "Running Subagent"),
            ("Agent", "Running Subagent"),
        ] {
            assert_eq!(fold(None, &pre_tool(tool, json!({}))).phrase, phrase, "{tool}");
        }
    }

    /// `fold`, with the configured name of the MCP server the body's tool belongs to.
    fn fold_mcp(prev: Option<&LiveStatus>, body: &Value, server: Option<&str>) -> LiveStatus {
        fold_event_with(prev, body, 1_000, server).expect("a status event")
    }

    // The row names the server as it is configured, never the tool name's mangled middle.
    #[test]
    fn an_mcp_tool_names_its_server_as_configured() {
        let mcp = pre_tool("mcp__context7__query-docs", json!({}));
        assert_eq!(fold_mcp(None, &mcp, Some("context7")).phrase, "Using context7");
        let plugin = pre_tool("mcp__plugin_gh_github__create_issue", json!({}));
        assert_eq!(fold_mcp(None, &plugin, Some("github")).phrase, "Using github");
        let spaced = pre_tool("mcp__My_Server__search", json!({}));
        assert_eq!(fold_mcp(None, &spaced, Some("My Server")).phrase, "Using My Server");
    }

    // A server that wasn't found (a claude.ai connector is in no file) is never named from the tool's name.
    #[test]
    fn an_mcp_tool_whose_server_is_not_found_uses_a_tool() {
        for tool in [
            "mcp__claude_ai_Gmail__search",
            "mcp__plugin_gh_github__create_issue",
            "mcp__My_Server__search",
            "mcp__context7__query-docs",
        ] {
            let body = pre_tool(tool, json!({}));
            assert_eq!(fold_mcp(None, &body, None).phrase, "Using a Tool", "{tool}");
            assert_eq!(fold(None, &body).phrase, "Using a Tool", "{tool}");
        }
        let asked =
            json!({"hook_event_name":"PermissionRequest","tool_name":"mcp__claude_ai_Gmail__search","tool_input":{}});
        assert_eq!(fold_mcp(None, &asked, None).phrase, "Wants to Use a Tool");
        let asked =
            json!({"hook_event_name":"PermissionRequest","tool_name":"mcp__plugin_gh_github__x","tool_input":{}});
        assert_eq!(fold_mcp(None, &asked, Some("github")).phrase, "Wants to Use github");
    }

    #[test]
    fn an_unknown_tool_is_working() {
        for tool in ["SomethingNew", "mcp__", "mcp____x"] {
            assert_eq!(fold(None, &pre_tool(tool, json!({}))).phrase, "Working", "{tool}");
        }
        assert_eq!(fold(None, &json!({"hook_event_name":"PreToolUse"})).phrase, "Working");
    }

    #[test]
    fn post_tool_use_keeps_the_phrase_and_since() {
        let pre = fold_event(None, &fixture!("PreToolUse"), 1_000).unwrap();
        let post = fold_event(Some(&pre), &fixture!("PostToolUse"), 5_000).unwrap();
        assert_eq!(post.state, LiveState::Working);
        assert_eq!(post.phrase, pre.phrase);
        assert_eq!(post.since_ms, 1_000);
        let batch = fold_event(Some(&post), &fixture!("PostToolBatch"), 6_000).unwrap();
        assert_eq!(batch.since_ms, 1_000);
    }

    #[test]
    fn since_changes_with_the_state() {
        let idle = fold_event(None, &fixture!("SessionStart"), 1_000).unwrap();
        let working = fold_event(Some(&idle), &fixture!("UserPromptSubmit"), 2_000).unwrap();
        assert_eq!(working.since_ms, 2_000);
    }

    #[test]
    fn a_permission_request_needs_you() {
        let s = fold(None, &fixture!("PermissionRequest"));
        assert_eq!(s.state, LiveState::NeedsPermission);
        assert_eq!(s.phrase, "Wants to Run Bash");
        let asks = |tool: &str| {
            let body = json!({"hook_event_name":"PermissionRequest","tool_name":tool,"tool_input":{}});
            fold(None, &body).phrase
        };
        assert_eq!(asks("PowerShell"), "Wants to Run PowerShell");
        assert_eq!(asks("Write"), "Wants to Edit File");
        assert_eq!(asks("Read"), "Wants to Read File");
        assert_eq!(asks("Glob"), "Wants to Search Files");
        assert_eq!(asks("WebFetch"), "Wants to Fetch Web Page");
        assert_eq!(asks("WebSearch"), "Wants to Search the Web");
        assert_eq!(asks("Task"), "Wants to Run Subagent");
        assert_eq!(asks("mcp__context7__query-docs"), "Wants to Use a Tool");
        let mcp =
            json!({"hook_event_name":"PermissionRequest","tool_name":"mcp__context7__query-docs","tool_input":{}});
        assert_eq!(fold_mcp(None, &mcp, Some("context7")).phrase, "Wants to Use context7");
        assert_eq!(asks("SomethingNew"), "Wants to Use a Tool");
    }

    /// Claude Code sends no event for the person's yes, so a second request finds the row still asking the first. Its
    /// `permission_prompt` notification, seconds later, is the same wait.
    #[test]
    fn a_second_permission_request_is_a_new_wait() {
        let first = fold_event(None, &fixture!("PermissionRequest"), 1_000).unwrap();
        let second = fold_event(Some(&first), &fixture!("PermissionRequest"), 2_000).unwrap();
        assert_eq!((second.state, second.since_ms), (LiveState::NeedsPermission, 2_000));
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
        assert_eq!(fold_event(Some(&second), &n, 8_000).unwrap().since_ms, 2_000);
    }

    #[test]
    fn an_idle_notification_is_idle() {
        let working = fold(None, &fixture!("UserPromptSubmit"));
        let s = fold(Some(&working), &fixture!("Notification"));
        assert_eq!(s.state, LiveState::Idle);
    }

    #[test]
    fn a_permission_notification_needs_you() {
        let pre = fold(None, &fixture!("PreToolUse"));
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt","message":"x"});
        let s = fold(Some(&pre), &n);
        assert_eq!(s.state, LiveState::NeedsPermission);
        assert_eq!(s.since_ms, 1_000);
    }

    #[test]
    fn idle_prompt_keeps_done_and_its_time() {
        let done = fold_event(None, &fixture!("Stop"), 1_000).unwrap();
        let idle = json!({"hook_event_name":"Notification","notification_type":"idle_prompt"});
        let s = fold_event(Some(&done), &idle, 61_000).unwrap();
        assert_eq!(s.state, LiveState::Done);
        assert_eq!(s.phrase, "Done");
        assert_eq!(s.since_ms, 1_000);
        assert_eq!(s, done);
    }

    #[test]
    fn idle_prompt_keeps_a_wait_for_subagents() {
        let mut waiting = blank(1_000);
        waiting.state = LiveState::Working;
        waiting.phrase = WAITING_PHRASE.to_string();
        let idle = json!({"hook_event_name":"Notification","notification_type":"idle_prompt"});
        let s = fold_event(Some(&waiting), &idle, 61_000).unwrap();
        assert_eq!(s.state, LiveState::Working);
        assert_eq!(s.phrase, WAITING_PHRASE);
        assert_eq!(s, waiting);
    }

    #[test]
    fn idle_prompt_ends_a_stuck_turn() {
        let pre = fold(None, &fixture!("PreToolUse"));
        let idle = json!({"hook_event_name":"Notification","notification_type":"idle_prompt"});
        let s = fold(Some(&pre), &idle);
        assert_eq!(s.state, LiveState::Idle);
        assert_eq!(s.phrase, "");
    }

    #[test]
    fn a_permission_prompt_says_what_it_wants_to_run() {
        let pre = fold(None, &fixture!("PreToolUse"));
        let bash = json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"npm test"}});
        let pre = fold(Some(&pre), &bash);
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt","message":"x"});
        let s = fold(Some(&pre), &n);
        assert_eq!(s.state, LiveState::NeedsPermission);
        assert_eq!(s.phrase, "Wants to Run Bash");
    }

    #[test]
    fn a_permission_prompt_says_what_it_wants_to_edit_read_or_use() {
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
        let asks = |tool: Value| fold(Some(&fold(None, &tool)), &n).phrase;
        assert_eq!(
            asks(pre_tool("PowerShell", json!({"command":"ls"}))),
            "Wants to Run PowerShell"
        );
        assert_eq!(
            asks(pre_tool("Edit", json!({"file_path":"src/auth.ts"}))),
            "Wants to Edit File"
        );
        assert_eq!(
            asks(pre_tool("Read", json!({"file_path":"a.rs"}))),
            "Wants to Read File"
        );
        assert_eq!(asks(pre_tool("Grep", json!({}))), "Wants to Search Files");
        assert_eq!(asks(pre_tool("WebFetch", json!({}))), "Wants to Fetch Web Page");
        assert_eq!(asks(pre_tool("WebSearch", json!({}))), "Wants to Search the Web");
        assert_eq!(asks(pre_tool("Task", json!({}))), "Wants to Run Subagent");
        let docs = fold_mcp(None, &pre_tool("mcp__docs__search", json!({})), Some("docs"));
        assert_eq!(fold(Some(&docs), &n).phrase, "Wants to Use docs");
        assert_eq!(asks(pre_tool("mcp__docs__search", json!({}))), "Wants to Use a Tool");
        assert_eq!(asks(pre_tool("SomethingNew", json!({}))), "Wants to Use a Tool");
        let prompt = json!({"hook_event_name":"UserPromptSubmit"});
        assert_eq!(asks(prompt), "Wants to Use a Tool");
        assert_eq!(fold(None, &n).phrase, "Wants to Use a Tool");
    }

    #[test]
    fn a_permission_prompt_after_a_permission_request_keeps_its_phrase() {
        let asked = fold(None, &fixture!("PermissionRequest"));
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
        assert_eq!(fold(Some(&asked), &n).phrase, asked.phrase);
    }

    #[test]
    fn the_tool_result_after_a_question_or_a_permission_is_working_again() {
        let q = json!({"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[]}});
        let post = json!({"hook_event_name":"PostToolUse","tool_name":"AskUserQuestion"});
        let s = fold(Some(&fold(None, &q)), &post);
        assert_eq!((s.state, s.phrase.as_str()), (LiveState::Working, "Thinking"));
        let bash = json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"npm test"}});
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
        let asked = fold(Some(&fold(None, &bash)), &n);
        let s = fold(
            Some(&asked),
            &json!({"hook_event_name":"PostToolUse","tool_name":"Bash"}),
        );
        assert_eq!((s.state, s.phrase.as_str()), (LiveState::Working, "Thinking"));
    }

    #[test]
    fn ask_user_question_needs_you() {
        let q = json!({"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[]}});
        let s = fold(None, &q);
        assert_eq!(s.state, LiveState::NeedsQuestion);
        assert_eq!(s.phrase, "Has a Question");
    }

    /// Claude Code sends its own question as a permission request too, and may send the notification of one: all are the
    /// one question, and one wait.
    #[test]
    fn a_question_that_comes_as_a_permission_request_is_the_same_question() {
        let mut body =
            json!({"hook_event_name":"PreToolUse","tool_name":"AskUserQuestion","tool_input":{"questions":[]}});
        let asked = fold_event(None, &body, 1_000).unwrap();
        body["hook_event_name"] = "PermissionRequest".into();
        assert_eq!(fold_event(Some(&asked), &body, 1_050).unwrap(), asked);
        assert_eq!(fold_event(None, &body, 1_000).unwrap(), asked, "alone");
        let n = json!({"hook_event_name":"Notification","notification_type":"permission_prompt"});
        assert_eq!(fold_event(Some(&asked), &n, 7_000).unwrap(), asked);
    }

    #[test]
    fn another_notification_keeps_the_status() {
        let pre = fold(None, &fixture!("PreToolUse"));
        let n = json!({"hook_event_name":"Notification","notification_type":"auth_success"});
        assert_eq!(fold(Some(&pre), &n), pre);
    }

    #[test]
    fn stop_is_done_with_a_recap() {
        let s = fold_event(None, &fixture!("Stop"), 7_000).unwrap();
        assert_eq!(s.state, LiveState::Done);
        assert_eq!(s.phrase, "Done");
        let recap = s.recap.expect("a recap");
        assert!(recap.text.starts_with("I ran `echo marshell-spike-s10`"));
        assert_eq!(recap.at_ms, 7_000);
    }

    #[test]
    fn a_stop_without_a_message_keeps_the_last_recap() {
        let first = fold(None, &fixture!("Stop"));
        let empty = json!({"hook_event_name":"Stop","last_assistant_message":""});
        let s = fold_event(Some(&first), &empty, 9_000).unwrap();
        assert_eq!(s.recap, first.recap);
        let none = fold(None, &empty);
        assert_eq!(none.recap, None);
    }

    #[test]
    fn a_long_recap_keeps_its_first_line_and_200_chars() {
        let msg = format!("\n{}\nmore", "y".repeat(250));
        let s = fold(None, &json!({"hook_event_name":"Stop","last_assistant_message":msg}));
        assert_eq!(s.recap.unwrap().text, format!("{}…", "y".repeat(200)));
    }

    #[test]
    fn session_end_is_ended() {
        let working = fold(None, &fixture!("UserPromptSubmit"));
        let s = fold(Some(&working), &fixture!("SessionEnd"));
        assert_eq!(s.state, LiveState::Ended);
        assert_eq!(s.phrase, "Ended");
    }

    #[test]
    fn session_start_after_session_end_is_idle_again() {
        let working = fold(None, &fixture!("UserPromptSubmit"));
        let ended = fold(Some(&working), &fixture!("SessionEnd"));
        assert_eq!(ended.state, LiveState::Ended);
        let s = fold(Some(&ended), &fixture!("SessionStart"));
        assert_eq!((s.state, s.phrase.as_str()), (LiveState::Idle, ""));
    }

    #[test]
    fn events_without_status_say_nothing() {
        assert_eq!(fold_event(None, &fixture!("InstructionsLoaded"), 1), None);
        assert_eq!(fold_event(None, &fixture!("MessageDisplay"), 1), None);
        assert_eq!(fold_event(None, &json!({"hook_event_name":"Nope"}), 1), None);
        assert_eq!(fold_event(None, &json!({"no":"name"}), 1), None);
    }

    #[test]
    fn an_event_keeps_the_status_lines_numbers() {
        let line = fold_statusline(None, &fixture!("statusline"), 1);
        let s = fold(Some(&line), &fixture!("UserPromptSubmit"));
        assert_eq!(s.context_pct, Some(6));
        assert_eq!(s.model.as_deref(), Some("Opus 5.5"));
    }

    #[test]
    fn the_status_line_fills_model_effort_and_rings() {
        let s = fold_statusline(None, &fixture!("statusline"), 1);
        assert_eq!(s.state, LiveState::Idle);
        assert_eq!(s.phrase, "");
        assert_eq!(s.model.as_deref(), Some("Opus 5.5"));
        assert_eq!(s.effort.as_deref(), Some("high"));
        assert_eq!(s.context_pct, Some(6));
        assert_eq!(s.five_hour_pct, Some(7));
        assert_eq!(s.seven_day_pct, Some(32));
    }

    #[test]
    fn the_status_line_gives_when_the_five_hour_window_resets() {
        let s = fold_statusline(None, &fixture!("statusline"), 1);
        assert_eq!(s.five_hour_resets_at, Some(1792357200));
    }

    #[test]
    fn a_missing_or_odd_reset_time_is_unknown() {
        let s = fold_statusline(None, &json!({"rate_limits":{"five_hour":{"used_percentage":7}}}), 1);
        assert_eq!(s.five_hour_resets_at, None);
        let s = fold_statusline(None, &json!({"rate_limits":{"five_hour":{"resets_at":"soon"}}}), 1);
        assert_eq!(s.five_hour_resets_at, None);
        let full = fold_statusline(None, &fixture!("statusline"), 1);
        assert_eq!(fold_statusline(Some(&full), &json!({}), 2).five_hour_resets_at, None);
    }

    #[test]
    fn the_status_line_keeps_state_phrase_and_recap() {
        let done = fold(None, &fixture!("Stop"));
        let s = fold_statusline(Some(&done), &fixture!("statusline"), 99);
        assert_eq!(s.state, LiveState::Done);
        assert_eq!(s.phrase, done.phrase);
        assert_eq!(s.recap, done.recap);
        assert_eq!(s.since_ms, done.since_ms);
    }

    #[test]
    fn missing_or_odd_percentages_are_unknown_or_clamped() {
        let s = fold_statusline(None, &json!({"context_window":{"used_percentage":140}}), 1);
        assert_eq!(s.context_pct, Some(100));
        assert_eq!(s.five_hour_pct, None);
        let s = fold_statusline(
            None,
            &json!({"context_window":{"used_percentage":null},"rate_limits":{"five_hour":{"used_percentage":-3}}}),
            1,
        );
        assert_eq!(s.context_pct, None);
        assert_eq!(s.five_hour_pct, Some(0));
        let s = fold_statusline(None, &json!({"context_window":{"used_percentage":"6"}}), 1);
        assert_eq!(s.context_pct, None);
        let s = fold_statusline(None, &json!({"context_window":{"used_percentage":69.6}}), 1);
        assert_eq!(s.context_pct, Some(70));
    }

    #[test]
    fn each_status_line_replaces_the_last_ones_numbers() {
        // A status line is a whole snapshot: a field it leaves out is unknown now, not its old value.
        let full = fold_statusline(None, &fixture!("statusline"), 1);
        let s = fold_statusline(Some(&full), &json!({}), 2);
        assert_eq!(s.five_hour_pct, None);
        assert_eq!(s.model, None);
    }

    #[test]
    fn ring_levels() {
        assert_eq!(ring_level(69.9), RingLevel::Green);
        assert_eq!(ring_level(70.0), RingLevel::Yellow);
        assert_eq!(ring_level(89.9), RingLevel::Yellow);
        assert_eq!(ring_level(90.0), RingLevel::Red);
    }

    macro_rules! fixture_309 {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/claude/2.1.309/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    #[test]
    fn stop_failure_is_error_with_our_line() {
        let done = fold_event(None, &fixture!("Stop"), 1_000).unwrap();
        let s = fold_event(Some(&done), &fixture_309!("StopFailure"), 5_000).unwrap();
        assert_eq!(s.state, LiveState::Error);
        assert_eq!(s.phrase, "Sign-In Failed");
        assert_eq!(s.since_ms, 5_000);
        assert_eq!(s.recap, done.recap);
    }

    #[test]
    fn stop_failure_has_a_line_for_every_known_error() {
        for (error, line) in [
            ("rate_limit", "Rate Limit Reached"),
            ("overloaded", "Claude Is Overloaded"),
            ("authentication_failed", "Sign-In Failed"),
            ("oauth_org_not_allowed", "Organization Not Allowed"),
            ("account_on_hold", "Account on Hold"),
            ("billing_error", "Billing Problem"),
            ("invalid_request", "Invalid Request"),
            ("model_not_found", "Model Not Found"),
            ("server_error", "Server Error"),
            ("max_output_tokens", "Reply Hit the Output Limit"),
            ("cloud_credential_error", "Cloud Sign-In Failed"),
        ] {
            let body = json!({"hook_event_name":"StopFailure","error":error,"last_assistant_message":"ignored"});
            assert_eq!(fold(None, &body).phrase, line, "{error}");
        }
    }

    #[test]
    fn stop_failure_with_unknown_type_uses_claudes_text() {
        let body = json!({"hook_event_name":"StopFailure","error":"new_thing","last_assistant_message":"API Error: Something new
more"});
        let s = fold(None, &body);
        assert_eq!(s.state, LiveState::Error);
        assert_eq!(s.phrase, "API Error: Something new");
    }

    #[test]
    fn stop_failure_with_no_text_says_api_error() {
        let body = json!({"hook_event_name":"StopFailure","error":"unknown"});
        assert_eq!(fold(None, &body).phrase, "API Error");
        let empty = json!({"hook_event_name":"StopFailure","error":"unknown","last_assistant_message":"  "});
        assert_eq!(fold(None, &empty).phrase, "API Error");
    }

    #[test]
    fn stackades_own_phrases_are_in_title_case() {
        assert_eq!(WAITING_PHRASE, "Waiting for Subagents");
    }

    #[test]
    fn idle_prompt_keeps_error() {
        let failed = fold_event(None, &fixture_309!("StopFailure"), 1_000).unwrap();
        let idle = json!({"hook_event_name":"Notification","notification_type":"idle_prompt"});
        let s = fold_event(Some(&failed), &idle, 61_000).unwrap();
        assert_eq!(s.state, LiveState::Error);
        assert_eq!(s.phrase, failed.phrase);
        assert_eq!(s.since_ms, failed.since_ms);
    }

    macro_rules! fixture_305 {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/claude/2.1.305/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    #[test]
    fn a_stop_with_running_background_subagents_keeps_working() {
        let working = fold(None, &fixture!("UserPromptSubmit"));
        let s = fold_event(Some(&working), &fixture_305!("Stop-background"), 7_000).unwrap();
        assert_eq!(s.state, LiveState::Working);
        assert_eq!(s.phrase, WAITING_PHRASE);
        let recap = s.recap.expect("a recap while waiting");
        assert!(
            recap
                .text
                .starts_with("I've started both Explore agents at the same time.")
        );
        assert_eq!(recap.at_ms, 7_000);
    }

    #[test]
    fn a_stop_without_running_subagents_is_done() {
        let working = fold(None, &fixture!("UserPromptSubmit"));
        for body in [
            json!({ "hook_event_name": "Stop", "background_tasks": [] }),
            json!({ "hook_event_name": "Stop", "background_tasks": [
                { "type": "subagent", "status": "completed" },
                { "type": "shell", "status": "running" },
            ] }),
            json!({ "hook_event_name": "Stop" }),
        ] {
            let s = fold(Some(&working), &body);
            assert_eq!(s.state, LiveState::Done, "{body}");
            assert_eq!(s.phrase, "Done", "{body}");
        }
    }

    // Recorded on 2.1.305: Claude ran the agent in the background, so the main Stop came while it still ran.
    #[test]
    fn a_background_subagent_outlives_the_main_stop() {
        use std::collections::BTreeSet;
        let mut set = BTreeSet::new();
        assert!(fold_subagents(&mut set, &fixture_305!("SubagentStart")));
        assert_eq!(set.len(), 1);
        assert!(!fold_subagents(&mut set, &fixture_305!("Stop-background")));
        assert_eq!(set.len(), 1);
        assert!(fold_subagents(&mut set, &fixture_305!("SubagentStop")));
        assert!(set.is_empty());
    }

    #[test]
    fn the_main_stop_keeps_only_the_subagents_it_lists_as_running() {
        use std::collections::BTreeSet;
        let mut set: BTreeSet<String> = ["a", "b", "c"].map(String::from).into();
        let stop = json!({ "hook_event_name": "Stop", "background_tasks": [
            { "id": "a", "type": "subagent", "status": "running" },
            { "id": "b", "type": "subagent", "status": "completed" },
            { "id": "s", "type": "shell", "status": "running" },
            { "id": "d", "type": "subagent", "status": "running" },
        ] });
        assert!(fold_subagents(&mut set, &stop));
        assert_eq!(set.iter().map(String::as_str).collect::<Vec<_>>(), ["a", "d"]);
        // Without the list (an older Claude Code), the main Stop clears the set.
        assert!(fold_subagents(&mut set, &json!({ "hook_event_name": "Stop" })));
        assert!(set.is_empty());
    }

    #[test]
    fn subagents_count_running_ids() {
        use std::collections::BTreeSet;
        let mut set = BTreeSet::new();
        let ev = |name: &str, id: Option<Value>| match id {
            Some(id) => json!({ "hook_event_name": name, "agent_id": id }),
            None => json!({ "hook_event_name": name }),
        };
        let ids = |s: &BTreeSet<String>| s.iter().cloned().collect::<Vec<_>>();
        assert!(fold_subagents(&mut set, &ev("SubagentStart", Some(json!("a")))));
        assert_eq!(ids(&set), ["a"]);
        assert!(fold_subagents(&mut set, &ev("SubagentStart", Some(json!("b")))));
        assert_eq!(ids(&set), ["a", "b"]);
        assert!(!fold_subagents(&mut set, &ev("SubagentStart", Some(json!("a")))));
        assert!(fold_subagents(&mut set, &ev("SubagentStop", Some(json!("a")))));
        assert_eq!(ids(&set), ["b"]);
        assert!(!fold_subagents(&mut set, &ev("SubagentStop", Some(json!("zzz")))));
        assert!(!fold_subagents(&mut set, &ev("PreToolUse", Some(json!("q")))));
        // No agent_id, or one that is not a string: nothing changes.
        for bad in [None, Some(json!(7)), Some(json!(null))] {
            assert!(!fold_subagents(&mut set, &ev("SubagentStart", bad.clone())));
            assert!(!fold_subagents(&mut set, &ev("SubagentStop", bad)));
        }
        assert_eq!(ids(&set), ["b"]);
        assert!(fold_subagents(&mut set, &ev("Stop", None)));
        assert!(set.is_empty());
        assert!(!fold_subagents(&mut set, &ev("Stop", None)));
        fold_subagents(&mut set, &ev("SubagentStart", Some(json!("c"))));
        assert!(fold_subagents(&mut set, &ev("SessionEnd", None)));
        assert!(set.is_empty());
    }
}
