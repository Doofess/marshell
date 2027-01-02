//! The plan that a turn of Claude Code left in its side panel, where it waits for the person to start it (#798). Nothing
//! tells of that wait, so it is read from what the turn wrote (`agents::plan_panel`): one that ended, or was cut short,
//! with the panel's plan as its last file and no other left a plan to start.
//!
//! It is no part of `Entry::hooked`: the turn is over, and the hooks say so. The row alone says the plan's words in the
//! place of that end (`Entry::show_status`), so the guard on StackADE's own typing is as after any Done, and the turn
//! counts as the finished one it is. What is kept is the current turn's: the next message, another turn, another session and
//! whatever drops the harness's status leave nothing of it, and Esc closes the panel, unless the harness's next report says
//! that it cut the turn's end short (`Left::Closed`). Only which end was shown as the wait stays past them (`Shown`), so that
//! end isn't told a second time as Done.

use super::Entry;
use super::joined::waits;
use super::question::Said;
use crate::agents::claude::panel::{PLAN_TO_START, Turn, Wrote};
use crate::pty::ReportedState;
use serde_json::Value;
use stackade_protocol::api::{LiveState, LiveStatus};
use std::time::{Duration, Instant};

/// What the current turn wrote, as far as it says whether a plan waits.
#[derive(Debug, Default)]
pub(super) struct Plan {
    /// The turn `left` is of.
    turn: Option<Turn>,
    left: Left,
    /// What the row would say without the wait, while it shows it.
    behind: Option<Said>,
    /// The last end that the row showed as a wait. It outlives `left`: the row may say that same end again as its Done.
    shown: Option<Shown>,
}

/// An end of a turn that the row showed as a plan to start, which the notifier tells as that and not as Done too.
#[derive(Debug)]
struct Shown {
    /// The turn, until it goes on: its next end is another one.
    turn: Option<Turn>,
    /// When the wait began, by which the notifier knows it.
    wait_ms: u64,
    /// When the Done of that end began. Not always the wait's own time: after an Esc the wait has the time of that, and the
    /// turn's late `Stop` gives a Done of its own.
    done_ms: Option<u64>,
}

#[derive(Debug, Default, PartialEq)]
enum Left {
    /// The turn's start wasn't seen, so what it wrote before isn't known: it raises nothing.
    #[default]
    Unseen,
    /// No plan to start, and no other file: nothing at all, or a command after the plan's last write, which may have
    /// carried it out. What ran before that write counts for nothing: it is how a harness looks around, also before it
    /// changes a plan.
    Nothing,
    /// The panel's plan, and nothing after it. `since_ms`: when the wait it is now began, by which it is known: the report
    /// of an interrupt and a late `Stop` are one end.
    Plan { since_ms: Option<u64> },
    /// Esc was typed `at` while the harness reported that it works, so the panel is closed, unless its next report says that
    /// the Esc cut the turn's end short (`Plan::reported`). `since_ms`: of the `Plan` it was.
    Closed { since_ms: Option<u64>, at: Instant },
    /// Another file, or the panel was closed. For the rest of the turn.
    Over,
}

/// The one harness with such a panel.
const HARNESS: &str = "claude";

/// How long after an Esc the report may come that it cut the turn's end short: it was recorded after about 80 ms, and a busy
/// PC takes longer. Past it, the report is of something else.
const CUT_COMES_LATE: Duration = Duration::from_secs(3);

impl Plan {
    /// Folds in what an event of `turn` says it `wrote`. `turn` is None for a subagent's, which may outlive its turn.
    /// `in_turn`: the harness is in a turn, as far as the row knows.
    fn hear(&mut self, wrote: Wrote, turn: Option<Turn>, in_turn: bool) {
        match wrote {
            Wrote::Message => {
                self.turn = turn;
                self.left = Left::Nothing;
                return;
            }
            Wrote::Session => {
                self.forget();
                return;
            }
            // It goes on with the turn it came in. Between turns, nothing says that the panel stays.
            Wrote::Compacted => {
                if !in_turn {
                    self.forget();
                }
                return;
            }
            _ => {}
        }
        // A turn that no message started (a line run with `!`), or whose message was missed.
        let own = turn.is_some();
        if own && turn != self.turn {
            self.turn = turn;
            self.left = Left::Unseen;
        }
        let left = std::mem::take(&mut self.left);
        self.left = match (wrote, left) {
            (_, left @ (Left::Unseen | Left::Over)) => left,
            // The turn goes on, so its end wasn't cut short.
            (_, Left::Closed { .. }) if own => Left::Over,
            (Wrote::File, _) => Left::Over,
            (Wrote::Plan, _) => Left::Plan { since_ms: None },
            (Wrote::Unknown, _) => Left::Nothing,
            (_, left) => left,
        };
    }

