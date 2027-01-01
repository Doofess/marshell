//! Whether a question of the harness waits for the person in a tab's terminal, and the one step that writes to a terminal
//! only while none does (#510, #715).
//!
//! StackADE passes a permission request on at once, so the harness asks in its own terminal, and text typed there then
//! would answer it (a digit, `y`). The row's status says that a question waits, but the harness goes on reporting whatever
//! runs beside it (another tool, a subagent), and with live status off there is no status. So the request itself is kept
//! here, until something says that it is over, and the row goes on saying what it wants meanwhile (`Entry::keep_asking`).
//! No harness reports the person's answer, so the key that gives one ends every open request and turns the row to plain
//! Working (`Entry::answered_by`, #719).
//!
//! Codex CLI also queues a question while it works, which the person opens and answers when they like (`Queued`, #797). It is
//! kept here too, apart from the requests: no key ends it, since the answer is a message, which has a hook.

use super::joined::waits;
use super::program_status::now_ms;
use super::{Entry, Registry, Reporter, State, ViewSource};
use crate::agents::claude::panel::plan_fingerprint;
use crate::agents::claude::status::is_question_tool;
use crate::agents::common::{WORKING, blank};
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus, SessionMode, SessionState};

/// How long after a permission request its `permission_prompt` notification may come: Claude Code sends it about six
/// seconds after it asked. No longer than that needs, since a prompt whose request never reached StackADE is told by the
/// notification alone.
pub(super) const NOTICE_MS: u64 = 10_000;

/// What the person typed in a terminal, as far as it can answer a question there (`server::reports::typed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Typed {
    /// Enter: an answer, a yes or a no.
    Answer,
    /// Esc: an answer too, a no. It also dismisses the harness's own question, whichever step that is at.
    Esc,
    /// A number key: an answer too, but within text it is text ("use port 3000").
    Digit,
    /// An arrow, Tab, Page Up or Page Down, or a mouse button, which only moves in a prompt or brings the focus to the
    /// terminal: every question stays open.
    Step,
    /// Anything else: a letter, a paste, text StackADE fills in. It may have answered (Codex CLI takes `y`), so StackADE
    /// types there again and the harness's next event sets the row, but the row itself claims nothing.
    Text,
}

/// The questions of a row that are not over, as far as the harness's events and the person's keys say.
#[derive(Debug, Default)]
pub(super) struct Questions {
    /// Oldest first.
    asked: Vec<Asked>,
    /// The person is typing text, until Enter or Esc ends it or a new request comes. It may have answered `asked`
    /// (`Typed::Text`), and a digit is part of it.
    text: bool,
    answered: Option<Answered>,
    queued: Option<Queued>,
}

/// A question the harness queued beside a turn that goes on (`agents::queues_question`): of several, the last. No key
/// ends it, since the turn goes on under it, and neither does the harness's `working`: the row says it wherever the turn
/// would show (`Entry::show_status`), and a permission request that comes meanwhile shows before it.
#[derive(Debug)]
pub(super) struct Queued {
    /// The harness that asks it, and its session.
    agent: String,
    session: Option<String>,
    /// The call that asks it.
    call: Value,
    since_ms: u64,
    /// Another session started or got a message since, and the one that asks has said nothing after it
    /// (`Entry::another_session`): over on the row and for StackADE's own typing, unless that one speaks again.
    aside: bool,
    /// When the harness reported that the turn is over, with no hook that says so: over on the row, and for StackADE's own
    /// typing once a key is typed after it, since a report alone opens nothing (`registry::joined`).
    over_ms: Option<u64>,
    /// The row's status went with a session that ended or was replaced (`Entry::still_queued`), so the question shows with
    /// none under it: the guard must not be closed by a wait the row says nothing of.
    alone: bool,
}

impl Queued {
    /// Whether session `id` of `agent` asks it, as far as is known.
    fn is_of(&self, agent: Option<&str>, id: Option<&str>) -> bool {
        let same = |own: Option<&str>, other: Option<&str>| own.is_none() || other.is_none() || own == other;
        same(Some(&self.agent), agent) && same(self.session.as_deref(), id)
    }
}

/// The wait that an answer key turned to plain Working.
#[derive(Debug)]
struct Answered {
    /// What the row said until then.
    said: Said,
    at_ms: u64,
    /// One request was open, so a late notification can only be of that one. With more, it may be of the next prompt.
    alone: bool,
}

impl Questions {
    fn open(&self) -> bool {
        !self.text && !self.asked.is_empty()
    }

    /// Whether a prompt the harness tells of at `at_ms`, with no request of its own, is the answered wait, told late: it
    /// comes as soon after that wait's request as its notification does (`NOTICE_MS`).
    fn told_late(&self, at_ms: u64) -> bool {
        let of = |a: &Answered| a.alone && at_ms.saturating_sub(a.said.since_ms) <= NOTICE_MS;
        self.answered.as_ref().is_some_and(of)
    }

    /// What the row says of the question the harness queued, until it is over there.
    pub(super) fn queued(&self) -> Option<Said> {
        let stands = |queued: &&Queued| queued.over_ms.is_none() && !queued.aside;
        let queued = self.queued.as_ref().filter(stands)?;
        Some(Said {
            state: LiveState::NeedsQuestion,
            phrase: "Has a Question".to_string(),
            detail: None,
            since_ms: queued.since_ms,
        })
    }

    /// The status of a row that has none but the queued question (`Queued::alone`).
    pub(super) fn queued_alone(&self) -> Option<LiveStatus> {
        self.queued.as_ref().filter(|queued| queued.alone)?;
        let mut live = blank(0);
        self.queued()?.put_on(&mut live);
        Some(live)
    }

    /// The harness that queued the question.
    pub(super) fn queued_by(&self) -> Option<&str> {
        self.queued.as_ref().map(|queued| queued.agent.as_str())
    }

    /// The harness reported that its turn is over, which drops the question it queued.
    pub(super) fn turn_reported_over(&mut self, now_ms: u64) {
        if let Some(queued) = &mut self.queued {
            queued.over_ms.get_or_insert(now_ms);
        }
    }

    /// The harness that queued a question is gone from the front of its shell, perhaps without a word: nothing else would
    /// end that question.
    pub(super) fn asker_gone(&mut self) {
        self.queued = None;
    }

    /// Takes the queued question out where session `id` of `agent` isn't the one that asks it: the end of that session, and
    /// of all the row had from it, must not end this (`Entry::still_queued`).
    pub(super) fn take_anothers(&mut self, agent: &str, id: Option<&str>) -> Option<Queued> {
        self.queued.take_if(|queued| !queued.is_of(Some(agent), id))
    }

    /// Takes the queued question out, put aside as `Entry::another_session` does, where the session the row follows is
    /// replaced by another one of its harness (`Entry::conversation_starts`).
    pub(super) fn take_aside(&mut self) -> Option<Queued> {
        self.queued.take().map(|queued| Queued { aside: true, ..queued })
    }

    /// What of the shell panel's shell goes with it to its row (`Registry::adopt`): the question the harness queued. The
    /// panel keeps no request (`Registry::question_asked`) and notes no key, so the rest is as new.
    pub(super) fn carried(self) -> Self {
        Self {
            queued: self.queued,
            ..Self::default()
        }
    }

