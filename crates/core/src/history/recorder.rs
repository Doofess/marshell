//! Records Claude Code sessions from its hook events: keeps the sessions index and sidecars up to date,
//! and copies the transcript into the archive on a blocking thread.

use super::index::{Index, Opened};
use super::marks::{self, Marks};
use super::recordings::CastCache;
use super::{RecordingLink, SessionMeta, archive, cast, sidecar_allowed_in, transcript_allowed};
use crate::registry::Registry;
use marshell_protocol::api::SessionState;
use marshell_protocol::history::{Bookmarked, ConversationMarks, HistoryEntry, HistoryPatch, HistoryQuery, SearchHit};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The agent whose hooks feed the history so far.
const AGENT: &str = "claude";

/// How long a transcript settles before it is copied: Claude writes the turn's last lines after the hook fires.
const SETTLE: Duration = Duration::from_millis(1500);

/// A path a CLI in the WSL `distro` reported, as Windows reads it: a Linux absolute path goes through
/// `wsl::to_windows` (None when it won't translate), anything else is kept for the checks that follow to judge.
/// Without a distro the path is kept as it is.
fn as_windows(distro: Option<&str>, path: &str) -> Option<String> {
    match distro {
        Some(distro) if path.starts_with('/') => {
            crate::wsl::to_windows(distro, path).map(|p| p.to_string_lossy().into_owned())
        }
        _ => Some(path.to_string()),
    }
}

/// Claude Code's name for the project folder `dir`: every character but an ASCII letter or digit becomes `-`, so
/// `C:\Users\x` is `C--Users-x` (`docs/research/2026-12-09-resume-folder-450.md`, section 1).
fn claude_project_name(dir: &str) -> String {
    dir.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The folder Claude Code's conversation is filed under (the owner's ruling 48): `cwd`, the folder a hook reported, or
/// the nearest folder above it whose project name is the name of the folder that holds `transcript`. Claude Code's
/// Bash tool may have `cd`'d into a subfolder, and `/cd` refiles the transcript under the folder it moved to. None when
/// no folder on the way matches: Claude Code went outside its project, the name was cut for its length, or
/// `CLAUDE_CODE_PROJECT_DIR_NAME` renamed it. Both paths as the harness wrote them; reads the text only.
fn claude_project_dir(cwd: &str, transcript: &str) -> Option<String> {
    let filed_under = Path::new(transcript).parent()?.file_name()?.to_str()?;
    Path::new(cwd)
        .ancestors()
        .filter_map(|dir| dir.to_str())
        .filter(|dir| !dir.is_empty())
        .find(|dir| claude_project_name(dir) == filed_under)
        .map(str::to_string)
}

/// How much of a file's first line `first_line` reads: a Codex `session_meta` line carries the instructions, which run
/// to tens of KB.
const FIRST_LINE_CAP: u64 = 4 << 20;

/// The first line of the file at `path`, read up to `FIRST_LINE_CAP`. None when it can't be read or has no line.
fn first_line(path: &Path) -> Option<String> {
    use std::io::{BufRead, Read};
    let file = std::fs::File::open(path).ok()?;
    let mut line = String::new();
    std::io::BufReader::new(file.take(FIRST_LINE_CAP))
        .read_line(&mut line)
        .ok()?;
    let line = line.trim_end_matches(['\r', '\n']);
    (!line.is_empty()).then(|| line.to_string())
}

/// The file at `path`, when it holds at most `cap` bytes.
fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= cap).then_some(bytes)
}

#[derive(Debug)]
pub enum BookmarkRefusal {
    NothingYet,
    AnotherAgent,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for BookmarkRefusal {
    fn from(err: anyhow::Error) -> Self {
        Self::Failed(err)
    }
}

impl std::fmt::Display for BookmarkRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NothingYet => f.write_str("Nothing to bookmark yet: the conversation starts with its first prompt."),
            Self::AnotherAgent => f.write_str("Bookmarks work in Claude Code terminals for now."),
            Self::Failed(err) => write!(f, "{err:#}"),
        }
    }
}

#[derive(Debug)]
pub enum BookmarkTurnRefusal {
    /// The index has no time for this turn (0-based), so a bookmark could not be placed on it. Shown 1-based.
    NotIndexed(u32),
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for BookmarkTurnRefusal {
    fn from(err: anyhow::Error) -> Self {
        Self::Failed(err)
    }
}

impl std::fmt::Display for BookmarkTurnRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotIndexed(turn) => write!(
                f,
                "Marshell hasn't indexed turn {} of this conversation yet.",
                u64::from(*turn) + 1
            ),
            Self::Failed(err) => write!(f, "{err:#}"),
        }
    }
}

#[derive(Debug)]
pub enum DeleteRefusal {
    RunningInATab,
    Copying,
    Failed(anyhow::Error),
}

impl From<anyhow::Error> for DeleteRefusal {
    fn from(err: anyhow::Error) -> Self {
        Self::Failed(err)
    }
}

impl std::fmt::Display for DeleteRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RunningInATab => f.write_str(
                "This conversation is running in a terminal. Close the terminal first, then delete Marshell's copy.",
            ),
            Self::Copying => f.write_str("Marshell is saving this conversation right now. Try again in a moment."),
            Self::Failed(err) => write!(f, "{err:#}"),
        }
    }
}

/// What the marks lock guards besides the files it serializes: tab names and in-run prompt knowledge.
#[derive(Default)]
struct TabState {
    /// Tab names, inherited by the tab's next conversation.
    names: HashMap<String, String>,
    /// Sessions that had a `UserPromptSubmit` in this run. After a restart the parsed turns say the same.
    prompted: HashSet<String>,
}

pub struct History {
    home: PathBuf,
    /// None when the index could not be opened: history is off for this run.
    index: Mutex<Option<Index>>,
    /// Serializes marks read-modify-write, delete, and hook name inheritance. Also holds tab names and the
    /// sessions that have been prompted. Always take this before the index or copying lock; never wait on it
    /// while holding either.
    marks: Mutex<TabState>,
    /// Shared with the server so live checks use the current registry, even inside the marks lock.
    registry: Option<Arc<Registry>>,
    /// Sessions being copied right now. `Some` holds the newest request that arrived during the copy,
    /// which runs once more after it.
    copying: Mutex<HashMap<String, Option<SessionMeta>>>,
    /// The wait before each copy; tests shorten it.
    settle: Mutex<Duration>,
    /// Set by `flush`: every settle wait ends at once.
    hurry: AtomicBool,
    /// Summaries of recordings already scanned, for the Recording tab.
    casts: CastCache,
    /// How a transcript path a hook reported is checked and followed through a WSL distro's Linux links (#437). Tests
    /// swap it, so none asks a real distro.
    links: super::follow::Links,
    /// The WSL distros that run now, for the copy a turn's end asks for, listed afresh each time within the deadline it
    /// is given (`follow::running_by`). Never a remembered list (`wsl::running_recent`): background work checks right
    /// before it reads a distro's share or asks it anything (the owner's ruling 4 of 2026-12-11 on #437). Tests swap
    /// it, so none runs `wsl.exe`.
    running_distros: fn(Instant) -> Vec<String>,
}

impl History {
    /// Opens (and checks or rebuilds) the index; logs the outcome. History is off when the index can't open.
    pub fn open(home: &Path) -> History {
        let index = match Index::open(home) {
            Ok((index, opened)) => {
                match opened {
                    Opened::Ok => tracing::info!("history index is ready"),
                    Opened::Created { sessions } => {
                        tracing::info!("history index created from {sessions} sidecar(s)")
                    }
                    Opened::Upgraded { sessions } => {
                        tracing::info!("history index upgraded; {sessions} sidecar(s) re-listed, search fills in")
                    }
                    Opened::Rebuilt { quarantined, sessions } => tracing::warn!(
                        "history index was broken; moved to {} and rebuilt from {sessions} sidecar(s)",
                        quarantined.display()
                    ),
                }
                Some(index)
            }
            Err(err) => {
                tracing::warn!("history is off for this run: {err:#}");
                None
            }
        };
        History {
            home: home.to_path_buf(),
            index: Mutex::new(index),
            marks: Mutex::new(TabState::default()),
            registry: None,
            copying: Mutex::new(HashMap::new()),
            settle: Mutex::new(SETTLE),
            hurry: AtomicBool::new(false),
            casts: CastCache::default(),
            links: super::follow::Links::DEFAULT,
            running_distros: super::follow::running_by,
        }
    }

    /// Tells `registry` which conversations its restored tabs ran, the last one last (#647): the last may move to
    /// another tab, and the one before it is then the tab's latest. Blocking.
    pub(crate) fn with_registry(mut self, registry: Arc<Registry>) -> Self {
        for tab in registry.snapshot().sessions {
            let ran = match self.index.lock().unwrap().as_ref() {
                Some(index) => index.newest_of_tab(&tab.tab_id, crate::registry::CONVERSATIONS_KEPT),
                None => break,
            };
            match ran {
                Ok(ran) => {
                    for (agent, id) in ran {
                        registry.conversation_recorded(&tab.tab_id, &agent, &id);
                    }
                }
                Err(err) => tracing::warn!("reading a tab's conversations failed: {err:#}"),
            }
        }
        self.registry = Some(registry);
        self
    }

    /// Swaps how a transcript path is walked and how a distro is asked about a Linux link on it.
    #[cfg(test)]
    pub(crate) fn with_links(mut self, links: super::follow::Links) -> Self {
        self.links = links;
        self
    }

    /// Swaps how the copy a turn's end asks for lists the running distros.
    #[cfg(test)]
    pub(crate) fn with_running_distros(mut self, running: fn(Instant) -> Vec<String>) -> Self {
        self.running_distros = running;
        self
    }

    /// Sets the wait before each copy (tests only need it short).
    pub fn set_settle(&self, settle: Duration) {
        *self.settle.lock().unwrap() = settle;
    }

    /// Validates the body, updates the index and sidecar when it is a session start, stop or end or a session not
    /// yet seen in this tab, and says whether a copy should follow. `recording` is the file name of the tab's
    /// recording; the sidecar lists it once, also when the event would not otherwise write the sidecar (a restart
    /// in the same tab starts a new file). A Codex session is linked by the first event
    /// that names it, whatever the event (a quit with no prompt sends only `SessionEnd`). The events that ask for a
    /// copy, a turn's end or the session's, are those `copy_event` lists for the agent; the answer is Some(meta) for
    /// them and None for every other event. An Antigravity conversation is linked the same way, for Resume only
    /// (`copy_event` says no for it): its folder is the tab's and its `lastUserInput` is never read. `distro` is the WSL distro the tab's shell runs in: the Linux paths its
    /// agent reports (`transcript_path`, `cwd`) are read as Windows paths under that distro's share before anything
    /// checks, stores or copies them, and a path that won't translate records nothing. Any other agent, a recognised
    /// harness among them, records nothing. Blocking: call inside spawn_blocking.
    pub fn note_event(
        &self,
        agent: &str,
        tab_id: &str,
        recording: Option<&str>,
        body: &Value,
        at_ms: u64,
        distro: Option<&str>,
    ) -> Option<SessionMeta> {
        self.note_event_as(agent, tab_id, recording, body, at_ms, distro, None)
    }

