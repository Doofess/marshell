//! Tasks: git worktrees that Marshell made, kept in `~/.marshell/tasks.json`.
//! Creating one runs a single git command, and the user sees that command before it runs.

use crate::git::{self, GitStep};
use crate::projects;
use crate::scripts;
use crate::server::AppState;
use crate::store::{self, Versioned};
use marshell_protocol::api::{
    ChangedFile, MergeOutcome, MergePlan, MergeRequest, RemovePlan, RemoveRequest, SessionInfo, SessionState, Task,
    TaskChanges, TaskCreateRequest, TaskPlan,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The longest task name made from a prompt.
const MAX_NAME: usize = 40;

#[derive(Serialize, Deserialize, Default)]
struct FileDoc {
    tasks: Vec<Task>,
}

impl Versioned for FileDoc {
    const VERSION: u32 = 1;
}

fn file(home: &Path) -> PathBuf {
    home.join("tasks.json")
}

/// `create` reads the file, makes the worktree and writes the file; two at once could pick the
/// same name. Held for all of it.
static TASKS_LOCK: Mutex<()> = Mutex::new(());

/// A folder-and-branch-safe name from free text: lowercase ASCII, every run of other characters
/// becomes one `-`, and at most 40 characters (cut at a `-` when there is one). May be empty.
pub fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let mut out = out.trim_matches('-').to_string();
    if out.len() > MAX_NAME {
        // Everything is ASCII here, so byte positions are character positions.
        let cut = out[..=MAX_NAME].rfind('-').unwrap_or(MAX_NAME);
        out.truncate(cut);
    }
    out.trim_matches('-').to_string()
}

/// The tasks in the file, oldest first. A missing, broken or newer-version file gives none.
pub fn list(home: &Path) -> Vec<Task> {
    let doc = store::read::<FileDoc>(&file(home)).unwrap_or_else(|err| {
        tracing::warn!("ignoring tasks file: {err:#}");
        None
    });
    doc.unwrap_or_default().tasks
}

pub fn find(home: &Path, id: &str) -> Option<Task> {
    list(home).into_iter().find(|t| t.id == id)
}

/// The task whose worktree is `checkout` (the same folder, whichever way each is spelled).
pub fn task_at(home: &Path, checkout: &Path) -> Option<Task> {
    let checkout = checkout.to_string_lossy();
    list(home)
        .into_iter()
        .find(|t| projects::is_inside(&t.path, &checkout) && projects::is_inside(&checkout, &t.path))
}

fn new_id() -> String {
    let mut bytes = [0u8; 4];
    getrandom::fill(&mut bytes).expect("the OS random number generator failed");
    hex::encode(bytes)
}

