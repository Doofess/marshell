//! Recent project folders, kept in `~/.marshell/projects.json` for the launcher.
//! The branch is read from the folder's git files when the list is asked for, not stored.

use crate::store::{self, Versioned};
use marshell_protocol::api::ProjectInfo;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The most projects kept; the oldest fall off.
const MAX_PROJECTS: usize = 30;

#[derive(Serialize, Deserialize)]
struct Entry {
    path: String,
    last_used_ms: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct FileDoc {
    projects: Vec<Entry>,
}

impl Versioned for FileDoc {
    const VERSION: u32 = 1;
}

fn file(home: &Path) -> PathBuf {
    home.join("projects.json")
}

/// Drops trailing `/` and `\`, but keeps a root: `/`, `C:\` and `C:/` stay as they are.
fn trim_separators(path: &str) -> &str {
    let trimmed = path.trim_end_matches(['/', '\\']);
    if trimmed.len() == path.len() {
        return path;
    }
    // All separators (a root), or just a drive letter ("C:"): keep one separator.
    if trimmed.is_empty() || (trimmed.len() == 2 && trimmed.ends_with(':')) {
        return &path[..trimmed.len() + 1];
    }
    trimmed
}

/// Whether `path` is a drive or filesystem root: `/`, `C:\`, `C:/` or a UNC share root.
pub fn is_root(path: &Path) -> bool {
    Path::new(trim_separators(&path.to_string_lossy())).parent().is_none()
}

/// Windows paths ignore case, so `C:\Dev\App` and `c:\dev\app` are one project there.
/// A trailing separator does not make a different folder.
pub(crate) fn same_path(a: &str, b: &str) -> bool {
    let (a, b) = (trim_separators(a), trim_separators(b));
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

/// Whether `path` is `folder` or inside it. Both are tidied and resolved first, and compared the
/// way `same_path` does, so a path that has gone from the disk is still placed by its text.
pub(crate) fn is_inside(path: &str, folder: &str) -> bool {
    let path = canonical(Path::new(path)).to_string_lossy().into_owned();
    let folder = canonical(Path::new(folder)).to_string_lossy().into_owned();
    let (path, folder) = (trim_separators(&path), trim_separators(&folder));
    if same_path(path, folder) {
        return true;
    }
    // The next character after the folder's text must be a separator, so `task-2` is not in `task`.
    let (path, folder) = if cfg!(windows) {
        (path.to_ascii_lowercase(), folder.to_ascii_lowercase())
    } else {
        (path.to_string(), folder.to_string())
    };
    path.strip_prefix(folder.trim_end_matches(['/', '\\']))
        .is_some_and(|rest| rest.starts_with(['/', '\\']))
}

/// `record` reads, changes and writes the file; two at once would lose an entry or
/// collide on the temp file. Held for that whole read-modify-write.
static RECORD_LOCK: Mutex<()> = Mutex::new(());

/// The folder with the `.git` entry that holds `dir`, and the git folder that entry stands for.
/// A linked worktree or submodule has a `.git` file that points at its git folder.
fn locate_git(dir: &Path) -> Option<(&Path, PathBuf)> {
    let repo = dir.ancestors().find(|d| d.join(".git").exists())?;
    let dot_git = repo.join(".git");
    let git_dir = if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim();
        repo.join(target)
    } else {
        dot_git
    };
    Some((repo, git_dir))
}

/// What `HEAD` says: the branch it points at, or the commit when detached.
enum Head {
    Branch(String),
    Detached(String),
}

fn read_head(dir: &Path) -> Option<Head> {
    let (_, git_dir) = locate_git(dir)?;
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref:") {
        Some(reference) => {
            let reference = reference.trim();
            Some(Head::Branch(
                reference.strip_prefix("refs/heads/").unwrap_or(reference).to_string(),
            ))
        }
        None => (!head.is_empty()).then(|| Head::Detached(head.chars().take(7).collect())),
    }
}

