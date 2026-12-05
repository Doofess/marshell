//! Checks a folder path the person typed in the launcher: is it a full path, and is a folder there.

use crate::projects;
use marshell_protocol::api::FolderInfo;
use std::path::{Path, PathBuf};

/// Why typed text is not a folder to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderRefusal {
    /// The text is not a full path for this OS (and not `~`), so it only filters the known folders.
    NotFullPath,
    /// A full path, but nothing is there, or what is there is not a folder.
    Missing,
}

/// The home folder for a leading `~` (alone, or followed by `/` or `\`), else the text as it is.
fn expand_tilde(text: &str) -> PathBuf {
    if let Some(rest) = text.strip_prefix('~')
        && (rest.is_empty() || rest.starts_with(['/', '\\']))
        && let Some(home) = dirs::home_dir()
    {
        let rest = rest.trim_start_matches(['/', '\\']);
        return if rest.is_empty() { home } else { home.join(rest) };
    }
    PathBuf::from(text)
}

/// Looks at `raw` as typed: trims it, expands `~`, and answers with the folder's canonical path,
/// name and branch. A path with `..` parts is fine: `canonical` resolves it.
pub fn check(raw: &str) -> Result<FolderInfo, FolderRefusal> {
    let path = expand_tilde(raw.trim());
    if !path.is_absolute() {
        return Err(FolderRefusal::NotFullPath);
    }
    if !path.is_dir() {
        return Err(FolderRefusal::Missing);
    }
    let path = projects::canonical(&path);
    let text = path.to_string_lossy().into_owned();
    Ok(FolderInfo {
        name: path
            .file_name()
            .map_or_else(|| text.clone(), |n| n.to_string_lossy().into_owned()),
        branch: projects::git_branch(&path),
        path: text,
    })
}

/// The start of the name of the file `make_default_folder` writes, and removes again, to know the folder can be
/// written to.
const PROBE_PREFIX: &str = ".marshell-write-probe";

/// A probe file name no other probe shares: two cores starting together would otherwise write and remove the same
/// file, and the one that lost the race would read a folder it can write to as unusable.
fn probe_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{PROBE_PREFIX}-{}-{nanos:x}-{n}", std::process::id())
}

/// Removes the probe. A probe that is already gone is fine: it was removed, whoever did it.
fn remove_probe(probe: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(probe) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

fn probe_writable(dir: &Path, name: &str) -> std::io::Result<()> {
    let probe = dir.join(name);
    std::fs::write(&probe, b"")?;
    remove_probe(&probe)
}

/// Makes Marshell's own default folder when it is missing, and writes then removes a probe file in it, so a folder
/// that is there but can't be written to (or can't be made, as at the root of a drive a policy locks) is an error.
/// The caller never calls this for a folder the person chose.
pub fn make_default_folder(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    probe_writable(dir, &probe_name())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn making_the_default_folder_makes_it_and_leaves_no_probe() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a").join("Marshell");
        make_default_folder(&dir).unwrap();
        assert!(dir.is_dir());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        // Again, with the folder there: still fine.
        make_default_folder(&dir).unwrap();
    }

    #[test]
    fn a_default_folder_that_cannot_be_made_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let blocker = tmp.path().join("blocker");
        std::fs::write(&blocker, "a file").unwrap();
        assert!(make_default_folder(&blocker.join("Marshell")).is_err());
        assert!(make_default_folder(&blocker).is_err());
    }

    #[test]
    fn a_default_folder_that_cannot_be_written_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        // A folder where the probe file would go stands in for a folder that takes no new files.
        std::fs::create_dir_all(tmp.path().join("taken")).unwrap();
        assert!(probe_writable(tmp.path(), "taken").is_err());
        assert!(probe_writable(tmp.path(), "free").is_ok());
    }

    #[test]
    fn two_probes_never_share_a_name() {
        let names: std::collections::HashSet<String> = (0..50).map(|_| probe_name()).collect();
        assert_eq!(names.len(), 50);
        assert!(names.iter().all(|n| n.starts_with(".marshell-write-probe")));
    }

    #[test]
    fn a_probe_another_core_already_removed_is_not_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(remove_probe(&tmp.path().join("gone")).is_ok());
    }

    fn text(dir: &tempfile::TempDir) -> String {
        dir.path().to_string_lossy().into_owned()
    }

    #[test]
    fn an_existing_folder_is_found() {
        let dir = tempfile::tempdir().unwrap();
        let got = check(&text(&dir)).unwrap();
        assert_eq!(got.path, projects::canonical(dir.path()).to_string_lossy());
        assert_eq!(got.name, dir.path().file_name().unwrap().to_string_lossy().into_owned());
        assert_eq!(got.branch, None);
    }

    #[test]
    fn a_folder_in_git_has_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(check(&text(&dir)).unwrap().branch.as_deref(), Some("main"));
    }

    #[test]
    fn a_missing_folder_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let nope = dir.path().join("nope");
        assert_eq!(check(&nope.to_string_lossy()), Err(FolderRefusal::Missing));
    }

    #[test]
    fn a_file_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(check(&file.to_string_lossy()), Err(FolderRefusal::Missing));
    }

    #[test]
    fn tilde_is_the_home_folder() {
        let home = projects::canonical(&dirs::home_dir().unwrap())
            .to_string_lossy()
            .into_owned();
        assert_eq!(check("~").unwrap().path, home);
        assert_eq!(check("~/").unwrap().path, home);
        if cfg!(windows) {
            assert_eq!(check("~\\").unwrap().path, home);
        }
    }

    #[test]
    fn a_relative_path_is_not_a_full_path() {
        for raw in ["src", "./x", "", "   "] {
            assert_eq!(check(raw), Err(FolderRefusal::NotFullPath), "{raw:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_rooted_path_without_a_drive_is_not_full_on_windows() {
        for raw in ["/x", "\\x"] {
            assert_eq!(check(raw), Err(FolderRefusal::NotFullPath), "{raw:?}");
        }
    }

    #[test]
    fn surrounding_whitespace_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        assert!(check(&format!("  {}  ", text(&dir))).is_ok());
    }

    #[test]
    fn dot_dot_parts_are_resolved() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        let raw = Path::new(&text(&dir)).join("a").join("..");
        let got = check(&raw.to_string_lossy()).unwrap();
        assert_eq!(got.path, projects::canonical(dir.path()).to_string_lossy());
    }
}
