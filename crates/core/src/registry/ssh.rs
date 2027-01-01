//! A tab's `ssh`: the one the foreground watcher sees in front of its shell, the machine it reaches and the remote
//! shell's directory (`SessionInfo::ssh`). While it is there, every directory report is the remote shell's: an OSC 3008,
//! an OSC 7 from another host, and an OSC 9;9 or a local-looking OSC 7 too, which never move the tab's current
//! directory.
//!
//! Before the watcher has seen an `ssh`, a report can't be placed by itself: the remote shell may draw its prompt before
//! the watcher's next reading, and its prompt marks reach the tab as the local shell's do. So on a row the watcher reads,
//! a report is held, never applied and taken back, until a reading places it: one that finds no `ssh` makes what came
//! before it the shell's own; one that finds an `ssh` makes what came after that process started its remote shell's, and
//! what came before it the shell's. Everything here runs under the registry's lock.

use super::{Entry, Registry};
use crate::pty::{RemoteReport, RemoteSource};
use stackade_protocol::api::{SessionState, SshInfo, SshTarget};
use std::collections::VecDeque;
use std::time::Instant;

/// More reports than come between two readings of the watcher, which a held report wakes.
const MAX_HELD: usize = 32;

/// What the registry keeps beside a row's `ssh` and its directory reports. Not serialized; nothing of it is saved.
#[derive(Debug, Default)]
pub(super) struct SshTrack {
    /// The `ssh` in front of the shell, as the watcher last saw it: its pid and command line.
    process: Option<(u32, Vec<String>)>,
    /// The reports no reading has placed yet, oldest first.
    held: VecDeque<Held>,
    /// The host name of the tab's own WSL distro, when it has one of its own (`[network] hostname` in `wsl.conf`): an
    /// OSC 7 naming it is this tab's local directory (the owner's ruling of 2026-12-08). Kept for the tab's life.
    local_host: Option<String>,
    /// The last OSC 7 from a host that isn't this PC, while `local_host` isn't known yet: the host and the directory.
    unplaced: Option<(String, String)>,
    /// The tab's own host name was asked for (`Registry::report_remote`): it is asked once.
    host_asked: bool,
    /// In a tab whose shell attests its directory (#434): the newest other report while no `ssh` showed, and when it
    /// came. Since the shell's last attested folder or command start (`Entry::command_starts`), so in a shell that sends
    /// an attested C never one from before the command that runs the `ssh`; in one that never does (PowerShell without
    /// PSReadLine, bash whose DEBUG trap is someone else's), only the `ssh`'s start time rules such a one out, where it
    /// can be read. The remote directory of the `ssh` the row next shows, when it came after that `ssh` started or its
    /// start can't be read (`Entry::ssh_starts`). Never the tab's.
    hint: Option<(Instant, String)>,
    /// The folder the tab's shell last attested (#434). A report naming it is the shell's own plain one, sent after its
    /// attested marks at each prompt, and is never a hint.
    attested: Option<String>,
}

/// A directory report waiting for the watcher's reading.
#[derive(Debug)]
struct Held {
    /// When it reached the registry: after the bytes that carried it left the process that printed them.
    at: Instant,
    directory: String,
    /// Whether it says it is this PC's (an OSC 9;9, or an OSC 7 from this PC): the shell's own when no `ssh` sent it.
    /// One from another host is nobody's then.
    local: bool,
}

/// What the foreground watcher needs to know of a row's `ssh`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SshWatch {
    /// The row shows an `ssh`: its processes are read even at its prompt, since a remote shell's prompt marks reach the
    /// tab too.
    pub shows: bool,
    /// A report waits for a reading to place it.
    pub holds: bool,
}

impl Entry {
    /// Whether the foreground watcher reads this row for an `ssh`: a Running shell row, not paused, not running the
    /// harness it was launched as (`Registry::foreground_candidates`).
    pub(super) fn read_for_ssh(&self) -> bool {
        self.info.state == SessionState::Running && !self.info.paused && !self.launched_running()
    }

    /// A directory a report from this process gave as a local one. With an `ssh` in front it is the remote shell's; else,
    /// when `hold`, it waits for the watcher's reading; else it is the shell side's. True when the row changed.
    ///
    /// A report that came while the row showed an `ssh` stays the remote shell's even if the next reading finds the
    /// `ssh` gone: the local shell's own report from its first prompt after `ssh` exits can't be told from the remote
    /// shell's last, so the tab's directory waits for the local shell's next report rather than take a remote path.
    pub(super) fn take_dir_report(&mut self, dir: &str, hold: bool) -> bool {
        self.ssh.unplaced = None;
        if self.info.ssh.is_some() {
            return self.remote_directory(dir);
        }
        if hold {
            self.hold(dir, true);
            return false;
        }
        self.dir_generation = Some(self.generation);
        self.follow_shell(dir)
    }

    /// A report that says it came from another machine. An OSC 7 naming the tab's own WSL distro is a local one; any
    /// other is the `ssh`'s remote shell's, or nobody's while no `ssh` is in front (WSL's systemd sends OSC 3008 at every
    /// prompt). Returns whether the row changed, and whether the tab's own host name is to be asked for now: the first
    /// time an OSC 7 comes from a host it doesn't know.
    pub(super) fn take_remote_report(&mut self, report: RemoteReport, hold: bool) -> (bool, bool) {
        let RemoteReport {
            source,
            host,
            directory,
            ..
        } = report;
        let Some(directory) = directory else {
            return (false, false);
        };
        let mut ask = false;
        if source == RemoteSource::FileUri
            && let Some(host) = host
        {
            match &self.ssh.local_host {
                Some(local) if local.eq_ignore_ascii_case(&host) => {
                    return (self.take_dir_report(&directory, hold), false);
                }
                None if self.info.ssh.is_none() => {
                    self.ssh.unplaced = Some((host, directory.clone()));
                    ask = !std::mem::replace(&mut self.ssh.host_asked, true);
                }
                _ => {}
            }
        }
        if self.info.ssh.is_none() && hold {
            self.hold(&directory, false);
        }
        (self.remote_directory(&directory), ask)
    }

