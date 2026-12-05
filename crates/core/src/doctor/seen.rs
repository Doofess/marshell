//! What one run of the checks read, as each file's size and last-write time, so a request during the run can tell
//! whether a file changed since the run read it (#309). Opening the Doctor or Run again joins a run only when nothing
//! it read changed; otherwise one more run follows it.
//!
//! The run takes the stamps after its reads, when it knows every path. A file written after the run started may have
//! changed after the run read it, so a stamp whose time is that late is unsure, and an unsure set reads as changed.
//! As it starts, a run stamps again the files the run before it read (`ReadFiles::again`): a file whose stamp is the
//! same at the start and after the reads hasn't changed since the run started, however late its time. Apply, Undo and
//! Keep my file write just before the run they start, and without this every request joined to that run ran again.
//!
//! A file on a network share or a mapped network drive is never stamped: touching a WSL distro's share starts a stopped
//! distro, and another share can stall when it is offline. A request during a run joins it whatever happened to such a file.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

/// How far before the run's start a file's time still counts as late. A file's time comes from a coarser clock than
/// the run's (NTFS's tick, a FAT volume's two seconds, a WSL distro's own clock), so a write just after the start can
/// carry a time just before it. Too wide a margin costs one more run; too narrow, a stale report.
pub const MARGIN: Duration = Duration::from_secs(2);

/// One file as a stamp saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Seen {
    /// Not there, or not readable: either way the run read nothing from it.
    Missing,
    There {
        len: u64,
        modified: Option<SystemTime>,
    },
}

fn seen(path: &std::path::Path) -> Seen {
    match std::fs::metadata(path) {
        Ok(m) => Seen::There {
            len: m.len(),
            modified: m.modified().ok(),
        },
        Err(_) => Seen::Missing,
    }
}

/// A local verbatim path (`\\?\C:\dir`) as its plain path (`C:\dir`), as `projects::canonical` gives it; any other path
/// as it is, so a verbatim share (`\\?\UNC\..`) stays refused.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if drive_letter(std::path::Path::new(rest)).is_some() => PathBuf::from(rest),
        _ => path,
    }
}

/// The upper-case drive letter a path starts with (`C:`), if it starts with one.
fn drive_letter(path: &std::path::Path) -> Option<char> {
    let text = path.to_string_lossy();
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), Some(':')) if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase()),
        _ => None,
    }
}

/// Whether a drive letter names a network drive. Asks for the drive's type only, which reads no share: a mapped drive
/// whose share is offline answers at once.
#[cfg(windows)]
fn drive_is_remote(letter: char) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    // DRIVE_REMOTE, from winbase.h.
    const DRIVE_REMOTE: u32 = 4;
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
    // SAFETY: `root` is a NUL-terminated UTF-16 string that outlives the call.
    unsafe { GetDriveTypeW(root.as_ptr()) == DRIVE_REMOTE }
}

#[cfg(not(windows))]
fn drive_is_remote(_letter: char) -> bool {
    false
}

/// The files one run read, with what each was when the run stamped it.
#[derive(Debug, Clone, Default)]
pub struct ReadFiles {
    files: Vec<(PathBuf, Seen)>,
    /// A file was written after the run started (less `MARGIN`): it may have changed after the run read it.
    unsure: bool,
}

/// The files the run before read, stamped again as a run starts, before it reads anything.
#[derive(Debug, Clone, Default)]
pub struct AtStart(Vec<(PathBuf, Seen)>);

impl AtStart {
    fn was(&self, path: &std::path::Path) -> Option<&Seen> {
        self.0.iter().find(|(p, _)| p == path).map(|(_, s)| s)
    }
}

impl ReadFiles {
    /// Stamps `paths` now, for a run that started reading at `started` after stamping `at_start`. Each path is stamped
    /// once. A file whose time is late is unsure unless its stamp is the same as at the start. Reads metadata, so
    /// callers are off the async threads.
    pub fn stamp(paths: impl IntoIterator<Item = PathBuf>, started: SystemTime, at_start: &AtStart) -> ReadFiles {
        Self::stamp_with(paths, started, at_start, &seen)
    }