    /// The harness reported something. `idle`: that it is idle, itself and right after it worked. As the first report after an
    /// Esc, and soon after it, that says that the Esc cut the turn's end short and left the panel open.
    fn reported(&mut self, idle: bool) {
        if let Left::Closed { since_ms, at } = self.left {
            let open = idle && at.elapsed() <= CUT_COMES_LATE;
            self.left = if open { Left::Plan { since_ms } } else { Left::Over };
        }
    }

    /// Nothing is known of a turn any more. The row goes on showing the wait until `Entry::show_status`.
    pub(super) fn forget(&mut self) {
        self.turn = None;
        self.left = Left::Unseen;
    }

    /// Session `session` of `agent` started in the tab, or got a message there. Where it isn't the one whose turn this is,
    /// that one is gone, perhaps without a word, or nothing says that it is not.
    pub(super) fn session_speaks(&mut self, agent: &str, session: Option<&str>) {
        if agent != HARNESS || !self.turn.as_ref().is_some_and(|turn| turn.is_of(session)) {
            self.forget();
        }
    }

    /// Whether the row shows the wait.
    pub(super) fn shows(&self) -> bool {
        self.behind.is_some()
    }

    /// When the wait began that the row showed for the end it says now as Done, `live`. None for every other turn's Done.
    pub(super) fn waited_as(&self, live: &LiveStatus) -> Option<u64> {
        let shown = self.shown.as_ref()?;
        (live.state == LiveState::Done && shown.done_ms == Some(live.since_ms)).then_some(shown.wait_ms)
    }

    /// When the wait began that an Esc closed, while the harness's next report may bring it back. None where the row never
    /// showed it.
    pub(super) fn may_be_back(&self) -> Option<u64> {
        match self.left {
            Left::Closed { since_ms, .. } => since_ms,
            _ => None,
        }
    }

    /// Puts what the row says without the wait on `live`, the row's.
    pub(super) fn take_off(&self, live: &mut LiveStatus) {
        if let Some(behind) = &self.behind {
            behind.put_on(live);
        }
    }

    /// Puts the wait on `live`, what the row says without it, where that is the end of the turn that left the plan: it is
    /// Done, or was cut short (`cut`). A failed turn says its error, and any other wait shows first.
    pub(super) fn put_on(&mut self, live: &mut LiveStatus, cut: bool) {
        self.behind = None;
        if waits(live) {
            return;
        }
        let done = live.state == LiveState::Done;
        if !(done || (cut && live.state == LiveState::Idle)) {
            // The turn goes on: its next end is told anew.
            if let Left::Plan { since_ms } = &mut self.left {
                *since_ms = None;
            }
            if let Some(shown) = &mut self.shown {
                shown.turn = None;
            }
            return;
        }
        let Left::Plan { since_ms } = &mut self.left else {
            // The late `Stop` of a turn whose plan was closed after an Esc.
            if let Some(shown) = &mut self.shown
                && done
                && shown.turn.is_some()
                && shown.turn == self.turn
            {
                shown.done_ms = Some(live.since_ms);
            }
            return;
        };
        let since_ms = *since_ms.get_or_insert(live.since_ms);
        self.shown = Some(Shown {
            turn: self.turn.clone(),
            wait_ms: since_ms,
            done_ms: done.then_some(live.since_ms),
        });
        self.behind = Some(Said::of(live));
        let says = Said {
            state: LiveState::NeedsPermission,
            phrase: PLAN_TO_START.to_string(),
            detail: None,
            since_ms,
            woken: false,
        };
        says.put_on(live);
    }
}

impl Entry {
    /// Notes what hook event `body` of `agent` says of the plan, before it is folded: the row shows it with what it folds
    /// to.
    pub(super) fn note_plan(&mut self, agent: Option<&str>, body: &Value) {
        if let Some((wrote, turn)) = agent.and_then(|agent| crate::agents::plan_panel(agent, body)) {
            let working = self.hooked.as_ref().is_some_and(|l| l.state == LiveState::Working);
            let in_turn = working && self.pending_done.is_none();
            self.joined.plan.hear(wrote, turn, in_turn);
        }
    }

