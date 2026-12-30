//! A text tab's save. These are the only routes that take a file path to write, so each path is
//! checked three times before a byte moves: its shape (`files::refused`, absolute, no `..`), the
//! links on the way (`files::links_refused`), and whose file it is (`userfiles::guard`).
//!
//! A save names the hash of the bytes the tab loaded. The file is written only while it still
//! holds them, and only after a copy of them is on disk (`userfiles::history`). A write that is
//! cut short puts them back. The app's exit would cut one short with nothing left to do that, so a
//! closing core waits for the writes under way, and starts no other once that wait is over (`door`, #777).

use super::door::Door;
use super::{AppState, files};
use crate::config::hash::hash_bytes;
use crate::projects::same_path;
use crate::userfiles::guard::{SaveRefusal, save_refusal};
use crate::userfiles::history::{History, Saved};
use crate::userfiles::write::{open_to_write, write_in_place, write_whole};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use stackade_protocol::api::{FileConflict, FileSaved, FileUnsave};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const BAD_PATH: &str = "That path can't be saved.";
const READ_ONLY: &str = "The file is read-only or in use by another program.";
/// The refusal of a write into a person's file once a closing core has waited for the ones under way.
pub(super) const CLOSING: &str = "StackADE is closing, so it saves no more files.";

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// One save at a time, so two saves of one file can't both pass the hash check.
static SAVE_LOCK: Mutex<()> = Mutex::new(());

/// How old the newest copy of a file may be before an auto save takes another: five minutes, so the file history's twenty copies
/// reach back at least 100 minutes of auto saves (6r-2 decision 24).
pub const AUTO_COPY_MS: u64 = 300_000;

/// The hash of the bytes StackADE last wrote to each file, by `written_key`. It lives in memory, so after a restart the first auto
/// save of each file takes a copy.
static WRITTEN: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);

/// A path's key in `WRITTEN`: its trailing separators trimmed and, on Windows, ASCII-lowercased, so two paths share a key exactly
/// when `same_path` calls them the same.
fn written_key(path: &str) -> String {
    let trimmed = path.trim_end_matches(['/', '\\']);
    // All separators (a root), or just a drive letter ("C:"): one separator stays, as `same_path` keeps it.
    let key = if trimmed.len() != path.len() && (trimmed.is_empty() || (trimmed.len() == 2 && trimmed.ends_with(':'))) {
        &path[..trimmed.len() + 1]
    } else {
        trimmed
    };
    if cfg!(windows) {
        key.to_ascii_lowercase()
    } else {
        key.to_string()
    }
}

/// The hash of the bytes StackADE last wrote to `path` in this run, if it wrote any. The lock is held for the lookup only.
fn last_written(path: &Path) -> Option<String> {
    let map = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    map.get(&written_key(&path.to_string_lossy())).cloned()
}

/// Notes that `path` now holds the bytes of `hash`, written by StackADE. The lock is held for the insert only.
fn remember_written(path: &Path, hash: &str) {
    let mut map = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
    map.insert(written_key(&path.to_string_lossy()), hash.to_string());
}

/// Whether a save takes a copy of the old bytes before it writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copy {
    /// A save by hand, and an undo: every time.
    Always,
    /// An auto save: only when the newest copy is at least this many milliseconds old, or there is none.
    IfOlderThan(u64),
}

/// Whether the copy is due, given when the file's newest copy was taken. A copy dated after `now` (the clock was set back) does
/// not hold copies off.
fn copy_due(copy: &Copy, newest: Option<u64>, now: u64) -> bool {
    match (copy, newest) {
        (Copy::Always, _) | (_, None) => true,
        (Copy::IfOlderThan(ms), Some(at)) => at > now || now - at >= *ms,
    }
}

#[derive(Deserialize)]
pub struct SaveQuery {
    path: String,
    expect: Option<String>,
    /// `auto=1`: the save is the editor's auto save, which takes a file-history copy only every `AUTO_COPY_MS`.
    #[serde(default, deserialize_with = "flag")]
    auto: Option<bool>,
}

/// A query flag: `1` and `true` are on, anything else is off. (serde reads a bool from `true` and `false` only, and a flag that
/// is not understood must not fail the save.)
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    let text = Option::<String>::deserialize(d)?;
    Ok(text.map(|t| t == "1" || t == "true"))
}

/// What the tab says the disk holds.
enum Expect {
    /// No file: the tab's file was deleted, and the save puts it back.
    NoFile,
    /// A file with this hash.
    Hash(String),
}

fn parse_expect(text: Option<&str>) -> Option<Expect> {
    let text = text?;
    if text == "none" {
        return Some(Expect::NoFile);
    }
    let hex = text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    (text.len() == 64 && hex).then(|| Expect::Hash(text.to_string()))
}

/// How a save ended.
enum Done {
    Saved(FileSaved),
    /// The disk doesn't hold what the tab expected. The hash is the disk's, None for no file.
    Conflict(Option<String>),
    BadPath,
    Refused(SaveRefusal),
    ReadOnly,
    /// An undo names a save the history doesn't hold for this file.
    NoSuchSave,
    /// The core closes, and could no longer finish the write. The page keeps the edits unsaved.
    Closing,
    Failed(String),
}

