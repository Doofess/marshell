//! Which turns of Claude Code the person started, and which its background work did (#813). When a background subagent, a
//! command or a Monitor has something to say, or a scheduled prompt is due, Claude Code starts a turn by itself, with a
//! `UserPromptSubmit` like a message's. What tells them apart was recorded from 2.1.358 on 2027-01-01, and named each of 52
//! turns rightly:
//!
//! - **The turn's own first prompt says who started it,** by its `prompt_id`, which the turn's `Stop` has too. The last
//!   prompt seen doesn't: a notification that arrives inside a typed turn has that turn's id.
//! - **A scheduled prompt has the words it was given,** and nothing that marks it: the `Stop` before it listed them, a long
//!   one's beginning, with the time they were due. It fires once, and the same words again are a message.
//! - **A message typed into a woken turn makes it the person's,** who waits for an answer. One that no tool call took in
//!   runs next, as a turn with an id of its own and no prompt's event. Several may wait.
//! - **So does an answer** to its question or a yes to its plan, after which the turn goes on with its id.
//! - **After a `Stop` that left a subagent at work,** the Done to come is the subagent's, unless a message came since, or an
//!   Esc, an API error or StackADE itself ended the wait.
//! - **A Done of the person's that never showed is owed:** it is held for a moment (`Registry::hold_done`), and background
//!   work may start the next turn in it. The next Done is theirs then.
//!
//! Whatever isn't known to be background work is the person's: a Done told once too often is the smaller mistake.

use crate::agents::claude::status::{asks_the_person, running_subagents};
use crate::agents::common::{fingerprint, str_at};
use serde_json::Value;
use std::collections::VecDeque;

/// What the prompt of each turn starts with that background work woke.
const NOTIFICATION: &str = "<task-notification>";

/// How many turns are remembered. Two notifications that start one turn have an id each, and the hooks of two turns may
/// cross.
const KEPT: usize = 8;

/// How long before its time a one-shot prompt may be sent that is due on a full or a half hour (Claude Code's docs, "When a
/// one-shot task runs early"). Whether the time in the list has that in it they don't say.
const EARLY_MS: u64 = 90_000;

/// What is kept of a scheduled prompt to know it by, never its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Words {
    /// The fingerprint of what the list has.
    listed: u64,
    cut: Option<Cut>,
}

/// How many characters of a prompt the list has at most (Claude Code's docs).
const CAP: usize = 1000;

/// A prompt that the list has only the beginning of: a longer one ends in `… [+N chars]` there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Cut {
    /// The fingerprint of its beginning, which has this many bytes.
    beginning: u64,
    bytes: usize,
    /// How many characters the whole has, as JavaScript counts them.
    chars: usize,
}

fn js_chars(text: &str) -> usize {
    text.encode_utf16().count()
}

impl Words {
    fn of(listed: &str) -> Self {
        let cut = || {
            let (beginning, more) = listed.strip_suffix(" chars]")?.rsplit_once("… [+")?;
            // A shorter one is the whole prompt, which ends like that itself: any message as long would be taken for it.
            if js_chars(listed) < CAP {
                return None;
            }
            Some(Cut {
                beginning: fingerprint(beginning),
                bytes: beginning.len(),
                chars: js_chars(beginning).checked_add(more.parse().ok()?)?,
            })
        };
        Self {
            listed: fingerprint(listed),
            cut: cut(),
        }
    }

    fn are(&self, prompt: &str) -> bool {
        let begins = |cut: Cut| {
            let beginning = prompt.get(..cut.bytes).map(fingerprint);
            beginning == Some(cut.beginning) && js_chars(prompt) == cut.chars
        };
        self.listed == fingerprint(prompt) || self.cut.is_some_and(begins)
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
    words: Words,
    due_ms: u64,
    /// It may be sent `EARLY_MS` before that.
    early: bool,
    /// It was sent. The same words again are a message, whatever a later list says of this time.
    fired: bool,
}

/// Whether `cron`, due at `due_ms`, is a one-shot for a full or a half hour. Its schedule has the minute in the person's own
/// time, and a time that was moved already is on no quarter of an hour, where every time zone has those.
fn may_be_early(cron: &Value, due_ms: u64) -> bool {
    let minute = str_at(cron, "/schedule").and_then(|schedule| schedule.split_whitespace().next());
    let minute = minute.and_then(|minute| minute.parse::<u8>().ok());
    cron["recurring"] == false && matches!(minute, Some(0 | 30)) && due_ms.is_multiple_of(15 * 60_000)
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
    /// How many messages came while a turn ran: as many turns with no prompt's event are theirs. One that the turn took in
    /// counts too, which nothing tells, until a message that waited behind none.
    behind: usize,
    /// The person has sent a message since the last `Stop`.
    messaged: bool,
    /// A Done of the person's own turn went before it showed: the next one is told in its place.
    owed: bool,
}

/// Whether event `body` starts a session. A compaction goes on with the one it is in.
fn starts_session(body: &Value) -> bool {
    str_at(body, "/hook_event_name") == Some("SessionStart") && body["source"] != "compact"
}

impl Turns {
    /// Event `body` took a Done of the person's own turn off before it showed. Call it once the event was heard. A message of
    /// theirs gets its own Done, and another session owes nothing.
    pub fn done_dropped(&mut self, body: &Value) {
        self.owed |= !self.messaged && !starts_session(body);
    }