    /// `note_event`, for an event of a tab Marshell launched as the own agent `own`, whose program's hooks are `agent`'s
    /// and which ran in front when the event came (the hook route decides that from the registry, never from the body).
    /// The conversation records it; None keeps what was recorded before.
    #[allow(clippy::too_many_arguments)]
    pub fn note_event_as(
        &self,
        agent: &str,
        tab_id: &str,
        recording: Option<&str>,
        body: &Value,
        at_ms: u64,
        distro: Option<&str>,
        own: Option<&marshell_protocol::history::OwnAgentRef>,
    ) -> Option<SessionMeta> {
        // Codex's and Antigravity's sessions are linked by the first event that names them, whatever it is.
        let (by_first_event, antigravity) = match agent {
            "claude" => (false, false),
            "codex" => (true, false),
            "antigravity" => (true, true),
            _ => return None,
        };
        let recording = recording
            .filter(|name| cast::valid_recording_name(name))
            .map(str::to_string);
        let text = |key: &str| body.get(key).and_then(Value::as_str);
        // Only the fields below are read from an agy body: its `lastUserInput` is the person's own text.
        let (event, session_id, transcript_path, cwd) = if antigravity {
            // agy's body has no event name; the bridge adds it from `--event`. agy's `workspacePaths` is always empty, so
            // the folder is the tab's: its current directory as this hook comes, else where it started (the owner's
            // ruling 50). A tab the registry doesn't know has no folder, so no link.
            let registry = self.registry.as_ref()?;
            let current = registry
                .current_dir(tab_id)
                .filter(|dir| distro.is_some() || !dir.starts_with('/'));
            let cwd = current.or_else(|| registry.cwd_of_tab(tab_id))?;
            (
                text("hook_event_name")?,
                text("conversationId")?,
                text("transcriptPath")?,
                cwd,
            )
        } else {
            (
                text("hook_event_name")?,
                text("session_id")?,
                text("transcript_path")?,
                text("cwd")?.to_string(),
            )
        };
        // The conversation's own folder, where its Resume starts (the owner's ruling 48), when the harness's own files
        // say it; None keeps the folder recorded before (ruling 51). Claude Code's is read from the paths as the harness
        // wrote them, before they are made Windows paths: a WSL Claude Code names its project after the Linux path.
        // A `SessionStart` that resumes may name a transcript that doesn't exist, under the folder it was started in,
        // so neither its path nor its folder is taken (ruling 48).
        let resumed_start = !by_first_event && event == "SessionStart" && text("source") == Some("resume");
        let own_folder = match agent {
            "claude" if !resumed_start => claude_project_dir(&cwd, transcript_path),
            _ => None,
        };
        let (transcript_path, cwd) = (as_windows(distro, transcript_path)?, as_windows(distro, &cwd)?);
        let allowed = if by_first_event {
            sidecar_allowed_in(agent, &transcript_path, session_id, distro)
        } else {
            transcript_allowed(&transcript_path, session_id, distro)
        };
        if !allowed {
            return None;
        }
        let own_folder = match agent {
            "claude" => own_folder.and_then(|dir| as_windows(distro, &dir)),
            // A distro's share is never read on a hook's way, where asking WSL could hold the hook for seconds or start
            // a distro (#437): a WSL Codex's or agy's folder stays the hook's, or the one recorded before.
            _ if distro.is_some() => None,
            // Read before the locks are taken: the rollout's first line, or agy's cache, on the disk or a distro's share.
            "codex" => self.rollout_folder(&transcript_path, session_id, distro),
            _ => self.antigravity_folder(&transcript_path, session_id, distro),
        };
        let mut state = self.marks.lock().unwrap();
        if event == "UserPromptSubmit" && !by_first_event {
            state.prompted.insert(session_id.to_string());
        }
        let guard = self.index.lock().unwrap();
        let index = guard.as_ref()?;

        let row = match index.get(agent, session_id) {
            Ok(row) => row,
            Err(err) => {
                tracing::warn!("history index read failed: {err:#}");
                return None;
            }
        };
        // The folder and the transcript recorded before, by any tab: what stays when this event can't say better.
        let recorded = row.as_ref().map(|row| (row.cwd.clone(), row.transcript_path.clone()));
        let stored_cwd = row.as_ref().map(|row| row.cwd.clone());
        let (cwd, transcript_path) = match (own_folder, recorded) {
            (_, Some((cwd, transcript))) if resumed_start => (cwd, transcript),
            (Some(own), _) => (own, transcript_path),
            (None, Some((cwd, _))) if !cwd.is_empty() => (cwd, transcript_path),
            (None, _) => (cwd, transcript_path),
        };
        // An imported rollout has a row with no tab: the link keeps its start.
        let imported = row
            .as_ref()
            .filter(|row| by_first_event && row.tab_id.is_empty())
            .cloned();
        let known = row.filter(|row| row.tab_id == tab_id);
        let is_new = known.is_none();
        let (started_ms, previous_in_tab) = match known {
            Some(row) => (row.started_ms, row.previous_in_tab),
            None if imported.is_some() => {
                let previous = index
                    .latest_for_tab(tab_id)
                    .ok()
                    .flatten()
                    .map(|row| row.session_id)
                    .filter(|id| id != session_id);
                (imported.as_ref().map_or(at_ms, |row| row.started_ms), previous)
            }
            None => {
                let previous = index
                    .latest_for_tab(tab_id)
                    .ok()
                    .flatten()
                    .map(|row| row.session_id)
                    .filter(|id| id != session_id);
                (at_ms, previous)
            }
        };
        let meta = SessionMeta {
            agent: agent.to_string(),
            session_id: session_id.to_string(),
            tab_id: tab_id.to_string(),
            cwd,
            transcript_path,
            started_ms,
            updated_ms: at_ms,
            previous_in_tab,
            recordings: recording
                .iter()
                .map(|file| RecordingLink {
                    file: file.clone(),
                    first_ms: at_ms,
                    last_ms: at_ms,
                })
                .collect(),
            client: Default::default(),
            // Only Claude Code tabs have a preset; the registry has the tab while it is open.
            preset: self
                .registry
                .as_ref()
                .filter(|_| !by_first_event)
                .and_then(|registry| registry.preset_of_tab(tab_id)),
            distro: distro.map(str::to_string),
            own_agent: own.cloned(),
        };
        let ends_turn = super::copy_event(agent, event);
        // An event of an agy conversation the tab went back to makes it the tab's latest again (the latest is the row
        // with the newest `updated_ms`); events of the tab's current one write nothing.
        let returned = antigravity
            && !is_new
            && index
                .latest_for_tab_of(tab_id, agent)
                .ok()
                .flatten()
                .is_some_and(|latest| latest.session_id != session_id);
        if is_new || returned || ends_turn || (!by_first_event && event == "SessionStart") {
            let mut row = meta.clone();
            if let Some(stored) = &stored_cwd {
                // As `write_meta` keeps it: a tab of another shell that shares the harness's home reads the folder as the
                // distro names it, and the index would say another folder than the sidecar until a rebuild (#547).
                row.cwd = super::import::kept_folder(stored, &meta).to_string();
            }
            if let Err(err) = index.upsert(&row) {
                tracing::warn!("history index write failed: {err:#}");
            }
            if let Some(registry) = &self.registry {
                registry.conversation_recorded(tab_id, agent, session_id);
            }
            if let Err(err) = archive::write_meta(&self.home, &meta) {
                tracing::warn!("history sidecar write failed: {err:#}");
            }
            if is_new && let Some(name) = state.names.get(tab_id) {
                let mut marks = marks::read(&self.home, agent, session_id);
                if marks.name.is_none() {
                    marks.name = Some(name.clone());
                    if let Err(err) = self.save_marks(index, agent, session_id, &marks) {
                        tracing::warn!("history name inheritance failed: {err:#}");
                    }
                }
            }
        } else if let Some(name) = &recording {
            match archive::read_meta(&self.home, agent, session_id) {
                Ok(Some(listed)) if !listed.recordings.iter().any(|l| &l.file == name) => {
                    if let Err(err) = archive::write_meta(&self.home, &meta) {
                        tracing::warn!("history sidecar write failed: {err:#}");
                    }
                }
                Ok(_) => {}
                Err(err) => tracing::warn!("history sidecar read failed: {err:#}"),
            }
        }
        ends_turn.then_some(meta)
    }

    /// `path`, a path a hook reported, as the file guard lets it be read (ADR 0008, `follow::follow`): a link on its way
    /// to a network location, or a distro that isn't running, reads nothing. Blocking.
    fn readable(&self, path: &Path) -> Option<std::path::PathBuf> {
        let running = self.running_distros;
        let runs_now = |distro: &str, by: Instant| running(by).iter().any(|name| name.eq_ignore_ascii_case(distro));
        let deadline = Instant::now() + super::follow::SHORT_WAIT;
        super::follow::follow(path, &self.links, deadline, super::follow::Caller::Quiet(&runs_now)).ok()
    }

    /// Codex's conversation folder (the owner's ruling 48): `session_meta.payload.cwd`, from the first line of the
    /// rollout at `transcript`, when that line is this thread's. Fixed for the thread: Codex's `/cd` starts a new one.
    /// None while the rollout isn't written, for a compressed one, or when the line names another thread. Blocking.
    fn rollout_folder(&self, transcript: &str, session_id: &str, distro: Option<&str>) -> Option<String> {
        if transcript.ends_with(".zst") {
            return None;
        }
        let line = first_line(&self.readable(Path::new(transcript))?)?;
        let meta = crate::agents::codex::rollout::meta(&line)?;
        if meta.id != session_id || meta.cwd.is_empty() {
            return None;
        }
        as_windows(distro, &meta.cwd)
    }

    /// Antigravity's conversation folder (the owner's ruling 50): the one workspace `antigravity-cli/cache/
    /// last_conversations.json` maps to this conversation, beside the `brain` folder its transcript is under. None when
    /// the cache is missing, can't be read, or maps the conversation to no folder or to more than one. Blocking.
    fn antigravity_folder(&self, transcript: &str, session_id: &str, distro: Option<&str>) -> Option<String> {
        let root = Path::new(transcript)
            .ancestors()
            .find(|dir| dir.file_name().is_some_and(|name| name == "antigravity-cli"))?;
        let cache = self.readable(&root.join("cache").join("last_conversations.json"))?;
        let doc: Value = serde_json::from_slice(&read_capped(&cache, FIRST_LINE_CAP)?).ok()?;
        let mut folders = doc
            .as_object()?
            .iter()
            .filter(|(_, id)| id.as_str() == Some(session_id))
            .map(|(folder, _)| folder.as_str());
        match (folders.next(), folders.next()) {
            (Some(folder), None) if !folder.is_empty() => as_windows(distro, folder),
            _ => None,
        }
    }

    /// The tab's most recent session, if the index knows one.
    pub fn latest_for_tab(&self, tab_id: &str) -> Option<SessionMeta> {
        self.index
            .lock()
            .unwrap()
            .as_ref()?
            .latest_for_tab(tab_id)
            .ok()
            .flatten()
    }

    /// The tab's most recent session of `agent`, if the index knows one.
    pub fn latest_for_tab_of(&self, tab_id: &str, agent: &str) -> Option<SessionMeta> {
        self.index
            .lock()
            .unwrap()
            .as_ref()?
            .latest_for_tab_of(tab_id, agent)
            .ok()
            .flatten()
    }

    /// False when the index could not be opened: history is off for this run.
    pub fn is_on(&self) -> bool {
        self.index.lock().unwrap().is_some()
    }

    /// The session's sidecar data from the index. None when the index doesn't have it, and when history is off.
    /// Blocking.
    pub fn get(&self, agent: &str, session_id: &str) -> anyhow::Result<Option<SessionMeta>> {
        match self.index.lock().unwrap().as_ref() {
            Some(index) => index.get(agent, session_id),
            None => Ok(None),
        }
    }

    /// The recording summaries cache.
    pub fn casts(&self) -> &CastCache {
        &self.casts
    }

    /// When the conversation's first prompt with a known time was sent, from the index. None when it has none
    /// yet, and when history is off. Blocking.
    pub fn first_prompt_ms(&self, agent: &str, session_id: &str) -> anyhow::Result<Option<u64>> {
        match self.index.lock().unwrap().as_ref() {
            Some(index) => Ok(index
                .turn_times(agent, session_id)?
                .into_iter()
                .map(|(_, at_ms)| at_ms)
                .find(|at_ms| *at_ms != 0)),
            None => Ok(None),
        }
    }

    /// The session as the list shows it. None when the index doesn't have it, and when history is off. Blocking.
    pub fn entry(&self, agent: &str, session_id: &str) -> anyhow::Result<Option<HistoryEntry>> {
        match self.index.lock().unwrap().as_ref() {
            Some(index) => index.entry(agent, session_id),
            None => Ok(None),
        }
    }

    /// The listed conversations, newest first. Empty when history is off for this run. Blocking.
    pub fn list(&self, query: &HistoryQuery) -> anyhow::Result<Vec<HistoryEntry>> {
        match self.index.lock().unwrap().as_ref() {
            Some(index) => index.list(query),
            None => Ok(Vec::new()),
        }
    }

    /// Full-text search over the indexed conversations. Empty when history is off for this run. Blocking.
    pub fn search(&self, query: &str, include_archived: bool, headless: bool) -> anyhow::Result<Vec<SearchHit>> {
        match self.index.lock().unwrap().as_ref() {
            Some(index) => index.search(query, include_archived, headless),
            None => Ok(Vec::new()),
        }
    }

    pub fn bookmarks(&self, query: &HistoryQuery) -> anyhow::Result<Vec<SearchHit>> {
        match self.index.lock().unwrap().as_ref() {
            Some(index) => index.bookmarks(query),
            None => Ok(Vec::new()),
        }
    }

    /// Caller holds the marks lock from before the read through both writes.
    fn save_marks(&self, index: &Index, agent: &str, session_id: &str, marks: &Marks) -> anyhow::Result<()> {
        marks::write(&self.home, agent, session_id, marks)?;
        index.set_marks(agent, session_id, marks)
    }

    pub fn name_tab(&self, tab_id: &str, name: Option<&str>) {
        let mut state = self.marks.lock().unwrap();
        match name.and_then(marks::normalize_name) {
            Some(name) => {
                state.names.insert(tab_id.to_string(), name);
            }
            None => {
                state.names.remove(tab_id);
            }
        }
    }

    /// The tab route's whole rename, including an ended tab or one with no conversation yet.
    /// Keep registry, inherited name and marks in the same order across concurrent requests.
    pub(crate) fn rename_tab(&self, tab_id: &str, name: &str) -> anyhow::Result<bool> {
        let mut state = self.marks.lock().unwrap();
        let Some(name) = marks::normalize_name(name) else {
            return Ok(false);
        };
        if !self
            .registry
            .as_ref()
            .is_some_and(|registry| registry.rename(tab_id, &name))
        {
            return Ok(false);
        }
        state.names.insert(tab_id.to_string(), name.clone());
        let guard = self.index.lock().unwrap();
        if let Some(index) = guard.as_ref()
            && let Some(meta) = index.latest_for_tab(tab_id)?
        {
            let mut marks = marks::read(&self.home, &meta.agent, &meta.session_id);
            marks.name = Some(name);
            self.save_marks(index, &meta.agent, &meta.session_id, &marks)?;
        }
        Ok(true)
    }

    /// Same rule as Resume: a Running tab whose newest conversation is this one.
    fn running_in_tab(&self, index: &Index, meta: &SessionMeta) -> anyhow::Result<bool> {
        let running = self.registry.as_ref().is_some_and(|registry| {
            registry
                .snapshot()
                .sessions
                .iter()
                .any(|tab| tab.tab_id == meta.tab_id && tab.state == SessionState::Running)
        });
        Ok(running
            && index
                .latest_for_tab(&meta.tab_id)?
                .is_some_and(|latest| latest.session_id == meta.session_id))
    }