impl IntoResponse for Done {
    fn into_response(self) -> Response {
        match self {
            Done::Saved(saved) => Json(saved).into_response(),
            Done::Conflict(hash) => (StatusCode::CONFLICT, Json(FileConflict { hash })).into_response(),
            Done::BadPath => (StatusCode::BAD_REQUEST, BAD_PATH).into_response(),
            Done::Refused(why) => (StatusCode::FORBIDDEN, why.line()).into_response(),
            Done::ReadOnly => (StatusCode::FORBIDDEN, READ_ONLY).into_response(),
            Done::NoSuchSave => StatusCode::NOT_FOUND.into_response(),
            Done::Closing => (StatusCode::SERVICE_UNAVAILABLE, CLOSING).into_response(),
            Done::Failed(text) => (StatusCode::INTERNAL_SERVER_ERROR, text).into_response(),
        }
    }
}

/// The path when its text may be saved to: not refused (a file in an installed WSL distro's share excepted), absolute,
/// and with no `..` part. It reads the string only, but asks WSL for its distros when the path names a share, so it
/// is blocking.
fn shaped(path: &str) -> Option<PathBuf> {
    shaped_with(path, &files::installed_distros)
}

/// `shaped` with the installed distros from `installed`.
fn shaped_with(path: &str, installed: files::Installed) -> Option<PathBuf> {
    if files::refused_except_wsl_with(path, installed) {
        return None;
    }
    let path = PathBuf::from(path);
    let dotted = path.components().any(|c| c == Component::ParentDir);
    (path.is_absolute() && !dotted).then_some(path)
}

/// Why `path` may not be written, from the disk: a link on the way that must not be followed, or a
/// file that is StackADE's own or an organization's. None when the save may go on.
fn barred(path: &Path, home: &Path) -> Option<Done> {
    if files::links_refused(path) {
        return Some(Done::BadPath);
    }
    save_refusal(path, home).map(Done::Refused)
}

/// What is at a path.
enum Disk {
    Nothing,
    /// A regular file's bytes and whether its permissions say read-only.
    File(Vec<u8>, bool),
    /// A regular file past the cap. No tab loaded it, so only its hash is read.
    Large(String),
    /// A folder, a device, or a file that can't be opened.
    Other,
}

fn read_disk(path: &Path) -> io::Result<Disk> {
    match std::fs::metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Disk::Nothing),
        Err(e) => return Err(e),
        Ok(meta) if !meta.is_file() => return Ok(Disk::Other),
        Ok(_) => {}
    }
    let Some((mut file, meta)) = files::open_regular(path) else {
        return Ok(Disk::Other);
    };
    let read_only = meta.permissions().readonly();
    let mut bytes = Vec::new();
    // A PDF may be as large as a save of one is allowed to make it.
    let cap = if files::is_pdf(&path.to_string_lossy()) {
        files::SAVE_PDF_CAP
    } else {
        files::TEXT_CAP
    };
    (&mut file).take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 <= cap {
        return Ok(Disk::File(bytes, read_only));
    }
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    io::copy(&mut file, &mut hasher)?;
    Ok(Disk::Large(hex::encode(hasher.finalize())))
}

/// A write that failed, as an answer.
fn write_failed(e: io::Error) -> Done {
    // Windows: 32 is a sharing violation and 33 a lock violation, another program holds the file.
    let held = cfg!(windows) && matches!(e.raw_os_error(), Some(32 | 33));
    if e.kind() == io::ErrorKind::PermissionDenied || held {
        Done::ReadOnly
    } else {
        Done::Failed(e.to_string())
    }
}

/// The answer to a save that left `path` holding bytes of `hash`.
fn saved(path: &Path, hash: String, snapshot: Option<String>) -> Done {
    // Every write that completes ends here, so the file's bytes are StackADE's own last write.
    remember_written(path, &hash);
    answer(path, hash, snapshot)
}

/// What a save answers, from the file as it is now.
fn answer(path: &Path, hash: String, snapshot: Option<String>) -> Done {
    match std::fs::metadata(path) {
        Ok(meta) => Done::Saved(FileSaved {
            size: meta.len(),
            modified_ms: files::modified_ms(&meta),
            hash,
            snapshot,
        }),
        Err(e) => Done::Failed(e.to_string()),
    }
}

/// The disk's hash when it holds a file, for the answer to a save that found one it didn't expect.
fn found(disk: io::Result<Disk>) -> Done {
    match disk {
        Ok(Disk::File(bytes, _)) => Done::Conflict(Some(hash_bytes(&bytes))),
        Ok(Disk::Large(hash)) => Done::Conflict(Some(hash)),
        Ok(Disk::Nothing) => Done::Conflict(None),
        Ok(Disk::Other) => Done::BadPath,
        Err(e) => write_failed(e),
    }
}

/// The save itself, under the lock: read, compare, copy the old bytes, write. The caller is inside the door `writes`.
fn save_checked(path: &Path, expect: &Expect, body: &[u8], home: &Path, copy: Copy, writes: &Door) -> Done {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // The shutdown's wait can end while this one stands in line for the lock, and the exit would cut a write that begins then.
    if writes.is_closed() {
        return Done::Closing;
    }
    let new_hash = hash_bytes(body);
    match (read_disk(path), expect) {
        (Ok(Disk::Nothing), Expect::NoFile) => {
            // A save puts a file back; it never makes the folder the file was in.
            if !path.parent().is_some_and(Path::is_dir) {
                return Done::BadPath;
            }
            match write_in_place(path, body, true) {
                Ok(()) => saved(path, new_hash, None),
                // Something made the file between the read and the write.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => found(read_disk(path)),
                Err(e) => write_failed(e),
            }
        }
        (Ok(Disk::File(bytes, read_only)), Expect::Hash(expected)) if hash_bytes(&bytes) == *expected => {
            if bytes == body {
                // Nothing is written, so the bytes stay whoever's they were: an auto save over another
                // program's write still takes its copy.
                return answer(path, new_hash, None);
            }
            if read_only {
                return Done::ReadOnly;
            }
            replace(path, &bytes, body, new_hash, home, copy)
        }
        (disk, _) => found(disk),
    }
}

