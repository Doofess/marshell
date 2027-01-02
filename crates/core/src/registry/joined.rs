//! What a row says where its harness speaks twice: through its hooks and in its output (`registry::program_status`, #796).
//!
//! The two are kept apart. `Entry::hooked` is the status as the hooks and the person's keys leave it, and nothing here says
//! that a question in it is over: **the guard on StackADE's own typing reads that one** (`Entry::awaits_answer`), and beside
//! it only whether a reported wait stands. So a report can close the guard and never open it for a wait a hook knew of.
//! The row, `SessionInfo::live`, is worked out from both (`Entry::show_status`):
//!
//! - A reported wait and a hook's are one, whichever came first: it has the earlier time, which is what makes it one
//!   notification (`notify::engine`), and the hook's words, which name the tool.
//! - It is over on the row once the harness reports any other state. The hooks' word of it stays in `hooked`, and the row
//!   shows what is under it: the turn that goes on, or the one that had ended.
//! - `idle` in a turn ends it as interrupted. What is still on its way from that turn doesn't start it again; the next
//!   message does.
//! - Requests open beside each other are reported one after the other: each keeps the words and the time its hook gave it.
//! - A question the harness queues beside its turn (`question::Queued`, #797) shows where the turn would, after any other
//!   wait. `working` doesn't end it, and a report that the turn is over does.
//! - A plan that a turn left to start (`registry::plan`, #798) shows in the place of that turn's end.
//! - Where only the reports say how a turn ended (Antigravity, `registry::reported_end`, #799), a wait right after its
//!   `Stop` shows in place of its Done.
//!
//! Working and Done stay the hooks' own, and a subagent refused after its parent's turn ended gives the row its Done back.

use super::plan::Plan;
use super::program_status::Standing;
use super::question::{Asked, Said};
use super::reported_end::End;
use super::{Entry, Registry, Reporter, ViewSource, turns};
use crate::agents::antigravity;
use crate::agents::claude::turns::Turns;
use crate::agents::common::{TurnEnd, WAITING_PHRASE, WORKING, blank, fingerprint};
use crate::pty::{BlockedKind, ReportedState, StatusReport};
use serde_json::Value;
use stackade_protocol::api::{Attention, LiveState, LiveStatus, SessionState, SessionsSnapshot};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// How long after a wait began, or a turn was cut short, its own hook may still come: the harness starts a program for each
/// one, which a busy PC keeps waiting. Past it, a hook is a new one's.
pub(super) const HOOK_COMES_LATE: Duration = Duration::from_secs(5);

/// How long after a wait began its `permission_prompt` notification may come (`question::NOTICE_MS`).
const NOTICE_COMES_LATE: Duration = Duration::from_millis(super::question::NOTICE_MS);

/// What joins a row's two sources. The harness leaving and a new process take it all.
#[derive(Debug, Default)]
pub(super) struct Joined {
    /// The times of the hooks' waits that are over on the row, by which each is known.
    over: Vec<u64>,
    /// What the row would say if no question were open, while `hooked` says that one is.
    under: Option<Said>,
    /// The last reported wait that ended.
    ended: Option<Ended>,
    interrupted: Option<Interrupted>,
    /// The hook of the turn's message has come.
    message: bool,
    /// The last thing the row said beside a wait: a turn that shows again once a wait is over was counted before.
    pub(super) counted: Option<(LiveState, u64)>,
    /// The permission requests the hooks told of whose prompt isn't over, as far as is known, the oldest first. Apart from
    /// `Entry::asked`, which an answer key empties though it answers the one that shows only.
    queue: Vec<Asked>,
    /// The time of the last wait that was found in `queue`.
    again: Option<u64>,
    /// The finished turn the row said until a subagent of it went on.
    pub(super) finished: Option<Said>,
    /// The subagents whose tool runs, the one that started last at the end.
    running: Vec<String>,
    /// The plan the turn left in its harness's side panel (#798).
    pub(super) plan: Plan,
    /// How the turn ends, where only the harness's reports say it (#799).
    pub(super) end: End,
    /// Who started Claude Code's turns (#813).
    pub(super) turns: Turns,
    /// What Antigravity has at work, and what its last `Stop` left there (#813).
    pub(super) agy_turns: antigravity::turns::Turns,
    /// When the time last started after which the wait for subagents ends (`Registry::time_subagent_wait`), by which its timer
    /// is known: one that an earlier wait left behind says nothing of this one.
    pub(super) timed: Option<Instant>,
}

#[derive(Debug)]
struct Ended {
    began: Instant,
    ended: Instant,
    kind: Option<BlockedKind>,
    /// A hook told of it too, so the next one is another wait's.
    claimed: bool,
}

