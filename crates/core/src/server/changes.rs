//! POST /v1/sessions/{tab}/changes: what the checkout the shell is in has changed, for the Changes
//! panel; and the marks the Files tree draws from the same check.
//!
//! The checkout is the one the tab is in (its current directory, read through `place_of` as the Files tree reads
//! it), not the launch one: the panel follows the person. `changes_target` picks it and refuses a network folder
//! before any git runs; an installed WSL distro's folder is no network folder here (ADR 0008).

use super::AppState;
use super::attachments::{effective_agent, paste_pieces, ref_target_of, typed_path};
use super::delivery::harness_read_now;
use super::files::{Root, checkout_above, checkout_of, off_limits, row_of};
use super::fill::{Busy, NotReady, assess, hooks_of, refused_in_front};
use super::place::{Place, Why, place_of};
use super::sessions::cannot_resume;
use crate::paths;
use crate::profiles::detect::{
    CommentsDelivery, PASTE_MAX, attachment_ref, comments_delivery, review_command, review_request,
};
use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use marshell_protocol::api::{
    ChangeMark, ChangesKind, ChangesReply, ChangesRequest, CommentsForm, CommentsReply, CommentsRequest, DiffStatus,
    ReviewReply, ReviewRequest, SessionInfo,
};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::changes::{CHECK_BUDGET, ChangesError, Check, READ_BUDGET, Target, reply_stamp};

/// The most marks a tree reply carries.
pub(super) const MAX_MARKS: usize = 2_000;

/// Why a folder has no checkout to read: the reply that says so.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct NoTarget {
    pub kind: ChangesKind,
    /// The plain folder, as the shell spelled it.
    pub folder: String,
    pub reason: Option<String>,
}

impl NoTarget {
    fn into_reply(self) -> ChangesReply {
        empty_reply(self.kind, self.folder, self.reason)
    }
}

/// A reply that carries no files: the kind, the folder and, for a refusal or a failure, the sentence.
fn empty_reply(kind: ChangesKind, folder: String, reason: Option<String>) -> ChangesReply {
    ChangesReply {
        kind,
        stamp: String::new(),
        folder,
        moved: false,
        branch: None,
        detached: None,
        base: None,
        unrelated: false,
        ahead: 0,
        uncommitted: false,
        files: Vec::new(),
        diff: String::new(),
        truncated: false,
        more_new: 0,
        new_cut: false,
        reason,
        head: None,
        pr_base_unfetched: None,
        shown: None,
        note: None,
    }
}

/// What Changes answers for a folder it can't open: the folder exactly as it was reported, and the reason as the
/// sentence Files gives the same place.
fn refusal(folder: &str, why: Why) -> NoTarget {
    NoTarget {
        kind: ChangesKind::Refused,
        reason: Some(why.sentence(folder, "Changes")),
        folder: folder.to_string(),
    }
}

/// Whether `checkout` is not the one the session was launched in.
pub(super) fn moved_from_launch(row: &SessionInfo, checkout: &std::path::Path) -> bool {
    let checkout = checkout.to_string_lossy();
    checkout_of(row).is_none_or(|launch| !crate::projects::same_path(&launch.to_string_lossy(), &checkout))
}

/// The checkout to read: the one that holds the tab's current directory, the same one the Files tree is rooted at
/// (`project_root`), since both start from the same `Place`. A place the core may not touch is refused, never
/// replaced by the launch checkout.
pub(super) fn changes_target(row: &SessionInfo, place: &Place) -> Result<Target, NoTarget> {
    let (dir, shown) = match place {
        Place::Nowhere => {
            return Err(NoTarget {
                kind: ChangesKind::NoRepo,
                folder: String::new(),
                reason: None,
            });
        }
        Place::Unopenable { shown, why } => return Err(refusal(shown, *why)),
        Place::Open { dir, shown, .. } => (dir, shown),
    };
    let Some(checkout) = checkout_above(dir) else {
        return Err(NoTarget {
            kind: ChangesKind::NoRepo,
            folder: shown.clone(),
            reason: None,
        });
    };
    // The checkout may be above the folder, or reached through a link the folder's own check did not see.
    if off_limits(&checkout) {
        return Err(refusal(shown, Why::Network));
    }
    Ok(Target {
        moved: moved_from_launch(row, &checkout),
        checkout,
        task_base: None,
        pr_base: None,
    })
}