fn folder_name(dir: &Path) -> String {
    dir.file_name().map_or_else(
        || dir.to_string_lossy().into_owned(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Whether the branch exists. A read-only question, so it is not shown to the user.
fn branch_exists(repo: &Path, branch: &str) -> Result<bool, String> {
    let reference = format!("refs/heads/{branch}");
    git::run(repo, &["rev-parse", "--verify", "--quiet", &reference])
        .map(|out| out.ok)
        .map_err(|e| format!("{e:#}"))
}

/// What creating a task named after `name` in the repository holding `cwd` would do, with the
/// git steps that do it. The steps shown to the user and the steps run are the same list.
pub fn plan_create(home: &Path, cwd: &Path, name: &str, _now_ms: u64) -> Result<(TaskPlan, Vec<GitStep>), String> {
    let root = projects::repo_root(cwd).ok_or_else(|| {
        format!(
            "{} isn't a git repository, so it can't have a task worktree.",
            folder_name(cwd)
        )
    })?;
    let repo_name = folder_name(&root);
    let base = projects::head_branch(&root)
        .ok_or_else(|| format!("{repo_name} is on a detached HEAD. Check out a branch first."))?;

    let folder = home.join("worktrees").join(&repo_name);
    let taken: Vec<String> = list(home)
        .into_iter()
        .filter(|t| projects::same_path(&t.repo_root, &root.to_string_lossy()))
        .map(|t| t.name)
        .collect();
    let wanted = slug(name);
    let mut n = 1u32;
    let (task_name, branch, path) = loop {
        // An empty slug starts at task-1; a name that is taken gets -2, -3 ...
        let candidate = match (wanted.is_empty(), n) {
            (true, n) => format!("task-{n}"),
            (false, 1) => wanted.clone(),
            (false, n) => format!("{wanted}-{n}"),
        };
        let branch = format!("marshell/{candidate}");
        let path = folder.join(&candidate);
        if !taken.contains(&candidate) && !path.exists() && !branch_exists(&root, &branch)? {
            break (candidate, branch, path);
        }
        n += 1;
        if n > 1000 {
            return Err("Couldn't find a free name for the task.".into());
        }
    };

    let step = GitStep {
        dir: root.clone(),
        args: vec![
            "worktree".into(),
            "add".into(),
            "-b".into(),
            branch.clone(),
            path.to_string_lossy().into_owned(),
            base.clone(),
        ],
    };
    let plan = TaskPlan {
        name: task_name,
        branch,
        base_branch: base,
        repo_root: root.to_string_lossy().into_owned(),
        path: path.to_string_lossy().into_owned(),
        commands: vec![git::display(&step)],
    };
    Ok((plan, vec![step]))
}

/// Makes the worktree and records the task. Plans again first, so the name is free right now, and
/// refuses when that plan's commands aren't the ones the user was shown. Nothing is recorded when git fails.
pub fn create(home: &Path, req: &TaskCreateRequest, now_ms: u64) -> Result<Task, String> {
    let _guard = TASKS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // A file we can't read (broken, or from a newer Marshell) stops us before anything is made.
    let mut doc = store::read::<FileDoc>(&file(home))
        .map_err(|e| format!("Couldn't read the task list: {e:#}"))?
        .unwrap_or_default();

    let (plan, steps) = plan_create(home, Path::new(&req.cwd), &req.name, now_ms)?;
    if plan.commands != req.commands {
        return Err(CHANGED.into());
    }
    git::run_steps(&steps)
        .map_err(|failure| format!("Couldn't create the worktree. Git said: {}", git::said(&failure.output)))?;

    let task = Task {
        id: new_id(),
        name: plan.name,
        branch: plan.branch,
        base_branch: plan.base_branch,
        repo_root: plan.repo_root,
        path: plan.path,
        created_ms: now_ms,
        folder_missing: false,
    };
    doc.tasks.push(task.clone());
    store::write(&file(home), &doc)
        .map_err(|e| format!("The worktree was created, but the task couldn't be saved: {e:#}"))?;
    Ok(task)
}

/// The most diff text one answer carries.
pub(crate) const MAX_DIFF: usize = 4 * 1024 * 1024;
/// An untracked file bigger than this is named, not shown.
pub(crate) const MAX_UNTRACKED: u64 = 256 * 1024;
/// An untracked file is binary when these leading bytes hold a NUL.
pub(crate) const BINARY_SNIFF: usize = 8 * 1024;

/// Runs a read-only git command in the task folder and gives its output, or one sentence.
fn read(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git::run(dir, args).map_err(|e| format!("{e:#}"))?;
    if out.ok {
        Ok(out.stdout)
    } else {
        Err(format!(
            "Couldn't list the task's changes. Git said: {}",
            git::said(&out)
        ))
    }
}

/// `git diff --name-status -z`: a status, then a path (two paths for a rename or copy).
fn tracked_files(name_status: &str) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut parts = name_status.split('\0').filter(|p| !p.is_empty());
    while let Some(code) = parts.next() {
        let letter = code.chars().next().unwrap_or('M');
        let first = parts.next();
        // A rename or copy lists the old path, then the new one; the new one is used.
        let path = if matches!(letter, 'R' | 'C') {
            parts.next()
        } else {
            first
        };
        let Some(path) = path else { break };
        let status = match letter {
            'A' | 'C' => "added",
            'D' => "deleted",
            'R' => "renamed",
            _ => "modified",
        };
        files.push(ChangedFile {
            path: path.to_string(),
            status: status.into(),
        });
    }
    files
}

/// An untracked file written as the diff git would show for a new file. A binary or large file is
/// only named.
pub(crate) fn untracked_diff(dir: &Path, path: &str) -> String {
    let full = dir.join(path);
    let Ok(meta) = std::fs::metadata(&full) else {
        return String::new();
    };
    if meta.len() > MAX_UNTRACKED {
        return format!("{}Large file {path}\n", new_file_header(path));
    }
    let Ok(bytes) = std::fs::read(&full) else {
        return String::new();
    };
    if bytes[..bytes.len().min(BINARY_SNIFF)].contains(&0) {
        return format!("{}Binary file {path}\n", new_file_header(path));
    }
    let text = String::from_utf8_lossy(&bytes);
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = new_file_header(path);
    out.push_str(&format!("--- /dev/null\n+++ b/{path}\n"));
    if lines.is_empty() {
        // An empty file has no hunk.
        return out;
    }
    out.push_str(&format!("@@ -0,0 +1,{} @@\n", lines.len()));
    for line in lines {
        out.push('+');
        out.push_str(line);
        if !line.ends_with('\n') {
            out.push_str("\n\\ No newline at end of file\n");
        }
    }
    out
}

/// The header lines that open one file's section of a diff, for a new file.
pub(crate) fn new_file_header(path: &str) -> String {
    format!("diff --git a/{path} b/{path}\nnew file mode 100644\n")
}

/// Cuts the diff to at most `max` bytes without leaving half a file: back to the start of the last
/// `diff --git` line that begins inside the cap. When that is the first line (one huge file), the
/// cut is just after the last line break.
pub(crate) fn cut_diff(text: &mut String, max: usize) {
    let head = &text.as_bytes()[..max];
    let marker = b"\ndiff --git ";
    let section = head.windows(marker.len()).rposition(|w| w == marker);
    let keep = match section {
        Some(i) => i + 1,
        None => head.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1),
    };
    text.truncate(keep);
}

/// What the task's folder holds beyond its base branch: committed, uncommitted and untracked
/// work. Read-only git calls, so none are shown to the user.
pub fn changes(task: &Task) -> Result<TaskChanges, String> {
    let dir = Path::new(&task.path);
    let base = task.base_branch.as_str();
    let merge_base = read(dir, &["merge-base", base, "HEAD"])?;
    let merge_base = merge_base.trim();

    // Prefixes and textconv are set here so a user's git config can't change the section headers.
    let diff_args = [
        "diff",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        merge_base,
    ];
    let mut diff = read(dir, &diff_args)?;
    let mut files = tracked_files(&read(dir, &["diff", "--name-status", "-z", merge_base])?);

    let untracked = read(dir, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    for path in untracked.split('\0').filter(|p| !p.is_empty()) {
        files.push(ChangedFile {
            path: path.to_string(),
            status: "untracked".into(),
        });
        // Past the cap nothing more is shown, but the file is still listed.
        if diff.len() <= MAX_DIFF {
            diff.push_str(&untracked_diff(dir, path));
        }
    }
    let truncated = diff.len() > MAX_DIFF;
    if truncated {
        cut_diff(&mut diff, MAX_DIFF);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));

    let ahead = read(dir, &["rev-list", "--count", &format!("{base}..HEAD")])?
        .trim()
        .parse()
        .unwrap_or(0);
    let uncommitted = !read(dir, &["status", "--porcelain"])?.trim().is_empty();
    Ok(TaskChanges {
        files,
        diff,
        truncated,
        ahead,
        uncommitted,
    })
}

/// Two merges into the same checkout at once would trip over each other, and a removal must not
/// start under a merge. Held for all of `merge` and all of `remove`. Always taken before
/// `TASKS_LOCK`, never after it.
static MERGE_LOCK: Mutex<()> = Mutex::new(());

/// A read-only git question asked in `dir`; the error is one sentence.
fn ask(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = git::run(dir, args).map_err(|e| format!("{e:#}"))?;
    if out.ok {
        Ok(out.stdout)
    } else {
        Err(format!(
            "Couldn't read {}. Git said: {}",
            folder_name(dir),
            git::said(&out)
        ))
    }
}

/// The first reason the merge can't go ahead, or None.
fn merge_blocker(task: &Task, message: &str) -> Result<Option<String>, String> {
    let repo = Path::new(&task.repo_root);
    let repo_name = folder_name(repo);
    // Tracked changes in the base would be mixed into the squash commit. Untracked files are the
    // user's own and stay out of it.
    if !ask(repo, &["status", "--porcelain", "--untracked-files=no"])?
        .trim()
        .is_empty()
    {
        return Ok(Some(format!(
            "{repo_name} has uncommitted changes. Commit or stash them, then merge."
        )));
    }
    let on = projects::head_branch(repo);
    if on.as_deref() != Some(task.base_branch.as_str()) {
        let on = on.unwrap_or_else(|| "a detached HEAD".into());
        return Ok(Some(format!(
            "{repo_name} is on {on}, not {}. Switch it to {}, then merge.",
            task.base_branch, task.base_branch
        )));
    }
    let dir = Path::new(&task.path);
    // Mid-rebase, mid-pick, with conflicts left or off the branch, `add -A` would commit conflict markers to some other HEAD and
    // the squash of the branch would leave that work out.
    match folder_state(task)? {
        FolderState::OnBranch => {}
        FolderState::Rebasing => {
            return Ok(Some(
                "A rebase is in progress in the task folder. Finish or abort it there, then merge.".into(),
            ));
        }
        FolderState::Merging => {
            return Ok(Some(
                "A merge is in progress in the task folder. Finish or abort it there, then merge.".into(),
            ));
        }
        FolderState::Picking => {
            return Ok(Some(
                "A cherry-pick or revert is in progress in the task folder. Finish or abort it there, then merge."
                    .into(),
            ));
        }
        FolderState::Conflicted => {
            return Ok(Some(
                "The task folder has files with unresolved conflicts. Resolve them there, then merge.".into(),
            ));
        }
        FolderState::OffBranch => {
            return Ok(Some(format!(
                "{} isn't checked out in the task folder. Check it out there, then merge.",
                task.branch
            )));
        }
    }
    let ahead = ask(dir, &["rev-list", "--count", &format!("{}..HEAD", task.base_branch)])?;
    if ahead.trim() == "0" && !worktree_dirty(dir)? {
        return Ok(Some(no_changes(task)));
    }
    if message.is_empty() {
        return Ok(Some("Write a commit message.".into()));
    }
    Ok(None)
}

/// Where the task folder's checkout stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FolderState {
    /// HEAD is the task branch and nothing is halfway.
    OnBranch,
    /// A rebase stopped halfway (git's `rebase-merge` or `rebase-apply` folder is there).
    Rebasing,
    /// A merge stopped halfway (`MERGE_HEAD` is there).
    Merging,
    /// A cherry-pick or revert stopped halfway (`CHERRY_PICK_HEAD`, `REVERT_HEAD` or `sequencer`).
    Picking,
    /// Files still have unresolved conflicts, with nothing halfway (for example after `stash pop`).
    Conflicted,
    /// HEAD is detached or on another branch.
    OffBranch,
}