/// The harness reported that the turn was cut short.
#[derive(Debug)]
struct Interrupted {
    at: Instant,
    /// The hook of that turn's message hasn't come yet (Esc right after sending).
    message_comes: bool,
    /// It came, and was refused.
    message_came: bool,
}

pub(super) fn waits(live: &LiveStatus) -> bool {
    matches!(live.state, LiveState::NeedsPermission | LiveState::NeedsQuestion)
}

pub(super) fn said(state: LiveState, phrase: &str, since_ms: u64) -> Said {
    Said {
        state,
        phrase: phrase.to_string(),
        detail: None,
        since_ms,
        woken: false,
    }
}

/// The subagent hook event `body` is of: Claude Code and Codex CLI name it, and Antigravity's is a conversation below another.
fn subagent_of(body: &Value) -> Option<&str> {
    let text = |key: &str| body.get(key).and_then(Value::as_str).filter(|id| !id.is_empty());
    let below = || text("conversationId").filter(|id| text("rootConversationId").is_some_and(|root| root != *id));
    text("agent_id").or_else(below)
}

impl Joined {
    /// What the row says in place of the hooks' wait that began at `since_ms`, once that is over on it.
    pub(super) fn in_place_of(&self, since_ms: u64) -> Option<Said> {
        self.under.clone().filter(|_| self.over.contains(&since_ms))
    }

    /// Forgets the requests that hook event `body` says are over.
    pub(super) fn followed(&mut self, body: &Value) {
        self.queue.retain(|asked| !asked.over(body));
    }

    /// The harness reported that its turn was cut short, and nothing has started another one.
    pub(super) fn was_cut_short(&self) -> bool {
        self.interrupted.is_some()
    }

    /// Whether a message's hook that comes now is of the turn that was cut short before it came.
    pub(super) fn message_is_of_the_cut_turn(&self) -> bool {
        let cut = self.interrupted.as_ref();
        cut.is_some_and(|cut| cut.message_comes && cut.at.elapsed() <= HOOK_COMES_LATE)
    }

    /// A message starts a turn, whose hook has come.
    pub(super) fn message_starts(&mut self) {
        self.interrupted = None;
        self.message = true;
    }

    /// The session's own turn is over, or a new one starts: its own prompts are gone, and a subagent's may still show.
    fn drop_own_requests(&mut self) {
        self.queue.retain(Asked::is_subagents);
    }

    /// Whether a hook that tells of a new wait tells late of the last reported one that ended.
    fn told_late(&self, next: &LiveStatus, notification: bool) -> bool {
        let question = next.state == LiveState::NeedsQuestion;
        self.ended.as_ref().is_some_and(|ended| {
            if notification {
                return ended.began.elapsed() <= NOTICE_COMES_LATE;
            }
            !ended.claimed
                && ended.began.elapsed() <= HOOK_COMES_LATE
                && (ended.kind == Some(BlockedKind::Question)) == question
        })
    }
}

impl Entry {
    /// Whether the harness's reports count for the row: it has reported since it is the row's, and its live status isn't
    /// switched off.
    pub(super) fn hears_reports(&self) -> bool {
        self.reports.spoke().is_some() && self.reports.spoke() == self.reporting_harness() && !self.reports_off()
    }

    /// Folds `report` into the records, and what it says of a wait or a turn into the row. Show it after
    /// (`show_status`).
    pub(super) fn hear(&mut self, report: StatusReport, now_ms: u64) {
        let harness = self.reporting_harness().map(String::from);
        let before = self.reports.standing(harness.as_deref());
        let root_before = self.reports.root(harness.as_deref());
        // A question that a harness queued is over by that one's word, whatever harness the row names, if any.
        let asker = self.asked.queued_by().map(String::from);
        let asker_before = self.reports.root(asker.as_deref());
        let planner_before = self.planner_says();
        self.reports.take(report, harness.as_deref(), now_ms);
        if self.reporter_ended() {
            return;
        }
        self.plan_reported(planner_before);
        let asker_now = self.reports.root(asker.as_deref());
        let goes_on = matches!(asker_now, Some((_, ReportedState::Working | ReportedState::Blocked)));
        if asker_now != asker_before && !goes_on {
            self.asked.turn_reported_over(now_ms);
        }
        if harness.is_none() {
            return;
        }
        if self.reports.root(harness.as_deref()) != root_before && self.follow_report(now_ms) {
            // The rest is of the conversation the row followed until now.
            return;
        }
        let root = self.reports.root(harness.as_deref());
        // With live status off a report changes nothing on the row; the guard reads the records themselves.
        if self.reports_off() {
            return;
        }
        let after = self.reports.standing(harness.as_deref());
        for wait in before.iter().filter(|w| !after.iter().any(|a| a.began == w.began)) {
            let claimed = wait.hook_ms.is_some() || !self.joined.queue.is_empty();
            if !claimed {
                // No hook named who asked: the subagent that started a tool last, if one did.
                self.joined.running.pop();
            }
            self.joined.ended = Some(Ended {
                began: wait.began_at,
                ended: Instant::now(),
                kind: wait.kind,
                claimed,
            });
            self.joined.over.extend(wait.hook_ms);
            self.joined.queue.retain(|asked| asked.said_ms() != wait.shown_ms);
        }
        if !before.is_empty() && after.is_empty() {
            self.wait_is_over(root.map(|(_, state)| state), now_ms);
        }
        for wait in after.iter().filter(|w| !before.iter().any(|b| b.began == w.began)) {
            self.join_what_waits(wait);
        }
        if root.map(|(order, _)| order) == root_before.map(|(order, _)| order) {
            return;
        }
        self.end_reported(root_before.map(|(_, state)| state), now_ms);
        match root.map(|(_, state)| state) {
            Some(ReportedState::Working) => self.turn_goes_on(now_ms),
            Some(ReportedState::Idle) => self.turn_left(root_before.map(|(_, state)| state), now_ms),
            Some(ReportedState::Blocked) => {}
            _ => self.joined.message = false,
        }
    }

