//! Recent project folders, kept in `~/.stackade/projects.json` for the launcher.
//! The branch is read from the folder's git files when the list is asked for, not stored.

use crate::lock::Mutex;
use crate::store::{self, Versioned};
use serde::{Deserialize, Serialize};
use stackade_protocol::api::ProjectInfo;
use std::path::{Path, PathBuf};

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
pub(crate) fn trim_separators(path: &str) -> &str {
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

/// What the file guard says about a path before the checkout finder touches it, so a test can fake it.
pub(crate) struct Guard<'a> {
    /// Whether following the path would pass through a link the guard refuses (`server::links_refused`).
    pub(crate) links_refused: &'a dyn Fn(&Path) -> bool,
    /// Whether a drive letter (upper case) names a network drive (`server::drive_is_remote`).
    pub(crate) drive_is_remote: &'a dyn Fn(char) -> bool,
    /// The WSL distros installed on this PC, asked only for a pointer that names a WSL share.
    pub(crate) installed: crate::server::files::Installed<'a>,
}

impl Guard<'static> {
    /// The file guard against the disk. The distros are asked for only when a pointer names a WSL share
    /// (`listed_or_asked_distros`): the list WSL last gave, read at once, or on a cold start WSL's answer, waited for
    /// up to 5 seconds, so a worktree in an installed distro keeps its checkout. Every other checkout pays nothing. For
    /// that wait the registry finds a tab's project before it takes its lock, a caller on an async thread goes through
    /// `spawn_blocking`, and restore, which never waits, uses `project_now`.
    pub(crate) fn disk() -> Self {
        Guard {
            links_refused: &crate::server::links_refused,
            drive_is_remote: &crate::server::drive_is_remote,
            installed: &crate::server::files::listed_or_asked_distros,
        }
    }
}

/// The folder at or above `dir` with a `.git` entry, tidied. Before `.git` is looked at, the guard walks `dir`'s links,
/// since even a look follows them, and the `.git` found is walked before anything follows it. A refused `.git` (a link
/// to a network location) ends the climb with no checkout: the folder keeps its own identity, never a parent
/// repository's. The walk never refuses `dir`'s own text: a UNC `dir` is only where the walk starts. So a caller passes
/// a launch folder, a recent project or a folder already checked (a reported directory is checked by `place`, ADR 0008),
/// never a reported directory unchecked.
pub(crate) fn dot_git_above(dir: &Path, guard: &Guard) -> Option<PathBuf> {
    // Windows drops `x\..` as text before it opens a path, so the walk reads the path as Windows will.
    let dir = tidy(dir);
    if (guard.links_refused)(&dir) {
        return None;
    }
    for folder in dir.ancestors() {
        let dot_git = folder.join(".git");
        // Never follows the `.git` itself, and the folders above it were walked with `dir`.
        if std::fs::symlink_metadata(&dot_git).is_err() {
            continue;
        }
        if (guard.links_refused)(&dot_git) {
            return None;
        }
        // A local link that leads nowhere is no checkout, as before.
        if dot_git.exists() {
            return Some(folder.to_path_buf());
        }
    }
    None
}

/// `named`, a path a git file points at (`gitdir:`, `commondir`), as a path to follow from `base`, tidied; None when it
/// leads off this PC. The checks go in the order that touches nothing first: the text (a UNC or device path), then the
/// drive a drive-letter path names (a mapped network drive is asked by its type, which reads no share), and only then
/// the walk of its links.
///
/// The text check is the side pane's, `refused_except_wsl`: a path inside an installed WSL distro's share, matched on
/// the parsed path (ADR 0008), is the one network-looking path that stays on this PC. Git for Windows writes such a
/// `gitdir:` for a worktree of a repository in a distro, whether the worktree is in the distro or on a drive (the
/// owner's ruling of 2026-12-12, #503). The distros are asked only when the text names a WSL share.
fn followed(base: &Path, named: &str, guard: &Guard) -> Option<PathBuf> {
    if crate::server::files::refused_except_wsl_with(named, guard.installed) {
        return None;
    }
    if let [letter, b':', b'\\' | b'/', ..] = named.as_bytes()
        && letter.is_ascii_alphabetic()
        && (guard.drive_is_remote)(letter.to_ascii_uppercase() as char)
    {
        return None;
    }
    let path = tidy(&base.join(named));
    (!(guard.links_refused)(&path)).then_some(path)
}