/// Reads the task folder's state with read-only git calls and a look in its git folder.
fn folder_state(task: &Task) -> Result<FolderState, String> {
    let dir = Path::new(&task.path);
    let git_dir = ask(dir, &["rev-parse", "--git-dir"])?;
    let git_dir = Path::new(git_dir.trim());
    // A worktree answers with an absolute path; a relative one is relative to the folder.
    let git_dir = if git_dir.is_absolute() {
        git_dir.to_path_buf()
    } else {
        dir.join(git_dir)
    };
    if git_dir.join("rebase-merge").exists() || git_dir.join("rebase-apply").exists() {
        return Ok(FolderState::Rebasing);
    }
    if git_dir.join("MERGE_HEAD").exists() {
        return Ok(FolderState::Merging);
    }
    if ["CHERRY_PICK_HEAD", "REVERT_HEAD", "sequencer"]
        .iter()
        .any(|name| git_dir.join(name).exists())
    {
        return Ok(FolderState::Picking);
    }
    if !ask(dir, &["ls-files", "-u"])?.trim().is_empty() {
        return Ok(FolderState::Conflicted);
    }
    // `symbolic-ref -q` prints nothing and fails on a detached HEAD; that is an answer, not an error.
    let head = git::run(dir, &["symbolic-ref", "-q", "HEAD"]).map_err(|e| format!("{e:#}"))?;
    let on = head.ok && head.stdout.trim() == format!("refs/heads/{}", task.branch);
    Ok(if on {
        FolderState::OnBranch
    } else {
        FolderState::OffBranch
    })
}

/// How many commits the folder's HEAD has that neither the base nor the branch holds (made on a
/// detached HEAD or during a rebase). None when git can't say.
fn head_only_commits(task: &Task, branch_there: bool) -> Option<u32> {
    let mut args = vec!["rev-list", "--count", "HEAD", "--not", task.base_branch.as_str()];
    if branch_there {
        args.push(task.branch.as_str());
    }
    let out = git::run(Path::new(&task.path), &args).ok().filter(|o| o.ok)?;
    out.stdout.trim().parse().ok()
}

/// Whether the task folder has anything `git add -A` would commit.
fn worktree_dirty(dir: &Path) -> Result<bool, String> {
    Ok(!ask(dir, &["status", "--porcelain"])?.trim().is_empty())
}

/// What merging the task into its base branch would run, with the git steps that run it. The
/// steps are the task folder's own commit (when it has uncommitted work), then the squash and the
/// commit in the base checkout; the last two are always the base checkout's. A blocker is a
/// reason it can't go ahead; the commands are still listed so the sheet can show them.
/// `open_sessions` is how many running sessions the removal (when asked for) would close.
pub fn plan_merge(task: &Task, req: &MergeRequest, open_sessions: u32, home: &Path) -> (MergePlan, Vec<GitStep>) {
    let message = req.message.trim();
    let step = |dir: &str, args: &[&str]| GitStep {
        dir: PathBuf::from(dir),
        args: args.iter().map(|a| a.to_string()).collect(),
    };
    let mut steps = Vec::new();
    // If the folder can't be read the question comes back below as the blocker.
    if worktree_dirty(Path::new(&task.path)).unwrap_or(false) {
        steps.push(step(&task.path, &["add", "-A"]));
        steps.push(step(&task.path, &["commit", "-q", "-m", message]));
    }
    steps.push(step(&task.repo_root, &["merge", "--squash", "--ff", &task.branch]));
    steps.push(step(&task.repo_root, &["commit", "-q", "-m", message]));
    let mut warnings = Vec::new();
    let mut teardown = None;
    if req.remove && own_branch(task) {
        let dir = Path::new(&task.path);
        if dir.exists() {
            teardown = teardown_for(dir, home, &mut warnings);
        }
        // By then the merge has committed the folder's work and the branch is in the base, and the removal goes ahead
        // only if the folder is still clean; `--force` is for what the teardown leaves in it.
        let force = teardown.is_some();
        steps.extend(removal_steps(task, Worktree::Remove { force }, true));
        warnings.extend(sessions_line(open_sessions));
    }

    let blocker = merge_blocker(task, message).unwrap_or_else(Some);
    let plan = MergePlan {
        commands: steps.iter().map(git::display).collect(),
        warnings,
        blocker,
        teardown,
    };
    (plan, steps)
}

/// Puts the base checkout back after a squash or commit that failed halfway. Not a shown
/// command: it only undoes what the shown command changed, in a checkout that was clean.
/// When that fails too, the sentence that tells the user what to run themselves.
fn restore_base(repo: &Path) -> Option<String> {
    match git::run(repo, &["reset", "-q", "--merge"]) {
        Ok(out) if out.ok => None,
        _ => {
            let name = folder_name(repo);
            Some(format!("Couldn't put {name} back. Run git reset --merge in {name}."))
        }
    }
}

/// `reason`, followed by the restore sentence when the restore failed.
fn with_restore_note(reason: String, note: Option<String>) -> MergeOutcome {
    let reason = match note {
        Some(note) => format!("{reason} {note}"),
        None => reason,
    };
    MergeOutcome::Failed { reason }
}

/// Squashes the task into its base branch as one commit. Plans again first and stops when the
/// commands or warnings differ from the ones the user was shown, or at a blocker. When the
/// squash or the commit fails, the base checkout is put back as it was.
pub fn merge(st: &AppState, task: &Task, req: &MergeRequest) -> MergeOutcome {
    merge_with_timeout(st, task, req, TEARDOWN_TIMEOUT)
}