    /// No reported wait stands any more, so whatever a hook told of one is over on the row too: one prompt shows at a time,
    /// and one queued behind it is reported anew. `root`: what the harness says of itself now.
    fn wait_is_over(&mut self, root: Option<ReportedState>, now_ms: u64) {
        self.joined.over.extend(self.asked.said_at());
        let waiting = self
            .hooked
            .as_ref()
            .filter(|live| waits(live))
            .map(|live| live.since_ms);
        self.joined.over.extend(waiting);
        // A subagent asked after its parent's turn had ended, and nothing says that another one works: the row says that
        // turn again, which was told and counted, but for one of Antigravity whose `Stop` was no Done until now.
        let rests = matches!(
            root,
            Some(ReportedState::Done | ReportedState::Error | ReportedState::Idle)
        );
        let finished = self.joined.finished.clone();
        if let Some(finished) = finished.filter(|_| rests && self.joined.running.is_empty()) {
            if !std::mem::take(&mut self.joined.end.uncounted) {
                self.joined.counted = Some((finished.state, finished.since_ms));
            }
            if root != Some(ReportedState::Error) {
                self.joined.end.resumed = false;
            }
            self.joined.agy_turns.over();
            self.put_under(finished);
        } else if waiting.is_some() {
            let stays = |under: &Said| {
                matches!(under.state, LiveState::Done | LiveState::Error) || under.phrase == WAITING_PHRASE
            };
            if !self.joined.under.as_ref().is_some_and(stays) {
                self.joined.under = Some(said(LiveState::Working, WORKING, now_ms));
            }
        }
        self.stuck.answered(now_ms);
    }

    /// A reported wait began: what the row said of one already, by a hook or a status line, was this one, or it is of a
    /// request that a hook told of and whose prompt hadn't shown (`Joined::queue`).
    fn join_what_waits(&mut self, wait: &Standing) {
        let question = wait.kind == Some(BlockedKind::Question);
        let queued: Vec<Said> = self.joined.queue.iter().filter_map(Asked::said).cloned().collect();
        let mut queued = queued.into_iter().filter(|said| {
            (said.state == LiveState::NeedsQuestion) == question && !self.reports.is_shown(said.since_ms)
        });
        let first = queued.next();
        let hook = self.hooked.as_ref().filter(|live| {
            waits(live) && !self.joined.over.contains(&live.since_ms) && !self.reports.is_joined(live.since_ms)
        });
        if let Some(told) = hook.map(Said::of) {
            // Of two that came before this report, it is of the older one, and the row goes on saying the newer.
            let shown_ms = first.map_or(told.since_ms, |first| first.since_ms);
            let since_ms = told.since_ms;
            self.reports.join(wait.began, Some(told), since_ms, Some(shown_ms));
        } else if let Some(prompt) = self.info.attention.as_ref().filter(|a| a.limited) {
            self.reports.join(wait.began, None, prompt.since_ms, None);
        } else if let Some(first) = first {
            // Which of several shows isn't known, so their words aren't used.
            let alone = queued.next().is_none();
            let since_ms = first.since_ms;
            self.joined.again = Some(since_ms);
            self.reports
                .join(wait.began, alone.then_some(first), since_ms, alone.then_some(since_ms));
        }
    }

