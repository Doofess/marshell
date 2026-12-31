//! How a turn of Antigravity ended, which only its reports say (`agents::reports_its_ends`, #799).
//!
//! - A no and an Esc have no hook at all, not even `Stop`: the report's `idle` is the one word of them. So it also ends the
//!   turn by which StackADE tells the next conversation of the tab from one that runs inside a turn
//!   (`Entry::conversation_starts`). Without that, what `/clear` or `/resume` starts after an Esc was taken for the latter,
//!   and the row stood still through the whole conversation.
//! - It asks for a review of its plan right after the turn's `Stop`, and a `Stop` comes while a subagent still works, which
//!   may ask next. So the Done of such a `Stop` is held until the report says how the turn ended, or for
//!   `AppState::done_settle`, and the wait shows in its place. What had ended by then still counts as a finished turn.
//! - `working` after such a wait means that it goes on, though its hook comes later or, for a subagent, never.
//!
//! A version that reports nothing holds nothing: its `Stop` reads Done at once. None of this says that a wait is over: the
//! guard on StackADE's own typing goes by the report itself (`Entry::reports_a_wait`).

use super::joined::said;
use super::{Entry, Registry, Reporter};
use crate::agents::antigravity::status::{PLAN_TO_REVIEW, asks_for_review, reviewing, still_works};
use crate::agents::claude::status::WAITING_PHRASE;
use crate::pty::ReportedState;
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus};

/// What is known of the current turn's end.
#[derive(Debug, Default)]
pub(super) struct End {
    /// The turn wrote an artifact: whether one of them asks for a review.
    asks: Option<bool>,
    /// The last status line said that a review shows.
    reviewing: bool,
    /// The turn's `Stop` said that something it started still works.
    works_on: bool,
    /// The row says Working by the reports alone, since the turn's `Stop`.
    resumed: bool,
    /// The last Done that a wait stood in place of, and that wait, each by its time.
    waited: Option<(u64, u64)>,
}

impl End {
    /// When the wait began that the row showed in place of the Done it says now, `live`. None for every other turn's Done.
    pub(super) fn waited_as(&self, live: &LiveStatus) -> Option<u64> {
        let (done_ms, wait_ms) = self.waited?;
        (live.state == LiveState::Done && done_ms == live.since_ms).then_some(wait_ms)
    }
}

fn event_of(body: &Value) -> &str {
    body.get("hook_event_name").and_then(Value::as_str).unwrap_or_default()
}

/// Whether hook event `body` is one the row's status follows. Antigravity sends the others late.
fn moves_the_turn(body: &Value) -> bool {
    matches!(event_of(body), "PreInvocation" | "PreToolUse" | "PostToolUse" | "Stop")
}

impl Entry {
    pub(super) fn reports_its_ends(&self) -> bool {
        crate::agents::reports_its_ends(self.reporting_harness())
    }

    fn root_state(&self) -> Option<ReportedState> {
        self.reports.root(self.reporting_harness()).map(|(_, state)| state)
    }

    fn done_ms(&self) -> Option<u64> {
        let done = self.hooked.as_ref().filter(|live| live.state == LiveState::Done);
        done.map(|live| live.since_ms)
    }

    /// Whether the row's harness, which says how its turns end in its reports alone, says that it is idle. A model call
    /// that is still on its way from the turn that was cut short then starts none: the next message does.
    pub(super) fn says_idle(&self) -> bool {
        self.reports_its_ends() && self.root_state() == Some(ReportedState::Idle)
    }

    /// Ends the followed session's turn where its harness says that it is idle.
    pub(super) fn end_turn_if_idle(&mut self) {
        if self.says_idle()
            && let Some(followed) = &mut self.harness_session
        {
            followed.in_turn = false;
        }
    }

    /// Notes what hook event `body` says of how its turn will end, before it is folded. `message`: it is the person's own.
    pub(super) fn note_end(&mut self, body: &Value, message: bool) {
        if !self.reports_its_ends() {
            return;
        }
        let end = &mut self.joined.end;
        if message {
            *end = End::default();
        }
        if moves_the_turn(body) {
            end.resumed = false;
            end.works_on = event_of(body) == "Stop" && still_works(body);
        }
        if let Some(asks) = asks_for_review(body) {
            end.asks = Some(asks || end.asks == Some(true));
        }
    }

    /// Whether `next`, the Done that event `body` folded to, is held until the harness reports how the turn ended. One that
    /// is no end, since a subagent of it already asks, reads Working.
    pub(super) fn holds_end(&mut self, body: &Value, next: &mut LiveStatus) -> bool {
        let done = event_of(body) == "Stop" && next.state == LiveState::Done;
        if !(done && self.reports_its_ends() && self.hears_reports()) {
            return false;
        }
        let end = &self.joined.end;
        let (works_on, may_wait) = (end.works_on, end.works_on || end.asks.is_some());
        match self.root_state() {
            Some(ReportedState::Working) if may_wait => {
                self.pending_done = Some(next.clone());
                true
            }
            Some(ReportedState::Blocked) if works_on => {
                self.joined.end.resumed = true;
                let working = self.hooked.as_ref().filter(|live| live.state == LiveState::Working);
                let since_ms = working.map_or(next.since_ms, |live| live.since_ms);
                said(LiveState::Working, WAITING_PHRASE, since_ms).put_on(next);
                false
            }
            _ => false,
        }
    }