    pub fn patch(&self, agent: &str, session_id: &str, patch: &HistoryPatch) -> Result<Marks, &'static str> {
        let tags = patch.tags.as_deref().map(marks::normalize_tags).transpose()?;
        let mut state = self.marks.lock().unwrap();
        let guard = self.index.lock().unwrap();
        let index = guard.as_ref().ok_or("History is off for this run.")?;
        let failed = |err: anyhow::Error| {
            tracing::warn!("history marks write failed: {err:#}");
            "Could not save conversation marks."
        };
        let meta = index
            .get(agent, session_id)
            .map_err(failed)?
            .ok_or("No such conversation.")?;
        let mut marks = marks::read(&self.home, agent, session_id);
        if let Some(name) = &patch.name {
            marks.name = marks::normalize_name(name);
        }
        if let Some(tags) = tags {
            marks.tags = tags;
        }
        if let Some(pinned) = patch.pinned {
            marks.pinned = pinned;
        }
        if let Some(archived) = patch.archived {
            marks.archived = archived;
        }
        self.save_marks(index, agent, session_id, &marks).map_err(failed)?;
        if patch.name.is_some() && self.running_in_tab(index, &meta).map_err(failed)? {
            // Keep this inside the same lock, so a later rename can't be overwritten by an earlier response.
            if let Some(entry) = index.entry(agent, session_id).map_err(failed)?
                && let Some(registry) = &self.registry
            {
                registry.rename(&meta.tab_id, &entry.title);
            }
            match &marks.name {
                Some(name) => {
                    state.names.insert(meta.tab_id, name.clone());
                }
                None => {
                    state.names.remove(&meta.tab_id);
                }
            }
        }
        Ok(marks)
    }

    pub fn bookmark_turn(&self, agent: &str, session_id: &str, turn: u32, on: bool) -> Result<(), BookmarkTurnRefusal> {
        let _marks = self.marks.lock().unwrap();
        let guard = self.index.lock().unwrap();
        let index = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("History is off for this run."))?;
        if index.get(agent, session_id)?.is_none() {
            return Err(anyhow::anyhow!("No such conversation.").into());
        }
        let turns = index.turn_times(agent, session_id)?;
        let mut marks = marks::read(&self.home, agent, session_id);
        if on {
            let (_, at_ms) = turns
                .iter()
                .find(|(n, _)| *n == turn)
                .ok_or(BookmarkTurnRefusal::NotIndexed(turn))?;
            marks::add_bookmark(&mut marks, *at_ms);
        } else {
            marks.bookmarks.retain(|at| marks::turn_for(*at, &turns) != turn);
        }
        Ok(self.save_marks(index, agent, session_id, &marks)?)
    }

    pub fn bookmark_now(&self, tab_id: &str, at_ms: u64) -> Result<Bookmarked, BookmarkRefusal> {
        let state = self.marks.lock().unwrap();
        if let Some(registry) = &self.registry {
            let tab = registry
                .snapshot()
                .sessions
                .into_iter()
                .find(|tab| tab.tab_id == tab_id)
                .ok_or(BookmarkRefusal::NothingYet)?;
            if tab.agent.as_deref() != Some(AGENT) {
                return Err(BookmarkRefusal::AnotherAgent);
            }
        }
        let guard = self.index.lock().unwrap();
        let index = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("History is off for this run."))?;
        let meta = index.latest_for_tab(tab_id)?.ok_or(BookmarkRefusal::NothingYet)?;
        if meta.agent != AGENT {
            return Err(BookmarkRefusal::AnotherAgent);
        }
        // The row exists from SessionStart; the conversation starts with its first prompt.
        if !state.prompted.contains(&meta.session_id) && index.turn_times(AGENT, &meta.session_id)?.is_empty() {
            return Err(BookmarkRefusal::NothingYet);
        }
        let entry = index
            .entry(AGENT, &meta.session_id)?
            .ok_or(BookmarkRefusal::NothingYet)?;
        let mut marks = marks::read(&self.home, AGENT, &meta.session_id);
        marks::add_bookmark(&mut marks, at_ms);
        self.save_marks(index, AGENT, &meta.session_id, &marks)?;
        Ok(Bookmarked {
            title: entry.title,
            own_agent: entry.own_agent,
        })
    }

    pub fn marks(&self, agent: &str, session_id: &str) -> ConversationMarks {
        let _marks = self.marks.lock().unwrap();
        let marks = marks::read(&self.home, agent, session_id);
        let turns = self
            .index
            .lock()
            .unwrap()
            .as_ref()
            .map(|index| index.turn_times(agent, session_id));
        let turns = match turns {
            Some(Ok(turns)) => turns,
            Some(Err(err)) => {
                tracing::warn!("could not resolve bookmarks: {err:#}");
                Vec::new()
            }
            None => Vec::new(),
        };
        let mut bookmarked_turns: Vec<_> = marks.bookmarks.iter().map(|at| marks::turn_for(*at, &turns)).collect();
        bookmarked_turns.sort_unstable();
        bookmarked_turns.dedup();
        ConversationMarks {
            name: marks.name,
            tags: marks.tags,
            pinned: marks.pinned,
            archived: marks.archived,
            bookmarked_turns,
        }
    }

    pub fn delete_copy(&self, agent: &str, session_id: &str) -> Result<(), DeleteRefusal> {
        let _marks = self.marks.lock().unwrap();
        if self.copying.lock().unwrap().contains_key(session_id) {
            return Err(DeleteRefusal::Copying);
        }
        let guard = self.index.lock().unwrap();
        let index = guard
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("History is off for this run."))?;
        if let Some(meta) = index.get(agent, session_id)?
            && self.running_in_tab(index, &meta)?
        {
            return Err(DeleteRefusal::RunningInATab);
        }
        // Before anything is removed, so a delete that can't be remembered doesn't happen: the importer would
        // copy an unchanged source file back.
        let deleted_at_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        archive::add_tombstone(&self.home, agent, session_id, deleted_at_ms)?;
        index.remove(agent, session_id)?;
        drop(guard);
        let (archive, meta) = archive::archive_paths(&self.home, agent, session_id);
        for path in [archive, meta, marks::marks_path(&self.home, agent, session_id)] {
            for path in [&path, &crate::store::bak_path(&path)] {
                match std::fs::remove_file(path) {
                    Ok(()) => {}
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                    Err(err) => return Err(anyhow::Error::from(err).into()),
                }
            }
        }
        Ok(())
    }

    /// Reads the session's archive copy and replaces what the index holds of it. The file is read and parsed
    /// with the index free; the lock is held only for the write. An archive that can't be read in full leaves
    /// the session listed, marked limited, with nothing to search. Does nothing when there is no archive or
    /// the agent isn't one whose transcripts Marshell reads. Blocking.
    pub fn reindex(&self, meta: &SessionMeta) {
        if super::parse_for(&meta.agent, "", &meta.session_id).is_none() {
            return;
        }
        let (archive, _) = archive::archive_paths(&self.home, &meta.agent, &meta.session_id);
        // Taken before the read: a copy that lands in between leaves the session stale, and it is indexed again.
        let Ok(len) = std::fs::metadata(&archive).map(|m| m.len()) else {
            return;
        };
        let conversation = match archive::read_archive(&self.home, &meta.agent, &meta.session_id) {
            Ok(Some(text)) => super::parse_for(&meta.agent, &text, &meta.session_id),
            Ok(None) => return,
            Err(err) => {
                tracing::warn!("could not read archived transcript {}: {err:#}", meta.session_id);
                None
            }
        };
        let _marks = self.marks.lock().unwrap();
        let guard = self.index.lock().unwrap();
        let Some(index) = guard.as_ref() else {
            return;
        };
        // A delete may have finished while this archive was being parsed. Never recreate its row.
        if !matches!(index.get(&meta.agent, &meta.session_id), Ok(Some(_))) {
            return;
        }
        let written = match &conversation {
            Some(c) => index.index_conversation(meta, c, len),
            None => index.mark_limited(meta, len),
        };
        if let Err(err) = written {
            tracing::warn!("could not index conversation {}: {err:#}", meta.session_id);
        }
    }

    /// Copies a conversation the importer found outside Marshell into the archive and indexes it, on the
    /// caller's thread. The row goes into the index first, and the session counts as copying until the end, so
    /// "Delete Marshell's copy" refuses meanwhile and `flush` waits for it. `Ok(false)` when nothing was
    /// done: the session is being copied by the hook path (the next scan tries again), or history is off.
    /// A Marshell tab's ownership is kept by the index and the sidecar when `meta` has no tab. Blocking.
    pub fn import(&self, meta: &SessionMeta, source: &Path) -> anyhow::Result<bool> {
        self.import_bytes(meta, &archive::read_source(source)?)
    }

    /// Like `import`, for a transcript the caller has already read.
    pub fn import_bytes(&self, meta: &SessionMeta, bytes: &[u8]) -> anyhow::Result<bool> {
        let existed = {
            let _marks = self.marks.lock().unwrap();
            let mut copying = self.copying.lock().unwrap();
            if copying.contains_key(&meta.session_id) {
                return Ok(false);
            }
            let guard = self.index.lock().unwrap();
            let Some(index) = guard.as_ref() else {
                return Ok(false);
            };
            let stored = index.get(&meta.agent, &meta.session_id)?;
            let existed = stored.is_some();
            let mut row = meta.clone();
            if let Some(stored) = stored {
                row.cwd = super::import::kept_folder(&stored.cwd, meta).to_string();
            }
            index.upsert(&row)?;
            copying.insert(meta.session_id.clone(), None);
            existed
        };
        let result = match archive::copy_bytes(&self.home, meta, bytes) {
            Ok(_) => {
                // Not during a flush: shutdown is waiting, and the backfill reads this copy next start.
                if !self.hurry.load(Ordering::SeqCst) {
                    self.reindex(meta);
                }
                Ok(true)
            }
            Err(err) => {
                if !existed {
                    // No archive was made, so don't leave a row that lists nothing.
                    let _marks = self.marks.lock().unwrap();
                    if let Some(index) = self.index.lock().unwrap().as_ref() {
                        let _ = index.remove(&meta.agent, &meta.session_id);
                    }
                }
                Err(err)
            }
        };
        self.finish_copying(&meta.session_id);
        result
    }

    /// Ends an import's hold on the session. A hook copy asked for meanwhile waited on it (`schedule_copy` only
    /// queues behind a running copy), so it runs here, as `schedule_copy`'s own loop would run it.
    fn finish_copying(&self, session_id: &str) {
        loop {
            let next = {
                let mut copying = self.copying.lock().unwrap();
                match copying.get_mut(session_id).and_then(Option::take) {
                    Some(next) => next,
                    None => {
                        copying.remove(session_id);
                        return;
                    }
                }
            };
            let settle = *self.settle.lock().unwrap();
            self.settle_wait(settle);
            match self.copy_hooked(&next) {
                Ok(Some(_)) if !self.hurry.load(Ordering::SeqCst) => self.reindex(&next),
                Ok(_) => {}
                Err(err) => tracing::warn!("could not archive transcript {session_id}: {err:#}"),
            }
        }
    }

    /// Indexes, newest first and one at a time on a blocking thread, every session whose archive the index
    /// hasn't read yet. Takes the index only for each write, so requests and hooks never wait on it long.
    /// Stops early when a flush has started.
    pub fn backfill(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::task::spawn_blocking(move || self.index_stale())
    }

    /// The body of `backfill`, on the caller's thread.
    fn index_stale(&self) {
        let stale = match self.index.lock().unwrap().as_ref().map(Index::stale) {
            Some(Ok(stale)) => stale,
            Some(Err(err)) => {
                tracing::warn!("history backfill could not list sessions: {err:#}");
                return;
            }
            None => return,
        };
        if !stale.is_empty() {
            tracing::info!("history backfill: indexing {} conversation(s)", stale.len());
        }
        for meta in stale {
            if self.hurry.load(Ordering::SeqCst) {
                break;
            }
            self.reindex(&meta);
        }
    }

    /// The start-up work, on one blocking thread: `copy_uncopied`, then what `backfill` does.
    pub fn catch_up(
        self: Arc<Self>,
        running_distros: impl Fn(Instant) -> Vec<String> + Send + 'static,
    ) -> tokio::task::JoinHandle<()> {
        tokio::task::spawn_blocking(move || {
            let copied = self.copy_uncopied(&running_distros);
            if copied > 0 {
                tracing::info!("history start-up: copied {copied} conversation(s) that had no copy");
            }
            self.index_stale();
        })
    }

    /// The conversation's sidecar, read now, when it still waits for a copy: it ran in a tab, its transcript is
    /// one Marshell reads for its CLI, it has no archive file, and its copy was not deleted after it last ran
    /// (a copy the user deleted stays deleted, unless the conversation ran in a tab again after the delete).
    /// Makes no file call on the transcript path, and holds no lock.
    fn waiting(&self, agent: &str, session_id: &str) -> Option<SessionMeta> {
        let meta = archive::read_meta(&self.home, agent, session_id).ok().flatten()?;
        if meta.tab_id.is_empty()
            || !sidecar_allowed_in(agent, &meta.transcript_path, session_id, meta.distro.as_deref())
            || super::parse_for(agent, "", session_id).is_none()
        {
            return None;
        }
        let (archive, _) = archive::archive_paths(&self.home, agent, session_id);
        if archive.exists() {
            return None;
        }
        match archive::deleted_at(&self.home, agent, session_id) {
            Some(deleted_ms) if deleted_ms >= meta.updated_ms => None,
            _ => Some(meta),
        }
    }

    /// Copies every conversation that ran in a Marshell tab and has no copy, when its transcript is still there.
    /// `running_distros` lists the WSL distros that run now, within the deadline it is given. It is asked once to pick
    /// which distro conversations to try this pass, only when one is waiting, before any file call on its transcript
    /// path (a call on a stopped distro's share starts the distro), with the list's whole wait; and again right before
    /// each read of a distro's share and each question to a distro (`follow::follow`), never from that first list
    /// (ruling 4 of 2026-12-11 on #437), within the conversation's own deadline. Returns how many copies were made.
    /// Blocking.
    pub fn copy_uncopied(&self, running_distros: &dyn Fn(Instant) -> Vec<String>) -> usize {
        if !self.is_on() {
            return 0;
        }
        let listed: Vec<(String, String)> = archive::read_all_meta(&self.home)
            .into_iter()
            .filter(|meta| !meta.tab_id.is_empty())
            .map(|meta| (meta.agent, meta.session_id))
            .collect();
        let running: std::cell::OnceCell<Vec<String>> = std::cell::OnceCell::new();
        let is_running = |distro: &str| {
            running
                .get_or_init(|| running_distros(Instant::now() + super::follow::RUNNING_LIST_WAIT))
                .iter()
                .any(|name| name.eq_ignore_ascii_case(distro))
        };
        let mut copied = 0;
        for (agent, id) in listed {
            if self.is_hurrying() {
                break;
            }
            // Read again, not taken from the list: a hook that linked the conversation to another tab while the
            // pass ran must not be overwritten with the older record.
            let Some(meta) = self.waiting(&agent, &id) else {
                continue;
            };
            if meta.distro.as_deref().is_some_and(|distro| !is_running(distro)) {
                continue;
            }
            // Its share is read, and its distro asked about a Linux link on the way or its file's mount, only while
            // the distro runs, listed again right before each (the owner's ruling 4 of 2026-12-11 on #437), never from
            // the list above: a distro that stopped since is skipped, and the next pass tries again.
            let runs_now =
                |distro: &str, by: Instant| running_distros(by).iter().any(|name| name.eq_ignore_ascii_case(distro));
            // Background work waits the short time for this conversation's answers in all, Codex's `.zst` retry
            // included; a distro that is late is tried again on the next pass (ruling 2 of issuecomment-7630560519
            // on #437, and the lead's follow-up round: one budget per pass for each conversation).
            let deadline = Instant::now() + super::follow::SHORT_WAIT;
            let follow = |path: &Path| {
                super::follow::follow(path, &self.links, deadline, super::follow::Caller::Quiet(&runs_now)).ok()
            };
            let Some(source) = pass_source(&agent, Path::new(&meta.transcript_path), &follow) else {
                continue;
            };
            let bytes = match archive::read_source(&source) {
                Ok(bytes) => bytes,
                Err(err) => {
                    tracing::warn!("could not read transcript {id} for its copy: {err:#}");
                    continue;
                }
            };
            // A quit that began during the read finds nothing registered and doesn't wait: write nothing after it.
            if self.is_hurrying() {
                break;
            }
            match self.import_bytes(&meta, &bytes) {
                Ok(true) => copied += 1,
                Ok(false) => {}
                Err(err) => tracing::warn!("could not copy transcript {id}: {err:#}"),
            }
        }
        copied
    }

    /// The copy a hook asks for: `meta`'s transcript, read where a Linux link on its way leads. A WSL conversation whose
    /// distro doesn't run now is skipped (`Ok(None)`): reading its share would start it, and a distro is asked about its
    /// path only while it runs (the owner's ruling 4 of 2026-12-11 on #437). The next hook's copy tries again. A link
    /// the file guard refuses is an error, and the file is never opened.
    fn copy_hooked(&self, meta: &SessionMeta) -> anyhow::Result<Option<PathBuf>> {
        // One budget for every question this copy asks, from its first check that the distro runs on (the lead's
        // follow-up round on #437, and the reviewer's Important on `22ccc67c`).
        let deadline = Instant::now() + super::follow::SHORT_WAIT;
        // Listed again right before each read of the share and each question to the distro, never remembered (ruling
        // 4), and only when a distro is named: by the conversation, or by its path.
        let runs_now = |distro: &str, by: Instant| {
            (self.running_distros)(by)
                .iter()
                .any(|name| name.eq_ignore_ascii_case(distro))
        };
        if meta.distro.as_deref().is_some_and(|distro| !runs_now(distro, deadline)) {
            return Ok(None);
        }
        let reported = Path::new(&meta.transcript_path);
        let quiet = super::follow::Caller::Quiet(&runs_now);
        let source = match super::follow::follow(reported, &self.links, deadline, quiet) {
            Ok(source) => source,
            // A stopped distro, one WSL doesn't list (its share can't be placed), or one that didn't answer within the
            // short wait: nothing past it is read, and a later copy tries again (ruling 2 of issuecomment-7630560519).
            Err(
                super::follow::Unfollowed::Unasked { .. }
                | super::follow::Unfollowed::Unserved
                | super::follow::Unfollowed::Late { .. },
            ) => return Ok(None),
            Err(super::follow::Unfollowed::Refused(why)) => anyhow::bail!(
                "{} passes through a link Marshell won't follow ({why:?})",
                reported.display()
            ),
            Err(super::follow::Unfollowed::OnNetwork) => {
                anyhow::bail!(
                    "{} is on a network location, which Marshell won't read",
                    reported.display()
                )
            }
        };
        archive::copy_from(&self.home, meta, &source).map(Some)
    }

    /// True when no copy is running or waiting.
    pub fn is_idle(&self) -> bool {
        self.copying.lock().unwrap().is_empty()
    }

    /// The Marshell home folder this history lives in.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// True once a flush has started: shutdown is under way and nothing new should begin.
    pub fn is_hurrying(&self) -> bool {
        self.hurry.load(Ordering::SeqCst)
    }

    /// Sleeps `settle` in short slices, and stops at once when a flush has set the hurry.
    fn settle_wait(&self, settle: Duration) {
        let started = Instant::now();
        while !self.hurry.load(Ordering::SeqCst) {
            let left = settle.saturating_sub(started.elapsed());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(25)));
        }
    }

    /// Ends every settle wait now (and skips it for copies asked for later), then waits until no copy is
    /// running or waiting, or `cap` has passed. For shutdown: the hurry stays on. Blocking.
    pub fn flush(&self, cap: Duration) {
        self.hurry.store(true, Ordering::SeqCst);
        let started = Instant::now();
        while !self.is_idle() && started.elapsed() < cap {
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

/// The file the archive pass copies for `agent`'s conversation whose hook reported `transcript`: that file, or for
/// Codex a rollout compressed where it lay (`<transcript>.zst`), each where `follow` says it leads. None when neither is
/// a file. The path came from a hook (ADR 0008): `follow` refuses a link on its way that leads to a network share
/// before `is_file` would follow it (`follow::follow`), and that file then counts as missing.
fn pass_source(agent: &str, transcript: &Path, follow: &dyn Fn(&Path) -> Option<PathBuf>) -> Option<PathBuf> {
    let local_file = |path: &Path| follow(path).filter(|followed| followed.is_file());
    if let Some(file) = local_file(transcript) {
        return Some(file);
    }
    if agent != "codex" {
        return None;
    }
    let mut zst = transcript.as_os_str().to_owned();
    zst.push(".zst");
    local_file(Path::new(&zst))
}

/// Copies on a blocking thread after the settle time, one copy at a time per session; a request during the wait or
/// a copy runs one more copy after it.
pub fn schedule_copy(history: Arc<History>, meta: SessionMeta) {
    {
        let _marks = history.marks.lock().unwrap();
        // A queued hook may reach this after a delete. Only a new hook can add the session again.
        if !matches!(history.get(&meta.agent, &meta.session_id), Ok(Some(_))) {
            return;
        }
        let mut copying = history.copying.lock().unwrap();
        if let Some(waiting) = copying.get_mut(&meta.session_id) {
            *waiting = Some(meta);
            return;
        }
        copying.insert(meta.session_id.clone(), None);
    }
    tokio::task::spawn_blocking(move || {
        let id = meta.session_id.clone();
        let mut current = meta;
        loop {
            let settle = *history.settle.lock().unwrap();
            history.settle_wait(settle);
            match history.copy_hooked(&current) {
                // Not during a flush: shutdown is waiting, and the backfill reads this copy next start.
                Ok(Some(_)) if !history.hurry.load(Ordering::SeqCst) => history.reindex(&current),
                Ok(_) => {}
                Err(err) => tracing::warn!("could not archive transcript {id}: {err:#}"),
            }
            let mut copying = history.copying.lock().unwrap();
            match copying.get_mut(&id).and_then(Option::take) {
                Some(next) => current = next,
                None => {
                    copying.remove(&id);
                    break;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths;
    use marshell_protocol::history::Client;
    use serde_json::{Value, json};
    use std::path::Path;

    const ID: &str = "00000000-0000-4000-8000-000000000001";
    const START: &str = include_str!("../../tests/fixtures/claude/2.1.302/SessionStart.json");
    const STOP: &str = include_str!("../../tests/fixtures/claude/2.1.302/Stop.json");
    const END: &str = include_str!("../../tests/fixtures/claude/2.1.302/SessionEnd.json");
    const PRE_TOOL: &str = include_str!("../../tests/fixtures/claude/2.1.302/PreToolUse.json");

    /// A fixture with its session id and transcript path pointed at a file under `dir`.
    fn body(fixture: &str, dir: &Path, id: &str) -> Value {
        let mut v: Value = serde_json::from_str(fixture).unwrap();
        v["session_id"] = json!(id);
        v["transcript_path"] = json!(dir.join(format!("{id}.jsonl")).to_string_lossy());
        v
    }

    fn sidecar(home: &Path, id: &str) -> std::path::PathBuf {
        crate::history::archive::archive_paths(home, "claude", id).1
    }

    /// #526: the own agent a conversation ran as stays recorded when a later event of it doesn't know it (one sent once the
    /// own agent no longer ran in front, or by a writer with no tab), in the index and in the sidecar, so an index rebuilt
    /// from the sidecars has it too.
    #[test]
    fn an_event_that_does_not_know_the_own_agent_keeps_the_one_recorded() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let own = marshell_protocol::history::OwnAgentRef {
            id: "my-claude".into(),
            name: "My Claude".into(),
        };
        let start = body(START, home.path(), ID);
        history.note_event_as("claude", "t1", None, &start, 1000, None, Some(&own));
        let stopped = history.note_event("claude", "t1", None, &body(STOP, home.path(), ID), 2000, None);
        assert!(stopped.is_some(), "a turn's end writes the row and the sidecar again");
        let listed = |history: &History| history.entry("claude", ID).unwrap().unwrap().own_agent;
        assert_eq!(listed(&history), Some(own.clone()));
        let stored = crate::history::archive::read_meta(home.path(), "claude", ID)
            .unwrap()
            .unwrap();
        assert_eq!(stored.own_agent, Some(own.clone()));
        drop(history);
        std::fs::remove_file(paths::index_file(home.path())).unwrap();
        assert_eq!(listed(&History::open(home.path())), Some(own));
    }

    #[test]
    fn note_event_records_start_stop_end() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());

        assert_eq!(
            history.note_event("claude", "t1", None, &body(START, home.path(), ID), 1000, None),
            None
        );
        let row = history.latest_for_tab("t1").unwrap();
        assert_eq!(row.session_id, ID);
        assert_eq!(row.started_ms, 1000);
        assert!(sidecar(home.path(), ID).exists());

        let stopped = history
            .note_event("claude", "t1", None, &body(STOP, home.path(), ID), 2000, None)
            .unwrap();
        assert_eq!(stopped.started_ms, 1000);
        assert_eq!(stopped.updated_ms, 2000);

        let before_bytes = std::fs::read(sidecar(home.path(), ID)).unwrap();
        let before_time = std::fs::metadata(sidecar(home.path(), ID)).unwrap().modified().unwrap();
        assert_eq!(
            history.note_event("claude", "t1", None, &body(PRE_TOOL, home.path(), ID), 3000, None),
            None
        );
        assert_eq!(std::fs::read(sidecar(home.path(), ID)).unwrap(), before_bytes);
        assert_eq!(
            std::fs::metadata(sidecar(home.path(), ID)).unwrap().modified().unwrap(),
            before_time
        );

        let ended = history
            .note_event("claude", "t1", None, &body(END, home.path(), ID), 4000, None)
            .unwrap();
        assert_eq!(ended.started_ms, 1000);
        assert_eq!(ended.updated_ms, 4000);
    }

    #[test]
    fn stop_failure_ends_a_turn() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        history.note_event("claude", "t1", None, &body(START, home.path(), ID), 1000, None);
        let failure = include_str!("../../tests/fixtures/claude/2.1.309/StopFailure.json");
        let meta = history
            .note_event("claude", "t1", None, &body(failure, home.path(), ID), 2000, None)
            .unwrap();
        assert_eq!(meta.updated_ms, 2000);
    }

    #[tokio::test]
    async fn copy_waits_for_the_turns_last_lines() {
        use std::io::Write;
        let home = tempfile::tempdir().unwrap();
        let history = Arc::new(History::open(home.path()));
        history.set_settle(Duration::from_millis(300));
        let transcript = home.path().join(format!("{ID}.jsonl"));
        std::fs::write(
            &transcript,
            "{\"n\":1}
",
        )
        .unwrap();

        let meta = history
            .note_event("claude", "t1", None, &body(STOP, home.path(), ID), 2000, None)
            .unwrap();
        schedule_copy(history.clone(), meta);
        // Claude writes the turn's last lines a moment after the Stop hook fires.
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut file = std::fs::OpenOptions::new().append(true).open(&transcript).unwrap();
        writeln!(file, "{{\"n\":2}}").unwrap();

        idle(&history).await;
        let (archive, _) = crate::history::archive::archive_paths(home.path(), "claude", ID);
        let decoded = zstd::decode_all(std::fs::File::open(&archive).unwrap()).unwrap();
        assert_eq!(decoded, std::fs::read(&transcript).unwrap());
        assert!(String::from_utf8(decoded).unwrap().contains("{\"n\":2}"));
    }

    /// #647: a tab of the last run of the app that starts its harness again holds its conversation before any report of
    /// it, and with no hooks at all: History never resumes it a second time meanwhile.
    #[test]
    fn a_tab_restored_after_a_restart_of_the_app_holds_its_conversation_once_it_runs() {
        let home = tempfile::tempdir().unwrap();
        History::open(home.path()).note_event("claude", "t1", None, &body(STOP, home.path(), ID), 1000, None);
        let registry = Arc::new(Registry::new());
        registry.reserve(
            "t1",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "pwsh".into(),
                agent: Some("claude".into()),
                cwd: "C:/work".into(),
                mode: None,
                name: "Claude Code".into(),
                preset: None,
            },
        );
        registry.set_state("t1", marshell_protocol::api::SessionState::Ended);
        let _history = History::open(home.path()).with_registry(registry.clone());
        assert!(!registry.runs_conversation("claude", ID));
        registry.begin_resume("t1").unwrap();
        assert!(registry.runs_conversation("claude", ID));
    }

    /// #647: the restored tab's last conversation since went on in another tab, so the one before it is the tab's latest
    /// again, though nothing in this run of the app reported it.
    #[test]
    fn a_restored_tab_holds_the_conversation_before_the_one_that_moved_to_another_tab() {
        const LATER: &str = "00000000-0000-4000-8000-000000000002";
        let home = tempfile::tempdir().unwrap();
        let last_run = History::open(home.path());
        for (id, at_ms) in [(ID, 1000), (LATER, 2000)] {
            last_run.note_event("claude", "t1", None, &body(STOP, home.path(), id), at_ms, None);
        }
        drop(last_run);
        let registry = Arc::new(Registry::new());
        let claude = || crate::registry::Relaunch {
            elevated: false,
            profile_id: "pwsh".into(),
            agent: Some("claude".into()),
            cwd: "C:/work".into(),
            mode: None,
            name: "Claude Code".into(),
            preset: None,
        };
        registry.reserve("t1", claude());
        registry.set_state("t1", marshell_protocol::api::SessionState::Ended);
        let history = History::open(home.path()).with_registry(registry.clone());
        registry.reserve("t2", claude());
        history.note_event("claude", "t2", None, &body(STOP, home.path(), LATER), 3000, None);
        assert_eq!(history.latest_for_tab("t1").unwrap().session_id, ID);
        registry.begin_resume("t1").unwrap();
        assert!(registry.runs_conversation("claude", ID));
    }

    #[tokio::test]
    async fn flush_copies_at_once_without_waiting_the_settle() {
        let home = tempfile::tempdir().unwrap();
        let history = Arc::new(History::open(home.path()));
        history.set_settle(Duration::from_secs(10));
        let transcript = home.path().join(format!("{ID}.jsonl"));
        std::fs::write(&transcript, "{\"n\":1}\n{\"n\":2}\n").unwrap();

        let meta = history
            .note_event("claude", "t1", None, &body(STOP, home.path(), ID), 2000, None)
            .unwrap();
        schedule_copy(history.clone(), meta);
        assert!(!history.is_idle());

        let started = Instant::now();
        history.flush(Duration::from_secs(3));
        assert!(started.elapsed() < Duration::from_secs(2), "flush waited the settle");
        assert!(history.is_idle());
        let (archive, _) = crate::history::archive::archive_paths(home.path(), "claude", ID);
        let decoded = zstd::decode_all(std::fs::File::open(&archive).unwrap()).unwrap();
        assert_eq!(decoded, std::fs::read(&transcript).unwrap());

        // A copy asked for after the flush skips the wait too.
        std::fs::write(&transcript, "{\"n\":1}\n{\"n\":2}\n{\"n\":3}\n").unwrap();
        let meta = history
            .note_event("claude", "t1", None, &body(STOP, home.path(), ID), 3000, None)
            .unwrap();
        schedule_copy(history.clone(), meta);
        history.flush(Duration::from_secs(3));
        let decoded = zstd::decode_all(std::fs::File::open(&archive).unwrap()).unwrap();
        assert!(String::from_utf8(decoded).unwrap().contains("{\"n\":3}"));
    }

    #[test]
    fn clear_links_previous_in_tab() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        history.note_event("claude", "t1", None, &body(START, home.path(), "aaa"), 1000, None);
        history.note_event("claude", "t1", None, &body(START, home.path(), "bbb"), 2000, None);
        let latest = history.latest_for_tab("t1").unwrap();
        assert_eq!(latest.session_id, "bbb");
        assert_eq!(latest.previous_in_tab.as_deref(), Some("aaa"));
        assert_eq!(history.latest_for_tab("t2"), None);
    }

    #[test]
    fn note_event_lists_each_tab_recording_once_in_order() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let listed = || {
            archive::read_meta(home.path(), "claude", ID)
                .unwrap()
                .unwrap()
                .recordings
                .into_iter()
                .map(|link| link.file)
                .collect::<Vec<_>>()
        };
        let (a, b, b2) = ("ta-1000.cast", "tb-2000.cast", "tb-3000.cast");

        history.note_event("claude", "ta", Some(a), &body(START, home.path(), ID), 1000, None);
        assert_eq!(listed(), [a]);
        // Resumed in tab B.
        history.note_event("claude", "tb", Some(b), &body(START, home.path(), ID), 2000, None);
        assert_eq!(listed(), [a, b]);
        // A restart in tab B: a new file, with no start or stop event to write the sidecar for it.
        history.note_event("claude", "tb", Some(b2), &body(PRE_TOOL, home.path(), ID), 3000, None);
        assert_eq!(listed(), [a, b, b2]);
        // Nothing new: the sidecar is not rewritten.
        let before = std::fs::metadata(sidecar(home.path(), ID)).unwrap().modified().unwrap();
        history.note_event("claude", "tb", Some(b2), &body(PRE_TOOL, home.path(), ID), 3500, None);
        history.note_event("claude", "tb", None, &body(PRE_TOOL, home.path(), ID), 3600, None);
        assert_eq!(listed(), [a, b, b2]);
        assert_eq!(
            std::fs::metadata(sidecar(home.path(), ID)).unwrap().modified().unwrap(),
            before
        );
        // A name that is not a recording name is never listed.
        history.note_event(
            "claude",
            "tb",
            Some("..\\x.cast"),
            &body(STOP, home.path(), ID),
            4000,
            None,
        );
        assert_eq!(listed(), [a, b, b2]);
    }

    #[test]
    fn a_turn_end_moves_the_recordings_last_event_and_other_events_write_nothing() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let links = || {
            archive::read_meta(home.path(), "claude", ID)
                .unwrap()
                .unwrap()
                .recordings
        };
        let link = |file: &str, first_ms, last_ms| RecordingLink {
            file: file.into(),
            first_ms,
            last_ms,
        };
        let (a, b) = ("ta-1000.cast", "tb-2000.cast");
        history.note_event("claude", "ta", Some(a), &body(START, home.path(), ID), 1000, None);
        assert_eq!(links(), [link(a, 1000, 1000)]);
        history.note_event("claude", "ta", Some(a), &body(STOP, home.path(), ID), 5000, None);
        assert_eq!(links(), [link(a, 1000, 5000)]);
        // Resumed in tab B: A keeps where it ended, and B starts its own.
        history.note_event("claude", "tb", Some(b), &body(START, home.path(), ID), 9000, None);
        assert_eq!(links(), [link(a, 1000, 5000), link(b, 9000, 9000)]);
        history.note_event("claude", "tb", Some(b), &body(STOP, home.path(), ID), 12_000, None);
        assert_eq!(links(), [link(a, 1000, 5000), link(b, 9000, 12_000)]);
        // An event in a recording the sidecar already lists writes nothing.
        let before = std::fs::metadata(sidecar(home.path(), ID)).unwrap().modified().unwrap();
        history.note_event("claude", "tb", Some(b), &body(PRE_TOOL, home.path(), ID), 13_000, None);
        assert_eq!(links(), [link(a, 1000, 5000), link(b, 9000, 12_000)]);
        assert_eq!(
            std::fs::metadata(sidecar(home.path(), ID)).unwrap().modified().unwrap(),
            before
        );
    }

    #[test]
    fn an_unseen_session_is_recorded_on_any_event() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        assert_eq!(
            history.note_event("claude", "t1", None, &body(PRE_TOOL, home.path(), ID), 1500, None),
            None
        );
        assert_eq!(history.latest_for_tab("t1").unwrap().started_ms, 1500);
        assert!(sidecar(home.path(), ID).exists());
    }

    /// A Stop from a Linux Claude: Linux paths, as the CLI in the distro writes them.
    fn wsl_body(id: &str, transcript: &str, cwd: &str) -> Value {
        let mut v: Value = serde_json::from_str(STOP).unwrap();
        v["session_id"] = json!(id);
        v["transcript_path"] = json!(transcript);
        v["cwd"] = json!(cwd);
        v
    }

    // The transcript lives on the distro's share, which a test can't create, so these check what is recorded and
    // refused (note_event does no file I/O; the copy comes later and reads the stored path).
    #[test]
    fn note_event_translates_a_wsl_transcript_and_cwd() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let linux = format!("/home/u/.claude/projects/-home-u-proj/{ID}.jsonl");
        let meta = history
            .note_event(
                "claude",
                "t1",
                None,
                &wsl_body(ID, &linux, "/home/u/proj"),
                1000,
                Some("Ubuntu"),
            )
            .unwrap();
        let unc = format!(r"\\wsl.localhost\Ubuntu\home\u\.claude\projects\-home-u-proj\{ID}.jsonl");
        assert_eq!(meta.transcript_path, unc);
        assert_eq!(meta.cwd, r"\\wsl.localhost\Ubuntu\home\u\proj");
        assert_eq!(meta.distro.as_deref(), Some("Ubuntu"));
        // The sidecar and the index row carry the translated paths; only the sidecar keeps the distro.
        let stored = crate::history::archive::read_meta(home.path(), "claude", ID)
            .unwrap()
            .unwrap();
        assert_eq!(stored, meta);
        let row = history.latest_for_tab("t1").unwrap();
        assert_eq!((row.transcript_path, row.cwd), (meta.transcript_path, meta.cwd));

        // A folder under /mnt/<drive> is that drive's own folder.
        let mnt = format!("/mnt/c/Users/me/.claude/projects/p/{ID}.jsonl");
        let other = "00000000-0000-4000-8000-000000000002";
        let drive = history
            .note_event(
                "claude",
                "t2",
                None,
                &wsl_body(other, &mnt.replace(ID, other), "/mnt/c/Users/me/proj"),
                2000,
                Some("Ubuntu"),
            )
            .unwrap();
        assert_eq!(drive.cwd, r"C:\Users\me\proj");
        assert!(drive.transcript_path.starts_with(r"C:\Users\me\.claude"));

        // Codex and Antigravity bodies go the same way (their own rules still apply).
        let rollout =
            "/home/u/.codex/sessions/2026/10/31/rollout-2026-10-31T10-00-00-00000000-0000-4000-8000-000000000003.jsonl";
        let mut codex = wsl_body("00000000-0000-4000-8000-000000000003", rollout, "/home/u/proj");
        codex["hook_event_name"] = json!("SessionStart");
        // A start is linked and asks for no copy.
        assert_eq!(
            history.note_event("codex", "t3", None, &codex, 3000, Some("Ubuntu")),
            None
        );
        let unc_rollout = r"\\wsl.localhost\Ubuntu\home\u\.codex\sessions\2026\10\31\rollout-2026-10-31T10-00-00-00000000-0000-4000-8000-000000000003.jsonl";
        let row = history.latest_for_tab_of("t3", "codex").unwrap();
        assert_eq!(row.transcript_path, unc_rollout);
        // A turn end asks for a copy that reads the share path, in the distro the tab runs in (the decision 11 check
        // for Codex in a WSL tab). `note_event` makes no file call, so the distro's name is safe here.
        codex["hook_event_name"] = json!("Stop");
        let stop = history
            .note_event("codex", "t3", None, &codex, 3500, Some("Ubuntu"))
            .expect("a Codex Stop in a WSL tab asks for a copy");
        assert_eq!(stop.transcript_path, unc_rollout);
        assert_eq!(stop.distro.as_deref(), Some("Ubuntu"));
    }

    #[test]
    fn note_event_records_nothing_for_a_wsl_path_it_cannot_trust() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let good = format!("/home/u/.claude/projects/p/{ID}.jsonl");
        let bad_transcripts = [
            // Won't translate: a `..`, a relative path, no file name for this session.
            format!("/home/u/../../etc/{ID}.jsonl"),
            format!("home/u/.claude/projects/p/{ID}.jsonl"),
            "/home/u/.claude/projects/p/other.jsonl".to_string(),
            // Already Windows paths: only this distro's share is a place for them.
            format!(r"\\wsl.localhost\Debian\home\u\{ID}.jsonl"),
            format!(r"\\server\share\{ID}.jsonl"),
            format!(r"\\wsl.localhost\Ubuntu\..\x\{ID}.jsonl"),
            format!(r"\\?\UNC\wsl.localhost\Ubuntu\home\{ID}.jsonl"),
        ];
        for transcript in &bad_transcripts {
            let body = wsl_body(ID, transcript, "/home/u/proj");
            assert_eq!(
                history.note_event("claude", "t1", None, &body, 1000, Some("Ubuntu")),
                None,
                "{transcript}"
            );
        }
        // A folder that won't translate drops the event too.
        let body = wsl_body(ID, &good, "/home/u/../x");
        assert_eq!(
            history.note_event("claude", "t1", None, &body, 1000, Some("Ubuntu")),
            None
        );
        // A distro that can't sit in a path translates nothing.
        let body = wsl_body(ID, &good, "/home/u/proj");
        assert_eq!(
            history.note_event("claude", "t1", None, &body, 1000, Some(r"a\b")),
            None
        );
        assert_eq!(history.latest_for_tab("t1"), None);
        assert!(!sidecar(home.path(), ID).exists());
    }

    #[test]
    fn hostile_body_writes_nothing() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());

        let mut bad_id = body(STOP, home.path(), ID);
        bad_id["session_id"] = json!("../../x");
        bad_id["transcript_path"] = json!(home.path().join("../../x.jsonl").to_string_lossy());
        let mut unc = body(STOP, home.path(), ID);
        unc["transcript_path"] = json!(format!(r"\\host\share\{ID}.jsonl"));
        let mut device = body(STOP, home.path(), ID);
        device["transcript_path"] = json!(format!(r"\\?\C:\x\{ID}.jsonl"));
        let mut other_name = body(STOP, home.path(), ID);
        other_name["transcript_path"] = json!(home.path().join("other.jsonl").to_string_lossy());
        let mut no_cwd = body(STOP, home.path(), ID);
        no_cwd.as_object_mut().unwrap().remove("cwd");

        for hostile in [bad_id, unc, device, other_name, no_cwd] {
            assert_eq!(history.note_event("claude", "t1", None, &hostile, 1000, None), None);
        }
        assert_eq!(history.latest_for_tab("t1"), None);
        let archive = paths::archive_dir(home.path(), "claude");
        let files = std::fs::read_dir(archive).map(|d| d.count()).unwrap_or(0);
        assert_eq!(files, 0);
    }

    const CODEX_START: &str = include_str!("../../tests/fixtures/codex/hooks/0.163.0/SessionStart.json");
    const CODEX_END: &str = include_str!("../../tests/fixtures/codex/hooks/0.163.0/SessionEnd.json");

    /// A Codex fixture pointed at a rollout named as Codex names it, under `dir`.
    fn codex_body(fixture: &str, dir: &Path, id: &str) -> Value {
        let mut v: Value = serde_json::from_str(fixture).unwrap();
        v["session_id"] = json!(id);
        v["transcript_path"] = json!(
            dir.join("sessions")
                .join(format!("rollout-2026-10-24T19-31-03-{id}.jsonl"))
                .to_string_lossy()
        );
        v["cwd"] = json!(dir.to_string_lossy());
        v
    }

    #[test]
    fn a_codex_start_in_a_tab_records_the_tab() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let body = codex_body(CODEX_START, home.path(), ID);
        assert_eq!(
            history.note_event("codex", "t1", Some("t1-1000.cast"), &body, 1000, None),
            None
        );
        let row = history.get("codex", ID).unwrap().unwrap();
        assert_eq!((row.tab_id.as_str(), row.client), ("t1", Client::Marshell));
        assert_eq!(row.started_ms, 1000);
        let (_, side) = crate::history::archive::archive_paths(home.path(), "codex", ID);
        let meta = crate::history::archive::read_meta(home.path(), "codex", ID)
            .unwrap()
            .unwrap();
        assert!(side.exists());
        assert_eq!(
            (meta.agent.as_str(), meta.tab_id.as_str(), meta.client),
            ("codex", "t1", Client::Marshell)
        );
        assert_eq!(meta.recordings.len(), 1);
        assert_eq!(history.latest_for_tab("t1").unwrap().session_id, ID);
    }

    #[test]
    fn a_codex_rollout_path_with_the_wrong_name_is_ignored() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let mut body = codex_body(CODEX_START, home.path(), ID);
        for path in [
            home.path().join("sessions").join("notes.txt"),
            home.path().join("sessions").join(format!("{ID}.json")),
        ] {
            body["transcript_path"] = json!(path.to_string_lossy());
            assert_eq!(history.note_event("codex", "t1", None, &body, 1000, None), None);
        }
        body["transcript_path"] = json!("sessions/rollout-x.jsonl");
        assert_eq!(history.note_event("codex", "t1", None, &body, 1000, None), None);
        assert!(history.get("codex", ID).unwrap().is_none());
        assert!(!sidecar(home.path(), ID).exists());
        let (_, side) = crate::history::archive::archive_paths(home.path(), "codex", ID);
        assert!(!side.exists());
    }

    #[test]
    fn a_codex_session_with_only_session_end_is_linked() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let body = codex_body(CODEX_END, home.path(), ID);
        // The session end is a copy event, so it asks for the copy and names the tab and the rollout.
        let meta = history
            .note_event("codex", "t1", None, &body, 5000, None)
            .expect("a Codex session end asks for a copy");
        assert_eq!(meta.tab_id, "t1");
        assert_eq!(meta.transcript_path, body["transcript_path"].as_str().unwrap());
        let row = history.get("codex", ID).unwrap().unwrap();
        assert_eq!((row.tab_id.as_str(), row.client), ("t1", Client::Marshell));
        let stored = crate::history::archive::read_meta(home.path(), "codex", ID)
            .unwrap()
            .unwrap();
        assert_eq!(stored.tab_id, "t1");
    }

    #[test]
    fn a_codex_turn_end_moves_the_row_and_keeps_its_start() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        history.note_event(
            "codex",
            "t1",
            None,
            &codex_body(CODEX_START, home.path(), ID),
            1000,
            None,
        );
        let before = history.get("codex", ID).unwrap().unwrap();
        assert_eq!((before.started_ms, before.updated_ms), (1000, 1000));
        assert!(
            history
                .note_event("codex", "t1", None, &codex_body(CODEX_END, home.path(), ID), 9000, None)
                .is_some()
        );
        let row = history.get("codex", ID).unwrap().unwrap();
        assert_eq!((row.started_ms, row.updated_ms), (1000, 9000));
        assert_eq!(row.previous_in_tab, before.previous_in_tab);
        // An event that is not a copy event writes nothing and asks for nothing.
        let (_, side) = crate::history::archive::archive_paths(home.path(), "codex", ID);
        let bytes = std::fs::read(&side).unwrap();
        let mut tool = codex_body(CODEX_START, home.path(), ID);
        tool["hook_event_name"] = json!("PostToolUse");
        assert_eq!(history.note_event("codex", "t1", None, &tool, 9500, None), None);
        assert_eq!(std::fs::read(&side).unwrap(), bytes);
        assert_eq!(history.get("codex", ID).unwrap().unwrap().updated_ms, 9000);
    }

    const AGY_PRE: &str = include_str!("../../tests/fixtures/antigravity/hooks/1.4.7/PreInvocation.json");
    const AGY_START: &str = include_str!("../../tests/fixtures/antigravity/hooks/1.4.7/SessionStart.json");
    const AGY_ID_2: &str = "00000000-0000-4000-8000-000000000002";

    /// agy's hook body as the bridge posts it: the fixture plus the event name from `--event`, with the
    /// transcript where agy keeps it under `dir`.
    fn agy_body(fixture: &str, event: &str, dir: &Path, id: &str) -> Value {
        let mut v: Value = serde_json::from_str(fixture).unwrap();
        v["hook_event_name"] = json!(event);
        v["conversationId"] = json!(id);
        v["transcriptPath"] = json!(
            dir.join("antigravity-cli")
                .join("brain")
                .join(id)
                .join(".system_generated")
                .join("logs")
                .join("transcript_full.jsonl")
                .to_string_lossy()
        );
        v
    }

    /// A history whose registry has tab `t1`, started in `cwd`.
    fn agy_history(home: &Path, cwd: &str) -> History {
        let registry = Arc::new(Registry::new());
        registry.reserve(
            "t1",
            crate::registry::Relaunch {
                elevated: false,
                profile_id: "pwsh".into(),
                agent: Some("antigravity".into()),
                cwd: cwd.into(),
                mode: None,
                name: "agy".into(),
                preset: None,
            },
        );
        History::open(home).with_registry(registry)
    }

    #[test]
    fn an_antigravity_event_links_its_conversation_to_the_tab() {
        let home = tempfile::tempdir().unwrap();
        let history = agy_history(home.path(), "C:/work/app");
        let body = agy_body(AGY_PRE, "PreInvocation", home.path(), ID);
        assert_eq!(
            history.note_event("antigravity", "t1", Some("t1-1000.cast"), &body, 1000, None),
            None
        );
        let row = history.get("antigravity", ID).unwrap().unwrap();
        // The folder is the tab's: the fixture's workspacePaths is empty.
        assert_eq!(
            (row.tab_id.as_str(), row.cwd.as_str(), row.client),
            ("t1", "C:/work/app", Client::Marshell)
        );
        assert_eq!(row.transcript_path, body["transcriptPath"].as_str().unwrap());
        assert_eq!((row.started_ms, row.updated_ms), (1000, 1000));
        assert_eq!(history.latest_for_tab_of("t1", "antigravity").unwrap().session_id, ID);
        // Claude's lookup doesn't see it.
        assert_eq!(history.latest_for_tab_of("t1", "claude"), None);
        let meta = crate::history::archive::read_meta(home.path(), "antigravity", ID)
            .unwrap()
            .unwrap();
        assert_eq!((meta.agent.as_str(), meta.tab_id.as_str()), ("antigravity", "t1"));
        assert_eq!(meta.recordings.len(), 1);
        // Any event that names the conversation links it, `SessionStart` too.
        let other = agy_body(AGY_START, "SessionStart", home.path(), AGY_ID_2);
        assert_eq!(history.note_event("antigravity", "t1", None, &other, 2000, None), None);
        assert!(history.get("antigravity", AGY_ID_2).unwrap().is_some());
    }

    #[test]
    fn a_later_conversation_in_the_tab_replaces_the_earlier() {
        let home = tempfile::tempdir().unwrap();
        let history = agy_history(home.path(), "C:/work/app");
        let first = agy_body(AGY_PRE, "PreInvocation", home.path(), ID);
        let second = agy_body(AGY_PRE, "PreInvocation", home.path(), AGY_ID_2);
        history.note_event("antigravity", "t1", None, &first, 1000, None);
        history.note_event("antigravity", "t1", None, &second, 2000, None);
        let latest = history.latest_for_tab_of("t1", "antigravity").unwrap();
        assert_eq!(latest.session_id, AGY_ID_2);
        assert_eq!(latest.previous_in_tab.as_deref(), Some(ID));
        // Another event of the first one in the same tab makes it the tab's latest again.
        history.note_event("antigravity", "t1", None, &first, 3000, None);
        assert_eq!(history.latest_for_tab_of("t1", "antigravity").unwrap().session_id, ID);
    }

    /// A recognised harness's hook events link no session and ask for no copy, Qwen Code's and Copilot CLI's included
    /// (an older Marshell linked theirs): History keeps no row of one.
    #[test]
    fn a_recognised_harness_event_links_nothing() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let chat = home
            .path()
            .join(".qwen/projects/c--work-app/chats")
            .join(format!("{ID}.jsonl"));
        let log = home.path().join(".copilot/session-state").join(ID).join("events.jsonl");
        for (agent, event, path) in [
            ("qwen", "Stop", &chat),
            ("qwen", "SessionStart", &chat),
            ("copilot", "agentStop", &log),
            ("copilot", "sessionStart", &log),
            ("cursor", "Stop", &chat),
        ] {
            let body = json!({
                "hook_event_name": event, "session_id": ID, "sessionId": ID,
                "transcript_path": path.to_string_lossy(), "cwd": home.path().to_string_lossy(),
            });
            assert_eq!(
                history.note_event(agent, "t1", Some("t1-1000.cast"), &body, 1000, None),
                None,
                "{agent} {event}"
            );
            assert!(history.get(agent, ID).unwrap().is_none(), "{agent}");
            assert_eq!(history.latest_for_tab_of("t1", agent), None, "{agent}");
        }
    }

    /// The hook body `agent`'s CLI posts for `event` in tab `t1`, for a session whose transcript is under `dir`.
    fn turn_body(agent: &str, event: &str, dir: &Path, id: &str) -> Value {
        let mut body = match agent {
            "claude" => body(STOP, dir, id),
            "codex" => codex_body(CODEX_END, dir, id),
            "antigravity" => agy_body(AGY_PRE, event, dir, id),
            other => panic!("no body for {other}"),
        };
        if agent != "antigravity" {
            body["hook_event_name"] = json!(event);
        }
        body
    }

    #[test]
    fn each_cli_asks_for_a_copy_at_its_own_turn_and_session_ends() {
        let table: &[(&str, &str, bool)] = &[
            ("claude", "Stop", true),
            ("claude", "StopFailure", true),
            ("claude", "SessionEnd", true),
            ("codex", "Stop", true),
            ("codex", "Interrupt", true),
            ("codex", "SessionEnd", true),
            ("codex", "SessionStart", false),
            ("codex", "UserPromptSubmit", false),
            ("codex", "PostToolUse", false),
            ("codex", "StopFailure", false),
            ("antigravity", "Stop", false),
            ("antigravity", "PostInvocation", false),
            ("other", "Stop", false),
            // The table itself, without a body.
            ("claude", "SessionStart", false),
            ("codex", "agentStop", false),
        ];
        for &(agent, event, expected) in table {
            assert_eq!(
                crate::history::copy_event(agent, event),
                expected,
                "copy_event {agent} {event}"
            );
        }
        for &(agent, event, expected) in table.iter().filter(|(agent, ..)| *agent != "other") {
            let home = tempfile::tempdir().unwrap();
            // A registry that knows tab t1, for Antigravity's folder.
            let history = agy_history(home.path(), "C:/work/app");
            let at = turn_body(agent, event, home.path(), ID);
            let asked = history.note_event(agent, "t1", None, &at, 1000, None).is_some();
            assert_eq!(asked, expected, "note_event {agent} {event}");
        }
    }

    // Codex's own transcript, as its fixture has it.
    const CODEX_TUI: &str = include_str!("../../tests/fixtures/codex/tui.jsonl");

    /// `(agent, session id, fixture text, turn-end event)` for each CLI, beside Claude Code, whose tab conversations
    /// are copied when a turn ends.
    const TAB_CLIS: [(&str, &str, &str, &str); 1] =
        [("codex", "00000000-0000-4000-8000-0000000000c1", CODEX_TUI, "Stop")];

    /// The turn-end body of `agent`'s session `id`, with `text` written where the body names its transcript.
    fn written_turn_end(agent: &str, event: &str, src: &Path, id: &str, text: &str) -> (Value, PathBuf) {
        let body = turn_body(agent, event, src, id);
        let path = PathBuf::from(body["transcript_path"].as_str().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        (body, path)
    }

    #[tokio::test]
    async fn a_tab_copy_fills_the_row_for_codex() {
        for (agent, id, text, event) in TAB_CLIS {
            let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let history = Arc::new(History::open(home.path()));
            history.set_settle(Duration::from_millis(10));
            let (body, _) = written_turn_end(agent, event, src.path(), id, text);
            let meta = history
                .note_event(agent, "t1", Some("t1-1000.cast"), &body, 1000, None)
                .unwrap_or_else(|| panic!("{agent} {event} asks for a copy"));
            schedule_copy(history.clone(), meta);
            idle(&history).await;

            let (archive, _) = crate::history::archive::archive_paths(home.path(), agent, id);
            assert!(archive.exists(), "{agent}: no archive file");
            assert_eq!(
                crate::history::archive::read_archive(home.path(), agent, id)
                    .unwrap()
                    .unwrap(),
                text,
                "{agent}: the copy differs from its source"
            );
            let entry = history.entry(agent, id).unwrap().unwrap();
            assert!(!entry.title.is_empty(), "{agent}: no title");
            assert!(entry.turns > 0, "{agent}: no turns");
        }
    }

    #[tokio::test]
    async fn a_second_turn_end_replaces_the_copy() {
        for (agent, id, text, event) in TAB_CLIS {
            let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let history = Arc::new(History::open(home.path()));
            history.set_settle(Duration::from_millis(10));
            let (body, path) = written_turn_end(agent, event, src.path(), id, text);
            schedule_copy(
                history.clone(),
                history.note_event(agent, "t1", None, &body, 1000, None).unwrap(),
            );
            idle(&history).await;

            // The CLI writes more after the first copy was taken; the next turn end copies the whole file again.
            let grown = format!("{text}{}\n", text.lines().last().unwrap());
            std::fs::write(&path, &grown).unwrap();
            schedule_copy(
                history.clone(),
                history.note_event(agent, "t1", None, &body, 2000, None).unwrap(),
            );
            idle(&history).await;
            assert_eq!(
                crate::history::archive::read_archive(home.path(), agent, id)
                    .unwrap()
                    .unwrap(),
                grown,
                "{agent}"
            );
        }
    }

    #[test]
    fn a_wsl_tab_copy_keeps_its_distro() {
        // The share can't exist in a test, and `copy_transcript` reads the path as it is: a local file stands in.
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (_, id, text, event) = TAB_CLIS[0];
        let (body, _) = written_turn_end("codex", event, src.path(), id, text);
        // The row the hook left (linked by its first event), whatever that event asks for.
        let history = History::open(home.path());
        history.note_event("codex", "t1", None, &body, 1000, None);
        let mut meta = history.get("codex", id).unwrap().unwrap();
        meta.distro = Some("Ubuntu".into());
        crate::history::archive::copy_transcript(home.path(), &meta).unwrap();
        let stored = crate::history::archive::read_meta(home.path(), "codex", id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.distro.as_deref(), Some("Ubuntu"));
    }

    #[test]
    fn an_antigravity_event_of_a_tab_the_registry_does_not_know_is_ignored() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path()).with_registry(Arc::new(Registry::new()));
        let body = agy_body(AGY_PRE, "PreInvocation", home.path(), ID);
        assert_eq!(history.note_event("antigravity", "t1", None, &body, 1000, None), None);
        assert!(history.get("antigravity", ID).unwrap().is_none());
    }

    #[test]
    fn an_antigravity_event_with_a_hostile_path_or_id_is_ignored() {
        let home = tempfile::tempdir().unwrap();
        let history = agy_history(home.path(), "C:/work/app");
        let mut outside = agy_body(AGY_PRE, "PreInvocation", home.path(), ID);
        outside["transcriptPath"] = json!(home.path().join("notes.jsonl").to_string_lossy());
        let bad_id = agy_body(AGY_PRE, "PreInvocation", home.path(), "../x");
        for hostile in [outside, bad_id] {
            assert_eq!(
                history.note_event("antigravity", "t1", None, &hostile, 1000, None),
                None
            );
        }
        assert_eq!(history.latest_for_tab_of("t1", "antigravity"), None);
    }

    /// Every file under `dir`, read as bytes, holds none of `needle`.
    fn assert_no_file_holds(dir: &Path, needle: &str) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                assert_no_file_holds(&path, needle);
            } else if let Ok(bytes) = std::fs::read(&path) {
                let hit = bytes.windows(needle.len()).any(|w| w == needle.as_bytes());
                assert!(!hit, "{} holds the prompt text", path.display());
            }
        }
    }

    #[test]
    fn the_last_user_input_is_not_kept() {
        let home = tempfile::tempdir().unwrap();
        let history = agy_history(home.path(), "C:/work/app");
        let body = agy_body(AGY_PRE, "PreInvocation", home.path(), ID);
        let typed = body["lastUserInput"].as_str().unwrap().to_string();
        assert!(!typed.is_empty());
        history.note_event("antigravity", "t1", None, &body, 1000, None);
        let row = history.get("antigravity", ID).unwrap().unwrap();
        assert!(!format!("{row:?}").contains(&typed));
        assert_no_file_holds(home.path(), &typed);
    }

    #[test]
    fn history_lists_no_antigravity_rows() {
        let home = tempfile::tempdir().unwrap();
        let history = agy_history(home.path(), "C:/work/app");
        history.note_event(
            "antigravity",
            "t1",
            None,
            &agy_body(AGY_PRE, "PreInvocation", home.path(), ID),
            1000,
            None,
        );
        assert!(history.get("antigravity", ID).unwrap().is_some());
        for agent in [None, Some("antigravity".to_string())] {
            let query = HistoryQuery {
                agent,
                headless: Some(true),
                archived: Some(true),
                ..Default::default()
            };
            assert!(history.list(&query).unwrap().is_empty());
            assert!(history.bookmarks(&query).unwrap().is_empty());
        }
    }

    const TOOLS: &str = include_str!("../../tests/fixtures/claude/transcripts/2.1.309/tools.jsonl");

    /// A transcript at `<dir>/<id>.jsonl` and the Stop event that asks for its copy.
    fn stopped(history: &History, dir: &Path, id: &str, text: &str, at_ms: u64) -> SessionMeta {
        std::fs::write(dir.join(format!("{id}.jsonl")), text).unwrap();
        history
            .note_event("claude", "t1", None, &body(STOP, dir, id), at_ms, None)
            .unwrap()
    }

    /// Waits for every copy to end, up to 30 s: a busy runner can be slow, while a copy that never ends says so in the
    /// failure, with the sessions still copying and which of them has a follow-up copy queued.
    async fn idle(history: &History) {
        let started = Instant::now();
        while !history.is_idle() {
            if started.elapsed() >= Duration::from_secs(30) {
                let copying: Vec<(String, bool)> = history
                    .copying
                    .lock()
                    .unwrap()
                    .iter()
                    .map(|(id, queued)| (id.clone(), queued.is_some()))
                    .collect();
                panic!(
                    "copy did not finish within {:?}; still copying (session id, follow-up queued): {copying:?}",
                    started.elapsed()
                );
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test]
    async fn reindex_after_copy_makes_it_searchable() {
        let home = tempfile::tempdir().unwrap();
        let history = Arc::new(History::open(home.path()));
        history.set_settle(Duration::from_millis(20));
        let meta = stopped(&history, home.path(), ID, TOOLS, 2000);
        assert!(history.search("typo", false, false).unwrap().is_empty());

        schedule_copy(history.clone(), meta);
        idle(&history).await;

        let hits = history.search("typo", false, false).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].session_id, ID);
        assert!(hits[0].snippet.contains("\u{2}typo\u{3}"));
        let listed = history.list(&HistoryQuery::default()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0].turns, listed[0].branch.as_deref()), (1, Some("main")));
        assert!(!listed[0].limited);
    }

    #[test]
    fn a_hook_copy_asked_for_during_an_import_still_runs() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        history.set_settle(Duration::from_millis(20));
        let mut hook = stopped(&history, home.path(), ID, TOOLS, 2000);
        hook.recordings.push(RecordingLink {
            file: "t1-1.cast".into(),
            first_ms: 1,
            last_ms: 2,
        });
        // An import holds the session, and a hook asks for a copy meanwhile: schedule_copy leaves it waiting.
        history.copying.lock().unwrap().insert(ID.into(), Some(hook));
        history.finish_copying(ID);
        assert!(history.is_idle());
        let meta = crate::history::archive::read_meta(home.path(), "claude", ID)
            .unwrap()
            .unwrap();
        assert_eq!(meta.recordings.len(), 1, "the waiting hook copy was dropped");
        assert_eq!(history.search("typo", false, false).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn backfill_indexes_what_was_archived_before_and_skips_what_is_current() {
        let home = tempfile::tempdir().unwrap();
        {
            let history = History::open(home.path());
            let meta = stopped(&history, home.path(), ID, TOOLS, 2000);
            // Archived, but never indexed: as after an upgrade from schema 1.
            crate::history::archive::copy_transcript(home.path(), &meta).unwrap();
            assert!(history.search("typo", false, false).unwrap().is_empty());
        }
        let history = Arc::new(History::open(home.path()));
        history.clone().backfill().await.unwrap();
        assert_eq!(history.search("typo", false, false).unwrap().len(), 1);
        // Everything is current now: a second pass has nothing to do.
        assert!(
            history
                .index
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .stale()
                .unwrap()
                .is_empty()
        );
        history.backfill().await.unwrap();
    }

    #[test]
    fn an_unreadable_archive_leaves_the_session_listed_and_limited() {
        let home = tempfile::tempdir().unwrap();
        let history = History::open(home.path());
        let meta = stopped(&history, home.path(), ID, TOOLS, 2000);
        let (archive, _) = crate::history::archive::archive_paths(home.path(), "claude", ID);
        std::fs::write(&archive, b"not zstd").unwrap();
        history.reindex(&meta);
        let listed = history.list(&HistoryQuery::default()).unwrap();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].limited);
        assert!(history.search("typo", false, false).unwrap().is_empty());
        // Already read once: not stale again until the archive changes.
        assert!(
            history
                .index
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .stale()
                .unwrap()
                .is_empty()
        );
    }

    // The start-up pass.

    const CLAUDE_CHAT: &str = include_str!("../../tests/fixtures/claude/transcripts/2.1.309/basic.jsonl");

    /// `(agent, session id, fixture text)` of the CLIs whose tab conversations are copied.
    const PASS_CLIS: [(&str, &str, &str); 2] = [("claude", ID, CLAUDE_CHAT), ("codex", TAB_CLIS[0].1, CODEX_TUI)];

    /// Notes `agent`'s session start in tab `t1` (so a row and a sidecar exist and no copy does) and writes the
    /// transcript it names, from `text`, under `dir`.
    fn linked(history: &History, agent: &str, dir: &Path, id: &str, text: &str) -> PathBuf {
        let start = match agent {
            "claude" => body(START, dir, id),
            "codex" => codex_body(CODEX_START, dir, id),
            other => panic!("no start for {other}"),
        };
        assert_eq!(history.note_event(agent, "t1", None, &start, 1000, None), None);
        let path = PathBuf::from(start["transcript_path"].as_str().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    fn no_distro_waits(_: Instant) -> Vec<String> {
        panic!("no distro is waiting")
    }

    fn archive_file(home: &Path, agent: &str, id: &str) -> PathBuf {
        crate::history::archive::archive_paths(home, agent, id).0
    }

    #[test]
    fn the_start_up_pass_copies_a_tab_conversation_that_has_no_copy() {
        for (agent, id, text) in PASS_CLIS {
            let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
            let history = History::open(home.path());
            linked(&history, agent, src.path(), id, text);
            assert!(!archive_file(home.path(), agent, id).exists(), "{agent}");
            assert_eq!(history.copy_uncopied(&no_distro_waits), 1, "{agent}");
            assert_eq!(
                crate::history::archive::read_archive(home.path(), agent, id)
                    .unwrap()
                    .unwrap(),
                text,
                "{agent}: the copy differs from its source"
            );
            assert!(
                history.entry(agent, id).unwrap().unwrap().turns > 0,
                "{agent}: no turns"
            );
        }
    }

    #[test]
    fn it_skips_a_conversation_that_has_its_copy() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        linked(&history, "codex", src.path(), PASS_CLIS[1].1, CODEX_TUI);
        assert_eq!(history.copy_uncopied(&no_distro_waits), 1);
        let archive = archive_file(home.path(), "codex", PASS_CLIS[1].1);
        let before = std::fs::metadata(&archive).unwrap().modified().unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert_eq!(std::fs::metadata(&archive).unwrap().modified().unwrap(), before);
    }

    #[test]
    fn it_skips_a_conversation_no_tab_ran() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        // Written with no sidecar before it: `write_meta` keeps a stored tab when a writer with none comes after.
        let path = src.path().join(format!("{ID}.jsonl"));
        std::fs::write(&path, CLAUDE_CHAT).unwrap();
        let meta = SessionMeta {
            agent: "claude".into(),
            session_id: ID.into(),
            tab_id: String::new(),
            cwd: src.path().to_string_lossy().into_owned(),
            transcript_path: path.to_string_lossy().into_owned(),
            started_ms: 1000,
            updated_ms: 1000,
            previous_in_tab: None,
            recordings: vec![],
            client: Default::default(),
            preset: None,
            distro: None,
            own_agent: None,
        };
        crate::history::archive::write_meta(home.path(), &meta).unwrap();
        history.index.lock().unwrap().as_ref().unwrap().upsert(&meta).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
    }

    #[test]
    fn it_skips_antigravity() {
        let home = tempfile::tempdir().unwrap();
        let history = agy_history(home.path(), "C:/work/app");
        let body = agy_body(AGY_PRE, "PreInvocation", home.path(), ID);
        history.note_event("antigravity", "t1", None, &body, 1000, None);
        let path = PathBuf::from(body["transcriptPath"].as_str().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "{}\n").unwrap();
        assert!(
            crate::history::archive::read_meta(home.path(), "antigravity", ID)
                .unwrap()
                .is_some()
        );
        assert_eq!(history.waiting("antigravity", ID), None);
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert!(!archive_file(home.path(), "antigravity", ID).exists());
    }

    #[test]
    fn it_skips_a_transcript_that_is_gone() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        let id = PASS_CLIS[1].1;
        let path = linked(&history, "codex", src.path(), id, CODEX_TUI);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert_eq!(history.entry("codex", id).unwrap().unwrap().turns, 0);
        assert!(!archive_file(home.path(), "codex", id).exists());
    }

    #[test]
    fn the_record_is_read_again_before_the_copy() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        let id = PASS_CLIS[1].1;
        let body = codex_body(CODEX_START, src.path(), id);
        linked(&history, "codex", src.path(), id, CODEX_TUI);
        // Another tab goes on with the conversation after the pass listed it.
        history.note_event("codex", "t2", None, &body, 2000, None);
        let moved = history.waiting("codex", id).unwrap();
        assert_eq!((moved.tab_id.as_str(), moved.updated_ms), ("t2", 2000));
        assert_eq!(history.copy_uncopied(&no_distro_waits), 1);
        let stored = crate::history::archive::read_meta(home.path(), "codex", id)
            .unwrap()
            .unwrap();
        assert_eq!(stored.tab_id, "t2");
        assert_eq!(history.get("codex", id).unwrap().unwrap().tab_id, "t2");
    }

    /// A conversation recorded as run in WSL distro `distro`, whose transcript is a local file (a share can't
    /// exist in a test, and the pass must not touch one).
    fn linked_in_distro(history: &History, dir: &Path, id: &str, distro: &str) {
        let path = linked(history, "claude", dir, id, CLAUDE_CHAT);
        let meta = SessionMeta {
            distro: Some(distro.into()),
            ..history.get("claude", id).unwrap().unwrap()
        };
        assert_eq!(meta.transcript_path, path.to_string_lossy());
        crate::history::archive::write_meta(history.home(), &meta).unwrap();
    }

    #[test]
    fn it_copies_a_distro_conversation_only_while_its_distro_runs() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        linked_in_distro(&history, src.path(), ID, "Ubuntu");
        assert_eq!(history.copy_uncopied(&|_| Vec::new()), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
        assert_eq!(history.copy_uncopied(&|_| vec!["ubuntu".to_string()]), 1);
        assert!(archive_file(home.path(), "claude", ID).exists());
    }

    /// A Claude conversation run in the fake distro for `user`, whose `~/.claude` links to `dotfiles` (a dotfiles
    /// `~/.claude`), with its transcript there: the sidecar the hook left.
    fn ran_through_a_linux_link(history: &History, user: &str, dotfiles: &Path) -> serde_json::Value {
        use crate::history::follow::fake;
        let file = dotfiles
            .join("projects")
            .join(format!("-home-{user}-proj"))
            .join(format!("{ID}.jsonl"));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, CLAUDE_CHAT).unwrap();
        fake::link_to(user, dotfiles);
        let start = json!({
            "hook_event_name": "SessionStart",
            "session_id": ID,
            "transcript_path": fake::transcript(user, ID),
            "cwd": format!("/home/{user}/proj"),
        });
        history.note_event("claude", "t1", None, &start, 1000, Some(fake::DISTRO));
        json!({
            "hook_event_name": "Stop",
            "session_id": ID,
            "transcript_path": fake::transcript(user, ID),
            "cwd": format!("/home/{user}/proj"),
        })
    }

    /// The owner's rulings 2, 4 and 5 of 2026-12-11 on #437: the archive pass follows a Linux link on a WSL
    /// conversation's way (a dotfiles `~/.claude`) by asking its distro, but only while the distro runs: background work
    /// never starts one. A stopped distro is skipped unasked, and the next pass copies it.
    #[test]
    fn the_pass_follows_a_linux_link_only_while_its_distro_runs() {
        use crate::history::follow::fake;
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path()).with_links(fake::links());
        ran_through_a_linux_link(&history, "passer", &work.path().join("dotfiles"));
        assert_eq!(history.copy_uncopied(&|_| Vec::new()), 0);
        assert_eq!(fake::asked("passer"), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
        assert_eq!(history.copy_uncopied(&|_| vec![fake::DISTRO.to_string()]), 1);
        assert_eq!(fake::asked("passer"), 1);
        assert_eq!(
            crate::history::archive::read_archive(home.path(), "claude", ID)
                .unwrap()
                .unwrap(),
            CLAUDE_CHAT
        );
    }

    /// Ruling 2 of issuecomment-7630560519 on #437: background work keeps the short wait. A running distro still too
    /// slow to answer within it is skipped, with no error and nothing marked, and the next pass, once it answers in
    /// time, copies the conversation.
    #[test]
    fn background_work_tries_a_late_distro_again_on_its_next_pass() {
        use crate::history::follow::fake;
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let running = |_: Instant| vec![fake::DISTRO.to_string()];
        let history = History::open(home.path())
            .with_links(fake::slow())
            .with_running_distros(|_| vec![fake::DISTRO.to_string()]);
        ran_through_a_linux_link(&history, "late-passer", &work.path().join("dotfiles"));
        assert_eq!(history.copy_uncopied(&running), 0);
        let meta = history.get("claude", ID).unwrap().unwrap();
        assert!(matches!(history.copy_hooked(&meta), Ok(None)));
        assert_eq!(fake::asked("late-passer"), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
        // The next pass, the distro up and answering.
        let history = History::open(home.path()).with_links(fake::links());
        assert_eq!(history.copy_uncopied(&running), 1);
        assert_eq!(
            crate::history::archive::read_archive(home.path(), "claude", ID)
                .unwrap()
                .unwrap(),
            CLAUDE_CHAT
        );
    }

    /// The reviewer's Important on `22ccc67c` (#437): the copy a turn's end asks for has one deadline from its first
    /// question on, its first running-list check included, and every later check and question is told the same one.
    #[test]
    fn a_turn_end_copy_has_one_deadline_from_its_first_running_check() {
        use crate::history::follow::{DistroAsk, Links, fake};
        thread_local! {
            static TOLD: std::cell::RefCell<Vec<(&'static str, Instant)>> =
                const { std::cell::RefCell::new(Vec::new()) };
        }
        let timed = Links {
            ask: DistroAsk {
                mounts: |distro, deadline| {
                    TOLD.with_borrow_mut(|told| told.push(("mounts", deadline)));
                    (fake::links().ask.mounts)(distro, deadline)
                },
                ..fake::links().ask
            },
            ..fake::links()
        };
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path()).with_links(timed).with_running_distros(|by| {
            TOLD.with_borrow_mut(|told| told.push(("running", by)));
            // `wsl.exe -l --running` takes a while: a deadline set after it would be a later one.
            std::thread::sleep(Duration::from_millis(20));
            vec![fake::DISTRO.to_string()]
        });
        ran_through_a_linux_link(&history, "one-deadline", &work.path().join("dotfiles"));
        // The sidecar, which names the distro, so the copy checks that it runs before anything else.
        let meta = archive::read_meta(home.path(), "claude", ID).unwrap().unwrap();
        assert_eq!(meta.distro.as_deref(), Some(fake::DISTRO));
        assert!(matches!(history.copy_hooked(&meta), Ok(Some(_))));
        let told = TOLD.with_borrow(Clone::clone);
        assert_eq!(told.first().map(|(what, _)| *what), Some("running"), "{told:?}");
        assert!(told.iter().any(|(what, _)| *what == "mounts"), "{told:?}");
        assert!(told.iter().all(|(_, by)| *by == told[0].1), "{told:?}");
    }

    /// The lead's follow-up round on #437: background work has one budget per pass for each conversation it follows,
    /// Codex's `.zst` retry included, which runs `follow` a second time: both are given the same deadline.
    #[test]
    fn the_pass_gives_a_conversation_one_deadline_across_its_zst_retry() {
        use crate::history::follow::{DistroAsk, Links, fake};
        thread_local! {
            static DEADLINES: std::cell::RefCell<Vec<Instant>> = const { std::cell::RefCell::new(Vec::new()) };
        }
        let timed = Links {
            ask: DistroAsk {
                mounts: |distro, deadline| {
                    DEADLINES.with_borrow_mut(|given| given.push(deadline));
                    (fake::links().ask.mounts)(distro, deadline)
                },
                ..fake::links().ask
            },
            ..fake::links()
        };
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path()).with_links(timed);
        let (user, id) = ("zst-passer", PASS_CLIS[1].1);
        let dotfiles = work.path().join("dotfiles");
        // The rollout Codex compressed where it lay, reached through the user's `~/.claude` link.
        let rollout = format!("rollout-2026-10-24T19-31-03-{id}.jsonl");
        std::fs::create_dir_all(dotfiles.join("sessions")).unwrap();
        std::fs::write(
            dotfiles.join("sessions").join(format!("{rollout}.zst")),
            zstd::encode_all(CODEX_TUI.as_bytes(), 3).unwrap(),
        )
        .unwrap();
        fake::link_to(user, &dotfiles);
        let mut start: Value = serde_json::from_str(CODEX_START).unwrap();
        start["session_id"] = json!(id);
        start["transcript_path"] = json!(format!("/home/{user}/.claude/sessions/{rollout}"));
        start["cwd"] = json!(format!("/home/{user}/proj"));
        history.note_event("codex", "t1", None, &start, 1000, Some(fake::DISTRO));
        assert_eq!(history.copy_uncopied(&|_| vec![fake::DISTRO.to_string()]), 1);
        let given = DEADLINES.with_borrow(Clone::clone);
        assert_eq!(given.len(), 2, "{given:?}");
        assert_eq!(given[0], given[1]);
    }

    /// Whether the fake distro of `a_turn_end_copy_follows_a_linux_link_only_while_its_distro_runs` runs.
    static HOOKED_DISTRO_UP: AtomicBool = AtomicBool::new(false);

    fn hooked_distro_running(_: Instant) -> Vec<String> {
        if HOOKED_DISTRO_UP.load(Ordering::SeqCst) {
            vec![crate::history::follow::fake::DISTRO.to_string()]
        } else {
            Vec::new()
        }
    }

    /// Rulings 2, 4 and 5 of 2026-12-11 on #437, for the copy a turn's end asks for: it skips a WSL conversation whose
    /// distro doesn't run (reading its share would start it), and follows a Linux link on the way while it does.
    #[tokio::test]
    async fn a_turn_end_copy_follows_a_linux_link_only_while_its_distro_runs() {
        use crate::history::follow::fake;
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = Arc::new(
            History::open(home.path())
                .with_links(fake::links())
                .with_running_distros(hooked_distro_running),
        );
        history.set_settle(Duration::from_millis(10));
        let stop = ran_through_a_linux_link(&history, "hooker", &work.path().join("dotfiles"));
        let meta = || history.get("claude", ID).unwrap().unwrap();
        schedule_copy(history.clone(), meta());
        idle(&history).await;
        assert_eq!(fake::asked("hooker"), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
        HOOKED_DISTRO_UP.store(true, Ordering::SeqCst);
        history.note_event("claude", "t1", None, &stop, 2000, Some(fake::DISTRO));
        schedule_copy(history.clone(), meta());
        idle(&history).await;
        assert_eq!(fake::asked("hooker"), 1);
        assert_eq!(
            crate::history::archive::read_archive(home.path(), "claude", ID)
                .unwrap()
                .unwrap(),
            CLAUDE_CHAT
        );
    }

    /// Ruling 4 of 2026-12-11 on #437: the archive pass checks that a distro runs right before each question it asks it
    /// (and before it reads its share), never from the list it took for the pass. A distro that stopped since is asked
    /// nothing, and the next pass tries again.
    #[test]
    fn the_pass_never_asks_a_distro_that_stopped_since_it_was_listed() {
        use crate::history::follow::fake;
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path()).with_links(fake::links());
        ran_through_a_linux_link(&history, "stopper", &work.path().join("dotfiles"));
        let listed = std::cell::Cell::new(0);
        let runs_once = |_: Instant| {
            listed.set(listed.get() + 1);
            if listed.get() == 1 {
                vec![fake::DISTRO.to_string()]
            } else {
                Vec::new()
            }
        };
        assert_eq!(history.copy_uncopied(&runs_once), 0);
        assert_eq!(fake::asked("stopper"), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
    }

    /// Whether the fake distro of `a_turn_end_copy_never_asks_a_distro_that_stopped_since_it_was_listed` has been
    /// listed running once already.
    static LISTED_ONCE: AtomicBool = AtomicBool::new(false);

    fn running_once(_: Instant) -> Vec<String> {
        if LISTED_ONCE.swap(true, Ordering::SeqCst) {
            Vec::new()
        } else {
            vec![crate::history::follow::fake::DISTRO.to_string()]
        }
    }

    /// Ruling 4 for the copy a turn's end asks for: the distro is listed again right before each question, not once per
    /// copy.
    #[tokio::test]
    async fn a_turn_end_copy_never_asks_a_distro_that_stopped_since_it_was_listed() {
        use crate::history::follow::fake;
        let (home, work) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = Arc::new(
            History::open(home.path())
                .with_links(fake::links())
                .with_running_distros(running_once),
        );
        history.set_settle(Duration::from_millis(10));
        ran_through_a_linux_link(&history, "stopped-hooker", &work.path().join("dotfiles"));
        schedule_copy(history.clone(), history.get("claude", ID).unwrap().unwrap());
        idle(&history).await;
        assert!(LISTED_ONCE.load(Ordering::SeqCst));
        assert_eq!(fake::asked("stopped-hooker"), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
    }

    #[test]
    fn it_asks_for_the_running_distros_once() {
        const B: &str = "00000000-0000-4000-8000-000000000002";
        const C: &str = "00000000-0000-4000-8000-000000000003";
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        linked_in_distro(&history, src.path(), ID, "Ubuntu");
        linked_in_distro(&history, src.path(), B, "Debian");
        linked(&history, "claude", src.path(), C, CLAUDE_CHAT);
        let asked = std::cell::Cell::new(0);
        let copied = history.copy_uncopied(&|_| {
            asked.set(asked.get() + 1);
            vec!["Ubuntu".to_string()]
        });
        assert_eq!((copied, asked.get()), (2, 1));
    }

    #[test]
    fn it_reads_a_codex_rollout_that_was_compressed_where_it_lay() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        let id = PASS_CLIS[1].1;
        let path = linked(&history, "codex", src.path(), id, CODEX_TUI);
        std::fs::remove_file(&path).unwrap();
        let mut zst = path.into_os_string();
        zst.push(".zst");
        std::fs::write(&zst, zstd::encode_all(CODEX_TUI.as_bytes(), 3).unwrap()).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 1);
        assert_eq!(
            crate::history::archive::read_archive(home.path(), "codex", id)
                .unwrap()
                .unwrap(),
            CODEX_TUI
        );
    }

    /// The archive pass runs with no click on paths hooks reported: it looks for the transcript, or a Codex rollout's
    /// `.zst`, only after the links on its way pass the file guard, so a folder that links to `\\host\share` never makes
    /// Windows connect to that host (ADR 0008). The chain here is one the guard refuses that Windows follows to a local
    /// folder. The source choice is asked directly: `read_source` refuses the same path too, so a pass that made no
    /// copy could not show which check stopped it.
    #[cfg(windows)]
    #[test]
    fn the_pass_never_looks_for_a_transcript_through_a_link_the_guard_refuses() {
        let (plain, chained) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let refused = crate::history::refused_link_chain(chained.path());
        for dir in [plain.path(), refused.as_path()] {
            std::fs::write(dir.join("a.jsonl"), CLAUDE_CHAT).unwrap();
            std::fs::write(dir.join("b.jsonl.zst"), b"").unwrap();
        }
        // The pass's own walk, the file guard's, asking no distro.
        let real = |p: &Path| {
            use super::super::follow::{Caller, Links, SHORT_WAIT, follow};
            follow(
                p,
                &Links::DEFAULT,
                Instant::now() + SHORT_WAIT,
                Caller::Quiet(&|_, _| false),
            )
            .ok()
        };
        // In a plain folder both are found; Windows follows the chain, so without the guard they would be there too.
        assert_eq!(
            pass_source("claude", &plain.path().join("a.jsonl"), &real),
            Some(plain.path().join("a.jsonl"))
        );
        assert_eq!(
            pass_source("codex", &plain.path().join("b.jsonl"), &real),
            Some(plain.path().join("b.jsonl.zst"))
        );
        assert!(refused.join("a.jsonl").is_file() && refused.join("b.jsonl.zst").is_file());
        assert_eq!(pass_source("claude", &refused.join("a.jsonl"), &real), None);
        assert_eq!(pass_source("codex", &refused.join("b.jsonl"), &real), None);

        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        let path = linked(&history, "claude", src.path(), ID, CLAUDE_CHAT);
        let mut meta = history.get("claude", ID).unwrap().unwrap();
        meta.transcript_path = refused.join(path.file_name().unwrap()).to_string_lossy().into_owned();
        std::fs::write(&meta.transcript_path, CLAUDE_CHAT).unwrap();
        crate::history::archive::write_meta(home.path(), &meta).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
    }

    #[test]
    fn it_stops_when_a_flush_has_started() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        linked(&history, "claude", src.path(), ID, CLAUDE_CHAT);
        history.flush(Duration::ZERO);
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
    }

    #[test]
    fn a_deleted_copy_is_not_brought_back() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        linked(&history, "claude", src.path(), ID, CLAUDE_CHAT);
        let old = history.get("claude", ID).unwrap().unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 1);
        history.delete_copy("claude", ID).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
        // A delete whose sidecar removal failed leaves the old record behind.
        crate::history::archive::write_meta(home.path(), &old).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 0);
        assert!(!archive_file(home.path(), "claude", ID).exists());
    }

    #[test]
    fn a_conversation_run_again_after_its_delete_is_copied() {
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let history = History::open(home.path());
        linked(&history, "claude", src.path(), ID, CLAUDE_CHAT);
        let old = history.get("claude", ID).unwrap().unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 1);
        history.delete_copy("claude", ID).unwrap();
        let deleted_at = crate::history::archive::deleted_at(home.path(), "claude", ID).unwrap();
        let again = SessionMeta {
            updated_ms: deleted_at + 1000,
            ..old
        };
        crate::history::archive::write_meta(home.path(), &again).unwrap();
        assert_eq!(history.copy_uncopied(&no_distro_waits), 1);
        assert!(archive_file(home.path(), "claude", ID).exists());
    }

    #[tokio::test]
    async fn catch_up_copies_and_then_indexes() {
        const B: &str = "00000000-0000-4000-8000-000000000002";
        let (home, src) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        {
            // An archive the index hasn't read, as after an upgrade.
            let history = History::open(home.path());
            let meta = stopped(&history, src.path(), B, TOOLS, 2000);
            crate::history::archive::copy_transcript(home.path(), &meta).unwrap();
        }
        let history = Arc::new(History::open(home.path()));
        linked(&history, "claude", src.path(), ID, CLAUDE_CHAT);
        history.clone().catch_up(|_| Vec::new()).await.unwrap();
        for id in [ID, B] {
            assert!(history.entry("claude", id).unwrap().unwrap().turns > 0, "{id}");
        }
    }
}