    /// A hook event, `body`, tells of a wait it hadn't told of, `next`.
    pub(super) fn hook_waits(&mut self, next: &LiveStatus, body: &Value) {
        if !self.hears_reports() {
            return;
        }
        // Claude Code's `permission_prompt` comes seconds after the request and is never a wait of its own beside a reported
        // one.
        let notification = body["hook_event_name"] == "Notification";
        // Asked before the reported wait that stands: the hook of the one before it may come only now.
        if self.joined.told_late(next, notification) {
            self.joined.over.push(next.since_ms);
            if let Some(ended) = &mut self.joined.ended {
                ended.claimed = true;
            }
            return;
        }
        if body["hook_event_name"] == "PermissionRequest" {
            self.joined.queue.push(Asked::told(body, next));
        }
        let standing = self.reports.standing(self.reporting_harness());
        if let Some(first) = standing.first() {
            match standing.iter().find(|w| w.hook_ms.is_none()) {
                Some(unclaimed) => {
                    let said = Some(Said::of(next));
                    self.reports.join(unclaimed.began, said, u64::MAX, Some(next.since_ms));
                }
                None if notification => {}
                // A second request beside the first is a wait of its own, as it is with no reports.
                None => self.reports.replace(first.began, Said::of(next)),
            }
            return;
        }
        // One of the turn that was cut short, or a subagent's: then its report comes, and finds its words in the queue.
        let cut = self.joined.interrupted.as_ref();
        if cut.is_some_and(|cut| cut.at.elapsed() <= HOOK_COMES_LATE) {
            self.joined.over.push(next.since_ms);
        }
    }

    /// Notes whose hook event `body` is, before it is folded: which subagents' tools run, and the finished turn a
    /// subagent's event takes off the row.
    pub(super) fn note_subagent(&mut self, body: &Value) {
        let event = body.get("hook_event_name").and_then(Value::as_str);
        if let Some(agent) = subagent_of(body) {
            let ended = |live: &&LiveStatus| matches!(live.state, LiveState::Done | LiveState::Error);
            if let Some(live) = self.hooked.as_ref().filter(ended) {
                self.joined.finished = Some(Said::of(live));
            }
            self.joined.running.retain(|other| other != agent);
            if event == Some("PreToolUse") {
                self.joined.running.push(agent.to_string());
            }
            return;
        }
        // A notification names no subagent, though it may be of one's prompt.
        if event != Some("Notification") {
            self.joined.finished = None;
        }
        // The question the harness starts with has no hook, and no hook of its session is of it.
        if event == Some("SessionStart") && body["source"] != "compact" {
            self.joined.ended = None;
        }
    }

    /// Whether a prompt that Antigravity's status line tells of, while none is reported, can only be the last one's: the
    /// line was written before the answer.
    pub(super) fn prompt_told_late(&self) -> bool {
        let just_ended = |ended: &Ended| ended.ended.elapsed() <= HOOK_COMES_LATE;
        self.hears_reports()
            && (self.joined.interrupted.is_some() || self.joined.ended.as_ref().is_some_and(just_ended))
    }

    /// The harness works: whatever cut the last turn short is over. A message refused as that turn's was this one's, or
    /// this one's is on its way.
    fn turn_goes_on(&mut self, now_ms: u64) {
        if self.joined.interrupted.take().is_some_and(|i| i.message_came) {
            self.joined.message = true;
            self.put_under(said(LiveState::Working, "Thinking", now_ms));
        }
    }

    /// The harness is idle again. `before`: what it reported last. After a turn's end it says so once the person types,
    /// which changes nothing; in a turn it was cut short.
    fn turn_left(&mut self, before: Option<ReportedState>, now_ms: u64) {
        let message = std::mem::take(&mut self.joined.message);
        // A subagent's wait after its parent's turn had ended was in no turn that this could cut short.
        let after_the_end = before == Some(ReportedState::Blocked) && self.joined.finished.is_some();
        let ended = matches!(
            before,
            Some(ReportedState::Done | ReportedState::Error | ReportedState::Idle)
        );
        if ended || after_the_end || self.pending_done.is_some() {
            return;
        }
        let state = match &self.hooked {
            Some(live) if waits(live) => self.joined.under.as_ref().map(|under| under.state),
            live => live.as_ref().map(|live| live.state),
        };
        let in_turn = state == Some(LiveState::Working) && !self.waiting;
        if !in_turn && before.is_none() {
            return;
        }
        self.joined.drop_own_requests();
        self.joined.interrupted = Some(Interrupted {
            at: Instant::now(),
            message_comes: !message && !in_turn,
            message_came: false,
        });
        if in_turn {
            self.joined.agy_turns.over();
            self.joined.turns.cut_short();
            self.put_under(said(LiveState::Idle, "", now_ms));
        }
    }

