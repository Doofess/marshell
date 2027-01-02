//! How a turn of Antigravity ended, which only its reports say (`agents::reports_its_ends`, #799).
//!
//! - A no and an Esc have no hook at all, not even `Stop`: the report's `idle` is the one word of them. So with the next
//!   message's `working` it also ends the turn by which StackADE tells the next conversation of the tab from one that runs
//!   inside a turn (`Entry::conversation_starts`, `Cut`). Without that, what `/clear` or `/resume` starts after an Esc was
//!   taken for the latter, and the row stood still through the whole conversation.
//! - It asks for a review of its plan right after the turn's `Stop`. So the Done of a turn that wrote one is held until the
//!   report says how the turn ended, or for `AppState::done_settle`, and the wait shows in its place. Whatever else ends the
//!   hold (a message, another conversation, live status off, the harness gone) counts and tells that Done as if it had never
//!   been held.
//! - A `Stop` that comes while a subagent still works is no Done (#813, `antigravity::turns`): the row waits for the turn
//!   that it wakes. Where that one never comes, a report ends the wait: `done` and `error` as what they say, `idle` as cut
//!   short, or after a subagent's permission as the Done of the turn in front. With no report either, it is Done a while
//!   after the last subagent's end, as for Claude Code, or after an answer that nothing follows, as a no to a subagent
//!   beside a command that runs on: then it is the Done of the turn in front too. A subagent that speaks after such a Done
//!   has the row wait again. A message, another conversation, live status off and the harness's exit end it with no Done.
//!   Beside a command alone a `Stop` is Done.
//! - `working` after a wait that followed a `Stop` means that it goes on, though its hook comes later or, for a subagent,
//!   never.
//!
//! A version that reports nothing holds nothing: its `Stop` reads Done at once where no subagent is left at work. None of this
//! says that a wait is over: the guard on StackADE's own typing goes by the report itself (`Entry::reports_a_wait`).

use super::joined::{HOOK_COMES_LATE, said, waits};
use super::program_status::now_ms;
use super::question::{Said, Typed};
use super::{Entry, Registry, Reporter, ViewSource, turns};
use crate::agents::antigravity::status::{PLAN_TO_REVIEW, asks_for_review, reviewing};
use crate::agents::common::{WAITING_PHRASE, blank};
use crate::pty::ReportedState;
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus};
use std::time::Instant;

/// What is known of the current turn's end.
#[derive(Debug, Default)]
pub(super) struct End {
    /// The turn wrote an artifact: whether one of them asks for a review.
    asks: Option<bool>,
    /// The last status line said that a review shows.
    reviewing: bool,
    /// The turn's `Stop` left a subagent at work.
    works_on: bool,
    /// The turn's Done is held (`Entry::holds_end`), and whether the person saw the tab as it came.
    held: Option<bool>,
    /// The Done that a no to a subagent's permission gives the row (`Joined::finished`) is still to be counted.
    pub(super) uncounted: bool,
    /// The row says Working by the reports alone, since the turn's `Stop`.
    pub(super) resumed: bool,
    /// The last Done that a wait stood in place of, and that wait, each by its time.
    waited: Option<(u64, u64)>,
}

/// The turn of the followed session was cut short: the harness reported `idle` in it. That frees the row for no other
/// session yet, since a run in the background may start at any moment and has no terminal to report in. The harness's own
/// next `working` does (`HarnessSession::cut`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Cut {
    next: Option<Next>,
}

impl Cut {
    /// The turn of session `id` is over, so the next message isn't its.
    pub(super) fn forget(&mut self, id: Option<&str>) {
        self.next.take_if(|next| Some(next.id.as_str()) == id);
    }
}