    fn stamp_with(
        paths: impl IntoIterator<Item = PathBuf>,
        started: SystemTime,
        at_start: &AtStart,
        look: &dyn Fn(&std::path::Path) -> Seen,
    ) -> ReadFiles {
        Self::stamp_on(paths, started, at_start, look, &drive_is_remote)
    }

    /// `drive_is_remote` answers for an upper-case drive letter; each letter is asked once per stamp. Paths are kept by
    /// their plain spelling (`plain`).
    fn stamp_on(
        paths: impl IntoIterator<Item = PathBuf>,
        started: SystemTime,
        at_start: &AtStart,
        look: &dyn Fn(&std::path::Path) -> Seen,
        drive_is_remote: &dyn Fn(char) -> bool,
    ) -> ReadFiles {
        let since = started.checked_sub(MARGIN).unwrap_or(started);
        // No UNC or device path is stamped, by the guard the instruction files' reader uses (`server::refused`). A
        // distro's file, in any spelling of its share: touching `\\wsl.localhost` or `\\wsl$` starts the distro, and the
        // next run re-stamps before it asks which distros run (PLAN.md, slice 7a decisions 7 and 47). A project on
        // another network share: `metadata` can stall on a share that is offline, at every request during a run
        // (pre-merge review of #327). A file on a mapped network drive (`Z:\` on a share) likewise, round 2.
        // `again` and `changed` look only at what is stamped here. So a request during a run joins it even when such a
        // file was edited since the run read it; the next run reads the edit. A local verbatim path is stamped by its
        // plain path first, since the guard refuses every `\\?\` path (round 3).
        let mut remote: Vec<(char, bool)> = Vec::new();
        let mut on_remote_drive = |p: &std::path::Path| {
            let Some(letter) = drive_letter(p) else {
                return false;
            };
            if let Some((_, is)) = remote.iter().find(|(l, _)| *l == letter) {
                return *is;
            }
            let is = drive_is_remote(letter);
            remote.push((letter, is));
            is
        };
        let mut paths: Vec<PathBuf> = paths
            .into_iter()
            .map(plain)
            .filter(|p| {
                !p.as_os_str().is_empty() && !crate::server::refused(&p.to_string_lossy()) && !on_remote_drive(p)
            })
            .collect();
        paths.sort();
        paths.dedup();
        let files: Vec<(PathBuf, Seen)> = paths
            .into_iter()
            .map(|p| {
                let s = look(&p);
                (p, s)
            })
            .collect();
        let unsure = files.iter().any(|(path, s)| {
            matches!(s, Seen::There { modified: Some(t), .. } if *t >= since) && at_start.was(path) != Some(s)
        });
        ReadFiles { files, unsure }
    }

    /// The files this run read, stamped again now: what the next run starts from. Reads metadata, so callers are off
    /// the async threads.
    pub fn again(&self) -> AtStart {
        self.again_with(&seen)
    }

    fn again_with(&self, look: &dyn Fn(&std::path::Path) -> Seen) -> AtStart {
        AtStart(self.files.iter().map(|(p, _)| (p.clone(), look(p))).collect())
    }

    /// What a run whose stamps couldn't be taken leaves: every request reads it as changed.
    pub fn unknown() -> ReadFiles {
        ReadFiles {
            files: Vec::new(),
            unsure: true,
        }
    }

    /// A file may have been written after the run started, before the stamps were taken.
    pub fn unsure(&self) -> bool {
        self.unsure
    }

    /// Some file may have changed since the run read it: a stamp was unsure, or a file's size or time differs now, or
    /// it is gone, or it is there and wasn't. Reads metadata, so callers are off the async threads.
    pub fn changed(&self) -> bool {
        self.changed_with(&seen)
    }