    /// The time of each open request's wait, as the row's status had it.
    pub(super) fn said_at(&self) -> impl Iterator<Item = u64> + '_ {
        self.asked.iter().filter_map(Asked::said_ms)
    }

    /// Keeps a new request, beside those still open. Its prompt takes the keys from here on, and its notification is its
    /// own, never the answered one's.
    fn ask(&mut self, request: &Value) {
        if self.text {
            self.asked.clear();
        }
        self.text = false;
        self.answered = None;
        self.asked.push(Asked::of(request));
    }
}

/// A permission request StackADE passed on.
#[derive(Debug)]
pub(super) struct Asked {
    /// The call it asks about.
    tool: Value,
    /// Of a call that writes the plan of Claude Code's side panel only a fingerprint, since that plan's text is kept nowhere
    /// (#798). `ran_as` works out the same one.
    input: Value,
    /// The subagent that asks; null for the session itself.
    agent: Value,
    /// What the row says of it, once its status was folded. None for good on a row with no status.
    said: Option<Said>,
    /// Something was typed in the terminal since it came.
    keyed: bool,
}

/// What a live status says, a permission request among it, without its model and its numbers.
#[derive(Debug, Clone)]
pub(super) struct Said {
    pub(super) state: LiveState,
    pub(super) phrase: String,
    pub(super) detail: Option<String>,
    pub(super) since_ms: u64,
}

impl Said {
    pub(super) fn of(live: &LiveStatus) -> Self {
        Self {
            state: live.state,
            phrase: live.phrase.clone(),
            detail: live.detail.clone(),
            since_ms: live.since_ms,
        }
    }

    /// Has `live` say this, and keep the rest.
    pub(super) fn put_on(&self, live: &mut LiveStatus) {
        live.state = self.state;
        live.phrase = self.phrase.clone();
        live.detail = self.detail.clone();
        live.since_ms = self.since_ms;
    }
}

impl Asked {
    fn of(request: &Value) -> Self {
        let input = &request["tool_input"];
        Self {
            tool: request["tool_name"].clone(),
            input: plan_fingerprint(input).map_or_else(|| input.clone(), Value::from),
            agent: request["agent_id"].clone(),
            said: None,
            keyed: false,
        }
    }

    /// `request`, and `live`, the status it folded to.
    pub(super) fn told(request: &Value, live: &LiveStatus) -> Self {
        Self {
            said: Some(Said::of(live)),
            ..Self::of(request)
        }
    }

    pub(super) fn said(&self) -> Option<&Said> {
        self.said.as_ref()
    }

    pub(super) fn said_ms(&self) -> Option<u64> {
        Some(self.said()?.since_ms)
    }

    pub(super) fn is_subagents(&self) -> bool {
        !self.agent.is_null()
    }

    /// Whether hook event `body` says that the question is over: its call ran, or the session started, ended or was
    /// interrupted, by its own word and never a subagent's; a subagent's also ends with that subagent. A `Stop` doesn't: a
    /// subagent's question outlives the turn, and Codex CLI sent one while its approval waited
    /// (`docs/research/2026-12-26-harness-status-live-check.md`, finding 4), but for `Entry::ends_reviewed_turn`. Nor does a
    /// `UserPromptSubmit`: Claude Code sends one by itself when a background subagent finishes, while another's question may
    /// be open (`docs/research/2026-10-21-exit-gaps-live-check.md`, finding 1). A refusal has no event of its own; the key
    /// that gives it is what ends that request (`Entry::answered_by`). No key but Esc ends the harness's own question, and
    /// one that ended without it may have no result, so there both events of the turn do, once something was typed since it
    /// came (`keyed`).
    pub(super) fn over(&self, body: &Value) -> bool {
        match body.get("hook_event_name").and_then(Value::as_str) {
            Some("PostToolUse") => {
                body["tool_name"] == self.tool && body["agent_id"] == self.agent && self.ran_as(&body["tool_input"])
            }
            // One that names no subagent would match the session's own questions.
            Some("SubagentStop") => body["agent_id"].is_string() && body["agent_id"] == self.agent,
            // A compaction goes on with the same session, and Claude Code starts one by itself while a subagent's prompt may
            // be open (`docs/research/2026-12-09-session-end-order.md`).
            Some("SessionStart") if body["source"] == "compact" => false,
            Some("SessionStart" | "Interrupt" | "SessionEnd") => body.get("agent_id").is_none(),
            Some("Stop" | "UserPromptSubmit") => self.keyed && self.is_question() && body.get("agent_id").is_none(),
            _ => false,
        }
    }

    /// Whether it is a question of the harness's own, which Claude Code sends a permission request for too. Read from the
    /// request, never from what the row says of it: with live status off the row says nothing, and an answer key would
    /// then end a question that has steps left.
    fn is_question(&self) -> bool {
        is_question_tool(&self.tool)
    }

    /// Whether a call that ran with `input` is the one asked about. Codex CLI's request says more than its result does (a
    /// `description`), so each field of `input` is looked for in the request's. The result of the harness's own question may
    /// say more than was asked, the answers among it, and it asks one at a time, so any result of it is the one.
    fn ran_as(&self, input: &Value) -> bool {
        if self.is_question() {
            return true;
        }
        if let Some(ran) = plan_fingerprint(input) {
            return self.input == ran;
        }
        match (input.as_object(), self.input.as_object()) {
            (Some(ran), Some(asked)) => ran.iter().all(|(key, value)| asked.get(key) == Some(value)),
            _ => *input == self.input,
        }
    }
}

impl Entry {
    /// Whether a question waits for the person in the terminal, as far as StackADE can tell. Any key typed since counts as
    /// the answer to one that only the status tells: a dialog dismissed with Escape sends no hook, so the row goes on
    /// saying that it waits. One the harness reports itself (`registry::program_status`) is over when it says so, never by a key.
    ///
    /// Asked of what the hooks and the person's keys say (`hooked`), never of the row: a report that a wait is over takes
    /// it off the row, and must not let StackADE type into a prompt a hook knew of (`registry::joined`).
    fn awaits_answer(&self) -> bool {
        let typed_since = |ms: u64| self.last_input_ms.is_some_and(|at| at >= ms);
        let queued = self.asked.queued.as_ref();
        self.asked.open()
            || self.agent_prompt
            || self.reports_a_wait()
            || queued.is_some_and(|queued| !queued.aside && !queued.over_ms.is_some_and(typed_since))
            || self.hooked.as_ref().is_some_and(|live| {
                matches!(live.state, LiveState::NeedsPermission | LiveState::NeedsQuestion)
                    && !typed_since(live.since_ms)
            })
    }