    /// A directory the tab's shell attested with its nonce (#434): the shell side's, whatever the row shows of an `ssh`.
    /// Only the local shell knows the nonce, and it sends one at its own prompt, where no `ssh` is in front. True when
    /// the row changed.
    fn take_attested_dir(&mut self, dir: &str) -> bool {
        self.ssh.unplaced = None;
        // What came before the shell's prompt was no later `ssh`'s.
        self.ssh.hint = None;
        self.ssh.attested = Some(dir.to_string());
        self.dir_generation = Some(self.generation);
        self.follow_shell(dir)
    }

    /// The tab's shell starts a command (in a tab that attests, only its attested C gives one): an `ssh` it runs starts
    /// after this, so what came before was not that `ssh`'s remote shell's. The first prompt isn't trusted yet, so the
    /// shell's own plain folder report there is a hint, and the `ssh`'s start time, which would rule it out, can't
    /// always be read (review round 2 of #434).
    pub(super) fn command_starts(&mut self) {
        self.ssh.hint = None;
    }

    /// Any other report in a tab whose shell attests its directory (#434): a program's, the remote directory of the `ssh`
    /// the row shows. With none shown, kept as the `hint` for the one the watcher may see next (a remote shell can report
    /// before the first sighting), unless it names the folder the shell attested: that is the shell's own plain report,
    /// which a shell that never attests a command (PowerShell without PSReadLine) sends at every untrusted prompt. An
    /// OSC 7 or OSC 3008 naming a host that isn't this PC is never the shell's own, so it stays a hint whatever folder
    /// it names; an OSC 3008 naming this PC (the local systemd's) is the shell side's. The tab's own WSL distro, where its
    /// host name is known (`local_host`), is this PC here too. Never the tab's directory, and never held for a reading.
    /// True when the row changed.
    fn take_unattested(&mut self, report: RemoteReport) -> bool {
        let other_host = matches!(report.source, RemoteSource::FileUri | RemoteSource::Context)
            && report.host.as_deref().is_some_and(|host| {
                let distros_own = self.ssh.local_host.as_deref();
                !crate::pty::this_pc::is_this_pc(host) && !distros_own.is_some_and(|own| own.eq_ignore_ascii_case(host))
            });
        let Some(dir) = report.directory else {
            return false;
        };
        if self.info.ssh.is_none() {
            if other_host || self.ssh.attested.as_deref() != Some(dir.as_str()) {
                self.ssh.hint = Some((Instant::now(), dir));
            }
            return false;
        }
        self.remote_directory(&dir)
    }

    fn hold(&mut self, directory: &str, local: bool) {
        if self.ssh.held.len() == MAX_HELD {
            self.ssh.held.pop_front();
        }
        self.ssh.held.push_back(Held {
            at: Instant::now(),
            directory: directory.to_string(),
            local,
        });
    }

    /// The newest held report that came before `until` and says it is this PC's: the shell's own directory, once a
    /// reading has placed it. Every held report before `until` is dropped. True when the row changed.
    fn place_before(&mut self, until: Instant) -> bool {
        let mut shells = None;
        while self.ssh.held.front().is_some_and(|held| held.at < until) {
            let held = self.ssh.held.pop_front().expect("a front");
            if held.local {
                shells = Some(held.directory);
            }
        }
        let Some(dir) = shells else {
            return false;
        };
        self.dir_generation = Some(self.generation);
        self.follow_shell(&dir)
    }

    /// Sets the remote shell's directory while an `ssh` is in front. True when the row changed.
    fn remote_directory(&mut self, dir: &str) -> bool {
        match &mut self.info.ssh {
            Some(ssh) if ssh.directory.as_deref() != Some(dir) => {
                ssh.directory = Some(dir.to_string());
                true
            }
            _ => false,
        }
    }

    /// The watcher sees the `ssh` `(pid, argv)`, which connects to `target` and started at `started` (None where that
    /// can't be read), in front of the shell. A new one starts the row's `ssh`: the held reports from before it started
    /// are the shell's, the newest of the rest its remote shell's directory (all of them when its start is unknown).
    /// True when the row changed.
    fn ssh_starts(&mut self, pid: u32, argv: &[String], target: Option<SshTarget>, started: Option<Instant>) -> bool {
        if self.ssh.process.as_ref().is_some_and(|(p, a)| *p == pid && a == argv) {
            return false;
        }
        self.ssh.process = Some((pid, argv.to_vec()));
        let mut changed = started.is_some_and(|started| self.place_before(started));
        // What reported its status until now may have run on the other machine.
        changed |= self.drop_reports();
        // A tab that attests its directory holds nothing; its hint from after the start is the remote shell's.
        let hint = self
            .ssh
            .hint
            .take()
            .filter(|(at, _)| started.is_none_or(|started| *at >= started))
            .map(|(_, dir)| dir);
        let directory = self.ssh.held.drain(..).next_back().map(|held| held.directory).or(hint);
        let next = Some(SshInfo { target, directory });
        changed |= self.info.ssh != next;
        self.info.ssh = next;
        // The tab is on another machine now: no project of this PC is its (#524).
        changed |= self.info.current_project.take().is_some();
        self.project_epoch += 1;
        changed
    }