fn merge_with_timeout(st: &AppState, task: &Task, req: &MergeRequest, teardown_timeout: Duration) -> MergeOutcome {
    let _guard = MERGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let failed = |reason: String| MergeOutcome::Failed { reason };
    let (plan, steps) = plan_merge(task, req, running_sessions(st, task), st.home());
    if plan.commands != req.commands || plan.warnings != req.warnings || plan.teardown != req.teardown {
        return failed(CHANGED.into());
    }
    if let Some(blocker) = plan.blocker {
        return failed(blocker);
    }
    let repo = Path::new(&task.repo_root);
    // The removal steps (when asked for) come last, after the base checkout's squash and commit.
    let removal_len = if req.remove && own_branch(task) { 2 } else { 0 };
    let (merge_steps, removal_steps) = steps.split_at(steps.len() - removal_len);
    let (worktree_steps, base_steps) = merge_steps.split_at(merge_steps.len() - 2);

    if let Err(f) = git::run_steps(worktree_steps) {
        return failed(format!(
            "Couldn't commit the task's changes. Git said: {}",
            git::said(&f.output)
        ));
    }

    // The branch as the merge is about to take it. A removal only goes ahead if it is still here.
    let merged_tip = branch_tip(repo, &task.branch);

    if let Err(f) = git::run_steps(&base_steps[..1]) {
        // A conflict leaves the files git couldn't merge in the index; list them, then undo.
        let conflicts = git::run(repo, &["diff", "--name-only", "--diff-filter=U"])
            .map(|out| out.stdout)
            .unwrap_or_default();
        let files: Vec<String> = conflicts
            .lines()
            .map(str::to_string)
            .filter(|l| !l.is_empty())
            .collect();
        let note = restore_base(repo);
        return match (files.is_empty(), note) {
            (false, None) => MergeOutcome::Conflict { files },
            // The file list doesn't help when the base wasn't put back.
            (false, note) => with_restore_note("Couldn't merge.".into(), note),
            (true, note) => with_restore_note(format!("Couldn't merge. Git said: {}", git::said(&f.output)), note),
        };
    }

    // A squash that stages nothing (the task's work is already in the base) has nothing to commit.
    if git::run(repo, &["diff", "--cached", "--quiet"]).is_ok_and(|out| out.ok) {
        return with_restore_note(no_changes(task), restore_base(repo));
    }

    if let Err(f) = git::run_steps(&base_steps[1..]) {
        let note = restore_base(repo);
        return with_restore_note(
            format!(
                "Couldn't commit on {}. Git said: {}",
                task.base_branch,
                git::said(&f.output)
            ),
            note,
        );
    }

    // The merge is done. When the removal fails the merge still stands, so it is not a failure.
    if removal_steps.is_empty() {
        return MergeOutcome::Merged {
            removed: false,
            removal_note: None,
            notes: Vec::new(),
        };
    }
    // Work that reached the task after the merge took its branch is not in the merge. Deleting the
    // branch or the folder would lose it, and the user never saw that in the commands. Checked
    // before the sessions are closed, so a removal that won't happen closes nothing; and again
    // after, because a live agent could commit between the first check and the kill.
    let kept = |why: String| {
        tracing::warn!("merged {}, but kept it: {why}", task.branch);
        MergeOutcome::Merged {
            removed: false,
            removal_note: Some(why),
            notes: Vec::new(),
        }
    };
    if let Some(why) = changed_since(task, merged_tip.as_deref()) {
        return kept(why);
    }
    close_sessions(st, task);
    if let Some(why) = changed_since(task, merged_tip.as_deref()) {
        return kept(why);
    }
    // The teardown is the one the plan showed (the re-plan above matched it), and runs after the checks that keep the worktree.
    let teardown = plan.teardown.as_deref().map(|script| (script, teardown_timeout));
    match run_removal(st, task, teardown, removal_steps) {
        Ok(notes) => MergeOutcome::Merged {
            removed: true,
            removal_note: None,
            notes,
        },
        Err(reason) => kept(reason),
    }
}

/// Why the task can't be removed after its merge, in one sentence: its branch moved on from the
/// commit the merge took, or its folder holds something new. None when it is as the merge left it.
fn changed_since(task: &Task, merged_tip: Option<&str>) -> Option<String> {
    let repo = Path::new(&task.repo_root);
    if merged_tip.is_none() || branch_tip(repo, &task.branch).as_deref() != merged_tip {
        return Some(format!(
            "{} got new commits during the merge, so the worktree was kept.",
            task.branch
        ));
    }
    if worktree_dirty(Path::new(&task.path)).unwrap_or(true) {
        return Some("The task folder changed during the merge, so the worktree was kept.".into());
    }
    None
}

/// What `merge` and `remove` say when the commands they plan are not the ones the user saw.
const CHANGED: &str = "The task changed while you were reading the commands. Review them again.";

/// The sentence for a merge with nothing to merge. Also the blocker's.
fn no_changes(task: &Task) -> String {
    format!("{} has no changes to merge.", task.branch)
}

/// The git steps that remove a task: its worktree (`--force` when it holds work that git would
/// refuse to delete), then its branch. Both run in the repository, not in the folder going away.
fn removal_steps(task: &Task, worktree: Worktree, branch: bool) -> Vec<GitStep> {
    let step = |args: Vec<String>| GitStep {
        dir: PathBuf::from(&task.repo_root),
        args,
    };
    let mut steps = Vec::new();
    match worktree {
        Worktree::Remove { force } => {
            let mut args = vec!["worktree".to_string(), "remove".to_string()];
            if force {
                args.push("--force".into());
            }
            args.push(task.path.clone());
            steps.push(step(args));
        }
        Worktree::Prune => steps.push(step(vec!["worktree".into(), "prune".into()])),
        Worktree::Keep => {}
    }
    if branch {
        steps.push(step(vec!["branch".into(), "-D".into(), task.branch.clone()]));
    }
    steps
}

/// What the removal does about the worktree.
#[derive(Clone, Copy)]
enum Worktree {
    /// Nothing is left of it.
    Keep,
    /// Git lists it and its folder is there.
    Remove { force: bool },
    /// Git's record of it is stale (its folder is gone), or git has already dropped the record.
    Prune,
}

/// Marshell only creates `marshell/` branches, and only removes those.
const OWN_BRANCH_ONLY: &str = "Marshell only removes its own marshell/ branches.";

fn own_branch(task: &Task) -> bool {
    task.branch.starts_with("marshell/")
}

/// Whether git lists a worktree at the task's folder. Git prints the paths with forward slashes.
fn worktree_listed(task: &Task) -> Result<bool, String> {
    let out =
        git::run(Path::new(&task.repo_root), &["worktree", "list", "--porcelain"]).map_err(|e| format!("{e:#}"))?;
    if !out.ok {
        return Err(git::said(&out).to_string());
    }
    let slashed = |p: &str| p.replace('\\', "/").trim_start_matches("//?/").to_string();
    let ours = slashed(&task.path);
    Ok(out
        .stdout
        .lines()
        .filter_map(|l| l.strip_prefix("worktree "))
        .any(|p| projects::same_path(&slashed(p), &ours)))
}

/// The commit the branch points at, when it can be read.
fn branch_tip(repo: &Path, branch: &str) -> Option<String> {
    let reference = format!("refs/heads/{branch}");
    let out = git::run(repo, &["rev-parse", "--verify", "--quiet", &reference])
        .ok()
        .filter(|o| o.ok)?;
    Some(out.stdout.trim().to_string())
}

/// How many commits the branch has that its base lacks, when the base doesn't already hold the
/// same files (a squash merge leaves the commits behind but the files in the base). None when git
/// can't say.
fn unmerged_commits(task: &Task) -> Option<u32> {
    let repo = Path::new(&task.repo_root);
    let range = format!("{}..{}", task.base_branch, task.branch);
    let count = git::run(repo, &["rev-list", "--count", &range]).ok().filter(|o| o.ok)?;
    let count: u32 = count.stdout.trim().parse().ok()?;
    let same_files = git::run(repo, &["diff", "--quiet", &task.base_branch, &task.branch, "--"])
        .ok()
        .is_some_and(|o| o.ok);
    Some(if same_files { 0 } else { count })
}