    /// Hook event `body` of `by` arrived from the tab's process. Where the session that queued the question sent it, that one
    /// is back from behind another session's (`another_session`), or over: with the session's next message, its turn's end
    /// or an interrupt, and with the session itself. Whatever harness the row names, if any, and whichever session it
    /// follows (`takes_reports_of`): who asked says whose word it is, and nobody else could end it. True when the row
    /// changed. `view`: as `Entry::count_turn` takes it.
    fn asker_spoke(&mut self, by: Reporter<'_>, body: &Value, view: &ViewSource) -> bool {
        let own = body.get("agent_id").is_none();
        let Some(queued) = self.asked.queued.as_mut() else {
            return false;
        };
        if !own || !queued.is_of(by.agent, by.session) {
            return false;
        }
        queued.aside = false;
        // Shown now: a row that names no harness, or another, folds nothing of the event.
        match body.get("hook_event_name").and_then(Value::as_str) {
            // As for `Asked::over`: the turn goes on with it.
            Some("SessionStart") if body["source"] == "compact" => self.show_status(),
            // The turn that asked goes on too, so what another session finished behind the question is no news now.
            Some("UserPromptSubmit") => {
                self.asked.queued = None;
                self.show_uncounted()
            }
            Some("Stop" | "Interrupt" | "SessionStart" | "SessionEnd") => {
                self.asked.queued = None;
                self.show_and_count(false, view)
            }
            _ => self.show_status(),
        }
    }

    /// Raises the question that hook event `body` of `by` queues.
    fn queue_question(&mut self, by: Reporter<'_>, body: &Value) {
        // One of a turn that was cut short is over already.
        if let Some(agent) = by.agent.filter(|agent| crate::agents::queues_question(agent, body))
            && !self.joined.was_cut_short()
        {
            let call = &body["tool_use_id"];
            let again = |queued: &Queued| queued.call == *call && queued.is_of(by.agent, by.session);
            if !self.asked.queued.as_ref().is_some_and(again) {
                self.asked.queued = Some(Queued {
                    agent: agent.to_string(),
                    session: by.session.map(String::from),
                    call: call.clone(),
                    since_ms: now_ms(),
                    aside: false,
                    over_ms: None,
                    alone: false,
                });
            }
        }
    }

    /// `agent`'s session `id` started in the tab, or a turn of it did. Beside a question that another session queued it is
    /// the next conversation, after a turn that failed with no hook (`/new`, a harness started again), or one a tool of
    /// that turn runs. The two look the same until the first session speaks again (`asker_spoke`), which only the latter
    /// lets it do; so the question goes until then. It never waits for good behind a turn that is gone, and before #797
    /// StackADE typed beside it anyway. Not for a session known to run in the background. True when the row changed.
    pub(super) fn another_session(&mut self, agent: &str, id: Option<&str>) -> bool {
        if self.behind_at_prompt(id) {
            return false;
        }
        self.joined.plan.session_speaks(agent, id);
        if let Some(queued) = &mut self.asked.queued
            && !queued.is_of(Some(agent), id)
        {
            queued.aside = true;
        }
        self.show_status()
    }

    /// Another session than the one that asks `queued` ended (`Questions::take_anothers`), or took that one's place on the
    /// row (`Questions::take_aside`): the question stays. `had_status`: the row had a status until then. True when the row
    /// changed.
    pub(super) fn still_queued(&mut self, queued: Queued, had_status: bool) -> bool {
        let alone = queued.alone || (had_status && self.hooked.is_none());
        self.asked.queued = Some(Queued { alone, ..queued });
        self.show_status()
    }

    /// What `typed` says to the questions in the terminal. An answer key ends every open permission request, and turns a
    /// row that shows one to plain Working (#719): no harness reports the answer, or which request it was for, and what
    /// comes next is the harness's own word. The harness's own question can have several steps, so while one is open only
    /// Esc ends anything: it dismisses the question with no event, and the row says it until the next one. True when the
    /// row changed.
    pub(super) fn answered_by(&mut self, typed: Typed, now_ms: u64) -> bool {
        for asked in &mut self.asked.asked {
            asked.keyed = true;
        }
        let running = self.info.state == SessionState::Running;
        let live = self.hooked.as_mut().filter(|_| running);
        let question = live.as_ref().is_some_and(|live| live.state == LiveState::NeedsQuestion)
            || self.asked.asked.iter().any(Asked::is_question);
        if typed == Typed::Step || (question && typed != Typed::Esc) {
            return false;
        }
        if typed == Typed::Text || (typed == Typed::Digit && self.asked.text) {
            self.asked.text = true;
            return false;
        }
        self.asked.text = false;
        let alone = self.asked.asked.len() == 1;
        self.asked.asked.clear();
        let Some(live) = live.filter(|live| live.state == LiveState::NeedsPermission) else {
            return false;
        };
        let said = Said::of(live);
        // Where the harness has reported the end already, the row stays as that left it: a key alone starts no turn.
        let now = self.joined.in_place_of(said.since_ms).unwrap_or_else(|| Said {
            state: LiveState::Working,
            phrase: WORKING.to_string(),
            detail: None,
            since_ms: now_ms,
        });
        now.put_on(live);
        self.asked.answered = Some(Answered {
            said,
            at_ms: now.since_ms,
            alone,
        });
        self.stuck.answered(now_ms);
        self.show_status()
    }

    /// The row's status as it was before an answer key turned it to plain Working, while the row still says that: what the
    /// harness's next event folds from, so it sets the row as if nobody had guessed at the answer. None otherwise.
    fn before_answer(&self) -> Option<LiveStatus> {
        let Answered { said, at_ms, .. } = self.asked.answered.as_ref()?;
        let live = self.hooked.as_ref()?;
        let left = live.state == LiveState::Working && live.phrase == WORKING && live.since_ms == *at_ms;
        left.then(|| LiveStatus {
            state: said.state,
            phrase: said.phrase.clone(),
            detail: said.detail.clone(),
            since_ms: said.since_ms,
            ..live.clone()
        })
    }

    /// Whether hook event `body` ends the turn of a Codex CLI that reviews its own requests: one StackADE launched in Full
    /// auto (`--approve-for-me`). Its reviewer may have refused a request with no event, so the end of the turn is what
    /// says that its questions are over. In no other mode: there Codex sent a `Stop` while an approval was still open
    /// (`docs/research/2026-12-26-harness-status-live-check.md`, finding 4), and text typed then would answer it. Nor for
    /// a Codex typed in the tab, whose mode StackADE doesn't know.
    fn ends_reviewed_turn(&self, body: &Value) -> bool {
        body.get("hook_event_name").and_then(Value::as_str) == Some("Stop")
            && body.get("agent_id").is_none()
            && self.info.agent.as_deref() == Some("codex")
            && self.launched_running()
            && self.displaced_by.is_none()
            && self.info.mode == Some(SessionMode::FullAuto)
    }

    /// Keeps `next`, the status an event folded to, saying what an open question wants: what runs beside the question, and
    /// the end of the turn, take no "needs you" off the row. Only the state and its words are kept; the model, the numbers
    /// and the recap are the event's. The wait keeps its time, which is what makes it one notification
    /// (`notify::engine`), also where the row goes back to an earlier question once a later one is over.
    pub(super) fn keep_asking(&self, next: &mut LiveStatus) {
        // A permission request of its own, or a question of the harness: the row says that one.
        if matches!(next.state, LiveState::NeedsPermission | LiveState::NeedsQuestion) {
            return;
        }
        let latest = self.asked.asked.iter().rev().find_map(|asked| asked.said.as_ref());
        let Some(said) = latest.filter(|_| self.asked.open()) else {
            return;
        };
        next.state = said.state;
        next.phrase = said.phrase.clone();
        next.detail = said.detail.clone();
        next.since_ms = self
            .hooked
            .as_ref()
            .filter(|live| live.state == said.state)
            .map_or(said.since_ms, |live| live.since_ms);
    }

