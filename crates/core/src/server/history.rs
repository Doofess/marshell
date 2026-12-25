//! The History view's routes: the list, full-text search, one conversation, its marks, export, Resume and Fork.
//! Claude Code and Codex conversations are kept; any other agent is a 404. An agent and a session id
//! from the URL are checked before anything touches the index or a file. Every call into the history and every
//! file read runs on a blocking thread.

use super::AppState;
use super::sessions::{Ask, NO_CONVERSATION, ResumeRequest, cannot_resume, resolve, start_session};
use super::terminal_colours::Colours;
use crate::history::cast::{self, FrameStart, FramesError};
use crate::history::export::{AsciicastError, ExportFormat, export_text, to_asciicast};
use crate::history::marks::normalize_name;
use crate::history::recorder::{BookmarkRefusal, BookmarkTurnRefusal, DeleteRefusal, History};
use crate::history::{SessionMeta, archive, parse_for, recordings, sidecar_allowed_in, valid_session_id};
use crate::paths;
use crate::profiles::detect::ResumeTarget;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use marshell_protocol::api::CreateSessionResponse;
use marshell_protocol::history::{
    Bookmarked, Conversation, HistoryEntry, HistoryPatch, HistoryQuery, RecordingFrames, RecordingPart,
    RetentionLimits, RetentionPreview, SearchHit,
};
use serde::Deserialize;
use std::sync::Arc;

/// The agents whose conversations the History view opens.
const AGENTS: [&str; 2] = ["claude", "codex"];

/// Resume's refusal when a live tab already holds the conversation.
pub(super) const RUNNING_IN_A_TAB: &str = "This conversation is already running in a terminal. Use Go to terminal.";

/// Fork starts from a Claude Code conversation only.
const FORK_CLAUDE_ONLY: &str = "Fork works only for Claude Code conversations.";

const NO_COPY: &str = "Marshell has no copy of this conversation yet.";

/// A status and the message the route replies with.
type Fail = (StatusCode, String);

fn no_such() -> Fail {
    (StatusCode::NOT_FOUND, "No such conversation.".into())
}

fn off() -> Fail {
    (StatusCode::SERVICE_UNAVAILABLE, "History is off for this run.".into())
}

fn failed(err: impl std::fmt::Display) -> Fail {
    (StatusCode::INTERNAL_SERVER_ERROR, format!("{err:#}"))
}

/// The agent and id a URL names, checked before any lookup: only Claude's, and an id safe for a file name
/// and a command line.
fn check(agent: &str, session_id: &str) -> Result<(), Fail> {
    if AGENTS.contains(&agent) && valid_session_id(session_id) {
        Ok(())
    } else {
        Err(no_such())
    }
}

/// Runs `work` on a blocking thread.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(work).await.map_err(failed)?
}

/// 503 when history is off for this run.
fn require_on(history: &History) -> Result<(), Fail> {
    if history.is_on() { Ok(()) } else { Err(off()) }
}

/// The copy of conversations run outside Marshell: the switch and the progress. Reads atomics only.
pub async fn import_status(State(st): State<AppState>) -> Json<marshell_protocol::history::ImportStatus> {
    Json(st.import_status())
}

/// What a cleanup with these limits would remove now. 400 for a limit that isn't one of the choices; 503 when
/// history is off for this run, as there is no storage thread then.
pub async fn storage_preview(
    State(st): State<AppState>,
    Json(limits): Json<RetentionLimits>,
) -> Result<Json<RetentionPreview>, Fail> {
    crate::settings::check_limits(limits.limit_gb, limits.limit_days).map_err(|msg| (StatusCode::BAD_REQUEST, msg))?;
    let storage = st.storage().ok_or_else(off)?;
    let preview = blocking(move || Ok(storage.preview(&limits))).await?;
    Ok(Json(preview))
}

/// What Marshell keeps on disk, with the saved limits, the last cleanup and the backup. 503 when history is
/// off for this run, as there is no storage thread then.
pub async fn storage_report(
    State(st): State<AppState>,
) -> Result<Json<marshell_protocol::history::StorageReport>, Fail> {
    let storage = st.storage().ok_or_else(off)?;
    let settings = st.settings_snapshot();
    let limits = RetentionLimits {
        limit_gb: settings.history_limit_gb,
        limit_days: settings.history_limit_days,
    };
    let backup_dir = settings.history_backup_dir;
    let mut report = blocking(move || Ok(storage.usage(limits))).await?;
    // The folder is the saved one, so a change shows at once. The thread's last copy and error count only when
    // they were for that same folder.
    let same = report.backup.dir == backup_dir;
    report.backup = marshell_protocol::history::BackupStatus {
        dir: backup_dir,
        last_copy_ms: report.backup.last_copy_ms.filter(|_| same),
        error: report.backup.error.filter(|_| same),
    };
    Ok(Json(report))
}