    /// A reading started at `read_from` found no `ssh` in front of the shell: the row's `ssh` goes, and what was held
    /// from before the reading was the shell's own. A report that came during it waits for the next. True when the row
    /// changed.
    fn ssh_ends(&mut self, read_from: Instant) -> bool {
        self.ssh.process = None;
        let shown = self.info.ssh.take().is_some();
        self.place_before(read_from) | shown
    }

    /// A reading started at `read_from` couldn't read the processes at all. With no `ssh` shown, what was held from
    /// before it is the shell's own, as every report was before the watcher placed them: a tab StackADE can't see into
    /// keeps following `cd`. A shown `ssh` stays, and so does what it was given. True when the row changed.
    fn ssh_unread(&mut self, read_from: Instant) -> bool {
        self.info.ssh.is_none() && self.place_before(read_from)
    }

    /// Forgets the `ssh` and the reports around it: the tab's process ended, or a new one starts. True when the row
    /// changed.
    pub(super) fn drop_ssh(&mut self) -> bool {
        self.ssh.process = None;
        self.ssh.held.clear();
        self.ssh.unplaced = None;
        self.ssh.hint = None;
        self.ssh.attested = None;
        self.info.ssh.take().is_some()
    }
}

impl Registry {
    /// From now on a directory report on a row the foreground watcher reads waits for its reading
    /// (`registry::ssh`). Only a running watcher may call it: nothing else places a held report.
    pub fn place_reports_by_watcher(&self) {
        self.places_reports.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether a report on the open row `tab_id` (`on_list`) waits for the watcher.
    fn holds(&self, on_list: bool, entry: &Entry) -> bool {
        on_list && self.places_reports.load(std::sync::atomic::Ordering::Relaxed) && entry.read_for_ssh()
    }

    /// What the watcher needs to know of the tab's `ssh` (`SshWatch`).
    pub fn ssh_watch(&self, tab_id: &str) -> SshWatch {
        let state = self.state.lock().unwrap();
        state
            .open
            .iter()
            .find(|e| e.info.tab_id == tab_id)
            .map(|e| SshWatch {
                shows: e.info.ssh.is_some(),
                holds: !e.ssh.held.is_empty(),
            })
            .unwrap_or_default()
    }

    /// The watcher sees the `ssh` `(pid, argv)`, which connects to `target` (its command line's, `ssh::first_ssh`) and
    /// started at `started`, in front of the shell of the tab's process `generation`. Applied only to a Running row of
    /// that generation; a second sighting of the same process changes nothing. Broadcasts on a change.
    pub fn ssh_seen(
        &self,
        tab_id: &str,
        generation: u64,
        pid: u32,
        argv: &[String],
        target: Option<SshTarget>,
        started: Option<Instant>,
    ) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = running(&mut state.open, tab_id, generation) else {
            return;
        };
        if entry.ssh_starts(pid, argv, target, started) {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A reading of the tab's process `generation`, started at `read_from`, found no `ssh` in front of its shell (or a
    /// harness in front of it). Broadcasts on a change.
    pub fn ssh_gone(&self, tab_id: &str, generation: u64, read_from: Instant) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = running(&mut state.open, tab_id, generation)
            && entry.ssh_ends(read_from)
        {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A reading of the tab's process `generation`, started at `read_from`, couldn't read its processes (they are gone,
    /// or can't be opened, or the platform keeps no chain): `Entry::ssh_unread`. Broadcasts on a change.
    pub fn ssh_unread(&self, tab_id: &str, generation: u64, read_from: Instant) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = running(&mut state.open, tab_id, generation)
            && entry.ssh_unread(read_from)
        {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A report from the tab's process `generation` that says it came from another machine (`Mark::Remote`). Ignored
    /// from a process the tab no longer runs. Broadcasts when a row changed. True the first time an OSC 7 comes from a
    /// host the tab doesn't know: a WSL tab then asks its distro for its own host name (`set_local_host`), once.
    pub fn report_remote(&self, tab_id: &str, generation: u64, report: RemoteReport) -> bool {
        let mut state = self.state.lock().unwrap();
        let on_list = state.open.iter().any(|e| e.info.tab_id == tab_id);
        let Some(entry) = state.reported_mut(tab_id) else {
            return false;
        };
        if entry.generation != generation || entry.info.state != SessionState::Running {
            return false;
        }
        let hold = self.holds(on_list, entry);
        let (changed, ask) = entry.take_remote_report(report, hold);
        if changed && on_list {
            self.tx.send_replace(state.snapshot());
        }
        ask
    }

    /// The shell of the tab's process `generation` sent its first mark with the tab's nonce (`Mark::Attested`, #434):
    /// from now on only its attested directory is the tab's, so the plain reports held for the watcher, and one waiting
    /// for a WSL distro's host name, are dropped. Changes nothing a row shows.
    pub fn shell_attests(&self, tab_id: &str, generation: u64) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = state.reported_mut(tab_id) else {
            return;
        };
        if entry.generation != generation {
            return;
        }
        entry.ssh.held.clear();
        entry.ssh.unplaced = None;
    }

    /// A directory the shell of the tab's process `generation` attested with its nonce (#434): the tab's at once
    /// (`Entry::take_attested_dir`), never held. Broadcasts when a row changed.
    pub fn report_attested_dir(&self, tab_id: &str, generation: u64, dir: &str) {
        let mut state = self.state.lock().unwrap();
        let on_list = state.open.iter().any(|e| e.info.tab_id == tab_id);
        let Some(entry) = state.reported_mut(tab_id) else {
            return;
        };
        if entry.generation != generation || entry.info.state != SessionState::Running {
            return;
        }
        if entry.take_attested_dir(dir) && on_list {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A directory report from the tab's process `generation`, whose shell attests its own (#434), that isn't attested:
    /// only the `ssh` row's remote directory (`Entry::take_unattested`), never held. Such a tab never asks a WSL distro
    /// for its host name: its own directory comes attested. Broadcasts when a row changed.
    pub fn report_unattested(&self, tab_id: &str, generation: u64, report: RemoteReport) {
        let mut state = self.state.lock().unwrap();
        let on_list = state.open.iter().any(|e| e.info.tab_id == tab_id);
        let Some(entry) = state.reported_mut(tab_id) else {
            return;
        };
        if entry.generation != generation || entry.info.state != SessionState::Running {
            return;
        }
        if entry.take_unattested(report) && on_list {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// `host` is the tab's own WSL distro's host name: an OSC 7 naming it is the tab's local directory from now on,
    /// for this tab only, and so is the last one that came before it was known. Broadcasts when a row changed.
    pub fn set_local_host(&self, tab_id: &str, host: &str) {
        let mut state = self.state.lock().unwrap();
        let on_list = state.open.iter().any(|e| e.info.tab_id == tab_id);
        let Some(entry) = state.reported_mut(tab_id) else {
            return;
        };
        entry.ssh.local_host = Some(host.to_string());
        let changed = match entry.ssh.unplaced.take() {
            Some((from, dir)) if from.eq_ignore_ascii_case(host) && entry.info.ssh.is_none() => {
                entry.dir_generation = Some(entry.generation);
                entry.follow_shell(&dir)
            }
            _ => false,
        };
        if changed && on_list {
            self.tx.send_replace(state.snapshot());
        }
    }
}

/// The open row `tab_id` while it is Running in process `generation`.
fn running<'a>(open: &'a mut [Entry], tab_id: &str, generation: u64) -> Option<&'a mut Entry> {
    open.iter_mut()
        .find(|e| e.info.tab_id == tab_id && e.generation == generation)
        .filter(|e| e.info.state == SessionState::Running)
}

#[cfg(test)]
mod tests {
    use super::super::Relaunch;
    use super::*;
    use crate::pty::Mark;
    use stackade_protocol::api::UiView;
    use std::time::Duration;

    fn relaunch() -> Relaunch {
        Relaunch {
            elevated: false,
            profile_id: "pwsh".into(),
            agent: None,
            cwd: "C:/work".into(),
            mode: None,
            name: "PowerShell".into(),
            preset: None,
        }
    }

    fn away() -> UiView {
        UiView {
            window_focused: false,
            visible_tabs: Vec::new(),
            main_tab: None,
            selected_tab: None,
        }
    }

    fn row(reg: &Registry) -> stackade_protocol::api::SessionInfo {
        reg.snapshot().sessions[0].clone()
    }

    fn dir(reg: &Registry) -> String {
        row(reg).current_dir.unwrap_or_default()
    }

    fn ssh(target: Option<SshTarget>, directory: Option<&str>) -> Option<SshInfo> {
        Some(SshInfo {
            target,
            directory: directory.map(str::to_string),
        })
    }

    fn box_target() -> SshTarget {
        SshTarget {
            user: Some("me".into()),
            host: "192.0.2.20".into(),
            port: Some(22),
        }
    }

    fn argv(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_string).collect()
    }

    fn remote(source: RemoteSource, host: Option<&str>, directory: &str) -> RemoteReport {
        RemoteReport {
            source,
            user: None,
            host: host.map(str::to_string),
            directory: Some(directory.into()),
        }
    }

    /// A registry a foreground watcher reads, as the app's is.
    fn watched() -> Registry {
        let reg = Registry::new();
        reg.place_reports_by_watcher();
        reg
    }

    /// #410, stackade-reviewer's Minor on `10f87257`: a directory report drops what a Resume click found of that
    /// directory only once it is the shell's own. A report held for the watcher may be an `ssh`'s remote shell's, so the
    /// finding stays while it waits; the reading that places it as the shell's drops it.
    #[test]
    fn a_held_report_drops_a_clicks_finding_only_once_it_is_the_shells() {
        use crate::registry::ClickFound;
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.keep_click_found("a", "C:/held", Some(ClickFound::Gone));
        reg.report_dir("a", generation, "C:/held");
        assert!(reg.ssh_watch("a").holds);
        let waiting = reg.click_found("a", "C:/held");
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/held");
        assert_eq!(waiting, Some(ClickFound::Gone), "a held report may be an ssh's");
        assert_eq!(reg.click_found("a", "C:/held"), None);
    }

    /// Now, a moment after whatever came before, so the order of two events is never a tie.
    fn moment() -> Instant {
        std::thread::sleep(Duration::from_millis(3));
        let now = Instant::now();
        std::thread::sleep(Duration::from_millis(3));
        now
    }

    /// Story 27 and 32: while ssh runs, every directory report is the remote shell's, and the tab's own current
    /// directory stays; once it leaves, the row says so and the shell's reports count again.
    #[test]
    fn while_ssh_is_in_front_every_report_is_the_remote_shells() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        assert_eq!(reg.ssh_watch("a"), SshWatch::default());
        reg.ssh_seen(
            "a",
            generation,
            7,
            &argv("ssh me@box"),
            Some(box_target()),
            Some(moment()),
        );
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), None));
        // OSC 3008, an OSC 7 from another host, and an OSC 9;9 or a local-looking OSC 7 alike, at once: nothing waits.
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv/app"));
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some("/srv/app")));
        reg.report_remote("a", generation, remote(RemoteSource::FileUri, Some("box"), "/home/me"));
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some("/home/me")));
        reg.report_dir("a", generation, r"C:\Users\me");
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some(r"C:\Users\me")));
        assert_eq!(dir(&reg), "C:/work");
        assert!(!reg.ssh_watch("a").holds);
        // A second sighting of the same process keeps what it was given; one of another generation is not this row's.
        reg.ssh_seen(
            "a",
            generation,
            7,
            &argv("ssh me@box"),
            Some(box_target()),
            Some(moment()),
        );
        reg.ssh_seen("a", generation + 1, 8, &argv("ssh other"), None, Some(moment()));
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some(r"C:\Users\me")));

        assert!(reg.ssh_watch("a").shows);
        reg.ssh_gone("a", generation, moment());
        assert_eq!(row(&reg).ssh, None);
        assert!(!reg.ssh_watch("a").shows);
        assert_eq!(dir(&reg), "C:/work");
        reg.report_dir("a", generation, "C:/work/src");
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work/src");
    }

    /// A remote report with no ssh in front is nobody's: WSL's systemd sends OSC 3008 at every prompt, and an `ssh` typed
    /// in a WSL shell can't be seen.
    #[test]
    fn a_remote_report_without_ssh_moves_nothing_and_shows_nothing() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv"));
        reg.report_remote("a", generation, remote(RemoteSource::FileUri, Some("box"), "/srv"));
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(row(&reg).ssh, None);
        assert!(!reg.ssh_watch("a").holds);
    }

    /// A report the watcher hasn't placed is never applied, not even for a moment: a remote shell's `C:\Users\admin\proj`
    /// from a Windows host would open this PC's folder of that name in Files, Changes and git. A reading that finds no
    /// `ssh` places what came before it as the shell's own; what came during it waits for the next.
    #[test]
    fn a_report_waits_for_a_reading_to_place_it() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        let started = moment();
        let before = reg.snapshot();
        reg.report_dir("a", generation, r"C:\Users\admin\proj");
        assert_eq!(reg.snapshot(), before, "nothing is applied or broadcast yet");
        assert!(reg.ssh_watch("a").holds);
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(started));
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(row(&reg).ssh, ssh(None, Some(r"C:\Users\admin\proj")));
        assert!(!reg.ssh_watch("a").holds);

        // No ssh: the shell's own, once a reading that started after it says so.
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        let reading = moment();
        reg.report_dir("a", generation, "C:/work/app");
        reg.ssh_gone("a", generation, reading);
        assert_eq!(dir(&reg), "C:/work", "it came during the reading");
        assert!(reg.ssh_watch("a").holds);
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work/app");
        assert!(!reg.ssh_watch("a").holds);
    }

    /// A cmd tab: `cd C:\proj`, then `ssh box` before the watcher's next reading. What the shell reported before that
    /// `ssh` started is the shell's, and what came after it its remote shell's.
    #[test]
    fn a_report_from_before_the_ssh_started_is_the_shells() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, r"C:\proj");
        let started = moment();
        assert_eq!(dir(&reg), "C:/work");
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(started));
        assert_eq!(dir(&reg), r"C:\proj");
        assert_eq!(row(&reg).ssh, ssh(None, None));

        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, r"C:\proj");
        let started = moment();
        reg.report_dir("a", generation, r"C:\Users\gee");
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv/app"));
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(started));
        assert_eq!(dir(&reg), r"C:\proj");
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv/app")));

        // Where a process's start can't be read, every held report is the remote shell's: none moves the tab.
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, r"C:\proj");
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, None);
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(row(&reg).ssh, ssh(None, Some(r"C:\proj")));
    }

    /// A PowerShell tab runs `ssh box`: its C mark wakes the watcher before `ssh.exe` exists, and the remote shell sends
    /// its own prompt marks and an OSC 9;9 within a second. Those marks put the row at a prompt, but its report waits, so
    /// the watcher keeps reading the row (`SshWatch::holds`) until it sees the `ssh`; the tab never takes the remote path,
    /// before or after `ssh` exits.
    #[test]
    fn remote_prompt_marks_before_the_first_sighting_leave_the_report_to_the_watcher() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, "C:/work/app");
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work/app");
        reg.mark("a", Mark::Executed, &away());
        reg.ssh_gone("a", generation, moment());
        let started = moment();
        reg.mark("a", Mark::Finished(Some(0)), &away());
        reg.mark("a", Mark::PromptStart, &away());
        reg.report_dir("a", generation, r"C:\Users\admin\proj");
        assert_eq!(dir(&reg), "C:/work/app");
        assert_eq!(row(&reg).ssh, None);
        assert!(reg.ssh_watch("a").holds, "the watcher must read the row at its prompt");
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(started));
        assert_eq!(dir(&reg), "C:/work/app");
        assert_eq!(row(&reg).ssh, ssh(None, Some(r"C:\Users\admin\proj")));
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work/app");
        assert_eq!(row(&reg).ssh, None);
    }

    /// A reading that can't read the processes (an elevated tab's, or a platform's with no chain) can't say a report was
    /// remote: what came before it is the shell's own, so the tab keeps following `cd`. One showing an `ssh` keeps it.
    #[test]
    fn a_reading_that_cannot_read_the_processes_leaves_the_report_to_the_shell() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, "C:/work/app");
        reg.ssh_unread("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work/app");
        assert!(!reg.ssh_watch("a").holds);

        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(moment()));
        reg.report_dir("a", generation, "/srv/app");
        reg.ssh_unread("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work/app");
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv/app")));
    }

    /// A row the watcher doesn't read for an `ssh` takes a report at once: one running the harness it was launched as,
    /// and every row while no watcher runs.
    #[test]
    fn a_row_the_watcher_does_not_read_takes_a_report_at_once() {
        let reg = watched();
        let generation = reg.reserve(
            "a",
            Relaunch {
                agent: Some("claude".into()),
                ..relaunch()
            },
        );
        reg.report_dir("a", generation, "C:/work/app");
        assert_eq!(dir(&reg), "C:/work/app");
        assert!(!reg.ssh_watch("a").holds);

        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, "C:/work/app");
        assert_eq!(dir(&reg), "C:/work/app");
    }

    /// The remote shell's last report can come just before `ssh` exits, with no reading between; the local shell's first
    /// prompt after it can too. They can't be told apart, so neither moves the tab: its directory waits for the local
    /// shell's next report.
    #[test]
    fn a_report_while_ssh_showed_never_moves_the_tab_once_it_is_gone() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(moment()));
        reg.report_dir("a", generation, "C:/remote-looking");
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(row(&reg).ssh, None);
        reg.report_dir("a", generation, "C:/dev");
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/dev");
    }

    /// A row's ssh goes with its process: an exit, a Restart and a Resume, and what it held with it. A reading of a
    /// replaced process changes nothing.
    #[test]
    fn an_exit_restart_or_resume_takes_the_ssh_away() {
        let reg = watched();
        let first = reg.reserve("a", relaunch());
        reg.ssh_seen("a", first, 7, &argv("ssh box"), None, None);
        reg.mark_exited("a", first, 0);
        assert_eq!(row(&reg).ssh, None);
        let (_, _, second) = reg.begin_resume("a").unwrap();
        // An old process's reading.
        reg.ssh_seen("a", first, 7, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, None);
        reg.ssh_seen("a", second, 9, &argv("ssh box"), None, None);
        assert!(row(&reg).ssh.is_some());
        let (_, third) = reg
            .begin_restart("a", None::<stackade_protocol::api::SessionMode>)
            .unwrap();
        assert_eq!(row(&reg).ssh, None);
        reg.report_remote("a", second, remote(RemoteSource::Context, None, "/srv"));
        reg.ssh_gone("a", second, moment());
        // A new process starts its own, though the pid and line are the old one's.
        reg.ssh_seen("a", third, 9, &argv("ssh box"), Some(box_target()), None);
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), None));
    }

    /// #434: a directory the tab's shell attested with its nonce is the tab's at once, on a row the watcher reads too,
    /// and even while the row still shows an `ssh` (the shell's first prompt after it exits). Nothing waits for a reading.
    #[test]
    fn an_attested_directory_is_the_tabs_at_once() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_attested_dir("a", generation, "C:/work/app");
        assert_eq!(dir(&reg), "C:/work/app");
        assert!(!reg.ssh_watch("a").holds);
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(moment()));
        reg.report_attested_dir("a", generation, "C:/work/src");
        assert_eq!(dir(&reg), "C:/work/src");
        assert_eq!(row(&reg).ssh, ssh(None, None));
        // One from a process the tab no longer runs moves nothing.
        reg.report_attested_dir("a", generation + 1, "C:/elsewhere");
        assert_eq!(dir(&reg), "C:/work/src");
    }

    /// #434: in a tab whose shell attests its directory, any other report (OSC 7 of any host, OSC 9;9, OSC 3008) is a
    /// program's: the remote directory of the `ssh` the row shows, else nobody's. It never moves the tab, never waits
    /// for a reading and never asks a WSL distro for its host name.
    #[test]
    fn an_unattested_report_only_feeds_the_ssh_row() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_unattested(
            "a",
            generation,
            remote(RemoteSource::FileUri, Some("devbox"), "/home/me"),
        );
        reg.report_unattested("a", generation, remote(RemoteSource::Unattested, None, r"C:\Users\gee"));
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(row(&reg).ssh, None);
        assert!(!reg.ssh_watch("a").holds);
        reg.set_local_host("a", "devbox");
        reg.report_unattested(
            "a",
            generation,
            remote(RemoteSource::FileUri, Some("devbox"), "/home/me"),
        );
        assert_eq!(dir(&reg), "C:/work");
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(moment()));
        reg.report_unattested("a", generation, remote(RemoteSource::Context, Some("box"), "/srv/app"));
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv/app")));
        reg.report_unattested("a", generation, remote(RemoteSource::Unattested, None, r"C:\Users\gee"));
        assert_eq!(row(&reg).ssh, ssh(None, Some(r"C:\Users\gee")));
        assert_eq!(dir(&reg), "C:/work");
        reg.ssh_gone("a", generation, moment());
        assert_eq!(dir(&reg), "C:/work");
    }

    /// Review finding 1 of #434: a tab keeps #409's rules until its shell first attests a mark, so reports may be held
    /// for the watcher by then. The switch drops them: they were plain reports, anyone's, and from now on only the
    /// shell's attested directory is the tab's. A remote one waiting for the distro's host name goes too.
    #[test]
    fn the_shells_first_attested_mark_drops_the_held_reports() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, "C:/held");
        reg.report_remote(
            "a",
            generation,
            remote(RemoteSource::FileUri, Some("devbox"), "/home/me"),
        );
        assert!(reg.ssh_watch("a").holds);
        reg.shell_attests("a", generation + 1);
        assert!(reg.ssh_watch("a").holds, "another process's switch drops nothing");
        reg.shell_attests("a", generation);
        assert!(!reg.ssh_watch("a").holds);
        // Neither the watcher's next reading nor the distro's name places them.
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(moment()));
        assert_eq!(row(&reg).ssh, ssh(None, None));
        reg.ssh_gone("a", generation, moment());
        reg.set_local_host("a", "devbox");
        assert_eq!(dir(&reg), "C:/work");
    }

    /// #434, as #409's "before the first sighting": a remote shell can report before the watcher first sees its `ssh`.
    /// In a tab whose shell attests its directory, the newest such report from after the `ssh` started is its remote
    /// directory once the row shows it; one from before it started, or from before the shell's attested prompt, is not.
    #[test]
    fn an_unattested_report_before_the_first_sighting_is_the_ssh_rows() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        let started = moment();
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("box"), "/home/gee"));
        reg.report_unattested("a", generation, remote(RemoteSource::Context, Some("box"), "/srv/app"));
        assert_eq!(row(&reg).ssh, None);
        assert!(!reg.ssh_watch("a").holds);
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, Some(started));
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv/app")));
        assert_eq!(dir(&reg), "C:/work");
        reg.ssh_gone("a", generation, moment());

        // A report from before this `ssh` started was another program's.
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("old"), "/old"));
        let started = moment();
        reg.ssh_seen("a", generation, 8, &argv("ssh box"), None, Some(started));
        assert_eq!(row(&reg).ssh, ssh(None, None));
        reg.ssh_gone("a", generation, moment());

        // The shell's attested prompt came between: what came before it was no `ssh`'s.
        let started = moment();
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("old"), "/old"));
        reg.report_attested_dir("a", generation, "C:/work");
        reg.ssh_seen("a", generation, 9, &argv("ssh box"), None, Some(started));
        assert_eq!(row(&reg).ssh, ssh(None, None));
        assert_eq!(dir(&reg), "C:/work");
    }

    /// Review round 2 of #434, in the order real shells send it: bash, zsh, fish and PowerShell print the attested
    /// folder and A first, then their plain folder report, which at the first prompt (not trusted before an attested
    /// C) is a hint. Then `ssh box` runs. Nothing from before the shell's attested C is that `ssh`'s remote directory,
    /// even where its start can't be read (a clock step-back on Windows; always on Linux and macOS).
    #[test]
    fn no_report_from_before_the_shells_attested_command_is_the_ssh_rows() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_attested_dir("a", generation, "C:/work/app");
        reg.report_unattested("a", generation, remote(RemoteSource::Unattested, None, "C:/work/app"));
        // A background program's, at that prompt.
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("old"), "/old"));
        reg.mark("a", Mark::Executed, &away());
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, None));
        assert_eq!(dir(&reg), "C:/work/app");
        reg.ssh_gone("a", generation, moment());

        // What comes after the C is the remote shell's, as before the first sighting.
        reg.report_attested_dir("a", generation, "C:/work/app");
        reg.mark("a", Mark::PromptStart, &away());
        reg.mark("a", Mark::Executed, &away());
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("box"), "/srv/app"));
        reg.ssh_seen("a", generation, 8, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv/app")));
        assert_eq!(dir(&reg), "C:/work/app");
    }

    /// Review round 2 of #434: a shell that never attests a command (PowerShell without PSReadLine, as under a screen
    /// reader) stays at an untrusted prompt, and its plain folder report after each attested one is a hint. One that
    /// names the folder the shell attested is the shell's own, never an `ssh`'s remote directory; any other still is.
    #[test]
    fn a_hint_naming_the_attested_folder_is_never_the_ssh_rows() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_attested_dir("a", generation, r"C:\Users\me");
        reg.report_unattested("a", generation, remote(RemoteSource::Unattested, None, r"C:\Users\me"));
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, None));
        reg.ssh_gone("a", generation, moment());

        reg.report_attested_dir("a", generation, r"C:\Users\me");
        reg.report_unattested("a", generation, remote(RemoteSource::Unattested, None, r"C:\Users\me"));
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("box"), "/home/me"));
        reg.ssh_seen("a", generation, 8, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, Some("/home/me")));
        assert_eq!(dir(&reg), r"C:\Users\me");
    }

    /// Review round 3 of #434: an OSC 7 naming another host is never the local shell's own report, so it is the hint
    /// even when its folder is spelled like the attested one (a tab in `/home/me` runs `ssh box`, whose shell is in its
    /// own `/home/me`). The shell's own plain report, and OSC 3008 (WSL's systemd sends the local folder in it), still
    /// aren't.
    #[test]
    fn another_hosts_report_naming_the_attested_folder_is_still_the_ssh_rows() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_attested_dir("a", generation, "/home/me");
        reg.mark("a", Mark::PromptStart, &away());
        reg.mark("a", Mark::Executed, &away());
        reg.report_unattested("a", generation, remote(RemoteSource::FileUri, Some("box"), "/home/me"));
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, Some("/home/me")));
        reg.ssh_gone("a", generation, moment());

        for source in [RemoteSource::Unattested, RemoteSource::Context] {
            reg.report_attested_dir("a", generation, "/home/me");
            reg.report_unattested("a", generation, remote(source, None, "/home/me"));
            reg.ssh_seen("a", generation, 8, &argv("ssh box"), None, None);
            assert_eq!(row(&reg).ssh, ssh(None, None), "{source:?}");
            reg.ssh_gone("a", generation, moment());
        }
    }

    /// Review round 4 of #434: recent Ubuntu remotes send OSC 3008 and no OSC 7. One whose `hostname=` names another
    /// machine is the remote's, so it stays the hint even when its `cwd` is spelled like the attested folder. One naming
    /// this PC (the local systemd's, at every prompt) is still the shell side's and feeds nothing.
    #[test]
    fn another_hosts_context_naming_the_attested_folder_is_still_the_ssh_rows() {
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_attested_dir("a", generation, "/home/me");
        reg.mark("a", Mark::PromptStart, &away());
        reg.mark("a", Mark::Executed, &away());
        reg.report_unattested("a", generation, remote(RemoteSource::Context, Some("box"), "/home/me"));
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, Some("/home/me")));
        reg.ssh_gone("a", generation, moment());

        reg.report_attested_dir("a", generation, "/home/me");
        reg.report_unattested(
            "a",
            generation,
            remote(RemoteSource::Context, Some("localhost"), "/home/me"),
        );
        reg.ssh_seen("a", generation, 8, &argv("ssh box"), None, None);
        assert_eq!(row(&reg).ssh, ssh(None, None));
    }

    /// #651, the owner's ruling 32 of 2026-12-09 (3.2): the host name of the tab's own WSL distro is this PC here too, in an
    /// OSC 7 and in an OSC 3008 (its systemd's, which comes after the attested C): one naming the folder the shell attested
    /// is no `ssh`'s remote directory. Another host's still is, and another tab knows nothing of the name.
    #[test]
    fn the_tabs_own_distro_naming_the_attested_folder_is_never_the_ssh_rows() {
        for source in [RemoteSource::Context, RemoteSource::FileUri] {
            let hint_of = |known: bool, host: &str| {
                let reg = watched();
                let generation = reg.reserve("a", relaunch());
                if known {
                    reg.set_local_host("a", "devbox");
                }
                reg.report_attested_dir("a", generation, "/home/me");
                reg.mark("a", Mark::PromptStart, &away());
                reg.mark("a", Mark::Executed, &away());
                reg.report_unattested("a", generation, remote(source, Some(host), "/home/me"));
                reg.ssh_seen("a", generation, 7, &argv("ssh box"), None, None);
                row(&reg).ssh
            };
            assert_eq!(hint_of(true, "DevBox"), ssh(None, None), "{source:?}");
            assert_eq!(hint_of(true, "box"), ssh(None, Some("/home/me")), "{source:?}");
            assert_eq!(hint_of(false, "devbox"), ssh(None, Some("/home/me")), "{source:?}");
        }
    }

    /// The owner's ruling of 2026-12-08: a WSL distro's own host name is this PC for its tab, and for no other. Only an
    /// OSC 7 says so: OSC 3008 is always remote. A report that came before the name was known counts once it is.
    #[test]
    fn a_wsl_distros_own_host_name_is_local_for_its_tab_only() {
        let reg = Registry::new();
        let wsl = reg.reserve("wsl", relaunch());
        let other = reg.reserve("other", relaunch());
        // An OSC 3008 asks nothing; the first OSC 7 from an unknown host asks for the tab's own name, once.
        assert!(!reg.report_remote("wsl", wsl, remote(RemoteSource::Context, Some("devbox"), "/x")));
        assert!(reg.report_remote("wsl", wsl, remote(RemoteSource::FileUri, Some("devbox"), "/x")));
        assert!(!reg.report_remote("wsl", wsl, remote(RemoteSource::FileUri, Some("devbox"), "/home/me")));
        assert_eq!(dir(&reg), "C:/work");
        reg.set_local_host("wsl", "devbox");
        assert_eq!(dir(&reg), "/home/me");
        reg.report_remote(
            "wsl",
            wsl,
            remote(RemoteSource::FileUri, Some("DevBox"), "/home/me/src"),
        );
        assert_eq!(dir(&reg), "/home/me/src");
        reg.report_remote("wsl", wsl, remote(RemoteSource::Context, Some("devbox"), "/tmp"));
        reg.report_remote("wsl", wsl, remote(RemoteSource::FileUri, Some("elsewhere"), "/tmp"));
        assert_eq!(dir(&reg), "/home/me/src");
        reg.report_remote(
            "other",
            other,
            remote(RemoteSource::FileUri, Some("devbox"), "/home/me"),
        );
        assert_eq!(reg.current_dir("other").as_deref(), Some("C:/work"));
        // A local report that came after the unplaced one wins: it is not applied late.
        let reg = Registry::new();
        let wsl = reg.reserve("wsl", relaunch());
        reg.report_remote("wsl", wsl, remote(RemoteSource::FileUri, Some("devbox"), "/home/me"));
        reg.report_dir("wsl", wsl, "/mnt/c/work");
        reg.set_local_host("wsl", "devbox");
        assert_eq!(dir(&reg), "/mnt/c/work");
        // Where the watcher reads the tab, its own distro's report waits for a reading like any other.
        let reg = watched();
        let wsl = reg.reserve("wsl", relaunch());
        reg.set_local_host("wsl", "devbox");
        reg.report_remote("wsl", wsl, remote(RemoteSource::FileUri, Some("devbox"), "/home/me"));
        assert_eq!(dir(&reg), "C:/work");
        reg.ssh_gone("wsl", wsl, moment());
        assert_eq!(dir(&reg), "/home/me");
    }
}
