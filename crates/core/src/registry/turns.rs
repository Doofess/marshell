//! A terminal's turns: how many of its agent's turns finished, how many the person has seen, and Mark unread's hold.
//! Everything here runs under the registry's lock, so a hook task, a settle timer and a view report each see the
//! others' changes whole.

use stackade_protocol::api::{LiveState, LiveStatus, Turns, UiView};

/// A live status's identity as a turn: its state and when that state began. A report that keeps both is the same turn.
pub(super) fn key(live: Option<&LiveStatus>) -> Option<(LiveState, u64)> {
    live.map(|l| (l.state, l.since_ms))
}

/// Whether `next` is a turn that finished since `prev`: it is Done or Error, or the CLI's fold said the turn failed
/// while the row stays in another state, and it is not the same report again.
pub(super) fn finished(prev: Option<(LiveState, u64)>, next: &LiveStatus, failed: bool) -> bool {
    (failed || matches!(next.state, LiveState::Done | LiveState::Error)) && prev != key(Some(next))
}

/// What a row keeps beside its `Turns`. Not serialized; a new process starts from the default.
#[derive(Debug, Default)]
pub(super) struct TurnState {
    /// When the last finished turn finished, in ms since the Unix epoch.
    last_finished_ms: u64,
    /// Mark unread's hold: while set, nothing is seen. The value says whether the main area has named something else
    /// (another tab, or nothing) since the mark; the hold ends when it then names this tab again. Window focus, the
    /// tray and scrolling leave the main area's tab as it is, so they never end it.
    hold: Option<bool>,
}

impl TurnState {
    /// Counts one finished turn, which finished at `at_ms`. `on_screen`: the person sees the tab now, so the turn is
    /// seen as it finishes (the app reports a view only when it changes).
    pub(super) fn count(&mut self, turns: &mut Turns, at_ms: u64, on_screen: bool) {
        turns.finished = turns.finished.saturating_add(1);
        self.last_finished_ms = at_ms;
        if turns.oldest_unread_ms.is_none() {
            turns.oldest_unread_ms = Some(at_ms);
        }
        if on_screen {
            self.see(turns);
        }
    }

    /// The person sees the tab: every finished turn is seen, unless Mark unread holds it. True when the turns changed.
    pub(super) fn see(&mut self, turns: &mut Turns) -> bool {
        if self.hold.is_some() || turns.seen == turns.finished {
            return false;
        }
        turns.seen = turns.finished;
        turns.oldest_unread_ms = None;
        true
    }

    /// The main area now draws this tab (`is_this`) or another, or nothing: moves Mark unread's hold on.
    pub(super) fn follow_main(&mut self, is_this: bool) {
        self.hold = match self.hold {
            Some(_) if !is_this => Some(true),
            Some(true) => None,
            kept => kept,
        };
    }

    /// Mark unread: the last finished turn is unread again, and held so until the main area has shown something else
    /// and comes back. `on_main`: the main area draws this tab now. False, changing nothing, when no turn finished.
    pub(super) fn mark_unread(&mut self, turns: &mut Turns, on_main: bool) -> bool {
        if turns.finished == 0 {
            return false;
        }
        if turns.seen == turns.finished {
            turns.seen = turns.finished - 1;
            turns.oldest_unread_ms = Some(self.last_finished_ms);
        }
        self.hold = Some(!on_main);
        true
    }

    /// Mark read: every finished turn is seen, and Mark unread's hold is over. True when the turns changed.
    pub(super) fn mark_read(&mut self, turns: &mut Turns) -> bool {
        self.hold = None;
        self.see(turns)
    }
}

/// Whether `view` shows `tab` to the person: drawn at its last line, with no hiding view over it, in a focused window.
pub(super) fn on_screen(view: &UiView, tab: &str) -> bool {
    view.window_focused && view.visible_tabs.iter().any(|t| t == tab)
}

#[cfg(test)]
mod tests {
    use super::super::{Registry, Relaunch};
    use stackade_protocol::api::{LiveState, LiveStatus, Turns};