/// The current branch of the git repository that holds `dir`, if any.
/// A detached HEAD gives the first 7 characters of the commit.
pub fn git_branch(dir: &Path) -> Option<String> {
    match read_head(dir)? {
        Head::Branch(name) | Head::Detached(name) => Some(name),
    }
}

/// Like `git_branch`, but `None` when HEAD is detached (or there is no repository).
pub fn head_branch(dir: &Path) -> Option<String> {
    match read_head(dir)? {
        Head::Branch(name) => Some(name),
        Head::Detached(_) => None,
    }
}

/// Resolves `.` and `..` in the path text alone, without touching the disk (no `\\?\` paths on Windows).
fn tidy(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

/// The path as the disk spells it: short Windows names (`HOMEOF~1`) and case are resolved, so two
/// spellings of one folder compare equal. A path that does not exist is only tidied.
pub fn canonical(path: &Path) -> PathBuf {
    let tidy = tidy(path);
    let Ok(real) = std::fs::canonicalize(&tidy) else {
        return tidy;
    };
    // Windows gives `\\?\C:\dir`; the plain `C:\dir` is what everything else uses. A UNC share comes
    // as `\\?\UNC\server\share\dir` and goes back to `\\server\share\dir`.
    let text = real.to_string_lossy();
    let Some(rest) = text.strip_prefix(r"\\?\") else {
        return real;
    };
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        return PathBuf::from(format!(r"\\{unc}"));
    }
    if rest.as_bytes().get(1) == Some(&b':') {
        return PathBuf::from(rest);
    }
    real
}

/// The root of the **main** checkout of the repository that holds `dir`: for a linked worktree, not the
/// worktree itself. Reads files only, and never runs git. `None` outside a repository.
pub fn repo_root(dir: &Path) -> Option<PathBuf> {
    let (checkout, git_dir) = locate_git(dir)?;
    // A linked worktree's git folder has a `commondir` file naming the main `.git` folder. A plain
    // checkout and a submodule have none: the checkout is its own root.
    if let Ok(text) = std::fs::read_to_string(git_dir.join("commondir")) {
        let common = tidy(&git_dir.join(text.trim()));
        if let Some(root) = common.parent() {
            return Some(canonical(root));
        }
    }
    Some(canonical(checkout))
}

/// The key sessions are grouped under: the repository root of `cwd`, or `cwd` itself outside git.
pub fn project_of(cwd: &str) -> String {
    if cwd.is_empty() {
        return String::new();
    }
    repo_root(Path::new(cwd)).map_or_else(|| cwd.to_string(), |root| root.to_string_lossy().into_owned())
}

/// `cwd` relative to its project's folder, for telling two terminals of one name apart: empty at the project's own
/// folder, the rest of the path below it (in `cwd`'s own spelling, no leading or trailing separator), and `cwd`
/// in full when it is outside the project. Path text only: the disk is not read.
pub fn subfolder_of(cwd: &str, project: &str) -> String {
    if cwd.is_empty() || project.is_empty() {
        return String::new();
    }
    below(cwd, project).unwrap_or_else(|| trim_separators(cwd).to_string())
}

/// `cwd` below `project`, in `cwd`'s own spelling: empty at the folder itself, None outside it. Path text only.
fn below(cwd: &str, project: &str) -> Option<String> {
    let (cwd, project) = (trim_separators(cwd), trim_separators(project));
    let norm = |s: &str| {
        if cfg!(windows) {
            s.to_ascii_lowercase().replace('\\', "/")
        } else {
            s.to_string()
        }
    };
    let (c, p) = (norm(cwd), norm(project));
    if c == p {
        return Some(String::new());
    }
    // Whole folder names only: `billing-fix` is not inside `billing`.
    match c.strip_prefix(p.trim_end_matches('/')) {
        Some(rest) if rest.starts_with('/') => Some(
            cwd[cwd.len() - rest.len()..]
                .trim_start_matches(['/', '\\'])
                .to_string(),
        ),
        _ => None,
    }
}