/// What removing the task would run and lose, with the git steps that run it. `open_sessions` is
/// how many running sessions the removal would close. The steps shown are the steps run.
pub fn plan_remove(task: &Task, open_sessions: u32, home: &Path) -> (RemovePlan, Vec<GitStep>) {
    if !own_branch(task) {
        let plan = RemovePlan {
            commands: Vec::new(),
            warnings: vec![OWN_BRANCH_ONLY.to_string()],
            sessions: 0,
            teardown: None,
        };
        return (plan, Vec::new());
    }
    let dir = Path::new(&task.path);
    let repo = Path::new(&task.repo_root);
    // A folder or branch that is already gone leaves nothing to run for it, so a removal that
    // stopped halfway can be finished.
    let folder_there = dir.exists();
    // The repo's teardown runs only when its scripts are allowed; otherwise the person is told it won't.
    let mut teardown_warnings = Vec::new();
    let teardown = if folder_there {
        teardown_for(dir, home, &mut teardown_warnings)
    } else {
        None
    };
    let dirty = folder_there && worktree_dirty(dir).unwrap_or(false);
    let branch_there = branch_exists(repo, &task.branch).unwrap_or(true);
    // When git can't say, it is taken as listed: the plain removal is the one that fails loudly.
    let listed = worktree_listed(task).unwrap_or(true);
    let worktree = match (folder_there, listed) {
        (true, true) => Worktree::Remove {
            force: dirty || teardown.is_some(),
        },
        // A half-done removal: git let go of the worktree but the folder stayed behind.
        (true, false) => Worktree::Prune,
        // Deleted by hand: git still lists it as prunable.
        (false, true) => Worktree::Prune,
        (false, false) => Worktree::Keep,
    };
    let steps = removal_steps(task, worktree, branch_there);

    let mut warnings = Vec::new();
    // A teardown can leave files in the folder (a log, a cache), which only `--force` removes. The second plan, made
    // after the sessions close, still catches anything an agent wrote.
    if matches!(worktree, Worktree::Remove { .. }) && dirty {
        warnings.push("The worktree has uncommitted changes. Removing deletes them.".to_string());
    }
    if folder_there && !listed {
        warnings.push(format!(
            "Git no longer lists the worktree. Its folder {} is left on disk.",
            task.path
        ));
    }
    if folder_there && listed {
        // Fail closed: a folder whose state can't be read may hold work the branch doesn't.
        let state = folder_state(task);
        match state {
            Ok(FolderState::OnBranch) => {}
            Ok(FolderState::Rebasing) => {
                warnings.push("A rebase is in progress in the task folder. Removing abandons it.".into())
            }
            Ok(FolderState::Merging) => {
                warnings.push("A merge is in progress in the task folder. Removing abandons it.".into())
            }
            Ok(FolderState::Picking) => {
                warnings.push("A cherry-pick or revert is in progress in the task folder. Removing abandons it.".into())
            }
            Ok(FolderState::Conflicted) => warnings.push("The task folder has files with unresolved conflicts.".into()),
            Ok(FolderState::OffBranch) => {
                warnings.push(format!("{} isn't checked out in the task folder.", task.branch))
            }
            Err(_) => warnings.push("Couldn't read the task folder's state. Removing may lose work in it.".into()),
        }
        let also = if branch_there {
            format!("{} or {}", task.base_branch, task.branch)
        } else {
            task.base_branch.clone()
        };
        // On the branch, HEAD is the branch: the branch's own line below counts its commits.
        let counted = if state == Ok(FolderState::OnBranch) && branch_there {
            Some(0)
        } else {
            head_only_commits(task, branch_there)
        };
        match counted {
            Some(0) => {}
            Some(1) => warnings.push(format!(
                "The task folder has 1 commit that isn't on {also}. Removing deletes it."
            )),
            Some(n) => warnings.push(format!(
                "The task folder has {n} commits that aren't on {also}. Removing deletes them."
            )),
            None => warnings.push(format!(
                "Couldn't tell whether the task folder has commits that aren't on {also}. Removing may delete them."
            )),
        }
    }
    if branch_there {
        match unmerged_commits(task) {
            Some(1) => warnings.push(format!(
                "{} has 1 commit that isn't on {}. Removing deletes it.",
                task.branch, task.base_branch
            )),
            Some(n) if n > 1 => warnings.push(format!(
                "{} has {n} commits that aren't on {}. Removing deletes them.",
                task.branch, task.base_branch
            )),
            Some(_) => {}
            // Fail closed: if git can't say, the user is told the branch may hold unseen work.
            None => warnings.push(format!(
                "Couldn't tell whether {} has commits that aren't on {}. Removing deletes the branch.",
                task.branch, task.base_branch
            )),
        }
    }
    warnings.extend(teardown_warnings);
    warnings.extend(sessions_line(open_sessions));
    let plan = RemovePlan {
        commands: steps.iter().map(git::display).collect(),
        warnings,
        sessions: open_sessions,
        teardown,
    };
    (plan, steps)
}

/// Whether `cwd` is in the task's folder: it is there, or in a folder below.
fn in_task(task: &Task, cwd: &str) -> bool {
    projects::is_inside(cwd, &task.path)
}

/// Whether a tab is the task's: it was launched in the task's folder, or its process runs and is in it now (#671). The
/// one rule the removal's warning counts by and its closing goes by.
fn tab_in_task(task: &Task, tab: &SessionInfo) -> bool {
    if in_task(task, &tab.cwd) {
        return true;
    }
    // Only a running process holds the folder it moved to: a stopped tab keeps its row, which the warning never counted.
    // Never `current_dir`: it is the program's own report, which may name a network path that `is_inside` would open
    // (ADR 0008). `current_project` is what the core has checked.
    tab.state == SessionState::Running
        && tab
            .current_project
            .as_deref()
            .is_some_and(|project| in_task(task, project))
}

/// How many sessions with a running process are in the task's folder.
pub fn running_sessions(st: &AppState, task: &Task) -> u32 {
    let rows = st.registry().sessions_where(|tab| tab_in_task(task, tab));
    let tabs = rows.iter().filter(|s| s.state == SessionState::Running).count() as u32;
    // The shell panel has no registry row, but its shell holds the folder the same way.
    tabs + u32::from(st.panel_running_where(|cwd| in_task(task, cwd)))
}

/// Closes every session in the task's folder, the shell panel's included, and waits for their
/// processes to die so they no longer hold the folder.
fn close_sessions(st: &AppState, task: &Task) {
    // The rows go first, so a dying session's exit callback finds nothing to update.
    let mut tabs = st
        .registry()
        .drop_where(|tab| tab_in_task(task, tab), |cwd| in_task(task, cwd));
    tabs.extend(st.take_panel_where(|cwd| in_task(task, cwd)));
    for tab in tabs {
        if let Some(session) = st.remove_session(&tab) {
            // Blocking (we are on a blocking thread), unlike the async kill.
            session.force_kill();
        }
    }
}

/// Windows lets go of a folder a just-killed process held a moment later, so the worktree step
/// is tried again.
const REMOVE_RETRIES: u32 = 5;
const REMOVE_RETRY_WAIT: std::time::Duration = std::time::Duration::from_millis(200);