pub async fn list(
    State(st): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<Vec<HistoryEntry>>, Fail> {
    let history = st.history();
    let entries = blocking(move || {
        require_on(&history)?;
        history.list(&query).map_err(failed)
    })
    .await?;
    Ok(Json(entries))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    #[serde(default)]
    q: String,
    #[serde(default)]
    archived: bool,
    #[serde(default)]
    headless: bool,
}

/// An empty or missing query finds nothing.
pub async fn search(
    State(st): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<Vec<SearchHit>>, Fail> {
    let history = st.history();
    let hits = blocking(move || {
        require_on(&history)?;
        if query.q.trim().is_empty() {
            return Ok(Vec::new());
        }
        history.search(&query.q, query.archived, query.headless).map_err(failed)
    })
    .await?;
    Ok(Json(hits))
}

/// The conversation from Marshell's archive copy. A copy that can't be read in full (too big, or damaged)
/// answers with the session's row from the index: its title and folder, marked limited, with no turns.
pub async fn conversation(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
) -> Result<Json<Conversation>, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    let home = st.home().to_path_buf();
    let conversation = blocking(move || load_conversation(&history, &home, &agent, &session_id)).await?;
    Ok(Json(conversation))
}

/// The conversation from Marshell's copy, for the view and for export. Blocking.
fn load_conversation(
    history: &History,
    home: &std::path::Path,
    agent: &str,
    session_id: &str,
) -> Result<Conversation, Fail> {
    require_on(history)?;
    let entry = history.entry(agent, session_id).map_err(failed)?.ok_or_else(no_such)?;
    let marks = history.marks(agent, session_id);
    match archive::read_archive(home, agent, session_id) {
        Ok(Some(text)) => {
            let mut conversation = parse_for(agent, &text, session_id).ok_or_else(no_such)?;
            if let Some(name) = &marks.name {
                conversation.title = name.clone();
            }
            conversation.tab_id = entry.tab_id;
            conversation.marks = marks;
            conversation.own_agent = entry.own_agent;
            Ok(conversation)
        }
        Ok(None) => Err((StatusCode::NOT_FOUND, NO_COPY.into())),
        Err(err) => {
            tracing::warn!("could not read archived transcript {session_id}: {err:#}");
            Ok(Conversation {
                agent: entry.agent,
                session_id: entry.session_id,
                tab_id: entry.tab_id,
                title: entry.title,
                cwd: entry.cwd,
                branch: entry.branch,
                model: entry.model,
                version: entry.version,
                limited: true,
                turns: Vec::new(),
                marks,
                own_agent: entry.own_agent,
            })
        }
    }
}

#[derive(Deserialize)]
pub struct ExportQuery {
    #[serde(default = "markdown")]
    format: ExportFormat,
    #[serde(default = "yes")]
    redact: bool,
}

fn markdown() -> ExportFormat {
    ExportFormat::Markdown
}

fn yes() -> bool {
    true
}

/// The conversation as markdown (the default), JSON or an asciicast of its recording, with secrets and personal
/// paths hidden unless `redact=false`. The text is built here; the Save dialog is the shell's.
pub async fn export(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
    Query(query): Query<ExportQuery>,
) -> Result<Response, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    let home = st.home().to_path_buf();
    let (format, redact) = (query.format, query.redact);
    let text = blocking(move || match format {
        ExportFormat::Asciicast => asciicast(&history, &home, &agent, &session_id, redact),
        _ => {
            let conversation = load_conversation(&history, &home, &agent, &session_id)?;
            Ok(export_text(conversation, format, redact))
        }
    })
    .await?;
    let kind = match format {
        ExportFormat::Markdown => "text/markdown; charset=utf-8",
        ExportFormat::Json => "application/json",
        ExportFormat::Asciicast => "application/x-asciicast",
    };
    Ok(([(header::CONTENT_TYPE, kind)], text).into_response())
}

const NO_RECORDING: &str = "Marshell has no recording of this conversation.";
const RECORDING_TOO_LARGE: &str = "This recording is over 64 MiB, too large to export.";

/// The conversation's recording as an asciicast, titled with its name or its title. Blocking.
fn asciicast(
    history: &History,
    home: &std::path::Path,
    agent: &str,
    session_id: &str,
    redact: bool,
) -> Result<String, Fail> {
    let parts = recording_parts(history, home, agent, session_id)?;
    if parts.is_empty() {
        return Err((StatusCode::NOT_FOUND, NO_RECORDING.into()));
    }
    let entry = history.entry(agent, session_id).map_err(failed)?.ok_or_else(no_such)?;
    let title = history.marks(agent, session_id).name.unwrap_or(entry.title);
    let redactor = redact.then(crate::diagnostics::redact::global);
    to_asciicast(home, &parts, &title, redactor).map_err(|err| match err {
        AsciicastError::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, RECORDING_TOO_LARGE.into()),
        AsciicastError::Failed(err) => failed(err),
    })
}