/// Another session's first model call since the `idle`: the next message's, where `working` follows it at once.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Next {
    id: String,
    dir: Option<String>,
    /// Whether the watcher reads the tab's processes.
    watched: bool,
    at: Instant,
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

    /// The harness's own report came: what it says of the followed session's turn. True where the row goes to the
    /// conversation of a message whose hooks came before it.
    pub(super) fn follow_report(&mut self, now_ms: u64) -> bool {
        match self.root_state().filter(|_| self.reports_its_ends()) {
            Some(ReportedState::Idle) => {
                if let Some(followed) = self.harness_session.as_mut().filter(|f| f.in_turn) {
                    followed.cut = Some(Cut::default());
                }
                false
            }
            Some(ReportedState::Working) => self.message_reported(now_ms),
            _ => false,
        }
    }

    /// The harness works again. After an Esc that is the next message, whose conversation its hooks say.
    fn message_reported(&mut self, now_ms: u64) -> bool {
        let Some(followed) = self.harness_session.as_mut() else {
            return false;
        };
        let Some(cut) = followed.cut.take() else {
            return false;
        };
        followed.in_turn = false;
        let (agent, replaced) = (followed.agent.clone(), followed.id.clone());
        let Some(next) = cut.next.filter(|next| next.at.elapsed() <= HOOK_COMES_LATE) else {
            return false;
        };
        let had_status = self.hooked.is_some();
        self.unannounced_turn(&agent, Some(&next.id), next.dir.as_deref(), next.watched);
        let id = Some(next.id);
        let Some(followed) = self.harness_session.as_mut().filter(|f| f.id == id) else {
            return false;
        };
        followed.took_from = replaced.map(|id| (id, Instant::now()));
        if had_status {
            // As its hook would have said, had the row followed it then.
            self.joined.message_starts();
            self.hooked.get_or_insert_with(|| blank(now_ms));
            self.put_under(said(LiveState::Working, "Thinking", now_ms));
        }
        true
    }

    /// Session `session_id` of the row's harness got a message. The one the row was taken from moments ago has it back: the
    /// other one's first model call and this message came at once, and only this one is the person's.
    pub(super) fn message_may_take_back(&mut self, session_id: Option<&str>) {
        if let Some(followed) = &mut self.harness_session
            && let Some((id, at)) = &followed.took_from
            && session_id == Some(id)
            && at.elapsed() <= HOOK_COMES_LATE
        {
            followed.in_turn = false;
        }
    }

    /// As above, once the row follows what it does: after an Esc, a message of the followed session is the next turn, unless
    /// it is the one that was cut short, and one of another session waits for the report (`message_reported`).
    pub(super) fn note_message(&mut self, agent: &str, session_id: Option<&str>, dir: Option<&str>, watched: bool) {
        if !self.reports_its_ends() {
            return;
        }
        let cut_before_it_came =
            self.root_state() == Some(ReportedState::Idle) && self.joined.message_is_of_the_cut_turn();
        let Some(followed) = self.harness_session.as_mut().filter(|f| f.agent == agent) else {
            return;
        };
        if !followed.below(agent, session_id) {
            followed.cut = cut_before_it_came.then(Cut::default);
        } else if let Some(cut) = &mut followed.cut
            && let Some(id) = session_id
        {
            cut.next = Some(Next {
                id: id.to_string(),
                dir: dir.map(String::from),
                watched,
                at: Instant::now(),
            });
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
            end.works_on = false;
        }
        if let Some(asks) = asks_for_review(body) {
            end.asks = Some(asks || end.asks == Some(true));
        }
    }

    /// Whether `next`, what event `body` folded to, is a Done that is held until the harness reports how the turn ended. A
    /// `Stop` that leaves a subagent at work folds to none (`antigravity::turns`): what ends it may be a report alone, or a no
    /// to the subagent's permission, which gives the row a Done of this moment.
    pub(super) fn holds_end(&mut self, body: &Value, next: &LiveStatus, view: &ViewSource) -> bool {
        if event_of(body) != "Stop" || !self.reports_its_ends() {
            return false;
        }
        let end = &mut self.joined.end;
        if next.state == LiveState::Working {
            end.works_on = true;
            end.resumed = true;
            end.uncounted = true;
            // The parent's own end, whoever its turn was brought by: nothing told it yet.
            self.joined.finished = Some(said(LiveState::Done, "Done", now_ms()));
            return false;
        }
        let held = next.state == LiveState::Done
            && end.asks.is_some()
            && self.hears_reports()
            && self.root_state() == Some(ReportedState::Working);
        if held {
            self.pending_done = Some(next.clone());
            self.joined.end.held = Some(turns::on_screen(&view(), &self.info.tab_id));
        }
        held
    }

    /// What the row says goes, and a held Done with it. One of Antigravity's is a turn that finished: it is counted here and
    /// told by its time (`Entry::passed_done`), since the row never says it. Call it before `joined` goes.
    pub(super) fn drop_held(&mut self) {
        let Some(done) = self.pending_done.take() else {
            return;
        };
        if let Some(on_screen) = self.joined.end.held.take() {
            self.turn_state.count(&mut self.info.turns, done.since_ms, on_screen);
            self.passed_done = Some(done.since_ms);
            self.passed_woken = done.woken;
        }
    }

    /// The harness's own report came, after `before`: what it says of a turn whose `Stop` came.
    pub(super) fn end_reported(&mut self, before: Option<ReportedState>, now_ms: u64) {
        if !self.reports_its_ends() {
            return;
        }
        let state = self.root_state();
        if self.pending_done.is_some() {
            if state != Some(ReportedState::Working) {
                self.settle_held();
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
                self.joined.agy_turns.over();
                self.ends_as(said(LiveState::Error, "Error", now_ms));
            }
            _ if self.joined.end.resumed => {
                let woken = self.joined.agy_turns.left_at_work();
                self.joined.agy_turns.over();
                let done = said(LiveState::Done, "Done", now_ms);
                self.ends_as(Said { woken, ..done });
            }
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
        // One that a message forgot is back once it has spoken, with no `Stop` that left it at work.
        let beside_a_subagent = self.joined.end.works_on || self.joined.agy_turns.has_subagents();
        if let Some(live) = &mut self.hooked {
            // Told and counted by now. A no to what its subagent asks gives the row this one again.
            if beside_a_subagent && live.state == LiveState::Done {
                self.joined.finished = Some(Said::of(live));
                self.joined.end.uncounted = false;
            }
            let working = live.state == LiveState::Working;
            let since_ms = if working { live.since_ms } else { now_ms };
            said(LiveState::Working, phrase, since_ms).put_on(live);
            self.joined.end.resumed = true;
        }
    }

    /// Whether the row says, or is about to say, that work goes on after the parent's `Stop`, and no subagent is known to work
    /// any more. It may still ask what the person just answered, also in place of a Done: the time after which that wait ends
    /// starts with their key, which comes before the report of it.
    pub(super) fn awaits_its_parents_end(&self) -> bool {
        let end = &self.joined.end;
        let asks_since_its_done = self.done_ms().is_some() && self.asks_something();
        (end.works_on || end.resumed || asks_since_its_done) && self.joined.agy_turns.none_works()
    }

    /// Nothing came for a while since (`Registry::settle_subagent_wait`). The parent may still be woken, by a command too, so
    /// what it left stays known.
    pub(super) fn parent_isnt_woken(&mut self) {
        let refused = self.joined.agy_turns.give_up();
        let woken = self.joined.agy_turns.left_at_work() && !refused;
        // The Done of a turn whose subagent was refused is told once, also where a report gave it to the row before. One that
        // background work brought told nothing as it showed, and tells nothing as it comes back either.
        let told = self.joined.finished.clone().filter(|_| !self.joined.end.uncounted);
        if let Some(told) = told.filter(|_| refused) {
            self.joined.counted = Some((told.state, told.since_ms));
            self.joined.end.resumed = false;
            self.put_under(told);
            return;
        }
        // Of this moment and not its `Stop`'s: what came before the person's answer counts as seen by them
        // (`notify::engine`).
        let done = said(LiveState::Done, "Done", now_ms());
        self.ends_as(Said { woken, ..done });
    }

    /// A subagent of Antigravity spoke after StackADE had ended the wait for it: the row waits again. True when it changed.
    pub(super) fn subagent_works_after_all(&mut self, now_ms: u64) -> bool {
        let works = self.joined.agy_turns.works_after_all();
        if !works || self.done_ms().is_none() {
            return false;
        }
        self.goes_on(now_ms);
        self.show_status()
    }

    pub(super) fn asks_something(&self) -> bool {
        self.agent_prompt || self.reports_a_wait() || self.info.live.as_ref().is_some_and(waits)
    }

    /// The person typed `typed`. Call it before the key answers anything on the row. True where the wait for Antigravity's
    /// subagents may be over by it, and nothing else may say so.
    pub(super) fn key_at_subagents(&mut self, typed: Typed) -> bool {
        let asked = self.asks_something();
        let turns = &mut self.joined.agy_turns;
        let answers = asked && typed != Typed::Step;
        // The hook of the one that asks may have been lost.
        let ends = answers || (typed == Typed::Answer && turns.has_subagents());
        if typed == Typed::Answer {
            turns.enter_typed(asked);
        }
        if answers {
            turns.answered();
        }
        ends
    }

    fn ends_as(&mut self, end: Said) {
        self.joined.end.resumed = false;
        if let Some(live) = &mut self.hooked {
            // The one a no to a later wait gives the row again, in place of the `Stop`'s. It is counted as it shows.
            if self.joined.finished.is_some() {
                self.joined.finished = Some(end.clone());
                self.joined.end.uncounted = false;
            }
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
        let followed = self.harness_session.as_ref();
        let in_turn = followed.is_some_and(|followed| followed.in_turn && followed.cut.is_none());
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

    /// Hook event `body` comes while a Done of Antigravity is held (`Entry::holds_end`): that turn has finished, and is
    /// counted and told, though the event takes its Done off the row at once. Call it before the event is folded.
    pub fn end_before<'a>(&self, by: impl Into<Reporter<'a>>, body: &Value) {
        let view = self.view_source();
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = state.status_mut(by.into())
            && entry.reports_its_ends()
            && moves_the_turn(body)
            && let Some((held_ms, woken)) = entry.pending_done.as_ref().map(|done| (done.since_ms, done.woken))
            && entry.settle_held()
        {
            entry.passed_done = Some(held_ms);
            entry.passed_woken = woken;
            entry.show_and_count(false, &view);
            self.tx.send_replace(state.snapshot());
        }
    }

    /// The Done of Antigravity that is held in the tab, by its time, for `settle_end`.
    pub fn held_end<'a>(&self, by: impl Into<Reporter<'a>>) -> Option<u64> {
        let mut state = self.state.lock().unwrap();
        let entry = state.reported_by_mut(by.into()).filter(|e| e.reports_its_ends())?;
        entry.pending_done.as_ref().map(|done| done.since_ms)
    }

    /// `settle_done`, for the Done of `held_ms` alone: a hold that something ended leaves its timer behind, which says
    /// nothing of the next one's.
    pub fn settle_end<'a>(&self, by: impl Into<Reporter<'a>>, held_ms: u64) {
        self.settle_done_where(by.into(), |done| done.since_ms == held_ms);
    }
}