    fn changed_with(&self, look: &dyn Fn(&std::path::Path) -> Seen) -> bool {
        self.unsure || self.files.iter().any(|(path, was)| look(path) != *was)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file last written a minute ago.
    fn old_file(path: &std::path::Path, text: &str) {
        std::fs::write(path, text).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() - Duration::from_secs(60)).unwrap();
    }

    #[test]
    fn nothing_changed_reads_as_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        old_file(&file, "{}");
        let read = ReadFiles::stamp(
            [file, dir.path().join("gone.json")],
            SystemTime::now(),
            &AtStart::default(),
        );
        assert!(!read.unsure());
        assert!(!read.changed());
    }

    // Review of #309: Undo wrote the file just before the run started, and the run read it as maybe changed after.
    #[test]
    fn a_late_file_the_same_as_when_the_run_started_is_sure() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        old_file(&file, "{}");
        let before = ReadFiles::stamp([file.clone()], SystemTime::now(), &AtStart::default());
        std::fs::write(&file, "{\"undone\": true}").unwrap();
        let started = SystemTime::now();
        let at_start = before.again();
        let read = ReadFiles::stamp([file.clone()], started, &at_start);
        assert!(!read.unsure());
        assert!(!read.changed());

        // Written again after the run started: unsure.
        std::fs::write(&file, "{\"undone\": false}").unwrap();
        let read = ReadFiles::stamp([file], started, &at_start);
        assert!(read.unsure());
    }

    #[test]
    fn a_file_rewritten_with_an_old_time_reads_as_changed_by_its_size() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        old_file(&file, "{}");
        let read = ReadFiles::stamp([file.clone()], SystemTime::now(), &AtStart::default());
        old_file(&file, "{\"a\": 1}");
        assert!(read.changed());
    }

    #[test]
    fn a_file_that_appeared_or_went_reads_as_changed() {
        let dir = tempfile::tempdir().unwrap();
        let (new, gone) = (dir.path().join("new.json"), dir.path().join("gone.json"));
        old_file(&gone, "{}");
        let read = ReadFiles::stamp([new.clone()], SystemTime::now(), &AtStart::default());
        old_file(&new, "{}");
        assert!(read.changed());
        let read = ReadFiles::stamp([gone.clone()], SystemTime::now(), &AtStart::default());
        std::fs::remove_file(&gone).unwrap();
        assert!(read.changed());
    }

    // Review of #309: a run stamped again the files the run before read, `\\wsl.localhost\..` paths among them, before
    // the Doctor asked which distros run. Touching a distro's share starts it (PLAN.md, slice 7a decisions 7 and 47).
    #[test]
    fn a_distros_share_path_is_never_looked_at() {
        let shares = [
            r"\\wsl.localhost\Ubuntu\home\me\.claude\settings.json",
            r"\\wsl$\Ubuntu\home\me\.codex\config.toml",
            r"\\WSL$\ubuntu\home\me\.qwen\extensions",
            "//wsl.localhost/Ubuntu/home/me/.copilot/mcp-config.json",
            r"\\?\UNC\wsl.localhost\Ubuntu\home\me\.gemini\config\mcp_config.json",
        ];
        let local = PathBuf::from(r"C:\Users\me\.claude\settings.json");
        let looked = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let look = |p: &std::path::Path| {
            looked.borrow_mut().push(p.to_path_buf());
            Seen::Missing
        };
        let paths = shares.iter().map(PathBuf::from).chain([local.clone()]);
        let read = ReadFiles::stamp_with(paths, SystemTime::now(), &AtStart::default(), &look);
        let _ = read.again_with(&look);
        let _ = read.changed_with(&look);
        let looked = looked.into_inner();
        for share in shares {
            assert!(!looked.contains(&PathBuf::from(share)), "{share} was looked at");
        }
        assert_eq!(looked, [local.clone(), local.clone(), local]);
    }

    // Pre-merge review of #327: a project on a network share was stamped with `metadata`, which can stall on a share that
    // is offline, at every request during a run.
    #[test]
    fn a_network_share_path_is_never_looked_at() {
        let shares = [
            r"\\server\share\code\CLAUDE.md",
            "//server/share/code/.mcp.json",
            r"\\?\UNC\server\share\code\AGENTS.md",
        ];
        let local = PathBuf::from(r"C:\Users\me\code\CLAUDE.md");
        let looked = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let look = |p: &std::path::Path| {
            looked.borrow_mut().push(p.to_path_buf());
            Seen::Missing
        };
        let paths = shares.iter().map(PathBuf::from).chain([local.clone()]);
        let read = ReadFiles::stamp_with(paths, SystemTime::now(), &AtStart::default(), &look);
        let _ = read.again_with(&look);
        let _ = read.changed_with(&look);
        assert_eq!(looked.into_inner(), [local.clone(), local.clone(), local]);
    }

    // Pre-merge review of #327, round 2: a project on a mapped network drive (`Z:\` on SMB) passes the UNC guard, and
    // `metadata` on it can stall for the share's timeouts when it is offline, at every request during a run.
    #[test]
    fn a_path_on_a_remote_drive_is_never_looked_at() {
        let remote = [r"Z:\code\CLAUDE.md", r"z:\code\.mcp.json", r"\\?\Z:\code\AGENTS.md"];
        let local = PathBuf::from(r"C:\Users\me\code\CLAUDE.md");
        let looked = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let look = |p: &std::path::Path| {
            looked.borrow_mut().push(p.to_path_buf());
            Seen::Missing
        };
        let asked = std::cell::RefCell::new(Vec::<char>::new());
        let drive_is_remote = |letter: char| {
            asked.borrow_mut().push(letter);
            letter == 'Z'
        };
        let paths = remote.iter().map(PathBuf::from).chain([local.clone()]);
        let read = ReadFiles::stamp_on(paths, SystemTime::now(), &AtStart::default(), &look, &drive_is_remote);
        let _ = read.again_with(&look);
        let _ = read.changed_with(&look);
        assert_eq!(looked.into_inner(), [local.clone(), local.clone(), local]);
        // Each drive is asked about once per stamp, by its upper-case letter.
        let mut asked = asked.into_inner();
        asked.sort();
        assert_eq!(asked, ['C', 'Z']);
    }

    // Pre-merge review of #327, round 3: the share guard refuses every `\\?\` path, so a local file a reader read by its
    // verbatim path (a home set as `\\?\C:\..`) was never stamped. It is stamped by its plain path; a verbatim share
    // stays refused.
    #[test]
    fn a_local_verbatim_path_is_stamped_by_its_plain_path() {
        let looked = std::cell::RefCell::new(Vec::<PathBuf>::new());
        let look = |p: &std::path::Path| {
            looked.borrow_mut().push(p.to_path_buf());
            Seen::Missing
        };
        let paths = [r"\\?\C:\Users\me\.codex\config.toml", r"\\?\UNC\server\share\AGENTS.md"].map(PathBuf::from);
        let read = ReadFiles::stamp_on(paths, SystemTime::now(), &AtStart::default(), &look, &|_| false);
        let _ = read.again_with(&look);
        let _ = read.changed_with(&look);
        let plain = PathBuf::from(r"C:\Users\me\.codex\config.toml");
        assert_eq!(looked.into_inner(), [plain.clone(), plain.clone(), plain]);
    }

    #[test]
    fn a_file_written_after_the_run_started_is_unsure() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let started = SystemTime::now();
        std::fs::write(&file, "{}").unwrap();
        let read = ReadFiles::stamp([file], started, &AtStart::default());
        assert!(read.unsure());
        assert!(read.changed());
        assert!(ReadFiles::unknown().changed());
    }
}