    /// Esc was typed: it closes the panel, with no event, where that waits. In a turn it cuts that short, and the panel
    /// stays. After the `Stop` it may have done either while the harness still reports that it works (another `Stop` hook
    /// runs, or a command in its background), so the plan is closed then too, and the next report may bring it back
    /// (`plan_reported`). Behind another wait it is that one's answer. True when the row changed.
    pub(super) fn plan_dismissed(&mut self) -> bool {
        // The `Stop` came, and the row doesn't say so yet.
        let ends = self.pending_done.is_some() && !self.info.live.as_ref().is_some_and(waits);
        let waits = self.joined.plan.shows() || ends;
        let works = self.planner_says() == Some(ReportedState::Working);
        let left = &mut self.joined.plan.left;
        *left = match *left {
            Left::Plan { since_ms } if waits && works => Left::Closed {
                since_ms,
                at: Instant::now(),
            },
            Left::Plan { .. } if waits => Left::Over,
            // A second one: whatever the first did, this one found the panel waiting.
            Left::Closed { .. } => Left::Over,
            _ => return false,
        };
        self.show_status()
    }

    /// What the harness with the panel last reported of itself. Asked by its own name: the shell panel's shell names none.
    pub(super) fn planner_says(&self) -> Option<ReportedState> {
        self.reports.root(Some(HARNESS)).map(|(_, state)| state)
    }

    /// A report came. `before`: what `planner_says` said until then. One of a subagent leaves that as it was.
    pub(super) fn plan_reported(&mut self, before: Option<ReportedState>) {
        let idle = before == Some(ReportedState::Working) && self.planner_says() == Some(ReportedState::Idle);
        self.joined.plan.reported(idle);
    }
}

/// The recorded turns and what ends the wait by an event or a key are in `tests/joined_status.rs`; here is what a tab goes
/// through besides.
#[cfg(test)]
mod tests {
    use super::super::*;
    use super::*;
    use crate::agents::claude::status::fold_event;
    use crate::pty::{Mark, StatusReport};