    fn agent(name: &str) -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: "claude".into(),
            agent: Some("claude".into()),
            cwd: "C:/work".into(),
            mode: None,
            name: name.into(),
            preset: None,
        }
    }

    fn status(state: LiveState, since_ms: u64) -> LiveStatus {
        LiveStatus {
            state,
            phrase: String::new(),
            detail: None,
            since_ms,
            recap: None,
            model: None,
            effort: None,
            context_pct: None,
            five_hour_pct: None,
            five_hour_resets_at: None,
            seven_day_pct: None,
            subagents: 0,
            subagents_finished: 0,
            woken: false,
        }
    }

    fn turns(reg: &Registry, tab: &str) -> Turns {
        reg.row(tab).unwrap().turns
    }

    fn unread(finished: u32, seen: u32, oldest_unread_ms: Option<u64>) -> Turns {
        Turns {
            finished,
            seen,
            oldest_unread_ms,
        }
    }

    #[test]
    fn a_change_into_done_or_error_counts_once_and_idle_never() {
        let reg = Registry::new();
        reg.reserve("a", agent("A"));
        reg.update_live("a", |_| Some(status(LiveState::Working, 1)));
        assert_eq!(turns(&reg, "a"), Turns::default());
        reg.update_live("a", |_| Some(status(LiveState::Done, 2)));
        assert_eq!(turns(&reg, "a"), unread(1, 0, Some(2)));
        // The same report again, and a status line that changes only the meter, are the same turn.
        reg.update_live("a", |_| Some(status(LiveState::Done, 2)));
        reg.update_live("a", |prev| {
            let mut next = prev.cloned().unwrap();
            next.context_pct = Some(40);
            Some(next)
        });
        assert_eq!(turns(&reg, "a"), unread(1, 0, Some(2)));
        // An interrupt's Idle is no finished turn.
        reg.update_live("a", |_| Some(status(LiveState::Working, 3)));
        reg.update_live("a", |_| Some(status(LiveState::Idle, 4)));
        assert_eq!(turns(&reg, "a"), unread(1, 0, Some(2)));
        // A turn that ends in an error counts; the oldest unread stays the first.
        reg.update_live("a", |_| Some(status(LiveState::Error, 5)));
        assert_eq!(turns(&reg, "a"), unread(2, 0, Some(2)));
    }

    #[test]
    fn a_new_process_starts_from_no_turns_and_no_hold() {
        use stackade_protocol::api::{SessionMode, UiView};
        let reg = Registry::new();
        reg.reserve("a", agent("A"));
        let on_screen = UiView {
            window_focused: true,
            visible_tabs: vec!["a".into()],
            main_tab: Some("a".into()),
            selected_tab: None,
        };
        let finish = |since: u64| {
            reg.update_live("a", |_| Some(status(LiveState::Working, since)));
            reg.update_live("a", |_| Some(status(LiveState::Done, since + 1)));
        };
        finish(1);
        reg.apply_view(&on_screen);
        reg.mark_unread("a").unwrap();
        reg.begin_restart("a", SessionMode::Plan).unwrap();
        assert_eq!(turns(&reg, "a"), Turns::default());
        // The hold went with the old process: a turn seen now is seen.
        finish(10);
        reg.apply_view(&on_screen);
        assert_eq!(turns(&reg, "a"), unread(1, 1, None));
        reg.mark_exited("a", reg.generation("a").unwrap(), 0);
        // An exited terminal keeps its turns until a new process starts.
        assert_eq!(turns(&reg, "a"), unread(1, 1, None));
        reg.begin_resume("a").unwrap();
        assert_eq!(turns(&reg, "a"), Turns::default());
    }

    #[test]
    fn a_shell_tab_keeps_its_agents_turns_after_the_agent_quits() {
        use crate::pty::Mark;
        let reg = Registry::new();
        reg.reserve(
            "s",
            Relaunch {
                agent: None,
                profile_id: "pwsh".into(),
                ..agent("pwsh")
            },
        );
        let away = stackade_protocol::api::UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        };
        reg.mark("s", Mark::Executed, &away);
        assert!(reg.mark_hook_agent("s", "claude", Some("x")));
        reg.update_live("s", |_| Some(status(LiveState::Working, 1)));
        reg.update_live("s", |_| Some(status(LiveState::Done, 2)));
        // The agent ends, and the shell's prompt comes back.
        reg.clear_hook_agent("s", "claude", Some("x"));
        reg.mark("s", Mark::PromptStart, &away);
        let row = reg.row("s").unwrap();
        assert_eq!(row.live, None);
        assert_eq!(row.turns, unread(1, 0, Some(2)));
    }

    #[test]
    fn a_fold_can_report_a_failed_turn_without_error_and_it_counts_once() {
        use super::super::Fold;
        let reg = Registry::new();
        reg.reserve("a", agent("A"));
        reg.update_live("a", |_| Some(status(LiveState::Working, 1)));
        // A fake fold, as Copilot CLI's unrecoverable error: the row reads Idle with the error's words.
        let failed = |phrase: &str| {
            let mut live = status(LiveState::Idle, 7);
            live.phrase = phrase.into();
            Fold {
                live,
                failed_turn: true,
            }
        };
        reg.update_live_turn("a", |_| Some(failed("Model unavailable")));
        assert_eq!(reg.row("a").unwrap().live.unwrap().state, LiveState::Idle);
        assert_eq!(turns(&reg, "a"), unread(1, 0, Some(7)));
        // The same failure reported again, even in other words, is the same turn.
        reg.update_live_turn("a", |_| Some(failed("Model unavailable")));
        reg.update_live_turn("a", |_| Some(failed("Model unavailable (retry later)")));
        assert_eq!(turns(&reg, "a"), unread(1, 0, Some(7)));
        // Without the flag an Idle is no turn.
        reg.update_live("a", |_| Some(status(LiveState::Working, 8)));
        reg.update_live_turn("a", |_| {
            Some(Fold {
                live: status(LiveState::Idle, 9),
                failed_turn: false,
            })
        });
        assert_eq!(turns(&reg, "a"), unread(1, 0, Some(7)));
    }
}