    /// Puts `now` on the hooks' status, or under the question it says is open, which stays for the guard.
    pub(super) fn put_under(&mut self, now: Said) {
        match &mut self.hooked {
            Some(live) if !waits(live) => now.put_on(live),
            Some(_) => self.joined.under = Some(now),
            None => {}
        }
    }

    /// The hook of a message came. True where it is the one of a turn that was cut short before it came, which starts
    /// nothing.
    pub(super) fn message_came_late(&mut self) -> bool {
        self.joined.drop_own_requests();
        if self.joined.message_is_of_the_cut_turn()
            && let Some(cut) = &mut self.joined.interrupted
        {
            cut.message_comes = false;
            cut.message_came = true;
            // Until now the row said how the turn before it ended. Antigravity has no other event of the one cut short.
            if self.reports_its_ends() {
                self.put_under(said(LiveState::Idle, "", super::program_status::now_ms()));
            }
            return true;
        }
        self.joined.message_starts();
        false
    }

    /// Notes what `next`, the status an event folded to, says beside an open question. After an interrupt an event of the
    /// turn that was cut short doesn't start it again: it reads Idle, with its numbers.
    pub(super) fn note_under(&mut self, next: &mut LiveStatus) {
        let before = self.hooked.as_ref();
        if waits(next) {
            if before.is_none_or(|live| !waits(live)) {
                self.joined.under = Some(before.map_or_else(|| Said::of(&blank(next.since_ms)), Said::of));
            }
            return;
        }
        if self.joined.interrupted.is_some() && next.state == LiveState::Working {
            let since_ms = before
                .filter(|live| live.state == LiveState::Idle)
                .map_or(next.since_ms, |live| live.since_ms);
            said(LiveState::Idle, "", since_ms).put_on(next);
        }
        if before.is_some_and(waits) {
            let mut now = Said::of(next);
            if let Some(under) = self.joined.under.as_ref().filter(|under| under.state == now.state) {
                now.since_ms = under.since_ms;
            }
            self.joined.under = Some(now);
        }
    }

    /// Puts on the row what the hooks and the reports say together: the one writer of `info.live`, and of an attention
    /// with `asked_for`, which a wait gets on a row without a live status. None shows for a harness whose live status is
    /// switched off, whose row says what its output does alone. Call it after each change to `hooked`, the records, the
    /// row's harness, its `ssh` or that switch. True when the row changed.
    pub(super) fn show_status(&mut self) -> bool {
        let wait = self.reported_wait_at().filter(|_| !self.reports_off());
        if let Some(at) = wait {
            self.note_wait_after_end(at);
        }
        // Known no more once neither the status nor an open request has it.
        let mut known: Vec<u64> = self.asked.said_at().collect();
        known.extend(self.hooked.as_ref().filter(|live| waits(live)).map(|l| l.since_ms));
        self.joined.over.retain(|at| known.contains(at));
        // Its asker's live status has the say, whatever harness the row names; a row of a harness whose own is off says
        // nothing by itself.
        let asker_off = self.reports.is_off(self.asked.queued_by());
        let alone = || self.asked.queued_alone().filter(|_| !asker_off && !self.reports_off());
        let mut live = self.hooked.clone().or_else(alone);
        if let Some(live) = &mut live {
            if let Some(at) = wait {
                self.reports.says(at).put_on(live);
            } else if waits(live)
                && self.joined.over.contains(&live.since_ms)
                && let Some(under) = &self.joined.under
            {
                under.put_on(live);
            }
            // Beside the turn, so whatever else waits shows before it.
            if !waits(live)
                && let Some(queued) = self.asked.queued().filter(|_| !asker_off)
            {
                queued.put_on(live);
            }
        }
        let attention = match wait {
            Some(at) if live.is_none() => Some(self.reports.attention(at, self.info.attention.as_ref())),
            // The harness's own prompt, as its status line tells it, is the wait the row shows.
            Some(_) => self.beside_a_wait(|a| a.asked_for.is_none() && !a.limited),
            None => self.beside_a_wait(|a| a.asked_for.is_none()),
        };
        // What the row says beside a wait, but a finished turn, which `count_turn` notes.
        match &live {
            None => self.joined.counted = None,
            Some(live) if waits(live) || matches!(live.state, LiveState::Done | LiveState::Error) => {}
            live => self.joined.counted = turns::key(live.as_ref()),
        }
        // In place of the turn's end, once nothing else waits and that end is noted.
        if self.reports_off() {
            self.joined.plan.forget();
        }
        if let Some(live) = &mut live {
            let cut = self.joined.was_cut_short();
            self.joined.plan.put_on(live, cut);
        }
        let changed = self.info.live != live || self.info.attention != attention;
        self.info.live = live;
        self.info.attention = attention;
        changed
    }

