//! A shell tab the person left says that its command ended (#800): its row is Needs you with "Command Finished".
//!
//! - Only a command whose start and end the shell both marked: an empty Enter, a prompt drawn again and Command Prompt,
//!   which marks no start, say nothing.
//! - Nothing for a command that a harness ran in, which has its own way to say that it is done.
//! - It is no call: no banner, sound or flash tells it. A call that nobody saw waits behind it, for the notifier to go on
//!   with (`ReportedWaits::calls`) and for the row to say again once the end is over.

use super::Entry;
use super::program_status::now_ms;
use crate::pty::Mark;
use stackade_protocol::api::Attention;

/// What the row says once its command ended.
const WORDS: &str = "Command Finished";

/// What is known of the command that runs in a tab's shell, and of its end.
#[derive(Debug, Default)]
pub(super) struct CommandEnd {
    ran: Ran,
    /// The bell or notification that nobody had seen when the row began to say that the command ended.
    call: Option<Attention>,
}

/// What ran in the shell since it last marked a command's start.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Ran {
    /// No command: the shell marked none yet, or the last one's end.
    #[default]
    Nothing,
    Command,
    /// A command that a harness ran in, though its name may be gone from the row by the command's end.
    Harness,
}

impl CommandEnd {
    /// A harness runs in the command.
    pub(super) fn harness_runs(&mut self) {
        if self.ran == Ran::Command {
            self.ran = Ran::Harness;
        }
    }

    /// What the shell panel's shell ran as it became a tab.
    pub(super) fn carried(self) -> Self {
        CommandEnd {
            ran: self.ran,
            call: None,
        }
    }
}

impl Entry {
    /// The shell marked a command's start, its end or a prompt. True when a command ended that no harness ran in. Asked
    /// before the mark takes a harness's name and reports off the row.
    pub(super) fn command_ends(&mut self, mark: &Mark) -> bool {
        match mark {
            Mark::Executed => {
                self.command_end.ran = if self.info.harness.is_some() {
                    Ran::Harness
                } else {
                    Ran::Command
                };
                false
            }
            // A prompt with no end before it says nothing of the command.
            Mark::PromptStart => {
                self.command_end.ran = Ran::Nothing;
                false
            }
            Mark::Finished(_) => {
                let ran = std::mem::take(&mut self.command_end.ran);
                // One that reported in its output and was never named, as in a WSL tab with no hooks set up there. The hooks'
                // status says nothing of this command: one may be left from a harness that the Sidebar Shell ran.
                ran == Ran::Command && self.reports.spoke().is_none()
            }
            _ => false,
        }
    }

    /// The process changed: what the old one ran ends no more.
    pub(super) fn forget_command(&mut self) {
        self.command_end = CommandEnd::default();
    }

    /// The command that ran in the tab's shell ended, and the person isn't in the tab.
    pub(super) fn tell_end(&mut self) {
        self.command_end.call = self.info.attention.take();
        self.info.attention = Some(Attention {
            message: Some(WORDS.to_string()),
            since_ms: now_ms(),
            limited: false,
            asked_for: None,
            ended: true,
        });
    }

    /// The person selected the tab, its next command starts, or a call comes: the row says no more that its last command
    /// ended, and says again the call that nobody saw. True when the row changed.
    pub(super) fn end_over(&mut self) -> bool {
        let over = self.says_ended();
        if over {
            self.info.attention = self.command_end.call.take();
        }
        over
    }

    /// The window shows the tab: a call is seen. An end isn't, which only selecting the tab ends (the owner, #800). True
    /// when the row changed.
    pub(super) fn call_seen(&mut self) -> bool {
        if self.says_ended() {
            self.call_dropped();
            return false;
        }
        self.drop_attention()
    }

    /// No call waits behind the end any more.
    pub(super) fn call_dropped(&mut self) {
        self.command_end.call = None;
    }

    /// The call that waits behind the end that the row says.
    pub(super) fn call_behind_the_end(&self) -> Option<&Attention> {
        self.command_end.call.as_ref()
    }