const NO_PART: &str = "No such part of the recording.";

/// The most event data one frames answer carries.
const FRAMES_BUDGET: usize = 1 << 20;

/// The parts of the conversation's recording, from its sidecar. The span starts at the first prompt whose time
/// is known (the index has the turn times, so the transcript isn't parsed again) and ends at the sidecar's last
/// update. Blocking.
fn recording_parts(
    history: &History,
    home: &std::path::Path,
    agent: &str,
    session_id: &str,
) -> Result<Vec<RecordingPart>, Fail> {
    require_on(history)?;
    let meta = archive::read_meta(home, agent, session_id)
        .map_err(failed)?
        .ok_or_else(no_such)?;
    let from = history
        .first_prompt_ms(agent, session_id)
        .map_err(failed)?
        .unwrap_or(meta.started_ms);
    Ok(recordings::parts(home, &meta, (from, meta.updated_ms), history.casts()))
}

/// The recording files that cover the conversation, in time order; empty when it has none.
pub async fn recordings(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
) -> Result<Json<Vec<RecordingPart>>, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    let home = st.home().to_path_buf();
    let parts = blocking(move || recording_parts(&history, &home, &agent, &session_id)).await?;
    Ok(Json(parts))
}

#[derive(Deserialize)]
pub struct FramesQuery {
    from_ms: Option<u64>,
    to_ms: Option<u64>,
    offset: Option<u64>,
}

/// A stretch of one part's events. `offset` (from an earlier answer's `next_offset`) continues where it stopped;
/// otherwise `from_ms` (default: the part's start) seeks, and the answer carries the screen at that moment.
/// `to_ms` is exclusive and defaults to the end of the part.
pub async fn recording_frames(
    State(st): State<AppState>,
    Path((agent, session_id, part)): Path<(String, String, u32)>,
    Query(query): Query<FramesQuery>,
) -> Result<Json<RecordingFrames>, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    let home = st.home().to_path_buf();
    let frames = blocking(move || {
        let parts = recording_parts(&history, &home, &agent, &session_id)?;
        let part = parts
            .into_iter()
            .find(|p| p.index == part)
            .ok_or((StatusCode::NOT_FOUND, NO_PART.into()))?;
        let start = match query.offset {
            Some(offset) => FrameStart::Offset(offset),
            None => FrameStart::At(query.from_ms.unwrap_or(part.started_ms)),
        };
        // The part's last event is at `ended_ms`, and `to_ms` is exclusive.
        let to_ms = query.to_ms.unwrap_or(part.ended_ms + 1);
        let path =
            cast::resolve(&paths::recordings_dir(&home), &part.file).ok_or((StatusCode::NOT_FOUND, NO_PART.into()))?;
        cast::frames(&path, part.started_ms, start, to_ms, FRAMES_BUDGET).map_err(|err| match err {
            FramesError::NotABoundary => (StatusCode::BAD_REQUEST, err.to_string()),
            FramesError::Failed(err) => failed(err),
        })
    })
    .await?;
    Ok(Json(RecordingFrames {
        cols: frames.cols,
        rows: frames.rows,
        screen: frames.screen,
        events: frames.events,
        next_offset: frames.next_offset,
    }))
}

pub async fn patch(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
    Json(patch): Json<HistoryPatch>,
) -> Result<Json<HistoryEntry>, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    let entry = blocking(move || {
        session_meta(&history, &agent, &session_id)?;
        // History also synchronizes a running tab's name while holding the marks lock.
        history.patch(&agent, &session_id, &patch).map_err(patch_failed)?;
        history.entry(&agent, &session_id).map_err(failed)?.ok_or_else(no_such)
    })
    .await?;
    Ok(Json(entry))
}

pub(super) fn patch_failed(message: &'static str) -> Fail {
    match message {
        "No such conversation." => no_such(),
        "History is off for this run." => off(),
        "A conversation can have up to 20 tags."
        | "A tag can be up to 40 characters."
        | "A tag can't contain a comma." => (StatusCode::BAD_REQUEST, message.into()),
        _ => failed(message),
    }
}

pub async fn bookmarks(
    State(st): State<AppState>,
    Query(query): Query<HistoryQuery>,
) -> Result<Json<Vec<SearchHit>>, Fail> {
    let history = st.history();
    let hits = blocking(move || {
        require_on(&history)?;
        history.bookmarks(&query).map_err(failed)
    })
    .await?;
    Ok(Json(hits))
}

pub async fn bookmark_turn(
    State(st): State<AppState>,
    Path((agent, session_id, turn)): Path<(String, String, u32)>,
) -> Result<StatusCode, Fail> {
    set_bookmark(st, agent, session_id, turn, true).await
}

