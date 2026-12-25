//! Deletes what an older Marshell's Doctor left in the Marshell home (#571, decision 4): the `doctor` folder, and in
//! each project's folder its `reference-notes.json`, the count of the notes its references added, with that file's
//! `.bak`. A `.reference-notes.json.*.tmp` that an interrupted write left stays: only exact names go, never a pattern.
//!
//! Not a leftover of the Doctor: this stays because a home last used by a version before it still holds that data.
//!
//! It deletes in a person's home, so it touches only those names, and what is in doubt stays. A link (a symlink or a
//! junction) at one of them goes as a link, and one on the way to them is left alone with all that is behind it. Where
//! the home itself lies is the person's choice, so a link above it doesn't count. Links are told by `FileType`, which on
//! Windows asks the reparse tag whether it names another place: a file OneDrive keeps online has a tag that doesn't.

use std::fs::{File, FileType};
use std::io::{self, ErrorKind};
use std::path::Path;

const DOCTOR: &str = "doctor";
const PROJECTS: &str = "projects";
const COUNTER: &str = "reference-notes.json";
/// The copy `store::write` kept of the counter before each change, with the same project path and names in it.
const BACKUP: &str = "reference-notes.json.bak";

/// Returns once it is done, off the async threads. A failure, a panic included, is one log line and never stops the
/// start: the next start finds what is left. The line has no path in it.
pub(super) async fn delete(home: &Path) {
    let home = home.to_path_buf();
    let done = tokio::task::spawn_blocking(move || delete_now(&home)).await;
    if let Err(e) = done.unwrap_or_else(|_| Err(ErrorKind::Other.into())) {
        let code = e
            .raw_os_error()
            .map_or(String::new(), |code| format!(" (os error {code})"));
        tracing::warn!(
            "the Doctor's old data could not all be deleted, so the next start tries again: {}{code}",
            e.kind()
        );
    }
}

/// Deletes both. One that fails doesn't keep the other, and the first error is returned.
fn delete_now(home: &Path) -> io::Result<()> {
    let doctor = delete_doctor(&home.join(DOCTOR));
    doctor.and(delete_counters(&home.join(PROJECTS)))
}

/// A file named `doctor` is not the Doctor's, so it stays.
fn delete_doctor(doctor: &Path) -> io::Result<()> {
    match look(doctor)? {
        Some(kind) if kind.is_symlink() => remove_link(doctor),
        // `remove_dir_all` opens each entry by its parent's handle and never through a link, so nothing swapped in after
        // the look leads it out of the folder.
        Some(kind) if kind.is_dir() => unless_gone(doctor, std::fs::remove_dir_all(doctor)),
        _ => Ok(()),
    }
}

fn delete_counters(projects: &Path) -> io::Result<()> {
    let Some(_held) = hold(projects)? else {
        return Ok(());
    };
    let mut result = Ok(());
    for project in std::fs::read_dir(projects)? {
        let project = project?;
        // From the listing itself, before any path through it is asked for: a link here may lead to a share that is
        // gone, and asking for a file behind it would hold up the start.
        result = result.and(match project.file_type() {
            Ok(kind) if kind.is_dir() => delete_counter(&project.path()),
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        });
    }
    result
}

/// Deletes a project's counter and its backup. One that fails doesn't keep the other, and the first error is returned.
fn delete_counter(project: &Path) -> io::Result<()> {
    let files = [COUNTER, BACKUP].map(|name| project.join(name));
    // Most projects have neither, so the folder is held only for one that does.
    if files.iter().all(|file| matches!(look(file), Ok(None))) {
        return Ok(());
    }
    let Some(_held) = hold(project)? else {
        return Ok(());
    };
    let [counter, backup] = files.map(|file| delete_file(&file));
    counter.and(backup)
}

/// A folder with the file's name is not the file, so it stays.
fn delete_file(file: &Path) -> io::Result<()> {
    match look(file)? {
        Some(kind) if kind.is_symlink() => remove_link(file),
        Some(kind) if kind.is_file() => unless_gone(file, std::fs::remove_file(file)),
        _ => Ok(()),
    }
}

/// What is at `path` itself, never what a link there leads to. None when nothing is.
fn look(path: &Path) -> io::Result<Option<FileType>> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some(meta.file_type())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Removes the link at `path`, not what it leads to. On Windows a link to a folder goes as a folder.
fn remove_link(path: &Path) -> io::Result<()> {
    unless_gone(path, std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path)))
}

/// `removed`, but no failure when nothing is at `path` any more. Two Marshells that start on one home at the same moment
/// can still each log a failure, because Windows denies one what the other is deleting; what is left is nothing.
fn unless_gone(path: &Path, removed: io::Result<()>) -> io::Result<()> {
    match removed {
        Err(_) if matches!(look(path), Ok(None)) => Ok(()),
        other => other,
    }
}

/// `folder` when it is a real folder, held open so that no link takes its place while a path through it is used: on
/// Windows a folder open without `FILE_SHARE_DELETE` can't be renamed or removed, and one with a file in it can't be
/// turned into a junction. None for a link, for anything else, and when nothing is there.
fn hold(folder: &Path) -> io::Result<Option<File>> {
    let mut open = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_LIST_DIRECTORY, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        // The right to list, not only to look: a handle with no right to the content doesn't count in Windows' share
        // checks, so it would hold nothing.
        open.access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Opens no link, but holds nothing in place: Unix lets a folder that is open be renamed.
        open.read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY);
    }
    match open.open(folder) {
        Ok(held) => Ok(held.metadata()?.is_dir().then_some(held)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) if look(folder)?.is_some_and(|kind| kind.is_dir()) => Err(e),
        Err(_) => Ok(None),
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    /// What keeps a junction from being swapped in between the look at a counter and its deletion.
    #[test]
    fn a_held_folder_cannot_be_moved_away() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        let project = projects.join("one");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(COUNTER), "{}").unwrap();

        let held = hold(&project).unwrap().expect("a real folder");
        assert!(std::fs::rename(&project, projects.join("away")).is_err());
        // Another Marshell that starts on this home holds it too.
        assert!(hold(&project).unwrap().is_some());

        drop(held);
        std::fs::rename(&project, projects.join("away")).unwrap();
    }
}