    /// Whether the row shows a wait that only a report told of, while the harness's hooks speak too: its own hook may be on
    /// its way with the words (`notify::engine`).
    fn awaits_words(&self) -> bool {
        let wait = self.reported_wait_at().filter(|_| !self.reports_off());
        self.hooked.is_some() && wait.is_some_and(|at| !self.reports.in_a_hooks_words(at))
    }

    /// Whether the row shows a wait that a hook told of before another one's prompt was over: a request behind it, or the
    /// question the harness queued, which may show for the first time too (the notifier knows which it told).
    fn shows_again(&self) -> bool {
        let Some(shown) = self.info.live.as_ref().filter(|live| waits(live)) else {
            return false;
        };
        let queued = self
            .asked
            .queued()
            .is_some_and(|queued| queued.since_ms == shown.since_ms);
        let plan = self.joined.plan.shows();
        plan || queued || (self.reported_wait_at().is_some() && self.joined.again == Some(shown.since_ms))
    }

    /// What the row says beside a wait: a turn that left a plan to start is a finished one all the same, and so is one of
    /// Antigravity, whose plan's review shows in place of its Done and before it. None while any other wait shows, or
    /// nothing does.
    fn beside_waits(&self) -> Option<LiveStatus> {
        let mut live = self.info.live.clone()?;
        self.joined.plan.take_off(&mut live);
        let finished = self
            .hooked
            .as_ref()
            .filter(|now| self.reports_its_ends() && now.state == LiveState::Done);
        if let Some(finished) = finished.filter(|_| waits(&live)) {
            return Some(finished.clone());
        }
        (!waits(&live)).then_some(live)
    }

    fn beside_a_wait(&self, stays: impl Fn(&Attention) -> bool) -> Option<Attention> {
        self.info.attention.clone().filter(stays)
    }

    /// The one counting point: every writer of a finished turn's status calls this after `show_status`. Counts a turn that
    /// finished since the row last said something beside a wait (`turns::finished`), seen at once when `view` (read only
    /// then) shows the tab. `failed`: the event ended a turn that failed, whatever state the row shows.
    pub(super) fn count_turn(&mut self, before: Option<(LiveState, u64)>, failed: bool, view: &ViewSource) {
        let Some(live) = self.beside_waits() else {
            return;
        };
        if turns::finished(before, &live, failed) {
            let on_screen = turns::on_screen(&view(), &self.info.tab_id);
            self.turn_state.count(&mut self.info.turns, live.since_ms, on_screen);
        }
        self.joined.counted = turns::key(Some(&live));
    }

    /// `show_status` and `count_turn`. True when the row changed.
    pub(super) fn show_and_count(&mut self, failed: bool, view: &ViewSource) -> bool {
        let before = self.joined.counted;
        let changed = self.show_status();
        if self.info.state == SessionState::Running {
            self.count_turn(before, failed, view);
        }
        self.clear_stuck_outside_working();
        changed
    }

    /// `show_status`, where a finished turn that shows now is not to be counted, nor later. True when the row changed.
    pub(super) fn show_uncounted(&mut self) -> bool {
        let changed = self.show_status();
        if let Some(live) = self.beside_waits() {
            self.joined.counted = turns::key(Some(&live));
        }
        changed
    }
}

/// What the notifier needs to know of the rows' reported waits beside the rows, by tab id.
#[derive(Debug, Default)]
pub struct ReportedWaits {
    /// The wait may still get a hook's words (`Entry::awaits_words`).
    pub wordless: HashSet<String>,
    /// The wait is of a request that a hook told of before, and shows again.
    pub again: HashSet<String>,
    /// The rows whose Done is the end that they showed as a plan to start (#798), or had a wait of Antigravity in place of
    /// (#799), each with the time of that wait (`Plan::waited_as`, `End::waited_as`).
    pub plans: HashMap<String, u64>,
    /// The plans to start that an Esc took off their rows and the harness's next report may bring back, each with the time
    /// of its wait (`Plan::may_be_back`).
    pub closed: HashMap<String, u64>,
    /// The time of each row's last finished turn that no look saw as Done, since something else took its place at once
    /// (`Entry::passed_done`).
    pub passed: HashMap<String, u64>,
    /// The rows whose turn in `passed` background work brought (`LiveStatus::woken`).
    pub passed_woken: HashSet<String>,
    /// The call that nobody saw in each row that says that its command ended (`Attention::ended`).
    pub calls: HashMap<String, Attention>,
    /// When a terminal program last called in each row (`Entry::called_ms`), also one whose call is over by now.
    pub called: HashMap<String, u64>,
}