/// The folder a shell reports, relative to its project, for `SessionInfo::subfolder`. A WSL or Git Bash shell reports
/// a POSIX path (`$PWD`) while the project is a Windows path, so the project is first written the shell's way: the
/// distro's own path for a `\\wsl.localhost` share, `/mnt/c/...` for WSL on a drive, `/c/...` for Git Bash. The folder
/// then reads as the terminal writes it, "src/api". Anything else is `subfolder_of`.
pub fn reported_subfolder(reported: &str, project: &str) -> String {
    if reported.starts_with('/')
        && !project.starts_with('/')
        && let Some(rest) = posix_forms(project).iter().find_map(|form| below(reported, form))
    {
        return rest;
    }
    subfolder_of(reported, project)
}

/// A Windows folder as a POSIX shell on Windows writes it: none for any other path.
fn posix_forms(folder: &str) -> Vec<String> {
    if let Some(linux) = crate::wsl::share_to_linux(Path::new(folder)) {
        return vec![linux];
    }
    let b = folder.as_bytes();
    if b.len() < 2
        || !b[0].is_ascii_alphabetic()
        || b[1] != b':'
        || b.get(2).is_some_and(|c| !matches!(c, b'\\' | b'/'))
    {
        return Vec::new();
    }
    let drive = (b[0] as char).to_ascii_lowercase();
    let rest = folder[2..].replace('\\', "/");
    let rest = rest.trim_end_matches('/');
    vec![format!("/mnt/{drive}{rest}"), format!("/{drive}{rest}")]
}

/// Puts `cwd` at the top of the recent list. The user's home folder and a drive root are never recorded.
/// Refuses when the file cannot be read (broken, or written by a newer Marshell),
/// so a file the user may want to repair is never overwritten.
pub fn record(home: &Path, cwd: &Path, now_ms: u64) -> anyhow::Result<()> {
    // Root-ness is judged on the resolved path: `C:\x\..` and a link to a drive root are roots too.
    if is_root(&canonical(cwd))
        || dirs::home_dir().is_some_and(|user_home| same_path(&user_home.to_string_lossy(), &cwd.to_string_lossy()))
    {
        return Ok(());
    }
    // A task worktree is not a project of its own: its repository is.
    let in_task = cwd.starts_with(home.join("worktrees"));
    let root = in_task.then(|| repo_root(cwd)).flatten();
    let cwd = root.as_deref().unwrap_or(cwd);
    let _guard = RECORD_LOCK.lock().unwrap();
    let path = file(home);
    let mut doc = store::read::<FileDoc>(&path)?.unwrap_or_default();
    let cwd = trim_separators(&cwd.to_string_lossy()).to_string();
    doc.projects.retain(|p| !same_path(&p.path, &cwd));
    doc.projects.insert(
        0,
        Entry {
            path: cwd,
            last_used_ms: now_ms,
        },
    );
    doc.projects.truncate(MAX_PROJECTS);
    store::write(&path, &doc)
}

/// A recent project, and whether its folder was read.
pub struct Listed {
    pub info: ProjectInfo,
    /// False for a project in a WSL distro that is not running: it is kept in the list, but nothing was read from its
    /// folder (it was not checked to exist and has no branch), because reading a share starts the distro.
    pub read: bool,
}

/// Whether `path` is under a WSL share of a distro that is not in `running` (names compared without case). Reads the
/// text only. False for any path that is not on a share.
fn unread(path: &str, running: &[String]) -> bool {
    crate::wsl::share_distro(path).is_some_and(|distro| {
        let distro = distro.to_lowercase();
        !running.iter().any(|name| name.to_lowercase() == distro)
    })
}

