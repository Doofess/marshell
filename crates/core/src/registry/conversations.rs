//! Which conversations still run in a tab (#647): History refuses to resume one of them and offers "Go to terminal"
//! instead, and another tab's Resume and Restart refuse it (#662). The one answer of both the core (`Registry::runs_in`)
//! and the window (`SessionsSnapshot::conversations`), but for the shell panel's shell, which only the core counts: it is
//! no tab the window could go to. It is not `SessionInfo::running`, which says whether the tab takes the person's text.
//!
//! A conversation runs from its harness's report until StackADE learns that the harness left: the launch line's end
//! mark, the session's own end, the shell's next prompt, or the watcher reading the harness gone. Where StackADE can't
//! tell, it counts as running: a second harness on one conversation is worse than a Resume that waits.

use super::{Behind, Entry, HarnessReport, Registry, Reporter, Start, Started, State};
use crate::notify::copy::Who;
use crate::pty::Mark;
use stackade_protocol::api::{CommandState, LiveState, SessionState, TabConversation};

/// How many conversations a tab remembers. A loop that starts harnesses in the tab keeps no more than this.
pub(crate) const KEPT: usize = 32;

/// A conversation that ran in the tab, in this process or an earlier one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Held {
    agent: String,
    id: String,
    /// StackADE learned that its harness left, or never heard from it in this process.
    left: bool,
    /// Its harness's process left the front of the shell, or is gone: more than its session's end says (`/clear` ends a
    /// session, and its process goes on). A report that says it starts again takes it back (`registry::unreadable`).
    gone: bool,
    /// The tab's own Resume or Restart, or History's Resume, started its harness, and nothing said since that it is
    /// gone. It counts as running while it is the latest of its harness, also on a shell row whose harness nobody has
    /// named: one that hasn't shown up yet, or that the watcher can't see (WSL, an administrator shell). Set too for one
    /// that ran in front of the shell panel's shell as it became a tab (`conversations_carried`): the watcher hasn't
    /// read its harness there either.
    started: bool,
    /// Its harness reported its end in the shell panel's shell, and it hasn't started again since: no command there, nor in
    /// the tab that shell becomes, counts as running it by a guess. A tab's own reports keep that in
    /// `Entry::ended_session`. Here it is each conversation's, since nothing names the harness in front of the panel's
    /// shell: another one that starts there would let the guess take this one back.
    ended_in_panel: bool,
}

/// Where a conversation runs (`Registry::runs_in`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunsIn {
    /// The tab with this label, as the tray shows it.
    Tab(String),
    ShellPanel,
}

/// "This conversation is already running in {}."
impl std::fmt::Display for RunsIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Tab(label) => write!(f, "the tab \"{label}\""),
            Self::ShellPanel => f.write_str("the Sidebar Shell"),
        }
    }
}

/// What runs in front of the tab's shell, as far as its conversations go.
enum Front {
    /// Nothing, or no harness.
    Nothing,
    /// This harness.
    Harness(String),
    /// Something that may be any harness: an own agent whose program StackADE doesn't know, or a command whose program
    /// it can't see.
    Unknown,
}

fn supported(agent: &str) -> bool {
    crate::profiles::detect::agent_command(agent).is_some() && crate::agents::recognised::get(agent).is_none()
}

impl Entry {
    /// `agent`'s own report says its session `id` runs in the tab. `starts`: it says the session, or a turn of it,
    /// starts. Only such a report brings back one whose harness left: any other is that harness's late word.
    pub(super) fn conversation_reported(&mut self, agent: &str, id: Option<&str>, starts: bool) {
        let Some(id) = id else {
            return;
        };
        match self.conversations.iter().position(|c| c.agent == agent && c.id == id) {
            Some(_) if !starts => {}
            Some(at) => {
                let mut held = self.conversations.remove(at);
                held.left = false;
                held.gone = false;
                held.ended_in_panel = false;
                self.conversations.push(held);
            }
            None => self.keep_conversation(agent, id, false),
        }
    }

    /// The history recorded conversation `id` of `agent` for this tab. It becomes the latest of its harness, unless its
    /// harness is known to have left. One no report named in this process is known only as the tab's.
    fn conversation_recorded(&mut self, agent: &str, id: &str) {
        match self.conversations.iter().position(|c| c.agent == agent && c.id == id) {
            Some(at) if !self.conversations[at].left => {
                let held = self.conversations.remove(at);
                self.conversations.push(held);
            }
            Some(_) => {}
            None => self.keep_conversation(agent, id, true),
        }
    }

    /// The tab's Resume or Restart starts `agent` on conversation `id`. Call it once the last process's are left
    /// (`conversations_left`).
    pub(super) fn conversation_started(&mut self, agent: &str, id: &str) {
        self.conversations.retain(|c| c.agent != agent || c.id != id);
        self.keep_conversation(agent, id, true);
        if let Some(held) = self.conversations.last_mut().filter(|c| c.id == id) {
            held.started = true;
        }
    }

    /// This row is the shell panel's shell, whose entry was `panel`: its conversations go on here, and those that ran
    /// behind that shell still do. No hook named the harness on the row, so a first reading of nothing in front doesn't
    /// say that one which ran in front is gone; the prompt does (`started`), but never of one behind the shell.
    pub(super) fn conversations_carried(&mut self, panel: &mut Entry) {
        self.behind_sessions = std::mem::take(&mut panel.behind_sessions);
        let mut conversations = std::mem::take(&mut panel.conversations);
        for held in &mut conversations {
            held.started = !held.left && self.behind_of(&held.id).is_none();
        }
        self.conversations = conversations;
    }

    fn keep_conversation(&mut self, agent: &str, id: &str, left: bool) {
        // The id reaches the window: only one the history would record.
        if !supported(agent) || !crate::history::valid_session_id(id) {
            return;
        }
        if self.conversations.len() == KEPT {
            let oldest = self.conversations.iter().position(|c| c.left && !c.started);
            self.conversations.remove(oldest.unwrap_or(0));
        }
        self.conversations.push(Held {
            agent: agent.to_string(),
            id: id.to_string(),
            left,
            gone: false,
            started: false,
            ended_in_panel: false,
        });
    }

    /// `agent`'s session `id` ended (None: a report that names none, so each of `agent`'s).
    pub(super) fn conversation_ended(&mut self, agent: &str, id: Option<&str>) {
        for held in &mut self.conversations {
            if held.agent == agent && id.is_none_or(|id| held.id == id) {
                held.left = true;
                held.started = false;
            }
        }
    }