/// `target` with the bases the checkout may be compared with: the base branch of the task whose worktree it is,
/// and the base of the open pull request GitHub last reported for it.
pub(super) fn with_bases(st: &AppState, mut target: Target) -> Target {
    target.task_base = crate::tasks::task_at(st.home(), &target.checkout)
        .map(|t| t.base_branch)
        .filter(|b| !b.is_empty());
    target.pr_base = st.github().pr_base(&target.checkout);
    target
}

/// The reply for a check or read that failed.
fn error_reply(error: ChangesError, folder: &str, target: &Target) -> ChangesReply {
    match error {
        ChangesError::NoRepo => empty_reply(ChangesKind::NoRepo, folder.to_string(), None),
        ChangesError::Refused(reason) => empty_reply(ChangesKind::Refused, folder.to_string(), Some(reason)),
        ChangesError::Failed(reason) => empty_reply(
            ChangesKind::Failed,
            target.checkout.to_string_lossy().into_owned(),
            Some(reason),
        ),
    }
}

/// The reply to a request. Blocking.
fn answer(st: &AppState, row: &SessionInfo, req: &ChangesRequest, cancel: &AtomicBool) -> ChangesReply {
    let place = place_of(st, row);
    // Every answer carries the directory as the shell reported it, and says when the folder is not that one.
    ChangesReply {
        shown: place.shown().map(str::to_string),
        note: place.note(),
        ..read(st, row, &place, req, cancel)
    }
}

/// The reply for `place`, without what says where the tab is.
fn read(st: &AppState, row: &SessionInfo, place: &Place, req: &ChangesRequest, cancel: &AtomicBool) -> ChangesReply {
    let folder = place.shown().unwrap_or_default().to_string();
    let target = match changes_target(row, place) {
        Ok(target) => with_bases(st, target),
        Err(none) => return none.into_reply(),
    };
    let (cache, home) = (st.changes(), st.home());
    let check = match cache.check(home, &target, Instant::now() + CHECK_BUDGET, cancel) {
        Ok(check) => check,
        Err(e) => return error_reply(e, &folder, &target),
    };
    let stamp = reply_stamp(&check, req.hide_whitespace);
    if req.stamp.as_deref() == Some(stamp.as_str()) {
        return ChangesReply {
            stamp,
            ..empty_reply(ChangesKind::Same, target.checkout.to_string_lossy().into_owned(), None)
        };
    }
    match cache.read(home, &target, req.hide_whitespace, Instant::now() + READ_BUDGET, cancel) {
        Ok(reply) => reply,
        Err(e) => error_reply(e, &folder, &target),
    }
}