    fn away() -> UiView {
        UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        }
    }

    fn relaunch(agent: Option<&str>) -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: "wsl".into(),
            agent: agent.map(String::from),
            cwd: "/work".into(),
            mode: None,
            name: "WSL".into(),
            preset: None,
        }
    }

    fn by(session: &str) -> Reporter<'_> {
        Reporter {
            agent: Some("claude"),
            session: Some(session),
            ..Reporter::from("a")
        }
    }

    /// The recorded event `text` of `session`, as the hook route takes it in.
    fn hook(reg: &Registry, session: &str, text: &str) {
        let body: Value = serde_json::from_str(&text.replace("00000000-0000-4000-8000-000000000001", session)).unwrap();
        let message = body["hook_event_name"] == "UserPromptSubmit";
        if message || body["hook_event_name"] == "Stop" {
            let turn = HarnessReport::Turn {
                agent: "claude",
                session_id: Some(session),
                dir: None,
                starts: message,
            };
            reg.report_harness(by(session), turn);
        }
        reg.question_followed(by(session), &body);
        let at = super::super::program_status::now_ms();
        reg.update_live_event(by(session), &body, message, |prev| fold_event(prev, &body, at));
    }

    macro_rules! recorded {
        ($name:literal) => {
            include_str!(concat!("../../tests/fixtures/claude/2.1.358/", $name, ".json"))
        };
    }

    const MESSAGE: &str = recorded!("UserPromptSubmit-panel");
    const PLAN: &str = recorded!("PostToolUse-panel");
    const STOP: &str = recorded!("Stop-panel");

    fn leaves_a_plan(reg: &Registry, session: &str) {
        for event in [MESSAGE, PLAN, STOP] {
            hook(reg, session, event);
        }
    }

    fn phrase(reg: &Registry) -> Option<String> {
        reg.row("a").unwrap().live.map(|live| live.phrase)
    }

    fn waits_for_a_start(reg: &Registry) -> bool {
        phrase(reg).as_deref() == Some(PLAN_TO_START)
    }

    /// A tab launched as Claude Code whose turn left a plan.
    fn launched() -> Registry {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch(Some("claude")));
        reg.process_started("a", generation);
        leaves_a_plan(&reg, "s1");
        assert!(waits_for_a_start(&reg));
        reg
    }

    #[test]
    fn a_plan_to_start_goes_with_the_process_the_harness_and_its_status() {
        let generation = |reg: &Registry| reg.generation("a").unwrap();
        let off = |reg: &Registry| reg.live_status_off(&["claude".into()]);
        type Ends = (&'static str, Box<dyn Fn(&Registry)>);
        let ends: [Ends; 6] = [
            (
                "a Restart",
                Box::new(|reg| {
                    let (_, new) = reg.begin_restart("a", None).unwrap();
                    reg.process_started("a", new);
                }),
            ),
            (
                "the harness's exit",
                Box::new(move |reg| reg.set_harness_exited("a", generation(reg))),
            ),
            (
                "the process's exit",
                Box::new(move |reg| reg.mark_exited("a", generation(reg), 0)),
            ),
            ("live status switched off", Box::new(off)),
            (
                "live status off, as the next event says it",
                Box::new(|reg| reg.set_status_off(by("s1"), "off".into())),
            ),
            (
                "an event that can't be read",
                Box::new(|reg| {
                    reg.set_unreadable(by("s1"), "newer");
                }),
            ),
        ];
        for (why, end) in ends {
            let reg = launched();
            end(&reg);
            assert!(!waits_for_a_start(&reg), "{why}");
            // The late word of the turn that is gone doesn't bring it back.
            hook(&reg, "s1", STOP);
            assert!(!waits_for_a_start(&reg), "{why}");
        }
    }

    /// Claude Code typed in a shell that marks its prompt, and gone from it without a word.
    #[test]
    fn a_plan_to_start_goes_at_the_shells_prompt() {
        for prompt in [Mark::Finished(None), Mark::PromptStart] {
            for moved in [None, Some(false), Some(true)] {
                let why = format!("{prompt:?}, a moved Sidebar Shell's prompt after the move: {moved:?}");
                let reg = Registry::new();
                let moves = || reg.adopt("a", relaunch(None), "/work".into(), 7, || None);
                match moved {
                    None => {
                        let generation = reg.reserve("a", relaunch(None));
                        reg.process_started("a", generation);
                    }
                    Some(_) => reg.open_panel("a", relaunch(None), "/work".into(), 7, || None),
                }
                reg.mark("a", Mark::Executed, &away());
                reg.mark_hook_agent("a", "claude", Some("s1"));
                leaves_a_plan(&reg, "s1");
                if moved == Some(true) {
                    moves();
                }
                if moved != Some(false) {
                    assert!(waits_for_a_start(&reg), "{why}");
                }
                reg.mark("a", prompt.clone(), &away());
                if moved == Some(false) {
                    moves();
                }
                assert!(!waits_for_a_start(&reg), "{why}");
            }
        }
    }

    /// The Sidebar Shell has no row, so its plan is no wait there and its turn counts as every finished one. As a tab it
    /// has the wait, since its own time; what ended it before the move leaves none.
    #[test]
    fn a_plan_of_the_sidebar_shell_goes_with_it_to_its_tab() {
        for (before, waits) in [
            ("nothing", true),
            ("Esc", false),
            ("a message", false),
            ("another session", false),
        ] {
            let reg = Registry::new();
            reg.open_panel("a", relaunch(None), "/work".into(), 7, || None);
            leaves_a_plan(&reg, "s1");
            let panel = || reg.subscribe().borrow().shell_panel.clone().unwrap();
            assert_eq!(panel().turns.finished - panel().turns.seen, 1, "{before}");
            match before {
                "a message" => hook(&reg, "s1", MESSAGE),
                "another session" => hook(&reg, "s2", MESSAGE),
                key => {
                    reg.note_typed("a", if key == "Esc" { Typed::Esc } else { Typed::Text });
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            let moved_ms = super::super::program_status::now_ms();
            reg.adopt("a", relaunch(None), "/work".into(), 7, || None);
            assert_eq!(waits_for_a_start(&reg), waits, "{before}");
            assert!(!reg.awaits_answer("a"), "{before}");
            if waits {
                assert!(reg.row("a").unwrap().live.unwrap().since_ms < moved_ms);
                assert_eq!(reg.row("a").unwrap().turns.finished, 1, "counted once");
                reg.note_typed("a", Typed::Esc);
                assert_eq!(phrase(&reg).as_deref(), Some("Done"));
                assert_eq!(reg.row("a").unwrap().turns.finished, 1, "counted once");
            }
        }
    }

    /// A turn that began before the move goes on after it.
    #[test]
    fn a_turn_that_moves_with_the_sidebar_shell_leaves_its_plan_in_the_tab() {
        for (wrote, waits) in [(PLAN, true), (recorded!("PostToolUse-panel-file"), false)] {
            let reg = Registry::new();
            reg.open_panel("a", relaunch(None), "/work".into(), 7, || None);
            hook(&reg, "s1", MESSAGE);
            hook(&reg, "s1", wrote);
            reg.adopt("a", relaunch(None), "/work".into(), 7, || None);
            reg.mark_hook_agent("a", "claude", Some("s1"));
            hook(&reg, "s1", PLAN);
            hook(&reg, "s1", STOP);
            assert_eq!(waits_for_a_start(&reg), waits);
        }
    }

    /// StackADE types into the tab as after any finished turn, and what it types is no message: the wait stands.
    #[test]
    fn stackade_types_beside_a_plan_to_start_as_after_a_done() {
        let reg = launched();
        assert!(!reg.awaits_answer("a"));
        assert_eq!(reg.type_unless_asking("a", || "typed"), Some("typed"));
        assert!(waits_for_a_start(&reg));
        for typed in [Typed::Text, Typed::Digit, Typed::Step, Typed::Answer] {
            reg.note_typed("a", typed);
            assert!(waits_for_a_start(&reg), "{typed:?}");
        }
    }

    /// Claude Code's own report in the tab's process `generation`.
    fn says(reg: &Registry, generation: u64, state: ReportedState) {
        let report = StatusReport {
            state,
            kind: None,
            id: None,
            app: Some("claude-code".into()),
        };
        reg.status_reported("a", generation, report);
    }

    /// What Claude Code reports once the turn is over, its `done` among it, is no word of the plan.
    #[test]
    fn a_report_after_the_turn_changes_no_plan() {
        let reg = launched();
        let before = reg.row("a").unwrap().live;
        for state in [ReportedState::Done, ReportedState::Idle, ReportedState::Clear] {
            says(&reg, reg.generation("a").unwrap(), state);
            assert_eq!(reg.row("a").unwrap().live, before, "{state:?}");
        }
    }

    /// The `idle` that says that an Esc left the panel open comes soon after it, and with nothing between that made the
    /// harness's reports say nothing.
    #[test]
    fn an_idle_long_after_the_esc_brings_no_plan_back() {
        type Between = Box<dyn Fn(&Registry, u64)>;
        let later = |secs| -> Between {
            Box::new(move |reg, _| {
                let mut state = reg.state.lock().unwrap();
                let Left::Closed { at, .. } = &mut state.open[0].joined.plan.left else {
                    panic!("no plan that may be back");
                };
                *at -= Duration::from_secs(secs);
            })
        };
        let off_and_on = |reg: &Registry, _| {
            reg.live_status_off(&["claude".into()]);
            reg.live_status_off(&[]);
        };
        for (why, between, back) in [
            ("2 s", later(2), true),
            ("4 s", later(4), false),
            ("a full reset", Box::new(|reg, now| reg.status_reset("a", now)), false),
            ("live status off and on again", Box::new(off_and_on), false),
        ] {
            let reg = launched();
            let generation = reg.generation("a").unwrap();
            let plan = reg.row("a").unwrap().live;
            says(&reg, generation, ReportedState::Working);
            reg.note_typed("a", Typed::Esc);
            assert_eq!(phrase(&reg).as_deref(), Some("Done"), "{why}");
            between(&reg, generation);
            says(&reg, generation, ReportedState::Idle);
            assert_eq!(waits_for_a_start(&reg), back, "{why}");
            assert_eq!(reg.row("a").unwrap().live == plan, back, "{why}: since its first time");
        }
    }

    /// The Sidebar Shell's row names no harness, and an Esc there does the same.
    #[test]
    fn an_esc_in_the_sidebar_shell_leaves_the_plan_by_the_next_report() {
        for (next, back) in [(ReportedState::Idle, true), (ReportedState::Done, false)] {
            let reg = Registry::new();
            reg.open_panel("a", relaunch(None), "/work".into(), 7, || None);
            says(&reg, 7, ReportedState::Working);
            leaves_a_plan(&reg, "s1");
            reg.note_typed("a", Typed::Esc);
            says(&reg, 7, next);
            reg.adopt("a", relaunch(None), "/work".into(), 7, || None);
            assert_eq!(waits_for_a_start(&reg), back, "{next:?}");
        }
    }
}