    /// `conversation_ended`, for the shell panel's shell, which keeps that it did (`Held::ended_in_panel`).
    fn conversation_ended_in_panel(&mut self, agent: &str, id: Option<&str>) {
        self.conversation_ended(agent, id);
        for held in &mut self.conversations {
            held.ended_in_panel |= held.agent == agent && id.is_none_or(|id| held.id == id);
        }
    }

    /// Whether the process that ran `agent`'s session `id` in this tab is known to be gone (`Held::gone`).
    pub(super) fn session_gone(&self, agent: &str, id: &str) -> bool {
        self.conversations
            .iter()
            .any(|c| c.agent == agent && c.id == id && c.gone)
    }

    /// Whether the process that ran `agent`'s latest session in this tab is known to be gone.
    pub(super) fn last_process_gone(&self, agent: &str) -> bool {
        self.conversations
            .iter()
            .rfind(|c| c.agent == agent)
            .is_some_and(|c| c.gone)
    }

    /// Whether a session of `agent` that reported in this tab, in front of its shell, runs on.
    pub(super) fn runs_session_of(&self, agent: &str) -> bool {
        self.conversations
            .iter()
            .any(|c| c.agent == agent && !c.left && self.behind_of(&c.id).is_none())
    }

    /// The process that ran them is gone, or the harness the tab was launched as returned to its shell.
    pub(super) fn conversations_left(&mut self) {
        self.leave(|_, _| true);
        // A new process of the tab may resume one that ended in the last (`claude --continue`), as with `ended_session`.
        for held in &mut self.conversations {
            held.ended_in_panel = false;
        }
    }

    /// The harness `agent` left the front of the shell. One started at the shell's prompt never was in front.
    pub(super) fn harness_left_front(&mut self, agent: &str) {
        self.leave(|entry, held| held.agent == agent && entry.behind_of(&held.id) != Some(Behind::Prompt));
    }

    /// The watcher read nothing in front of the shell. A session whose hooks were refused as behind it
    /// (`behind_sessions`) may run in the background, until its own end says otherwise. Nor is one the tab's own Resume
    /// started gone: its harness may not have shown up yet, or be one the watcher can't see.
    pub(super) fn nothing_read_in_front(&mut self) {
        self.leave(|entry, held| !held.started && entry.behind_of(&held.id).is_none());
    }

    /// The shell is at its prompt: nothing runs in front of it, but for what may run behind it (as above). One the tab's
    /// own Resume started ran in front, also where StackADE couldn't tell as it reported (`Behind::CantTell`): the shell
    /// had marked no command yet.
    pub(super) fn back_at_the_prompt(&mut self) {
        self.leave(|entry, held| match entry.behind_of(&held.id) {
            None => true,
            Some(Behind::CantTell) => held.started,
            Some(Behind::Prompt) => false,
        });
        for held in &mut self.conversations {
            held.started = false;
        }
    }

    /// Another harness than `agent` is gone from the front: `agent` took its place.
    pub(super) fn displaced_by_harness(&mut self, agent: &str) {
        self.leave(|_, held| held.agent != agent);
    }

    /// The process of each conversation `left` names is gone from the front.
    fn leave(&mut self, left: impl Fn(&Entry, &Held) -> bool) {
        let mut conversations = std::mem::take(&mut self.conversations);
        for held in &mut conversations {
            if left(self, held) {
                held.left = true;
                held.gone = true;
                held.started = false;
            }
        }
        self.conversations = conversations;
        self.note_marked_gone();
    }

    fn front(&self) -> Front {
        // Its session ended: what is left of it is on its way out, though the row still names it.
        if self
            .info
            .live
            .as_ref()
            .is_some_and(|live| live.state == LiveState::Ended)
        {
            return Front::Nothing;
        }
        let harness = self
            .own_in_front()
            .map(|own| own.harness.clone())
            .or_else(|| self.running_harness());
        match harness {
            Some(harness) if supported(&harness) || crate::agents::recognised::get(&harness).is_some() => {
                Front::Harness(harness)
            }
            Some(_) => Front::Unknown,
            None if self.unseen_command() => Front::Unknown,
            None => Front::Nothing,
        }
    }

    /// The shell runs a command and StackADE sees no program of it: not read yet, not readable, or a Linux one inside
    /// `wsl`. A harness in it that reports nothing is one StackADE can't see.
    fn unseen_command(&self) -> bool {
        self.info.command == CommandState::Running
            && match &self.started {
                Started::Unread | Started::Nothing => true,
                Started::Program(program) => crate::profiles::detect::program_name(program).starts_with("wsl"),
            }
    }

    /// The conversations that run in the tab now, as far as StackADE can tell. Beside those reported and not known to
    /// have left, the latest one of the harness in front, or of one the tab's own Resume started: a harness that reports
    /// nothing may have resumed it.
    fn running_conversations(&self) -> Vec<TabConversation> {
        if self.info.state != SessionState::Running {
            return Vec::new();
        }
        let front = self.front();
        let may_run = |at: usize, held: &Held| {
            let in_front = match &front {
                Front::Nothing => false,
                Front::Harness(harness) => held.agent == *harness,
                Front::Unknown => true,
            };
            (in_front || held.started)
                && self.ended_session.as_deref() != Some(held.id.as_str())
                && !held.ended_in_panel
                && !self.conversations[at + 1..]
                    .iter()
                    .any(|later| later.agent == held.agent)
        };
        self.conversations
            .iter()
            .enumerate()
            .filter(|(at, held)| !held.left || may_run(*at, held))
            .map(|(_, held)| TabConversation {
                agent: held.agent.clone(),
                session_id: held.id.clone(),
                tab_id: self.info.tab_id.clone(),
            })
            .collect()
    }
}

impl<'a> HarnessReport<'a> {
    /// The harness and the session (None: it names none) the report says run in the tab, and whether it says that the
    /// session, or a turn of it, starts. None for a session's end.
    pub(super) fn ran(&self) -> Option<(&'a str, Option<&'a str>, bool)> {
        match *self {
            HarnessReport::Started { agent, session_id, .. }
            | HarnessReport::UnannouncedTurn { agent, session_id, .. } => Some((agent, session_id, true)),
            HarnessReport::Turn {
                agent,
                session_id,
                starts,
                ..
            } => Some((agent, session_id, starts)),
            HarnessReport::Running { agent, session_id, .. } => Some((agent, session_id, false)),
            HarnessReport::Ended { .. } => None,
        }
    }
}