/// Recent projects, newest first. Folders that no longer exist are left out, and a missing, broken or newer-version
/// file gives an empty list. A project on a WSL share whose distro is not in `running` is kept unread (see `Listed`).
/// `running` is called at most once, and only when the file holds a path on a WSL share.
pub fn entries(home: &Path, running: &dyn Fn() -> Vec<String>) -> Vec<Listed> {
    let doc = store::read::<FileDoc>(&file(home)).unwrap_or_else(|err| {
        tracing::warn!("ignoring projects file: {err:#}");
        None
    });
    let mut up: Option<Vec<String>> = None;
    doc.unwrap_or_default()
        .projects
        .into_iter()
        .filter_map(|p| {
            if crate::wsl::share_distro(&p.path).is_some() && unread(&p.path, up.get_or_insert_with(running)) {
                let name = p
                    .path
                    .rsplit(['/', '\\'])
                    .find(|part| !part.is_empty())
                    .unwrap_or(&p.path);
                return Some(Listed {
                    info: ProjectInfo {
                        name: name.to_string(),
                        branch: None,
                        last_used_ms: p.last_used_ms,
                        path: p.path,
                    },
                    read: false,
                });
            }
            let dir = Path::new(&p.path);
            if !dir.exists() {
                return None;
            }
            Some(Listed {
                info: ProjectInfo {
                    name: dir
                        .file_name()
                        .map_or_else(|| p.path.clone(), |n| n.to_string_lossy().into_owned()),
                    branch: git_branch(dir),
                    last_used_ms: p.last_used_ms,
                    path: p.path,
                },
                read: true,
            })
        })
        .collect()
}