/// Sets the flag when it is dropped, so a request the app aborts stops the blocking work (as the search's does).
pub(super) struct CancelOnDrop(pub(super) Arc<AtomicBool>);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// POST /v1/sessions/{tab}/changes
pub async fn changes(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<ChangesRequest>) -> Response {
    let Some(row) = row_of(&st, &tab) else {
        return (StatusCode::NOT_FOUND, "There is no such terminal.").into_response();
    };
    if row.cwd.is_empty() && row.current_dir.as_deref().is_none_or(str::is_empty) {
        return (StatusCode::NOT_FOUND, "This terminal has no folder.").into_response();
    }
    let cancel = Arc::new(AtomicBool::new(false));
    let _stop = CancelOnDrop(cancel.clone());
    let state = st.clone();
    let done = tokio::task::spawn_blocking(move || answer(&state, &row, &req, &cancel)).await;
    match done {
        Ok(reply) => Json(reply).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The longest base a review request names.
const MAX_BASE: usize = 200;
/// The longest comments text the route takes.
const MAX_COMMENTS: usize = 1024 * 1024;

/// Why a session takes no review or comments now, as the `reason` of the 409.
fn busy_reason(busy: Busy) -> &'static str {
    match busy {
        Busy::Ended => "ended",
        Busy::Elevated => "elevated",
        Busy::Paused => "paused",
        Busy::Waiting => "waiting",
    }
}

/// The agent of a session that can take typed text now, or the 409 that says why not: "no_agent" for a plain shell,
/// "not_ready" when Claude Code's settings can't be read in time, the `busy` reason, else the refusal of a recognised
/// harness in front (#464, #508). Claude Code's settings and then the tab's processes are read first (`hooks_of`,
/// `harness_read_now`); only after both is the row, as it is now, judged: its readiness (`assess`), the harness it
/// names and the one the fresh read found, with no await between (#510). So a request held while either was read is
/// seen. The caller types right after it answers, with no await between, or calls it again before it types.
pub(super) async fn agent_ready(
    st: &AppState,
    tab: &str,
    row: &SessionInfo,
    session: &Arc<crate::pty::Session>,
) -> Result<String, Box<Response>> {
    let refused = |reason: &str| Box::new(cannot_resume(reason));
    if effective_agent(row).is_none() {
        return Err(refused("no_agent"));
    }
    let hooks = hooks_of(st, row).await.map_err(|NotReady| refused("not_ready"))?;
    let fresh = harness_read_now(st, tab, session.clone()).await;
    // From here to the caller's write, nothing waits.
    let Some(row) = row_of(st, tab) else {
        return Err(Box::new(
            (StatusCode::NOT_FOUND, "There is no such terminal.").into_response(),
        ));
    };
    let Some(agent) = effective_agent(&row) else {
        return Err(refused("no_agent"));
    };
    if let Some(why) = assess(st, tab, &row, session, hooks).busy {
        return Err(refused(busy_reason(why)));
    }
    // A recognised harness's menus are out of Marshell's sight, and one may take the text as its answer.
    if let Some(answer) = refused_in_front(st, Some(&row), fresh.as_deref()) {
        return Err(Box::new(answer));
    }
    Ok(agent)
}

/// Types `bytes` into the session, with no Enter, unless a request of the tab is held: the check and the write are one
/// step (`Holds::unless_held`), so a request held since `agent_ready` judged the tab, on another worker, is neither
/// released nor typed behind (#510). Unlike `/input` and paste it never releases one. False, with nothing typed, when
/// one is held: the route answers that the tab is waiting.
#[must_use]
pub(super) fn type_in(st: &AppState, tab: &str, session: &crate::pty::Session, bytes: Vec<u8>) -> bool {
    let typed = st.holds().unless_held(tab, || session.write_input(bytes)).is_some();
    // Only what was typed counts as typing: a key noted here would count as a pending question's answer.
    if typed {
        st.registry().note_input(tab);
    }
    typed
}

/// POST /v1/sessions/{tab}/review: types the agent's review command, or a request in words, with no Enter.
/// 404 unknown tab, 400 for a bad base, 409 for no agent or a session that takes no text now.
pub async fn review(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<ReviewRequest>) -> Response {
    let (Some(row), Some(session)) = (row_of(&st, &tab), st.session(&tab)) else {
        return (StatusCode::NOT_FOUND, "There is no such terminal.").into_response();
    };
    // A base is typed into the prompt as it is, so it has no control character.
    let base = req.base.as_deref().filter(|b| !b.is_empty());
    if base.is_some_and(|b| b.chars().count() > MAX_BASE || b.chars().any(char::is_control)) {
        return (StatusCode::BAD_REQUEST, "That base isn't a branch name.").into_response();
    }
    // Nothing waits between this and the typing.
    let agent = match agent_ready(&st, &tab, &row, &session).await {
        Ok(agent) => agent,
        Err(refused) => return *refused,
    };
    let typed = review_command(Some(&agent))
        .map(String::from)
        .unwrap_or_else(|| review_request(base));
    if !type_in(&st, &tab, &session, typed.clone().into_bytes()) {
        return cannot_resume("waiting");
    }
    Json(ReviewReply { typed }).into_response()
}

/// Whether the text can be pasted or written: not empty, not over 1 MiB, and no control character but a line break
/// and a tab. That refuses `\r` and Escape, so the text can never end a bracketed paste.
fn comments_refused(text: &str) -> Option<&'static str> {
    if text.is_empty() {
        return Some("There are no comments to send.");
    }
    if text.len() > MAX_COMMENTS {
        return Some("The comments are over 1 MiB.");
    }
    if text.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Some("The comments can't hold control characters.");
    }
    None
}

