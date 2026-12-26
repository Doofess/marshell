//! Deletes what an older Marshell's Doctor left in the Marshell home (#571, decision 4, narrowed by #580's rulings): the
//! Doctor's own files in the `doctor` folder, that folder when nothing else is in it, and in each project's folder its
//! `reference-notes.json`, the count of the notes its references added, with that file's `.bak`. A
//! `.reference-notes.json.*.tmp` that an interrupted write left stays: only exact names go, never a pattern.
//!
//! It also deletes the terminal recordings an older Marshell saved (#699, the owner's ruling of 2026-12-26): the files in
//! `history/recordings` whose names only its recorder gave (`is_recording`), and that folder when nothing else is in it.
//! `server::start` waits for it before it starts the storage thread, so the backup's first pass already finds them gone
//! and takes them out of the backup folder too.
//!
//! Not a leftover of either: this stays because a home last used by a version before them still holds that data.
//!
//! It deletes in a person's home, so it touches only those names, and what is in doubt stays. A link (a symlink or a
//! junction) at one of them goes as a link, and one on the way to them is left alone with all that is behind it. Where
//! the home itself lies is the person's choice, so a link above it doesn't count. Links are told by `FileType`, which on
//! Windows asks the reparse tag whether it names another place: a file OneDrive keeps online has a tag that doesn't.

use crate::paths;
use std::ffi::OsStr;
use std::fs::{File, FileType};
use std::io::{self, ErrorKind};
use std::path::Path;

const DOCTOR: &str = "doctor";
const PROJECTS: &str = "projects";
/// Every file the Doctor ever wrote, with the copy `store::write` keeps of each before a change (`.bak`).
const DOCTOR_FILES: &[&str] = &["last-fix.json", "last-fix.json.bak", "usage.json", "usage.json.bak"];
/// The counter and its copy, which holds the same project path and names.
const COUNTER_FILES: &[&str] = &["reference-notes.json", "reference-notes.json.bak"];

/// Returns once it is done, off the async threads. A failure, a panic included, is one log line for each of the two and
/// never stops the start: the next start finds what is left. The line has no path in it.
pub(super) async fn delete(home: &Path) {
    // Any other path starts at the folder Marshell was started in, where a `doctor` folder is the person's own.
    if !home.is_absolute() {
        return;
    }
    type Deletion = fn(&Path) -> io::Result<()>;
    let deletions: [(&str, Deletion); 2] = [
        ("the Doctor's old data", delete_doctors),
        ("the saved terminal recordings", delete_recordings),
    ];
    for (what, delete) in deletions {
        let home = home.to_path_buf();
        let done = tokio::task::spawn_blocking(move || delete(&home)).await;
        if let Err(e) = done.unwrap_or_else(|_| Err(ErrorKind::Other.into())) {
            let code = e
                .raw_os_error()
                .map_or(String::new(), |code| format!(" (os error {code})"));
            tracing::warn!(
                "{what} could not all be deleted, so the next start tries again: {}{code}",
                e.kind()
            );
        }
    }
}

/// Deletes the Doctor's folder and the counters. One that fails doesn't keep the other, and the first error is returned.
fn delete_doctors(home: &Path) -> io::Result<()> {
    let doctor = delete_folder(&home.join(DOCTOR), |folder| delete_files(folder, DOCTOR_FILES));
    doctor.and(delete_counters(&home.join(PROJECTS)))
}

/// Deletes the recordings. A `history` that is a link is on the way to them, so it stays with all that is behind it.
fn delete_recordings(home: &Path) -> io::Result<()> {
    let history = paths::history_dir(home);
    let Some(_held) = hold(&history)? else {
        return Ok(());
    };
    delete_folder(&paths::recordings_dir(home), |folder| {
        // Listed whole before the first goes: a listing need not be right about a folder that changes under it.
        let mut recordings = Vec::new();
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            if is_recording(&entry.file_name()) {
                recordings.push(entry.path());
            }
        }
        let mut result = Ok(());
        for recording in recordings {
            result = result.and(delete_file(&recording));
        }
        result
    })
}