impl State {
    pub(super) fn conversations(&self) -> Vec<TabConversation> {
        self.open.iter().flat_map(Entry::running_conversations).collect()
    }

    /// The tab's Resume or Restart starts `conversation`, by its harness and id (None: one it can't name, or none).
    pub(super) fn conversation_started(&mut self, tab_id: &str, conversation: Option<(&str, &str)>) {
        let Some((agent, id)) = conversation else {
            return;
        };
        if let Some(entry) = self.open.iter_mut().find(|e| e.info.tab_id == tab_id) {
            entry.conversation_started(agent, id);
        }
        self.conversation_moved_to(tab_id, agent, id);
    }

    /// A harness in the shell panel's shell reported. The panel is no row, so nothing it runs is in `conversations`, but
    /// its entry keeps which ones run for the row it may become (`Registry::adopt`), and which of them run behind the
    /// shell. `watched`: the watcher could read what the shell runs, were it a tab.
    pub(super) fn panel_reported(&mut self, by: Reporter<'_>, report: HarnessReport<'_>, watched: bool) {
        let Some(panel) = self.panel_by_mut(by) else {
            return;
        };
        let resumes = matches!(
            report,
            HarnessReport::Started {
                start: Start::Resumed,
                ..
            } | HarnessReport::UnannouncedTurn { .. }
        );
        if let HarnessReport::Started {
            agent,
            session_id,
            start,
            ..
        } = report
            && panel.starts_afresh(agent, session_id, start, watched)
        {
            panel.unreadable_left();
        }
        match report.ran() {
            Some((agent, id, starts)) => {
                panel.command_end.harness_runs();
                if resumes {
                    // As in a tab no watcher reads: no reading of the panel comes to confirm it.
                    panel.resumes(agent, id, false);
                }
                // At a prompt only. In a command, and before the shell's first mark, it counts as in front: nothing the
                // panel's entry is told says otherwise, and the next prompt frees it.
                if matches!(panel.info.command, CommandState::Prompt { .. }) {
                    panel.note_behind(agent, id, watched);
                }
                panel.conversation_reported(agent, id, starts);
                if starts {
                    panel.another_session(agent, id);
                }
                if let Some(id) = id.filter(|_| starts) {
                    self.conversation_moved_to(by.tab_id, agent, id);
                }
            }
            None => {
                if let HarnessReport::Ended { agent, session_id } = report {
                    panel.conversation_ended_in_panel(agent, session_id);
                }
            }
        }
    }

    /// The shell panel's shell sent `mark`: back at its prompt, no harness runs in front of it. Whether it is there says
    /// which later reports come from behind it (`panel_reported`). Only for that: the row it becomes starts with no
    /// command state of its own.
    pub(super) fn panel_marked(&mut self, by: Reporter<'_>, mark: &Mark) {
        let Some(panel) = self.panel_by_mut(by) else {
            return;
        };
        // It has no row to say it in: only what runs is kept, for the tab the shell may become (`Registry::adopt`).
        panel.command_ends(mark);
        match mark {
            Mark::Executed => {
                panel.drop_reports();
                panel.executed_seen = true;
                panel.info.command = CommandState::Running;
            }
            Mark::Finished(_) | Mark::PromptStart => {
                panel.asked.asker_gone();
                panel.joined.plan.forget();
                panel.drop_reports();
                panel.back_at_the_prompt();
                panel.unreadable_left();
                panel.info.command = CommandState::Prompt {
                    last_exit: None,
                    number: None,
                };
            }
            _ => {}
        }
    }

    fn panel_by_mut(&mut self, by: Reporter<'_>) -> Option<&mut Entry> {
        self.panel.as_mut().filter(|p| p.info.tab_id == by.tab_id && by.sent(p))
    }

    /// A conversation is one tab's, the last that ran it, as the history keeps it: a tab its harness left forgets it,
    /// and so does the shell panel's shell, and one that only may run it (its harness never said so). One where it still
    /// runs, by its harness's report or since the tab's own Resume started it, keeps it: both tabs then run it.
    pub(super) fn conversation_moved_to(&mut self, tab_id: &str, agent: &str, id: &str) {
        let entries = self.open.iter_mut().chain(self.panel.iter_mut());
        for entry in entries.filter(|e| e.info.tab_id != tab_id) {
            let runs = entry
                .running_conversations()
                .iter()
                .any(|c| c.agent == agent && c.session_id == id);
            entry
                .conversations
                .retain(|c| c.agent != agent || c.id != id || (runs && (!c.left || c.started)));
        }
    }
}

impl Registry {
    /// Where conversation `id` of `agent` still runs, as far as StackADE can tell: a start of it would start a second
    /// harness on it. `but`: the tab that asks for its own Restart, whose own run of it is none that counts. The shell
    /// panel's shell counts by the rule a tab's does, though the window is told of none there (`State::conversations`):
    /// a harness in it usually makes it a tab within seconds, but one in WSL stays there (#662).
    pub(crate) fn runs_in(&self, agent: &str, id: &str, but: Option<&str>) -> Option<RunsIn> {
        let state = self.state.lock().unwrap();
        let runs = |entry: &&Entry| {
            let running = entry.running_conversations();
            running.iter().any(|c| c.agent == agent && c.session_id == id)
        };
        let others = state.open.iter().filter(|e| but != Some(e.info.tab_id.as_str()));
        if let Some(entry) = { others }.find(runs) {
            let rows: Vec<_> = state.open.iter().map(|e| e.info.clone()).collect();
            return Some(RunsIn::Tab(Who::among(&entry.info, &rows).label()));
        }
        state.panel.as_ref().filter(runs).map(|_| RunsIn::ShellPanel)
    }

