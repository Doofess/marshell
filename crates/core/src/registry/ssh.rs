//! A tab's `ssh`: the one the foreground watcher sees in front of its shell, the machine it reaches and the remote
//! shell's directory (`SessionInfo::ssh`). While it is there, every directory report is the remote shell's: an OSC 3008,
//! an OSC 7 from another host, and an OSC 9;9 or a local-looking OSC 7 too, which never move the tab's current
//! directory. Everything here runs under the registry's lock.

use super::{Entry, Registry};
use crate::pty::{RemoteReport, RemoteSource};
use marshell_protocol::api::{SessionState, SshInfo, SshTarget};

/// What the registry keeps beside a row's `ssh` and its directory reports. Not serialized; nothing of it is saved.
#[derive(Debug, Default)]
pub(super) struct SshTrack {
    /// The `ssh` in front of the shell, as the watcher last saw it: its pid and command line. Its target is resolved
    /// once for each.
    process: Option<(u32, Vec<String>)>,
    /// A local-looking report (`Registry::report_dir`) that came while `ssh` was in front, after the watcher's last
    /// reading that still saw it, with its number: if the next reading finds `ssh` gone, it was the local shell's own
    /// prompt, the first after `ssh` exited, and the shell is there.
    held: Option<(u64, String)>,
    /// The number of the last directory report.
    seq: u64,
    /// From the shell's Executed mark to the end of that command: the shell side's directory when it started, and the
    /// newest directory reported since. The shell itself reports only at its prompt, so what came meanwhile came from
    /// what the command runs: when the watcher first sees an `ssh` there, it was the remote shell's.
    command: Option<CommandReports>,
    /// The host name of the tab's own WSL distro, when it has one of its own (`[network] hostname` in `wsl.conf`): an
    /// OSC 7 naming it is this tab's local directory (the owner's ruling of 2026-12-08). Kept for the tab's life.
    local_host: Option<String>,
    /// The last OSC 7 from a host that isn't this PC, while `local_host` isn't known yet: the host and the directory.
    unplaced: Option<(String, String)>,
    /// The tab's own host name was asked for (`Registry::report_remote`): it is asked once.
    host_asked: bool,
}

#[derive(Debug)]
struct CommandReports {
    shell_dir: String,
    latest: Option<String>,
}

impl Entry {
    /// A directory a report from this process gave, as a local one: the shell side's directory, unless an `ssh` is in
    /// front, whose remote shell it then came from. True when the row changed.
    pub(super) fn take_dir_report(&mut self, dir: &str) -> bool {
        self.ssh.seq += 1;
        self.ssh.unplaced = None;
        if let Some(command) = &mut self.ssh.command {
            command.latest = Some(dir.to_string());
        }
        if self.info.ssh.is_some() {
            self.ssh.held = Some((self.ssh.seq, dir.to_string()));
            return self.remote_directory(dir);
        }
        self.follow_shell(dir)
    }

    /// A report that says it came from another machine. An OSC 7 naming the tab's own WSL distro is a local one; any
    /// other is the `ssh`'s remote shell's, or nobody's while no `ssh` is in front (WSL's systemd sends OSC 3008 at every
    /// prompt). Returns whether the row changed, and whether the tab's own host name is to be asked for now: the first
    /// time an OSC 7 comes from a host it doesn't know.
    pub(super) fn take_remote_report(&mut self, report: RemoteReport) -> (bool, bool) {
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
                    self.dir_generation = Some(self.generation);
                    return (self.take_dir_report(&directory), false);
                }
                None if self.info.ssh.is_none() => {
                    self.ssh.unplaced = Some((host, directory.clone()));
                    ask = !std::mem::replace(&mut self.ssh.host_asked, true);
                }
                _ => {}
            }
        }
        if let Some(command) = &mut self.ssh.command {
            command.latest = Some(directory.clone());
        }
        (self.remote_directory(&directory), ask)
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

    /// The shell said a command started (`Some`) or ended (`None`): the window in which a report came from what it runs.
    pub(super) fn command_window(&mut self, started: bool) {
        self.ssh.command = started.then(|| CommandReports {
            shell_dir: self.shell_dir.clone(),
            latest: None,
        });
    }

    /// The watcher sees the `ssh` `(pid, argv)` in front of the shell. A new one starts the row's `ssh`, and takes the
    /// reports of the command it runs in, from before the watcher saw it, as its remote shell's. For the one already
    /// there, a held report that came before the reading (`read_after`) was its remote shell's too. Returns whether the
    /// `ssh` is new (so its target is to be resolved), and whether the row changed.
    fn ssh_starts(&mut self, pid: u32, argv: &[String], read_after: u64) -> (bool, bool) {
        if self.ssh.process.as_ref().is_some_and(|(p, a)| *p == pid && a == argv) {
            if self.ssh.held.as_ref().is_some_and(|(seq, _)| *seq <= read_after) {
                self.ssh.held = None;
            }
            return (false, false);
        }
        self.ssh.process = Some((pid, argv.to_vec()));
        self.ssh.held = None;
        let mut directory = None;
        let mut changed = false;
        if let Some(command) = &mut self.ssh.command
            && let Some(latest) = command.latest.take()
        {
            directory = Some(latest);
            let before = command.shell_dir.clone();
            changed |= self.follow_shell(&before);
        }
        let next = Some(SshInfo {
            target: None,
            directory,
        });
        changed |= self.info.ssh != next;
        self.info.ssh = next;
        (true, changed)
    }

    /// The watcher no longer sees an `ssh` in front of the shell: the row's `ssh` goes, and a report held since its last
    /// sighting is the local shell's. True when the row changed.
    /// A reading with none in front of the shell comes every second: the command's reports and an unplaced one stay.
    fn ssh_ends(&mut self) -> bool {
        self.ssh.process = None;
        let held = self.ssh.held.take();
        let mut changed = self.info.ssh.take().is_some();
        if let Some((_, dir)) = held {
            changed |= self.follow_shell(&dir);
        }
        changed
    }

    /// Forgets the `ssh` and the reports around it: the tab's process ended, or a new one starts. True when the row
    /// changed.
    pub(super) fn drop_ssh(&mut self) -> bool {
        self.ssh.command = None;
        self.ssh.unplaced = None;
        self.ssh_ends_quietly()
    }

    fn ssh_ends_quietly(&mut self) -> bool {
        self.ssh.process = None;
        self.ssh.held = None;
        self.info.ssh.take().is_some()
    }
}