/// Writes the comments to `<folder>/comments-<unix ms>.md` through a temp file renamed into place, and returns the path.
/// A name that is taken gets `-<n>` after the time. Blocking.
fn write_comments(folder: &std::path::Path, text: &str) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or_default();
    let mut path = folder.join(format!("comments-{ms}.md"));
    let mut n = 1;
    while path.exists() {
        path = folder.join(format!("comments-{ms}-{n}.md"));
        n += 1;
    }
    let temp = folder.join(format!(".comments-{ms}.tmp"));
    std::fs::write(&temp, format!("{text}\n"))?;
    std::fs::rename(&temp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })?;
    Ok(path)
}

/// `refused`, once the comments file at `path` is removed off the async workers, as it was written: a refused call
/// leaves no file behind.
async fn unwritten(path: &std::path::Path, refused: Response) -> Response {
    let path = path.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || std::fs::remove_file(path)).await;
    refused
}

/// POST /v1/sessions/{tab}/comments: pastes the review comments into the agent's prompt, or, when they can't be
/// pasted, writes them to a file and pastes the line that points at it. No Enter either way. 404 unknown tab, 400 for
/// text that is refused, 409 for no agent or a session that takes no text now.
pub async fn comments(
    State(st): State<AppState>,
    Path(tab): Path<String>,
    Json(req): Json<CommentsRequest>,
) -> Response {
    let (Some(row), Some(session)) = (row_of(&st, &tab), st.session(&tab)) else {
        return (StatusCode::NOT_FOUND, "There is no such terminal.").into_response();
    };
    if let Some(why) = comments_refused(&req.text) {
        return (StatusCode::BAD_REQUEST, why).into_response();
    }
    // How the tab sees files is worked out first, which may wait on a distro's share. Then the tab is judged before a file
    // is written and before anything is typed: none waits between this judgment and a pasted comment.
    let target = ref_target_of(&st, &tab).await;
    let agent = match agent_ready(&st, &tab, &row, &session).await {
        Ok(agent) => agent,
        Err(refused) => return *refused,
    };
    let bracketed = session.bracketed_paste();
    if comments_delivery(Some(&agent)) == CommentsDelivery::Paste && bracketed && req.text.chars().count() <= PASTE_MAX
    {
        // As xterm.js pastes: a line break is a CR.
        let bytes = paste_pieces(&[&req.text.replace('\n', "\r")], true);
        if !type_in(&st, &tab, &session, bytes) {
            return cannot_resume("waiting");
        }
        return Json(CommentsReply {
            form: CommentsForm::Paste,
            path: None,
        })
        .into_response();
    }
    let folder = paths::attachments_dir(st.home()).join(&tab);
    // The line names the file as the tab's program opens it; where it can't open the folder, nothing is written.
    if let Err(why) = typed_path(&target, folder.clone()).await {
        return (StatusCode::UNPROCESSABLE_ENTITY, why).into_response();
    }
    let text = req.text;
    let written = tokio::task::spawn_blocking(move || write_comments(&folder, &text)).await;
    let Ok(Ok(path)) = written else {
        return (StatusCode::INTERNAL_SERVER_ERROR, "Couldn't save the comments.").into_response();
    };
    let typed = match typed_path(&target, path.clone()).await {
        Ok(typed) => typed,
        Err(why) => return unwritten(&path, (StatusCode::UNPROCESSABLE_ENTITY, why).into_response()).await,
    };
    // The file took its time: a request may have been held, or a harness come to the front, since the judgment above,
    // so the tab is judged again (#510). None waits between this judgment and the typing.
    let agent = match agent_ready(&st, &tab, &row, &session).await {
        Ok(agent) => agent,
        Err(refused) => return unwritten(&path, *refused).await,
    };
    let line = format!("Read my review comments in {}", attachment_ref(Some(&agent), &typed));
    if !type_in(&st, &tab, &session, paste_pieces(&[&line], bracketed)) {
        return unwritten(&path, cannot_resume("waiting")).await;
    }
    Json(CommentsReply {
        form: CommentsForm::File,
        path: Some(path.to_string_lossy().into_owned()),
    })
    .into_response()
}

