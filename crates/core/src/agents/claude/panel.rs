//! The plan in Claude Code's side panel (#798): from 2.1.346 `/plan`, or a plan asked for in plain words, opens it beside a
//! full-screen conversation, and it waits there for its "[ Start ]". No event tells of that wait. What tells it is the
//! turn: one whose last file is the panel's own plan, and which wrote no other, left a plan to start
//! (`docs/research/2026-12-31-claude-code-waits.md`). `registry::plan` keeps what a turn wrote; here is what one event says
//! of it, from its paths and ids alone, never from the plan's text or the person's message.
//!
//! A file that isn't known to be that plan is another one, and raises no wait. What may have written one unseen (a command,
//! a tool that isn't known) counts against the plan only after the plan's last write.

use crate::agents::common::str_at;
use serde_json::Value;
use std::hash::{DefaultHasher, Hash, Hasher};

/// What a row says of a turn that left a plan in the panel.
pub const PLAN_TO_START: &str = "Has a Plan to Start";

/// What an event says of the turn's writing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrote {
    /// The person's message, which starts a turn.
    Message,
    /// The session started or ended.
    Session,
    /// The conversation was compacted.
    Compacted,
    /// The session itself wrote the panel's plan, or changed it.
    Plan,
    /// Another file, or any by a subagent: none was seen to write the plan (the probe of 2026-12-31 had none).
    File,
    /// A command, or another tool that isn't known to write nothing. Its events don't say which files it wrote.
    Unknown,
    /// An event of the turn that says nothing of a file.
    Nothing,
}

/// The turn an event belongs to: Claude Code gives each message, and each line run with `!`, a `prompt_id` of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    session: Option<String>,
    prompt: Option<String>,
}

impl Turn {
    /// None for a subagent's event: it may outlive the turn that started it, and none is recorded that says of which it is.
    pub fn of(body: &Value) -> Option<Self> {
        let text = |pointer| str_at(body, pointer).map(String::from);
        body.get("agent_id").is_none().then(|| Self {
            session: text("/session_id"),
            prompt: text("/prompt_id"),
        })
    }

    /// Whether it is a turn of `session`.
    pub fn is_of(&self, session: Option<&str>) -> bool {
        self.session.as_deref() == session
    }
}

/// The tools known to write no file themselves; one that isn't here counts as a command. A subagent's own calls, and what a
/// skill has Claude do, have events of their own.
const WRITE_NOTHING: [&str; 19] = [
    "Agent",
    "AskUserQuestion",
    "Glob",
    "Grep",
    "LS",
    "LSP",
    "ListMcpResourcesTool",
    "Read",
    "ReadMcpResourceTool",
    "Skill",
    "Task",
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
    "WebFetch",
    "WebSearch",
];

/// What hook event `body` says of the turn's writing. None for an event of no turn, or one that may be another turn's (a
/// notification, a subagent's end).
pub fn wrote(body: &Value) -> Option<Wrote> {
    let event = str_at(body, "/hook_event_name")?;
    let subagents = body.get("agent_id").is_some();
    match event {
        "PreToolUse" | "PostToolUse" => {}
        _ if subagents => return None,
        "UserPromptSubmit" => return Some(Wrote::Message),
        "SessionStart" if body["source"] == "compact" => return Some(Wrote::Compacted),
        "SessionStart" | "SessionEnd" => return Some(Wrote::Session),
        "Stop" => return Some(Wrote::Nothing),
        _ => return None,
    }
    let ran = event == "PostToolUse";
    Some(match str_at(body, "/tool_name") {
        // One that was refused or failed wrote nothing, and has no result.
        Some("Write" | "Edit" | "MultiEdit" | "NotebookEdit") if !ran => Wrote::Nothing,
        Some("Write" | "Edit" | "MultiEdit") if !subagents && is_of_the_plan(body) => Wrote::Plan,
        Some("Write" | "Edit" | "MultiEdit" | "NotebookEdit") => Wrote::File,
        Some(tool) if WRITE_NOTHING.contains(&tool) => Wrote::Nothing,
        // Also when it only starts: one that is cut short may have written, and has no result.
        _ => Wrote::Unknown,
    })
}

