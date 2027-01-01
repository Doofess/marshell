//! A harness process whose events StackADE can't read (#687, for #685's version gate): its row stays on Status Limited,
//! with the sentence that says why, for as long as that process runs.
//!
//! The mark is the process's, not its session's: a `/clear` or a `/new` starts a session in the same process and keeps
//! it. It goes when the process does, by what tells StackADE so: a new process of the tab (Restart, Resume, an exit),
//! the launch line's end mark, the shell's next prompt, the watcher reading the harness gone, or a start that only a new
//! process of the harness can send. Where StackADE sees neither the prompt nor the harness, any conversation's start
//! takes it too (`Entry::starts_afresh`).
//!
//! It holds back the status alone. Which conversation the tab follows, its directory, the conversations that run and
//! the history go on, as they do for a version StackADE doesn't know (`Registry::set_status_note`).

use super::{Entry, Registry, Reporter, Start, State};
use stackade_protocol::api::SessionState;

/// The mark (`Entry::unreadable`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unreadable {
    /// The harness whose process it is, by its hooks: for a launched own agent whose program is a supported harness's,
    /// that harness (`Entry::reporting_harness`).
    agent: String,
    /// The sentence the row shows.
    note: String,
    /// The sentence that live status is switched off for the harness, shown in place of `note` until an event comes with
    /// it on again (`Registry::set_status_off`).
    off: Option<String>,
    /// The process is known to be gone while the row still names its harness (the end mark in a shell tab), so the
    /// sentence stays until another process of the harness reports a start. Kept here, not read from the conversations
    /// each time: the next process's first status line names its own, before anything of it starts (Antigravity).
    gone: bool,
}

impl Entry {
    /// Whether a status report of `agent` (None: a write that names no harness) comes from the marked process, so the row
    /// takes nothing from it.
    pub(super) fn holds_back(&self, agent: Option<&str>) -> bool {
        self.unreadable.as_ref().is_some_and(|marked| {
            agent.is_none_or(|agent| agent == marked.agent)
                && self.reporting_harness().is_none_or(|harness| harness == marked.agent)
        })
    }

    /// The row names the marked harness (again): it shows the sentence, and none of the status. Call it after each
    /// change that names a harness or drops what one reported.
    pub(super) fn show_unreadable(&mut self) {
        let Some(note) = self
            .unreadable
            .as_ref()
            .filter(|marked| self.reporting_harness() == Some(marked.agent.as_str()))
            .map(|marked| marked.off.as_ref().unwrap_or(&marked.note).clone())
        else {
            return;
        };
        self.drop_folded_status();
        self.info.status_note = Some(note);
    }

    /// Live status is switched off for the marked harness (`off`: the sentence that says so), or on again (None): the
    /// row shows the sentence that holds now. True when the row changed. Only for an entry a report is held back from.
    fn switch_unreadable(&mut self, off: Option<String>) -> bool {
        let Some(marked) = self.unreadable.as_mut().filter(|marked| marked.off != off) else {
            return false;
        };
        marked.off = off;
        let shown = self.info.status_note.clone();
        self.show_unreadable();
        self.info.status_note != shown
    }

    /// Puts `note`, why the row has no live status, on the row or takes it away (`Registry::set_status_note`). True when
    /// the row changed.
    fn take_status_note(&mut self, note: Option<String>) -> bool {
        if self.info.status_note == note && (note.is_none() || self.hooked.is_none()) {
            return false;
        }
        if note.is_some() {
            self.drop_held();
            self.hooked = None;
            self.joined = Default::default();
            self.show_status();
            self.clear_stuck_outside_working();
        }
        self.info.status_note = note;
        true
    }

    /// Takes what the marked process's events have put on the row, and what they left to show later: a held Done and a
    /// wait for subagents, whose timers then find nothing.
    fn drop_folded_status(&mut self) {
        self.drop_held();
        self.hooked = None;
        self.joined = Default::default();
        self.running.clear();
        self.waiting = false;
        // Its own prompt, which only its next events would take away. A bell's or a program's attention stays.
        if self.agent_prompt {
            self.drop_attention();
        }
        self.show_status();
        self.clear_stuck_outside_working();
    }

    /// The marked process is gone, so whatever comes next is judged by its own events. True when the row changed. A turn it
    /// was quit in is over too, so the next conversation doesn't run below it.
    pub(super) fn unreadable_left(&mut self) -> bool {
        if let Some(marked) = self.unreadable.as_ref().filter(|marked| marked.gone)
            && let Some(followed) = self.harness_session.as_mut().filter(|f| f.agent == marked.agent)
        {
            followed.in_turn = false;
        }
        let shown = self
            .unreadable
            .as_ref()
            .is_some_and(|marked| self.reporting_harness() == Some(marked.agent.as_str()));
        self.unreadable = None;
        shown && self.info.status_note.take().is_some()
    }