/// A file in or beside a git folder, read when the guard's walk lets it through.
fn read_guarded(path: &Path, guard: &Guard) -> Option<String> {
    if (guard.links_refused)(path) {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// The folder with the `.git` entry that holds `dir`, and the git folder that entry stands for.
/// A linked worktree or submodule has a `.git` file that points at its git folder. Every path is checked by the guard
/// before it is touched, and a pointer that leads off this PC means no checkout (#503).
fn locate_git(dir: &Path, guard: &Guard) -> Option<(PathBuf, PathBuf)> {
    let repo = dot_git_above(dir, guard)?;
    let dot_git = repo.join(".git");
    let git_dir = if dot_git.is_file() {
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let target = text.trim().strip_prefix("gitdir:")?.trim();
        followed(&repo, target, guard)?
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
    read_head_with(dir, &Guard::disk())
}

fn read_head_with(dir: &Path, guard: &Guard) -> Option<Head> {
    let (_, git_dir) = locate_git(dir, guard)?;
    let head = read_guarded(&git_dir.join("HEAD"), guard)?;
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
    repo_root_with(dir, &Guard::disk())
}

/// `repo_root` with `guard` as the file guard. A `commondir` that leads off this PC means no checkout, as a `.git` or a
/// `gitdir:` that does.
fn repo_root_with(dir: &Path, guard: &Guard) -> Option<PathBuf> {
    let (checkout, git_dir) = locate_git(dir, guard)?;
    // A linked worktree's git folder has a `commondir` file naming the main `.git` folder. A plain
    // checkout and a submodule have none: the checkout is its own root.
    let commondir = git_dir.join("commondir");
    if (guard.links_refused)(&commondir) {
        return None;
    }
    if let Ok(text) = std::fs::read_to_string(&commondir) {
        let common = followed(&git_dir, text.trim(), guard)?;
        if let Some(root) = common.parent() {
            return Some(canonical(root));
        }
    }
    Some(canonical(&checkout))
}

/// The key sessions are grouped under: the repository root of `cwd`, or `cwd` itself outside git.
pub fn project_of(cwd: &str) -> String {
    if cwd.is_empty() {
        return String::new();
    }
    project_with(cwd, &Guard::disk())
}

fn project_with(cwd: &str, guard: &Guard) -> String {
    repo_root_with(Path::new(cwd), guard).map_or_else(|| cwd.to_string(), |root| root.to_string_lossy().into_owned())
}

/// A worktree in `dir` whose `gitdir:` names a WSL distro no PC has, for the tests that reach the distros through the
/// disk's guard (#503): with a fake WSL that lists no distro, its pointer is refused and no share is read.
#[cfg(test)]
pub(crate) fn wsl_worktree_for_tests(dir: &Path) -> PathBuf {
    let work = dir.join("wt");
    std::fs::create_dir_all(&work).unwrap();
    std::fs::write(
        work.join(".git"),
        "gitdir: //wsl.localhost/StackadeNoSuchDistro/home/me/repo/.git/worktrees/wt\n",
    )
    .unwrap();
    work
}

/// `project_of` that never waits for WSL, for restore (#503): a pointer into a WSL share is judged by the distros WSL
/// last gave (`remembered_listing`). True beside the project when WSL had given no list yet and a pointer needed one:
/// the pointer was refused for that alone, so the caller finds the project again once WSL has answered
/// (`project_of`).
pub fn project_now(cwd: &str) -> (String, bool) {
    if cwd.is_empty() {
        return (String::new(), false);
    }
    let unknown = std::cell::Cell::new(false);
    let installed = || {
        crate::server::files::remembered_listing().unwrap_or_else(|| {
            unknown.set(true);
            Vec::new()
        })
    };
    let guard = Guard {
        installed: &installed,
        ..Guard::disk()
    };
    (project_with(cwd, &guard), unknown.get())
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
/// Refuses when the file cannot be read (broken, or written by a newer StackADE),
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

/// The recent project at `root`, as its path was recorded, whether or not its folder can be reached: `entries` leaves
/// out one on a drive that is gone as it does one that was deleted. Reads the projects file alone.
pub(crate) fn recorded(home: &Path, root: &str) -> Option<String> {
    let doc = store::read::<FileDoc>(&file(home)).ok().flatten()?;
    doc.projects.into_iter().map(|p| p.path).find(|p| same_path(p, root))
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

    /// A fake file guard: the walk refuses what `refuses` says and records each path it is asked about; no drive is
    /// remote unless `remote` names its letter; the installed distros are `installed` (none unless `with_installed`
    /// names them), and how often they were asked is counted. No real `wsl.exe` runs.
    struct Fake<'a> {
        refuses: &'a dyn Fn(&Path) -> bool,
        remote: &'a [char],
        installed: &'a [&'a str],
        asked: std::cell::RefCell<Vec<PathBuf>>,
        distros_asked: std::cell::Cell<usize>,
    }

    impl<'a> Fake<'a> {
        fn new(refuses: &'a dyn Fn(&Path) -> bool, remote: &'a [char]) -> Self {
            Fake {
                refuses,
                remote,
                installed: &[],
                asked: Default::default(),
                distros_asked: Default::default(),
            }
        }

        fn with_installed(self, installed: &'a [&'a str]) -> Self {
            Fake { installed, ..self }
        }

        fn distros(&self) -> Vec<String> {
            self.distros_asked.set(self.distros_asked.get() + 1);
            self.installed.iter().map(|d| d.to_string()).collect()
        }

        fn walk(&self, path: &Path) -> bool {
            self.asked.borrow_mut().push(path.to_path_buf());
            (self.refuses)(path)
        }

        fn asked(&self) -> Vec<PathBuf> {
            self.asked.borrow().clone()
        }
    }

    /// Whether the fake's walk was asked about a path with `text` in it.
    fn asked_about(fake: &Fake, text: &str) -> bool {
        fake.asked().iter().any(|p| p.to_string_lossy().contains(text))
    }

    /// A path a test names as off this PC: on the fake share `\\sharehost.invalid`, or on `H:`, the fake network drive. A
    /// fake refuses it, so a test whose earlier check regressed still never reads it: `H:` may really be mapped here.
    fn off_pc(path: &Path) -> bool {
        let text = path.to_string_lossy();
        text.contains("sharehost.invalid") || text.to_ascii_uppercase().starts_with("H:")
    }

    /// A junction at `link` whose target is gone, so following it finds nothing. Windows only: a junction needs no
    /// privilege there.
    #[cfg(windows)]
    fn dangling_junction(link: &Path) {
        let target = link.with_extension("gone");
        fs::create_dir_all(&target).unwrap();
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(link)
            .arg(&target)
            .output()
            .is_ok_and(|out| out.status.success());
        assert!(made, "no junction at {}", link.display());
        fs::remove_dir(&target).unwrap();
        assert!(fs::symlink_metadata(link).is_ok() && !link.exists());
    }

    /// `f` with the fake as the file guard.
    fn with_fake<T>(fake: &Fake, f: impl FnOnce(&Guard) -> T) -> T {
        let walk = |path: &Path| fake.walk(path);
        let remote = |letter: char| fake.remote.contains(&letter);
        let installed = || fake.distros();
        f(&Guard {
            links_refused: &walk,
            drive_is_remote: &remote,
            installed: &installed,
        })
    }

    /// `f` with the fake's walk and drives, and `installed` as the distros.
    #[cfg(windows)]
    fn with_list<T>(fake: &Fake, installed: &dyn Fn() -> Vec<String>, f: impl FnOnce(&Guard) -> T) -> T {
        let walk = |path: &Path| fake.walk(path);
        let remote = |letter: char| fake.remote.contains(&letter);
        f(&Guard {
            links_refused: &walk,
            drive_is_remote: &remote,
            installed,
        })
    }

    // #503: a `.git` the file guard refuses (a junction or symlink to `\\host.invalid\share`) is no checkout: the folder keeps its
    // own identity, and neither the climb nor HEAD goes on past it.
    #[test]
    fn a_dot_git_the_guard_refuses_is_no_checkout() {
        let outer = repo_with_head("ref: refs/heads/outer\n");
        let repo = outer.path().join("inner");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::write(repo.join(".git").join("HEAD"), "ref: refs/heads/inner\n").unwrap();
        let dot_git = repo.join(".git");
        let refuses = |path: &Path| path == dot_git;
        let fake = Fake::new(&refuses, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&repo, guard)), None);
        assert!(with_fake(&fake, |guard| read_head_with(&repo, guard)).is_none());
        assert!(fake.asked().contains(&dot_git), "{:?}", fake.asked());
        // The same folder, when the guard lets its `.git` through, is its own checkout.
        let fake = Fake::new(&|_| false, &[]);
        assert_eq!(
            with_fake(&fake, |guard| repo_root_with(&repo, guard)),
            Some(canonical(&repo))
        );
    }

    /// A main checkout `main` with a linked worktree `wt`, as git lays them out: `wt\.git` reads `gitdir:` with the
    /// worktree's git folder, whose `commondir` names the main `.git`. Gives the folder holding both, the worktree and
    /// its git folder.
    fn linked_worktree() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("main");
        let git = main.join(".git").join("worktrees").join("wt");
        fs::create_dir_all(&git).unwrap();
        fs::write(main.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/wt-branch\n").unwrap();
        fs::write(git.join("commondir"), "../..\n").unwrap();
        let work = dir.path().join("wt");
        fs::create_dir(&work).unwrap();
        fs::write(work.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
        (dir, work, git)
    }

    // #503: the local layout resolves as before through the guard against the disk: the worktree's branch from its own
    // HEAD, the main checkout as its root.
    #[test]
    fn a_linked_worktree_resolves_through_the_guard() {
        let (dir, work, _) = linked_worktree();
        assert_eq!(git_branch(&work), Some("wt-branch".into()));
        assert_eq!(repo_root(&work), Some(canonical(&dir.path().join("main"))));
        assert_eq!(
            repo_root(&dir.path().join("main").join("src")),
            Some(canonical(&dir.path().join("main")))
        );
    }

    // #503: a `gitdir:` that names a network path is never followed, so the walk is never even asked about it (asking
    // touches it), and the worktree is no checkout.
    #[test]
    fn a_gitdir_to_a_network_path_is_never_touched() {
        let (_dir, work, _) = linked_worktree();
        for named in [
            r"\\sharehost.invalid\share\g",
            "//sharehost.invalid/share/g",
            r"\\?\UNC\sharehost.invalid\share\g",
        ] {
            fs::write(work.join(".git"), format!("gitdir: {named}\n")).unwrap();
            let fake = Fake::new(&off_pc, &[]);
            assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None, "{named}");
            assert!(
                with_fake(&fake, |guard| read_head_with(&work, guard)).is_none(),
                "{named}"
            );
            assert!(!asked_about(&fake, "sharehost.invalid"), "{named}: {:?}", fake.asked());
        }
    }

    // #503: a `gitdir:` or `commondir` on a mapped network drive is refused by the drive's type before the walk, which
    // would touch it, is asked.
    #[test]
    fn a_pointer_to_a_network_drive_is_never_walked() {
        let (_dir, work, git) = linked_worktree();
        let on_h = |fake: &Fake| {
            fake.asked()
                .iter()
                .any(|p| p.to_string_lossy().to_ascii_uppercase().starts_with("H:"))
        };
        fs::write(work.join(".git"), "gitdir: h:/repo/.git/worktrees/wt\n").unwrap();
        let fake = Fake::new(&off_pc, &['H']);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None);
        assert!(with_fake(&fake, |guard| read_head_with(&work, guard)).is_none());
        assert!(!on_h(&fake), "{:?}", fake.asked());

        fs::write(work.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
        fs::write(git.join("commondir"), r"H:\repo\.git").unwrap();
        let fake = Fake::new(&off_pc, &['H']);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None);
        assert!(!on_h(&fake), "{:?}", fake.asked());
    }

    // #503: a pointer whose way the walk refuses (a link to a share on it, faked here on a local stand-in that holds a
    // valid git folder) is not followed: no branch, no root.
    #[test]
    fn a_pointer_the_walk_refuses_is_no_checkout() {
        let (dir, work, git) = linked_worktree();
        let main = dir.path().join("main");
        // The `gitdir:` target itself, and nothing in it: HEAD and `commondir` would let the read through.
        let refuses = |path: &Path| path == git;
        let fake = Fake::new(&refuses, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None);
        assert!(with_fake(&fake, |guard| read_head_with(&work, guard)).is_none());
        assert!(fake.asked().contains(&git), "{:?}", fake.asked());
        // The `commondir` file itself, then the folder it names.
        for refused in [git.join("commondir"), main.join(".git")] {
            let refuses = |path: &Path| path == refused;
            let fake = Fake::new(&refuses, &[]);
            assert_eq!(
                with_fake(&fake, |guard| repo_root_with(&work, guard)),
                None,
                "{}",
                refused.display()
            );
            assert!(fake.asked().contains(&refused), "{}", refused.display());
        }
        // A `commondir` that names a network path: the walk is never asked about it.
        fs::write(git.join("commondir"), r"\\sharehost.invalid\share\repo\.git").unwrap();
        let fake = Fake::new(&off_pc, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None);
        assert!(!asked_about(&fake, "sharehost.invalid"), "{:?}", fake.asked());
    }

    // #503: HEAD is read only when the walk lets it through: it may be a link too.
    #[test]
    fn a_head_the_walk_refuses_is_not_read() {
        let repo = repo_with_head("ref: refs/heads/x\n");
        let head = repo.path().join(".git").join("HEAD");
        let refuses = |path: &Path| path == head;
        let fake = Fake::new(&refuses, &[]);
        assert!(with_fake(&fake, |guard| read_head_with(repo.path(), guard)).is_none());
        let fake = Fake::new(&|_| false, &[]);
        assert!(matches!(
            with_fake(&fake, |guard| read_head_with(repo.path(), guard)),
            Some(Head::Branch(name)) if name == "x"
        ));
    }

    // #503: the folder itself is walked before any `.git` in or above it is looked at, since a look follows the links
    // above it.
    #[test]
    fn a_folder_the_walk_refuses_is_no_checkout() {
        let repo = repo_with_head("ref: refs/heads/x\n");
        let deep = repo.path().join("src");
        fs::create_dir(&deep).unwrap();
        let refuses = |path: &Path| path == deep;
        let fake = Fake::new(&refuses, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&deep, guard)), None);
        assert_eq!(fake.asked(), std::slice::from_ref(&deep));
    }

    // #503: a `.git` that is a link the guard refuses is judged before anything follows it. A junction whose target
    // can't be found shows the order: were it followed first, it would look like no `.git` at all, and the climb would
    // go on to the repository around it.
    #[cfg(windows)]
    #[test]
    fn a_refused_dot_git_link_is_judged_before_it_is_followed() {
        let outer = repo_with_head("ref: refs/heads/outer\n");
        let inner = outer.path().join("inner");
        fs::create_dir(&inner).unwrap();
        let dot_git = inner.join(".git");
        dangling_junction(&dot_git);
        let refuses = |path: &Path| path == dot_git;
        let fake = Fake::new(&refuses, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&inner, guard)), None);
        assert!(with_fake(&fake, |guard| read_head_with(&inner, guard)).is_none());
        assert!(fake.asked().contains(&dot_git), "{:?}", fake.asked());
    }

    // #503: the same for a pointer: a `gitdir:` or `commondir` that names a link the guard refuses means no checkout,
    // judged before the link is followed, inside a repository a fallback could find instead.
    #[cfg(windows)]
    #[test]
    fn a_refused_pointer_link_is_judged_before_it_is_followed() {
        let outer = repo_with_head("ref: refs/heads/outer\n");
        // A `gitdir:` that names the link.
        let work = outer.path().join("wt");
        fs::create_dir(&work).unwrap();
        let link = outer.path().join("gitdir-link");
        dangling_junction(&link);
        fs::write(work.join(".git"), format!("gitdir: {}\n", link.display())).unwrap();
        let refuses = |path: &Path| path == link;
        let fake = Fake::new(&refuses, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None);
        assert!(with_fake(&fake, |guard| read_head_with(&work, guard)).is_none());
        assert!(fake.asked().contains(&link), "{:?}", fake.asked());
        // A `commondir` that names the link: a fallback to the worktree's own checkout would give a root.
        let git = outer.path().join("main").join(".git").join("worktrees").join("wt");
        fs::create_dir_all(&git).unwrap();
        fs::write(git.join("HEAD"), "ref: refs/heads/wt-branch\n").unwrap();
        fs::write(work.join(".git"), format!("gitdir: {}\n", git.display())).unwrap();
        let common = outer.path().join("common-link");
        dangling_junction(&common);
        fs::write(git.join("commondir"), common.display().to_string()).unwrap();
        let refuses = |path: &Path| path == common;
        let fake = Fake::new(&refuses, &[]);
        assert_eq!(with_fake(&fake, |guard| repo_root_with(&work, guard)), None);
        assert!(fake.asked().contains(&common), "{:?}", fake.asked());
    }

    // #503, the owner's ruling of 2026-12-12: Git for Windows makes a worktree whose `gitdir:` names a WSL distro's
    // share (`//wsl.localhost/<distro>/…`, `\\wsl$\<distro>\…`), on that share or on a drive (a worktree on `C:` of a
    // repository in the distro). The pointer gets ADR 0008's WSL exception (`refused_except_wsl`): it is followed into an
    // installed distro, whichever share the checkout itself is on. The walk is still asked about the target; the fake
    // answers, so no share is touched.
    #[cfg(windows)]
    #[test]
    fn a_gitdir_into_an_installed_distro_is_followed() {
        let cases = [
            // A worktree on a drive, of a repository in the distro.
            (
                r"C:\work\wt",
                "//wsl.localhost/Ubuntu/home/me/repo/.git/worktrees/wt",
                r"\\wsl.localhost\Ubuntu\home\me\repo\.git\worktrees\wt",
            ),
            // A worktree on the distro's own share.
            (
                r"\\wsl.localhost\Ubuntu\home\me\wt",
                "//wsl.localhost/Ubuntu/home/me/repo/.git/worktrees/wt",
                r"\\wsl.localhost\Ubuntu\home\me\repo\.git\worktrees\wt",
            ),
            (
                r"\\wsl$\Ubuntu\home\me\wt",
                r"\\WSL$\ubuntu\home\me\repo\.git\worktrees\wt",
                r"\\WSL$\ubuntu\home\me\repo\.git\worktrees\wt",
            ),
            // The other server name of the same installed distro.
            (
                r"\\wsl.localhost\Ubuntu\home\me\wt",
                "//wsl$/Ubuntu/home/me/repo/.git/worktrees/wt",
                r"\\wsl$\Ubuntu\home\me\repo\.git\worktrees\wt",
            ),
        ];
        for (checkout, named, target) in cases {
            let fake = Fake::new(&|_| false, &[]).with_installed(&["Ubuntu"]);
            let got = with_fake(&fake, |guard| followed(Path::new(checkout), named, guard));
            assert_eq!(got.as_deref(), Some(Path::new(target)), "{checkout} -> {named}");
            assert_eq!(fake.asked(), [PathBuf::from(target)], "{named}");
        }
    }

    // #503, stackade-reviewer's round 2: on a cold start WSL has listed nothing yet, and the checkout finder's list
    // (`listed_or_asked_distros`, on a cache of the test's own here) waits for WSL's answer once, so a worktree on a drive
    // whose `gitdir:` names an installed distro keeps its checkout and its git folder, and an absolute `commondir` into
    // the distro is followed too. Once WSL has answered, the next lookup reads the list without waiting. The walk is
    // faked, so no share is touched; reading the git folder on the share needs a real distro.
    #[cfg(windows)]
    #[test]
    fn a_gitdir_into_a_distro_keeps_its_checkout_on_a_cold_start() {
        use crate::server::files::{Listing, listed_or_asked};
        use std::sync::Mutex;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::{Duration, Instant};
        static CACHE: Mutex<Option<(Instant, Listing)>> = Mutex::new(None);
        static ASKING: AtomicBool = AtomicBool::new(false);
        static WAITED: AtomicUsize = AtomicUsize::new(0);
        let fetch = |_: Duration| {
            WAITED.fetch_add(1, Ordering::SeqCst);
            Some(vec!["Ubuntu".to_string()])
        };
        let start = Instant::now();
        let at = |secs| move || start + Duration::from_secs(secs);
        let lists = |secs| move || listed_or_asked(&CACHE, &at(secs), &ASKING, fetch, |_| {});
        let fake = Fake::new(&|_| false, &[]);

        let (_dir, work, _) = linked_worktree();
        let named = "//wsl.localhost/Ubuntu/home/me/repo/.git/worktrees/wt";
        fs::write(work.join(".git"), format!("gitdir: {named}\n")).unwrap();
        let target = PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\repo\.git\worktrees\wt");
        assert_eq!(
            with_list(&fake, &lists(0), |guard| locate_git(&work, guard)),
            Some((tidy(&work), target.clone()))
        );
        assert_eq!(WAITED.load(Ordering::SeqCst), 1, "a cold start waits for WSL once");
        // An absolute `commondir` in that git folder, judged by the same list: WSL is not asked again.
        let common = with_list(&fake, &lists(60), |guard| {
            followed(&target, "//wsl.localhost/Ubuntu/home/me/repo/.git", guard)
        });
        assert_eq!(
            common.as_deref(),
            Some(Path::new(r"\\wsl.localhost\Ubuntu\home\me\repo\.git"))
        );
        assert_eq!(
            WAITED.load(Ordering::SeqCst),
            1,
            "an answered list is read without waiting"
        );
        // A local checkout never asks for the list.
        let (_dir, on_drive, _) = linked_worktree();
        assert!(with_list(&fake, &lists(120), |guard| locate_git(&on_drive, guard)).is_some());
        assert_eq!(WAITED.load(Ordering::SeqCst), 1);
    }

    // #503: every other network pointer stays refused before the walk is asked, whichever share the checkout is on: a
    // distro that isn't installed, a look-alike server, a verbatim or device spelling, a step up or a name Windows
    // reserves below the share, and a real host. A pointer that names no WSL share never asks for the distros.
    #[cfg(windows)]
    #[test]
    fn a_gitdir_anywhere_else_off_this_pc_is_never_walked() {
        let refused = [
            "//wsl.localhost/Debian/home/me/repo/.git",
            "//wsl.localhost.invalid/Ubuntu/home/me/repo/.git",
            r"\\?\UNC\wsl.localhost\Ubuntu\home\me\repo\.git",
            r"\\.\UNC\wsl.localhost\Ubuntu\home\me\repo\.git",
            "//wsl.localhost/Ubuntu/../../other.invalid/s/g",
            "//wsl.localhost/Ubuntu/home/CON/.git",
            "//wsl.localhost/Ubuntu/home/me/x:stream",
            "//wsl.localhost/Ubuntu/home/me/\0x",
            r"\\sharehost.invalid\Ubuntu\home\me\repo\.git",
        ];
        for checkout in [r"C:\work\wt", r"\\wsl.localhost\Ubuntu\home\me\wt"] {
            for named in refused {
                let fake = Fake::new(&|_| true, &[]).with_installed(&["Ubuntu"]);
                let got = with_fake(&fake, |guard| followed(Path::new(checkout), named, guard));
                assert_eq!(got, None, "{checkout} -> {named:?}");
                assert!(fake.asked().is_empty(), "{named:?}: {:?}", fake.asked());
            }
        }
        // A distro WSL no longer lists: the pointer that was followed above is refused.
        let fake = Fake::new(&|_| true, &[]).with_installed(&["Debian"]);
        let named = "//wsl.localhost/Ubuntu/home/me/repo/.git/worktrees/wt";
        assert_eq!(
            with_fake(&fake, |guard| followed(Path::new(r"C:\work\wt"), named, guard)),
            None
        );
        assert!(fake.asked().is_empty(), "{:?}", fake.asked());
        // A real host, or a local pointer: WSL is never asked.
        for named in [
            r"\\sharehost.invalid\s\repo\.git",
            r"C:\work\repo\.git\worktrees\wt",
            "../repo/.git",
        ] {
            let fake = Fake::new(&off_pc, &[]).with_installed(&["Ubuntu"]);
            with_fake(&fake, |guard| followed(Path::new(r"C:\work\wt"), named, guard));
            assert_eq!(fake.distros_asked.get(), 0, "{named}");
        }
    }

    // #503: a submodule's `.git` file names its git folder relative to the submodule's own folder, wherever in it the
    // folder asked about is.
    #[test]
    fn a_relative_gitdir_starts_at_the_checkout() {
        let outer = repo_with_head("ref: refs/heads/outer\n");
        let modules = outer.path().join(".git").join("modules").join("sub");
        fs::create_dir_all(&modules).unwrap();
        fs::write(modules.join("HEAD"), "ref: refs/heads/sub-branch\n").unwrap();
        let sub = outer.path().join("sub");
        let deep = sub.join("src").join("deep");
        fs::create_dir_all(&deep).unwrap();
        fs::write(sub.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
        assert_eq!(git_branch(&deep), Some("sub-branch".into()));
        assert_eq!(repo_root(&deep), Some(canonical(&sub)));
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
        let missing = drive_root.join("stackade-missing-probe").join("..");
        let nested = drive_root.join("stackade-a").join("stackade-b").join("..").join("..");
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