/// Whether the file that tool event `body` is about is the plan of the panel of the session it names:
/// `<config folder>/plans/<session id>-drafts/plan-for-review.md`. Claude Code keeps the conversation the event names at
/// `<config folder>/projects/<project>/<session id>.jsonl`, so the folder is the one that very session uses, with a
/// `CLAUDE_CONFIG_DIR` of its own and in a WSL tab too. Regular plan mode writes `plans/<words>.md`. A path that doesn't
/// match as text (a link, a drive under another name, plans kept elsewhere) is no plan.
fn is_of_the_plan(body: &Value) -> bool {
    let plan = || {
        let session = str_at(body, "/session_id")?;
        let file = str_at(body, "/tool_response/filePath").or_else(|| str_at(body, "/tool_input/file_path"))?;
        let conversation = Parts::of(str_at(body, "/transcript_path")?)?;
        let [home @ .., projects, _, name] = conversation.parts.as_slice() else {
            return None;
        };
        let own = *projects == conversation.fold("projects") && *name == conversation.fold(&format!("{session}.jsonl"));
        let mut plan = home.to_vec();
        let below = ["plans", &format!("{session}-drafts"), "plan-for-review.md"];
        plan.extend(below.map(|part| conversation.fold(part)));
        let file = Parts::of(file)?;
        Some(own && file.windows == conversation.windows && file.parts == plan)
    };
    plan().unwrap_or(false)
}

/// Whether tool input `input` is about a file kept where a panel keeps its plan, whichever session's it is. For what must
/// not keep a plan's text and doesn't read the session: the stuck check may only read the call itself
/// (`status::NEEDED`). It never says that a turn left a plan.
pub(super) fn is_kept_as_a_plan(input: &Value) -> bool {
    let Some(file) = str_at(input, "/file_path").and_then(Parts::of) else {
        return false;
    };
    matches!(
        file.parts.as_slice(),
        [.., plans, drafts, name] if plans == "plans" && drafts.ends_with("-drafts") && name == "plan-for-review.md"
    )
}

/// What stands for tool input `input` where it is kept to know its call again and is about a plan's file, whose text is kept
/// nowhere: a fingerprint of the whole input, in whichever order its fields come. None for every other input. From the
/// input alone, so a call's request and its result, whose events differ beside it, have the same one.
pub fn plan_fingerprint(input: &Value) -> Option<String> {
    is_kept_as_a_plan(input).then(|| {
        let mut input = input.clone();
        input.sort_all_objects();
        let mut hasher = DefaultHasher::new();
        input.to_string().hash(&mut hasher);
        format!("plan {:x}", hasher.finish())
    })
}

/// An absolute path in its parts, with the root as the first. A Windows path takes both separators and any case.
struct Parts {
    windows: bool,
    parts: Vec<String>,
}

impl Parts {
    /// None for a relative path, and for one with `.` or `..` in it, whose parts don't say where it leads.
    fn of(path: &str) -> Option<Self> {
        let bytes = path.as_bytes();
        let drive = bytes.first().is_some_and(u8::is_ascii_alphabetic) && bytes.get(1) == Some(&b':');
        let share = path.starts_with(r"\\");
        if !(drive || share || path.starts_with('/')) {
            return None;
        }
        let windows = drive || share;
        // A drive's own name is its first part.
        let root = if drive { vec![] } else { vec![path[..1].to_string()] };
        let mut parts = Self { windows, parts: root };
        for part in path.split(|c| c == '/' || (windows && c == '\\')) {
            match part {
                "" => {}
                "." | ".." => return None,
                part => parts.parts.push(parts.fold(part)),
            }
        }
        Some(parts)
    }

    fn fold(&self, part: &str) -> String {
        if self.windows {
            part.to_lowercase()
        } else {
            part.to_string()
        }
    }
}