    /// The marked process is gone unless it is a process of `agent`, the harness read in front now.
    pub(super) fn unreadable_unless(&mut self, agent: Option<&str>) {
        if self
            .unreadable
            .as_ref()
            .is_some_and(|marked| Some(marked.agent.as_str()) != agent)
        {
            self.unreadable_left();
        }
    }

    /// Conversations of the tab lost their process (`Entry::leave`): where the marked harness's latest is one of them, so
    /// did the mark.
    pub(super) fn note_marked_gone(&mut self) {
        let gone = self
            .unreadable
            .as_ref()
            .is_some_and(|marked| self.last_process_gone(&marked.agent));
        if let Some(marked) = self.unreadable.as_mut().filter(|_| gone) {
            marked.gone = true;
        }
    }

    /// Whether the start of `agent`'s session `session_id` can only come from another process than the marked one, where
    /// nothing else said yet that the marked one is gone (a shell that marks no prompt, whose harness was quit and
    /// started again before the watcher looked). Never while the harness the tab was launched as runs: that is one
    /// process until its end mark.
    ///
    /// Either the marked process is known to be gone while the row still names its harness (the end mark in a shell tab,
    /// `marked_gone`), or the start says it is a new process's (`Start::Process`) and no session of the marked one runs,
    /// so it is not one its Bash tool started (`claude -p`), nor the marked session's own start arriving late.
    ///
    /// Or it is a conversation's start in a tab where nothing would tell a new process from the old one
    /// (`process_unseen`). `watched`: the watcher reads the tab's processes.
    pub(super) fn starts_afresh(&self, agent: &str, session_id: Option<&str>, start: Start, watched: bool) -> bool {
        self.marked_gone(agent, session_id)
            || (self.may_replace_marked(agent, session_id)
                && if start == Start::Process {
                    !self.runs_below(agent, session_id) && !self.runs_session_of(agent)
                } else {
                    self.process_unseen(agent, session_id, watched)
                })
    }

    /// Whether the marked process is known to be gone (`Unreadable::gone`), so that `agent`'s session `session_id`, which
    /// starts or starts a turn, runs in another one.
    pub(super) fn marked_gone(&self, agent: &str, session_id: Option<&str>) -> bool {
        self.may_replace_marked(agent, session_id) && self.unreadable.as_ref().is_some_and(|marked| marked.gone)
    }

    /// Whether `agent`'s session `session_id` could run in a process that took the place of a marked one of `agent`: not
    /// while the harness the tab was launched as runs, nor in the background of the shell.
    fn may_replace_marked(&self, agent: &str, session_id: Option<&str>) -> bool {
        !self.launched_running()
            && self.unreadable.as_ref().is_some_and(|marked| marked.agent == agent)
            && !self.behind_at_prompt(session_id)
    }

    /// Whether `agent`'s session `session_id` starts where only hooks speak for the harness: the watcher doesn't name it
    /// (`wsl` typed in a PowerShell tab, a command it hasn't read yet, the shell panel) and a WSL shell marks no prompt.
    ///
    /// The two kinds of tab differ on purpose. Where StackADE sees the prompt or the harness, it learns that the marked
    /// process left, so a start before that is a `/new` or `/clear` in it and the mark stays. Here it never learns it, and
    /// a harness quit and started again sends the same start as a `/new`. So the start takes the mark: a wrong lift mends
    /// itself, since the process's next event StackADE can't read marks the tab again, and a wrong stay would keep the
    /// new process without status for as long as it runs.
    ///
    /// Not for a start in a turn of the session the tab follows, which its own tool ran (`codex exec`), nor for one the
    /// row wouldn't take as in front (`hook_in_front`: a `bun` the watcher read, whose end the prompt tells).
    fn process_unseen(&self, agent: &str, session_id: Option<&str>, watched: bool) -> bool {
        let prompt_seen = !watched && self.executed_seen;
        let in_followed_turn = self
            .harness_session
            .as_ref()
            .is_some_and(|followed| followed.in_turn && followed.below(agent, session_id));
        !prompt_seen
            && !in_followed_turn
            && !self.watcher_names(agent)
            && session_id.is_none_or(|id| self.behind_of(id).is_none())
            // Without the id: a resume runs the session again that ended last.
            && self.hook_in_front_now(agent, None, watched).is_some()
    }

    /// Whether session `session_id` of `agent` ran in a process known to be gone: its late word is not the word of the
    /// harness in front now, which may be another process of the same harness. The harness a tab was launched as is the
    /// tab's own process, which the report's generation tells (`Reporter`).
    fn late_word(&self, agent: &str, session_id: Option<&str>) -> bool {
        !self.launched_running() && session_id.is_some_and(|id| self.session_gone(agent, id))
    }
}

impl State {
    /// `folding_mut`, for a report that changes the status: none of a process whose events StackADE can't read.
    pub(super) fn status_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        self.folding_mut(by).filter(|e| !e.holds_back(by.agent))
    }

    /// `open_folding_mut`, as `status_mut`.
    pub(super) fn open_status_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        self.open_folding_mut(by).filter(|e| !e.holds_back(by.agent))
    }
}