/// Whether `name` is one only Marshell's recorder gave: `<tab id>-<unix ms>.cast`, `.cast.zst` once the storage thread had
/// compressed it, and `.cast.zst.tmp` when that was cut short, which holds what a terminal showed as well. The tab id is
/// `auth::new_id("t")`'s, a `t` and 12 lower-case hex digits, and the time has 13 digits. Any looser and a person's own
/// `demo-1.cast` would go, for good.
fn is_recording(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else { return false };
    let Some((tab, rest)) = name.split_once('-') else {
        return false;
    };
    let Some((ms, form)) = rest.split_once('.') else {
        return false;
    };
    tab.strip_prefix('t')
        .is_some_and(|id| id.len() == 12 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        && ms.len() == 13
        && ms.bytes().all(|b| b.is_ascii_digit())
        && matches!(form, "cast" | "cast.zst" | "cast.zst.tmp")
}

/// Deletes the files `files` deletes in `folder`, and the folder once nothing is left in it. Never `remove_dir_all`: a
/// home can be a folder the person had before, so anything else in it is theirs, and it stays with the folder.
fn delete_folder(folder: &Path, files: impl FnOnce(&Path) -> io::Result<()>) -> io::Result<()> {
    match look(folder)? {
        None => return Ok(()),
        Some(kind) if kind.is_symlink() => return remove_link(folder),
        Some(_) => {}
    }
    let Some(held) = hold(folder)? else {
        return Ok(());
    };
    let files = files(folder);
    // Let go first: a held folder can't be removed. `remove_dir` takes only an empty folder, or a link as a link.
    drop(held);
    files.and(match std::fs::remove_dir(folder) {
        Err(e) if e.kind() == ErrorKind::DirectoryNotEmpty => Ok(()),
        removed => unless_gone(folder, removed),
    })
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
            Ok(kind) if kind.is_dir() && is_project_id(&project.file_name()) => delete_counter(&project.path()),
            Ok(_) => Ok(()),
            Err(e) => Err(e),
        });
    }
    result
}

/// Whether `name` is one Marshell gives a project's folder (`references::id_of`). It wrote a counter in no other.
fn is_project_id(name: &OsStr) -> bool {
    name.len() == 16
        && name
            .as_encoded_bytes()
            .iter()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// Deletes a project's counter and its backup.
fn delete_counter(project: &Path) -> io::Result<()> {
    // Most projects have neither, so the folder is held only for one that does.
    if COUNTER_FILES
        .iter()
        .all(|name| matches!(look(&project.join(name)), Ok(None)))
    {
        return Ok(());
    }
    let Some(_held) = hold(project)? else {
        return Ok(());
    };
    delete_files(project, COUNTER_FILES)
}

/// Deletes the files of these names in `folder`, which the caller holds. One that fails doesn't keep the next, and the
/// first error is returned.
fn delete_files(folder: &Path, names: &[&str]) -> io::Result<()> {
    let mut result = Ok(());
    for name in names {
        result = result.and(delete_file(&folder.join(name)));
    }
    result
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

/// Removes the link at `path`, not what it leads to. On Windows a link to a folder goes as a folder. When neither way
/// works the first error is returned: for a link to a file the second only says that it is no folder.
fn remove_link(path: &Path) -> io::Result<()> {
    unless_gone(
        path,
        std::fs::remove_file(path).or_else(|first| std::fs::remove_dir(path).map_err(|_| first)),
    )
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

    /// A file that another program holds stands in for a held file link, which takes a privilege to make: both fail with
    /// a sharing violation (32), and the try as a folder fails with "the directory name is invalid" (267).
    #[test]
    fn a_link_that_cannot_be_removed_gives_the_first_error() {
        use std::os::windows::fs::OpenOptionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        std::fs::write(&file, "x").unwrap();
        let _held = File::options().read(true).share_mode(1).open(&file).unwrap();
        assert_eq!(remove_link(&file).unwrap_err().raw_os_error(), Some(32));
    }

    /// What keeps a junction from being swapped in between the look at a counter and its deletion.
    #[test]
    fn a_held_folder_cannot_be_moved_away() {
        let tmp = tempfile::tempdir().unwrap();
        let projects = tmp.path().join("projects");
        let project = projects.join("one");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(COUNTER_FILES[0]), "{}").unwrap();

        let held = hold(&project).unwrap().expect("a real folder");
        assert!(std::fs::rename(&project, projects.join("away")).is_err());
        // Another Marshell that starts on this home holds it too.
        assert!(hold(&project).unwrap().is_some());

        drop(held);
        std::fs::rename(&project, projects.join("away")).unwrap();
    }
}