    /// History's Resume started the open tab `tab_id` on conversation `id` of `agent`: it runs there, as one the tab's own
    /// Resume starts. Its process runs already, so its harness may have reported or left meanwhile, and that stands: one
    /// that is gone by now must not count as started, since no end of it is still to come.
    /// Broadcasts when the conversations that run changed.
    pub(crate) fn conversation_resumed(&self, tab_id: &str, agent: &str, id: &str) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return;
        };
        let known = entry.conversations.iter().any(|c| c.agent == agent && c.id == id);
        if !known && entry.info.state == SessionState::Running && entry.launched_running() {
            entry.conversation_started(agent, id);
        } else {
            entry.conversation_recorded(agent, id);
        }
        state.conversation_moved_to(tab_id, agent, id);
        self.tell_conversations(&state);
    }

    /// The history recorded conversation `id` of `agent` for the open tab `tab_id`, now or in an earlier run of the app.
    /// Broadcasts when the conversations that run changed.
    pub(crate) fn conversation_recorded(&self, tab_id: &str, agent: &str, id: &str) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.open.iter_mut().find(|e| e.info.tab_id == tab_id) else {
            return;
        };
        entry.conversation_recorded(agent, id);
        state.conversation_moved_to(tab_id, agent, id);
        self.tell_conversations(&state);
    }

    /// Broadcasts when the conversations that run are not the ones last told. For a change no row shows.
    pub(super) fn tell_conversations(&self, state: &State) {
        let told = self.tx.borrow().conversations == state.conversations();
        if !told {
            self.tx.send_replace(state.snapshot());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::RunsIn;

    const SUPPORTED: [&str; 3] = ["claude", "codex", "antigravity"];

    /// A registry with the open tab "a", launched as `agent`, and its process's generation.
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

    fn starts(reg: &Registry, agent: &str, id: &str) {
        reg.report_watched_harness(
            "a",
            HarnessReport::Started {
                agent,
                session_id: Some(id),
                dir: None,
                start: Start::Conversation,
            },
        );
    }

    /// A report that isn't a start: a status line, a tool call, or a turn's end.
    fn reports(reg: &Registry, agent: &str, id: &str) {
        reg.report_watched_harness(
            "a",
            HarnessReport::Running {
                agent,
                session_id: Some(id),
                dir: None,
            },
        );
    }

    fn ends(reg: &Registry, agent: &str, id: &str) {
        reg.report_watched_harness(
            "a",
            HarnessReport::Ended {
                agent,
                session_id: Some(id),
            },
        );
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

    /// The watcher reads `program` in front of the shell, and names the harness `agent` in it.
    fn reads(reg: &Registry, generation: u64, program: &str, agent: Option<&str>) {
        let foreground = Foreground {
            program: program.into(),
            command_line: None,
            agent: agent.map(Into::into),
        };
        reg.set_read_foreground("a", generation, Some(foreground), Started::Program(program.into()));
    }

    /// The conversations that run, as the window is told them: what the last broadcast says is what the registry says.
    fn running(reg: &Registry) -> Vec<String> {
        let now = reg.snapshot().conversations;
        assert_eq!(reg.subscribe().borrow().conversations, now, "not broadcast");
        for c in &now {
            assert!(reg.runs_in(&c.agent, &c.session_id, None).is_some(), "{c:?}");
        }
        now.into_iter()
            .map(|c| format!("{} {}", c.agent, c.session_id))
            .collect()
    }

    const NONE: [&str; 0] = [];

    #[test]
    fn a_launched_harnesss_conversation_runs_until_the_end_mark() {
        for agent in SUPPORTED {
            let (reg, generation) = tab(Some(agent));
            starts(&reg, agent, "s1");
            assert_eq!(running(&reg), [format!("{agent} s1")]);
            reg.set_harness_exited("a", generation);
            assert_eq!(running(&reg), NONE, "{agent}");
            // Its late word: a status line, a turn's end, its session's end.
            reports(&reg, agent, "s1");
            mark(&reg, Mark::PromptStart);
            reports(&reg, agent, "s1");
            assert_eq!(running(&reg), NONE, "{agent}");
            ends(&reg, agent, "s1");
            assert_eq!(running(&reg), NONE, "{agent}");
        }
    }

    /// One typed into a shell tab, by the shell's prompt after it and by the watcher reading it gone.
    #[test]
    fn a_harness_started_by_hand_runs_its_conversation_until_it_leaves_the_front() {
        for agent in SUPPORTED {
            for by_prompt in [true, false] {
                let (reg, generation) = tab(None);
                mark(&reg, Mark::Executed);
                starts(&reg, agent, "s1");
                assert_eq!(running(&reg), [format!("{agent} s1")]);
                reads(&reg, generation, agent, Some(agent));
                assert_eq!(running(&reg), [format!("{agent} s1")]);
                if by_prompt {
                    mark(&reg, Mark::Finished(Some(0)));
                } else {
                    reads(&reg, generation, "npm", None);
                }
                assert_eq!(running(&reg), NONE, "{agent}, by prompt: {by_prompt}");
            }
        }
    }

    /// In cmd, which marks no command, a hook comes before the watcher reads its harness, so the session counts as
    /// behind the shell until then. Once the watcher read the harness in front and gone, so is the conversation.
    #[test]
    fn in_a_shell_that_marks_no_command_the_watcher_says_when_it_left() {
        let (reg, generation) = tab(None);
        mark(&reg, Mark::PromptStart);
        starts(&reg, "codex", "s1");
        assert_eq!(running(&reg), ["codex s1"]);
        reads(&reg, generation, "codex", Some("codex"));
        assert_eq!(running(&reg), ["codex s1"]);
        reg.set_read_foreground("a", generation, None, Started::Nothing);
        assert_eq!(running(&reg), NONE);
    }

    /// The first harness left; in its shell the same harness, or another, starts a conversation of its own.
    #[test]
    fn only_the_new_harnesss_conversation_runs_in_a_tab_whose_first_one_left() {
        for (first, second) in [("claude", "claude"), ("claude", "codex"), ("codex", "antigravity")] {
            let (reg, generation) = tab(Some(first));
            starts(&reg, first, "s1");
            reg.set_harness_exited("a", generation);
            mark(&reg, Mark::Executed);
            starts(&reg, second, "s2");
            assert_eq!(running(&reg), [format!("{second} s2")], "before the watcher reads it");
            reads(&reg, generation, second, Some(second));
            assert_eq!(running(&reg), [format!("{second} s2")]);
        }
    }

    /// One resumed by hand in the shell its harness left: by its own start, and where it reports nothing (no hooks), by
    /// the watcher naming its harness. A harness StackADE knows is another one doesn't hold it.
    #[test]
    fn a_conversation_resumed_in_the_shell_its_harness_left_runs_again() {
        for agent in SUPPORTED {
            let (reg, generation) = tab(Some(agent));
            starts(&reg, agent, "s1");
            reg.set_harness_exited("a", generation);
            mark(&reg, Mark::Executed);
            // Not read yet: it may be one that reports nothing.
            assert_eq!(running(&reg), [format!("{agent} s1")]);
            reads(&reg, generation, "npm", None);
            assert_eq!(running(&reg), NONE, "{agent}");
            reads(&reg, generation, "grok", Some("grok"));
            assert_eq!(running(&reg), NONE, "{agent}");
            reads(&reg, generation, agent, Some(agent));
            assert_eq!(running(&reg), [format!("{agent} s1")]);
            mark(&reg, Mark::Finished(Some(0)));
            assert_eq!(running(&reg), NONE, "{agent}");
            mark(&reg, Mark::Executed);
            reads(&reg, generation, "npm", None);
            starts(&reg, agent, "s1");
            assert_eq!(running(&reg), [format!("{agent} s1")]);
        }
    }

    /// Inside `wsl` the watcher sees no Linux program, so a command there may be a harness that reports nothing.
    #[test]
    fn a_command_inside_wsl_may_run_the_tabs_conversation_until_the_prompt() {
        let (reg, generation) = tab(Some("claude"));
        starts(&reg, "claude", "s1");
        reg.set_harness_exited("a", generation);
        mark(&reg, Mark::Executed);
        reg.set_read_foreground("a", generation, None, Started::Program("wsl.exe".into()));
        assert_eq!(running(&reg), ["claude s1"]);
        mark(&reg, Mark::Finished(Some(0)));
        assert_eq!(running(&reg), NONE);
    }

    /// `claude -p … &` at the prompt changes nothing on the row, and runs until its own end.
    #[test]
    fn a_harness_started_in_the_background_runs_its_conversation_until_its_own_end() {
        let (reg, generation) = tab(None);
        mark(&reg, Mark::Executed);
        mark(&reg, Mark::Finished(Some(0)));
        let row = reg.row("a");
        starts(&reg, "claude", "s1");
        assert_eq!(reg.row("a"), row);
        assert_eq!(running(&reg), ["claude s1"]);
        mark(&reg, Mark::Executed);
        reads(&reg, generation, "npm", None);
        mark(&reg, Mark::Finished(Some(0)));
        assert_eq!(running(&reg), ["claude s1"]);
        ends(&reg, "claude", "s1");
        assert_eq!(running(&reg), NONE);
    }

    /// A harness run from inside another one (Claude Code's Bash tool running `codex exec`) hides neither.
    #[test]
    fn a_harness_run_inside_another_leaves_the_outer_ones_conversation_running() {
        let (reg, generation) = tab(Some("claude"));
        starts(&reg, "claude", "s1");
        starts(&reg, "codex", "s2");
        assert_eq!(running(&reg), ["claude s1", "codex s2"]);
        reg.set_harness_exited("a", generation);
        assert_eq!(running(&reg), NONE);
    }

    /// An own agent whose program is a harness's holds that harness's conversation; one whose program StackADE doesn't
    /// know may hold any the tab ran.
    #[test]
    fn an_own_agent_holds_the_conversation_its_program_runs() {
        for own_hooks in [true, false] {
            let (reg, generation) = tab(Some("my-codex"));
            reg.set_own_hooks("a", generation, own_hooks.then(|| "codex".into()));
            reg.conversation_recorded("a", "codex", "s1");
            assert_eq!(running(&reg), ["codex s1"], "{own_hooks}");
            reg.set_harness_exited("a", generation);
            assert_eq!(running(&reg), NONE, "{own_hooks}");
        }
    }

    /// A tab of the last run of the app holds its conversation again once its harness starts, before any report of it.
    /// One resumed in another tab is that tab's from then on.
    #[test]
    fn a_restarted_tabs_conversation_runs_before_its_first_report_and_moves_with_its_resume() {
        let (reg, generation) = tab(Some("claude"));
        reg.mark_exited("a", generation, 0);
        reg.conversation_recorded("a", "claude", "s1");
        assert_eq!(running(&reg), NONE);
        let (_, _, generation) = reg.begin_resume("a").unwrap();
        assert_eq!(running(&reg), ["claude s1"]);
        reg.process_started("a", generation);
        assert_eq!(running(&reg), ["claude s1"]);
        reg.set_harness_exited("a", generation);
        reg.reserve("b", relaunch(Some("claude")));
        reg.conversation_recorded("b", "claude", "s1");
        let runs = reg.snapshot().conversations;
        assert_eq!(runs.len(), 1, "{runs:?}");
        assert_eq!(runs[0].tab_id, "b");
    }

    /// "a", a shell tab that stopped, whose own Resume starts `agent` on "s1": its new process's generation.
    fn shell_tab_resumes(agent: &str) -> (Registry, u64) {
        let (reg, old) = tab(None);
        reg.mark_exited("a", old, 0);
        let (_, _, generation) = reg.begin_resume_starting("a", true, Some((agent, "s1"))).unwrap();
        assert_eq!(running(&reg), [format!("{agent} s1")], "before its process started");
        reg.process_started("a", generation);
        (reg, generation)
    }

    /// A shell tab's own Resume starts a harness the watcher can't see: what it reads of a WSL tab (nothing, or
    /// `wsl.exe` alone) or of an administrator one (no chain at all) never says it is gone.
    #[test]
    fn a_conversation_a_shell_tab_resumed_runs_though_the_watcher_sees_no_harness() {
        for agent in SUPPORTED {
            for sees in [Started::Unread, Started::Nothing, Started::Program("wsl.exe".into())] {
                let (reg, generation) = shell_tab_resumes(agent);
                reg.set_read_foreground("a", generation, None, sees.clone());
                assert_eq!(running(&reg), [format!("{agent} s1")], "{sees:?}");
                // Its first report, and the watcher again.
                starts(&reg, agent, "s1");
                reg.set_read_foreground("a", generation, None, sees.clone());
                assert_eq!(running(&reg), [format!("{agent} s1")], "{sees:?}, reported");
            }
        }
    }

    /// It runs until its own end, the shell's prompt, the process's exit, or the watcher reading its harness gone after
    /// it read it there.
    #[test]
    fn a_conversation_a_shell_tab_resumed_runs_until_an_end_a_prompt_or_an_exit() {
        type Leaves = fn(&Registry, u64, &str);
        let ways: [(&str, Leaves); 5] = [
            ("its end", |reg, _, agent| ends(reg, agent, "s1")),
            ("the prompt", |reg, _, _| mark(reg, Mark::PromptStart)),
            ("the exit", |reg, generation, _| reg.mark_exited("a", generation, 0)),
            ("read gone", |reg, generation, agent| {
                reads(reg, generation, agent, Some(agent));
                assert_eq!(running(reg), [format!("{agent} s1")]);
                reg.set_read_foreground("a", generation, None, Started::Nothing);
            }),
            // `/new` in Codex, which never reported the one it resumed.
            ("another one of its harness", |reg, _, agent| {
                starts(reg, agent, "s2");
                assert_eq!(running(reg), [format!("{agent} s2")]);
                ends(reg, agent, "s2");
            }),
        ];
        for agent in SUPPORTED {
            for (way, leaves) in ways {
                let (reg, generation) = shell_tab_resumes(agent);
                leaves(&reg, generation, agent);
                assert_eq!(running(&reg), NONE, "{agent}, {way}");
            }
        }
    }

    /// review 2 of `1eaf887d`, finding 1: a shell that marks no prompt (integration off) still sends the launch line's
    /// end mark, which only the process the tab runs now may send.
    #[test]
    fn the_end_mark_frees_a_conversation_a_shell_tab_resumed() {
        for agent in SUPPORTED {
            for reported in [false, true] {
                let (reg, generation) = shell_tab_resumes(agent);
                if reported {
                    starts(&reg, agent, "s1");
                }
                reg.set_harness_exited("a", generation - 1);
                assert_eq!(running(&reg), [format!("{agent} s1")], "an earlier process's");
                let row = reg.row("a");
                reg.set_harness_exited("a", generation);
                assert_eq!(running(&reg), NONE, "{agent}, reported: {reported}");
                assert_eq!(reg.row("a"), row);
            }
        }
    }

    /// The same review's finding 2: the harness of a shell tab's own Resume reports before the shell has marked any
    /// command, so StackADE can't tell where it runs, and dies without a word. The shell's prompt frees its
    /// conversation. One started behind that prompt (`&`) goes on.
    #[test]
    fn the_prompt_frees_a_conversation_a_shell_tab_resumed_that_reported() {
        for agent in SUPPORTED {
            let (reg, _) = shell_tab_resumes(agent);
            starts(&reg, agent, "s1");
            reports(&reg, agent, "s1");
            assert_eq!(running(&reg), [format!("{agent} s1")]);
            mark(&reg, Mark::Finished(Some(1)));
            assert_eq!(running(&reg), NONE, "{agent}");

            let (reg, _) = shell_tab_resumes(agent);
            mark(&reg, Mark::Executed);
            mark(&reg, Mark::Finished(Some(0)));
            starts(&reg, agent, "s1");
            mark(&reg, Mark::Finished(Some(0)));
            assert_eq!(running(&reg), [format!("{agent} s1")], "behind the prompt");
        }
    }

    /// The same review's finding 4: "a" ran s1 and now runs a command that may be any harness, or one of its harness that
    /// reports nothing, so it counts as running s1 by a guess. Another tab that reports s1, or whose Resume starts it,
    /// takes it. Where "a" itself reported it, both run it.
    #[test]
    fn a_tab_that_only_may_run_a_conversation_gives_it_to_the_tab_that_does() {
        for agent in SUPPORTED {
            for by_resume in [false, true] {
                for (now, reported) in [("wsl.exe", false), (agent, false), (agent, true)] {
                    let case = format!("{agent}, by resume: {by_resume}, {now}, reported: {reported}");
                    let (reg, generation) = tab(None);
                    mark(&reg, Mark::Executed);
                    starts(&reg, agent, "s1");
                    mark(&reg, Mark::Finished(Some(0)));
                    mark(&reg, Mark::Executed);
                    reads(&reg, generation, now, (now == agent).then_some(agent));
                    if reported {
                        starts(&reg, agent, "s1");
                    }
                    assert_eq!(running(&reg), [format!("{agent} s1")], "{case}");

                    let second = reg.reserve("b", relaunch(Some(agent)));
                    if by_resume {
                        reg.mark_exited("b", second, 0);
                        reg.begin_resume_starting("b", true, Some((agent, "s1"))).unwrap();
                    } else {
                        reg.process_started("b", second);
                        reg.report_watched_harness(
                            "b",
                            HarnessReport::Started {
                                agent,
                                session_id: Some("s1"),
                                dir: None,
                                start: Start::Resumed,
                            },
                        );
                    }
                    let told = reg.snapshot().conversations;
                    let tabs: Vec<_> = told.into_iter().map(|c| c.tab_id).collect();
                    let both: &[&str] = if reported { &["a", "b"] } else { &["b"] };
                    assert_eq!(tabs, both, "{case}");
                }
            }
        }
    }

    /// One that reported in the shell panel's shell stays held once that shell is a tab, also where the watcher sees
    /// nothing in front (a WSL shell), until its end, the prompt, the exit, or the watcher reading it there and then gone.
    #[test]
    fn a_conversation_carried_from_the_shell_panel_runs_though_the_watcher_sees_no_harness() {
        type Leaves = fn(&Registry, &str);
        let ways: [(&str, Leaves); 4] = [
            ("its end", |reg, agent| ends(reg, agent, "s1")),
            ("the prompt", |reg, _| mark(reg, Mark::PromptStart)),
            ("the exit", |reg, _| reg.mark_exited("a", 0, 0)),
            ("read gone", |reg, agent| {
                reads(reg, 0, agent, Some(agent));
                reg.set_read_foreground("a", 0, None, Started::Nothing);
            }),
        ];
        for agent in SUPPORTED {
            for (way, leaves) in ways {
                let reg = Registry::new();
                reg.open_panel("a", relaunch(None), "C:/work".into(), 0, || None);
                starts(&reg, agent, "s1");
                assert_eq!(running(&reg), NONE, "the panel is no tab");
                reg.adopt("a", relaunch(None), "C:/work".into(), 0, || None);
                reg.set_read_foreground("a", 0, None, Started::Nothing);
                assert_eq!(running(&reg), [format!("{agent} s1")], "{way}");
                leaves(&reg, agent);
                assert_eq!(running(&reg), NONE, "{agent}, {way}");
            }
        }
    }

    /// Review 3 of `2893cb1b`, finding 1: `claude -p … &` in the shell panel's shell runs on behind the prompts after it,
    /// before the shell is a tab and after, until its own end. In a shell that marks no command (cmd's `start /b`)
    /// StackADE can't tell it from one in front, so there it is held too.
    #[test]
    fn a_background_run_carried_from_the_shell_panel_runs_until_its_own_end() {
        for agent in SUPPORTED {
            for marks_commands in [true, false] {
                for prompt_before_the_move in [true, false] {
                    let case =
                        format!("{agent}, marks: {marks_commands}, prompt before the move: {prompt_before_the_move}");
                    let reg = Registry::new();
                    reg.open_panel("a", relaunch(None), "C:/work".into(), 0, || None);
                    if marks_commands {
                        mark(&reg, Mark::Executed);
                        mark(&reg, Mark::Finished(Some(0)));
                    }
                    mark(&reg, Mark::PromptStart);
                    starts(&reg, agent, "s1");
                    if prompt_before_the_move {
                        mark(&reg, Mark::PromptStart);
                    }
                    reg.adopt("a", relaunch(None), "C:/work".into(), 0, || None);
                    assert_eq!(running(&reg), [format!("{agent} s1")], "{case}: moved");
                    reports(&reg, agent, "s1");
                    reg.set_read_foreground("a", 0, None, Started::Nothing);
                    mark(&reg, Mark::Executed);
                    mark(&reg, Mark::Finished(Some(0)));
                    mark(&reg, Mark::PromptStart);
                    assert_eq!(running(&reg), [format!("{agent} s1")], "{case}: at a prompt");
                    ends(&reg, agent, "s1");
                    assert_eq!(running(&reg), NONE, "{case}: ended");
                }
            }
        }
    }

    /// #662: one in the shell panel's shell runs there, though no tab does and the window is told of none, until its end,
    /// the prompt or the shell's exit. Where a tab runs it too, the tab is named.
    #[test]
    fn a_conversation_in_the_shell_panel_runs_there() {
        type Leaves = fn(&Registry, &str);
        let ways: [(&str, Leaves); 3] = [
            ("its end", |reg, agent| ends(reg, agent, "s1")),
            ("the prompt", |reg, _| mark(reg, Mark::PromptStart)),
            ("the exit", |reg, _| reg.mark_exited("a", 7, 0)),
        ];
        for agent in SUPPORTED {
            for (way, leaves) in ways {
                let reg = Registry::new();
                reg.open_panel("a", relaunch(None), "C:/work".into(), 7, || None);
                assert_eq!(reg.runs_in(agent, "s1", None), None);
                starts(&reg, agent, "s1");
                assert_eq!(running(&reg), NONE, "the panel is no tab");
                assert_eq!(reg.runs_in(agent, "s1", None), Some(RunsIn::ShellPanel), "{agent}");
                assert_eq!(reg.runs_in(agent, "s2", None), None);
                leaves(&reg, agent);
                assert_eq!(reg.runs_in(agent, "s1", None), None, "{agent}, {way}");
            }
        }
    }

    /// The shell panel's shell "a" runs a command in which `agent` ran conversation "s1" and said that it ended.
    fn ended_in_a_panels_command(agent: &str) -> Registry {
        let reg = Registry::new();
        reg.open_panel("a", relaunch(None), "C:/work".into(), 7, || None);
        mark(&reg, Mark::Executed);
        starts(&reg, agent, "s1");
        assert_eq!(reg.runs_in(agent, "s1", None), Some(RunsIn::ShellPanel), "{agent}");
        ends(&reg, agent, "s1");
        reg
    }

    /// The review of #662: a harness in the shell panel's shell ends its conversation while a command runs there (`wsl`
    /// typed in PowerShell, or the next command of a WSL shell). StackADE sees no program of that command, but the
    /// harness's own word says the conversation is over, until it starts there again.
    #[test]
    fn a_conversation_that_ended_in_the_shell_panel_is_free_while_a_command_runs_there() {
        for agent in SUPPORTED {
            let reg = ended_in_a_panels_command(agent);
            assert_eq!(reg.runs_in(agent, "s1", None), None, "{agent}: in the same command");
            reports(&reg, agent, "s1");
            assert_eq!(reg.runs_in(agent, "s1", None), None, "{agent}: its late word");
            mark(&reg, Mark::Finished(Some(0)));
            mark(&reg, Mark::Executed);
            assert_eq!(reg.runs_in(agent, "s1", None), None, "{agent}: in the next command");

            starts(&reg, agent, "s1");
            assert_eq!(
                reg.runs_in(agent, "s1", None),
                Some(RunsIn::ShellPanel),
                "{agent}: again"
            );
            // Gone without a word this time: the next command may run it.
            mark(&reg, Mark::Finished(Some(0)));
            mark(&reg, Mark::Executed);
            assert_eq!(
                reg.runs_in(agent, "s1", None),
                Some(RunsIn::ShellPanel),
                "{agent}: by a guess"
            );
        }
    }

    /// The same review: another conversation that starts in the shell panel's shell, and ends there, brings back none that
    /// ended before it.
    #[test]
    fn a_conversation_that_ended_in_the_shell_panel_stays_free_when_another_one_runs_there() {
        for agent in SUPPORTED {
            for other in SUPPORTED {
                let case = format!("{agent}, then {other}");
                let reg = ended_in_a_panels_command(agent);
                starts(&reg, other, "s2");
                assert_eq!(reg.runs_in(agent, "s1", None), None, "{case}: runs");
                assert_eq!(reg.runs_in(other, "s2", None), Some(RunsIn::ShellPanel), "{case}");
                ends(&reg, other, "s2");
                assert_eq!(reg.runs_in(agent, "s1", None), None, "{case}: ended");
                assert_eq!(reg.runs_in(other, "s2", None), None, "{case}: ended");
            }
        }
    }

    /// The same review: the shell becomes a tab after the end. It runs there only once it starts again, or once a new
    /// process of the tab may have resumed it.
    #[test]
    fn a_conversation_that_ended_in_the_shell_panel_stays_free_in_the_tab_it_becomes() {
        let wsl = |reg: &Registry, generation| {
            mark(reg, Mark::Executed);
            reg.set_read_foreground("a", generation, None, Started::Program("wsl.exe".into()));
        };
        for agent in SUPPORTED {
            let moved = || {
                let reg = ended_in_a_panels_command(agent);
                reg.adopt("a", relaunch(None), "C:/work".into(), 7, || None);
                assert_eq!(running(&reg), NONE, "{agent}: moved");
                wsl(&reg, 7);
                assert_eq!(running(&reg), NONE, "{agent}: in a command");
                reg
            };
            let reg = moved();
            starts(&reg, agent, "s1");
            assert_eq!(running(&reg), [format!("{agent} s1")], "{agent}: again");

            let reg = moved();
            reg.mark_exited("a", 7, 0);
            let (_, _, generation) = reg.begin_resume("a").unwrap();
            reg.process_started("a", generation);
            wsl(&reg, generation);
            assert_eq!(running(&reg), [format!("{agent} s1")], "{agent}: a new process");
        }
    }

    /// #662: a tab's own run of a conversation is none that stops its Restart; another tab's is, by its label.
    #[test]
    fn a_conversation_runs_in_another_tab_than_the_one_that_asks() {
        let (reg, _) = tab(Some("claude"));
        starts(&reg, "claude", "s1");
        assert_eq!(reg.runs_in("claude", "s1", Some("a")), None);
        let there = Some(RunsIn::Tab("work · A".into()));
        assert_eq!(reg.runs_in("claude", "s1", Some("b")), there);
        assert_eq!(reg.runs_in("claude", "s1", None), there);
        assert_eq!(reg.runs_in("codex", "s1", None), None);
    }

    /// One that ran in front of the shell panel's shell is free at the next prompt, also where its reports after the
    /// move came before the watcher could tell where it runs, and where it had run behind that shell before.
    #[test]
    fn a_harness_carried_from_the_front_of_the_shell_panel_is_gone_at_the_prompt() {
        for agent in SUPPORTED {
            for ran_behind in [false, true] {
                let reg = Registry::new();
                reg.open_panel("a", relaunch(None), "C:/work".into(), 0, || None);
                if ran_behind {
                    mark(&reg, Mark::Executed);
                    mark(&reg, Mark::Finished(Some(0)));
                    starts(&reg, agent, "s1");
                    ends(&reg, agent, "s1");
                }
                mark(&reg, Mark::Executed);
                reg.report_watched_harness(
                    "a",
                    HarnessReport::Started {
                        agent,
                        session_id: Some("s1"),
                        dir: None,
                        start: Start::Resumed,
                    },
                );
                reg.adopt("a", relaunch(None), "C:/work".into(), 0, || None);
                reports(&reg, agent, "s1");
                assert_eq!(running(&reg), [format!("{agent} s1")], "ran behind: {ran_behind}");
                mark(&reg, Mark::Finished(Some(0)));
                assert_eq!(running(&reg), NONE, "{agent}, ran behind: {ran_behind}");
            }
        }
    }

    /// History names the conversation once the tab's process runs: a harness that left before that (it failed at once)
    /// isn't held, by the end mark, its own end or the exit; one that reported before that is, until it leaves.
    #[test]
    fn a_conversation_history_resumed_is_not_held_once_its_harness_left() {
        type Leaves = fn(&Registry, u64, &str);
        let ways: [(&str, Leaves); 3] = [
            ("the end mark", |reg, generation, _| {
                reg.set_harness_exited("a", generation)
            }),
            ("its end", |reg, _, agent| ends(reg, agent, "s1")),
            ("the exit", |reg, generation, _| reg.mark_exited("a", generation, 1)),
        ];
        for agent in SUPPORTED {
            for (way, leaves) in ways {
                for reported in [false, true] {
                    // One that never reported sends no end of its session either.
                    if !reported && way == "its end" {
                        continue;
                    }
                    let case = format!("{agent}, {way}, reported: {reported}");
                    let (reg, generation) = tab(Some(agent));
                    if reported {
                        starts(&reg, agent, "s1");
                    }
                    leaves(&reg, generation, agent);
                    reg.conversation_resumed("a", agent, "s1");
                    assert_eq!(running(&reg), NONE, "{case}: left first");

                    let (reg, generation) = tab(Some(agent));
                    if reported {
                        starts(&reg, agent, "s1");
                    }
                    reg.conversation_resumed("a", agent, "s1");
                    assert_eq!(running(&reg), [format!("{agent} s1")], "{case}: runs");
                    leaves(&reg, generation, agent);
                    assert_eq!(running(&reg), NONE, "{case}: left after");
                }
            }
        }
    }

    /// One a tab's own Resume holds stays held there when another tab says it runs it too.
    #[test]
    fn a_conversation_a_tab_resumed_stays_its_own_when_another_tab_reports_it() {
        let (reg, generation) = shell_tab_resumes("codex");
        reg.reserve("b", relaunch(Some("codex")));
        reg.conversation_recorded("b", "codex", "s1");
        let tabs = |reg: &Registry| {
            let told = reg.snapshot().conversations;
            told.into_iter().map(|c| c.tab_id).collect::<Vec<_>>()
        };
        assert_eq!(tabs(&reg), ["a", "b"]);
        reg.mark_exited("a", generation, 0);
        assert_eq!(tabs(&reg), ["b"]);
    }

    /// One resumed by hand in a second tab while the first still runs it: the first holds it once the second's left.
    #[test]
    fn a_conversation_that_runs_in_two_tabs_runs_until_it_left_both() {
        let (reg, first) = tab(Some("claude"));
        starts(&reg, "claude", "s1");
        let second = reg.reserve("b", relaunch(Some("claude")));
        reg.process_started("b", second);
        reg.report_watched_harness(
            "b",
            HarnessReport::Started {
                agent: "claude",
                session_id: Some("s1"),
                dir: None,
                start: Start::Conversation,
            },
        );
        reg.set_harness_exited("b", second);
        assert_eq!(running(&reg), ["claude s1"]);
        assert_eq!(reg.snapshot().conversations[0].tab_id, "a");
        reg.set_harness_exited("a", first);
        assert_eq!(running(&reg), NONE);
    }

    /// A report is untrusted (ADR 0008): an id the history wouldn't record, or a harness it keeps nothing of, is told to
    /// nobody, and a tab keeps no more than its limit.
    #[test]
    fn a_tab_keeps_a_bounded_list_of_conversations_the_history_would_record() {
        let (reg, _) = tab(Some("claude"));
        starts(&reg, "claude", "../s1");
        starts(&reg, "grok", "s1");
        assert_eq!(running(&reg), NONE);
        for n in 0..super::KEPT * 2 {
            reports(&reg, "claude", &format!("s{n}"));
        }
        assert_eq!(running(&reg).len(), super::KEPT);
    }
}