    /// Notes on the kept request `body` what `next`, the status it folded to, says of it, for `keep_asking`.
    fn note_said(&mut self, body: &Value, next: &LiveStatus) {
        let of = Asked::of(body);
        let mut open = self.asked.asked.iter_mut().filter(|asked| asked.said.is_none());
        if let Some(asked) = open.find(|a| a.tool == of.tool && a.input == of.input && a.agent == of.agent) {
            asked.said = Some(Said {
                state: next.state,
                phrase: next.phrase.clone(),
                detail: next.detail.clone(),
                since_ms: next.since_ms,
            });
        }
    }
}

impl Registry {
    /// Keeps permission request `request`, which StackADE passes on, until its question is over. Only for a row that takes
    /// the reports of the session it came from.
    pub fn question_asked<'a>(&self, by: impl Into<Reporter<'a>>, request: &Value) {
        if let Some(entry) = self.state.lock().unwrap().open_folding_mut(by.into()) {
            entry.asked.ask(request);
        }
    }

    /// Forgets each kept request whose question hook event `body` says is over (`Asked::over`, `Entry::ends_reviewed_turn`),
    /// and keeps the question that it queues (`Entry::queue_question`), which the event's fold then shows. That one also for
    /// the shell panel's shell, whose status its row takes over (`adopt`). Call it for each event of the tab's process,
    /// also one of another harness than the row's: only the end of a queued question is read from that
    /// (`Entry::asker_spoke`).
    pub fn question_followed<'a>(&self, by: impl Into<Reporter<'a>>, body: &Value) {
        let by = by.into();
        let view = self.view_source();
        let mut state = self.state.lock().unwrap();
        self.hear_asker(&mut state, by, body, &view);
        if let Some(entry) = state.folding_mut(by) {
            entry.queue_question(by, body);
        }
        if let Some(entry) = state.open_folding_mut(by) {
            // Once text was typed no request is kept past the next event, which sets the row.
            let all = entry.asked.text || entry.ends_reviewed_turn(body);
            entry.asked.asked.retain(|asked| !all && !asked.over(body));
            entry.joined.followed(body);
        }
    }

    /// Permission request `request` arrived: a word of the turn that asks for it, which brings back a question the turn
    /// queued (`Entry::asker_spoke`). Call it for each one, also one the row doesn't take (`question_asked`).
    pub fn asker_asks<'a>(&self, by: impl Into<Reporter<'a>>, request: &Value) {
        let view = self.view_source();
        self.hear_asker(&mut self.state.lock().unwrap(), by.into(), request, &view);
    }

    /// `Entry::asker_spoke`, in the open row or the shell panel's shell, whose turns the window is told too. Broadcasts when
    /// either changed. Only for the process the tab runs: the word of one that a Restart replaced is of another question.
    fn hear_asker(&self, state: &mut State, by: Reporter<'_>, body: &Value, view: &ViewSource) {
        if state.reported_by_mut(by).is_some_and(|e| e.asker_spoke(by, body, view)) {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// `update_live`, for hook event `body`: what a permission request folds to is what the row goes on saying while its
    /// question is open, whatever later events fold to (`Entry::keep_asking`). Noted in the same step, so no other event's
    /// fold comes between. After an answer key, the event folds from what the row said before it (`Entry::before_answer`).
    /// `message`: the event is the person's own message, which alone starts a turn after one the harness reported as cut
    /// short (`registry::joined`).
    pub fn update_live_event<'a>(
        &self,
        by: impl Into<Reporter<'a>>,
        body: &Value,
        message: bool,
        f: impl FnOnce(Option<&LiveStatus>) -> Option<LiveStatus>,
    ) {
        let event = body.get("hook_event_name").and_then(Value::as_str);
        let by = by.into();
        let view = self.view_source();
        self.update_live_with(by, |entry| {
            entry.note_subagent(body);
            entry.note_plan(by.agent, body);
            if message && entry.message_came_late() {
                return None;
            }
            entry.note_end(body, message);
            // A notification that says nothing of the status keeps the one it is given, so it gets the row's own.
            let notification = event == Some("Notification");
            let before = entry.before_answer().filter(|_| !notification);
            let mut next = f(before.as_ref().or(entry.hooked.as_ref()))?;
            if entry.holds_end(body, &mut next, &view) {
                return None;
            }
            if event == Some("PermissionRequest") {
                entry.note_said(body, &next);
            } else if next.state == LiveState::NeedsPermission && entry.asked.told_late(next.since_ms) {
                // It would raise the wait the person just ended, and tell it, a second time.
                return None;
            }
            let known = entry
                .hooked
                .as_ref()
                .filter(|live| waits(live))
                .map(|live| live.since_ms);
            if waits(&next) && known != Some(next.since_ms) {
                entry.hook_waits(&next, body);
            }
            entry.note_under(&mut next);
            entry.keep_asking(&mut next);
            Some(next.into())
        });
    }

    /// Whether a question waits for the person in the open tab's terminal: a permission request passed on and not
    /// answered since (`Questions::open`), a prompt its status line reports, until a key that may have answered it is typed
    /// there, a wait it reports in its output, until it reports its end, or a question its status alone shows, until any
    /// key is.
    pub fn awaits_answer(&self, tab_id: &str) -> bool {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .is_some_and(Entry::awaits_answer)
    }

    /// Runs `write` only while no question waits in the tab (`awaits_answer`), and gives None, with nothing run, while one
    /// does. The check and `write` are one step, under the lock a request is kept and a status is changed under, so no
    /// question comes between them (#510). `write` must not touch the registry, and must do nothing slow: a write to a
    /// terminal is a channel send (`Session::write_input`).
    pub fn unless_asking<R>(&self, tab_id: &str, write: impl FnOnce() -> R) -> Option<R> {
        self.unless_asking_then(tab_id, write, |_| false)
    }

    /// `unless_asking`, for text that counts as typed in the terminal (`note_input`), in the same step: noted after it, it
    /// would count as the answer to a question that came in between.
    pub fn type_unless_asking<R>(&self, tab_id: &str, write: impl FnOnce() -> R) -> Option<R> {
        self.unless_asking_then(tab_id, write, |entry| entry.typed(Typed::Text))
    }

    /// `written` changes the row once `write` has run, and says whether the list changed.
    fn unless_asking_then<R>(
        &self,
        tab_id: &str,
        write: impl FnOnce() -> R,
        written: impl FnOnce(&mut Entry) -> bool,
    ) -> Option<R> {
        let mut state = self.state.lock().unwrap();
        let row = state.open.iter().position(|e| e.info.tab_id == tab_id);
        // Refused while a question waits: the text would be its answer.
        if row.is_some_and(|at| state.open[at].awaits_answer()) {
            return None;
        }
        let result = write();
        if row.is_some_and(|at| written(&mut state.open[at])) {
            self.tx.send_replace(state.snapshot());
        }
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pty::{Mark, ReportedState, StatusReport};
    use crate::registry::{HarnessReport, Relaunch};
    use serde_json::json;

    /// A registry with tab "a", launched as `agent`.
    fn launched(agent: &str) -> Registry {
        let reg = Registry::new();
        reg.reserve(
            "a",
            Relaunch {
                elevated: false,
                profile_id: "test".into(),
                agent: Some(agent.into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "A".into(),
                preset: None,
            },
        );
        reg
    }

    fn request() -> Value {
        json!({
            "hook_event_name": "PermissionRequest", "session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": "npm test", "description": "Allow running the tests?"},
        })
    }

    fn event(name: &str) -> Value {
        json!({"hook_event_name": name, "session_id": "s1"})
    }

    fn ran(command: &str) -> Value {
        json!({
            "hook_event_name": "PostToolUse", "session_id": "s1", "tool_name": "Bash",
            "tool_input": {"command": command},
        })
    }

    /// The tool event of a question that Codex CLI's `session` queues.
    fn queues(session: &str) -> Value {
        json!({
            "hook_event_name": "PreToolUse", "session_id": session, "tool_name": "request_user_input_async",
            "tool_input": {"questions": []}, "tool_use_id": "call_1",
        })
    }

    /// #715: a request StackADE passed on is a question in the terminal, and nothing is written behind it, though the row
    /// has no status (live status off). A tool that ran beside it, a subagent's events and a `Stop` don't end it.
    #[test]
    fn nothing_is_written_while_a_passed_request_waits() {
        let reg = launched("claude");
        assert_eq!(reg.unless_asking("a", || "typed"), Some("typed"));
        reg.question_asked("a", &request());
        let subagent = json!({"hook_event_name": "SessionStart", "session_id": "s1", "agent_id": "x"});
        for beside in [ran("cargo check"), event("PreToolUse"), event("Stop"), subagent] {
            reg.question_followed("a", &beside);
            let mut wrote = false;
            assert_eq!(reg.unless_asking("a", || wrote = true), None, "{beside}");
            assert_eq!(reg.type_unless_asking("a", || wrote = true), None, "{beside}");
            assert!(!wrote, "written behind the question: {beside}");
            assert!(reg.awaits_answer("a"), "{beside}");
        }
        assert_eq!(
            reg.unless_asking("b", || "typed"),
            Some("typed"),
            "a tab with no question"
        );
    }

    /// #797: the question Codex CLI queues beside its turn closes the guard as a request does, though the row has no status
    /// (live status off). Its reported end opens it with the next key, also there. The same words of another harness are no
    /// question of its own.
    #[test]
    fn nothing_is_written_while_a_queued_question_waits() {
        let by = |agent| Reporter {
            agent: Some(agent),
            ..Reporter::from("a")
        };
        let of = |agent| {
            let reg = launched(agent);
            reg.process_started("a", reg.generation("a").unwrap());
            reg.live_status_off(&["codex".into()]);
            reg.question_followed(by(agent), &queues("s1"));
            reg
        };
        for other in ["claude", "antigravity"] {
            assert!(!of(other).awaits_answer("a"), "{other}");
        }
        for over in ["UserPromptSubmit", "Stop", "Interrupt", "SessionEnd"] {
            let reg = of("codex");
            for typed in [Typed::Text, Typed::Digit, Typed::Answer, Typed::Esc] {
                reg.note_typed("a", typed);
                assert_eq!(reg.unless_asking("a", || "typed"), None, "{typed:?}");
            }
            assert_eq!(reg.row("a").unwrap().live, None);
            reg.question_followed(by("codex"), &event(over));
            assert_eq!(reg.unless_asking("a", || "typed"), Some("typed"), "{over}");
        }
        let reg = of("codex");
        for state in [ReportedState::Working, ReportedState::Error] {
            let report = StatusReport {
                state,
                kind: None,
                id: None,
                app: Some("codex".into()),
            };
            reg.status_reported("a", reg.generation("a").unwrap(), report);
            assert!(reg.awaits_answer("a"), "{state:?}");
        }
        reg.note_typed("a", Typed::Text);
        assert!(!reg.awaits_answer("a"));
    }

    /// #797: a Restart came after the hook route judged an old process's call (`server::hook::post` asks first, with no lock
    /// held), and the conversation goes on in the new process, which queued a question of its own. The old one's word is no
    /// word of that: it neither ends it nor brings it back from behind another session.
    #[test]
    fn a_replaced_processs_word_says_nothing_of_the_new_ones_queued_question() {
        for name in ["UserPromptSubmit", "Stop", "Interrupt", "SessionStart", "SessionEnd"] {
            let reg = launched("codex");
            let of = |session, generation| Reporter {
                generation: Some(generation),
                ..session_of("codex", session)
            };
            let old = reg.generation("a").unwrap();
            let (_, new) = reg.begin_restart("a", None).unwrap();
            reg.process_started("a", new);
            reg.question_followed(of("s1", new), &queues("s1"));
            reg.question_followed(of("s1", old), &event(name));
            assert!(reg.awaits_answer("a"), "{name}: it stands");
            message(&reg, of("s2", new));
            reg.question_followed(of("s1", old), &event("PreToolUse"));
            reg.asker_asks(of("s1", old), &request());
            assert!(!reg.awaits_answer("a"), "{name}: it stays behind");
            reg.question_followed(of("s1", new), &event("PreToolUse"));
            assert!(reg.awaits_answer("a"), "{name}: back");
            reg.question_followed(of("s1", new), &event(name));
            assert!(!reg.awaits_answer("a"), "{name}: its own");
        }
    }

    fn away() -> stackade_protocol::api::UiView {
        stackade_protocol::api::UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        }
    }

    /// A WSL shell, whose harness only its hooks name.
    fn shell() -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: "wsl".into(),
            agent: None,
            cwd: "C:/work".into(),
            mode: None,
            name: "WSL".into(),
            preset: None,
        }
    }

    fn session_of<'a>(agent: &'a str, session: &'a str) -> Reporter<'a> {
        Reporter {
            agent: Some(agent),
            session: Some(session),
            ..Reporter::from("a")
        }
    }

    /// `by`'s session gets a message, as the hook route tells of it.
    fn message(reg: &Registry, by: Reporter<'_>) {
        let turn = HarnessReport::Turn {
            agent: by.agent.unwrap(),
            session_id: by.session,
            dir: None,
            starts: true,
        };
        reg.report_harness(by, turn);
        reg.question_followed(by, &event("UserPromptSubmit"));
    }

    /// #797: a shell that marks no prompt keeps the name of a Codex CLI that was killed, so no event of the harness started
    /// after it folds into the row, of whichever kind it is. Its first message ends the question all the same, in the
    /// Sidebar Shell too. One known to run in the background says nothing of it.
    #[test]
    fn a_queued_question_ends_with_the_first_message_of_the_harness_started_next() {
        let asker = session_of("codex", "s1");
        for next in ["codex", "claude", "antigravity"] {
            for panel in [true, false] {
                let why = format!("{next}, Sidebar Shell: {panel}");
                let reg = Registry::new();
                reg.open_panel("a", shell(), "C:/work".into(), 7, || None);
                let to_a_tab = || reg.adopt("a", shell(), "C:/work".into(), 7, || None);
                // It started at the prompt of a shell that marks it, and runs on behind it.
                reg.mark("a", Mark::Executed, &away());
                reg.mark("a", Mark::PromptStart, &away());
                message(&reg, session_of(next, "behind"));
                reg.mark("a", Mark::Executed, &away());
                if !panel {
                    to_a_tab();
                }
                message(&reg, asker);
                reg.question_followed(asker, &queues("s1"));
                message(&reg, session_of(next, "behind"));
                if panel {
                    message(&reg, session_of(next, "s2"));
                    to_a_tab();
                } else {
                    assert!(reg.awaits_answer("a"), "{why}: a run in the background");
                    message(&reg, session_of(next, "s2"));
                }
                assert!(!reg.awaits_answer("a"), "{why}");
            }
        }
    }

    /// #797: the Sidebar Shell takes every session's events, since nothing names its harness. The end of a session that a
    /// tool of the asking turn runs is that one's alone, whether it is the same harness or another one with the same id.
    #[test]
    fn a_nested_sessions_end_in_the_sidebar_shell_leaves_the_question_standing() {
        let asker = session_of("codex", "s1");
        for nested in [session_of("codex", "s2"), session_of("claude", "s1")] {
            for name in ["Stop", "Interrupt", "SessionEnd"] {
                let why = format!("{nested:?} {name}");
                let reg = Registry::new();
                reg.open_panel("a", shell(), "C:/work".into(), 7, || None);
                message(&reg, asker);
                reg.question_followed(asker, &queues("s1"));
                let mut ends = event(name);
                ends["session_id"] = nested.session.into();
                reg.question_followed(nested, &ends);
                reg.adopt("a", shell(), "C:/work".into(), 7, || None);
                assert!(reg.awaits_answer("a"), "{why}");
                reg.question_followed(asker, &event(name));
                assert!(!reg.awaits_answer("a"), "{why}: its own");
            }
        }
    }

    /// #797: Codex CLI reported that the turn failed while its shell was the Sidebar Shell, whose harness nothing names: the
    /// question is over in the tab as if it had been one from the start, off the row at once and for StackADE's typing with
    /// the next key. Another program's report says nothing of it.
    #[test]
    fn a_turn_reported_over_in_the_sidebar_shell_ends_its_queued_question() {
        use crate::agents::codex::status::fold_event;
        let asker = session_of("codex", "s1");
        for (app, over) in [("codex", true), ("claude-code", false), ("some-tool", false)] {
            let reg = Registry::new();
            reg.open_panel("a", shell(), "C:/work".into(), 7, || None);
            message(&reg, asker);
            reg.question_followed(asker, &queues("s1"));
            reg.update_live_event(asker, &queues("s1"), false, |prev| {
                fold_event(prev, &queues("s1"), 1_000)
            });
            for state in [ReportedState::Working, ReportedState::Error] {
                let report = StatusReport {
                    state,
                    kind: None,
                    id: None,
                    app: Some(app.into()),
                };
                reg.status_reported("a", 7, report);
            }
            reg.adopt("a", shell(), "C:/work".into(), 7, || None);
            let state = reg.row("a").unwrap().live.unwrap().state;
            assert_eq!(state != LiveState::NeedsQuestion, over, "{app}");
            assert!(reg.awaits_answer("a"), "{app}: a report opens nothing");
            reg.note_typed("a", Typed::Text);
            assert_eq!(!reg.awaits_answer("a"), over, "{app}");
        }
    }

    /// #797: Codex CLI was killed while its question stood, and its shell is back at the prompt, in a tab or in the Sidebar
    /// Shell before that becomes one: nothing would end the question any more, so it goes with the harness.
    #[test]
    fn a_queued_question_goes_with_a_killed_harness_at_the_shells_prompt() {
        let codex = session_of("codex", "s1");
        for moved in ["before it asked", "after it asked", "after it was killed"] {
            for prompt in [Mark::Finished(None), Mark::PromptStart] {
                let why = format!("{prompt:?}, moved {moved}");
                let reg = Registry::new();
                reg.open_panel("a", shell(), "C:/work".into(), 7, || None);
                let moves = |now: &str| {
                    if moved == now {
                        reg.adopt("a", shell(), "C:/work".into(), 7, || None);
                    }
                };
                reg.mark("a", Mark::Executed, &away());
                moves("before it asked");
                reg.mark_hook_agent("a", "codex", Some("s1"));
                reg.question_followed(codex, &queues("s1"));
                moves("after it asked");
                assert_eq!(reg.awaits_answer("a"), moved != "after it was killed", "{why}");
                reg.mark("a", prompt.clone(), &away());
                moves("after it was killed");
                assert!(!reg.awaits_answer("a"), "{why}");
            }
        }
    }

    #[test]
    fn a_passed_request_is_over_once_its_call_ran_or_its_turn_is_cut() {
        let over = [
            ran("npm test"),
            event("Interrupt"),
            event("SessionStart"),
            event("SessionEnd"),
        ];
        for body in over {
            let reg = launched("codex");
            reg.question_asked("a", &request());
            reg.question_followed("a", &body);
            assert!(!reg.awaits_answer("a"), "{body}");
        }
    }

    /// Claude Code sends a `UserPromptSubmit` by itself when a background subagent finishes, while another's prompt may be
    /// open (`docs/research/2026-10-21-exit-gaps-live-check.md`, finding 1), and a subagent's own events say nothing of
    /// another's question. The prompt a person types ends a question with its keys (`note_input`).
    #[test]
    fn a_prompt_or_a_subagents_end_ends_no_question() {
        for agent in ["claude", "codex"] {
            let mut beside = vec![event("UserPromptSubmit")];
            for name in ["SessionStart", "UserPromptSubmit", "Interrupt", "SessionEnd"] {
                beside.push(json!({"hook_event_name": name, "session_id": "s1", "agent_id": "b"}));
            }
            let mut same_command = ran("npm test");
            same_command["agent_id"] = "b".into();
            beside.push(same_command);
            for body in beside {
                let reg = launched(agent);
                reg.question_asked("a", &request());
                reg.question_followed("a", &body);
                assert_eq!(reg.unless_asking("a", || ()), None, "{agent}: {body}");
            }
        }
    }

    /// A compaction is no new session: Claude Code compacts by itself in the middle of one and sends a `SessionStart`
    /// then, while a subagent's prompt may be open (`docs/research/2026-12-09-session-end-order.md`).
    #[test]
    fn a_compaction_ends_no_question_and_every_other_start_does() {
        for agent in ["claude", "codex"] {
            for source in ["compact", "startup", "resume", "clear", "fork"] {
                let reg = launched(agent);
                let mut start = event("SessionStart");
                start["source"] = source.into();
                reg.question_asked("a", &request());
                reg.question_followed("a", &start);
                assert_eq!(reg.awaits_answer("a"), source == "compact", "{agent}: {source}");
            }
        }
    }

    /// A subagent's question ends with its own call, and with the session.
    #[test]
    fn a_subagents_question_is_over_once_its_own_call_ran_or_the_session_ended() {
        let mut own = ran("npm test");
        own["agent_id"] = "a".into();
        for body in [own, event("Interrupt"), event("SessionEnd")] {
            let reg = launched("claude");
            let mut asked = request();
            asked["agent_id"] = "a".into();
            reg.question_asked("a", &asked);
            reg.question_followed("a", &body);
            assert!(!reg.awaits_answer("a"), "{body}");
        }
    }

    /// A subagent that has finished asks nothing any more: a call its question was about may have been denied by a hook, or
    /// have failed, with no result to tell. Its end says nothing of the session's own question or another subagent's, and
    /// one that names no subagent says nothing at all.
    #[test]
    fn a_subagents_end_ends_its_own_questions_and_no_others() {
        let by = |agent: Option<&str>, mut body: Value| {
            if let Some(agent) = agent {
                body["agent_id"] = agent.into();
            }
            body
        };
        for asks in [None, Some("x"), Some("y")] {
            for ends in [None, Some("x"), Some("y")] {
                let reg = launched("claude");
                reg.question_asked("a", &by(asks, request()));
                reg.question_asked("a", &by(asks, request()));
                reg.question_followed("a", &by(ends, event("SubagentStop")));
                let over = asks.is_some() && asks == ends;
                assert_eq!(reg.awaits_answer("a"), !over, "{asks:?} asks, {ends:?} ends");
            }
        }
    }

    /// Codex CLI's automatic reviewer (Full auto) may have refused a request with no event, so the turn's end is the word
    /// that it is over. In every other mode a `Stop` came while an approval waited
    /// (`docs/research/2026-12-26-harness-status-live-check.md`, finding 4), and Claude Code's Full auto has no such reviewer.
    #[test]
    fn a_turns_end_ends_a_question_only_where_codex_reviews_its_own() {
        use stackade_protocol::api::SessionMode::*;
        let stopped = |reg: &Registry| {
            reg.question_asked("a", &request());
            reg.question_followed("a", &event("Stop"));
            !reg.awaits_answer("a")
        };
        for agent in ["claude", "codex"] {
            for mode in [
                None,
                Some(Manual),
                Some(Plan),
                Some(AutoEdit),
                Some(FullAuto),
                Some(DontAsk),
                Some(Bypass),
            ] {
                let reg = launched(agent);
                reg.set_mode("a", mode);
                let reviewed = agent == "codex" && mode == Some(FullAuto);
                assert_eq!(stopped(&reg), reviewed, "{agent} in {mode:?}");
            }
        }
        // A subagent's `Stop` would say nothing of the turn, and other events of the turn nothing of its end.
        let reg = launched("codex");
        reg.set_mode("a", Some(FullAuto));
        reg.question_asked("a", &request());
        let mut subagents = event("Stop");
        subagents["agent_id"] = "x".into();
        for beside in [subagents, event("PreToolUse"), event("UserPromptSubmit")] {
            reg.question_followed("a", &beside);
            assert!(reg.awaits_answer("a"), "{beside}");
        }
    }

    /// The mode is the launched harness's: a Codex that a person typed in a tab launched in Full auto, once its harness
    /// left or while another took its place, asks as it was started.
    #[test]
    fn a_codex_typed_in_a_tab_launched_in_full_auto_keeps_its_question_past_its_stop() {
        let full_auto = |agent: &str| {
            let reg = launched(agent);
            reg.set_mode("a", Some(stackade_protocol::api::SessionMode::FullAuto));
            reg
        };
        let displaced = full_auto("claude");
        displaced.set_displacing_agent("a", displaced.generation("a").unwrap(), Some("codex".into()));
        let returned = full_auto("codex");
        returned.set_harness_exited("a", returned.generation("a").unwrap());
        returned.mark_hook_agent("a", "codex", None);
        for (reg, case) in [(displaced, "displaced"), (returned, "returned")] {
            reg.question_asked("a", &request());
            assert!(reg.awaits_answer("a"), "{case}: it is kept");
            reg.question_followed("a", &event("Stop"));
            assert!(reg.awaits_answer("a"), "{case}");
        }
    }

    /// Two subagents ask at once: the call of the one that runs ends its own question alone.
    #[test]
    fn a_request_beside_another_is_over_on_its_own() {
        let reg = launched("codex");
        let mut second = request();
        second["tool_input"] = json!({"command": "cargo check"});
        reg.question_asked("a", &request());
        reg.question_asked("a", &second);
        reg.question_followed("a", &ran("cargo check"));
        assert!(reg.awaits_answer("a"), "the first still waits");
        reg.question_followed("a", &ran("npm test"));
        assert!(!reg.awaits_answer("a"));
    }

    /// #798: a person's own "ask" rule has Claude Code ask before it writes the plan of its side panel. What is kept of that
    /// request has none of the plan's text, and it still ends with its own call alone: another change of the same plan ends
    /// nothing. A request about any other file is kept as it came.
    #[test]
    fn a_request_to_write_the_panels_plan_keeps_no_text_of_it_and_ends_with_its_own_call() {
        use crate::agents::claude::status::fold_event;
        macro_rules! ran {
            ($name:literal) => {
                serde_json::from_str::<Value>(include_str!(concat!(
                    "../../tests/fixtures/claude/2.1.358/PostToolUse-panel",
                    $name,
                    ".json"
                )))
                .unwrap()
            };
        }
        // A request's input is its call's, as recorded, in whichever order its fields come.
        let asks = |ran: &Value| {
            let input: serde_json::Map<_, _> = ran["tool_input"]
                .as_object()
                .unwrap()
                .clone()
                .into_iter()
                .rev()
                .collect();
            json!({
                "hook_event_name": "PermissionRequest", "session_id": ran["session_id"],
                "transcript_path": ran["transcript_path"], "tool_name": ran["tool_name"], "tool_input": input,
            })
        };
        let (written, edit, ticks) = (ran!(""), ran!("-edit"), ran!("-ticks"));
        for (own, others) in [
            (&written, [&edit, &ticks]),
            (&edit, [&written, &ticks]),
            (&ticks, [&written, &edit]),
        ] {
            let reg = launched("claude");
            reg.process_started("a", reg.generation("a").unwrap());
            // With its reports heard, the request is kept for its prompt's report too (`Joined::queue`).
            let works = StatusReport {
                state: ReportedState::Working,
                kind: None,
                id: None,
                app: Some("claude-code".into()),
            };
            reg.status_reported("a", reg.generation("a").unwrap(), works);
            let request = asks(own);
            reg.question_asked("a", &request);
            reg.update_live_event("a", &request, false, |prev| fold_event(prev, &request, 1_000));
            let kept = |reg: &Registry| {
                let state = reg.state.lock().unwrap();
                format!("{:?} {:?}", state.open[0].asked, state.open[0].joined)
            };
            assert!(own["tool_input"].to_string().contains("stand-in step"));
            assert!(!kept(&reg).contains("stand-in step"), "{}", kept(&reg));
            for other in others {
                reg.question_followed("a", other);
                assert!(reg.awaits_answer("a"), "{own} ended by {other}");
            }
            // What the row says of it is noted on the request that is kept, so it goes on saying it.
            reg.update_live_event("a", others[0], false, |prev| fold_event(prev, others[0], 2_000));
            assert_eq!(reg.row("a").unwrap().live.unwrap().state, LiveState::NeedsPermission);
            reg.question_followed("a", own);
            reg.update_live_event("a", own, false, |prev| fold_event(prev, own, 3_000));
            assert!(!reg.awaits_answer("a"), "{own}");
            assert_eq!(reg.row("a").unwrap().live.unwrap().state, LiveState::Working);
        }
        let file = ran!("-file");
        assert_eq!(Asked::of(&asks(&file)).input, file["tool_input"]);
    }

    /// A key typed in the terminal is the answer, and a new process has no question.
    #[test]
    fn a_passed_request_is_over_once_a_key_is_typed_or_the_tab_restarts() {
        let reg = launched("claude");
        reg.question_asked("a", &request());
        reg.note_input("a");
        assert!(!reg.awaits_answer("a"));
        reg.question_asked("a", &request());
        reg.begin_restart("a", None).unwrap();
        assert!(!reg.awaits_answer("a"));
    }

    /// A key typed while a request is on its way to the row can't be its answer: the harness shows its prompt once StackADE
    /// has passed the request on, after the fold. So the row asks all the same, and the next answer key ends it.
    #[test]
    fn an_answer_key_before_the_row_shows_the_request_leaves_it_asking() {
        use crate::agents::claude::status::fold_event;
        let reg = launched("claude");
        reg.question_asked("a", &request());
        reg.note_typed("a", Typed::Answer);
        reg.update_live_event("a", &request(), false, |prev| fold_event(prev, &request(), 1_000));
        let state = || reg.row("a").unwrap().live.unwrap().state;
        assert_eq!(state(), LiveState::NeedsPermission);
        reg.note_typed("a", Typed::Answer);
        assert_eq!(state(), LiveState::Working);
    }

    /// Claude Code's `permission_prompt` notification comes about six seconds after its request, answered or not by then. One
    /// that comes later is of a prompt whose request never reached StackADE: it is a wait, right after an answer too.
    #[test]
    fn a_permission_prompt_is_a_wait_again_once_the_answered_ones_time_is_past() {
        use crate::agents::claude::status::fold_event;
        let notice = json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"});
        for beside in [
            None,
            Some(event("PreToolUse")),
            Some(ran("npm test")),
            Some(event("Stop")),
        ] {
            for (after, waits) in [(6_000, false), (9_000, false), (11_000, true)] {
                let reg = launched("claude");
                let post = |body: &Value, at: u64| {
                    reg.question_followed("a", body);
                    reg.update_live_event("a", body, false, |prev| fold_event(prev, body, at));
                };
                reg.question_asked("a", &request());
                post(&request(), 1_000);
                reg.note_typed("a", Typed::Answer);
                if let Some(beside) = &beside {
                    post(beside, 2_000);
                }
                let before = reg.row("a").unwrap().live.unwrap();
                post(&notice, 1_000 + after);
                let live = reg.row("a").unwrap().live.unwrap();
                let case = format!("{beside:?}, {after} ms after the request");
                assert_eq!(live.state == LiveState::NeedsPermission, waits, "{case}");
                if waits {
                    assert_eq!(live.since_ms, 1_000 + after, "{case}: a wait of its own");
                } else {
                    assert_eq!(live, before, "{case}");
                }
            }
        }
    }

    /// The harness is not quiet for the time the person took to answer: the stuck check counts from the answer on. A
    /// harness whose events it doesn't follow (Codex CLI) gets no verdict from an answer either.
    #[test]
    fn the_wait_for_an_answer_is_no_silence_of_the_harness() {
        const QUIET: u64 = 600_000;
        for followed in [true, false] {
            let reg = launched("claude");
            reg.update_live("a", |_| {
                let mut live = crate::agents::common::blank(1_000);
                live.state = LiveState::NeedsPermission;
                Some(live)
            });
            if followed {
                reg.stuck_event("a", crate::stuck::StuckSignal::Progress, 1_000);
            }
            reg.note_typed("a", Typed::Answer);
            let row = || reg.row("a").unwrap();
            let answered = row().live.unwrap().since_ms;
            reg.check_stuck(answered + QUIET - 1, QUIET);
            assert_eq!(row().stuck, None, "followed: {followed}");
            reg.check_stuck(answered + QUIET, QUIET);
            assert_eq!(row().stuck.is_some(), followed);
        }
    }

    /// The text StackADE types counts as typed, but never as the answer to a request that comes after it, whatever their
    /// clocks say: a request is folded a moment after it arrived.
    #[test]
    fn text_typed_before_a_request_is_no_answer_to_it() {
        let reg = launched("claude");
        assert_eq!(reg.type_unless_asking("a", || ()), Some(()));
        reg.update_live("a", |_| {
            let mut live = crate::agents::common::blank(1_000);
            live.state = LiveState::NeedsPermission;
            Some(live)
        });
        assert!(
            !reg.awaits_answer("a"),
            "it counts as typed: a wait since before it is answered"
        );
        reg.question_asked("a", &request());
        assert!(reg.awaits_answer("a"));
    }

    /// #510: the check and the write are one step. A request that comes on another thread while the write runs is kept
    /// only once the write is done.
    #[test]
    fn no_request_comes_between_the_check_and_the_write() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let reg = Arc::new(launched("claude"));
        let kept = Arc::new(AtomicBool::new(false));
        let (other, flag) = (reg.clone(), kept.clone());
        let (kept_while_writing, asker) = reg
            .unless_asking("a", move || {
                let asker = std::thread::spawn(move || {
                    other.question_asked("a", &request());
                    flag.store(true, Ordering::SeqCst);
                });
                std::thread::sleep(std::time::Duration::from_millis(300));
                (kept.load(Ordering::SeqCst), asker)
            })
            .expect("no question waited before the write");
        assert!(!kept_while_writing, "a request came while the write ran");
        asker.join().unwrap();
        assert!(reg.awaits_answer("a"));
    }

    /// The row's own status and Antigravity's own prompt are questions too, until a key is typed.
    #[test]
    fn nothing_is_written_while_the_row_says_that_a_question_waits() {
        for state in [LiveState::NeedsPermission, LiveState::NeedsQuestion] {
            let reg = launched("claude");
            reg.update_live("a", |_| {
                let mut live = crate::agents::common::blank(1_000);
                live.state = state;
                Some(live)
            });
            assert_eq!(reg.unless_asking("a", || ()), None, "{state:?}");
            reg.note_input("a");
            assert_eq!(reg.unless_asking("a", || ()), Some(()), "{state:?}");
        }
        let reg = launched("antigravity");
        reg.agent_prompt("a", true);
        assert_eq!(reg.unless_asking("a", || ()), None);
        reg.agent_prompt("a", false);
        assert_eq!(reg.unless_asking("a", || ()), Some(()));
    }

    /// A session below the one the row follows (its Bash tool's `claude -p`) asks nothing in this terminal's front.
    #[test]
    fn a_second_sessions_request_is_no_question_of_the_row() {
        let reg = launched("claude");
        let by = |session| Reporter {
            tab_id: "a",
            generation: reg.generation("a"),
            agent: Some("claude"),
            session: Some(session),
        };
        let started = crate::registry::HarnessReport::Running {
            agent: "claude",
            session_id: Some("s1"),
            dir: None,
        };
        reg.report_watched_harness(by("s1"), started);
        reg.question_asked(by("inner"), &request());
        assert!(!reg.awaits_answer("a"));
        reg.question_asked(by("s1"), &request());
        assert!(reg.awaits_answer("a"));
    }
}