pub async fn unbookmark_turn(
    State(st): State<AppState>,
    Path((agent, session_id, turn)): Path<(String, String, u32)>,
) -> Result<StatusCode, Fail> {
    set_bookmark(st, agent, session_id, turn, false).await
}

async fn set_bookmark(
    st: AppState,
    agent: String,
    session_id: String,
    turn: u32,
    on: bool,
) -> Result<StatusCode, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    blocking(move || {
        session_meta(&history, &agent, &session_id)?;
        history
            .bookmark_turn(&agent, &session_id, turn, on)
            .map_err(|err| match err {
                BookmarkTurnRefusal::Failed(err) => failed(err),
                err => (StatusCode::CONFLICT, err.to_string()),
            })
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn bookmark_now(State(st): State<AppState>, Path(tab): Path<String>) -> Result<Json<Bookmarked>, Fail> {
    let history = st.history();
    let at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let bookmarked = blocking(move || {
        require_on(&history)?;
        history.bookmark_now(&tab, at_ms).map_err(|err| match err {
            BookmarkRefusal::Failed(err) => failed(err),
            err => (StatusCode::CONFLICT, err.to_string()),
        })
    })
    .await?;
    Ok(Json(bookmarked))
}

pub async fn delete_copy(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
) -> Result<StatusCode, Fail> {
    check(&agent, &session_id)?;
    let history = st.history();
    blocking(move || {
        session_meta(&history, &agent, &session_id)?;
        history.delete_copy(&agent, &session_id).map_err(|err| match err {
            DeleteRefusal::Failed(err) => failed(err),
            err => (StatusCode::CONFLICT, err.to_string()),
        })
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The session's sidecar data, once the id is known to be Claude's and valid.
fn session_meta(history: &Arc<History>, agent: &str, session_id: &str) -> Result<SessionMeta, Fail> {
    require_on(history)?;
    history.get(agent, session_id).map_err(failed)?.ok_or_else(no_such)
}

/// Starts Claude in a new tab with `--resume <id>`, in the folder the conversation ran in, under the name the
/// person gave the conversation. If Claude's transcript file is gone, the answer is the refusal the tab Resume
/// gives.
pub async fn resume(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
    Json(req): Json<ResumeRequest>,
) -> Response {
    answer(open_in_new_tab(st, agent, session_id, req, false).await)
}

/// Like Resume, but Claude starts a new conversation from this one (`--fork-session`), so it is allowed while the
/// conversation runs in a tab. The tab is named `{name} (fork)` when the conversation has a name.
pub async fn fork(
    State(st): State<AppState>,
    Path((agent, session_id)): Path<(String, String)>,
    Json(req): Json<ResumeRequest>,
) -> Response {
    answer(open_in_new_tab(st, agent, session_id, req, true).await)
}

fn answer(result: Result<CreateSessionResponse, Box<Response>>) -> Response {
    match result {
        Ok(created) => Json(created).into_response(),
        Err(response) => *response,
    }
}

/// Why a conversation can't be resumed when its source file is gone.
pub(super) fn gone(agent: &str) -> String {
    match agent {
        "codex" => "Codex no longer has this conversation, so it can't be resumed.".into(),
        _ => NO_CONVERSATION.into(),
    }
}

/// A failed answer, boxed so the `Result` stays small.
fn boxed(err: impl IntoResponse) -> Box<Response> {
    Box::new(err.into_response())
}

/// What the lookup before a Resume or Fork found.
pub(super) enum Found {
    /// The conversation, and the name the person gave it, if any.
    Usable(Box<SessionMeta>, Option<String>),
    /// Claude's transcript file is gone.
    Gone,
    RunningInATab,
    /// Marshell won't open the transcript, and the sentence says why: a link on its way the file guard refuses, a file
    /// on a network location, or a WSL distro that didn't answer a click in time (the owner's rulings 1 and 43 on
    /// #437, #440). The tab's Resume refuses with the same sentences. Or the caller's own reason (`look_up`'s `refuse`).
    Refused(String),
}

/// The tab's name for a fork: `{name} (fork)`, with the name cut so the suffix survives the name limit.
fn fork_name(name: &str) -> Option<String> {
    const SUFFIX: &str = " (fork)";
    let room = 120 - SUFFIX.len();
    normalize_name(&format!("{}{SUFFIX}", name.chars().take(room).collect::<String>()))
}

/// Finds the conversation a Resume, a Fork, a copied command or an outside terminal starts from: its sidecar, the
/// preset it ran with and the name its tab opens under. `refuse_running` answers `RunningInATab` when it still runs in
/// a tab, as far as Marshell can tell (`Registry::runs_conversation`). `Gone` is a transcript that fails the id and
/// path check or is no longer a file, and `Refused` one Marshell won't open, with why.
/// `ask` says whether a WSL distro may be asked about the transcript's path,
/// as for the tab's Resume (`sessions::follow_transcript`): a click asks it, and what only shows a command asks only a
/// running one and otherwise takes the conversation as there, so it shows the by-id command the click will check.
/// `refuse` says why nothing starts from it whatever its transcript is, and is asked before that is looked for: the look
/// can start the distro it is in (#551).
pub(super) async fn look_up(
    st: &AppState,
    agent: &str,
    session_id: &str,
    refuse_running: bool,
    ask: Ask,
    refuse: impl FnOnce(&SessionMeta) -> Option<String> + Send + 'static,
) -> Result<Found, Fail> {
    use crate::history::follow::Unfollowed;
    check(agent, session_id)?;
    let history = st.history();
    let asker = st.clone();
    let (id, agent) = (session_id.to_string(), agent.to_string());
    let home = st.home().to_path_buf();
    blocking(move || {
        let mut meta = session_meta(&history, &agent, &id)?;
        // The index does not keep the preset or the WSL distro; the sidecar does.
        let stored = crate::history::archive::read_meta(&home, &agent, &id).ok().flatten();
        meta.preset = stored.as_ref().and_then(|stored| stored.preset.clone());
        meta.distro = stored.and_then(|stored| stored.distro);
        // The answer the window shows "Go to terminal" by (`SessionsSnapshot::conversations`), not `SessionInfo::running`:
        // a tab whose harness left its shell runs on without the conversation (#647).
        if refuse_running && asker.registry().runs_conversation(&meta.agent, &meta.session_id) {
            return Ok(Found::RunningInATab);
        }
        // The row lives in the Marshell home: its path is checked again before a file call.
        if !sidecar_allowed_in(&agent, &meta.transcript_path, &meta.session_id, meta.distro.as_deref()) {
            return Ok(Found::Gone);
        }
        if let Some(reason) = refuse(&meta) {
            return Ok(Found::Refused(reason));
        }
        // The path came from a hook (ADR 0008): a link on its way that the file guard refuses is refused before
        // `is_file` would follow it, with the tab's Resume's sentence, and a Linux link in a WSL distro is followed by
        // asking the distro as the tab's Resume does.
        let usable = match super::sessions::follow_transcript(&asker, ask, std::path::Path::new(&meta.transcript_path))
        {
            Ok(transcript) => transcript.is_file(),
            Err(Unfollowed::Refused(why)) => {
                return Ok(Found::Refused(super::sessions::linked_conversation(&why).into()));
            }
            Err(Unfollowed::OnNetwork) => return Ok(Found::Refused(super::sessions::ON_NETWORK.into())),
            Err(Unfollowed::Late { distro }) if ask == Ask::Distro => {
                return Ok(Found::Refused(super::sessions::distro_late(&distro)));
            }
            // What only shows the command, while the distro is stopped or slow: the by-id command, which the click
            // checks again.
            Err(Unfollowed::Unasked { .. } | Unfollowed::Late { .. }) => true,
            // The share of a distro WSL doesn't list: never read, so its file counts as gone.
            Err(Unfollowed::Unserved) => false,
        };
        if !usable {
            return Ok(Found::Gone);
        }
        let name = history.marks(&agent, &meta.session_id).name;
        Ok(Found::Usable(Box::new(meta), name))
    })
    .await
}

/// Why a conversation can't start again in `folder`, the folder its hooks reported, in a tab of the profile
/// `profile_id` (None: the default one). None when it may: the folder is empty (the tab starts in the default folder)
/// or one the core opens. The sentence names `action`, the button the person pressed ("Resume", "Fork", "Open in
/// system terminal").
///
/// A reported folder is untrusted (ADR 0008), so it goes through the check every reader of a tab's reported folder
/// uses (`place::place_of`) before anything touches it: a network share, a look-alike of a WSL one and a relative
/// folder are never opened, and only an installed distro's own share is. A folder that is gone keeps Resume's own
/// sentence. Blocking work (the disk, and WSL's list of distros for a distro's share) runs off the async threads.
pub(super) async fn folder_refusal(
    st: &AppState,
    profile_id: Option<&str>,
    folder: &str,
    action: &str,
) -> Option<String> {
    folder_check(st, profile_id, folder, action)
        .await
        .map(|(_, sentence)| sentence)
}

/// `folder_refusal`, and what it found of the folder, which the typed Resume keeps for the tab's next bar (the owner's
/// rulings 33 and 41 on #410), and `folder_sentence` says again.
pub(super) async fn folder_check(
    st: &AppState,
    profile_id: Option<&str>,
    folder: &str,
    action: &str,
) -> Option<(crate::registry::ClickFound, String)> {
    use super::place::{Place, Why, place_of};
    use crate::registry::ClickFound;
    if folder.is_empty() {
        return None;
    }
    let row = folder_row(profile_id.unwrap_or_default(), folder);
    let asker = st.clone();
    let place = tokio::task::spawn_blocking(move || place_of(&asker, &row))
        .await
        // A check that could not run opens nothing.
        .unwrap_or(Place::Unopenable {
            shown: folder.to_string(),
            why: Why::NotHere,
        });
    match place {
        // The tab starts in `folder` as it was reported, so the place opens only when it is that folder: a Git Bash or
        // Linux spelling that maps to another one is not where the tab would start.
        Place::Open { dir, .. } if dir == std::path::Path::new(folder) => None,
        Place::Open { .. } => {
            let sentence = folder_sentence(&ClickFound::NoForm, folder, action);
            Some((ClickFound::Refused(sentence.clone()), sentence))
        }
        Place::Unopenable {
            why:
                why @ (Why::Gone
                | Why::GoneWithLaunch
                | Why::Network
                | Why::NotHere
                | Why::DistroNotInstalled
                | Why::WslSilent),
            ..
        } => {
            let found = match why {
                Why::Network => ClickFound::Network,
                Why::NotHere => ClickFound::NoForm,
                Why::DistroNotInstalled => ClickFound::NotInstalled,
                Why::WslSilent => ClickFound::WslSilent,
                _ => ClickFound::Gone,
            };
            let sentence = folder_sentence(&found, folder, action);
            Some((found, sentence))
        }
        other => {
            let sentence = other.sentence(action);
            Some((ClickFound::Refused(sentence.clone()), sentence))
        }
    }
}

/// The sentence `folder_check` refuses `folder` with, for `action`, by what it found.
pub(super) fn folder_sentence(found: &crate::registry::ClickFound, folder: &str, action: &str) -> String {
    use super::place::{Place, Why};
    use crate::registry::ClickFound;
    let why = match found {
        ClickFound::Gone | ClickFound::Missing => return super::sessions::folder_gone(folder),
        ClickFound::Refused(sentence) => return sentence.clone(),
        ClickFound::Network => Why::Network,
        ClickFound::NoForm => Why::NotHere,
        ClickFound::NotInstalled => Why::DistroNotInstalled,
        ClickFound::WslSilent => Why::WslSilent,
    };
    Place::Unopenable {
        shown: folder.to_string(),
        why,
    }
    .sentence(action)
}

/// A row for `place_of` that has reported `folder` and has no launch folder to fall back on.
fn folder_row(profile_id: &str, folder: &str) -> marshell_protocol::api::SessionInfo {
    use marshell_protocol::api::{CommandState, SessionInfo, SessionState};
    SessionInfo {
        tab_id: String::new(),
        name: String::new(),
        agent: None,
        harness: None,
        profile_id: profile_id.to_string(),
        cwd: String::new(),
        current_dir: Some(folder.to_string()),
        project: String::new(),
        current_project: None,
        subfolder: String::new(),
        mode: None,
        state: SessionState::Ended,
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
        ssh: None,
    }
}

/// The id of the WSL profile that starts `distro` (its `-d` names it, whatever the case), if there is one.
pub(super) fn wsl_profile_of(st: &AppState, distro: &str) -> Option<String> {
    st.profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| {
            matches!(p.family, marshell_protocol::api::ShellFamily::Wsl)
                && crate::wsl::distro_of_argv(&p.command).is_some_and(|d| d.eq_ignore_ascii_case(distro))
        })
        .map(|p| p.id)
}

/// The profile Resume and Fork start the conversation `meta` in (None: the default one), or why they start none: one that
/// ran in a WSL distro starts in that distro's profile again.
fn starting_profile(st: &AppState, meta: &SessionMeta) -> Result<Option<String>, String> {
    let Some(distro) = meta.distro.as_deref() else {
        return Ok(None);
    };
    let profile = wsl_profile_of(st, distro).ok_or_else(|| format!("No WSL profile for {distro}."))?;
    Ok(Some(profile))
}

/// Why Resume or Fork starts nothing for the conversation `meta`, whatever its transcript and its folder are: its distro has
/// no profile, or its folder is in a distro that profile doesn't start, or on a distro's share by a guess
/// (`outside::in_another_distro`, #552). `so` is how that sentence ends (`outside::NOT_RESUMED`). Nothing on a distro's
/// share is read, so ask before a read, which would start the distro. Blocking: it reads the conversation's record and the
/// registry.
fn starts_nothing(st: &AppState, meta: &SessionMeta, so: &str) -> Option<String> {
    use super::outside::{Whose, folder_of, in_another_distro};
    let profile = match starting_profile(st, meta) {
        Ok(profile) => profile,
        Err(reason) => return Some(reason),
    };
    let (dir, guessed) = folder_of(st, meta);
    in_another_distro(st, profile.as_deref(), &dir, guessed, Whose::Conversation, so)
}

/// `starts_nothing`, off the async workers, as a refused answer.
async fn starts_something(st: &AppState, meta: &SessionMeta, so: &'static str) -> Result<(), Box<Response>> {
    let (st, meta) = (st.clone(), meta.clone());
    let refused = tokio::task::spawn_blocking(move || starts_nothing(&st, &meta, so))
        .await
        // A check that could not run starts nothing.
        .unwrap_or_else(|err| Some(err.to_string()));
    match refused {
        Some(reason) => Err(Box::new(cannot_resume(reason))),
        None => Ok(()),
    }
}

async fn open_in_new_tab(
    st: AppState,
    agent: String,
    session_id: String,
    req: ResumeRequest,
    fork: bool,
) -> Result<CreateSessionResponse, Box<Response>> {
    check(&agent, &session_id).map_err(boxed)?;
    if fork && agent != "claude" {
        return Err(Box::new(cannot_resume(FORK_CLAUDE_ONLY)));
    }
    // Held from before the look-up, which can wait on a distro that is starting, until the new tab holds the
    // conversation: of two Resumes at once, one starts it. Every way out lets it go. A fork takes none: it starts a new
    // conversation, so two of them, or one beside a Resume, never run one twice.
    let _claim = if fork {
        None
    } else {
        let claim = st.claim_conversation(&agent, &session_id);
        Some(claim.ok_or_else(|| Box::new(cannot_resume("It is already starting.")))?)
    };
    let agent_name = agent.clone();
    let so = if fork {
        super::outside::NOT_FORKED
    } else {
        super::outside::NOT_RESUMED
    };
    let asker = st.clone();
    let refuse = move |meta: &SessionMeta| starts_nothing(&asker, meta, so);
    // A click, which starts the conversation's distro anyway once nothing refuses it: it may ask it about the transcript's
    // path.
    let meta = look_up(&st, &agent, &session_id, !fork, Ask::Distro, refuse)
        .await
        .map_err(boxed)?;
    let (meta, tab_name) = match meta {
        Found::Usable(meta, name) => (*meta, name),
        Found::Gone => return Err(Box::new(cannot_resume(gone(&agent_name)))),
        Found::RunningInATab => return Err(Box::new(cannot_resume(RUNNING_IN_A_TAB))),
        Found::Refused(sentence) => return Err(Box::new(cannot_resume(sentence))),
    };
    // A console Marshell opened for it still runs: a Resume would be a second CLI on one conversation. A fork
    // starts a new conversation, so it may go on.
    if !fork
        && super::outside::in_console(
            &st,
            Some(&agent_name),
            &super::sessions::Resume::Session(meta.session_id.clone()),
            "",
        )
    {
        return Err(Box::new(cannot_resume(super::outside::OPEN_IN_TERMINAL)));
    }
    let tab_name = if fork {
        tab_name.as_deref().and_then(fork_name)
    } else {
        tab_name
    };
    // A conversation that ran in a WSL distro starts in that distro's profile again; the folder is then a Windows path
    // (a `\\wsl.localhost\<distro>\...` one, or a drive) that `wsl.exe` maps to the distro's own. Decided before the
    // folder is touched: a UNC folder may wake a stopped distro.
    let profile_id = starting_profile(&st, &meta).map_err(|reason| Box::new(cannot_resume(reason)))?;
    // Again, right before the folder is read: the default distro may have changed while the transcript was looked for (#552).
    starts_something(&st, &meta, so).await?;
    // The same check the tab Resume makes before it starts anything, through the side pane's guard: the folder came
    // from a hook.
    let folder = meta.cwd.clone();
    let action = if fork { "Fork" } else { "Resume" };
    if let Some(reason) = folder_refusal(&st, profile_id.as_deref(), &folder, action).await {
        return Err(Box::new(cannot_resume(reason)));
    }
    let target = if fork {
        ResumeTarget::Fork(&meta.session_id)
    } else {
        // In the conversation's own folder: Codex is told it with `-C` (the owner's ruling 49).
        ResumeTarget::SessionIn(&meta.session_id, &folder)
    };
    // Every check above ran for the harness whose conversation it is. Only now is what starts it chosen: the own agent it
    // ran as, or its harness.
    // Fork says what it does: it starts a new conversation (the lead's wording on `91de7b67`).
    let what = if fork {
        "Fork starts a new conversation from this one"
    } else {
        "Resume opens this conversation"
    };
    let Starting {
        agent: starting, note, ..
    } = starting_agent(&st, profile_id.as_deref(), &agent_name, meta.own_agent.as_ref(), what)
        .await
        .map_err(boxed)?;
    // The conversation's tab, if Marshell still has it: a DeepSeek conversation opens on DeepSeek again. A preset is a way
    // to start Claude Code, so an own agent starts with none.
    let preset = if starting == agent_name {
        meta.preset
            .clone()
            .or_else(|| st.registry().preset_of_tab(&meta.tab_id))
    } else {
        None
    };
    let run = resolve(
        &st,
        profile_id.as_deref(),
        Some(starting.as_str()),
        None,
        Some(target),
        None,
        preset.as_deref(),
    )
    .await
    .map_err(boxed)?;
    // And right before the start, the folder it starts in too: the profile's, for a conversation recorded with none.
    starts_something(&st, &meta, so).await?;
    let start = super::sessions::start_folder(&run, Some(folder.clone()), None);
    let whose = super::outside::Whose::Conversation;
    if let Some(reason) = super::outside::starts_elsewhere(&st, profile_id.as_deref(), &start, false, whose, so).await {
        return Err(Box::new(cannot_resume(reason)));
    }
    // Again too: a tab may have started the conversation since the look-up (its own Resume, or the harness by hand).
    if !fork && st.registry().runs_conversation(&agent_name, &meta.session_id) {
        return Err(Box::new(cannot_resume(RUNNING_IN_A_TAB)));
    }
    let mut created = start_session(
        &st,
        run,
        Some(starting),
        tab_name.clone(),
        Some(folder),
        (req.cols, req.rows),
        Colours::sent(req.terminal_background.as_deref(), None),
        None,
        preset,
        true,
    )
    .await
    .map_err(boxed)?;
    // The new tab holds the conversation before its harness reports it, and where it never does (no hooks): a second
    // Resume would start a second harness on it (#647). A fork's is a new one, whose id only its own report tells.
    if !fork {
        st.registry()
            .conversation_recorded(&created.tab_id, &agent_name, &meta.session_id);
    }
    // The conversation Claude starts in that tab takes the same name.
    if tab_name.is_some() {
        st.history().name_tab(&created.tab_id, tab_name.as_deref());
    }
    created.note = note;
    Ok(created)
}

/// What History's Resume, Fork, "Copy resume command" or "Open in system terminal" of a conversation starts (#526).
pub(super) struct Starting {
    /// The agent it starts: the own agent the conversation ran as, or the conversation's own harness.
    pub(super) agent: String,
    /// The own agent's program word, as found for it (`sessions::find_program`), which the copied line names. None for
    /// the harness, whose word is its own command.
    pub(super) program: Option<String>,
    /// What the person is told when it isn't what the conversation ran as.
    pub(super) note: Option<String>,
}

/// What Resume, Fork, the copied command or the system terminal of a conversation of the supported harness `harness`
/// starts, and what the person is told when it isn't what the conversation ran as (#526, the owner's comment of
/// 2026-12-11 on #440; the copy and the console run the command Resume runs, #410's rulings 23 and 34). A conversation
/// that ran as the own agent `ran_as` starts that own agent, while it still exists and its program, as a tab of the
/// profile `profile_id` would start it, is `harness`'s, whose conversation it can open by its id. One that no longer
/// exists, or whose program is now another, starts `harness`, with a sentence that ends `{what} in {harness's name}.`
/// ("Resume opens this conversation"). An own agent whose program isn't found is refused as its own launch is. The
/// recorded id came from a sidecar in the Marshell home: it is only looked up among the own agents, so one that names a
/// harness is no own agent, and the recorded name is only shown, cut as a tab name is.
pub(super) async fn starting_agent(
    st: &AppState,
    profile_id: Option<&str>,
    harness: &str,
    ran_as: Option<&marshell_protocol::history::OwnAgentRef>,
    what: &str,
) -> Result<Starting, (StatusCode, String)> {
    let falls_back = |note: String| Starting {
        agent: harness.to_string(),
        program: None,
        note: Some(note),
    };
    let Some(own) = ran_as else {
        return Ok(Starting {
            agent: harness.to_string(),
            program: None,
            note: None,
        });
    };
    let harness_name = super::sessions::agent_display_name(harness).unwrap_or(harness);
    let Some(name) = super::sessions::own_agent_name(&st.agents(), &own.id) else {
        let recorded = normalize_name(&own.name).unwrap_or_else(|| "Its own agent".into());
        return Ok(falls_back(format!(
            "{recorded} no longer exists, so {what} in {harness_name}."
        )));
    };
    match super::sessions::own_agent_harness(st, profile_id, &own.id).await? {
        Some((runs, word)) if runs == harness => Ok(Starting {
            agent: own.id.clone(),
            program: Some(word),
            note: None,
        }),
        _ => Ok(falls_back(format!(
            "{name} no longer runs {harness_name}, so {what} in {harness_name}."
        ))),
    }
}