/// The trusted teardown of the checkout at `dir`, which runs before its worktree is removed. When
/// the repo's file has one that won't run (its scripts aren't allowed, or the file can't be read),
/// a warning says so and there is none.
fn teardown_for(dir: &Path, home: &Path, warnings: &mut Vec<String>) -> Option<String> {
    let found = scripts::read(dir, home);
    if found.problem.is_some() {
        warnings.push("marshell.json can't be read, so its teardown won't run.".into());
        return None;
    }
    let script = found.teardown?;
    if found.trusted {
        Some(script)
    } else {
        warnings.push("marshell.json's teardown won't run: this repo's scripts aren't allowed.".into());
        None
    }
}

/// How long a teardown may run before it is stopped.
const TEARDOWN_TIMEOUT: Duration = Duration::from_secs(300);

/// Runs `argv` in `dir` with its output discarded, and waits up to `timeout`; a script still running
/// then is stopped with everything it started. The note says what went wrong, in a sentence; None
/// when the script exited with 0.
fn run_teardown_argv(argv: &[String], dir: &Path, timeout: Duration) -> Option<String> {
    use std::process::{Command, Stdio};
    let Some((program, args)) = argv.split_first() else {
        return Some("Teardown couldn't start (no shell).".into());
    };
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW: no console window flashes.
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group, so a timeout can stop everything the script started.
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => return Some(format!("Teardown couldn't start ({e}).")),
    };
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return match status.code() {
                    Some(0) => None,
                    Some(code) => Some(format!("Teardown failed (exit {code}).")),
                    None => Some("Teardown failed.".into()),
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => {
                crate::pty::force_kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Some("Teardown didn't finish within 5 minutes, so it was stopped.".into());
            }
            Err(e) => {
                crate::pty::force_kill_tree(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Some(format!("Teardown couldn't be watched ({e}), so it was stopped."));
            }
        }
    }
}

/// Runs the repo's teardown `script` in the worktree, as the default shell would.
fn run_teardown(script: &str, dir: &Path, timeout: Duration) -> Option<String> {
    run_teardown_argv(&scripts::argv(&scripts::default_shell(), script), dir, timeout)
}

/// Runs the teardown (when there is one), then the removal steps, and forgets the task. The task is
/// forgotten only when every step worked; a teardown that fails or hangs only adds a note, which is
/// returned. The sessions are closed already. The caller holds `MERGE_LOCK`, which the teardown runs
/// under; `TASKS_LOCK` is taken only for the last write, not while the teardown or git runs.
fn run_removal(
    st: &AppState,
    task: &Task,
    teardown: Option<(&str, Duration)>,
    steps: &[GitStep],
) -> Result<Vec<String>, String> {
    // Changes names its sandbox by the canonical path, which can't be worked out once the folder is gone.
    let checkout = crate::projects::canonical(Path::new(&task.path));
    let notes: Vec<String> = teardown
        .and_then(|(script, timeout)| run_teardown(script, Path::new(&task.path), timeout))
        .into_iter()
        .collect();
    // A removal that fails still says what the teardown did, before why the removal stopped.
    let leftover = |reason: String| {
        let reason = notes.iter().chain([&reason]).cloned().collect::<Vec<_>>().join(" ");
        if Path::new(&task.path).exists() {
            format!("{reason} The folder {} is left on disk.", task.path)
        } else {
            reason
        }
    };
    for step in steps {
        let step = std::slice::from_ref(step);
        let args: Vec<&str> = step[0].args.iter().map(String::as_str).collect();
        if args.starts_with(&["worktree", "remove"]) {
            // The first failure is the one that says why; after a half-done removal git's later
            // answers are about the leftovers ("is not a working tree").
            let mut first_failure = None;
            for attempt in 0..=REMOVE_RETRIES {
                if attempt > 0 {
                    std::thread::sleep(REMOVE_RETRY_WAIT);
                }
                match git::run_steps(step) {
                    Ok(()) => {
                        first_failure = None;
                        break;
                    }
                    Err(f) => {
                        first_failure.get_or_insert(f);
                    }
                }
            }
            if let Some(f) = first_failure {
                return Err(leftover(format!(
                    "Couldn't remove the worktree. Git said: {}",
                    git::said(&f.output)
                )));
            }
        } else if args.starts_with(&["worktree", "prune"]) {
            git::run_steps(step).map_err(|f| {
                leftover(format!(
                    "Couldn't clear git's record of the worktree. Git said: {}",
                    git::said(&f.output)
                ))
            })?;
        } else {
            git::run_steps(step).map_err(|f| {
                leftover(format!(
                    "Couldn't delete the branch {}. Git said: {}",
                    task.branch,
                    git::said(&f.output)
                ))
            })?;
        }
    }
    // The worktree is gone, so is the copy of its index that Changes kept. Nothing depends on the answer.
    crate::gitbox::sweep::forget(st.home(), &checkout);
    let _guard = TASKS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut doc = store::read::<FileDoc>(&file(st.home()))
        .map_err(|e| format!("The task was removed, but the task list couldn't be read: {e:#}"))?
        .unwrap_or_default();
    doc.tasks.retain(|t| t.id != task.id);
    store::write(&file(st.home()), &doc)
        .map_err(|e| format!("The task was removed, but the task list couldn't be saved: {e:#}"))?;
    Ok(notes)
}

/// Removes the task: closes its sessions, runs its teardown, deletes its worktree and branch, and
/// forgets it. Plans again first and stops when the commands, warnings or teardown differ from the
/// ones the user was shown. Returns the notes about the teardown, if it failed.
pub fn remove(st: &AppState, task: &Task, req: &RemoveRequest) -> Result<Vec<String>, String> {
    remove_with_timeout(st, task, req, TEARDOWN_TIMEOUT)
}

fn remove_with_timeout(
    st: &AppState,
    task: &Task,
    req: &RemoveRequest,
    teardown_timeout: Duration,
) -> Result<Vec<String>, String> {
    let _guard = MERGE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if !own_branch(task) {
        return Err(OWN_BRANCH_ONLY.into());
    }
    let (plan, _) = plan_remove(task, running_sessions(st, task), st.home());
    if plan.commands != req.commands || plan.warnings != req.warnings || plan.teardown != req.teardown {
        return Err(CHANGED.into());
    }
    close_sessions(st, task);
    // Closing the sessions can change what the folder holds. The user saw the plan with the
    // "Closes N sessions" line, and that line is the only one allowed to be gone now. When this
    // refuses, the sessions are already closed.
    let (plan, steps) = plan_remove(task, 0, st.home());
    let seen: Vec<&String> = req.warnings.iter().filter(|w| !is_sessions_line(w)).collect();
    if plan.commands != req.commands || plan.warnings.iter().ne(seen) || plan.teardown != req.teardown {
        return Err(CHANGED.into());
    }
    run_removal(
        st,
        task,
        plan.teardown.as_deref().map(|script| (script, teardown_timeout)),
        &steps,
    )
}

/// The warning for the sessions a removal closes, when there are any.
fn sessions_line(open_sessions: u32) -> Option<String> {
    match open_sessions {
        0 => None,
        1 => Some("Closes 1 terminal running in this worktree.".into()),
        n => Some(format!("Closes {n} terminals running in this worktree.")),
    }
}