    /// The harness's own report came, after `before`: what it says of a turn whose `Stop` came.
    pub(super) fn end_reported(&mut self, before: Option<ReportedState>, now_ms: u64) {
        if !self.reports_its_ends() {
            return;
        }
        let state = self.root_state();
        let works_on = self.joined.end.works_on;
        if self.pending_done.is_some() {
            match state {
                Some(ReportedState::Working) => {}
                Some(ReportedState::Blocked) if works_on => {
                    self.pending_done = None;
                    self.goes_on(now_ms);
                }
                // Cut short while its subagent worked: `turn_left` says so.
                Some(ReportedState::Idle) if works_on => self.pending_done = None,
                _ => {
                    self.settle_held();
                }
            }
            return;
        }
        match state {
            Some(ReportedState::Working) if before == Some(ReportedState::Blocked) && self.done_ms().is_some() => {
                self.goes_on(now_ms);
            }
            Some(ReportedState::Working | ReportedState::Blocked | ReportedState::Idle) => {}
            // No hook came since, and none may: the row must not say Working for good.
            Some(ReportedState::Error) if self.joined.end.resumed => {
                self.ends_as(said(LiveState::Error, "Error", now_ms));
            }
            _ if self.joined.end.resumed => self.ends_as(said(LiveState::Done, "Done", now_ms)),
            _ => {}
        }
    }

    /// The turn goes on after its `Stop`, by the harness's own word, before any hook of it.
    fn goes_on(&mut self, now_ms: u64) {
        let phrase = if self.joined.end.works_on {
            WAITING_PHRASE
        } else {
            "Thinking"
        };
        if let Some(live) = &mut self.hooked {
            let working = live.state == LiveState::Working;
            let since_ms = if working { live.since_ms } else { now_ms };
            said(LiveState::Working, phrase, since_ms).put_on(live);
            self.joined.end.resumed = true;
        }
    }

    fn ends_as(&mut self, end: super::question::Said) {
        self.joined.end.resumed = false;
        if let Some(live) = &mut self.hooked {
            end.put_on(live);
        }
    }

    /// Names the reported wait of the record at `at` where it is a plan's review, and notes the Done it stands in place of.
    /// The report says only that it is a permission, as it does of a folder to trust; what names it is what the turn that
    /// ended wrote, or the status line, whose last word may be older than a tool's prompt in a turn.
    pub(super) fn note_wait_after_end(&mut self, at: usize) {
        if !self.reports_its_ends() {
            return;
        }
        let done_ms = self.done_ms();
        let in_turn = self.harness_session.as_ref().is_some_and(|followed| followed.in_turn);
        let end = &self.joined.end;
        let review = match end.asks {
            Some(asks) => asks && done_ms.is_some(),
            None => end.reviewing && !in_turn,
        };
        if review && !end.works_on && !self.agent_prompt {
            self.reports.name(at, PLAN_TO_REVIEW);
        }
        if let Some(done_ms) = done_ms {
            self.joined.end.waited = Some((done_ms, self.reports.says(at).since_ms));
        }
    }
}

impl Registry {
    /// Notes whether Antigravity's status line `body` says that a review shows. Call it before the line is folded, which
    /// then shows it.
    pub fn note_review<'a>(&self, by: impl Into<Reporter<'a>>, body: &Value) {
        if let Some(entry) = self.state.lock().unwrap().status_mut(by.into())
            && entry.reports_its_ends()
        {
            entry.joined.end.reviewing = reviewing(body);
        }
    }

    /// Hook event `body` comes while a Done of Antigravity is held (`Entry::holds_end`): the turn it is of has finished,
    /// and counts, unless its `Stop` said that it goes on. Call it before the event is folded.
    pub fn end_before<'a>(&self, by: impl Into<Reporter<'a>>, body: &Value) {
        let by = by.into();
        let held = {
            let mut state = self.state.lock().unwrap();
            let Some(entry) = state
                .status_mut(by)
                .filter(|e| e.reports_its_ends() && moves_the_turn(body))
            else {
                return;
            };
            if entry.joined.end.works_on {
                entry.pending_done = None;
            }
            entry.pending_done.is_some()
        };
        if held {
            self.settle_done(by);
        }
    }

    /// Whether a finished turn's Done is held in the tab (`Entry::pending_done`).
    pub fn holds_done<'a>(&self, by: impl Into<Reporter<'a>>) -> bool {
        let mut state = self.state.lock().unwrap();
        state
            .reported_by_mut(by.into())
            .is_some_and(|entry| entry.pending_done.is_some())
    }
}
