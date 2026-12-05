//! Turns a ChangeSet into the bytes each file would have and a per-file unified diff, without writing
//! anything. A file that is refused (managed, read-only, unparseable, changed since the user looked) is
//! never described as about to change: its preview has an empty diff.

use crate::config::guard::{Guard, Holds, Refusal, WideHome};
use crate::config::hash::hash_bytes;
use crate::config::jsonc::{EditError, JsonOp, apply_ops};
use crate::config::snapshots::Snapshots;
use crate::config::toml_doc::{TomlOp, apply_toml_ops};
use crate::config::write::resolve_link;
use marshell_protocol::config::{
    Applies, ChangeSet, ConfigPreview, ConfigScope, EditOp, FileEdit, FilePreview, FileStatus, RefuseReason,
};
use serde_json::Value;
use std::path::PathBuf;

/// A config file bigger than this is refused rather than read.
pub const MAX_CONFIG_BYTES: u64 = 4 * 1024 * 1024;
/// What a refused file's detail says when it is over `MAX_CONFIG_BYTES`.
pub const TOO_LARGE_DETAIL: &str = "The file is larger than 4 MiB.";
/// What a refused file's detail says when a dev build's fence refuses it (#307).
pub const DEV_BUILD_DETAIL: &str = "A dev build only writes configs inside its scratch folders.";

/// One file of a ChangeSet, with the bytes it has now and the bytes it would have.
#[derive(Debug, Clone)]
pub struct PlannedFile {
    /// The path as the ChangeSet named it.
    pub path: PathBuf,
    /// Where a write lands: `path` with links and `..` resolved. Equal to `path` for a refused file.
    pub target: PathBuf,
    pub scope: ConfigScope,
    pub applies: Applies,
    /// `None` when the file doesn't exist, and for a refused file.
    pub before: Option<Vec<u8>>,
    /// `None` when the file would not exist (a restore of a deleted file), and for a refused file.
    pub after: Option<Vec<u8>>,
    pub status: FileStatus,
    /// This file's ops, in order, for `managed.json`.
    pub ops: Vec<EditOp>,
}

/// Groups the edits by path (first-seen order) and works out each file's new bytes. Never writes.
pub fn plan(cs: &ChangeSet, guard: &Guard, snapshots: &Snapshots) -> Vec<PlannedFile> {
    let mut groups: Vec<(&str, Vec<&FileEdit>)> = Vec::new();
    for edit in &cs.edits {
        match groups.iter_mut().find(|(path, _)| *path == edit.path) {
            Some((_, edits)) => edits.push(edit),
            None => groups.push((&edit.path, vec![edit])),
        }
    }
    groups
        .into_iter()
        .map(|(path, edits)| plan_file(path, &edits, guard, snapshots))
        .collect()
}

pub fn to_preview(changeset_id: &str, cs: &ChangeSet, files: &[PlannedFile]) -> ConfigPreview {
    let previews: Vec<FilePreview> = files.iter().map(file_preview).collect();
    let any_refused = files.iter().any(|f| matches!(f.status, FileStatus::Refused { .. }));
    let any_changes = files.iter().any(|f| f.status == FileStatus::Changes);
    ConfigPreview {
        changeset_id: changeset_id.to_string(),
        title: cs.title.clone(),
        reason: cs.reason.clone(),
        files: previews,
        stale: false,
        can_apply: !any_refused && any_changes,
        snapshots_dir: None,
    }
}

/// The unified diff from `before` to `after` of the file at `path`, with `--- a/<path>` (`/dev/null` when the file
/// did not exist before) and `+++ b/<path>` header lines.
pub fn unified_diff(path: &str, existed: bool, before: &str, after: &str) -> String {
    let original = if existed {
        format!("a/{path}")
    } else {
        "/dev/null".to_string()
    };
    // diffy quotes a name holding a backslash or a space, so its two header lines are replaced.
    let patch = diffy::create_patch(before, after).to_string();
    let hunks = patch.splitn(3, '\n').nth(2).unwrap_or("");
    format!("--- {original}\n+++ b/{path}\n{hunks}")
}