impl Registry {
    /// Hook event `body` arrived at `now_ms`, which had `prompt`, the person's words or the harness's own. What it says of
    /// the turn that it ends, where it is a main `Stop` (#813, `claude::turns`, `antigravity::turns`). Call it for each
    /// event, in the order they came: before the fold, which waits for the harness's version. Of the prompt no text is kept.
    /// A subagent of Antigravity that the row waits for no more, and that works on, has it wait again here, since its events
    /// fold into nothing.
    pub fn turn_end(&self, by: Reporter<'_>, body: &Value, prompt: Option<&str>, now_ms: u64) -> TurnEnd {
        let mut state = self.state.lock().unwrap();
        match by.agent {
            Some("claude") => state.folding_mut(by).map(|entry| TurnEnd {
                woken: entry.joined.turns.hear(body, prompt, now_ms),
                ..TurnEnd::default()
            }),
            Some("antigravity") => {
                // A subagent's events are of a conversation below the tab's, and count here as the tab's own do.
                let session = antigravity::turns::main_conversation(body).or(by.session);
                let entry = state.folding_mut(Reporter { session, ..by });
                let heard = entry.map(|entry| {
                    let end = entry.joined.agy_turns.hear(body, prompt.map(fingerprint));
                    (end, entry.subagent_works_after_all(now_ms))
                });
                if heard.is_some_and(|(_, changed)| changed) {
                    self.tx.send_replace(state.snapshot());
                }
                heard.map(|(end, _)| end)
            }
            // Codex CLI starts no turn by itself but for its `/goal`, which is the person's.
            _ => None,
        }
        .unwrap_or_default()
    }

    /// The rows as the notifier looks at them, and what it needs beside them. Read in one step: the words of a hook that
    /// came between two would be missed.
    pub fn snapshot_to_tell(&self) -> (SessionsSnapshot, ReportedWaits) {
        let state = self.state.lock().unwrap();
        let tabs = |is: &dyn Fn(&Entry) -> bool| {
            let those = state.open.iter().filter(|entry| is(entry));
            those.map(|entry| entry.info.tab_id.clone()).collect()
        };
        let plan = |entry: &Entry| {
            let live = entry.info.live.as_ref()?;
            let joined = &entry.joined;
            let since_ms = joined.plan.waited_as(live).or_else(|| joined.end.waited_as(live))?;
            Some((entry.info.tab_id.clone(), since_ms))
        };
        let waits = ReportedWaits {
            wordless: tabs(&|entry| entry.awaits_words()),
            again: tabs(&|entry| entry.shows_again()),
            plans: state.open.iter().filter_map(plan).collect(),
            closed: {
                let closed = |entry: &Entry| Some((entry.info.tab_id.clone(), entry.joined.plan.may_be_back()?));
                state.open.iter().filter_map(closed).collect()
            },
            passed: {
                let passed = |entry: &Entry| Some((entry.info.tab_id.clone(), entry.passed_done?));
                state.open.iter().filter_map(passed).collect()
            },
            passed_woken: tabs(&|entry| entry.passed_woken),
            calls: {
                let call = |entry: &Entry| Some((entry.info.tab_id.clone(), entry.call_behind_the_end()?.clone()));
                state.open.iter().filter_map(call).collect()
            },
            called: {
                let called = |entry: &Entry| Some((entry.info.tab_id.clone(), entry.called_ms?));
                state.open.iter().filter_map(called).collect()
            },
        };
        (state.snapshot(), waits)
    }
}