    /// Whether the Done that the row gets now, which the turns say background work brought if `woken`, still is that once
    /// one of the person's is owed.
    pub fn done_comes(&mut self, woken: bool) -> bool {
        !std::mem::take(&mut self.owed) && woken
    }

    /// `done_comes`, for the Done StackADE sets itself when the last subagent has ended and nothing came after it. It is the
    /// one that the last `Stop` left to come.
    pub fn wait_ends(&mut self) -> bool {
        let woken = self.only_subagents_left();
        self.handed_over = false;
        self.done_comes(woken)
    }

    /// Whether what the last `Stop` left is a subagent's alone: no message came since, and none waits.
    fn only_subagents_left(&self) -> bool {
        self.handed_over && self.behind == 0
    }

    /// Folds in hook event `body`, which came at `now_ms` and whose prompt is `prompt`, of which nothing is kept. True for a
    /// main `Stop` whose turn background work started.
    pub fn hear(&mut self, body: &Value, prompt: Option<&str>, now_ms: u64) -> bool {
        // A subagent's events have its parent's session.
        if body.get("agent_id").is_some() {
            return false;
        }
        let session = str_at(body, "/session_id");
        let event = str_at(body, "/hook_event_name");
        if starts_session(body) || self.session.as_deref() != session {
            *self = Self {
                session: session.map(String::from),
                ..Self::default()
            };
        }
        let turn = str_at(body, "/prompt_id");
        match event {
            Some("UserPromptSubmit") => self.prompted(turn, prompt, now_ms),
            Some("PostToolUse") if asks_the_person(&body["tool_name"]) => self.answered(turn),
            Some("PreToolUse" | "PostToolUse" | "PostToolBatch" | "PermissionRequest") => self.runs(turn),
            Some("Stop") => return self.stopped(turn, body),
            // StackADE installs no `Interrupt` hook: an Esc is the report `idle` there.
            Some("Interrupt" | "StopFailure") => self.cut_short(),
            _ => {}
        }
        false
    }

    /// The turn is over and no `Stop` follows, so what the last one left is no later turn's. A notification marks its own.
    pub fn cut_short(&mut self) {
        self.handed_over = false;
    }

    /// The person answered what `turn` asked them, a question or its plan, and waits for what comes next.
    fn answered(&mut self, turn: Option<&str>) {
        self.runs(turn);
        self.note(turn, Start::Person);
        self.handed_over = false;
    }

    fn prompted(&mut self, turn: Option<&str>, prompt: Option<&str>, now_ms: u64) {
        let first = self.start_of(turn).is_none();
        let scheduled = prompt.is_some_and(|prompt| self.fires(prompt, now_ms));
        if prompt.is_some_and(|prompt| prompt.starts_with(NOTIFICATION)) {
            if first {
                self.note(turn, Start::Background);
            }
        } else if first && scheduled {
            self.note(turn, Start::Background);
        } else {
            self.note(turn, Start::Person);
            self.handed_over = false;
            self.behind = if first { 0 } else { self.behind + 1 };
            self.messaged = true;
            self.owed = false;
        }
    }

    /// Whether `prompt` has the words of a scheduled one that is due, which is used up then.
    fn fires(&mut self, prompt: &str, now_ms: u64) -> bool {
        let is_due = |next: &Scheduled| next.due_ms <= now_ms + if next.early { EARLY_MS } else { 0 };
        let is_it = |next: &&mut Scheduled| !next.fired && is_due(next) && next.words.are(prompt);
        let due = self.scheduled.iter_mut().find(is_it);
        due.map(|next| next.fired = true).is_some()
    }

    /// An event of `turn`, which may be the first of it: a message that waited behind another turn has no prompt's event.
    fn runs(&mut self, turn: Option<&str>) {
        if self.start_of(turn).is_some() {
            return;
        }
        if self.behind > 0 {
            self.behind -= 1;
            self.handed_over = false;
        }
        if !self.handed_over {
            self.note(turn, Start::Person);
        }
    }

    fn stopped(&mut self, turn: Option<&str>, body: &Value) -> bool {
        self.runs(turn);
        let woken = self.start_of(turn) == Some(Start::Background) || self.only_subagents_left();
        self.handed_over = running_subagents(body).next().is_some();
        self.messaged = false;
        let crons = body.get("session_crons").and_then(Value::as_array);
        let scheduled = |cron: &Value| {
            let words = Words::of(cron.get("prompt")?.as_str()?);
            let due_ms = cron.get("next_fire_at")?.as_u64()?;
            let is_it = |last: &&Scheduled| last.words == words && last.due_ms == due_ms;
            let fired = self.scheduled.iter().filter(is_it).any(|last| last.fired);
            let early = may_be_early(cron, due_ms);
            Some(Scheduled {
                words,
                due_ms,
                early,
                fired,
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
