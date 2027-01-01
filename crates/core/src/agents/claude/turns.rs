//! Which turns of Claude Code the person started, and which its background work did (#813). When a background subagent, a
//! command or a Monitor has something to say, or a scheduled prompt is due, Claude Code starts a turn by itself, with a
//! `UserPromptSubmit` like a message's. What tells them apart was recorded from 2.1.358 on 2027-01-01, and named each of 52
//! turns rightly:
//!
//! - **The turn's own first prompt says who started it,** by its `prompt_id`, which the turn's `Stop` has too. The last
//!   prompt seen doesn't: a notification that arrives inside a typed turn has that turn's id.
//! - **A scheduled prompt has the words it was given,** and nothing that marks it: the `Stop` before it listed them, with
//!   the time they were due.
//! - **A message typed into a woken turn makes it the person's,** who waits for an answer. One that no tool call took in
//!   runs next, as a turn with an id of its own and no prompt's event.
//! - **After a `Stop` that left a subagent at work,** the Done to come is the subagent's, unless a message came since.
//!
//! Whatever isn't known to be background work is the person's: a Done told once too often is the smaller mistake.

use crate::agents::claude::status::running_subagents;
use crate::agents::common::{fingerprint, str_at};
use serde_json::Value;
use std::collections::VecDeque;

/// What the prompt of each turn starts with that background work woke.
const NOTIFICATION: &str = "<task-notification>";

/// How many turns are remembered. Two notifications that start one turn have an id each, and the hooks of two turns may
/// cross.
const KEPT: usize = 8;

/// What is kept of a prompt, never its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Prompt {
    notification: bool,
    words: u64,
}

impl Prompt {
    pub fn of(text: &str) -> Self {
        Self {
            notification: text.starts_with(NOTIFICATION),
            words: fingerprint(text),
        }
    }
}

/// Takes the text of the prompts that `Stop` event `body` lists as scheduled out of it, so nothing that is logged has it:
/// it is the person's as a message's is. When each is due stays.
pub fn strip_scheduled_prompts(body: &mut Value) {
    let crons = body.get_mut("session_crons").and_then(Value::as_array_mut);
    for cron in crons.into_iter().flatten().filter_map(Value::as_object_mut) {
        cron.remove("prompt");
    }
}

/// Who started a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Start {
    Person,
    Background,
}

/// A prompt that Claude Code will send itself, as its last `Stop` listed it.
#[derive(Debug)]
struct Scheduled {
    words: u64,
    due_ms: u64,
}

/// The turns of the session a tab follows, as far as they say who started the next one that ends.
#[derive(Debug, Default)]
pub struct Turns {
    session: Option<String>,
    /// The last turns by their `prompt_id`, the newest at the end.
    seen: VecDeque<(String, Start)>,
    scheduled: Vec<Scheduled>,
    /// The last `Stop` left a subagent at work, and the person has sent nothing since.
    handed_over: bool,
    /// A message came while a turn ran: a turn with no prompt's event is that one's.
    behind: bool,
}

impl Turns {
    /// Folds in hook event `body`, which came at `now_ms` and whose prompt is `prompt`. True for a main `Stop` whose turn
    /// background work started.
    pub fn hear(&mut self, body: &Value, prompt: Option<Prompt>, now_ms: u64) -> bool {
        // A subagent's events have its parent's session.
        if body.get("agent_id").is_some() {
            return false;
        }
        let session = str_at(body, "/session_id");
        let event = str_at(body, "/hook_event_name");
        let starts = event == Some("SessionStart") && body["source"] != "compact";
        if starts || self.session.as_deref() != session {
            *self = Self {
                session: session.map(String::from),
                ..Self::default()
            };
        }
        let turn = str_at(body, "/prompt_id");
        match event {
            Some("UserPromptSubmit") => self.prompted(turn, prompt, now_ms),
            Some("PreToolUse" | "PostToolUse" | "PostToolBatch" | "PermissionRequest") => self.runs(turn),
            Some("Stop") => return self.stopped(turn, body),
            _ => {}
        }
        false
    }

    fn prompted(&mut self, turn: Option<&str>, prompt: Option<Prompt>, now_ms: u64) {
        let first = self.start_of(turn).is_none();
        let is_due = |prompt: Prompt| {
            let mut due = self.scheduled.iter().filter(|next| next.due_ms <= now_ms);
            due.any(|next| next.words == prompt.words)
        };
        if prompt.is_some_and(|prompt| prompt.notification) {
            if first {
                self.note(turn, Start::Background);
            }
        } else if first && prompt.is_some_and(is_due) {
            self.note(turn, Start::Background);
        } else {
            self.note(turn, Start::Person);
            self.handed_over = false;
            self.behind = !first;
        }
    }

    /// An event of `turn`, which may be the first of it: a message that waited behind another turn has no prompt's event.
    fn runs(&mut self, turn: Option<&str>) {
        if self.start_of(turn).is_some() {
            return;
        }
        if std::mem::take(&mut self.behind) {
            self.handed_over = false;
        }
        if !self.handed_over {
            self.note(turn, Start::Person);
        }
    }

    fn stopped(&mut self, turn: Option<&str>, body: &Value) -> bool {
        self.runs(turn);
        let woken = self.start_of(turn) == Some(Start::Background) || (self.handed_over && !self.behind);
        self.handed_over = running_subagents(body).next().is_some();
        self.behind &= self.handed_over;
        let crons = body.get("session_crons").and_then(Value::as_array);
        let scheduled = |cron: &Value| {
            Some(Scheduled {
                words: fingerprint(cron.get("prompt")?.as_str()?),
                due_ms: cron.get("next_fire_at")?.as_u64()?,
            })
        };
        self.scheduled = crons.into_iter().flatten().filter_map(scheduled).collect();
        woken
    }

    fn start_of(&self, turn: Option<&str>) -> Option<Start> {
        let seen = self.seen.iter().find(|(id, _)| Some(id.as_str()) == turn);
        seen.map(|(_, start)| *start)
    }

    fn note(&mut self, turn: Option<&str>, start: Start) {
        let Some(turn) = turn else {
            return;
        };
        self.seen.retain(|(id, _)| id != turn);
        if self.seen.len() == KEPT {
            self.seen.pop_front();
        }
        self.seen.push_back((turn.to_string(), start));
    }
}