/// The recorded orders are in `tests/joined_status.rs`; here is what needs the clock moved.
#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::agents::claude::status::fold_event;
    use serde_json::{Value, json};

    /// A Claude Code tab in a turn.
    fn in_a_turn() -> Registry {
        let reg = Registry::new();
        let relaunch = Relaunch {
            elevated: false,
            profile_id: "pwsh".into(),
            agent: Some("claude".into()),
            cwd: "C:/work".into(),
            mode: None,
            name: "A".into(),
            preset: None,
        };
        let generation = reg.reserve("a", relaunch);
        reg.process_started("a", generation);
        says(&reg, ReportedState::Working);
        hook(&reg, "UserPromptSubmit", 1_000);
        reg
    }

    fn says(reg: &Registry, state: ReportedState) {
        let report = StatusReport {
            state,
            kind: (state == ReportedState::Blocked).then_some(BlockedKind::Permission),
            id: None,
            app: Some("claude-code".into()),
        };
        reg.status_reported("a", reg.generation("a").unwrap(), report);
    }

    fn hook(reg: &Registry, name: &str, at: u64) {
        let body: Value = json!({
            "hook_event_name": name, "notification_type": "permission_prompt", "tool_name": "Bash",
            "tool_input": {"command": "npm test"},
        });
        reg.update_live_event("a", &body, name == "UserPromptSubmit", |prev| {
            fold_event(prev, &body, at)
        });
    }

    fn state(reg: &Registry) -> LiveState {
        reg.row("a").unwrap().live.unwrap().state
    }

    /// Moves what is remembered of the last wait and the last interrupt `by` into the past.
    fn ago(reg: &Registry, by: Duration) {
        let mut state = reg.state.lock().unwrap();
        let joined = &mut state.open[0].joined;
        if let Some(ended) = &mut joined.ended {
            ended.began -= by;
            ended.ended -= by;
        }
        if let Some(cut) = &mut joined.interrupted {
            cut.at -= by;
        }
    }

    /// A hook that comes long after the last reported wait tells of a new one, should its own report never come: a wait
    /// the row left out would be the worse mistake.
    #[test]
    fn a_hook_long_after_a_reported_wait_is_a_new_one() {
        for (name, secs, waits) in [
            ("PermissionRequest", 4, false),
            ("PermissionRequest", 6, true),
            ("Notification", 6, false),
            ("Notification", 11, true),
        ] {
            let reg = in_a_turn();
            says(&reg, ReportedState::Blocked);
            says(&reg, ReportedState::Working);
            ago(&reg, Duration::from_secs(secs));
            hook(&reg, name, 9_000);
            let shows = state(&reg) == LiveState::NeedsPermission;
            assert_eq!(shows, waits, "{name} after {secs} s");
            assert!(reg.awaits_answer("a"), "{name} after {secs} s");
        }
    }

    /// The hook of a request right after one that both told of, whose own report is still on its way, shows at once.
    #[test]
    fn a_request_right_after_one_both_told_of_shows_before_its_report() {
        let reg = in_a_turn();
        says(&reg, ReportedState::Blocked);
        hook(&reg, "PermissionRequest", 2_000);
        says(&reg, ReportedState::Working);
        assert_eq!(state(&reg), LiveState::Working);
        hook(&reg, "PermissionRequest", 3_000);
        assert_eq!(state(&reg), LiveState::NeedsPermission);
        assert_eq!(reg.row("a").unwrap().live.unwrap().since_ms, 3_000);
        says(&reg, ReportedState::Blocked);
        assert_eq!(reg.row("a").unwrap().live.unwrap().since_ms, 3_000);
    }

    /// A message long after an Esc is the person's next one, though the hook of the one before it never came.
    #[test]
    fn a_message_long_after_an_esc_starts_a_turn() {
        for (secs, starts) in [(4, false), (6, true)] {
            let reg = in_a_turn();
            hook(&reg, "Stop", 2_000);
            says(&reg, ReportedState::Done);
            says(&reg, ReportedState::Working);
            says(&reg, ReportedState::Idle);
            ago(&reg, Duration::from_secs(secs));
            hook(&reg, "UserPromptSubmit", 9_000);
            assert_eq!(state(&reg) == LiveState::Working, starts, "after {secs} s");
        }
    }

    /// A request long after an Esc is a background subagent's, and nothing of the turn that was cut short.
    #[test]
    fn a_request_long_after_an_esc_shows_at_once() {
        for (secs, waits) in [(4, false), (6, true)] {
            let reg = in_a_turn();
            says(&reg, ReportedState::Idle);
            ago(&reg, Duration::from_secs(secs));
            hook(&reg, "PermissionRequest", 9_000);
            let shows = state(&reg) == LiveState::NeedsPermission;
            assert_eq!(shows, waits, "after {secs} s");
            assert!(reg.awaits_answer("a"), "after {secs} s");
            says(&reg, ReportedState::Blocked);
            let live = reg.row("a").unwrap().live.unwrap();
            assert_eq!((live.since_ms, live.detail.as_deref()), (9_000, Some("npm test")));
        }
    }

    /// A harness left while it waited, and the next one in the tab has nothing of it.
    #[test]
    fn a_new_process_starts_with_nothing_joined() {
        let reg = in_a_turn();
        says(&reg, ReportedState::Blocked);
        hook(&reg, "PermissionRequest", 2_000);
        says(&reg, ReportedState::Idle);
        reg.state.lock().unwrap().open[0].drop_harness_status();
        let row = reg.row("a").unwrap();
        assert_eq!((row.live, row.attention), (None, None));
        assert!(!reg.awaits_answer("a"));
        hook(&reg, "PermissionRequest", 3_000);
        assert_eq!(state(&reg), LiveState::NeedsPermission);
    }
}