fn file_preview(file: &PlannedFile) -> FilePreview {
    let diff = if file.status == FileStatus::Changes {
        let text = |bytes: &Option<Vec<u8>>| bytes.as_deref().map(|b| String::from_utf8_lossy(b).into_owned());
        let before = text(&file.before).unwrap_or_default();
        let after = text(&file.after).unwrap_or_default();
        unified_diff(&file.path.to_string_lossy(), file.before.is_some(), &before, &after)
    } else {
        String::new()
    };
    FilePreview {
        path: file.path.to_string_lossy().into_owned(),
        scope: file.scope,
        applies: file.applies,
        before_hash: file.before.as_deref().map(hash_bytes),
        after_hash: file.after.as_deref().map(hash_bytes),
        diff,
        status: file.status.clone(),
        one_line_spread: one_line_spread(file).then_some(true),
    }
}

/// True when the file had text and no line break (a trailing `\r` or `\n` ignored) and now has one.
fn one_line_spread(file: &PlannedFile) -> bool {
    if file.status != FileStatus::Changes {
        return false;
    }
    let (Some(before), Some(after)) = (&file.before, &file.after) else {
        return false;
    };
    let trim = |b: &[u8]| {
        let end = b.iter().rposition(|c| *c != b'\r' && *c != b'\n').map_or(0, |i| i + 1);
        b[..end].to_vec()
    };
    let (before, after) = (trim(before), trim(after));
    !before.is_empty() && !before.contains(&b'\n') && after.contains(&b'\n')
}

fn plan_file(path: &str, edits: &[&FileEdit], guard: &Guard, snapshots: &Snapshots) -> PlannedFile {
    let path = PathBuf::from(path);
    let mut file = PlannedFile {
        target: path.clone(),
        path,
        scope: edits[0].scope,
        applies: edits[0].applies,
        before: None,
        after: None,
        status: FileStatus::NoChange,
        ops: edits.iter().map(|e| e.op.clone()).collect(),
    };
    match compute(&mut file, edits, guard, snapshots) {
        Ok((before, after)) => {
            file.status = if before == after {
                FileStatus::NoChange
            } else {
                FileStatus::Changes
            };
            file.before = before;
            file.after = after;
        }
        Err((reason, detail)) => file.status = FileStatus::Refused { reason, detail },
    }
    file
}

type Refused = (RefuseReason, String);
type Bytes = Option<Vec<u8>>;

fn refuse<T>(reason: RefuseReason, detail: impl Into<String>) -> Result<T, Refused> {
    Err((reason, detail.into()))
}

/// Where a write to `path` lands (links followed), or why the guard refuses it. The first check of every file.
/// A dev build's fence refusal gives way to the release rules' own (`Guard::check_unfenced`): a policy settings file,
/// Marshell's own data or a path outside the allowed folders keeps its reason, and the dev-build sentence is shown only
/// for a file a release build would write (#323's review). A path the fence refuses by its text alone
/// (`Guard::fenced_by_text`: a share, a WSL distro's folder) keeps the dev-build sentence and is never resolved, since
/// that could start a stopped distro (#323's review, round 3).
fn locate(guard: &Guard, path: &std::path::Path) -> Result<PathBuf, Refused> {
    let checked = match guard.check(path) {
        Err(Refusal::DevBuild) if guard.fenced_by_text(path) => Err(Refusal::DevBuild),
        Err(Refusal::DevBuild) => match guard.check_unfenced(path) {
            Err(release) => Err(release),
            Ok(_) => Err(Refusal::DevBuild),
        },
        other => other,
    };
    let resolved = checked.map_err(|r| match r {
        Refusal::NotAbsolute => (
            RefuseReason::NotAbsolute,
            "The path must be absolute, with no .. parts.".to_string(),
        ),
        Refusal::Managed => (
            RefuseReason::Managed,
            "This is a managed or organization file.".to_string(),
        ),
        Refusal::OutsideAllowed => (
            RefuseReason::OutsideAllowed,
            match guard.wide_home_of(path) {
                Some(wide) => wide_home_detail(wide),
                None => "The path is outside the home folder and the project folders.".to_string(),
            },
        ),
        Refusal::MarshellOwn => (
            RefuseReason::MarshellOwn,
            "This is Marshell's own data folder.".to_string(),
        ),
        Refusal::DevBuild => (RefuseReason::OutsideAllowed, DEV_BUILD_DETAIL.to_string()),
    })?;
    match resolve_link(&resolved) {
        Ok(target) => Ok(target),
        Err(e) => refuse(RefuseReason::Unreadable, format!("Could not follow the link: {e}")),
    }
}

