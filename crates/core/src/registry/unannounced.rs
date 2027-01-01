//! A conversation picked in a harness that doesn't announce it (#688): its first turn is the first StackADE hears of it.

use super::{Entry, Start};

impl Entry {
    /// The first report of a turn of `agent`'s session `session_id`, from a harness that doesn't announce a picked
    /// conversation (`HarnessReport::UnannouncedTurn`). It says what a start of that conversation would
    /// (`Start::Conversation`), so the same rules decide: between the turns of the session the tab follows it ends that
    /// one and is followed, unless it isn't accepted as in front (`conversation_starts`), and one that ended here, as
    /// the replaced one did, runs again. In a turn of the followed session it runs below it.
    ///
    /// It takes the mark of a process whose events StackADE can't read only where that process is known to be gone
    /// (`marked_gone`): this one is then another. Unlike a start (`starts_afresh`) it never does while the process may
    /// run, in any kind of tab, since a picked conversation runs in the process that is marked.
    pub(super) fn unannounced_turn(
        &mut self,
        agent: &str,
        session_id: Option<&str>,
        dir: Option<&str>,
        watched: bool,
    ) -> bool {
        let unmarked = self.marked_gone(agent, session_id) && self.unreadable_left();
        self.resumes(agent, session_id, watched);
        // Before the take-over, as for a start: it forgets the last ended session, which the replaced one then is.
        self.session_starts(agent, session_id, watched);
        self.message_may_take_back(session_id);
        let ended = self.conversation_starts(agent, session_id, Start::Conversation, watched);
        let changed = self.harness_runs(agent, session_id, dir, watched);
        self.turn(agent, session_id, true);
        self.note_message(agent, session_id, dir, watched);
        changed | ended | unmarked
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    /// The rule is the caller's to ask for, whatever the harness.
    const SUPPORTED: [&str; 3] = ["claude", "codex", "antigravity"];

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

    /// The tab "a", in which `agent` runs in front.
    struct Tab {
        reg: Registry,
        generation: u64,
        agent: &'static str,
        /// Whether the foreground watcher reads the tab's processes (not a WSL tab).
        watched: bool,
        case: String,
    }

    impl Tab {
        fn new(agent: &'static str, launched: bool, watched: bool) -> Tab {
            let reg = Registry::new();
            let generation = reg.reserve("a", relaunch(launched.then_some(agent)));
            reg.process_started("a", generation);
            Tab {
                reg,
                generation,
                agent,
                watched,
                case: agent.to_string(),
            }
        }

        fn report(&self, report: HarnessReport<'_>) {
            if self.watched {
                self.reg.report_watched_harness("a", report);
            } else {
                self.reg.report_harness("a", report);
            }
        }

        fn starts(&self, id: &str) {
            self.report(HarnessReport::Started {
                agent: self.agent,
                session_id: Some(id),
                dir: None,
                start: Start::Conversation,
            });
        }

        /// A turn's first report, which works in a directory named like its conversation.
        fn prompt(&self, id: &str) {
            self.report(HarnessReport::UnannouncedTurn {
                agent: self.agent,
                session_id: Some(id),
                dir: Some(&format!("C:/{id}")),
            });
        }

        /// A later model call of the turn that runs (`starts`), or the turn's end.
        fn turn(&self, id: &str, starts: bool) {
            self.report(HarnessReport::Turn {
                agent: self.agent,
                session_id: Some(id),
                dir: None,
                starts,
            });
        }

        /// A report that says no more than that the harness runs: a status line, the end of a model call.
        fn runs(&self, id: &str) {
            self.report(HarnessReport::Running {
                agent: self.agent,
                session_id: Some(id),
                dir: None,
            });
        }

        fn mark(&self, mark: Mark) {
            let view = UiView {
                window_focused: false,
                visible_tabs: Vec::new(),
                main_tab: None,
                selected_tab: None,
            };
            self.reg.mark("a", mark, &view);
        }

        /// The watcher reads `program` in front of the shell, and names the harness `agent` in it.
        fn reads(&self, program: &str, agent: Option<&str>) {
            let foreground = Foreground {
                program: program.into(),
                command_line: None,
                agent: agent.map(Into::into),
            };
            self.reg
                .set_read_foreground("a", self.generation, Some(foreground), Started::Program(program.into()));
        }

        /// The status of `id`'s event `state`: whether the row took it.
        fn folds(&self, id: &str, state: LiveState) -> bool {
            let at = self.reg.row("a").unwrap().live.map_or(0, |live| live.since_ms) + 1;
            let by = Reporter {
                tab_id: "a",
                generation: None,
                agent: Some(self.agent),
                session: Some(id),
            };
            self.reg.update_live(by, |_| {
                Some(LiveStatus {
                    state,
                    ..crate::agents::common::blank(at)
                })
            });
            self.reg.row("a").unwrap().live.is_some_and(|live| live.since_ms == at)
        }

        /// The turn of `id` in the recorded order: a model call, its end and the turn's, each with its status. All of it
        /// reaches the row, or none.
        fn whole_turn(&self, id: &str) -> bool {
            self.prompt(id);
            let mut taken = vec![self.folds(id, LiveState::Working)];
            self.runs(id);
            taken.push(self.folds(id, LiveState::Working));
            self.turn(id, false);
            taken.push(self.folds(id, LiveState::Done));
            assert!(taken.iter().all(|t| *t == taken[0]), "{}: {id}: {taken:?}", self.case);
            taken[0]
        }

        /// The tab follows `id` alone, and what was told last is what the row is.
        fn follows(&self, id: &str, others: &[&str]) {
            let case = &self.case;
            let row = self.reg.row("a").unwrap();
            assert_eq!(row.harness.as_deref(), Some(self.agent), "{case}: {id}");
            assert_eq!(row.current_dir, Some(format!("C:/{id}")), "{case}: {id}");
            assert_eq!(self.reg.subscribe().borrow().sessions[0], row, "{case}: not broadcast");
            assert!(!self.reg.runs_below("a", self.agent, Some(id)), "{case}: {id}");
            for other in others {
                assert!(self.reg.runs_below("a", self.agent, Some(other)), "{case}: {other}");
            }
        }

        /// The conversations that run in the tab.
        fn running(&self) -> Vec<String> {
            let now = self.reg.snapshot().conversations;
            now.into_iter().map(|c| c.session_id).collect()
        }
    }

    /// Each supported harness in front of each kind of tab, by what tells StackADE that it runs there.
    fn each_tab(check: impl Fn(&Tab)) {
        for agent in SUPPORTED {
            for kind in [
                "launched",
                "launched in WSL",
                "named by the watcher",
                "cmd, named by the watcher",
                "named by a hook",
                "in a typed wsl",
                "WSL that marks its prompt",
                "WSL that marks no prompt",
            ] {
                let mut tab = Tab::new(agent, kind.starts_with("launched"), !kind.contains("WSL"));
                tab.case = format!("{agent}, {kind}");
                match kind {
                    "named by the watcher" | "named by a hook" | "in a typed wsl" | "WSL that marks its prompt" => {
                        tab.mark(Mark::Executed);
                    }
                    _ => {}
                }
                match kind {
                    "named by the watcher" | "cmd, named by the watcher" => tab.reads(agent, Some(agent)),
                    "in a typed wsl" => tab.reads("wsl.exe", None),
                    _ => {}
                }
                check(&tab);
            }
        }
    }

    /// The order recorded of Antigravity 1.6.4's `/resume` (`docs/research/2026-12-26-codex-antigravity-hook-events.md`):
    /// a whole turn of A, the status line that names B, then a whole turn of B with no start of it.
    #[test]
    fn a_picked_conversation_takes_the_tab_over_with_its_first_turn() {
        each_tab(|tab| {
            tab.starts("A");
            assert!(tab.whole_turn("A"), "{}", tab.case);
            tab.follows("A", &["B"]);
            tab.runs("B");
            tab.follows("A", &["B"]);
            assert!(tab.whole_turn("B"), "{}", tab.case);
            tab.follows("B", &["A"]);
            assert_eq!(tab.running(), ["B"], "{}", tab.case);
            assert_eq!(tab.reg.row("a").unwrap().turns.finished, 2, "{}", tab.case);
            // A's late word is one of a conversation the tab follows no more.
            tab.runs("A");
            assert!(!tab.folds("A", LiveState::Idle), "{}", tab.case);
            tab.follows("B", &["A"]);
        });
    }

    #[test]
    fn a_conversation_that_starts_inside_a_turn_does_not_take_over() {
        each_tab(|tab| {
            tab.starts("A");
            tab.prompt("A");
            assert!(tab.folds("A", LiveState::Working), "{}", tab.case);
            let row = tab.reg.row("a");
            assert!(!tab.whole_turn("B"), "{}", tab.case);
            assert_eq!(tab.reg.row("a"), row, "{}", tab.case);
            tab.follows("A", &["B"]);
            // One whose turn goes on after A's is still no pick: only a turn's first report is.
            tab.prompt("B");
            tab.turn("A", false);
            tab.turn("B", true);
            tab.runs("B");
            assert!(!tab.folds("B", LiveState::Working), "{}", tab.case);
            tab.turn("B", false);
            tab.follows("A", &["B"]);
            assert!(tab.whole_turn("A"), "{}", tab.case);
            // The same conversation between A's turns is one.
            assert!(tab.whole_turn("B"), "{}", tab.case);
            tab.follows("B", &["A"]);
        });
    }

    /// In the shell panel's shell, one that ran behind the shell and is picked in front of it is gone at the next prompt,
    /// as one whose start says that it was resumed.
    #[test]
    fn a_conversation_picked_in_the_shell_panel_runs_in_front_of_its_shell() {
        for agent in SUPPORTED {
            let mut tab = Tab::new(agent, false, true);
            tab.reg = Registry::new();
            tab.reg.open_panel("a", relaunch(None), "C:/work".into(), 0, || None);
            tab.mark(Mark::Executed);
            tab.mark(Mark::Finished(Some(0)));
            tab.starts("B");
            tab.mark(Mark::Executed);
            tab.prompt("B");
            tab.reg.adopt("a", relaunch(None), "C:/work".into(), 0, || None);
            assert_eq!(tab.running(), ["B"], "{agent}");
            tab.mark(Mark::Finished(Some(0)));
            assert!(tab.running().is_empty(), "{agent}");
        }
    }

    /// A shell tab in WSL whose shell marks no prompt, and whose own Resume started the harness: the launch line's end
    /// mark says that the marked process is gone, and nothing says that another one started but the first turn of the
    /// conversation it resumes, the same one or another.
    #[test]
    fn a_resumed_conversation_takes_the_mark_of_a_process_that_is_gone() {
        const NOTE: &str = "can't read it";
        for agent in SUPPORTED {
            for id in ["A", "B"] {
                let mut tab = Tab::new(agent, false, false);
                tab.case = format!("{agent}, {id}");
                tab.reg.mark_exited("a", tab.generation, 0);
                let (_, _, generation) = tab.reg.begin_resume_starting("a", true, Some((agent, "A"))).unwrap();
                tab.reg.process_started("a", generation);
                assert!(tab.whole_turn("A"), "{}", tab.case);
                let by = Reporter {
                    tab_id: "a",
                    generation: None,
                    agent: Some(agent),
                    session: Some("A"),
                };
                assert!(tab.reg.set_unreadable(by, NOTE), "{}", tab.case);
                let note = || tab.reg.row("a").unwrap().status_note;
                // The next turn of the process that is marked keeps the mark.
                assert!(!tab.whole_turn("A"), "{}", tab.case);
                assert_eq!(note().as_deref(), Some(NOTE), "{}", tab.case);

                tab.reg.set_harness_exited("a", generation);
                // Its late word, or the next one's first status line.
                tab.runs(id);
                assert_eq!(note().as_deref(), Some(NOTE), "{}", tab.case);
                tab.prompt(id);
                assert_eq!(note(), None, "{}", tab.case);
                assert!(tab.folds(id, LiveState::Working), "{}", tab.case);
                tab.follows(id, &[if id == "A" { "B" } else { "A" }]);
                // It is judged by its own events from here on.
                assert!(tab.reg.set_unreadable(
                    Reporter {
                        session: Some(id),
                        ..by
                    },
                    NOTE
                ));
                tab.turn(id, false);
                assert!(!tab.whole_turn(id), "{}: marked again", tab.case);
            }
        }
    }

    /// Quit in a turn, whose end never came: the end mark says the process is gone, so that turn keeps the next
    /// conversation below nothing. Its turn takes the mark and the row together.
    #[test]
    fn a_turn_the_marked_process_left_open_keeps_no_conversation_off_the_row() {
        for agent in SUPPORTED {
            let tab = Tab::new(agent, false, false);
            tab.reg.mark_exited("a", tab.generation, 0);
            let (_, _, generation) = tab.reg.begin_resume_starting("a", true, Some((agent, "A"))).unwrap();
            tab.reg.process_started("a", generation);
            tab.prompt("A");
            let by = Reporter {
                tab_id: "a",
                generation: None,
                agent: Some(agent),
                session: Some("A"),
            };
            assert!(tab.reg.set_unreadable(by, "can't read it"), "{agent}");
            // While the process may run, another one's turn is below the open one.
            tab.prompt("B");
            assert!(tab.reg.runs_below("a", agent, Some("B")), "{agent}");
            tab.reg.set_harness_exited("a", generation);
            tab.prompt("B");
            assert_eq!(tab.reg.row("a").unwrap().status_note, None, "{agent}");
            assert!(tab.folds("B", LiveState::Working), "{agent}");
            tab.follows("B", &["A"]);
        }
    }

    #[test]
    fn a_conversation_can_be_picked_again() {
        each_tab(|tab| {
            tab.starts("A");
            assert!(tab.whole_turn("A"), "{}", tab.case);
            for (id, other) in [("B", "A"), ("A", "B"), ("B", "A")] {
                assert!(tab.whole_turn(id), "{}: {id}", tab.case);
                tab.follows(id, &[other]);
                assert_eq!(tab.running(), [id], "{}", tab.case);
            }
        });
    }
}