    fn says_ended(&self) -> bool {
        self.info.attention.as_ref().is_some_and(|a| a.ended)
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;

    const FINISHED: Mark = Mark::Finished(Some(0));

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

    /// The shell tabs "a" and "b", with "b" selected in a focused window.
    fn left() -> Registry {
        let reg = Registry::new();
        for tab in ["a", "b"] {
            reg.reserve(tab, relaunch(None));
        }
        reg.apply_view(&on("b"));
        reg
    }

    /// `tab` is selected and drawn at its last line, in a focused window.
    fn on(tab: &str) -> UiView {
        view(true, &[tab], Some(tab))
    }

    fn view(focused: bool, drawn: &[&str], main: Option<&str>) -> UiView {
        UiView {
            window_focused: focused,
            visible_tabs: drawn.iter().map(|tab| tab.to_string()).collect(),
            main_tab: main.map(Into::into),
            selected_tab: None,
        }
    }

    /// The tab "a" sends `marks`, while the window shows what it last said.
    fn marks(reg: &Registry, marks: &[Mark]) {
        for mark in marks {
            reg.mark("a", mark.clone(), &on("b"));
        }
    }

    fn attention(reg: &Registry) -> Option<Attention> {
        reg.row("a").unwrap().attention
    }

    /// What the row says, and whether that is a command's end.
    fn says(reg: &Registry) -> Option<(String, bool)> {
        attention(reg).map(|a| (a.message.unwrap_or_default(), a.ended))
    }

    fn end() -> Option<(String, bool)> {
        Some(("Command Finished".into(), true))
    }

    #[test]
    fn a_command_that_ends_in_a_tab_the_person_left_says_so() {
        for code in [Some(0), Some(1), None] {
            let reg = left();
            marks(&reg, &[Mark::Executed]);
            assert_eq!(says(&reg), None);
            let mut rows = reg.subscribe();
            rows.borrow_and_update();
            marks(&reg, &[Mark::Finished(code)]);
            assert!(rows.has_changed().unwrap(), "{code:?}");
            assert_eq!(says(&reg), end(), "{code:?}");
            let attention = attention(&reg).unwrap();
            assert!(attention.since_ms > 0 && !attention.limited && attention.asked_for.is_none());
            // The prompt that follows leaves it.
            marks(&reg, &[Mark::PromptStart, Mark::CommandStart]);
            assert_eq!(says(&reg), end(), "{code:?}");
        }
    }

    /// Whatever hides it (Settings, History, a side pane over the main area), and with StackADE behind another window, the
    /// selected tab is the selected one.
    #[test]
    fn a_command_that_ends_in_the_selected_tab_says_nothing() {
        for (why, now) in [
            ("on screen", on("a")),
            ("behind another window", view(false, &["a"], Some("a"))),
            ("scrolled up", view(true, &[], Some("a"))),
            ("covered", view(true, &[], None)),
            ("covered, behind another window", view(false, &[], None)),
        ] {
            let reg = left();
            reg.apply_view(&on("a"));
            reg.apply_view(&now);
            marks(&reg, &[Mark::Executed, FINISHED, Mark::PromptStart]);
            assert_eq!(says(&reg), None, "{why}");
        }
    }

    /// The view a mark comes with is read before the registry's lock is taken, so the tab may have been selected, or left,
    /// since: whichever came first at the registry counts.
    #[test]
    fn a_tab_selected_or_left_as_its_command_ends_goes_by_the_last_word_of_the_window() {
        let reg = left();
        marks(&reg, &[Mark::Executed]);
        reg.apply_view(&on("a"));
        reg.mark("a", FINISHED, &on("b"));
        assert_eq!(says(&reg), None, "selected just before");

        let reg = left();
        marks(&reg, &[Mark::Executed, FINISHED]);
        assert_eq!(says(&reg), end());
        reg.apply_view(&on("a"));
        assert_eq!(says(&reg), None, "selected just after");

        let reg = left();
        reg.apply_view(&on("a"));
        marks(&reg, &[Mark::Executed]);
        reg.apply_view(&on("b"));
        reg.mark("a", FINISHED, &on("a"));
        assert_eq!(says(&reg), end(), "left while it ran");
    }

    /// Selecting is enough, wherever the tab is scrolled to and whichever window is in front.
    #[test]
    fn selecting_the_tab_ends_it_and_nothing_else_the_window_shows_does() {
        for (why, now, ends) in [
            ("selected", on("a"), true),
            ("selected, scrolled up", view(true, &[], Some("a")), true),
            ("selected, behind another window", view(false, &["a"], Some("a")), true),
            ("drawn beside it", view(true, &["b", "a"], Some("b")), false),
            ("drawn, the main area covered", view(true, &["a"], None), false),
        ] {
            let reg = left();
            marks(&reg, &[Mark::Executed, FINISHED, Mark::PromptStart]);
            let before = attention(&reg);
            let mut rows = reg.subscribe();
            rows.borrow_and_update();
            reg.apply_view(&now);
            assert_eq!(rows.has_changed().unwrap(), ends, "{why}");
            assert_eq!(attention(&reg), before.filter(|_| !ends), "{why}");
        }
        // A tab that is only drawn as its command ends says so too.
        let reg = left();
        let beside = view(true, &["b", "a"], Some("b"));
        reg.apply_view(&beside);
        for mark in [Mark::Executed, FINISHED] {
            reg.mark("a", mark, &beside);
        }
        assert_eq!(says(&reg), end());
    }

    #[test]
    fn the_next_command_ends_it() {
        let reg = left();
        marks(&reg, &[Mark::Executed, FINISHED, Mark::PromptStart]);
        assert_eq!(says(&reg), end());
        marks(&reg, &[Mark::Executed]);
        assert_eq!(says(&reg), None);
        marks(&reg, &[Mark::Finished(Some(1))]);
        assert_eq!(says(&reg), end(), "that one's end");
    }

    /// An empty Enter, a Ctrl+C at the prompt and a prompt drawn again say nothing of a command.
    #[test]
    fn no_end_without_a_command_that_ran() {
        use Mark::{Executed, PromptStart};
        let empty = Mark::Finished(None);
        for (why, sent) in [
            ("the first prompt", vec![empty.clone(), PromptStart]),
            ("the first prompt, with a code", vec![FINISHED, PromptStart]),
            ("a prompt alone (Command Prompt)", vec![PromptStart, PromptStart]),
            (
                "an empty Enter, twice",
                vec![PromptStart, empty.clone(), PromptStart, empty.clone(), PromptStart],
            ),
            ("a start with no end", vec![Executed, PromptStart]),
            ("an end after that prompt", vec![Executed, PromptStart, FINISHED]),
        ] {
            let reg = left();
            marks(&reg, &sent);
            assert_eq!(says(&reg), None, "{why}");
        }
        // Nor do they raise anew what is over, or change what stands.
        for (why, sent) in [
            ("two ends in a row", vec![FINISHED]),
            ("an empty Enter", vec![PromptStart, empty, PromptStart]),
            ("a prompt drawn again", vec![PromptStart, PromptStart]),
        ] {
            let reg = left();
            marks(&reg, &[Executed, FINISHED]);
            let told = attention(&reg);
            std::thread::sleep(Duration::from_millis(3));
            marks(&reg, &sent);
            assert_eq!(attention(&reg), told, "{why}");
            reg.apply_view(&on("a"));
            reg.apply_view(&on("b"));
            marks(&reg, &sent);
            assert_eq!(attention(&reg), None, "{why}, once seen");
        }
    }

    /// A new process's first prompt brings a D too, which must not read as the end of what the old one ran.
    #[test]
    fn a_shell_that_ends_or_restarts_says_nothing() {
        let from = |generation: u64| Reporter {
            generation: Some(generation),
            ..Reporter::from("a")
        };
        let reg = left();
        let old = reg.generation("a").unwrap();
        marks(&reg, &[Mark::Executed]);
        reg.mark_exited("a", old, 0);
        assert_eq!(says(&reg), None, "its own exit");
        marks(&reg, &[FINISHED]);
        assert_eq!(says(&reg), None, "a late mark after the exit");
        reg.begin_resume("a").unwrap();
        marks(&reg, &[FINISHED, Mark::PromptStart]);
        assert_eq!(says(&reg), None, "the resumed shell's first prompt");

        let reg = left();
        let old = reg.generation("a").unwrap();
        marks(&reg, &[Mark::Executed]);
        let (_, new) = reg.begin_restart("a", None).unwrap();
        reg.mark(from(old), FINISHED, &on("b"));
        assert_eq!(says(&reg), None, "the replaced process's own end");
        reg.mark(from(new), FINISHED, &on("b"));
        reg.mark(from(new), Mark::PromptStart, &on("b"));
        assert_eq!(says(&reg), None, "the new shell's first prompt");
        reg.mark(from(new), Mark::Executed, &on("b"));
        reg.mark(from(old), FINISHED, &on("b"));
        assert_eq!(says(&reg), None, "the old process's end during the new one's command");
        reg.mark(from(new), FINISHED, &on("b"));
        assert_eq!(says(&reg), end());
        // What a tab says of its command goes with the process.
        reg.begin_restart("a", None).unwrap();
        assert_eq!(says(&reg), None);
    }

    fn calls(words: &str) -> Mark {
        Mark::Notify(Some(words.into()))
    }

    /// A bell or a notification of the running command says its own words until that command ends, seen or not.
    #[test]
    fn a_call_says_its_words_until_its_command_ends() {
        for (call, words) in [(Mark::Bell, ""), (calls("Which one?"), "Which one?")] {
            for seen in [false, true] {
                let reg = left();
                marks(&reg, &[Mark::Executed, call.clone()]);
                let called = attention(&reg).unwrap();
                assert_eq!(says(&reg), Some((words.into(), false)));
                if seen {
                    reg.apply_view(&on("a"));
                    reg.apply_view(&on("b"));
                    assert_eq!(says(&reg), None);
                }
                std::thread::sleep(Duration::from_millis(3));
                marks(&reg, &[FINISHED, Mark::PromptStart]);
                assert_eq!(says(&reg), end(), "{words:?}, seen: {seen}");
                assert!(attention(&reg).unwrap().since_ms > called.since_ms, "a time of its own");
                reg.apply_view(&on("a"));
                assert_eq!(says(&reg), None, "{words:?}, seen: {seen}");
            }
        }
    }

    /// The selected tab, with StackADE behind another window, keeps a bell as it did before #800.
    #[test]
    fn a_call_in_the_selected_tab_outlasts_its_command() {
        let reg = left();
        reg.apply_view(&view(false, &["a"], Some("a")));
        for mark in [Mark::Executed, Mark::Bell, FINISHED, Mark::PromptStart, Mark::Executed] {
            reg.mark("a", mark, &view(false, &["a"], Some("a")));
        }
        assert_eq!(says(&reg), Some((String::new(), false)));
        reg.apply_view(&on("a"));
        assert_eq!(says(&reg), None);
    }

    /// A call nobody has seen stood before #800 whatever the shell ran next, so it is back once its command's end is over,
    /// with its time: the notifier told it already.
    #[test]
    fn a_call_nobody_saw_is_back_once_the_end_is_over() {
        let reg = left();
        marks(&reg, &[Mark::Executed, calls("Which one?")]);
        let called = attention(&reg);
        marks(&reg, &[FINISHED, Mark::PromptStart, Mark::Executed]);
        assert_eq!(attention(&reg), called, "the next command");
        marks(&reg, &[FINISHED]);
        assert_eq!(says(&reg), end());
        // Selected, but scrolled up: the call waits for its last line, as it did.
        reg.apply_view(&view(true, &[], Some("a")));
        assert_eq!(attention(&reg), called);
        reg.apply_view(&on("a"));
        assert_eq!(attention(&reg), None);

        // Seen beside the selected tab, it is gone from behind the end too.
        let reg = left();
        marks(&reg, &[Mark::Executed, calls("Which one?"), FINISHED]);
        reg.apply_view(&view(true, &["b", "a"], Some("b")));
        assert_eq!(says(&reg), end());
        marks(&reg, &[Mark::Executed]);
        assert_eq!(attention(&reg), None);

        // Typing in the tab takes both, as it takes a call.
        let reg = left();
        marks(&reg, &[Mark::Executed, calls("Which one?"), FINISHED]);
        reg.note_input("a");
        assert_eq!(attention(&reg), None);
        marks(&reg, &[Mark::Executed]);
        assert_eq!(attention(&reg), None);
    }

    /// A notification at the prompt (a job in the background) is a call as before, though the row says that the last command
    /// ended. A bell there still is none.
    #[test]
    fn a_notification_after_the_end_takes_the_row() {
        let reg = left();
        marks(&reg, &[Mark::Executed, FINISHED, Mark::PromptStart]);
        let ended = attention(&reg).unwrap();
        marks(&reg, &[Mark::Bell]);
        assert_eq!(attention(&reg), Some(ended.clone()));
        std::thread::sleep(Duration::from_millis(3));
        marks(&reg, &[Mark::Notify(None)]);
        assert_eq!(says(&reg), Some((String::new(), false)));
        assert!(attention(&reg).unwrap().since_ms > ended.since_ms, "it is a new call");

        // One that nobody saw since before the end is still that one.
        let reg = left();
        marks(&reg, &[Mark::Executed, Mark::Bell]);
        let first = attention(&reg).unwrap();
        marks(&reg, &[FINISHED, Mark::PromptStart, calls("Job 1 done")]);
        let now = attention(&reg).unwrap();
        assert_eq!(now.message.as_deref(), Some("Job 1 done"));
        assert_eq!((now.since_ms, now.ended), (first.since_ms, false));
    }

    fn in_front(reg: &Registry, program: &str, agent: Option<&str>) {
        let foreground = Foreground {
            program: program.into(),
            command_line: None,
            agent: agent.map(Into::into),
        };
        reg.set_foreground("a", reg.generation("a").unwrap(), Some(foreground));
    }

    /// A harness has its own way to say that it is done, or none (a recognised one's "stopped" notice), and its end is no
    /// command's: also where its name is gone from the row before the shell's prompt is back.
    #[test]
    fn a_harness_that_ends_says_nothing() {
        let nothing_in_front = |reg: &Registry| reg.set_foreground("a", reg.generation("a").unwrap(), None);
        for agent in ["claude", "codex", "antigravity", "grok", "aider", "mine"] {
            for gone_first in [false, true] {
                let reg = left();
                marks(&reg, &[Mark::Executed]);
                in_front(&reg, agent, Some(agent));
                if gone_first {
                    nothing_in_front(&reg);
                    assert_eq!(reg.row("a").unwrap().harness, None);
                }
                marks(&reg, &[FINISHED, Mark::PromptStart]);
                assert_eq!(says(&reg), None, "{agent}, gone first: {gone_first}");
                // The shell's next command is one again.
                marks(&reg, &[Mark::Executed]);
                in_front(&reg, "node", None);
                marks(&reg, &[FINISHED]);
                assert_eq!(says(&reg), end(), "{agent}");
            }
        }
        // Named by its hooks alone, as in a WSL tab, and by its session's end no more.
        for agent in ["claude", "codex", "antigravity"] {
            for ends in [false, true] {
                let reg = left();
                marks(&reg, &[Mark::Executed]);
                assert!(reg.mark_hook_agent("a", agent, Some("s1")));
                if ends {
                    assert!(reg.clear_hook_agent("a", agent, Some("s1")));
                    assert_eq!(reg.row("a").unwrap().harness, None);
                }
                marks(&reg, &[FINISHED, Mark::PromptStart]);
                assert_eq!(says(&reg), None, "{agent}, its session ended: {ends}");
            }
        }
        // Known by its own reports alone: in a WSL tab with no hooks set up there.
        for read in [None, Some("wsl")] {
            let reg = left();
            marks(&reg, &[Mark::Executed]);
            codex_reports(&reg);
            // The watcher sees no harness there.
            match read {
                Some(program) => in_front(&reg, program, None),
                None => nothing_in_front(&reg),
            }
            marks(&reg, &[FINISHED]);
            assert_eq!(says(&reg), None, "{read:?}");
            marks(&reg, &[Mark::Executed, FINISHED]);
            assert_eq!(says(&reg), end(), "{read:?}");
        }
    }

    /// Codex CLI says in its output that it is idle.
    fn codex_reports(reg: &Registry) {
        let report = crate::pty::StatusReport {
            state: crate::pty::ReportedState::Idle,
            kind: None,
            id: None,
            app: Some("codex".into()),
        };
        reg.status_reported("a", reg.generation("a").unwrap(), report);
    }

    /// `ssh` is a command of this PC's shell, whatever runs on the other machine: a harness there that reported before the
    /// watcher saw the `ssh` doesn't keep its end quiet.
    #[test]
    fn an_ssh_that_ends_says_so_whatever_ran_on_the_other_machine() {
        let reg = left();
        let generation = reg.generation("a").unwrap();
        marks(&reg, &[Mark::Executed]);
        codex_reports(&reg);
        let argv = ["ssh".to_string(), "box".to_string()];
        reg.ssh_seen("a", generation, 7, &argv, None, Some(Instant::now()));
        codex_reports(&reg);
        assert_eq!(says(&reg), None);
        marks(&reg, &[FINISHED]);
        assert_eq!(says(&reg), end());
    }

    /// A harness the tab was launched as returns to its shell: the tab is a shell tab from then on, for its next command.
    #[test]
    fn a_launched_harness_that_ends_says_nothing_and_its_shells_next_command_does() {
        for agent in ["claude", "codex", "antigravity", "grok", "mine"] {
            for marked in [false, true] {
                let reg = Registry::new();
                let generation = reg.reserve("a", relaunch(Some(agent)));
                reg.process_started("a", generation);
                // Whether the shell marks the line that starts the harness.
                if marked {
                    marks(&reg, &[Mark::Executed]);
                }
                reg.set_harness_exited("a", generation);
                assert_eq!(reg.row("a").unwrap().harness, None);
                marks(&reg, &[FINISHED, Mark::PromptStart]);
                assert_eq!(says(&reg), None, "{agent}, marked: {marked}");
                marks(&reg, &[Mark::Executed, FINISHED]);
                assert_eq!(says(&reg), end(), "{agent}");
            }
        }
    }

    /// What a harness said in the Sidebar Shell, and left there without a word of its end, stays on the tab the shell
    /// becomes. The row's attention still gets a later command's end. Only that is checked here: the window shows the
    /// status that was left, and not the attention beside it, a known limit (`docs/PLAN.md`, "Plain terminals").
    #[test]
    fn a_status_left_from_the_sidebar_shell_keeps_no_end_from_the_rows_attention() {
        let reg = Registry::new();
        reg.open_panel("a", relaunch(None), "C:/work".into(), 7, || None);
        reg.mark("a", Mark::Executed, &on("b"));
        let done = LiveStatus {
            state: LiveState::Done,
            ..crate::agents::common::blank(5)
        };
        reg.update_live("a", |_| Some(done));
        marks(&reg, &[FINISHED, Mark::PromptStart]);
        reg.adopt("a", relaunch(None), "C:/work".into(), 7, || None);
        marks(&reg, &[Mark::Executed, FINISHED]);
        assert_eq!(says(&reg), end());
    }

    /// The Sidebar Shell has no row. A command that runs as it becomes a tab ends in that tab; one that ended before didn't,
    /// nor does a harness that reported in it.
    #[test]
    fn the_sidebar_shells_command_says_so_only_once_it_is_a_tab() {
        let ran = [Mark::Executed, FINISHED, Mark::PromptStart];
        for (why, before, reports, after, says_so) in [
            ("a command that runs", &ran[..1], false, &ran[1..], true),
            ("one that ended before", &ran[..], false, &ran[1..], false),
            ("no command", &ran[1..], false, &ran[1..], false),
            ("a new one", &ran[..], false, &ran[..], true),
            ("a harness that runs", &ran[..1], true, &ran[1..], false),
        ] {
            let reg = Registry::new();
            reg.open_panel("a", relaunch(None), "C:/work".into(), 7, || None);
            for mark in before {
                reg.mark("a", mark.clone(), &on("b"));
            }
            if reports {
                reg.report_watched_harness(
                    "a",
                    HarnessReport::Running {
                        agent: "claude",
                        session_id: Some("s1"),
                        dir: None,
                    },
                );
            }
            reg.adopt("a", relaunch(None), "C:/work".into(), 7, || None);
            assert_eq!(says(&reg), None, "{why}: as it becomes a tab");
            assert_eq!(reg.row("a").unwrap().command, CommandState::Unknown, "{why}");
            // It is selected as it becomes one, and then left.
            reg.apply_view(&on("a"));
            reg.apply_view(&on("b"));
            marks(&reg, after);
            assert_eq!(says(&reg).is_some(), says_so, "{why}");
        }
    }
}