/// What a refusal says for a path under a home variable that the guard refused for naming a wide folder.
fn wide_home_detail(wide: &WideHome) -> String {
    let what = match wide.holds {
        Holds::Profile => "your user profile",
        Holds::MarshellHome => "Marshell's own folder",
    };
    format!(
        "{} names {}, a folder that holds {}.",
        wide.variable,
        wide.folder.display(),
        what
    )
}

/// Why a preview would refuse `path` before it reads it (the detail it shows), or None when the path is open.
pub fn path_refusal(guard: &Guard, path: &std::path::Path) -> Option<String> {
    locate(guard, path).err().map(|(_, detail)| detail)
}

/// The file's bytes before and after, or the first reason it can't be changed. Sets `file.target`.
fn compute(
    file: &mut PlannedFile,
    edits: &[&FileEdit],
    guard: &Guard,
    snapshots: &Snapshots,
) -> Result<(Bytes, Bytes), Refused> {
    let target = locate(guard, &file.path)?;
    file.target = target.clone();

    let before = match std::fs::metadata(&target) {
        Ok(meta) => {
            if meta.len() > MAX_CONFIG_BYTES {
                return refuse(RefuseReason::TooLarge, TOO_LARGE_DETAIL);
            }
            if meta.permissions().readonly() {
                return refuse(RefuseReason::ReadOnly, "The file is read-only.");
            }
            match std::fs::read(&target) {
                Ok(bytes) => Some(bytes),
                Err(e) => return refuse(RefuseReason::Unreadable, format!("Could not read the file: {e}")),
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return refuse(RefuseReason::Unreadable, format!("Could not read the file: {e}")),
    };

    // A delete is only ever made against bytes the caller saw.
    if edits
        .iter()
        .any(|e| e.op == EditOp::DeleteFile && e.expected_hash.is_none())
    {
        return refuse(
            RefuseReason::BadValue,
            "Deleting a file needs the hash of the file it was planned against.",
        );
    }
    // A whole-text replace is only ever made against bytes the caller saw, so it needs the file and its hash.
    if edits.iter().any(|e| matches!(e.op, EditOp::ReplaceText { .. })) {
        if before.is_none() {
            return refuse(
                RefuseReason::BadValue,
                "Replacing a file's text needs a file that exists.",
            );
        }
        if edits
            .iter()
            .any(|e| matches!(e.op, EditOp::ReplaceText { .. }) && e.expected_hash.is_none())
        {
            return refuse(
                RefuseReason::BadValue,
                "Replacing a file's text needs the hash of the file it was planned against.",
            );
        }
    }
    let before_hash = before.as_deref().map(hash_bytes);
    // A file that is already gone has nothing left to delete, whatever it held when the edit was planned.
    if edits.iter().any(|e| {
        e.expected_hash.is_some() && e.expected_hash != before_hash && !(e.op == EditOp::DeleteFile && before.is_none())
    }) {
        return refuse(RefuseReason::Conflict, "The file changed since the edit was made.");
    }

    let mut working = before.clone();
    for edit in edits {
        working = apply_op(&edit.op, working, &target, snapshots)?;
    }
    Ok((before, working))
}

fn apply_op(op: &EditOp, working: Bytes, target: &std::path::Path, snapshots: &Snapshots) -> Result<Bytes, Refused> {
    match op {
        EditOp::JsonSet { pointer, value } => {
            let text = json_text(working, "{}\n")?;
            let value: Value = match serde_json::from_str(value) {
                Ok(v) => v,
                Err(e) => return refuse(RefuseReason::BadValue, format!("The value is not JSON: {e}")),
            };
            edit_json(&text, JsonOp::Set { pointer, value: &value })
        }
        EditOp::JsonRemove { pointer } => {
            if working.is_none() {
                return Ok(None);
            }
            let text = json_text(working, "{}\n")?;
            edit_json(&text, JsonOp::Remove { pointer })
        }
        EditOp::TomlSet { key, value } => {
            if key.is_empty() {
                return refuse(RefuseReason::BadValue, "The key is empty.");
            }
            let value: Value = match serde_json::from_str(value) {
                Ok(v) => v,
                Err(e) => return refuse(RefuseReason::BadValue, format!("The value is not JSON: {e}")),
            };
            if !matches!(value, Value::String(_) | Value::Number(_) | Value::Bool(_)) {
                return refuse(
                    RefuseReason::BadValue,
                    "The value must be a string, an integer, a float or a bool.",
                );
            }
            let text = json_text(working, "")?;
            edit_toml(&text, TomlOp::Set { key, value: &value })
        }
        EditOp::TomlRemove { key } => {
            if working.is_none() {
                return Ok(None);
            }
            let text = json_text(working, "")?;
            edit_toml(&text, TomlOp::Remove { key })
        }
        EditOp::ReplaceText { content } => {
            if working.is_none() {
                return refuse(RefuseReason::BadValue, "The file does not exist.");
            }
            Ok(Some(content.clone().into_bytes()))
        }
        EditOp::CreateFile { content } => {
            if working.is_some() {
                return refuse(RefuseReason::Exists, "The file already exists.");
            }
            Ok(Some(content.clone().into_bytes()))
        }
        EditOp::DeleteFile => Ok(None),
        EditOp::Restore { snapshot_id } => match snapshots.blob(snapshot_id, target) {
            Ok(Some(bytes)) => Ok(bytes),
            Ok(None) => refuse(RefuseReason::SnapshotMissing, "The snapshot has no copy of this file."),
            Err(e) => refuse(RefuseReason::Unreadable, format!("Could not read the snapshot: {e:#}")),
        },
    }
}

/// The file as text for a JSON or TOML edit; a missing file starts from `empty`.
fn json_text(working: Bytes, empty: &str) -> Result<String, Refused> {
    match working {
        None => Ok(empty.to_string()),
        Some(bytes) => match String::from_utf8(bytes) {
            Ok(text) => Ok(text),
            Err(_) => refuse(RefuseReason::NotUtf8, "The file is not UTF-8 text."),
        },
    }
}

fn edit_json(text: &str, op: JsonOp) -> Result<Bytes, Refused> {
    edited(apply_ops(text, &[op]))
}

fn edit_toml(text: &str, op: TomlOp) -> Result<Bytes, Refused> {
    edited(apply_toml_ops(text, &[op]))
}

fn edited(result: Result<String, EditError>) -> Result<Bytes, Refused> {
    match result {
        Ok(new_text) => Ok(Some(new_text.into_bytes())),
        Err(EditError::DoesNotParse(detail)) | Err(EditError::Internal(detail)) => {
            refuse(RefuseReason::DoesNotParse, detail)
        }
        Err(EditError::BadPointer { pointer, detail }) => {
            refuse(RefuseReason::BadPointer, format!("{pointer}: {detail}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::guard::{Holds, WideHome};
    use crate::projects::canonical;
    use std::path::Path;

    fn setup() -> (tempfile::TempDir, PathBuf, Guard, Snapshots) {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let guard = Guard::new(vec![root.clone()], vec![], root.join("home"));
        let snapshots = Snapshots::new(&root.join("home"));
        (dir, root, guard, snapshots)
    }

    fn edit(path: &Path, op: EditOp, expected_hash: Option<String>) -> FileEdit {
        FileEdit {
            path: path.to_string_lossy().into_owned(),
            scope: ConfigScope::User,
            op,
            expected_hash,
            applies: Applies::NewSessions,
        }
    }

    fn set(pointer: &str, value: &str) -> EditOp {
        EditOp::JsonSet {
            pointer: pointer.into(),
            value: value.into(),
        }
    }

    fn changeset(edits: Vec<FileEdit>) -> ChangeSet {
        ChangeSet {
            title: "t".into(),
            reason: "r".into(),
            edits,
        }
    }

    fn refused(file: &PlannedFile) -> Option<RefuseReason> {
        match &file.status {
            FileStatus::Refused { reason, .. } => Some(*reason),
            _ => None,
        }
    }

    fn planned(before: Option<&str>, after: &str) -> PlannedFile {
        PlannedFile {
            path: PathBuf::from("f.json"),
            target: PathBuf::from("f.json"),
            scope: ConfigScope::User,
            applies: Applies::Live,
            before: before.map(|b| b.as_bytes().to_vec()),
            after: Some(after.as_bytes().to_vec()),
            status: FileStatus::Changes,
            ops: Vec::new(),
        }
    }

    #[test]
    fn one_line_spread_is_set_only_for_one_line_to_several() {
        let spread = |b: Option<&str>, a: &str| file_preview(&planned(b, a)).one_line_spread;
        assert_eq!(spread(Some("{\"a\":1}"), "{\n  \"a\": 1,\n  \"b\": 2\n}\n"), Some(true));
        assert_eq!(spread(Some("{\"a\":1}\r\n"), "{\n  \"a\": 1\n}\n"), Some(true));
        assert_eq!(spread(Some("{\n\"a\":1\n}\n"), "{\n\"a\":2\n}\n"), None);
        assert_eq!(spread(Some("{\"a\":1}"), "{\"a\":2}"), None);
        assert_eq!(spread(None, "{\n\"a\":1\n}\n"), None);
        assert_eq!(spread(Some(""), "{\n\"a\":1\n}\n"), None);
    }

    #[test]
    fn json_set_on_a_missing_file_creates_it() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        let cs = changeset(vec![edit(&path, set("/a", "1"), None)]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].status, FileStatus::Changes);
        assert_eq!(files[0].before, None);
        let after = String::from_utf8(files[0].after.clone().unwrap()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&after).unwrap();
        assert_eq!(value, serde_json::json!({"a": 1}));
        let preview = to_preview("id", &cs, &files);
        assert_eq!(preview.files[0].before_hash, None);
        assert_eq!(preview.files[0].after_hash, Some(hash_bytes(after.as_bytes())));
        assert!(preview.can_apply);
        assert!(!preview.stale);
    }

    #[test]
    fn a_managed_path_is_refused_and_shows_no_diff() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("managed-settings.json");
        let cs = changeset(vec![edit(&path, set("/a", "1"), None)]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::Managed));
        assert_eq!(files[0].before, None);
        assert_eq!(files[0].after, None);
        let preview = to_preview("id", &cs, &files);
        assert_eq!(preview.files[0].diff, "");
        assert!(!preview.can_apply);
    }

    #[test]
    fn expected_hash_mismatch_is_a_conflict() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        std::fs::write(&path, b"{}\n").unwrap();
        let cs = changeset(vec![edit(&path, set("/a", "1"), Some(hash_bytes(b"something else")))]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::Conflict));
        assert!(!to_preview("id", &cs, &files).can_apply);
        // The matching hash is accepted.
        let cs = changeset(vec![edit(&path, set("/a", "1"), Some(hash_bytes(b"{}\n")))]);
        assert_eq!(plan(&cs, &guard, &snapshots)[0].status, FileStatus::Changes);
    }

    #[test]
    fn two_edits_to_one_file_make_one_preview() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        std::fs::write(&path, b"{}\n").unwrap();
        let cs = changeset(vec![
            edit(&path, set("/a", "1"), None),
            edit(&path, set("/b", "2"), None),
        ]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].ops.len(), 2);
        let after = String::from_utf8(files[0].after.clone().unwrap()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&after).unwrap();
        assert_eq!(value, serde_json::json!({"a": 1, "b": 2}));
        assert_eq!(to_preview("id", &cs, &files).files.len(), 1);
    }

    #[test]
    fn create_file_over_an_existing_file_is_refused() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("notes.md");
        std::fs::write(&path, b"old").unwrap();
        let op = EditOp::CreateFile { content: "new".into() };
        let files = plan(&changeset(vec![edit(&path, op, None)]), &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::Exists));
    }

    #[test]
    fn unparseable_file_is_refused_not_described_as_changing() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        std::fs::write(&path, b"{ \"a\": ").unwrap();
        let cs = changeset(vec![edit(&path, set("/b", "1"), None)]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::DoesNotParse));
        assert_eq!(to_preview("id", &cs, &files).files[0].diff, "");
    }

    #[test]
    fn read_only_file_is_refused() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        std::fs::write(&path, b"{}\n").unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&path, permissions).unwrap();
        let files = plan(&changeset(vec![edit(&path, set("/a", "1"), None)]), &guard, &snapshots);
        // Clear it again so the temp folder can be removed on Windows.
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        std::fs::set_permissions(&path, permissions).unwrap();
        assert_eq!(refused(&files[0]), Some(RefuseReason::ReadOnly));
    }

    #[test]
    fn remove_of_missing_pointer_is_no_change() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        std::fs::write(&path, b"{\"a\": 1}\n").unwrap();
        let op = EditOp::JsonRemove { pointer: "/zzz".into() };
        let cs = changeset(vec![edit(&path, op, None)]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(files[0].status, FileStatus::NoChange);
        let preview = to_preview("id", &cs, &files);
        assert_eq!(preview.files[0].diff, "");
        assert!(!preview.can_apply);
    }

    #[test]
    fn diff_is_unified() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        std::fs::write(&path, b"{}\n").unwrap();
        let cs = changeset(vec![edit(&path, set("/a", "1"), None)]);
        let files = plan(&cs, &guard, &snapshots);
        let diff = to_preview("id", &cs, &files).files.remove(0).diff;
        assert!(diff.contains("@@"), "{diff}");
        assert!(diff.lines().any(|l| l.starts_with('+') && l.contains('a')), "{diff}");
    }

    /// The headers name the file, so a preview of several files says which change is which.
    #[test]
    fn diff_headers_name_the_file() {
        let (_dir, root, guard, snapshots) = setup();
        let old = root.join("settings.json");
        let new = root.join("chain.json");
        std::fs::write(&old, b"{}\n").unwrap();
        let cs = changeset(vec![edit(&old, set("/a", "1"), None), edit(&new, set("/b", "2"), None)]);
        let files = plan(&cs, &guard, &snapshots);
        let preview = to_preview("id", &cs, &files);
        let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
        let first: Vec<&str> = preview.files[0].diff.lines().take(2).collect();
        assert_eq!(first, [format!("--- a/{old}"), format!("+++ b/{old}")]);
        let second: Vec<&str> = preview.files[1].diff.lines().take(2).collect();
        assert_eq!(second, ["--- /dev/null".to_string(), format!("+++ b/{new}")]);
    }

    #[test]
    fn bad_value_text_is_refused() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("settings.json");
        let files = plan(
            &changeset(vec![edit(&path, set("/a", "{nope"), None)]),
            &guard,
            &snapshots,
        );
        assert_eq!(refused(&files[0]), Some(RefuseReason::BadValue));
    }

    #[test]
    fn delete_previews_every_line_removed() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("hooks.json");
        let content = b"{\n  \"a\": 1\n}\n";
        std::fs::write(&path, content).unwrap();
        let cs = changeset(vec![edit(&path, EditOp::DeleteFile, Some(hash_bytes(content)))]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(files[0].status, FileStatus::Changes);
        assert_eq!(files[0].after, None);
        let preview = to_preview("id", &cs, &files);
        let file = &preview.files[0];
        assert_eq!(file.after_hash, None);
        assert!(file.before_hash.is_some());
        assert!(preview.can_apply);
        let body: Vec<&str> = file.diff.lines().skip(2).filter(|l| !l.starts_with("@@")).collect();
        assert_eq!(body, ["-{", "-  \"a\": 1", "-}"]);
    }

    #[test]
    fn delete_of_a_missing_file_is_no_change() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("hooks.json");
        let cs = changeset(vec![edit(&path, EditOp::DeleteFile, Some(hash_bytes(b"gone")))]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(files[0].status, FileStatus::NoChange);
        assert!(!to_preview("id", &cs, &files).can_apply);
    }

    #[test]
    fn delete_without_an_expected_hash_is_refused() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("hooks.json");
        std::fs::write(&path, b"{}\n").unwrap();
        let cs = changeset(vec![edit(&path, EditOp::DeleteFile, None)]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::BadValue));
    }

    #[test]
    fn delete_with_a_changed_file_is_a_conflict() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("hooks.json");
        std::fs::write(&path, b"{}\n").unwrap();
        let cs = changeset(vec![edit(&path, EditOp::DeleteFile, Some(hash_bytes(b"other")))]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::Conflict));
    }

    #[test]
    fn delete_of_a_managed_file_is_refused() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("managed-settings.json");
        let cs = changeset(vec![edit(&path, EditOp::DeleteFile, Some(hash_bytes(b"x")))]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::Managed));
    }

    #[test]
    fn replace_text_needs_an_expected_hash() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("config.toml");
        std::fs::write(&path, b"a = 1\n").unwrap();
        let op = EditOp::ReplaceText {
            content: "b = 2\n".into(),
        };
        let files = plan(&changeset(vec![edit(&path, op, None)]), &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::BadValue));
    }

    #[test]
    fn replace_text_on_a_missing_file_is_refused() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("config.toml");
        let op = EditOp::ReplaceText {
            content: "b = 2\n".into(),
        };
        let with_hash = edit(&path, op.clone(), Some(hash_bytes(b"a = 1\n")));
        let files = plan(&changeset(vec![with_hash]), &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::BadValue));
        let files = plan(&changeset(vec![edit(&path, op, None)]), &guard, &snapshots);
        assert_eq!(refused(&files[0]), Some(RefuseReason::BadValue));
    }

    #[test]
    fn replace_text_with_the_right_hash_gives_the_new_bytes() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("config.toml");
        std::fs::write(&path, b"a = 1\n").unwrap();
        let op = EditOp::ReplaceText {
            content: "b = 2\n".into(),
        };
        let cs = changeset(vec![edit(&path, op.clone(), Some(hash_bytes(b"a = 1\n")))]);
        let files = plan(&cs, &guard, &snapshots);
        assert_eq!(files[0].status, FileStatus::Changes);
        assert_eq!(files[0].after.as_deref(), Some(b"b = 2\n".as_slice()));
        assert!(to_preview("id", &cs, &files).can_apply);
        // A different hash on disk is a conflict.
        let stale = changeset(vec![edit(&path, op, Some(hash_bytes(b"other")))]);
        assert_eq!(
            refused(&plan(&stale, &guard, &snapshots)[0]),
            Some(RefuseReason::Conflict)
        );
    }

    #[test]
    fn toml_set_on_a_missing_file_starts_empty() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("config.toml");
        let op = EditOp::TomlSet {
            key: vec!["model".into()],
            value: "\"gpt\"".into(),
        };
        let files = plan(&changeset(vec![edit(&path, op, None)]), &guard, &snapshots);
        assert_eq!(files[0].status, FileStatus::Changes);
        assert_eq!(files[0].before, None);
        assert_eq!(files[0].after.as_deref(), Some(b"model = \"gpt\"\n".as_slice()));
    }

    #[test]
    fn toml_remove_on_a_missing_file_is_no_change() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("config.toml");
        let op = EditOp::TomlRemove {
            key: vec!["model".into()],
        };
        let files = plan(&changeset(vec![edit(&path, op, None)]), &guard, &snapshots);
        assert_eq!(files[0].status, FileStatus::NoChange);
    }

    #[test]
    fn toml_set_refuses_a_table_value_a_bad_key_and_bad_text() {
        let (_dir, root, guard, snapshots) = setup();
        let path = root.join("config.toml");
        std::fs::write(&path, b"model = \"a\"\n").unwrap();
        let set_toml = |key: &[&str], value: &str| EditOp::TomlSet {
            key: key.iter().map(|k| k.to_string()).collect(),
            value: value.into(),
        };
        let reason = |op: EditOp| refused(&plan(&changeset(vec![edit(&path, op, None)]), &guard, &snapshots)[0]);
        assert_eq!(reason(set_toml(&["a"], "{\"b\": 1}")), Some(RefuseReason::BadValue));
        assert_eq!(reason(set_toml(&["a"], "[1]")), Some(RefuseReason::BadValue));
        assert_eq!(reason(set_toml(&["a"], "{nope")), Some(RefuseReason::BadValue));
        assert_eq!(reason(set_toml(&[], "1")), Some(RefuseReason::BadValue));
        assert_eq!(reason(set_toml(&["model", "x"], "1")), Some(RefuseReason::BadPointer));
        std::fs::write(&path, b"model = \n").unwrap();
        assert_eq!(reason(set_toml(&["a"], "1")), Some(RefuseReason::DoesNotParse));
    }

    // ---- a home variable refused for being wide names itself (slice 6s) ----

    /// A guard that allows nothing and has `CODEX_HOME` refused for naming `<root>/u`, a folder that holds `holds`.
    fn wide_guard(root: &Path, holds: Holds) -> Guard {
        Guard::new(vec![], vec![], root.join("mh")).with_wide_homes(vec![WideHome {
            variable: "CODEX_HOME",
            folder: root.join("u"),
            holds,
        }])
    }

    /// The reason and detail of the one file `path` that a write of it would plan, which the guard refuses.
    fn refusal_of(guard: &Guard, root: &Path, path: &Path) -> (RefuseReason, String) {
        let snapshots = Snapshots::new(&root.join("home"));
        let files = plan(&changeset(vec![edit(path, set("/a", "1"), None)]), guard, &snapshots);
        match &files[0].status {
            FileStatus::Refused { reason, detail } => (*reason, detail.clone()),
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn a_write_under_a_wide_home_says_which_variable() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let guard = wide_guard(&root, Holds::Profile);
        let got = refusal_of(&guard, &root, &root.join("u").join("hooks.json"));
        let want = format!(
            "CODEX_HOME names {}, a folder that holds your user profile.",
            root.join("u").display()
        );
        assert_eq!(got, (RefuseReason::OutsideAllowed, want));
    }

    #[test]
    fn a_write_under_a_wide_home_says_which_variable_or_marshells_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let guard = wide_guard(&root, Holds::MarshellHome);
        let got = refusal_of(&guard, &root, &root.join("u").join("hooks.json"));
        let want = format!(
            "CODEX_HOME names {}, a folder that holds Marshell's own folder.",
            root.join("u").display()
        );
        assert_eq!(got, (RefuseReason::OutsideAllowed, want));
    }

    #[test]
    fn another_refused_path_keeps_the_general_sentence() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let guard = wide_guard(&root, Holds::Profile);
        let got = refusal_of(&guard, &root, &root.join("elsewhere").join("x.json"));
        let want = "The path is outside the home folder and the project folders.".to_string();
        assert_eq!(got, (RefuseReason::OutsideAllowed, want));
    }

    /// A dev build's preview of a path the fence refuses by its text alone (not on a plain drive letter: a WSL
    /// distro's share, a network share, a verbatim `\\?\` spelling) says the dev-build sentence and never resolves the
    /// path for the release rules' reason, which could start a stopped distro (#323's review, round 3). The verbatim
    /// spelling of a policy settings file shows it: resolved, it would be refused as managed.
    #[cfg(windows)]
    #[test]
    fn a_dev_preview_of_a_path_fenced_by_its_text_says_dev_build_unresolved() {
        use crate::config::guard::DevFence;
        let (_dir, root, guard, _) = setup();
        let managed = root.join("me").join(".claude").join("managed-settings.json");
        let verbatim = PathBuf::from(format!(r"\\?\{}", managed.display()));
        assert_eq!(
            path_refusal(&guard, &verbatim),
            Some("This is a managed or organization file.".to_string())
        );
        let dev = guard.fenced(DevFence {
            profile: Some(root.join("me")),
            roots: Vec::new(),
            scratch_profile: None,
            claude_settings: None,
        });
        for path in [
            verbatim,
            PathBuf::from(r"\\wsl.localhost\MarshellTestDistro\home\me\.codex\config.toml"),
            PathBuf::from(r"\\marshell-test-server\share\.claude\settings.json"),
        ] {
            assert_eq!(
                path_refusal(&dev, &path),
                Some(DEV_BUILD_DETAIL.to_string()),
                "{}",
                path.display()
            );
        }
    }
}
