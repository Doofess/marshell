//! Whether a question of the harness waits for the person in a tab's terminal, and the one step that writes to a terminal
//! only while none does (#510, #715).
//!
//! Marshell passes a permission request on at once, so the harness asks in its own terminal, and text typed there then
//! would answer it (a digit, `y`). The row's status says that a question waits, but the harness goes on reporting whatever
//! runs beside it (another tool, a subagent), and with live status off there is no status. So the request itself is kept
//! here, until something says that it is over, and the row goes on saying what it wants meanwhile (`Entry::keep_asking`).

use super::{Entry, Registry, Reporter};
use marshell_protocol::api::{LiveState, LiveStatus, SessionMode};
use serde_json::Value;

/// A permission request Marshell passed on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Asked {
    /// The call it asks about.
    tool: Value,
    input: Value,
    /// The subagent that asks; null for the session itself.
    agent: Value,
    /// What the row says of it, once its status was folded.
    said: Option<Said>,
}

/// How the row says a permission request.
#[derive(Debug, Clone, PartialEq)]
struct Said {
    phrase: String,
    detail: Option<String>,
    since_ms: u64,
}

impl Asked {
    fn of(request: &Value) -> Self {
        Self {
            tool: request["tool_name"].clone(),
            input: request["tool_input"].clone(),
            agent: request["agent_id"].clone(),
            said: None,
        }
    }

    /// Whether hook event `body` says that the question is over: its call ran, or the session started, ended or was
    /// interrupted, by its own word and never a subagent's; a subagent's also ends with that subagent. A `Stop` doesn't: a
    /// subagent's question outlives the turn, and Codex CLI sent one while its approval waited
    /// (`docs/research/2026-12-26-harness-status-live-check.md`, finding 4), but for `Entry::ends_reviewed_turn`. Nor does a `UserPromptSubmit`: Claude Code sends one by itself when a background subagent finishes, while another's
    /// question may be open (`docs/research/2026-10-21-exit-gaps-live-check.md`, finding 1). A refusal has no event of its
    /// own; the key that gives it is what ends that question, as the keys of a typed prompt do (`Registry::note_input`).
    fn over(&self, body: &Value) -> bool {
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
            _ => false,
        }
    }

    /// Whether a call that ran with `input` is the one asked about. Codex CLI's request says more than its result does (a
    /// `description`), so each field of `input` is looked for in the request's.
    fn ran_as(&self, input: &Value) -> bool {
        match (input.as_object(), self.input.as_object()) {
            (Some(ran), Some(asked)) => ran.iter().all(|(key, value)| asked.get(key) == Some(value)),
            _ => *input == self.input,
        }
    }
}

impl Entry {
    /// Whether a question waits for the person in the terminal, as far as Marshell can tell. A key typed since it came
    /// counts as its answer: a dialog dismissed with Escape sends no hook, so the row goes on saying that it waits.
    fn awaits_answer(&self) -> bool {
        !self.asked.is_empty()
            || self.agent_prompt
            || self.info.live.as_ref().is_some_and(|live| {
                matches!(live.state, LiveState::NeedsPermission | LiveState::NeedsQuestion)
                    && !self.last_input_ms.is_some_and(|at| at >= live.since_ms)
            })
    }

    /// Whether hook event `body` ends the turn of a Codex CLI that reviews its own requests: one Marshell launched in Full
    /// auto (`--approve-for-me`). Its reviewer may have refused a request with no event, so the end of the turn is what
    /// says that its questions are over. In no other mode: there Codex sent a `Stop` while an approval was still open
    /// (`docs/research/2026-12-26-harness-status-live-check.md`, finding 4), and text typed then would answer it. Nor for
    /// a Codex typed in the tab, whose mode Marshell doesn't know.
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
        let Some(said) = self.asked.iter().rev().find_map(|asked| asked.said.as_ref()) else {
            return;
        };
        let shown = self.info.live.as_ref();
        if let Some(question) = shown.filter(|live| live.state == LiveState::NeedsQuestion) {
            next.state = question.state;
            next.phrase = question.phrase.clone();
            next.detail = question.detail.clone();
            next.since_ms = question.since_ms;
            return;
        }
        next.state = LiveState::NeedsPermission;
        next.phrase = said.phrase.clone();
        next.detail = said.detail.clone();
        next.since_ms = shown
            .filter(|live| live.state == LiveState::NeedsPermission)
            .map_or(said.since_ms, |live| live.since_ms);
    }

    /// Notes on the kept request `body` what `next`, the status it folded to, says of it, for `keep_asking`. Nothing for
    /// another event, or a request that a key has answered since it came.
    fn note_said(&mut self, body: &Value, next: &LiveStatus) {
        if body.get("hook_event_name").and_then(Value::as_str) != Some("PermissionRequest") {
            return;
        }
        let of = Asked::of(body);
        let mut open = self.asked.iter_mut().filter(|asked| asked.said.is_none());
        if let Some(asked) = open.find(|asked| **asked == of) {
            asked.said = Some(Said {
                phrase: next.phrase.clone(),
                detail: next.detail.clone(),
                since_ms: next.since_ms,
            });
        }
    }
}

impl Registry {
    /// Keeps permission request `request`, which Marshell passes on, until its question is over. Only for a row that takes
    /// the reports of the session it came from.
    pub fn question_asked<'a>(&self, by: impl Into<Reporter<'a>>, request: &Value) {
        if let Some(entry) = self.state.lock().unwrap().open_folding_mut(by.into()) {
            entry.asked.push(Asked::of(request));
        }
    }

    /// Forgets each kept request whose question hook event `body` says is over (`Asked::over`, `Entry::ends_reviewed_turn`).
    pub fn question_followed<'a>(&self, by: impl Into<Reporter<'a>>, body: &Value) {
        if let Some(entry) = self.state.lock().unwrap().open_folding_mut(by.into()) {
            let reviewed = entry.ends_reviewed_turn(body);
            entry.asked.retain(|asked| !reviewed && !asked.over(body));
        }
    }

    /// `update_live`, for hook event `body`: what a permission request folds to is what the row goes on saying while its
    /// question is open, whatever later events fold to (`Entry::keep_asking`). Noted in the same step, so no other event's
    /// fold comes between.
    pub fn update_live_event<'a>(
        &self,
        by: impl Into<Reporter<'a>>,
        body: &Value,
        f: impl FnOnce(Option<&LiveStatus>) -> Option<LiveStatus>,
    ) {
        self.update_live_with(
            by,
            |prev| f(prev).map(Into::into),
            |entry, next| {
                entry.note_said(body, next);
                entry.keep_asking(next);
            },
        );
    }

    /// Whether a question waits for the person in the open tab's terminal: a permission request passed on, a question its
    /// status shows, or a prompt its status line reports. None of them once a key was typed there since.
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
        self.unless_asking_then(tab_id, write, Entry::typed)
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
    use crate::registry::Relaunch;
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

    /// #715: a request Marshell passed on is a question in the terminal, and nothing is written behind it, though the row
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
        use marshell_protocol::api::SessionMode::*;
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
            reg.set_mode("a", Some(marshell_protocol::api::SessionMode::FullAuto));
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

    /// The text Marshell types counts as typed, but never as the answer to a request that comes after it, whatever their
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