/// Writes `new` over a file that holds `old`, once a copy of `old` is on disk. A write that fails
/// leaves the file holding `old`. The caller holds the lock.
fn replace(path: &Path, old: &[u8], new: &[u8], new_hash: String, home: &Path, copy: Copy) -> Done {
    replace_with(path, old, new, new_hash, home, copy, write_whole)
}

/// `replace`, with the write of an open file's whole content as `put`, so a test can cut it short.
fn replace_with(
    path: &Path,
    old: &[u8],
    new: &[u8],
    new_hash: String,
    home: &Path,
    copy: Copy,
    put: impl Fn(&mut File, &[u8]) -> io::Result<()>,
) -> Done {
    // The file is opened before its copy is taken: one that can't be written (another program
    // holds it, or the rights are missing) costs no copy, however often the save is tried.
    let mut file = match open_to_write(path, false) {
        Ok(file) => file,
        Err(e) => return write_failed(e),
    };
    let history = History::new(home);
    let now = now_ms();
    // An auto save skips its copy while the file's newest is fresh. A history that can't be read is no reason to skip: the copy is
    // taken, and fails the save, as it always has, if the history can't be written.
    // A file that isn't what StackADE last wrote there (another program or an agent wrote it, or StackADE never has in this run) is
    // copied whatever the newest copy's age, as a save by hand would.
    let copy = match copy {
        Copy::IfOlderThan(_) if last_written(path).as_deref() != Some(hash_bytes(old).as_str()) => Copy::Always,
        other => other,
    };
    let due = copy_due(&copy, history.newest_ms(path).unwrap_or(None), now);
    let snapshot = if due {
        match history.take(path, old, &new_hash, now) {
            Ok(id) => Some(id),
            Err(e) => {
                return Done::Failed(format!(
                    "The file's old text could not be copied, so it was not saved: {e:#}"
                ));
            }
        }
    } else {
        None
    };
    match put(&mut file, new) {
        Ok(()) => {
            // Closed first, so the time the answer carries is the one the file keeps.
            drop(file);
            saved(path, new_hash, snapshot)
        }
        Err(e) => {
            // A write cut short (a full disk) left part of the new text in the file: the old bytes
            // go back over it. If that fails too they are still in the file history, and when this
            // save took no copy of them (an auto save, with a fresh copy of an older text), they are
            // copied now.
            if put(&mut file, old).is_err() && snapshot.is_none() {
                let _ = history.take(path, old, &new_hash, now);
            }
            write_failed(e)
        }
    }
}

/// The undo itself, under the lock: the file goes back only while it holds what the save wrote.
fn unsave_checked(path: &Path, save: &Saved, home: &Path, writes: &Door) -> Done {
    let _guard = SAVE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // As in `save_checked`: the exit would cut a write that begins after the shutdown's wait.
    if writes.is_closed() {
        return Done::Closing;
    }
    match read_disk(path) {
        Ok(Disk::File(bytes, read_only)) if hash_bytes(&bytes) == save.after_hash => {
            if read_only {
                return Done::ReadOnly;
            }
            // The undo is a save like any other, so it can be undone too.
            replace(path, &bytes, &save.before, hash_bytes(&save.before), home, Copy::Always)
        }
        disk => found(disk),
    }
}

