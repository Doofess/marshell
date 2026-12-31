//! What the harness in a tab reports in its output (OSC 7501, `pty::status`), and the wait it raises (#791, #795). It
//! reaches StackADE where no hook does: before the person trusts the folder, and with no hooks set up.
//!
//! Any program and any printed file can write these bytes, so whose report counts is the whole defence:
//!
//! - It comes from the process the tab runs now: a report of one a Restart replaced is none, and what was reported before
//!   the harness that the watcher reads in front started goes (`Registry::reports_before`), and so does what came before a
//!   hook named the harness or said that it started (`Entry::reported_before_a_hook`).
//! - It is of a supported harness, by the exact name that one gives itself (`agents::of_status_app`), and counts only while
//!   the row names that harness (`Entry::reporting_harness`). Until the row names one it is kept, and shows nothing.
//! - In a tab with an `ssh` in front, and at the shell's prompt, nobody's is taken.
//! - The shell's prompt, the harness's exit, a Restart and a full reset drop them all.
//!
//! A tab with a live status from hooks takes nothing from here yet: #796 joins the two. Each record has what that needs, its
//! id, its times and its place in one order (`Reports::next`), from which a hook can take its own.

use super::{Entry, Registry};
use crate::pty::{BlockedKind, ReportedState, StatusReport};
use stackade_protocol::api::{AskedFor, Attention, CommandState, SessionState};
use std::time::{Duration, Instant};

/// The records a tab keeps, as the protocol says. Past it the least recently updated goes, one that waits last: a wait's
/// end is the harness's to say.
const MAX_RECORDS: usize = 256;

/// A harness that rings as it asks does both at once, in either order: a bell this near a wait's start is of it.
const RINGS_WITH_IT: Duration = Duration::from_secs(3);

/// The records the tab's process reported.
#[derive(Debug, Default)]
pub(super) struct Reports {
    records: Vec<Record>,
    /// The place of the last report in the order they came.
    last: u64,
    /// The process whose start the records were judged by, and when it can report first (`Registry::reports_before`).
    judged_by: Option<(u32, Instant)>,
    /// A wait was reported after that process ended, before the watcher looked again: none shows until its next reading
    /// says whose they are.
    ended: bool,
    /// The harnesses whose waits don't show, since their live status is switched off: `State::status_off`, as of the last
    /// report and each change of it.
    pub(super) off: Vec<String>,
}

/// The last report of one record of one harness.
#[derive(Debug)]
struct Record {
    /// The harness's id, which it gave as its app, or a record above this one did.
    harness: &'static str,
    /// None: the harness's root record.
    id: Option<String>,
    state: ReportedState,
    kind: Option<BlockedKind>,
    /// When the wait began, for a blocked record, else when it came, in ms since the Unix epoch.
    since_ms: u64,
    /// The report's place in the order in which that began.
    began: u64,
    /// The last report's place in the order, and when it came.
    order: u64,
    at: Instant,
}

impl Record {
    fn waits(&self) -> bool {
        self.state == ReportedState::Blocked
    }

    /// Whether this record is `id`'s or beneath it. Every record is beneath the root one.
    fn within(&self, id: Option<&str>) -> bool {
        let Some(id) = id else {
            return true;
        };
        self.id
            .as_deref()
            .and_then(|own| own.strip_prefix(id))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
}

/// The ids above `id`, the nearest first, the root record's (None) last.
fn above(id: Option<&str>) -> impl Iterator<Item = Option<&str>> {
    std::iter::successors(id.map(|id| id.rsplit_once('/').map(|(up, _)| up)), |up| {
        up.map(|id| id.rsplit_once('/').map(|(up, _)| up))
    })
}

impl Reports {
    /// The next place in the order.
    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// The harness a report that names no app is of, among those that reported: its own record's, or the nearest one's
    /// above it. `named`, the row's harness, is the only one asked for once there is one.
    fn harness_of(&self, id: Option<&str>, named: Option<&str>) -> Option<&'static str> {
        std::iter::once(id).chain(above(id)).find_map(|id| {
            self.records
                .iter()
                .filter(|r| r.id.as_deref() == id && named.is_none_or(|named| r.harness == named))
                .max_by_key(|r| r.order)
                .map(|r| r.harness)
        })
    }