impl Registry {
    /// The harness process `by` came from sends events StackADE can't read: from now on the row shows `note` and no
    /// status, whatever that process sends, until another process of a harness takes its place. The row falls back to its
    /// output (`Entry::takes_activity`), and everything but the status goes on (this module's head). The first sentence
    /// stays: a second mark of the same process changes nothing.
    ///
    /// Returns whether the mark stands for `by`'s process. It doesn't for a report the row takes no status from: one of a
    /// process a Restart or Resume replaced (#423), of a session that runs below the tab's or in its background (#478),
    /// or of one whose process left the shell before. The shell panel's shell takes it as a row does, and it goes along
    /// when that shell becomes a tab (`Registry::adopt`).
    ///
    /// The check and the change are one critical section, and each write of the status asks for the mark under the same
    /// lock: an event folded beside this one lands before it and is taken off the row, or after it and changes nothing.
    /// Broadcasts only on a change.
    pub fn set_unreadable<'a>(&self, by: impl Into<Reporter<'a>>, note: &str) -> bool {
        let by = by.into();
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.folding_mut(by) else {
            return false;
        };
        let Some(agent) = by.agent.or(entry.reporting_harness()).map(str::to_string) else {
            return false;
        };
        if entry.info.state != SessionState::Running || entry.runs_recognised() || entry.late_word(&agent, by.session) {
            return false;
        }
        if entry.unreadable.as_ref().is_some_and(|marked| marked.agent == agent) {
            // Only events that come with live status on are judged, so it is on again if it was off.
            if entry.switch_unreadable(None) {
                self.tx.send_replace(state.snapshot());
            }
            return true;
        }
        let before = entry.info.clone();
        entry.unreadable = Some(Unreadable {
            agent,
            note: note.to_string(),
            off: None,
            gone: false,
        });
        // The shell panel's entry names no harness, so it shows no sentence yet; its status goes all the same.
        entry.drop_folded_status();
        entry.show_unreadable();
        if entry.info != before {
            self.tx.send_replace(state.snapshot());
        }
        true
    }

    /// Live status is switched off for the harness `by` came from: the row shows `note`, which says so, and no status.
    /// It wins over the mark's sentence, since the person chose it, and leaves the mark: the next event with live status
    /// on, whatever it is, brings that sentence back while the marked process runs (`set_status_note`, `set_unreadable`).
    pub fn set_status_off<'a>(&self, by: impl Into<Reporter<'a>>, note: String) {
        self.write_status_note(by.into(), Some(note), true);
    }

    /// `set_status_note`, or `set_status_off` where `off`. The mark is asked for and the note written under one lock.
    pub(super) fn write_status_note(&self, by: Reporter<'_>, note: Option<String>, off: bool) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state
            .open_folding_mut(by)
            .filter(|e| e.info.state == SessionState::Running)
        else {
            return;
        };
        let changed = if entry.holds_back(by.agent) {
            entry.switch_unreadable(note.filter(|_| off))
        } else {
            entry.take_status_note(note)
        };
        if changed {
            self.tx.send_replace(state.snapshot());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    const NOTE: &str = "can't read it";
    const SUPPORTED: [&str; 3] = ["claude", "codex", "antigravity"];

    /// A registry with the open tab "a", launched as `agent` or a shell tab, and its process's generation.
    fn tab(agent: Option<&str>) -> (Registry, u64) {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch(agent));
        reg.process_started("a", generation);
        (reg, generation)
    }

    fn relaunch(agent: Option<&str>) -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: "pwsh".into(),
            agent: agent.map(Into::into),
            cwd: "C:/work".into(),
            mode: None,
            name: "A".into(),
            preset: None,
        }
    }

    fn by<'a>(agent: &'a str, session: &'a str) -> Reporter<'a> {
        Reporter {
            tab_id: "a",
            generation: None,
            agent: Some(agent),
            session: Some(session),
        }
    }

    fn live(state: LiveState, since_ms: u64) -> LiveStatus {
        LiveStatus {
            state,
            since_ms,
            ..crate::agents::common::blank(since_ms)
        }
    }

    /// What the tab "a" reports to: `watched` where the foreground watcher reads its processes (not a WSL tab).
    fn report(reg: &Registry, watched: bool, report: HarnessReport<'_>) {
        if watched {
            reg.report_watched_harness("a", report);
        } else {
            reg.report_harness("a", report);
        }
    }

    fn starts<'a>(agent: &'a str, id: &'a str, start: Start) -> HarnessReport<'a> {
        HarnessReport::Started {
            agent,
            session_id: Some(id),
            dir: None,
            start,
        }
    }

    fn ends<'a>(agent: &'a str, id: &'a str) -> HarnessReport<'a> {
        HarnessReport::Ended {
            agent,
            session_id: Some(id),
        }
    }

    fn turn<'a>(agent: &'a str, id: &'a str, starts: bool) -> HarnessReport<'a> {
        HarnessReport::Turn {
            agent,
            session_id: Some(id),
            dir: None,
            starts,
        }
    }

    fn mark(reg: &Registry, mark: Mark) {
        let view = UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        };
        reg.mark("a", mark, &view);
    }

    /// The watcher reads the program `program` in front of the shell, and names the harness `agent` in it.
    fn reads(reg: &Registry, generation: u64, program: &str, agent: Option<&str>) {
        let foreground = Foreground {
            program: program.into(),
            command_line: None,
            agent: agent.map(Into::into),
        };
        reg.set_read_foreground("a", generation, Some(foreground), Started::Program(program.into()));
    }

    fn note(reg: &Registry) -> Option<String> {
        let row = reg.row("a").unwrap();
        assert!(row.status_note.is_none() || row.live.is_none(), "{row:?}");
        // What was told last is what the row is.
        assert_eq!(reg.subscribe().borrow().sessions[0], row, "not broadcast");
        row.status_note
    }

    /// A status event of `agent`'s session `id` that StackADE can read: whether the row took it.
    fn folds(reg: &Registry, agent: &str, id: &str) -> bool {
        let before = reg.row("a").unwrap().live.map_or(0, |l| l.since_ms);
        reg.update_live(by(agent, id), |_| Some(live(LiveState::Working, before + 1)));
        reg.set_status_note(by(agent, id), None);
        reg.row("a").unwrap().live.is_some_and(|l| l.since_ms == before + 1)
    }

    /// The kinds of tab in which nothing tells a new process of the harness from a new conversation in the old one: the
    /// watcher hasn't read the command, it reads `wsl` and nothing inside, or it is a WSL shell that marks no prompt.
    const BLIND: [&str; 3] = ["named by a hook", "in a typed wsl", "WSL that marks no prompt"];

    /// Session "s1" of `agent` runs in front of the tab "a" in each kind of tab, and its process is marked.
    fn each_marked_tab(agent: &str, check: impl Fn(&str, &Registry, u64, bool)) {
        let seen = ["launched", "named by the watcher", "WSL that marks its prompt"];
        for kind in seen.into_iter().chain(BLIND) {
            let case = format!("{agent}, {kind}");
            let watched = !kind.starts_with("WSL");
            let (reg, generation) = tab((kind == "launched").then_some(agent));
            if !matches!(kind, "launched" | "WSL that marks no prompt") {
                mark(&reg, Mark::Executed);
            }
            match kind {
                "named by the watcher" => reads(&reg, generation, agent, Some(agent)),
                "in a typed wsl" => reads(&reg, generation, "wsl.exe", None),
                _ => {}
            }
            report(&reg, watched, starts(agent, "s1", Start::Process));
            assert!(folds(&reg, agent, "s1"), "{case}");
            assert!(reg.set_unreadable(by(agent, "s1"), NOTE), "{case}");
            assert_eq!(note(&reg).as_deref(), Some(NOTE), "{case}");
            assert!(!folds(&reg, agent, "s1"), "{case}");
            assert_eq!(note(&reg).as_deref(), Some(NOTE), "{case}");
            check(&case, &reg, generation, watched);
        }
    }

    /// A new conversation in the same process, with an end of the old one (Claude Code's `/clear`) or without (Codex's
    /// `/new`), keeps the mark, also when the watcher looks between the two.
    ///
    /// But in a tab of the `BLIND` kinds, where a harness that was quit and started again sends the very same, it takes
    /// the mark: the next event StackADE can't read marks the tab again.
    #[test]
    fn a_new_conversation_in_the_marked_process_keeps_the_mark() {
        for agent in SUPPORTED {
            for (end, start) in [
                (true, Start::Conversation),
                (true, Start::Resumed),
                (false, Start::Conversation),
            ] {
                each_marked_tab(agent, |case, reg, generation, watched| {
                    let blind = BLIND.iter().any(|kind| case.ends_with(kind));
                    let case = format!("{case}, end: {end}, {start:?}");
                    // Its next turn, and a harness of the same kind its own tool runs in it, are no new conversation.
                    report(reg, watched, turn(agent, "s1", true));
                    report(reg, watched, starts(agent, "s9", start));
                    report(reg, watched, ends(agent, "s9"));
                    assert_eq!(note(reg).as_deref(), Some(NOTE), "{case}: in the turn");
                    report(reg, watched, turn(agent, "s1", false));
                    if end {
                        report(reg, watched, ends(agent, "s1"));
                        if !watched {
                            reg.set_read_foreground("a", generation, None, Started::Program("wsl.exe".into()));
                        }
                    }
                    report(reg, watched, starts(agent, "s2", start));
                    let row = reg.row("a").unwrap();
                    assert_eq!(row.harness.as_deref(), Some(agent), "{case}");
                    if blind {
                        assert_eq!(note(reg), None, "{case}");
                        assert!(folds(reg, agent, "s2"), "{case}");
                        assert!(reg.set_unreadable(by(agent, "s2"), NOTE), "{case}");
                        assert_eq!(note(reg).as_deref(), Some(NOTE), "{case}: marked again");
                        return;
                    }
                    assert_eq!(note(reg).as_deref(), Some(NOTE), "{case}");
                    assert!(!folds(reg, agent, "s2"), "{case}");
                    assert_eq!(note(reg).as_deref(), Some(NOTE), "{case}");
                });
            }
        }
    }

    /// A conversation picked in the marked process, whose first word is a turn's start (#688), keeps the mark in every
    /// kind of tab, there and back, though it takes the tab over: it runs in that process, also where a start would
    /// take the mark (`BLIND`).
    #[test]
    fn a_conversation_picked_in_the_marked_process_keeps_the_mark() {
        for agent in SUPPORTED {
            each_marked_tab(agent, |case, reg, _, watched| {
                report(reg, watched, turn(agent, "s1", false));
                for (id, other) in [("s2", "s1"), ("s1", "s2")] {
                    let picked = HarnessReport::UnannouncedTurn {
                        agent,
                        session_id: Some(id),
                        dir: None,
                    };
                    report(reg, watched, picked);
                    assert!(!reg.runs_below("a", agent, Some(id)), "{case}: {id}");
                    assert!(reg.runs_below("a", agent, Some(other)), "{case}: {id}");
                    assert_eq!(note(reg).as_deref(), Some(NOTE), "{case}: {id}");
                    assert!(!folds(reg, agent, id), "{case}: {id}");
                    // Its own word that StackADE can't read it changes nothing: the mark stands already.
                    assert!(reg.set_unreadable(by(agent, id), "another"), "{case}: {id}");
                    report(reg, watched, turn(agent, id, false));
                    assert_eq!(note(reg).as_deref(), Some(NOTE), "{case}: {id}");
                }
            });
        }
    }

    /// Each way a process leaves a tab takes the mark along, and the next one of the same harness is judged by its own
    /// events: neither the old one's sentence nor its late word reaches it.
    #[test]
    fn the_next_process_of_the_same_harness_starts_unmarked_however_the_marked_one_left() {
        type Leaves = fn(&Registry, u64, &str) -> bool;
        // Each says whether it applies to a tab in which the harness was launched (true) or typed (false).
        let ways: [(&str, Option<bool>, Leaves); 6] = [
            ("the end mark", Some(true), |reg, generation, _| {
                reg.set_harness_exited("a", generation);
                false
            }),
            ("the prompt", Some(false), |reg, _, _| {
                mark(reg, Mark::Finished(Some(0)));
                false
            }),
            ("a prompt with no end of the command", Some(false), |reg, _, _| {
                mark(reg, Mark::PromptStart);
                false
            }),
            ("a Restart", None, |reg, _, _| {
                let (_, new) = reg.begin_restart("a", None).unwrap();
                reg.process_started("a", new);
                true
            }),
            ("an exit and a Resume", None, |reg, generation, _| {
                reg.mark_exited("a", generation, 0);
                assert_eq!(note(reg), None);
                let (_, _, new) = reg.begin_resume("a").unwrap();
                reg.process_started("a", new);
                true
            }),
            ("another harness in its place", Some(true), |reg, generation, agent| {
                let other = if agent == "codex" { "claude" } else { "codex" };
                reg.set_displacing_agent("a", generation, Some(other.into()));
                assert_eq!(note(reg), None);
                assert!(folds(reg, other, "o1"));
                // That one quit too: the row names the launched harness until the end mark, which is on its way.
                reg.set_displacing_agent("a", generation, None);
                assert_eq!(note(reg), None);
                reg.set_harness_exited("a", generation);
                false
            }),
        ];
        for agent in SUPPORTED {
            // The next one's first word: its start, or a turn's where it sends none (Antigravity's `--conversation`).
            for ((way, launched, leaves), first) in ways.into_iter().flat_map(|w| {
                [
                    (w, starts(agent, "s2", Start::Conversation)),
                    (w, turn(agent, "s2", true)),
                ]
            }) {
                each_marked_tab(agent, |case, reg, generation, watched| {
                    let case = format!("{case}, {way}, {first:?}");
                    let was_launched = reg.row("a").unwrap().agent.is_some();
                    if launched.is_some_and(|launched| launched != was_launched) {
                        return;
                    }
                    let new_tab_process = leaves(reg, generation, agent);
                    assert_eq!(note(reg), None, "{case}");
                    assert!(!reg.set_unreadable(by("grok", "g"), NOTE), "{case}");
                    // Typed into the shell, but where the tab's own process starts it again.
                    if !(was_launched && new_tab_process) {
                        mark(reg, Mark::Executed);
                    }
                    report(reg, watched, first);
                    assert_eq!(note(reg), None, "{case}");
                    assert!(folds(reg, agent, "s2"), "{case}");
                    assert!(!reg.set_unreadable(by(agent, "s1"), NOTE), "{case}: a late word");
                    assert_eq!(note(reg), None, "{case}: a late word");
                    assert!(reg.set_unreadable(by(agent, "s2"), NOTE), "{case}: its own word");
                });
            }
        }
    }

    /// In a shell that marks no prompt (cmd) the watcher says when the marked process left: nothing in front, or another
    /// program. A late word of its session, before the next one reports, marks nothing either.
    #[test]
    fn in_a_shell_that_marks_no_prompt_the_watcher_takes_the_mark() {
        for agent in SUPPORTED {
            for in_front in [None, Some("npm"), Some("grok")] {
                let case = format!("{agent}, {in_front:?}");
                let (reg, generation) = tab(None);
                reads(&reg, generation, agent, Some(agent));
                report(&reg, true, starts(agent, "s1", Start::Conversation));
                assert!(reg.set_unreadable(by(agent, "s1"), NOTE), "{case}");
                match in_front {
                    Some(program) => reads(&reg, generation, program, (program == "grok").then_some("grok")),
                    None => reg.set_read_foreground("a", generation, None, Started::Nothing),
                }
                assert_eq!(note(&reg), None, "{case}");
                reads(&reg, generation, agent, Some(agent));
                assert_eq!(note(&reg), None, "{case}");
                assert!(!reg.set_unreadable(by(agent, "s1"), NOTE), "{case}: a late word");
                report(&reg, true, starts(agent, "s2", Start::Conversation));
                assert!(folds(&reg, agent, "s2"), "{case}");
            }
        }
    }

    /// A reading that couldn't read the processes says nothing of the marked one: named again, it is the same.
    #[test]
    fn a_reading_that_reads_no_process_keeps_the_mark() {
        let (reg, generation) = tab(None);
        reads(&reg, generation, "codex", Some("codex"));
        assert!(reg.set_unreadable(by("codex", "s1"), NOTE));
        reg.set_read_foreground("a", generation, None, Started::Unread);
        assert_eq!(note(&reg), None, "a shell row");
        reads(&reg, generation, "codex", Some("codex"));
        assert_eq!(note(&reg).as_deref(), Some(NOTE));
    }

    /// Where no prompt and no reading came between the two processes, the start of a new one takes the mark, once the old
    /// one's session ended. A `claude -p` the marked process's Bash tool starts is a new process too, below it, and so
    /// is no reason; nor is the marked session's own start, when a status line of it came first.
    #[test]
    fn only_a_new_process_in_front_takes_the_mark_by_its_start() {
        let marked = || {
            let (reg, generation) = tab(None);
            reads(&reg, generation, "claude", Some("claude"));
            report(&reg, true, turn("claude", "s1", true));
            assert!(reg.set_unreadable(by("claude", "s1"), NOTE));
            reg
        };
        let reg = marked();
        report(&reg, true, ends("claude", "s1"));
        assert_eq!(note(&reg).as_deref(), Some(NOTE), "its end alone");
        report(&reg, true, starts("claude", "s2", Start::Process));
        assert_eq!(note(&reg), None);
        assert!(folds(&reg, "claude", "s2"));

        for (case, id, in_turn) in [
            ("its Bash tool's, in the turn", "s2", true),
            ("its Bash tool's, after the turn", "s2", false),
            ("its own, late", "s1", true),
        ] {
            let reg = marked();
            report(&reg, true, turn("claude", "s1", in_turn));
            report(&reg, true, starts("claude", id, Start::Process));
            assert_eq!(note(&reg).as_deref(), Some(NOTE), "{case}");
            assert!(!folds(&reg, "claude", id), "{case}");
        }

        // The harness the tab was launched as is one process until its end mark, whatever its starts say.
        let (reg, _) = tab(Some("claude"));
        assert!(reg.set_unreadable(by("claude", "s1"), NOTE));
        report(&reg, true, ends("claude", "s1"));
        report(&reg, true, starts("claude", "s2", Start::Process));
        assert_eq!(note(&reg).as_deref(), Some(NOTE));
    }

    /// The end mark in a shell tab, whose own Resume started the harness, leaves the harness's name on the row until the
    /// prompt: its late word still changes nothing, and the next start is another process's.
    #[test]
    fn a_shell_tabs_end_mark_leaves_the_sentence_to_the_next_start() {
        for agent in SUPPORTED {
            let (reg, old) = tab(None);
            reg.mark_exited("a", old, 0);
            let (_, _, generation) = reg.begin_resume_starting("a", true, Some((agent, "s1"))).unwrap();
            reg.process_started("a", generation);
            reads(&reg, generation, agent, Some(agent));
            report(&reg, true, starts(agent, "s1", Start::Resumed));
            assert!(reg.set_unreadable(by(agent, "s1"), NOTE), "{agent}");
            reg.set_harness_exited("a", generation);
            assert!(!folds(&reg, agent, "s1"), "{agent}: its late word");
            assert_eq!(note(&reg).as_deref(), Some(NOTE), "{agent}");
            report(&reg, true, starts(agent, "s2", Start::Conversation));
            assert_eq!(note(&reg), None, "{agent}");
            assert!(folds(&reg, agent, "s2"), "{agent}");
        }
    }

    /// The shell panel's shell takes the mark as a row does: nothing more of that process counts as a turn, and the row
    /// that shell becomes shows the sentence once the watcher names the harness. The panel's prompt takes it.
    #[test]
    fn the_shell_panels_shell_takes_the_mark_to_its_tab() {
        for agent in SUPPORTED {
            for prompt in [false, true] {
                let case = format!("{agent}, prompt: {prompt}");
                let reg = Registry::new();
                reg.open_panel("a", relaunch(None), "C:/work".into(), 0, || None);
                mark(&reg, Mark::Executed);
                report(&reg, true, starts(agent, "s1", Start::Process));
                reg.update_live(by(agent, "s1"), |_| Some(live(LiveState::Working, 1)));
                assert!(reg.set_unreadable(by(agent, "s1"), NOTE), "{case}");
                // Its Bash tool's own harness is no new process in front.
                report(&reg, true, starts(agent, "s9", Start::Process));
                if prompt {
                    mark(&reg, Mark::Finished(Some(0)));
                    mark(&reg, Mark::Executed);
                    // Its first word is a turn's start, so only the prompt says that it is another process.
                    report(&reg, true, turn(agent, "s2", true));
                }
                let session = if prompt { "s2" } else { "s1" };
                reg.update_live(by(agent, session), |_| Some(live(LiveState::Working, 2)));
                reg.update_live(by(agent, session), |_| Some(live(LiveState::Done, 3)));
                let turns = reg.snapshot().shell_panel.unwrap().turns.finished;
                assert_eq!(turns, u32::from(prompt), "{case}");
                reg.adopt("a", relaunch(None), "C:/work".into(), 0, || None);
                reads(&reg, 0, agent, Some(agent));
                assert_eq!(note(&reg).is_some(), !prompt, "{case}");
                assert_eq!(reg.row("a").unwrap().live.is_some(), prompt, "{case}");
            }
        }
    }

    /// A harness the watcher reads as a `bun` keeps the mark over a `/new`: the row takes no such start as in front, and
    /// the shell's prompt says when the harness is gone.
    #[test]
    fn a_new_conversation_of_a_harness_bun_runs_keeps_the_mark() {
        let (reg, generation) = tab(None);
        mark(&reg, Mark::Executed);
        report(&reg, true, starts("codex", "s1", Start::Conversation));
        reads(&reg, generation, "bun.exe", None);
        assert!(reg.set_unreadable(by("codex", "s1"), NOTE));
        report(&reg, true, starts("codex", "s2", Start::Conversation));
        assert_eq!(note(&reg).as_deref(), Some(NOTE));
    }

    /// In the shell panel, where nobody reads what the shell runs, a harness quit and started again takes the mark,
    /// whether or not the old one's session said it ended. A panel shell in WSL that marks its prompt says it by the
    /// prompt.
    #[test]
    fn a_harness_started_afresh_in_the_shell_panel_starts_unmarked() {
        for (agent, watched, end) in [
            ("codex", true, true),
            ("codex", false, true),
            ("codex", true, false),
            ("claude", true, true),
        ] {
            let case = format!("{agent}, watched: {watched}, end: {end}");
            let reg = Registry::new();
            reg.open_panel("a", relaunch(None), "C:/work".into(), 0, || None);
            mark(&reg, Mark::Executed);
            report(&reg, watched, starts(agent, "s1", Start::Conversation));
            assert!(reg.set_unreadable(by(agent, "s1"), NOTE), "{case}");
            if end {
                report(&reg, watched, ends(agent, "s1"));
            }
            report(&reg, watched, starts(agent, "s2", Start::Conversation));
            reg.update_live(by(agent, "s2"), |_| Some(live(LiveState::Working, 2)));
            reg.update_live(by(agent, "s2"), |_| Some(live(LiveState::Done, 3)));
            let turns = reg.snapshot().shell_panel.unwrap().turns.finished;
            assert_eq!(turns, u32::from(watched), "{case}");
        }
    }

    /// A launched own agent whose program is Codex's (#420) is marked by Codex's reports, under its own name.
    #[test]
    fn an_own_agents_row_takes_the_mark_of_its_programs_harness() {
        let (reg, generation) = tab(Some("my-codex"));
        reg.set_own_hooks("a", generation, Some("codex".into()));
        assert!(folds(&reg, "codex", "s1"));
        assert!(reg.set_unreadable(by("codex", "s1"), NOTE));
        assert!(!folds(&reg, "codex", "s1"));
        assert_eq!(note(&reg).as_deref(), Some(NOTE));
        reg.set_harness_exited("a", generation);
        assert_eq!(note(&reg), None);
    }

    /// A report the row takes no status from marks nothing: a second session below the tab's, one in the background of
    /// the shell, another harness's, a recognised harness's, one of an unknown or stopped tab, or of a plain shell.
    #[test]
    fn a_report_the_row_takes_no_status_from_marks_nothing() {
        let (reg, generation) = tab(Some("claude"));
        report(&reg, true, turn("claude", "s1", true));
        for (agent, id) in [("claude", "s2"), ("codex", "s1"), ("grok", "s1")] {
            assert!(!reg.set_unreadable(by(agent, id), NOTE), "{agent} {id}");
        }
        let nowhere = Reporter {
            tab_id: "nope",
            ..by("claude", "s1")
        };
        assert!(!reg.set_unreadable(nowhere, NOTE));
        reg.mark_exited("a", generation, 0);
        assert!(!reg.set_unreadable(by("claude", "s1"), NOTE), "stopped");

        let (reg, generation) = tab(None);
        assert!(!reg.set_unreadable("a", NOTE), "a plain shell");
        mark(&reg, Mark::Executed);
        mark(&reg, Mark::Finished(Some(0)));
        report(&reg, true, starts("claude", "bg", Start::Process));
        mark(&reg, Mark::Executed);
        reads(&reg, generation, "claude", Some("claude"));
        assert!(!reg.set_unreadable(by("claude", "bg"), NOTE), "in the background");
        assert_eq!(note(&reg), None);
        reads(&reg, generation, "grok", Some("grok"));
        assert!(!reg.set_unreadable("a", NOTE), "a recognised harness");
    }

    /// The first sentence stays, and a second mark of the process tells the window nothing new.
    #[test]
    fn a_second_mark_changes_and_tells_nothing() {
        let (reg, _) = tab(Some("codex"));
        assert!(reg.set_unreadable(by("codex", "s1"), NOTE));
        let mut rx = reg.subscribe();
        rx.borrow_and_update();
        assert!(reg.set_unreadable(by("codex", "s1"), "another"));
        reg.set_status_note(by("codex", "s1"), Some("another".into()));
        reg.set_status_note(by("codex", "s1"), None);
        assert!(!rx.has_changed().unwrap());
        assert_eq!(note(&reg).as_deref(), Some(NOTE));
    }

    /// Live status switched off: the row says so in place of the mark's sentence, told once, through the harness's next
    /// conversations and the watcher's readings. The mark stands: no status folds, and the first write with live status
    /// on brings its sentence back, unless the process has left.
    #[test]
    fn the_switched_off_sentence_stands_in_for_the_marks_until_live_status_is_on() {
        type On = fn(&Registry, &str, &str);
        let on: [On; 3] = [
            |reg, agent, id| reg.set_status_note(by(agent, id), None),
            |reg, agent, id| reg.set_status_note(by(agent, id), Some("another".into())),
            |reg, agent, id| assert!(reg.set_unreadable(by(agent, id), "another")),
        ];
        for agent in SUPPORTED {
            for on_again in on {
                let (reg, generation) = tab(None);
                mark(&reg, Mark::Executed);
                reads(&reg, generation, agent, Some(agent));
                report(&reg, true, turn(agent, "s1", true));
                assert!(reg.set_unreadable(by(agent, "s1"), NOTE), "{agent}");
                reg.set_status_off(by(agent, "s1"), "off".into());
                assert_eq!(note(&reg).as_deref(), Some("off"), "{agent}");
                let mut rx = reg.subscribe();
                rx.borrow_and_update();
                reg.set_status_off(by(agent, "s1"), "off".into());
                reg.set_status_off(by(agent, "below"), "another".into());
                assert!(!rx.has_changed().unwrap(), "{agent}");
                reads(&reg, generation, agent, Some(agent));
                report(&reg, true, turn(agent, "s1", false));
                report(&reg, true, ends(agent, "s1"));
                report(&reg, true, starts(agent, "s2", Start::Conversation));
                assert_eq!(note(&reg).as_deref(), Some("off"), "{agent}, the next conversation");

                on_again(&reg, agent, "s2");
                assert_eq!(note(&reg).as_deref(), Some(NOTE), "{agent}, on again");
                assert!(!folds(&reg, agent, "s2"), "{agent}");

                reg.set_status_off(by(agent, "s2"), "off".into());
                mark(&reg, Mark::Finished(Some(0)));
                assert_eq!(note(&reg), None, "{agent}, the process left");
            }
        }
    }

    /// Events folded beside the mark land before it, and are taken off, or after it, and change nothing.
    #[test]
    fn events_folded_beside_the_mark_leave_no_status() {
        for _ in 0..50 {
            let (reg, _) = tab(Some("claude"));
            std::thread::scope(|scope| {
                for thread in 0..3u64 {
                    let reg = &reg;
                    scope.spawn(move || {
                        for n in 0..40 {
                            let at = thread * 100 + n;
                            reg.update_live(by("claude", "s1"), |_| Some(live(LiveState::Working, at)));
                            reg.hold_done(by("claude", "s1"), live(LiveState::Done, at));
                            reg.set_status_note(by("claude", "s1"), None);
                            reg.settle_done("a");
                        }
                    });
                }
                assert!(reg.set_unreadable(by("claude", "s1"), NOTE));
            });
            reg.settle_done("a");
            assert_eq!(note(&reg).as_deref(), Some(NOTE));
        }
    }
}