/// Recent projects, newest first, as `entries` gives them with the distros that run now (`wsl::running_recent`).
pub fn list(home: &Path) -> Vec<ProjectInfo> {
    entries(home, &crate::wsl::running_recent)
        .into_iter()
        .map(|listed| listed.info)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_folder_inside_the_project_is_relative() {
        assert_eq!(subfolder_of(r"C:\w\billing\src\api", r"C:\w\billing"), r"src\api");
    }

    #[test]
    fn the_project_folder_is_empty() {
        assert_eq!(subfolder_of(r"C:\w\billing", r"C:\w\billing"), "");
        assert_eq!(subfolder_of(r"C:\w\billing\", r"C:\w\billing"), "");
    }

    #[test]
    fn a_folder_outside_is_in_full() {
        assert_eq!(subfolder_of(r"C:\tmp", r"C:\w\billing"), r"C:\tmp");
    }

    #[test]
    fn a_wsl_folder_keeps_its_slashes() {
        assert_eq!(subfolder_of("/home/me/billing/src/api/", "/home/me/billing"), "src/api");
    }

    /// A WSL or Git Bash shell reports `$PWD`, a POSIX path, while the project is a Windows path: the folder is
    /// placed against the project written the shell's way, and reads as the terminal writes it.
    #[test]
    fn a_posix_report_is_placed_in_a_windows_project() {
        let share = r"\\wsl.localhost\Ubuntu\home\me\billing";
        assert_eq!(reported_subfolder("/home/me/billing/src/api", share), "src/api");
        assert_eq!(reported_subfolder("/home/me/billing", share), "");
        assert_eq!(
            reported_subfolder("/mnt/c/w/billing/src/api", r"C:\w\billing"),
            "src/api"
        );
        assert_eq!(reported_subfolder("/mnt/c/w/billing", r"C:\w\billing"), "");
        assert_eq!(reported_subfolder("/c/w/billing/src/api", r"C:\w\billing"), "src/api");
        assert_eq!(reported_subfolder("/c/w/billing/", r"C:\w\billing"), "");
        // Outside the project, or only sharing its name's start: the folder in full, as the shell wrote it.
        assert_eq!(
            reported_subfolder("/c/w/billing-fix", r"C:\w\billing"),
            "/c/w/billing-fix"
        );
        assert_eq!(reported_subfolder("/home/me/other", share), "/home/me/other");
        // A Windows report and a POSIX project are placed as they were.
        assert_eq!(reported_subfolder(r"C:\w\billing\src", r"C:\w\billing"), "src");
        assert_eq!(
            reported_subfolder("/home/me/billing/src/api/", "/home/me/billing"),
            "src/api"
        );
    }

    #[cfg(windows)]
    #[test]
    fn case_and_separators_dont_matter_on_windows() {
        assert_eq!(subfolder_of(r"C:\w\billing\src", "c:/W/Billing"), "src");
        assert_eq!(subfolder_of("c:/W/Billing/src", r"C:\w\billing"), "src");
    }

    #[test]
    fn a_sibling_with_a_longer_name_is_outside() {
        assert_eq!(subfolder_of(r"C:\w\billing-fix", r"C:\w\billing"), r"C:\w\billing-fix");
    }

    #[test]
    fn a_worktree_under_the_project_is_relative() {
        assert_eq!(
            subfolder_of(r"C:\w\billing\.worktrees\fix", r"C:\w\billing"),
            r".worktrees\fix"
        );
    }

    #[test]
    fn is_inside_means_the_folder_or_below_it() {
        assert!(is_inside("/w/task", "/w/task"));
        assert!(is_inside("/w/task/", "/w/task"));
        assert!(is_inside("/w/task/src/deep", "/w/task"));
        assert!(!is_inside("/w/task-2", "/w/task"));
        assert!(!is_inside("/w", "/w/task"));
        assert!(!is_inside("", "/w/task"));
        if cfg!(windows) {
            assert!(is_inside(r"C:\W\Task\src", r"c:\w\task"));
        }
    }

    fn repo_with_head(head: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git").join("HEAD"), head).unwrap();
        dir
    }

    #[test]
    fn branch_from_head_ref() {
        let repo = repo_with_head("ref: refs/heads/feature/x\n");
        fs::create_dir_all(repo.path().join("src").join("deep")).unwrap();
        // Found from a sub folder too.
        assert_eq!(
            git_branch(&repo.path().join("src").join("deep")),
            Some("feature/x".into())
        );
    }

    #[test]
    fn branch_detached_is_short_sha() {
        let repo = repo_with_head("0123456789abcdef0123456789abcdef01234567\n");
        assert_eq!(git_branch(repo.path()), Some("0123456".into()));
    }

    #[test]
    fn branch_through_gitdir_file() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("main").join(".git").join("worktrees").join("wt");
        fs::create_dir_all(&real).unwrap();
        fs::write(real.join("HEAD"), "ref: refs/heads/wt-branch\n").unwrap();
        let work = dir.path().join("wt");
        fs::create_dir(&work).unwrap();
        fs::write(work.join(".git"), format!("gitdir: {}\n", real.display())).unwrap();
        assert_eq!(git_branch(&work), Some("wt-branch".into()));
    }

    #[test]
    fn no_git_is_none() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(git_branch(dir.path()), None);
    }

    #[test]
    fn record_dedups_and_caps_at_30() {
        let home = tempfile::tempdir().unwrap();
        let projects = tempfile::tempdir().unwrap();
        let mut dirs = Vec::new();
        for i in 0..32 {
            let d = projects.path().join(format!("p{i}"));
            fs::create_dir(&d).unwrap();
            record(home.path(), &d, i as u64).unwrap();
            dirs.push(d);
        }
        // Using p5 again moves it to the top without adding a second entry.
        record(home.path(), &dirs[5], 101).unwrap();
        let list = list(home.path());
        assert_eq!(list.len(), 30);
        assert_eq!(list[0].name, "p5");
        assert_eq!(list[0].last_used_ms, 101);
        assert_eq!(list[1].name, "p31");
        assert_eq!(list.iter().filter(|p| p.name == "p5").count(), 1);
        // p0 and p1 were the oldest and fell off.
        assert!(!list.iter().any(|p| p.name == "p0" || p.name == "p1"));
    }

    #[test]
    fn list_drops_missing_paths() {
        let home = tempfile::tempdir().unwrap();
        let projects = tempfile::tempdir().unwrap();
        let keep = projects.path().join("keep");
        let gone = projects.path().join("gone");
        fs::create_dir(&keep).unwrap();
        fs::create_dir(&gone).unwrap();
        record(home.path(), &gone, 1).unwrap();
        record(home.path(), &keep, 2).unwrap();
        fs::remove_dir(&gone).unwrap();
        let list = list(home.path());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "keep");
        assert_eq!(list[0].path, keep.to_string_lossy());
    }

    #[test]
    fn home_is_not_recorded() {
        let home = tempfile::tempdir().unwrap();
        let user_home = dirs::home_dir().unwrap();
        record(home.path(), &user_home, 1).unwrap();
        assert!(!file(home.path()).exists());
    }

    #[test]
    fn home_with_trailing_separator_is_not_recorded() {
        let home = tempfile::tempdir().unwrap();
        let user_home = dirs::home_dir().unwrap().to_string_lossy().into_owned();
        for suffix in ["/", "\\", "//"] {
            record(home.path(), Path::new(&format!("{user_home}{suffix}")), 1).unwrap();
        }
        assert!(!file(home.path()).exists());
    }

    #[test]
    fn trailing_separator_dedups_to_one_entry() {
        let home = tempfile::tempdir().unwrap();
        let projects = tempfile::tempdir().unwrap();
        let plain = projects.path().to_string_lossy().into_owned();
        record(home.path(), Path::new(&plain), 1).unwrap();
        record(home.path(), Path::new(&format!("{plain}/")), 2).unwrap();
        record(home.path(), Path::new(&format!("{plain}\\")), 3).unwrap();
        let list = list(home.path());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].path, plain);
        assert_eq!(list[0].last_used_ms, 3);
    }

    #[test]
    fn a_root_is_not_recorded() {
        let home = tempfile::tempdir().unwrap();
        record(home.path(), Path::new(if cfg!(windows) { "C:\\" } else { "/" }), 1).unwrap();
        assert!(!file(home.path()).exists());
    }

    #[test]
    fn a_path_that_folds_to_a_root_is_not_recorded() {
        let home = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let drive_root = scratch.path().ancestors().last().unwrap().to_path_buf();
        let first = scratch
            .path()
            .components()
            .nth(if cfg!(windows) { 2 } else { 1 })
            .unwrap();
        // An existing folder and a missing one, then `..` back to the root; and a nested climb.
        let existing = drive_root.join(first.as_os_str()).join("..");
        let missing = drive_root.join("marshell-missing-probe").join("..");
        let nested = drive_root.join("marshell-a").join("marshell-b").join("..").join("..");
        for cwd in [existing, missing, nested] {
            record(home.path(), &cwd, 1).unwrap();
            assert!(!file(home.path()).exists(), "{}", cwd.display());
        }
    }

    #[test]
    fn is_root_holds_for_roots_only() {
        assert!(is_root(Path::new("/")));
        if cfg!(windows) {
            for root in ["C:\\", "C:/", "\\\\server\\share\\"] {
                assert!(is_root(Path::new(root)), "{root}");
            }
        }
        assert!(!is_root(Path::new("C:\\x")));
    }

    #[cfg(windows)]
    #[test]
    fn a_unc_path_loses_its_verbatim_prefix() {
        // The administrative share of this machine: reachable without any network.
        let shared = canonical(Path::new(r"\\localhost\C$\Windows"));
        let text = shared.to_string_lossy().into_owned();
        assert!(!text.starts_with(r"\\?\"), "{text}");
        assert!(text.to_lowercase().starts_with(r"\\localhost\c$\windows"), "{text}");
        assert!(is_root(&canonical(Path::new(r"\\localhost\C$"))));
    }

    #[test]
    fn trim_keeps_roots() {
        assert_eq!(trim_separators("/"), "/");
        assert_eq!(trim_separators("C:\\"), "C:\\");
        assert_eq!(trim_separators("C:/"), "C:/");
        assert_eq!(trim_separators("/a/b//"), "/a/b");
        assert_eq!(trim_separators("C:\\a\\"), "C:\\a");
        assert_eq!(trim_separators("/a"), "/a");
    }

    #[test]
    fn concurrent_records_all_survive() {
        let home = tempfile::tempdir().unwrap();
        let projects = tempfile::tempdir().unwrap();
        let handles: Vec<_> = (0..12)
            .map(|i| {
                let home = home.path().to_path_buf();
                let dir = projects.path().join(format!("p{i}"));
                std::fs::create_dir(&dir).unwrap();
                std::thread::spawn(move || record(&home, &dir, i as u64).unwrap())
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(list(home.path()).len(), 12);
    }

    #[test]
    fn record_leaves_a_newer_file_alone() {
        let home = tempfile::tempdir().unwrap();
        let projects = tempfile::tempdir().unwrap();
        let newer = r#"{"version":9,"projects":[]}"#;
        fs::write(file(home.path()), newer).unwrap();
        assert!(record(home.path(), projects.path(), 1).is_err());
        assert_eq!(fs::read_to_string(file(home.path())).unwrap(), newer);
        assert!(list(home.path()).is_empty());
    }

    /// A projects file with these paths, newest first.
    fn write_projects(home: &Path, paths: &[&str]) {
        let projects: Vec<_> = paths
            .iter()
            .enumerate()
            .map(|(i, path)| serde_json::json!({ "path": path, "last_used_ms": 10 - i }))
            .collect();
        let doc = serde_json::json!({ "version": 1, "projects": projects });
        fs::write(file(home), doc.to_string()).unwrap();
    }

    #[test]
    fn a_project_in_a_stopped_distro_is_kept_and_not_read() {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let share = r"\\wsl.localhost\Ubuntu\home\me\app";
        write_projects(home.path(), &[share, &folder.path().to_string_lossy()]);
        let listed = entries(home.path(), &|| vec![]);
        assert_eq!(listed.len(), 2);
        assert!(!listed[0].read);
        assert_eq!(listed[0].info.path, share);
        assert_eq!(listed[0].info.name, "app");
        assert_eq!(listed[0].info.branch, None);
        assert_eq!(listed[0].info.last_used_ms, 10);
        assert!(listed[1].read);
    }

    #[test]
    fn a_share_path_counts_as_running_whatever_its_spelling() {
        let up = ["Ubuntu".to_string()];
        let spellings = [
            r"\\wsl$\ubuntu\x",
            "//WSL.LOCALHOST/UBUNTU/x",
            r"\\?\UNC\wsl.localhost\Ubuntu\x",
        ];
        for path in spellings {
            assert!(!unread(path, &up), "{path}");
            assert!(unread(path, &[]), "{path}");
            assert!(unread(path, &["Debian".to_string()]), "{path}");
        }
        for list in [&up[..], &[], &["Debian".to_string()]] {
            assert!(!unread(r"C:\dev\x", list));
        }
    }

    #[test]
    fn the_running_list_is_asked_once_and_only_for_a_share_path() {
        let calls = std::cell::Cell::new(0);
        let running = || {
            calls.set(calls.get() + 1);
            vec!["Debian".to_string()]
        };
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        write_projects(home.path(), &[&folder.path().to_string_lossy()]);
        assert_eq!(entries(home.path(), &running).len(), 1);
        assert_eq!(calls.get(), 0);
        write_projects(
            home.path(),
            &[
                r"\\wsl.localhost\Ubuntu\a",
                r"\\wsl$\Ubuntu\b",
                r"\\wsl.localhost\Ubuntu\c",
            ],
        );
        assert_eq!(entries(home.path(), &running).len(), 3);
        assert_eq!(calls.get(), 1);
    }
}