    /// Folds `report`. `named`: the harness the row names.
    fn take(&mut self, report: StatusReport, named: Option<&str>, now_ms: u64) {
        let StatusReport { state, kind, id, app } = report;
        let id = id.as_deref();
        let by_name = app.is_some();
        // Another app's says nothing of a harness's records, also where the ids are the same.
        let harness = match app {
            Some(app) => match crate::agents::of_status_app(&app) {
                Some(harness) => Some(harness),
                None => return,
            },
            None => self.harness_of(id, named),
        };
        if state == ReportedState::Clear {
            // One without an app, as Claude Code and Codex CLI send, is of whoever reported: a harness that asked before
            // the row named it must still be able to end that.
            self.records
                .retain(|r| (by_name && Some(r.harness) != harness) || !r.within(id));
            return;
        }
        let Some(harness) = harness else {
            return;
        };
        let order = self.next();
        let before = self
            .records
            .iter()
            .position(|r| r.harness == harness && r.id.as_deref() == id)
            .map(|at| self.records.swap_remove(at));
        // The same wait, reported again: it keeps its time, and so is told once.
        let same = before.filter(|r| r.waits() && state == ReportedState::Blocked && r.kind == kind);
        if self.records.len() == MAX_RECORDS {
            let oldest = (0..self.records.len())
                .min_by_key(|at| (self.records[*at].waits(), self.records[*at].order))
                .expect("a record");
            self.records.swap_remove(oldest);
        }
        self.records.push(Record {
            harness,
            id: id.map(String::from),
            state,
            kind,
            since_ms: same.as_ref().map_or(now_ms, |r| r.since_ms),
            began: same.as_ref().map_or(order, |r| r.began),
            order,
            at: Instant::now(),
        });
    }
}