/// PUT /v1/files/content?path=<absolute>&expect=<hash|none>, the body the file's new bytes. The
/// route's body limit is the PDF one; only a path ending in `.pdf` may pass `TEXT_CAP`.
pub async fn save(State(st): State<AppState>, Query(q): Query<SaveQuery>, body: Bytes) -> Response {
    if body.len() as u64 > files::TEXT_CAP && !files::is_pdf(&q.path) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    let Some(expect) = parse_expect(q.expect.as_deref()) else {
        return Done::BadPath.into_response();
    };
    let home = st.home().to_path_buf();
    let copy = if q.auto == Some(true) {
        Copy::IfOlderThan(AUTO_COPY_MS)
    } else {
        Copy::Always
    };
    let done = tokio::task::spawn_blocking(move || {
        // First, and held to the end: a shutdown counts the save from here on, while WSL is still asked about its path too.
        let Some(_writing) = st.0.writes.enter() else {
            return Done::Closing;
        };
        let Some(path) = shaped(&q.path) else {
            return Done::BadPath;
        };
        barred(&path, &home).unwrap_or_else(|| save_checked(&path, &expect, &body, &home, copy, &st.0.writes))
    })
    .await;
    match done {
        Ok(done) => done.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// POST /v1/files/unsave: puts back what the save `snapshot` replaced at `path`.
pub async fn unsave(State(st): State<AppState>, Json(req): Json<FileUnsave>) -> Response {
    let home = st.home().to_path_buf();
    let done = tokio::task::spawn_blocking(move || {
        // First, as in `save`.
        let Some(_writing) = st.0.writes.enter() else {
            return Done::Closing;
        };
        let Some(path) = shaped(&req.path) else {
            return Done::BadPath;
        };
        if let Some(no) = barred(&path, &home) {
            return no;
        }
        let save = match History::new(&home).get(&req.snapshot) {
            Ok(Some(save)) => save,
            Ok(None) => return Done::NoSuchSave,
            Err(e) => return Done::Failed(format!("{e:#}")),
        };
        // A save's copy goes back to the file it came from and to no other.
        if !same_path(&save.path.to_string_lossy(), &path.to_string_lossy()) {
            return Done::NoSuchSave;
        }
        unsave_checked(&path, &save, &home, &st.0.writes)
    })
    .await;
    match done {
        Ok(done) => done.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// Writes and drafts while the core closes (#777).
#[cfg(test)]
mod while_closing {
    use super::*;
    use crate::server::starts::Step;
    use crate::server::{CoreConfig, RunningCore, router, start};
    use crate::userfiles::drafts::DRAFTS_LOCK;
    use axum::body::Body;
    use axum::http::{Request, header};
    use serde_json::json;
    use std::sync::mpsc;
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use tower::ServiceExt;

    async fn core_in(home: &Path) -> RunningCore {
        start(CoreConfig {
            home: home.to_path_buf(),
            allowed_origins: vec![],
            programs_dir: None,
            notify: None,
            focus: None,
            notify_paused: Default::default(),
            window_hidden: Default::default(),
            in_front: None,
            import: None,
            default_folder: None,
            dev_build: false,
            dev_scratch_home: false,
        })
        .await
        .unwrap()
    }

    /// A folder of the person's with `a.txt` in it, which holds "old".
    fn a_file() -> (tempfile::TempDir, PathBuf) {
        let folder = tempfile::tempdir().unwrap();
        // As the core spells it: canonical, without the `\\?\` prefix.
        let real = std::fs::canonicalize(folder.path()).unwrap();
        let text = real.to_string_lossy().into_owned();
        let file = Path::new(text.strip_prefix(r"\\?\").unwrap_or(&text)).join("a.txt");
        std::fs::write(&file, "old").unwrap();
        (folder, file)
    }

    async fn send(st: &AppState, method: &str, uri: &str, body: String) -> (StatusCode, String) {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, st.host())
            .header(header::AUTHORIZATION, format!("Bearer {}", st.token()))
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap();
        let answer = router(st.clone()).oneshot(request).await.unwrap();
        let status = answer.status();
        let text = axum::body::to_bytes(answer.into_body(), 64 * 1024).await.unwrap();
        (status, String::from_utf8_lossy(&text).into_owned())
    }

    fn enc(path: &Path) -> String {
        path.to_string_lossy().bytes().map(|b| format!("%{b:02X}")).collect()
    }

    /// Saves `new` over the file while it holds `old`.
    async fn save_over(st: &AppState, path: &Path, old: &str, new: &str) -> (StatusCode, String) {
        let expect = hash_bytes(old.as_bytes());
        let uri = format!("/v1/files/content?path={}&expect={expect}", enc(path));
        send(st, "PUT", &uri, new.into()).await
    }

    async fn put_draft(st: &AppState, path: &Path, text: &str) -> (StatusCode, String) {
        let draft = json!({
            "path": path.to_string_lossy(), "text": text, "base_text": "old", "base_hash": hash_bytes(b"old"),
            "encoding": "utf-8", "eol": "lf", "edited_ms": 1,
        });
        send(st, "PUT", "/v1/drafts/one", draft.to_string()).await
    }

    /// Holds `lock` on a thread of its own until the answer is dropped, so a write that needs it stays under way.
    fn hold(lock: &'static Mutex<()>) -> mpsc::Sender<()> {
        let (held, is_held) = mpsc::channel();
        let (go_on, told) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _held = lock.lock().unwrap_or_else(|e| e.into_inner());
            held.send(()).unwrap();
            let _ = told.recv();
        });
        is_held.recv().unwrap();
        go_on
    }

    async fn under_way(st: &AppState, writes: usize) {
        let begun = Instant::now();
        while st.0.writes.under_way() != writes {
            assert!(begun.elapsed() < Duration::from_secs(10), "a write never began");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// Closes the core while a write is held, lets the write go on, and answers what `then` finds once the shutdown has returned: the
    /// app exits right after.
    async fn close_during<T: Send + 'static>(
        core: RunningCore,
        go_on: mpsc::Sender<()>,
        then: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        let closing: JoinHandle<T> = std::thread::spawn(move || {
            core.shutdown();
            then()
        });
        // A shutdown that doesn't wait is over well before this, and `then` has looked.
        let begun = Instant::now();
        while !closing.is_finished() && begun.elapsed() < Duration::from_millis(700) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(go_on);
        tokio::task::block_in_place(|| closing.join()).unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_under_way_when_closing_begins_is_whole_when_the_shutdown_returns() {
        let home = tempfile::tempdir().unwrap();
        let (_folder, file) = a_file();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let go_on = hold(&SAVE_LOCK);
        let (asker, path) = (st.clone(), file.clone());
        let saving = tokio::spawn(async move { save_over(&asker, &path, "old", "the new text").await });
        under_way(&st, 1).await;

        let found = close_during(core, go_on, move || std::fs::read_to_string(file).unwrap()).await;

        let (status, text) = saving.await.unwrap();
        assert_eq!(found, "the new text");
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(st.0.writes.under_way(), 0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_drafts_writes_under_way_when_closing_begins_are_done_when_the_shutdown_returns() {
        let home = tempfile::tempdir().unwrap();
        let (_folder, file) = a_file();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let (pdf, dropped) = (file.with_file_name("b.pdf"), file.with_file_name("c.txt"));
        assert_eq!(put_draft(&st, &dropped, "typed").await.0, StatusCode::NO_CONTENT);
        let go_on = hold(&DRAFTS_LOCK);
        let text = tokio::spawn({
            let st = st.clone();
            async move { put_draft(&st, &file, "typed").await }
        });
        let others = [
            ("PUT", format!("/v1/drafts/pdf?path={}&base=none&edited=1", enc(&pdf))),
            ("DELETE", format!("/v1/drafts/one?path={}", enc(&dropped))),
        ]
        .map(|(method, uri)| {
            let st = st.clone();
            tokio::spawn(async move { send(&st, method, &uri, "notes".into()).await })
        });
        under_way(&st, 3).await;

        let drafts = crate::paths::drafts_dir(home.path());
        let found = close_during(core, go_on, move || {
            let files = |dir: &Path| {
                let entries = std::fs::read_dir(dir).into_iter().flatten();
                entries.filter(|e| e.as_ref().unwrap().path().is_file()).count()
            };
            (files(&drafts), files(&drafts.join("pdf")))
        })
        .await;

        // The text's draft, without the dropped one, and the PDF's bytes with their record.
        assert_eq!(found, (1, 2));
        for asked in others.into_iter().chain([text]) {
            assert_eq!(asked.await.unwrap().0, StatusCode::NO_CONTENT);
        }
    }

    /// The notes of a PDF saved right before the window's X reach the core while it ends the terminals, and the page keeps no draft
    /// of them in time (#778).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_and_an_undo_that_arrive_while_the_terminals_are_being_ended_are_written() {
        let home = tempfile::tempdir().unwrap();
        let (_folder, file) = a_file();
        let undone = file.with_file_name("b.txt");
        std::fs::write(&undone, "old").unwrap();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let (status, text) = save_over(&st, &undone, "old", "saved").await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        let undo = json!({ "path": undone.to_string_lossy(), "snapshot": saved["snapshot"] }).to_string();
        let shell = if cfg!(windows) {
            ["ping", "-n", "300", "127.0.0.1"].as_slice()
        } else {
            &["sleep", "300"]
        };
        let tab = json!({ "cols": 80, "rows": 24, "shell": shell }).to_string();
        let (status, text) = send(&st, "POST", "/v1/sessions", tab).await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let (ended, one_ended) = mpsc::channel();
        let (go_on, told) = mpsc::channel::<()>();
        let told = Mutex::new(told);
        st.0.starts.watch(move |step| {
            if let Step::Ended(_) = step {
                ended.send(()).unwrap();
                let _ = told.lock().unwrap().recv();
            }
        });

        let path = file.clone();
        let closing = std::thread::spawn(move || {
            core.shutdown();
            [path, undone].map(|path| std::fs::read_to_string(path).unwrap())
        });
        tokio::task::block_in_place(|| one_ended.recv()).unwrap();
        let save = save_over(&st, &file, "old", "the new text").await;
        let undo = send(&st, "POST", "/v1/files/unsave", undo).await;
        go_on.send(()).unwrap();
        let found = tokio::task::block_in_place(|| closing.join()).unwrap();

        assert_eq!(save.0, StatusCode::OK, "{}", save.1);
        assert_eq!(undo.0, StatusCode::OK, "{}", undo.1);
        assert_eq!(found, ["the new text", "old"]);
    }

    /// The app exits right after the shutdown, and would cut it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_still_in_line_when_the_wait_ends_starts_no_write() {
        let home = tempfile::tempdir().unwrap();
        let (_folder, file) = a_file();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let (status, text) = save_over(&st, &file, "old", "saved").await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        let undo = json!({ "path": file.to_string_lossy(), "snapshot": saved["snapshot"] }).to_string();
        let go_on = hold(&SAVE_LOCK);
        let (asker, path) = (st.clone(), file.clone());
        let saving = tokio::spawn(async move { save_over(&asker, &path, "saved", "late").await });
        let asker = st.clone();
        let undoing = tokio::spawn(async move { send(&asker, "POST", "/v1/files/unsave", undo).await });
        under_way(&st, 2).await;

        tokio::task::block_in_place(|| core.shutdown_waiting(Duration::from_millis(100)));
        drop(go_on);

        assert_eq!([saving.await.unwrap(), undoing.await.unwrap()], [refused(), refused()]);
        assert_eq!(std::fs::read(&file).unwrap(), b"saved");
    }

    fn refused() -> (StatusCode, String) {
        let text = "StackADE is closing, so it saves no more files.";
        (StatusCode::SERVICE_UNAVAILABLE, text.into())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn once_the_shutdown_has_waited_a_save_and_an_undo_are_refused_and_a_draft_is_kept() {
        let home = tempfile::tempdir().unwrap();
        let (_folder, file) = a_file();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let (status, text) = save_over(&st, &file, "old", "saved").await;
        assert_eq!(status, StatusCode::OK, "{text}");
        let saved: serde_json::Value = serde_json::from_str(&text).unwrap();
        let undo = json!({ "path": file.to_string_lossy(), "snapshot": saved["snapshot"] }).to_string();
        tokio::task::block_in_place(|| core.shutdown());

        assert_eq!(save_over(&st, &file, "saved", "late").await, refused());
        assert_eq!(send(&st, "POST", "/v1/files/unsave", undo).await, refused());
        assert_eq!(std::fs::read(&file).unwrap(), b"saved");
        // The door comes before the path is looked at, so a shutdown counts a save whose path is slow to look at.
        let bad = json!({ "path": "relative.txt", "snapshot": "f1" }).to_string();
        assert_eq!(save_over(&st, Path::new("relative.txt"), "", "x").await, refused());
        assert_eq!(send(&st, "POST", "/v1/files/unsave", bad).await, refused());
        assert_eq!(put_draft(&st, &file, "late").await.0, StatusCode::NO_CONTENT);

        // A core that takes this one's place in the same app finds the draft, and saves.
        let next = core_in(home.path()).await;
        let uri = format!("/v1/drafts/one?path={}", enc(&file));
        let (_, draft) = send(&next.state, "GET", &uri, String::new()).await;
        let (status, text) = save_over(&next.state, &file, "saved", "late").await;
        tokio::task::block_in_place(|| next.shutdown());
        assert!(draft.contains("\"text\":\"late\""), "{draft}");
        assert_eq!(status, StatusCode::OK, "{text}");
        assert_eq!(std::fs::read(&file).unwrap(), b"late");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_write_that_never_ends_holds_the_shutdown_for_the_limit_only() {
        let home = tempfile::tempdir().unwrap();
        let (_folder, file) = a_file();
        let core = core_in(home.path()).await;
        let st = core.state.clone();
        let go_on = hold(&SAVE_LOCK);
        let saving = tokio::spawn(async move { save_over(&st, &file, "old", "new").await });
        under_way(&core.state, 1).await;

        let limit = Duration::from_millis(300);
        let begun = Instant::now();
        tokio::task::block_in_place(|| core.shutdown_waiting(limit));
        let took = begun.elapsed();

        // Before the checks: a run that fails leaves no thread that waits behind either.
        drop(go_on);
        saving.await.unwrap();
        assert!(took >= limit, "it didn't wait: {took:?}");
        assert!(took < Duration::from_secs(5), "it waited past the limit: {took:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::Write;

    /// The save of a core that isn't closing.
    fn save_checked(path: &Path, expect: &Expect, body: &[u8], home: &Path, copy: Copy) -> Done {
        super::save_checked(path, expect, body, home, copy, &Door::default())
    }

    /// A file in an installed distro's share can be saved to; any other network path never can (ADR 0008).
    #[test]
    fn a_save_may_name_a_file_in_an_installed_distro_and_in_no_other_share() {
        let list = || vec!["Ubuntu".to_string()];
        assert_eq!(
            shaped_with(r"\\wsl.localhost\Ubuntu\home\me\a.txt", &list),
            Some(PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\a.txt"))
        );
        assert_eq!(
            shaped_with(r"\\wsl$\Ubuntu\home\me\a.txt", &list),
            Some(PathBuf::from(r"\\wsl$\Ubuntu\home\me\a.txt"))
        );
        for no in [
            r"\\wsl.localhost\Debian\home\me\a.txt",
            r"\\192.0.2.1\share\a.txt",
            r"\\wsl.localhost.evil\Ubuntu\a.txt",
            r"\\wsl.localhost\Ubuntu\home\..\..\a.txt",
            r"\\?\UNC\wsl.localhost\Ubuntu\a.txt",
            "relative.txt",
        ] {
            assert_eq!(shaped_with(no, &list), None, "{no}");
        }
    }

    /// How many copies the file history holds.
    fn copies(home: &Path) -> usize {
        let Ok(dir) = std::fs::read_dir(crate::paths::file_history_dir(home)) else {
            return 0;
        };
        dir.filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
            .count()
    }

    #[test]
    fn a_write_cut_short_puts_the_old_bytes_back() {
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        let (old, new) = (
            b"the old text".as_slice(),
            b"a new text that is longer than the old one".as_slice(),
        );
        std::fs::write(&path, old).unwrap();
        // The first write stops half-way, as a full disk would; the next one works.
        let calls = Cell::new(0);
        let put = |file: &mut File, bytes: &[u8]| {
            calls.set(calls.get() + 1);
            if calls.get() > 1 {
                return write_whole(file, bytes);
            }
            file.write_all(&bytes[..bytes.len() / 2])?;
            Err(io::Error::other("the disk is full"))
        };
        let done = replace_with(&path, old, new, hash_bytes(new), home.path(), Copy::Always, put);
        assert!(matches!(done, Done::Failed(_)));
        assert_eq!(std::fs::read(&path).unwrap(), old);
        // The copy stays: it is the only one if the second write fails too.
        assert_eq!(copies(home.path()), 1);
    }

    const AUTO: Copy = Copy::IfOlderThan(AUTO_COPY_MS);

    /// A save of "old" to "new" in a fresh folder, with the newest copy of the file `age_ms` old (none for None).
    fn saved_with_copy_aged(age_ms: Option<u64>, copy: Copy) -> (Done, tempfile::TempDir, tempfile::TempDir, PathBuf) {
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        // StackADE made the file, so what it holds is StackADE's own last write.
        let made = save_checked(&path, &Expect::NoFile, b"old", home.path(), Copy::Always);
        assert!(matches!(made, Done::Saved(_)));
        if let Some(age) = age_ms {
            let at = now_ms() - age;
            History::new(home.path()).take(&path, b"older", "h", at).unwrap();
        }
        let done = save_checked(&path, &Expect::Hash(hash_bytes(b"old")), b"new", home.path(), copy);
        // Both folders are handed back, so they live while the caller reads the file and the history.
        (done, home, dir, path)
    }

    fn snapshot_of(done: Done) -> Option<String> {
        match done {
            Done::Saved(saved) => saved.snapshot,
            _ => panic!("the save did not work"),
        }
    }

    #[test]
    fn an_auto_save_takes_no_copy_when_the_newest_is_under_5_minutes_old() {
        let (done, home, _dir, path) = saved_with_copy_aged(Some(60_000), AUTO);
        assert_eq!(snapshot_of(done), None);
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        // The index is as it was: the one copy it held.
        assert_eq!(copies(home.path()), 1);
    }

    #[test]
    fn an_auto_save_takes_a_copy_when_the_newest_is_5_minutes_old() {
        let (done, home, _dir, path) = saved_with_copy_aged(Some(AUTO_COPY_MS + 60_000), AUTO);
        assert!(snapshot_of(done).is_some());
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert_eq!(copies(home.path()), 2);
    }

    #[test]
    fn an_auto_save_of_a_file_with_no_copies_takes_one() {
        let (done, home, _dir, _path) = saved_with_copy_aged(None, AUTO);
        assert!(snapshot_of(done).is_some());
        assert_eq!(copies(home.path()), 1);
    }

    #[test]
    fn a_save_without_auto_always_takes_a_copy() {
        let (done, home, _dir, _path) = saved_with_copy_aged(Some(1_000), Copy::Always);
        assert!(snapshot_of(done).is_some());
        assert_eq!(copies(home.path()), 2);
    }

    #[test]
    fn the_copy_is_due_from_exactly_5_minutes() {
        let now = 10_000_000;
        assert!(!copy_due(&AUTO, Some(now - 299_999), now));
        assert!(copy_due(&AUTO, Some(now - 300_000), now));
        assert!(copy_due(&AUTO, None, now));
        // A copy from the future (the clock went back) is no reason to go without copies until the clock catches up.
        assert!(copy_due(&AUTO, Some(now + 1_000), now));
        assert!(copy_due(&Copy::Always, Some(now), now));
    }

    #[test]
    fn a_cut_short_auto_save_that_cannot_restore_takes_the_copy_it_skipped() {
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        let (old, new) = (b"the old text".as_slice(), b"a new text that is longer".as_slice());
        let made = save_checked(&path, &Expect::NoFile, old, home.path(), Copy::Always);
        assert!(matches!(made, Done::Saved(_)));
        let at = now_ms() - 1_000;
        History::new(home.path()).take(&path, b"older", "h", at).unwrap();
        // Every write stops half-way, so the old bytes can't be put back either.
        let put = |file: &mut File, bytes: &[u8]| {
            file.write_all(&bytes[..bytes.len() / 2])?;
            Err(io::Error::other("the disk is full"))
        };
        let done = replace_with(&path, old, new, hash_bytes(new), home.path(), AUTO, put);
        assert!(matches!(done, Done::Failed(_)));
        // The file's text from before the save is in the history, as a save with a copy would have left it.
        assert_eq!(copies(home.path()), 2);
    }

    #[test]
    fn a_cut_short_auto_save_that_restores_takes_no_copy() {
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        let (old, new) = (b"the old text".as_slice(), b"a new text that is longer".as_slice());
        let made = save_checked(&path, &Expect::NoFile, old, home.path(), Copy::Always);
        assert!(matches!(made, Done::Saved(_)));
        let at = now_ms() - 1_000;
        History::new(home.path()).take(&path, b"older", "h", at).unwrap();
        let calls = Cell::new(0);
        let put = |file: &mut File, bytes: &[u8]| {
            calls.set(calls.get() + 1);
            if calls.get() > 1 {
                return write_whole(file, bytes);
            }
            file.write_all(&bytes[..bytes.len() / 2])?;
            Err(io::Error::other("the disk is full"))
        };
        let done = replace_with(&path, old, new, hash_bytes(new), home.path(), AUTO, put);
        assert!(matches!(done, Done::Failed(_)));
        assert_eq!(std::fs::read(&path).unwrap(), old);
        assert_eq!(copies(home.path()), 1);
    }

    /// A save of `body` over the file's current bytes, as a tab that loaded those bytes would send it.
    fn save_over(path: &Path, home: &Path, body: &[u8], copy: Copy) -> Done {
        let on_disk = std::fs::read(path).unwrap();
        save_checked(path, &Expect::Hash(hash_bytes(&on_disk)), body, home, copy)
    }

    /// A fresh home and folder, with the file made directly (not by a save) and holding "old".
    fn file_made_directly() -> (tempfile::TempDir, tempfile::TempDir, PathBuf) {
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "old").unwrap();
        (home, dir, path)
    }

    #[test]
    fn an_auto_save_over_another_programs_write_takes_a_copy_within_5_minutes() {
        let (home, _dir, path) = file_made_directly();
        assert!(snapshot_of(save_over(&path, home.path(), b"mine", Copy::Always)).is_some());
        assert_eq!(copies(home.path()), 1);
        // Another program writes the file; the next auto save replaces bytes StackADE never wrote.
        std::fs::write(&path, "theirs").unwrap();
        assert!(snapshot_of(save_over(&path, home.path(), b"mine again", AUTO)).is_some());
        assert_eq!(copies(home.path()), 2);
    }

    #[test]
    fn a_save_that_writes_nothing_leaves_another_programs_bytes_theirs() {
        // PR review of 6t: a save whose text the disk already holds writes nothing, so the next auto
        // save still replaces bytes StackADE never wrote.
        let (home, _dir, path) = file_made_directly();
        assert!(snapshot_of(save_over(&path, home.path(), b"mine", Copy::Always)).is_some());
        std::fs::write(&path, "theirs").unwrap();
        // The tab reloaded "theirs"; saving that same text writes nothing and takes no copy.
        assert_eq!(snapshot_of(save_over(&path, home.path(), b"theirs", AUTO)), None);
        assert_eq!(copies(home.path()), 1);
        assert!(snapshot_of(save_over(&path, home.path(), b"mine again", AUTO)).is_some());
        assert_eq!(copies(home.path()), 2);
    }

    #[test]
    fn an_auto_save_over_its_own_last_write_keeps_the_5_minute_rule() {
        let (home, _dir, path) = file_made_directly();
        assert!(snapshot_of(save_over(&path, home.path(), b"one", Copy::Always)).is_some());
        assert_eq!(snapshot_of(save_over(&path, home.path(), b"two", AUTO)), None);
        assert_eq!(snapshot_of(save_over(&path, home.path(), b"three", AUTO)), None);
        assert_eq!(std::fs::read(&path).unwrap(), b"three");
        assert_eq!(copies(home.path()), 1);
    }

    #[test]
    fn the_first_auto_save_of_a_file_stackade_never_wrote_takes_a_copy() {
        let (home, _dir, path) = file_made_directly();
        let at = now_ms() - 60_000;
        History::new(home.path()).take(&path, b"older", "h", at).unwrap();
        assert!(snapshot_of(save_over(&path, home.path(), b"new", AUTO)).is_some());
        assert_eq!(copies(home.path()), 2);
    }

    #[test]
    fn two_tabs_auto_saving_one_file_keep_the_5_minute_rule() {
        let (home, _dir, path) = file_made_directly();
        // Tab A saves by hand.
        assert!(snapshot_of(save_over(&path, home.path(), b"from tab A", Copy::Always)).is_some());
        // Tab B loaded A's bytes and auto saves over them: StackADE's own last write, so no extra copy.
        let done = save_checked(
            &path,
            &Expect::Hash(hash_bytes(b"from tab A")),
            b"from tab B",
            home.path(),
            AUTO,
        );
        assert_eq!(snapshot_of(done), None);
        assert_eq!(copies(home.path()), 1);
    }

    #[test]
    fn a_file_stackade_made_counts_as_its_own_write() {
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        let made = save_checked(&path, &Expect::NoFile, b"made", home.path(), Copy::Always);
        assert!(matches!(made, Done::Saved(_)));
        let at = now_ms() - 60_000;
        History::new(home.path()).take(&path, b"older", "h", at).unwrap();
        assert_eq!(snapshot_of(save_over(&path, home.path(), b"next", AUTO)), None);
        assert_eq!(copies(home.path()), 1);
    }

    #[test]
    fn the_written_key_ignores_trailing_separators_and_on_windows_case() {
        assert_eq!(written_key("/tmp/a/b.txt"), written_key("/tmp/a/b.txt/"));
        assert_eq!(written_key("/tmp/a/b.txt"), written_key("/tmp/a/b.txt\\"));
        assert_eq!(
            written_key("/tmp/A/b.txt") == written_key("/tmp/a/B.txt"),
            cfg!(windows)
        );
    }

    #[test]
    fn the_auto_flag_reads_1_and_true_and_nothing_else_is_auto() {
        let query = |q: &str| {
            Query::<SaveQuery>::try_from_uri(&format!("/v1/files/content?path=a&{q}").parse().unwrap())
                .unwrap()
                .0
        };
        assert_eq!(query("auto=1").auto, Some(true));
        assert_eq!(query("auto=true").auto, Some(true));
        assert_eq!(query("auto=0").auto, Some(false));
        assert_eq!(query("auto=false").auto, Some(false));
        assert_eq!(query("expect=none").auto, None);
        // Anything else is not a request for fewer copies.
        assert_eq!(query("auto=yes").auto, Some(false));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_another_program_holds_is_not_copied() {
        use std::os::windows::fs::OpenOptionsExt;
        let (home, dir) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("a.txt");
        std::fs::write(&path, "old").unwrap();
        // Another program reads the file and lets others read it, not write it (FILE_SHARE_READ).
        let _held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        for _ in 0..3 {
            let done = save_checked(
                &path,
                &Expect::Hash(hash_bytes(b"old")),
                b"new",
                home.path(),
                Copy::Always,
            );
            assert!(matches!(done, Done::ReadOnly));
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"old");
        assert_eq!(copies(home.path()), 0);
    }
}