impl Registry {
    /// The number of the tab's last directory report, while its row shows an `ssh`: the watcher reads it before it reads
    /// the processes, and reads the row's processes even at its prompt (a remote shell's own prompt marks reach it).
    /// None for a row without one.
    pub fn ssh_watch(&self, tab_id: &str) -> Option<u64> {
        let state = self.state.lock().unwrap();
        let entry = state.open.iter().find(|e| e.info.tab_id == tab_id)?;
        entry.info.ssh.as_ref().map(|_| entry.ssh.seq)
    }

    /// The watcher sees the `ssh` `(pid, argv)` in front of the shell of the tab's process `generation`, in a reading
    /// taken after report number `read_after` (`ssh_watch`). Applied only to a Running row of that generation. Returns
    /// true when this `ssh` is new to the row, so its target is to be resolved (once: a second sighting returns false).
    /// Broadcasts on a change.
    pub fn ssh_seen(&self, tab_id: &str, generation: u64, pid: u32, argv: &[String], read_after: u64) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(entry) = running(&mut state.open, tab_id, generation) else {
            return false;
        };
        let (new, changed) = entry.ssh_starts(pid, argv, read_after);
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

    /// A reading of the tab's process `generation` found no `ssh` in front of its shell (or a harness in front of it).
    /// Broadcasts on a change.
    pub fn ssh_gone(&self, tab_id: &str, generation: u64) {
        let mut state = self.state.lock().unwrap();
        if let Some(entry) = running(&mut state.open, tab_id, generation)
            && entry.ssh_ends()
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
        let (changed, ask) = entry.take_remote_report(report);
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

    /// Story 27 and 32: while ssh runs, every directory report is the remote shell's, and the tab's own current
    /// directory stays; once it leaves, the row says so and the shell's reports count again.
    #[test]
    fn while_ssh_is_in_front_every_report_is_the_remote_shells() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        assert_eq!(reg.ssh_watch("a"), None);
        assert!(reg.ssh_seen("a", generation, 7, &argv("ssh me@box"), 0));
        assert_eq!(row(&reg).ssh, ssh(None, None));
        // Its target is resolved once: a second sighting of the same process asks nothing.
        assert!(!reg.ssh_seen("a", generation, 7, &argv("ssh me@box"), 0));
        reg.ssh_resolved("a", generation, 7, Some(box_target()));
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), None));
        // OSC 3008, an OSC 7 from another host, and an OSC 9;9 or a local-looking OSC 7 alike.
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv/app"));
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some("/srv/app")));
        reg.report_remote("a", generation, remote(RemoteSource::FileUri, Some("box"), "/home/me"));
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some("/home/me")));
        reg.report_dir("a", generation, r"C:\Users\me");
        assert_eq!(row(&reg).ssh, ssh(Some(box_target()), Some(r"C:\Users\me")));
        assert_eq!(dir(&reg), "C:/work");
        // A target resolved for another process, or another generation, is not this one's.
        reg.ssh_resolved("a", generation, 8, None);
        reg.ssh_resolved("a", generation + 1, 7, None);
        assert_eq!(row(&reg).ssh.unwrap().target, Some(box_target()));

        let read_after = reg.ssh_watch("a").unwrap();
        assert!(!reg.ssh_seen("a", generation, 7, &argv("ssh me@box"), read_after));
        reg.ssh_gone("a", generation);
        assert_eq!(row(&reg).ssh, None);
        assert_eq!(reg.ssh_watch("a"), None);
        assert_eq!(
            dir(&reg),
            "C:/work",
            "a report the last reading saw ssh after was remote"
        );
        reg.report_dir("a", generation, "C:/work/src");
        assert_eq!(dir(&reg), "C:/work/src");
    }

    /// A remote report with no ssh in front is nobody's: WSL's systemd sends OSC 3008 at every prompt, and an `ssh` typed
    /// in a WSL shell can't be seen.
    #[test]
    fn a_remote_report_without_ssh_moves_nothing_and_shows_nothing() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv"));
        reg.report_remote("a", generation, remote(RemoteSource::FileUri, Some("box"), "/srv"));
        assert_eq!(dir(&reg), "C:/work");
        assert_eq!(row(&reg).ssh, None);
    }

    /// The remote shell can draw its prompt before the watcher's next reading. What came in the command that started the
    /// `ssh`, before the watcher saw it, was its remote shell's: the tab's directory goes back to where the command began.
    #[test]
    fn reports_from_before_the_first_sighting_in_its_command_are_the_remote_shells() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        reg.report_dir("a", generation, "C:/work/app");
        reg.mark("a", Mark::Executed, &away());
        reg.report_dir("a", generation, "/home/me");
        assert_eq!(dir(&reg), "/home/me");
        // A reading that came before `ssh` started finds none, and that keeps what the command reported.
        reg.ssh_gone("a", generation);
        assert!(reg.ssh_seen("a", generation, 7, &argv("ssh box"), 0));
        assert_eq!(dir(&reg), "C:/work/app");
        assert_eq!(row(&reg).ssh, ssh(None, Some("/home/me")));

        // A remote report before the sighting counts the same way.
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        reg.mark("a", Mark::Executed, &away());
        reg.report_remote("a", generation, remote(RemoteSource::Context, Some("box"), "/srv"));
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), 0);
        assert_eq!(row(&reg).ssh, ssh(None, Some("/srv")));
        assert_eq!(dir(&reg), "C:/work");

        // A report from an earlier command is the shell's own.
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        reg.mark("a", Mark::Executed, &away());
        reg.mark("a", Mark::PromptStart, &away());
        reg.report_dir("a", generation, "C:/work/src");
        reg.mark("a", Mark::Executed, &away());
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), 0);
        assert_eq!(dir(&reg), "C:/work/src");
        assert_eq!(row(&reg).ssh, ssh(None, None));
    }

    /// `Set-Location C:\dev; ssh box`: after ssh exits, the local prompt reports `C:\dev` before the watcher's next
    /// reading. That report, the last one after a reading that still saw ssh, is the shell's once ssh is found gone.
    #[test]
    fn the_local_prompts_report_after_ssh_exits_moves_the_tab() {
        let reg = Registry::new();
        let generation = reg.reserve("a", relaunch());
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), 0);
        reg.report_dir("a", generation, "C:/remote-looking");
        let read_after = reg.ssh_watch("a").unwrap();
        reg.ssh_seen("a", generation, 7, &argv("ssh box"), read_after);
        // ssh exits; the local shell reports where it is.
        reg.report_dir("a", generation, "C:/dev");
        assert_eq!(dir(&reg), "C:/work");
        reg.ssh_gone("a", generation);
        assert_eq!(dir(&reg), "C:/dev");
        assert_eq!(row(&reg).ssh, None);
    }

    /// A row's ssh goes with its process: an exit, a Restart and a Resume. A reading of a replaced process changes
    /// nothing.
    #[test]
    fn an_exit_restart_or_resume_takes_the_ssh_away() {
        let reg = Registry::new();
        let first = reg.reserve("a", relaunch());
        reg.ssh_seen("a", first, 7, &argv("ssh box"), 0);
        reg.mark_exited("a", first, 0);
        assert_eq!(row(&reg).ssh, None);
        let (_, _, second) = reg.begin_resume("a").unwrap();
        assert!(
            !reg.ssh_seen("a", first, 7, &argv("ssh box"), 0),
            "an old process's reading"
        );
        assert_eq!(row(&reg).ssh, None);
        reg.ssh_seen("a", second, 9, &argv("ssh box"), 0);
        assert!(row(&reg).ssh.is_some());
        let (_, third) = reg
            .begin_restart("a", None::<marshell_protocol::api::SessionMode>)
            .unwrap();
        assert_eq!(row(&reg).ssh, None);
        reg.report_remote("a", second, remote(RemoteSource::Context, None, "/srv"));
        reg.ssh_gone("a", second);
        assert!(
            reg.ssh_seen("a", third, 9, &argv("ssh box"), 0),
            "a new process starts its own"
        );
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
    }
}