/// What the row and the banner say of a wait, and the kind it is.
fn words(kind: Option<BlockedKind>) -> (&'static str, AskedFor) {
    match kind {
        Some(BlockedKind::Permission) => ("Needs Permission", AskedFor::Permission),
        Some(BlockedKind::Question) => ("Has a Question", AskedFor::Question),
        Some(BlockedKind::Auth) => ("Needs Sign-In", AskedFor::SignIn),
        None => ("Waiting for You in the Terminal", AskedFor::Unsaid),
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Entry {
    /// Whether a report that comes now may be of a harness in front: not with an `ssh` there, whose reports are another
    /// machine's, and not at the shell's prompt, once this process has sent an Executed mark, so its prompt can be
    /// trusted (`hook_behind`).
    fn takes_program_status(&self) -> bool {
        let at_prompt =
            !self.launched_running() && self.executed_seen && matches!(self.info.command, CommandState::Prompt { .. });
        // The harness was read in front so soon after its start that this is still what was printed before it.
        let too_soon = self.reports.judged_by.is_some_and(|(_, since)| Instant::now() < since);
        self.info.state == SessionState::Running && self.info.ssh.is_none() && !at_prompt && !too_soon
    }

    /// The process the watcher last read as the harness in front (`Reports::judged_by`). None while the harness the tab was
    /// launched as is the one in front, whose process the watcher doesn't tell.
    fn judged_in_front(&self) -> Option<u32> {
        let (pid, _) = self.reports.judged_by?;
        (!self.launched_running() || self.displaced_by.is_some()).then_some(pid)
    }

    /// Where the wait that counts is: the oldest of the row's harness, and none while hooks give the row a live status.
    fn reported_wait_at(&self) -> Option<usize> {
        if self.info.state != SessionState::Running || self.info.live.is_some() || self.info.ssh.is_some() {
            return None;
        }
        if self.reports.ended && self.judged_in_front().is_some() {
            return None;
        }
        let harness = self.reporting_harness()?;
        let records = self.reports.records.iter().enumerate();
        records
            .filter(|(_, r)| r.waits() && r.harness == harness)
            .min_by_key(|(_, r)| r.began)
            .map(|(at, _)| at)
    }

    /// Whether the harness in front reports that it waits for the person. Only its own next report, or what drops them all,
    /// ends that: no key the person types and no look at the tab does. Also with its live status switched off: the question
    /// is there, and what StackADE typed would answer it.
    pub(super) fn reports_a_wait(&self) -> bool {
        self.reported_wait_at().is_some()
    }

    /// Puts the reported wait on the row, or takes it off: the one writer of an attention with `asked_for`. None shows for a
    /// harness whose live status is switched off, whose row says what its output does alone. Call it after each change to
    /// the records, the row's harness, its `ssh`, its live status or that switch. True when the row changed.
    pub(super) fn show_reported(&mut self) -> bool {
        let switched_off = |at: &usize| {
            self.reports
                .off
                .iter()
                .any(|off| off == self.reports.records[*at].harness)
        };
        let Some(at) = self.reported_wait_at().filter(|at| !switched_off(at)) else {
            return self.info.attention.take_if(|a| a.asked_for.is_some()).is_some();
        };
        let wait = &mut self.reports.records[at];
        if let Some(bell) = self.info.attention.as_ref().filter(|a| a.asked_for.is_none())
            && wait.since_ms.abs_diff(bell.since_ms) <= RINGS_WITH_IT.as_millis() as u64
        {
            // The time is what makes the two one notification (`notify::engine`).
            wait.since_ms = bell.since_ms;
        }
        let (message, asked_for) = words(wait.kind);
        let next = Attention {
            message: Some(message.to_string()),
            since_ms: wait.since_ms,
            limited: false,
            asked_for: Some(asked_for),
        };
        if self.info.attention.as_ref() == Some(&next) {
            return false;
        }
        self.agent_prompt = false;
        self.info.attention = Some(next);
        true
    }

    /// Whatever reported is gone. True when the row changed.
    pub(super) fn drop_reports(&mut self) -> bool {
        self.reports.records.clear();
        self.reports.judged_by = None;
        self.reports.ended = false;
        self.show_reported()
    }

    /// A hook names the harness, or says that it started: whatever was reported before (a printed file, another harness)
    /// wasn't it. No recorded harness runs a hook while the question it starts with, a folder to trust, is open, so none of
    /// its own waits goes (`docs/research/2026-12-31-*-waits.md`); Antigravity's status line may run on its first screens,
    /// which stay hidden where it is set up (#796, #799). True when the row changed.
    pub(super) fn reported_before_a_hook(&mut self) -> bool {
        self.drop_reports()
    }

    /// The row's harness changed: the one that left takes its records with it, and only those of the one it names now were
    /// kept for it.
    pub(super) fn reporter_left(&mut self) {
        let harness = self.reporting_harness().map(String::from);
        self.reports.records.retain(|r| harness.as_deref() == Some(r.harness));
    }
}

impl Registry {
    /// A program in the tab's process `generation` reported its status (OSC 7501). Kept for the row's harness, or until the
    /// row names one, and shown while it counts (`Entry::show_reported`); the shell panel's shell keeps its for the row it
    /// may become. Broadcasts only on a change.
    pub fn status_reported(&self, tab_id: &str, generation: u64, report: StatusReport) {
        // Asked off the lock. `codex & type evil.txt`: the row names the harness until the watcher looks again.
        let ended = (report.state == ReportedState::Blocked)
            .then(|| self.judged_in_front(tab_id))
            .flatten()
            .filter(|pid| crate::pty::process_gone(*pid));
        self.change_reports(tab_id, generation, |entry| {
            if ended.is_some() && entry.judged_in_front() == ended {
                entry.reports.ended = true;
            }
            if entry.takes_program_status() {
                let named = entry.reporting_harness().map(String::from);
                entry.reports.take(report, named.as_deref(), now_ms());
            }
        });
    }

    /// The terminal of the tab's process `generation` was reset in full (RIS), which drops every record.
    pub fn status_reset(&self, tab_id: &str, generation: u64) {
        self.change_reports(tab_id, generation, |entry| {
            entry.reports.records.clear();
        });
    }

    /// The harness's process `pid`, which the watcher read in front in the tab's process `generation`, can have reported only
    /// from `since` on, so what came before (a printed file, another harness) wasn't it. Called before the row names that
    /// harness, at each reading, and judges once for each process: `since` is worked out from the PC's clock, and one set
    /// back later must not take a wait that stands.
    pub(crate) fn reports_before(&self, tab_id: &str, generation: u64, (pid, since): (u32, Instant)) {
        self.change_reports(tab_id, generation, |entry| {
            if entry.reports.judged_by.is_none_or(|(judged, _)| judged != pid) {
                entry.reports.judged_by = Some((pid, since));
                entry.reports.ended = false;
                entry.reports.records.retain(|r| r.at >= since);
            }
        });
    }

    /// `Entry::judged_in_front`, of the tab's row or the shell panel's shell.
    fn judged_in_front(&self, tab_id: &str) -> Option<u32> {
        self.state.lock().unwrap().reported_mut(tab_id)?.judged_in_front()
    }

    /// The harnesses whose live status is switched off in Settings (`Settings::status_off`), from now on: what they report
    /// shows nothing and tells nobody. Broadcasts only on a change.
    pub fn live_status_off(&self, harnesses: &[String]) {
        let mut state = self.state.lock().unwrap();
        state.status_off = harnesses.to_vec();
        let mut changed = false;
        for entry in &mut state.open {
            entry.reports.off = harnesses.to_vec();
            changed |= entry.show_reported();
        }
        // The shell panel's shell takes it with its next report, or once it is a row (`adopt`).
        if changed {
            self.tx.send_replace(state.snapshot());
        }
    }

    fn change_reports(&self, tab_id: &str, generation: u64, change: impl FnOnce(&mut Entry)) {
        let mut state = self.state.lock().unwrap();
        let on_list = state.open.iter().any(|e| e.info.tab_id == tab_id);
        let off = state.status_off.clone();
        let Some(entry) = state.reported_mut(tab_id).filter(|e| e.generation == generation) else {
            return;
        };
        entry.reports.off = off;
        change(entry);
        if entry.show_reported() && on_list {
            self.tx.send_replace(state.snapshot());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::MAX_RECORDS;
    use crate::pty::osc133::Osc133Scanner;
    use stackade_protocol::api::AskedFor;

    const TRUST: &str = "state=blocked:app=codex:kind=permission:id=startup/trust";
    const ASKS: &str = "state=blocked:app=codex:kind=permission";
    const SUPPORTED: [(&str, &str); 3] = [
        ("claude", "claude-code"),
        ("codex", "codex"),
        ("antigravity", "antigravity"),
    ];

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

    fn row(reg: &Registry) -> SessionInfo {
        reg.row("a").expect("the row")
    }

    /// The program in the tab's process `generation` prints the report.
    fn prints_in(reg: &Registry, generation: u64, body: &str) {
        for mark in Osc133Scanner::default().scan(format!("\x1b]7501;{body}\x1b\\").as_bytes()) {
            let Mark::Status(report) = mark else {
                panic!("{mark:?}");
            };
            reg.status_reported("a", generation, report);
        }
    }

    fn prints(reg: &Registry, body: &str) {
        prints_in(reg, reg.generation("a").unwrap(), body);
    }

    /// The words of the reported wait on the row.
    fn wait(reg: &Registry) -> Option<String> {
        row(reg)
            .attention
            .filter(|a| a.asked_for.is_some())
            .and_then(|a| a.message)
    }

    fn mark(reg: &Registry, mark: Mark) {
        let away = UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
        };
        reg.mark("a", mark, &away);
    }

    fn in_front(reg: &Registry, agent: Option<&str>) {
        let foreground = Foreground {
            program: agent.unwrap_or("vim").into(),
            command_line: None,
            agent: agent.map(Into::into),
        };
        reg.set_foreground("a", reg.generation("a").unwrap(), Some(foreground));
    }

    fn live(state: LiveState) -> LiveStatus {
        LiveStatus {
            state,
            ..crate::agents::common::blank(1)
        }
    }

    /// Nothing waits, and nothing was kept that could wait once the row names a harness.
    fn assert_dropped(reg: &Registry, why: &str) {
        assert_eq!(wait(reg), None, "{why}");
        assert!(reg.state.lock().unwrap().open[0].reports.records.is_empty(), "{why}");
    }

    #[test]
    fn each_kind_of_wait_has_its_words() {
        for (harness, app) in SUPPORTED {
            for (kind, words, asked_for) in [
                (":kind=permission", "Needs Permission", AskedFor::Permission),
                (":kind=question", "Has a Question", AskedFor::Question),
                (":kind=auth", "Needs Sign-In", AskedFor::SignIn),
                ("", "Waiting for You in the Terminal", AskedFor::Unsaid),
                (":kind=other", "Waiting for You in the Terminal", AskedFor::Unsaid),
            ] {
                let (reg, _) = tab(Some(harness));
                prints(&reg, &format!("state=blocked:app={app}{kind}"));
                let attention = row(&reg).attention.expect("a wait");
                assert_eq!(attention.message.as_deref(), Some(words), "{harness}");
                assert_eq!(attention.asked_for, Some(asked_for), "{harness}");
                assert!(!attention.limited);
            }
        }
    }

    /// Codex CLI's and Claude Code's `clear` names no app.
    #[test]
    fn a_wait_ends_with_any_other_state_of_its_record_or_its_clear() {
        for over in [
            "state=idle:app=codex:id=startup/trust",
            "state=working:app=codex:id=startup/trust",
            "state=done:app=codex:id=startup/trust",
            "state=error:id=startup/trust",
            "state=clear:id=startup/trust",
            "state=clear:id=startup",
            "state=clear",
            "state=clear:app=codex",
        ] {
            let (reg, _) = tab(Some("codex"));
            prints(&reg, TRUST);
            assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
            prints(&reg, over);
            assert_eq!(row(&reg).attention, None, "{over}");
        }
        for beside in [
            "state=working:app=codex",
            "state=clear:id=startup/hooks",
            "state=clear:id=start",
            "state=clear:app=antigravity",
            "state=clear:app=some-tool",
            "state=working:app=some-tool:id=startup/trust",
            "state=idle:app=claude-code:id=startup/trust",
        ] {
            let (reg, _) = tab(Some("codex"));
            prints(&reg, TRUST);
            prints(&reg, beside);
            assert!(wait(&reg).is_some(), "{beside}");
        }
    }

    #[test]
    fn the_same_wait_reported_again_keeps_its_time_and_another_kind_is_another() {
        let (reg, _) = tab(Some("antigravity"));
        prints(&reg, "state=blocked:app=antigravity:kind=question");
        let first = row(&reg).attention.unwrap();
        std::thread::sleep(Duration::from_millis(5));
        let mut rows = reg.subscribe();
        rows.mark_unchanged();
        prints(&reg, "state=blocked:app=antigravity:kind=question");
        assert_eq!(row(&reg).attention.as_ref(), Some(&first));
        assert!(!rows.has_changed().unwrap(), "nothing to tell");
        // Its trust question takes the colour question's place, on the same record.
        prints(&reg, "state=blocked:app=antigravity:kind=permission");
        let second = row(&reg).attention.unwrap();
        assert_eq!(second.message.as_deref(), Some("Needs Permission"));
        assert!(second.since_ms > first.since_ms);
    }

    #[test]
    fn the_oldest_of_two_waits_shows_and_then_the_other() {
        let (reg, _) = tab(Some("codex"));
        prints(&reg, TRUST);
        prints(&reg, "state=blocked:app=codex:kind=question:id=b");
        prints(&reg, TRUST);
        assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
        prints(&reg, "state=clear:id=startup/trust");
        assert_eq!(wait(&reg).as_deref(), Some("Has a Question"));
    }

    #[test]
    fn a_report_without_an_app_is_its_records_or_the_nearest_ones_above_it() {
        let (reg, _) = tab(Some("codex"));
        prints(&reg, "state=blocked:kind=question");
        assert_eq!(wait(&reg), None, "nobody's");
        prints(&reg, "state=working:app=codex:id=a");
        prints(&reg, "state=blocked:kind=question:id=b/c");
        assert_eq!(wait(&reg), None, "nobody above it");
        prints(&reg, "state=blocked:kind=question:id=a/b/c");
        assert_eq!(wait(&reg).as_deref(), Some("Has a Question"));
        prints(&reg, "state=working:id=a/b/c");
        assert_eq!(wait(&reg), None);
        prints(&reg, "state=idle:app=codex");
        prints(&reg, "state=blocked:kind=auth:id=z");
        assert_eq!(wait(&reg).as_deref(), Some("Needs Sign-In"), "beneath the root record");
    }

    #[test]
    fn only_the_harness_in_front_is_heard_by_its_own_name() {
        for (agent, app) in [
            (Some("codex"), "claude-code"),
            (Some("codex"), "Codex"),
            (Some("codex"), "codex-cli"),
            (Some("claude"), "claude"),
            (Some("antigravity"), "agy"),
            // A recognised harness, whatever name it takes.
            (Some("grok"), "grok"),
            (Some("grok"), "codex"),
            // A program in a shell tab.
            (None, "codex"),
            (None, "some-tool"),
        ] {
            let (reg, _) = tab(agent);
            prints(&reg, &format!("state=blocked:app={app}:kind=permission"));
            assert_eq!(row(&reg).attention, None, "{agent:?} {app}");
            assert!(!reg.awaits_answer("a"), "{agent:?} {app}");
        }
        let (reg, _) = tab(None);
        in_front(&reg, None);
        prints(&reg, ASKS);
        assert_eq!(row(&reg).attention, None, "vim in front");
    }

    /// Until the watcher names it, which knows when it started. A hook's name keeps none (`server::hook`'s tests).
    #[test]
    fn a_report_from_before_the_harness_is_named_is_kept_until_it_is() {
        for (harness, app) in SUPPORTED {
            let (reg, _) = tab(None);
            mark(&reg, Mark::Executed);
            prints(&reg, &format!("state=blocked:app={app}:kind=permission"));
            assert_eq!(row(&reg).attention, None, "{harness}");
            in_front(&reg, Some(harness));
            assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"), "{harness}");
        }
        // One that ended meanwhile doesn't come back, and another harness's stays hidden.
        let (reg, _) = tab(None);
        prints(&reg, TRUST);
        prints(&reg, "state=clear:id=startup/trust");
        in_front(&reg, Some("codex"));
        assert_eq!(wait(&reg), None);
        let (reg, _) = tab(None);
        prints(&reg, TRUST);
        in_front(&reg, Some("claude"));
        assert_eq!(wait(&reg), None);
    }

    /// Another harness typed after the launched one quit, in a shell that sends no end mark.
    #[test]
    fn a_harness_that_takes_the_launched_ones_place_is_heard_and_can_end_its_wait() {
        let (reg, generation) = tab(Some("claude"));
        prints(&reg, TRUST);
        assert_eq!(wait(&reg), None);
        reg.set_displacing_agent("a", generation, Some("codex".into()));
        assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
        let (reg, generation) = tab(Some("claude"));
        prints(&reg, TRUST);
        prints(&reg, "state=clear:id=startup/trust");
        reg.set_displacing_agent("a", generation, Some("codex".into()));
        assert_eq!(wait(&reg), None);
    }

    /// `type evil.txt & codex`, and a nested shell that prints it: what came before the harness started was not it.
    #[test]
    fn what_was_printed_before_the_harness_started_is_not_its_report() {
        let (reg, generation) = tab(None);
        mark(&reg, Mark::Executed);
        prints(&reg, TRUST);
        std::thread::sleep(Duration::from_millis(5));
        let started = Instant::now();
        prints(&reg, "state=blocked:app=codex:kind=question");
        reg.reports_before("a", generation, (7, started));
        in_front(&reg, Some("codex"));
        assert_eq!(wait(&reg).as_deref(), Some("Has a Question"));
        // One harness after the other in one line, with no reading in between.
        std::thread::sleep(Duration::from_millis(5));
        reg.reports_before("a", generation, (7, Instant::now()));
        assert!(wait(&reg).is_some(), "the same process, by a clock that was set back");
        reg.reports_before("a", generation, (8, Instant::now()));
        assert_dropped(&reg, "the first one's");
        // Read right after its start, while the console still passes on what was printed before.
        let since = Instant::now() + Duration::from_millis(100);
        reg.reports_before("a", generation, (std::process::id(), since));
        prints(&reg, ASKS);
        assert_dropped(&reg, "printed before, read after");
        std::thread::sleep(Duration::from_millis(110));
        // A reading of a process the tab no longer runs says nothing.
        prints(&reg, ASKS);
        reg.reports_before("a", generation + 1, (9, Instant::now()));
        assert!(wait(&reg).is_some());
    }

    /// `codex & type evil.txt`, and a harness started again before the watcher looked: the one it named has ended, so what
    /// is reported now shows nothing until its next reading says whose it is.
    #[cfg(windows)]
    #[test]
    fn what_comes_after_the_named_harness_ended_waits_for_the_next_reading() {
        const ENDED: u32 = u32::MAX - 1;
        let codex_ended = || {
            let (reg, generation) = tab(None);
            reg.reports_before("a", generation, (ENDED, Instant::now()));
            in_front(&reg, Some("codex"));
            prints(&reg, ASKS);
            assert_eq!(wait(&reg), None);
            assert!(!reg.awaits_answer("a"));
            (reg, generation)
        };
        let (reg, generation) = codex_ended();
        reg.set_foreground("a", generation, None);
        assert_dropped(&reg, "a printed file's");
        let (reg, generation) = codex_ended();
        std::thread::sleep(Duration::from_millis(5));
        let again = Instant::now();
        prints(&reg, "state=blocked:app=codex:kind=question:id=b");
        assert_eq!(wait(&reg), None);
        reg.reports_before("a", generation, (std::process::id(), again));
        in_front(&reg, Some("codex"));
        assert_eq!(wait(&reg).as_deref(), Some("Has a Question"), "the new one's own");
        prints(&reg, "state=clear");
        prints(&reg, ASKS);
        assert!(wait(&reg).is_some());

        // The harness the tab was launched as, in front again after another one, is not judged by that one's end.
        let (reg, generation) = tab(Some("claude"));
        reg.reports_before("a", generation, (ENDED, Instant::now()));
        reg.set_displacing_agent("a", generation, Some("codex".into()));
        prints(&reg, ASKS);
        assert_eq!(wait(&reg), None);
        reg.set_displacing_agent("a", generation, None);
        prints(&reg, "state=blocked:app=claude-code:kind=permission");
        assert!(wait(&reg).is_some());
    }

    #[test]
    fn a_process_the_tab_no_longer_runs_is_not_heard() {
        let (reg, old) = tab(Some("codex"));
        prints(&reg, TRUST);
        let (_, generation) = reg.begin_restart("a", None).unwrap();
        assert_dropped(&reg, "restarted");
        prints_in(&reg, old, TRUST);
        assert_dropped(&reg, "the old process");
        prints_in(&reg, generation, TRUST);
        assert!(wait(&reg).is_some());
        // Nor does it end the new one's.
        prints_in(&reg, old, "state=clear");
        reg.status_reset("a", old);
        assert!(wait(&reg).is_some());
        reg.process_started("a", generation);
        assert!(wait(&reg).is_some(), "reported before the start was noted");
    }

    #[test]
    fn a_report_at_the_shells_prompt_is_nobodys() {
        let (reg, _) = tab(None);
        mark(&reg, Mark::Executed);
        mark(&reg, Mark::Finished(Some(0)));
        prints(&reg, ASKS);
        assert_dropped(&reg, "at the prompt");
        mark(&reg, Mark::Executed);
        prints(&reg, ASKS);
        in_front(&reg, Some("codex"));
        assert!(wait(&reg).is_some());
    }

    #[test]
    fn what_reported_goes_with_the_prompt_the_exit_and_a_full_reset() {
        type Ends = fn(&Registry, u64);
        let ends: [(&str, Ends); 7] = [
            ("D", |reg, _| mark(reg, Mark::Finished(None))),
            ("A", |reg, _| mark(reg, Mark::PromptStart)),
            ("the end mark", |reg, generation| {
                reg.set_harness_exited("a", generation)
            }),
            ("the process's exit", |reg, generation| {
                reg.mark_exited("a", generation, 0)
            }),
            ("a reset", |reg, generation| reg.status_reset("a", generation)),
            ("a restart", |reg, _| {
                reg.begin_restart("a", None).unwrap();
            }),
            ("a resume", |reg, generation| {
                reg.mark_exited("a", generation, 0);
                reg.begin_resume("a").unwrap();
            }),
        ];
        for (why, end) in ends {
            for typed in [false, true] {
                let (reg, generation) = tab((!typed).then_some("codex"));
                if typed {
                    mark(&reg, Mark::Executed);
                    in_front(&reg, Some("codex"));
                }
                prints(&reg, TRUST);
                assert!(reg.awaits_answer("a"), "{why}");
                end(&reg, generation);
                assert_dropped(&reg, why);
                assert!(!reg.awaits_answer("a"), "{why}");
            }
        }
        // Kept for a harness the row never named.
        let (reg, generation) = tab(None);
        prints(&reg, TRUST);
        reg.status_reset("a", generation);
        assert_dropped(&reg, "a reset");
        prints(&reg, TRUST);
        mark(&reg, Mark::Executed);
        assert_dropped(&reg, "a command that starts");
    }

    /// In a shell that marks neither its prompt nor the harness's end, the watcher's reading alone tells that it left.
    #[test]
    fn what_reported_goes_with_the_harness_the_watcher_reads_no_more() {
        for next in [None, Some("vim"), Some("claude"), Some("grok")] {
            let (reg, generation) = tab(None);
            in_front(&reg, Some("codex"));
            prints(&reg, TRUST);
            match next {
                None => reg.set_foreground("a", generation, None),
                Some("vim") => in_front(&reg, None),
                agent => in_front(&reg, agent),
            }
            assert_dropped(&reg, "typed");
            in_front(&reg, Some("codex"));
            assert_eq!(wait(&reg), None, "{next:?}: a later one of the same name");
        }
        // One that took the launched one's place, and the launched one whose place was taken.
        let (reg, generation) = tab(Some("claude"));
        reg.set_displacing_agent("a", generation, Some("codex".into()));
        prints(&reg, TRUST);
        reg.set_displacing_agent("a", generation, None);
        assert_dropped(&reg, "it left");
        let (reg, generation) = tab(Some("codex"));
        prints(&reg, TRUST);
        reg.set_displacing_agent("a", generation, Some("claude".into()));
        assert_dropped(&reg, "its place was taken");
    }

    /// What a remote shell's program reports is another machine's, a harness of the same name included.
    #[test]
    fn an_ssh_tab_takes_nothing() {
        let (reg, generation) = tab(None);
        mark(&reg, Mark::Executed);
        prints(&reg, TRUST);
        let argv = ["ssh".to_string(), "me@box".to_string()];
        reg.ssh_seen("a", generation, 7, &argv, None, None);
        assert_dropped(&reg, "an ssh came");
        prints(&reg, ASKS);
        assert_dropped(&reg, "an ssh is in front");
    }

    /// #796 joins the hooks and the reports. Until then the hooks' status has the row, as today.
    #[test]
    fn a_tab_with_a_live_status_from_hooks_takes_nothing_from_reports() {
        let (reg, _) = tab(Some("codex"));
        prints(&reg, ASKS);
        reg.update_live("a", |_| Some(live(LiveState::Idle)));
        assert_eq!(row(&reg).attention, None);
        assert!(!reg.awaits_answer("a"));
        prints(&reg, TRUST);
        assert_eq!(row(&reg).attention, None);
        assert_eq!(row(&reg).live.unwrap().state, LiveState::Idle);
        let before = reg.snapshot();
        for body in ["state=working:app=codex", "state=done:app=codex", "state=clear"] {
            prints(&reg, body);
            assert_eq!(reg.snapshot().sessions, before.sessions, "{body}");
        }
    }

    /// The lead's ruling of 2026-12-31 (#795): the switch says "Rows use output activity only: Working or Idle". So with it
    /// off nothing shows and nothing is sent. The question is there all the same, so StackADE types nothing into it, as
    /// after a permission request with the switch off (`registry::question`).
    #[test]
    fn with_live_status_off_a_report_changes_nothing_on_the_row() {
        let (reg, _) = tab(Some("codex"));
        reg.live_status_off(&["codex".into()]);
        let mut rows = reg.subscribe();
        rows.mark_unchanged();
        prints(&reg, ASKS);
        assert_eq!(row(&reg).attention, None);
        assert!(!rows.has_changed().unwrap(), "nothing to send");
        assert!(reg.awaits_answer("a"));
        // A wait that stands shows once it is on again, and goes with the switch.
        reg.live_status_off(&["claude".into()]);
        assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
        assert!(rows.has_changed().unwrap());
        rows.mark_unchanged();
        reg.live_status_off(&["claude".into(), "codex".into()]);
        assert_eq!(row(&reg).attention, None);
        assert!(rows.has_changed().unwrap());
        prints(&reg, "state=clear");
        assert!(!reg.awaits_answer("a"));
        // A bell's attention is no report's, and stays as the switch leaves it today.
        mark(&reg, Mark::Bell);
        reg.live_status_off(&[]);
        reg.live_status_off(&["codex".into()]);
        assert!(row(&reg).attention.is_some());
    }

    #[test]
    fn neither_a_look_nor_a_key_nor_a_bell_ends_a_reported_wait() {
        let (reg, _) = tab(Some("codex"));
        prints(&reg, ASKS);
        let before = row(&reg).attention;
        let view = UiView {
            window_focused: true,
            visible_tabs: vec!["a".into()],
            main_tab: None,
        };
        reg.apply_view(&view);
        reg.clear_attention_seen(&view);
        for typed in [Typed::Answer, Typed::Esc, Typed::Digit, Typed::Step, Typed::Text] {
            reg.note_typed("a", typed);
        }
        mark(&reg, Mark::Bell);
        mark(&reg, Mark::Notify(Some("something".into())));
        assert_eq!(row(&reg).attention, before);
        assert!(reg.awaits_answer("a"));
        // The bell was of the wait, and goes with it.
        prints(&reg, "state=working:app=codex");
        assert_eq!(row(&reg).attention, None);
    }

    /// Codex CLI rings as it asks: the bell's time is kept, by which the notifier knows them for one.
    #[test]
    fn a_wait_takes_the_place_of_the_bell_that_rang_with_it() {
        let (reg, _) = tab(Some("codex"));
        mark(&reg, Mark::Bell);
        let bell = row(&reg).attention.expect("the bell");
        std::thread::sleep(Duration::from_millis(5));
        prints(&reg, ASKS);
        let asked = row(&reg).attention.expect("the wait");
        assert_eq!(asked.message.as_deref(), Some("Needs Permission"));
        assert_eq!(asked.since_ms, bell.since_ms);
        // One that rang long before says nothing of it.
        let (reg, _) = tab(Some("codex"));
        mark(&reg, Mark::Bell);
        let old = {
            let mut state = reg.state.lock().unwrap();
            let bell = state.open[0].info.attention.as_mut().unwrap();
            bell.since_ms -= 60_000;
            bell.since_ms
        };
        prints(&reg, ASKS);
        assert!(row(&reg).attention.unwrap().since_ms > old);
    }

    #[test]
    fn nothing_is_typed_while_a_reported_wait_stands_and_again_once_it_is_over() {
        let (reg, _) = tab(Some("claude"));
        assert_eq!(reg.unless_asking("a", || "typed"), Some("typed"));
        prints(&reg, "state=blocked:app=claude-code:kind=permission");
        assert!(reg.awaits_answer("a"));
        assert_eq!(reg.unless_asking("a", || "typed"), None);
        assert_eq!(reg.type_unless_asking("a", || "typed"), None);
        // An arrow, or the answer itself, before the harness says it is over.
        reg.note_typed("a", Typed::Answer);
        assert_eq!(reg.unless_asking("a", || "typed"), None);
        prints(&reg, "state=clear");
        assert_eq!(reg.unless_asking("a", || "typed"), Some("typed"));
    }

    /// The shell panel's shell is no row until its harness makes it one.
    #[test]
    fn a_wait_reported_in_the_shell_panel_shows_once_the_tab_is_on_the_list() {
        let reg = Registry::new();
        reg.open_panel("a", relaunch(None), String::new(), 5, || None);
        prints_in(&reg, 5, TRUST);
        reg.adopt("a", relaunch(None), String::new(), 5, || None);
        assert_eq!(wait(&reg), None);
        in_front(&reg, Some("codex"));
        assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
        // Its prompt drops them there too.
        for ends in [Mark::Executed, Mark::Finished(None), Mark::PromptStart] {
            let reg = Registry::new();
            reg.open_panel("a", relaunch(None), String::new(), 5, || None);
            prints_in(&reg, 5, TRUST);
            mark(&reg, ends.clone());
            let state = reg.state.lock().unwrap();
            assert!(state.panel.as_ref().unwrap().reports.records.is_empty(), "{ends:?}");
        }
    }

    /// An own agent whose program is `codex` speaks as Codex CLI, as its hooks do.
    #[test]
    fn a_launched_own_agent_is_heard_as_the_harness_its_program_is() {
        let (reg, generation) = tab(Some("my-codex"));
        prints(&reg, ASKS);
        assert_eq!(wait(&reg), None);
        reg.set_own_hooks("a", generation, Some("codex".into()));
        prints(&reg, ASKS);
        assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
    }

    #[test]
    fn a_flood_of_records_is_bounded_and_keeps_the_wait() {
        let (reg, _) = tab(Some("codex"));
        prints(&reg, TRUST);
        for n in 0..3 * MAX_RECORDS {
            prints(&reg, &format!("state=working:app=codex:id=r{n}"));
        }
        assert_eq!(wait(&reg).as_deref(), Some("Needs Permission"));
        let count = || reg.state.lock().unwrap().open[0].reports.records.len();
        assert_eq!(count(), MAX_RECORDS);
        for n in 0..3 * MAX_RECORDS {
            prints(&reg, &format!("state=blocked:app=codex:kind=question:id=b{n}"));
        }
        assert_eq!(count(), MAX_RECORDS);
        prints(&reg, "state=clear");
        assert_dropped(&reg, "cleared");
    }

    /// What #796 joins with the hooks: each record's id, and the order and the time it came in.
    #[test]
    fn a_record_says_whose_it_is_and_when_it_came() {
        let (reg, _) = tab(Some("codex"));
        prints(&reg, TRUST);
        prints(&reg, "state=working:app=codex");
        prints(&reg, TRUST);
        let state = reg.state.lock().unwrap();
        let mut records: Vec<_> = state.open[0].reports.records.iter().collect();
        records.sort_by_key(|r| r.order);
        let read: Vec<_> = records.iter().map(|r| (r.id.as_deref(), r.began, r.order)).collect();
        assert_eq!(read, [(None, 2, 2), (Some("startup/trust"), 1, 3)]);
        assert!(records[0].at <= records[1].at);
    }
}