/// The "Closes N session(s) running in this worktree." warning.
fn is_sessions_line(warning: &str) -> bool {
    warning.starts_with("Closes ") && warning.ends_with(" running in this worktree.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripts;
    use std::time::{Duration, Instant};

    /// The budget where a test never waits for the teardown.
    const SHORT: Duration = Duration::from_secs(1);
    /// The budget for a teardown that should finish. The default shell alone can take over a second to start on a
    /// busy CI runner, so a tight budget stops it and adds the timeout note.
    const ENOUGH: Duration = Duration::from_secs(60);
    /// The budget for the teardown that hangs: long enough for the default shell to start a second shell, which writes
    /// its PID, on a loaded CI runner (as `TREE_TIMEOUT` in the agents tests). Stopped any sooner, the test proves nothing.
    const HANG: Duration = Duration::from_secs(20);

    /// Whether a process with this PID is still running.
    fn pid_alive(pid: u32) -> bool {
        if cfg!(windows) {
            let out = std::process::Command::new("tasklist")
                .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
                .output()
                .expect("tasklist runs");
            String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
        } else {
            std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .status()
                .is_ok_and(|s| s.success())
        }
    }

    /// A repo with one commit on `main`, a task worktree made from it, and a `home`.
    fn new_task(tmp: &tempfile::TempDir) -> (PathBuf, Task) {
        let base = projects::canonical(tmp.path());
        let repo = base.join("repo");
        std::fs::create_dir(&repo).unwrap();
        for args in [
            &["init", "-q", "-b", "main"][..],
            &["config", "user.name", "T"][..],
            &["config", "user.email", "t@example.invalid"][..],
        ] {
            assert!(git::run(&repo, args).unwrap().ok);
        }
        std::fs::write(repo.join("a.txt"), "a\n").unwrap();
        assert!(git::run(&repo, &["add", "a.txt"]).unwrap().ok);
        assert!(git::run(&repo, &["commit", "-q", "-m", "first"]).unwrap().ok);
        let home = base.join("home");
        let (plan, _) = plan_create(&home, &repo, "Fix login", 1).unwrap();
        let req = TaskCreateRequest {
            cwd: repo.to_string_lossy().into_owned(),
            name: "Fix login".into(),
            commands: plan.commands,
        };
        let task = create(&home, &req, 1).unwrap();
        (home, task)
    }

    fn state_in(home: &Path) -> AppState {
        AppState::new("token".into(), 5557, Vec::new(), home.to_path_buf(), Vec::new())
    }

    /// Writes `marshell.json` into the worktree with this teardown, and allows the repo's scripts when `trusted`.
    fn teardown_file(home: &Path, task: &Task, script: &str, trusted: bool) {
        let dir = Path::new(&task.path);
        let body = serde_json::json!({ "teardown": script }).to_string();
        std::fs::write(dir.join(scripts::FILE_NAME), body).unwrap();
        if trusted {
            let hash = scripts::read(dir, home).hash.unwrap();
            let repo = projects::repo_root(dir).unwrap();
            scripts::allow(home, &repo, &hash).unwrap();
        }
    }

    fn request_for(home: &Path, task: &Task) -> RemoveRequest {
        let plan = plan_remove(task, 0, home).0;
        RemoveRequest {
            commands: plan.commands,
            warnings: plan.warnings,
            teardown: plan.teardown,
        }
    }

    /// A script (for the default shell) that writes `x` into the file at the absolute path `marker`.
    fn write_marker(marker: &Path) -> String {
        let path = marker.to_string_lossy();
        if cfg!(windows) {
            format!("Set-Content -LiteralPath '{path}' -Value x")
        } else {
            format!("echo x > '{path}'")
        }
    }

    #[test]
    fn plan_remove_puts_a_trusted_teardown_first() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        let before = plan_remove(&task, 0, &home).0;
        teardown_file(&home, &task, "pnpm run stop", true);
        let (plan, steps) = plan_remove(&task, 0, &home);
        assert_eq!(plan.teardown.as_deref(), Some("pnpm run stop"));
        assert_eq!(plan.commands.len(), steps.len());
        assert_eq!(plan.commands.len(), before.commands.len());
        assert!(
            !plan.warnings.iter().any(|w| w.contains("teardown")),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn plan_remove_warns_about_an_untrusted_teardown() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        teardown_file(&home, &task, "pnpm run stop", false);
        let plan = plan_remove(&task, 0, &home).0;
        assert_eq!(plan.teardown, None);
        assert!(
            plan.warnings
                .contains(&"marshell.json's teardown won't run: this repo's scripts aren't allowed.".to_string()),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn plan_remove_warns_about_a_file_that_cannot_be_read() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        std::fs::write(Path::new(&task.path).join(scripts::FILE_NAME), "{ not json").unwrap();
        let plan = plan_remove(&task, 0, &home).0;
        assert_eq!(plan.teardown, None);
        assert!(
            plan.warnings
                .contains(&"marshell.json can't be read, so its teardown won't run.".to_string()),
            "{:?}",
            plan.warnings
        );
    }

    #[test]
    fn a_changed_teardown_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        teardown_file(&home, &task, "pnpm run stop", true);
        let mut req = request_for(&home, &task);
        req.teardown = Some("something else".into());
        assert_eq!(remove(&state_in(&home), &task, &req).unwrap_err(), CHANGED);
        assert!(Path::new(&task.path).exists());
    }

    #[test]
    fn teardown_runs_in_the_worktree_before_git() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        let marker = tmp.path().join("marker.txt");
        teardown_file(&home, &task, &write_marker(&marker), true);
        let req = request_for(&home, &task);
        let notes = remove_with_timeout(&state_in(&home), &task, &req, ENOUGH).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert!(marker.exists());
        assert!(!Path::new(&task.path).exists());
    }

    #[test]
    fn removing_a_task_removes_its_sandbox() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        crate::gitbox::GitBox::open(&home, Path::new(&task.path)).unwrap();
        let sandbox = crate::gitbox::sandbox_dir(&home, Path::new(&task.path));
        assert!(sandbox.is_dir());
        let req = request_for(&home, &task);
        remove_with_timeout(&state_in(&home), &task, &req, ENOUGH).unwrap();
        assert!(!Path::new(&task.path).exists());
        assert!(!sandbox.exists());
    }

    /// Commits the worktree's files on the task branch, so the folder is clean.
    fn commit_worktree(task: &Task) {
        let dir = Path::new(&task.path);
        assert!(git::run(dir, &["add", "-A"]).unwrap().ok);
        assert!(git::run(dir, &["commit", "-q", "-m", "scripts"]).unwrap().ok);
    }

    #[test]
    fn a_teardown_that_writes_in_a_clean_worktree_still_removes() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        let log = Path::new(&task.path).join("teardown.log");
        teardown_file(&home, &task, &write_marker(&log), true);
        commit_worktree(&task);
        let req = request_for(&home, &task);
        assert!(
            !req.warnings.iter().any(|w| w.contains("uncommitted")),
            "{:?}",
            req.warnings
        );
        let notes = remove_with_timeout(&state_in(&home), &task, &req, ENOUGH).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert!(!Path::new(&task.path).exists());
    }

    #[test]
    fn merge_removes_after_a_teardown_that_writes_in_the_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        std::fs::write(Path::new(&task.path).join("b.txt"), "b\n").unwrap();
        let log = Path::new(&task.path).join("teardown.log");
        teardown_file(&home, &task, &write_marker(&log), true);
        let req = merge_request_for(&home, &task, true);
        let outcome = merge_with_timeout(&state_in(&home), &task, &req, ENOUGH);
        assert_eq!(
            outcome,
            MergeOutcome::Merged {
                removed: true,
                removal_note: None,
                notes: Vec::new()
            }
        );
        assert!(!Path::new(&task.path).exists());
    }

    #[test]
    fn a_teardown_note_is_kept_when_the_removal_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        // A locked worktree can't be removed, even with --force.
        teardown_file(&home, &task, "git worktree lock .; exit 3", true);
        let req = request_for(&home, &task);
        let reason = remove_with_timeout(&state_in(&home), &task, &req, ENOUGH).unwrap_err();
        assert!(
            reason.starts_with("Teardown failed (exit 3). Couldn't remove the worktree."),
            "{reason}"
        );
    }

    #[test]
    fn a_failed_teardown_still_removes() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        teardown_file(&home, &task, "exit 3", true);
        let req = request_for(&home, &task);
        let notes = remove_with_timeout(&state_in(&home), &task, &req, ENOUGH).unwrap();
        assert_eq!(notes, ["Teardown failed (exit 3)."]);
        assert!(!Path::new(&task.path).exists());
    }

    #[test]
    fn a_teardown_that_hangs_is_stopped() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        let pid_file = tmp.path().join("child.pid");
        // A child of the script's shell writes its PID, then sleeps 60 s; only stopping the whole tree ends it sooner.
        let pid_path = pid_file.to_string_lossy();
        let script = if cfg!(windows) {
            // The backtick keeps the script's shell from expanding `$PID` itself, so the child writes its own.
            format!(
                "& (Get-Process -Id $PID).Path -NoProfile -Command \"`$PID | Set-Content -LiteralPath '{pid_path}'; Start-Sleep 60\""
            )
        } else {
            // `exec` keeps the PID: the sleep replaces the shell that wrote it.
            format!("sh -c 'echo $$ > \"{pid_path}\"; exec sleep 60'")
        };
        teardown_file(&home, &task, &script, true);
        let req = request_for(&home, &task);
        let started = Instant::now();
        let notes = remove_with_timeout(&state_in(&home), &task, &req, HANG).unwrap();
        assert_eq!(notes, ["Teardown didn't finish within 5 minutes, so it was stopped."]);
        assert!(
            started.elapsed() < HANG + Duration::from_secs(20),
            "{:?}",
            started.elapsed()
        );
        assert!(!Path::new(&task.path).exists());
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("the script's child started before the timeout")
            .trim()
            .parse()
            .expect("a PID");
        // Ending a process returns before it leaves the process list (#115), so give it a moment to go.
        let gone_by = Instant::now() + Duration::from_secs(5);
        while pid_alive(pid) && Instant::now() < gone_by {
            std::thread::sleep(Duration::from_millis(200));
        }
        assert!(!pid_alive(pid), "the script's child {pid} outlived the timeout");
    }

    fn merge_request_for(home: &Path, task: &Task, remove: bool) -> MergeRequest {
        let mut req = MergeRequest {
            message: "Fix login".into(),
            remove,
            commands: Vec::new(),
            warnings: Vec::new(),
            teardown: None,
        };
        let plan = plan_merge(task, &req, 0, home).0;
        req.commands = plan.commands;
        req.warnings = plan.warnings;
        req.teardown = plan.teardown;
        req
    }

    #[test]
    fn merge_and_remove_runs_a_trusted_teardown() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        std::fs::write(Path::new(&task.path).join("b.txt"), "b\n").unwrap();
        let marker = tmp.path().join("merge-marker.txt");
        teardown_file(&home, &task, &write_marker(&marker), true);
        let req = merge_request_for(&home, &task, true);
        assert!(req.teardown.is_some());
        let outcome = merge_with_timeout(&state_in(&home), &task, &req, ENOUGH);
        assert_eq!(
            outcome,
            MergeOutcome::Merged {
                removed: true,
                removal_note: None,
                notes: Vec::new()
            }
        );
        assert!(marker.exists());
        assert!(!Path::new(&task.path).exists());
    }

    #[test]
    fn merge_without_remove_shows_no_teardown() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        let marker = tmp.path().join("merge-marker.txt");
        teardown_file(&home, &task, &write_marker(&marker), true);
        let plan = plan_merge(&task, &merge_request_for(&home, &task, false), 0, &home).0;
        assert_eq!(plan.teardown, None);
        assert!(
            !plan.warnings.iter().any(|w| w.contains("teardown")),
            "{:?}",
            plan.warnings
        );
        // With the removal, the plan shows it, and an untrusted file is warned about instead.
        let with = plan_merge(&task, &merge_request_for(&home, &task, true), 0, &home).0;
        assert!(with.teardown.is_some());
        teardown_file(&home, &task, "other", false);
        let untrusted = plan_merge(&task, &merge_request_for(&home, &task, true), 0, &home).0;
        assert_eq!(untrusted.teardown, None);
        assert!(
            untrusted
                .warnings
                .contains(&"marshell.json's teardown won't run: this repo's scripts aren't allowed.".to_string())
        );
    }

    #[test]
    fn a_changed_merge_teardown_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let (home, task) = new_task(&tmp);
        teardown_file(&home, &task, "pnpm run stop", true);
        let mut req = merge_request_for(&home, &task, true);
        req.teardown = Some("something else".into());
        assert_eq!(
            merge_with_timeout(&state_in(&home), &task, &req, SHORT),
            MergeOutcome::Failed { reason: CHANGED.into() }
        );
    }

    #[test]
    fn a_teardown_that_cannot_start_is_a_note() {
        let tmp = tempfile::tempdir().unwrap();
        let note = run_teardown_argv(&["no-such-program-marshell".into()], tmp.path(), SHORT).unwrap();
        assert!(note.starts_with("Teardown couldn't start ("), "{note}");
        assert!(note.ends_with(")."), "{note}");
    }

    #[test]
    fn task_at_finds_the_task_whose_worktree_is_that_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let home = projects::canonical(tmp.path());
        let folder = home.join("worktrees").join("repo").join("one");
        std::fs::create_dir_all(&folder).unwrap();
        let task = Task {
            id: "t1".into(),
            name: "one".into(),
            branch: "marshell/one".into(),
            base_branch: "dev".into(),
            repo_root: home.join("repo").to_string_lossy().into_owned(),
            path: folder.to_string_lossy().into_owned(),
            created_ms: 1,
            folder_missing: false,
        };
        store::write(&file(&home), &FileDoc { tasks: vec![task] }).unwrap();
        assert_eq!(task_at(&home, &folder).map(|t| t.id), Some("t1".to_string()));
        // A folder inside the worktree, or beside it, is not the task's checkout.
        assert!(task_at(&home, &folder.join("src")).is_none());
        assert!(task_at(&home, &home.join("worktrees").join("repo")).is_none());
    }
}
