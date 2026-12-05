//! What one run of the checks read, as each file's size and last-write time, so a request during the run can tell
//! whether a file changed since the run read it (#309). Opening the Doctor or Run again joins a run only when nothing
//! it read changed; otherwise one more run follows it.
//!
//! The run takes the stamps after its reads, when it knows every path. A file written after the run started may have
//! changed after the run read it, so a stamp whose time is that late is unsure, and an unsure set reads as changed.
//! As it starts, a run stamps again the files the run before it read (`ReadFiles::again`): a file whose stamp is the
//! same at the start and after the reads hasn't changed since the run started, however late its time. Apply, Undo and
//! Keep my file write just before the run they start, and without this every request joined to that run ran again.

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
        let since = started.checked_sub(MARGIN).unwrap_or(started);
        let mut paths: Vec<PathBuf> = paths.into_iter().filter(|p| !p.as_os_str().is_empty()).collect();
        paths.sort();
        paths.dedup();
        let files: Vec<(PathBuf, Seen)> = paths
            .into_iter()
            .map(|p| {
                let s = seen(&p);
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
        AtStart(self.files.iter().map(|(p, _)| (p.clone(), seen(p))).collect())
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
        self.unsure || self.files.iter().any(|(path, was)| seen(path) != *was)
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