/// The root's path below the checkout, with a trailing `/` ("" at the checkout itself). None when the root
/// isn't below it.
fn root_prefix(root: &std::path::Path, checkout: &std::path::Path) -> Option<String> {
    let below = root.strip_prefix(checkout).ok()?;
    let mut prefix = String::new();
    for part in below.components() {
        prefix.push_str(part.as_os_str().to_str()?);
        prefix.push('/');
    }
    Some(prefix)
}

/// The changed files under the root, as the tree marks them: the check's entries that aren't deleted, then its
/// new files, relative to the root, at most `MAX_MARKS`.
fn marks_of(check: &Check, prefix: &str) -> Vec<ChangeMark> {
    let entries = check
        .entries
        .iter()
        .filter(|e| e.status != DiffStatus::Deleted)
        .map(|e| (e.path.as_str(), e.status));
    let new_files = check.new_files.iter().map(|p| (p.as_str(), DiffStatus::Untracked));
    entries
        .chain(new_files)
        .filter_map(|(path, status)| {
            path.strip_prefix(prefix).map(|rest| ChangeMark {
                path: rest.to_string(),
                status,
            })
        })
        .take(MAX_MARKS)
        .collect()
}

/// The tree's marks for its root. Blocking, and never waits for git: with no check yet it answers none and
/// the next poll has them (`ChangesCache::marks`).
pub(super) fn tree_marks(st: &AppState, row: &SessionInfo, root: &Root) -> Vec<ChangeMark> {
    let (checkout, root_path) = match root {
        Root::Plain(_) => return Vec::new(),
        Root::Checkout(top) => (top, top),
        Root::InCheckout { root, checkout } => (checkout, root),
    };
    if off_limits(checkout) {
        return Vec::new();
    }
    let Some(prefix) = root_prefix(root_path, checkout) else {
        return Vec::new();
    };
    let target = with_bases(
        st,
        Target {
            checkout: checkout.clone(),
            moved: moved_from_launch(row, checkout),
            task_base: None,
            pr_base: None,
        },
    );
    match st.changes_arc().marks(st.home().to_path_buf(), target) {
        Some(check) => marks_of(&check, &prefix),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use marshell_protocol::api::{CommandState, SessionState};

    /// #510: review, comments and github/ask type through `type_in`, which checks for a held request and writes as one
    /// step (`Holds::unless_held`). A request held since the route judged the tab is neither released nor typed behind.
    #[test]
    fn type_in_never_releases_or_types_behind_a_request_held_since_the_tab_was_judged() {
        if std::env::var_os(super::super::fill::IDLE_CHILD).is_some() {
            std::thread::sleep(std::time::Duration::from_secs(30));
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let st = AppState::new("t".into(), 1, Vec::new(), home.path().join("home"), Vec::new());
        let session = super::super::fill::idle_session(
            "t1",
            "server::changes::tests::type_in_never_releases_or_types_behind_a_request_held_since_the_tab_was_judged",
            home.path(),
        );
        let (_hold, mut answer) = st
            .holds()
            .open(Some("t1".into()), "claude".into(), serde_json::json!({}));
        let typed = type_in(&st, "t1", &session, b"/code-review".to_vec());
        session.force_kill();
        assert!(!typed, "the text was typed behind the held request");
        assert!(st.holds().has_tab("t1"), "the held request was released");
        assert!(answer.try_recv().is_err(), "the held request was answered");
    }

    /// A folder with a `.git` folder in it, so the file-system walk finds a checkout (no git runs).
    fn checkout(base: &std::path::Path, name: &str) -> PathBuf {
        let dir = base.join(name);
        std::fs::create_dir_all(dir.join(".git")).unwrap();
        crate::projects::canonical(&dir)
    }

    fn row(cwd: &std::path::Path) -> SessionInfo {
        let text = cwd.to_string_lossy().into_owned();
        SessionInfo {
            tab_id: "t1".into(),
            name: "s1".into(),
            agent: None,
            harness: None,
            profile_id: "p".into(),
            cwd: text.clone(),
            current_dir: None,
            ssh: None,
            project: text,
            current_project: None,
            subfolder: String::new(),
            mode: None,
            state: SessionState::Running,
            command: CommandState::Unknown,
            paused: false,
            foreground: None,
            live: None,
            activity: None,
            status_note: None,
            muted: false,
            elevated: false,
            attention: None,
            stuck: None,
            preset: None,
            ports: Vec::new(),
            script: None,
            setup: None,
            references: None,
            turns: Default::default(),
        }
    }

    fn open(dir: &std::path::Path) -> Place {
        Place::Open {
            dir: dir.to_path_buf(),
            shown: dir.to_string_lossy().into_owned(),
            fell_back: None,
        }
    }

    #[test]
    fn target_is_the_checkout_holding_the_place_and_not_the_launch_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let a = checkout(&base, "a");
        let b = checkout(&base, "b");
        std::fs::create_dir_all(b.join("sub")).unwrap();
        let target = changes_target(&row(&a), &open(&b.join("sub"))).unwrap();
        assert_eq!(target.checkout, b);
        assert!(target.moved);
        // In the launch checkout the shell has not moved.
        let target = changes_target(&row(&a), &open(&a)).unwrap();
        assert_eq!(target.checkout, a);
        assert!(!target.moved);
    }

    #[test]
    fn target_refuses_a_refused_place_and_never_falls_back_to_the_launch_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let a = checkout(&base, "a");
        let shown = r"\\wsl.localhost\Ubuntu\home".to_string();
        let none = changes_target(
            &row(&a),
            &Place::Unopenable {
                shown: shown.clone(),
                why: Why::Network,
            },
        )
        .unwrap_err();
        assert_eq!(none.kind, ChangesKind::Refused);
        assert_eq!(
            none.reason.as_deref(),
            Some(r"\\wsl.localhost\Ubuntu\home is on a network share, so Changes doesn't read it.")
        );
        assert_eq!(none.folder, shown);
    }

    #[test]
    fn target_in_a_folder_outside_git_is_no_repo() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let plain = base.join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let none = changes_target(&row(&plain), &open(&plain)).unwrap_err();
        assert_eq!(none.kind, ChangesKind::NoRepo);
        assert_eq!(none.folder, plain.to_string_lossy());
        let nowhere = changes_target(&row(&plain), &Place::Nowhere).unwrap_err();
        assert_eq!(nowhere.kind, ChangesKind::NoRepo);
        assert_eq!(nowhere.folder, "");
    }

    #[test]
    fn the_root_prefix_is_its_path_below_the_checkout() {
        assert_eq!(
            root_prefix(std::path::Path::new("/r/sub/deep"), std::path::Path::new("/r")).as_deref(),
            Some("sub/deep/")
        );
        assert_eq!(
            root_prefix(std::path::Path::new("/r"), std::path::Path::new("/r")).as_deref(),
            Some("")
        );
        assert_eq!(
            root_prefix(std::path::Path::new("/x"), std::path::Path::new("/r")),
            None
        );
    }
}
