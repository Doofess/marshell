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
use marshell_protocol::api::{SessionState, SshInfo, SshTarget};
use std::collections::VecDeque;
use std::time::SystemTime;

/// More reports than come between two readings of the watcher, which a held report wakes.
const MAX_HELD: usize = 32;

/// What the registry keeps beside a row's `ssh` and its directory reports. Not serialized; nothing of it is saved.
#[derive(Debug, Default)]
pub(super) struct SshTrack {
    /// The `ssh` in front of the shell, as the watcher last saw it: its pid and command line. Its target is resolved
    /// once for each.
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
}

/// A directory report waiting for the watcher's reading.
#[derive(Debug)]
struct Held {
    /// When it reached the registry: after the bytes that carried it left the process that printed them.
    at: SystemTime,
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

    fn hold(&mut self, directory: &str, local: bool) {
        if self.ssh.held.len() == MAX_HELD {
            self.ssh.held.pop_front();
        }
        self.ssh.held.push_back(Held {
            at: SystemTime::now(),
            directory: directory.to_string(),
            local,
        });
    }

    /// The newest held report that came before `until` and says it is this PC's: the shell's own directory, once a
    /// reading has placed it. Every held report before `until` is dropped. True when the row changed.
    fn place_before(&mut self, until: SystemTime) -> bool {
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

    /// The watcher sees the `ssh` `(pid, argv)`, started at `started` (None where that can't be read), in front of the
    /// shell. A new one starts the row's `ssh`: the held reports from before it started are the shell's, the newest of
    /// the rest its remote shell's directory (all of them when its start is unknown). Returns whether the `ssh` is new
    /// (so its target is to be resolved), and whether the row changed.
    fn ssh_starts(&mut self, pid: u32, argv: &[String], started: Option<SystemTime>) -> (bool, bool) {
        if self.ssh.process.as_ref().is_some_and(|(p, a)| *p == pid && a == argv) {
            return (false, false);
        }
        self.ssh.process = Some((pid, argv.to_vec()));
        let mut changed = started.is_some_and(|started| self.place_before(started));
        let directory = self.ssh.held.drain(..).next_back().map(|held| held.directory);
        let next = Some(SshInfo {
            target: None,
            directory,
        });
        changed |= self.info.ssh != next;
        self.info.ssh = next;
        (true, changed)
    }

    /// A reading started at `read_from` found no `ssh` in front of the shell: the row's `ssh` goes, and what was held
    /// from before the reading was the shell's own. A report that came during it waits for the next. True when the row
    /// changed.
    fn ssh_ends(&mut self, read_from: SystemTime) -> bool {
        self.ssh.process = None;
        let shown = self.info.ssh.take().is_some();
        self.place_before(read_from) | shown
    }

    /// A reading started at `read_from` couldn't read the processes at all. With no `ssh` shown, what was held from
    /// before it is the shell's own, as every report was before the watcher placed them: a tab Marshell can't see into
    /// keeps following `cd`. A shown `ssh` stays, and so does what it was given. True when the row changed.
    fn ssh_unread(&mut self, read_from: SystemTime) -> bool {
        self.info.ssh.is_none() && self.place_before(read_from)
    }

    /// Forgets the `ssh` and the reports around it: the tab's process ended, or a new one starts. True when the row
    /// changed.
    pub(super) fn drop_ssh(&mut self) -> bool {
        self.ssh.process = None;
        self.ssh.held.clear();
        self.ssh.unplaced = None;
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

    /// The watcher sees the `ssh` `(pid, argv)`, which started at `started`, in front of the shell of the tab's process
    /// `generation`. Applied only to a Running row of that generation. Returns true when this `ssh` is new to the row, so
    /// its target is to be resolved (once: a second sighting returns false). Broadcasts on a change.
    pub fn ssh_seen(
        &self,
        tab_id: &str,
        generation: u64,
        pid: u32,
        argv: &[String],
        started: Option<SystemTime>,
    ) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = running(&mut state.open, tab_id, generation) else {
            return false;
        };
        let (new, changed) = entry.ssh_starts(pid, argv, started);
        if changed {
            self.tx.send_replace(state.snapshot());
        }
        new
    }

    /// The target of the `ssh` `pid` was resolved: the row shows it, if that `ssh` is still the row's. Broadcasts on a
    /// change.
    pub fn ssh_resolved(&self, tab_id: &str, generation: u64, pid: u32, target: Option<SshTarget>) {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = running(&mut state.open, tab_id, generation) else {
            return;
        };
        if entry.ssh.process.as_ref().is_none_or(|(p, _)| *p != pid) {
            return;
        }
        if let Some(ssh) = &mut entry.info.ssh
            && ssh.target != target
        {
            ssh.target = target;
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A reading of the tab's process `generation`, started at `read_from`, found no `ssh` in front of its shell (or a
    /// harness in front of it). Broadcasts on a change.
    pub fn ssh_gone(&self, tab_id: &str, generation: u64, read_from: SystemTime) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = running(&mut state.open, tab_id, generation)
            && entry.ssh_ends(read_from)
        {
            self.tx.send_replace(state.snapshot());
        }
    }

    /// A reading of the tab's process `generation`, started at `read_from`, couldn't read its processes (they are gone,
    /// or can't be opened, or the platform keeps no chain): `Entry::ssh_unread`. Broadcasts on a change.
    pub fn ssh_unread(&self, tab_id: &str, generation: u64, read_from: SystemTime) {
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
    use marshell_protocol::api::UiView;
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
        }
    }

    fn row(reg: &Registry) -> marshell_protocol::api::SessionInfo {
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

    /// Now, a moment after whatever came before, so the order of two events is never a tie.
    fn moment() -> SystemTime {
        std::thread::sleep(Duration::from_millis(3));
        let now = SystemTime::now();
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
        assert!(reg.ssh_seen("a", generation, 7, &argv("ssh me@box"), Some(moment())));
        assert_eq!(row(&reg).ssh, ssh(None, None));
        // Its target is resolved once: a second sighting of the same process asks nothing.
        assert!(!reg.ssh_seen("a", generation, 7, &argv("ssh me@box"), Some(moment())));
        reg.ssh_resolved("a", generation, 7, Some(box_target()));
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
        // A target resolved for another process, or another generation, is not this one's.
        reg.ssh_resolved("a", generation, 8, None);
        reg.ssh_resolved("a", generation + 1, 7, None);
        assert_eq!(row(&reg).ssh.unwrap().target, Some(box_target()));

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
        let before = reg.snapshot();
        reg.report_dir("a", generation, r"C:\Users\admin\proj");
        assert_eq!(reg.snapshot(), before, "nothing is applied or broadcast yet");
        assert!(reg.ssh_watch("a").holds);
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), Some(SystemTime::UNIX_EPOCH));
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
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), Some(started));
        assert_eq!(dir(&reg), r"C:\proj");
        assert_eq!(row(&reg).ssh, ssh(None, None));

        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, r"C:\proj");
        let started = moment();
        reg.report_dir("a", generation, r"C:\Users\gee");
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv/app"));
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), Some(started));
        assert_eq!(dir(&reg), r"C:\proj");
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv/app")));

        // Where a process's start can't be read, every held report is the remote shell's: none moves the tab.
        let reg = watched();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, r"C:\proj");
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), None);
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
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), Some(started));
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

        reg.ssh_seen("a", generation, 7, &argv("ssh box"), Some(moment()));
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
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), Some(moment()));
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
        reg.ssh_seen("a", first, 7, &argv("ssh box"), None);
        reg.mark_exited("a", first, 0);
        assert_eq!(row(&reg).ssh, None);
        let (_, _, second) = reg.begin_resume("a").unwrap();
        assert!(
            !reg.ssh_seen("a", first, 7, &argv("ssh box"), None),
            "an old process's reading"
        );
        assert_eq!(row(&reg).ssh, None);
        reg.ssh_seen("a", second, 9, &argv("ssh box"), None);
        assert!(row(&reg).ssh.is_some());
        let (_, third) = reg
            .begin_restart("a", None::<marshell_protocol::api::SessionMode>)
            .unwrap();
        assert_eq!(row(&reg).ssh, None);
        reg.report_remote("a", second, remote(RemoteSource::Context, None, "/srv"));
        reg.ssh_gone("a", second, moment());
        assert!(
            reg.ssh_seen("a", third, 9, &argv("ssh box"), None),
            "a new process starts its own"
        );
        assert_eq!(row(&reg).ssh, ssh(None, None));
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