/// Takes the plan's text out of tool event `body` where it is of the panel's plan, so nothing that is kept or logged has
/// it. The path and the ids stay.
pub fn strip_plan_text(body: &mut Value) {
    if !is_of_the_plan(body) {
        return;
    }
    for (part, keeps) in [
        ("tool_input", &["file_path"][..]),
        ("tool_response", &["filePath", "type"]),
    ] {
        match body.get_mut(part) {
            Some(Value::Object(fields)) => fields.retain(|key, _| keeps.contains(&key.as_str())),
            Some(other) => *other = Value::Null,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A body recorded from 2.1.358 beside the panel.
    macro_rules! recorded {
        ($name:literal) => {
            serde_json::from_str::<Value>(include_str!(concat!(
                "../../../tests/fixtures/claude/2.1.358/",
                $name,
                ".json"
            )))
            .unwrap()
        };
    }

    #[test]
    fn a_turns_recorded_events_say_what_it_wrote() {
        for (body, says) in [
            (recorded!("UserPromptSubmit-panel"), Some(Wrote::Message)),
            (recorded!("PreToolUse-panel-bash"), Some(Wrote::Unknown)),
            (recorded!("PostToolUse-panel-bash"), Some(Wrote::Unknown)),
            (recorded!("PreToolUse-panel"), Some(Wrote::Nothing)),
            (recorded!("PostToolUse-panel"), Some(Wrote::Plan)),
            (recorded!("PostToolUse-panel-edit"), Some(Wrote::Plan)),
            (recorded!("PostToolUse-panel-ticks"), Some(Wrote::Plan)),
            (recorded!("PostToolUse-panel-file"), Some(Wrote::File)),
            (recorded!("PostToolUse-plan-mode-file"), Some(Wrote::File)),
            (recorded!("Stop-panel"), Some(Wrote::Nothing)),
            (recorded!("Notification-panel-idle"), None),
            (recorded!("SubagentStop-panel"), None),
            (recorded!("SessionEnd-panel-clear"), Some(Wrote::Session)),
            (recorded!("SessionStart-panel-clear"), Some(Wrote::Session)),
        ] {
            assert_eq!(wrote(&body), says, "{body}");
        }
    }

    /// The panel's plan is told by its path and the session's id: also in WSL and in a config folder of its own, with
    /// either separator and any case on Windows alone. What doesn't match is another file.
    #[test]
    fn the_panels_plan_is_the_one_beside_the_sessions_own_conversation() {
        for (conversation, file, own) in [
            (
                r"C:\c\projects\p\s1.jsonl",
                r"C:\c\plans\s1-drafts\plan-for-review.md",
                true,
            ),
            (
                r"C:\c\projects\p\s1.jsonl",
                "c:/C/plans/S1-drafts/plan-for-review.md",
                true,
            ),
            (
                r"\\srv\h\projects\p\s1.jsonl",
                r"\\srv\h\plans\s1-drafts\plan-for-review.md",
                true,
            ),
            (
                "/home/u/.claude/projects/p/s1.jsonl",
                "/home/u/.claude/plans/s1-drafts/plan-for-review.md",
                true,
            ),
            ("/projects/p/s1.jsonl", "/plans/s1-drafts/plan-for-review.md", true),
            // Linux tells a capital letter apart, and a backslash is part of a name.
            (
                "/home/u/.claude/projects/p/s1.jsonl",
                "/home/U/.claude/plans/s1-drafts/plan-for-review.md",
                false,
            ),
            (
                "/home/u/.claude/projects/p/s1.jsonl",
                r"/home/u/.claude\plans\s1-drafts\plan-for-review.md",
                false,
            ),
            // Another session's, another config folder's, and plan mode's own.
            (
                r"C:\c\projects\p\s1.jsonl",
                r"C:\c\plans\s2-drafts\plan-for-review.md",
                false,
            ),
            (
                r"C:\c\projects\p\s1.jsonl",
                r"C:\d\plans\s1-drafts\plan-for-review.md",
                false,
            ),
            (
                r"C:\c\projects\p\s1.jsonl",
                r"D:\c\plans\s1-drafts\plan-for-review.md",
                false,
            ),
            (r"C:\c\projects\p\s1.jsonl", r"C:\c\plans\some-words-of-s1.md", false),
            // Another file there, one of the project's, and one on the way to somewhere else.
            (r"C:\c\projects\p\s1.jsonl", r"C:\c\plans\s1-drafts\notes.md", false),
            (
                r"C:\c\projects\p\s1.jsonl",
                r"C:\c\plans\s1-drafts\x\plan-for-review.md",
                false,
            ),
            (r"C:\c\projects\p\s1.jsonl", r"C:\work\plan-for-review.md", false),
            (
                r"C:\c\projects\p\s1.jsonl",
                r"C:\c\x\..\plans\s1-drafts\plan-for-review.md",
                false,
            ),
            // Not told as recorded: the conversation is another's, or lies elsewhere, or a path isn't whole.
            (
                r"C:\c\projects\p\s2.jsonl",
                r"C:\c\plans\s1-drafts\plan-for-review.md",
                false,
            ),
            (
                r"C:\c\sessions\p\s1.jsonl",
                r"C:\c\plans\s1-drafts\plan-for-review.md",
                false,
            ),
            (
                r"C:\c\projects\p\s1.jsonl",
                r"plans\s1-drafts\plan-for-review.md",
                false,
            ),
            (
                r"C:\c\projects\p\s1.jsonl",
                "/c/c/plans/s1-drafts/plan-for-review.md",
                false,
            ),
            ("s1.jsonl", r"C:\c\plans\s1-drafts\plan-for-review.md", false),
            ("", r"C:\c\plans\s1-drafts\plan-for-review.md", false),
        ] {
            let mut body = json!({
                "hook_event_name": "PostToolUse", "session_id": "s1", "transcript_path": conversation,
                "tool_name": "Edit", "tool_input": {"file_path": file, "new_string": "text"},
            });
            let says = if own { Wrote::Plan } else { Wrote::File };
            assert_eq!(wrote(&body), Some(says), "{conversation} {file}");
            body["session_id"] = Value::Null;
            assert_eq!(wrote(&body), Some(Wrote::File), "no id: {file}");
        }
    }

    /// Only the tools known to write nothing do; a subagent's file is other work, the plan included.
    #[test]
    fn a_tool_that_may_write_is_unknown_and_a_subagents_file_is_another() {
        let of = |event: &str, tool: &str| json!({"hook_event_name": event, "tool_name": tool, "session_id": "s1"});
        for event in ["PreToolUse", "PostToolUse"] {
            for tool in [
                "Read",
                "Grep",
                "Glob",
                "ToolSearch",
                "Agent",
                "Task",
                "WebFetch",
                "WebSearch",
            ] {
                assert_eq!(wrote(&of(event, tool)), Some(Wrote::Nothing), "{event} {tool}");
            }
            for tool in ["Bash", "PowerShell", "mcp__files__write_file", "SomeNewTool"] {
                assert_eq!(wrote(&of(event, tool)), Some(Wrote::Unknown), "{event} {tool}");
            }
        }
        assert_eq!(wrote(&of("PostToolUse", "NotebookEdit")), Some(Wrote::File));
        for mut body in [recorded!("PostToolUse-panel"), recorded!("PostToolUse-panel-file")] {
            body["agent_id"] = json!("a1");
            assert_eq!(wrote(&body), Some(Wrote::File));
        }
        let mut message = recorded!("UserPromptSubmit-panel");
        message["agent_id"] = json!("a1");
        assert_eq!(wrote(&message), None);
    }

    /// The recorded bodies without the plan's text keep what tells the file apart; any other event keeps all it has.
    #[test]
    fn the_plans_text_is_taken_out_and_nothing_else() {
        for body in [
            recorded!("PreToolUse-panel"),
            recorded!("PostToolUse-panel"),
            recorded!("PostToolUse-panel-edit"),
            recorded!("PostToolUse-panel-ticks"),
        ] {
            let mut kept = body.clone();
            strip_plan_text(&mut kept);
            assert!(body.to_string().contains("stand-in step"), "{body}");
            assert!(!kept.to_string().contains("stand-in step"), "{kept}");
            assert_eq!(wrote(&kept), wrote(&body));
            assert_eq!(kept["tool_use_id"], body["tool_use_id"]);
        }
        for body in [recorded!("PostToolUse-panel-file"), recorded!("PostToolUse-panel-bash")] {
            let mut kept = body.clone();
            strip_plan_text(&mut kept);
            assert_eq!(kept, body);
        }
    }
}
