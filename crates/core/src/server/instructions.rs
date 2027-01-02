//! The instruction library's routes (slice 8a): what the Instructions page shows, and its saves, Review, deletes and
//! copy fixes. Every route sits behind the bearer token. No request names a path to write: a doc is named by its scope,
//! project and name, and a copy by those with its CLI and distro. The files are written by the config service, as the
//! person's own change, so nothing is recorded in `managed.json`. A stopped distro is never read.

use super::AppState;
use super::agents::found_agents;
use crate::agents::codex::library::{Trust, project_trust, user_sets_developer_instructions};
use crate::config::managed::{self, ManagedEntry};
use crate::config::service::ApplyError;
use crate::instructions::copy::{Disk, first_marker, read_disk};
use crate::instructions::doc::{self, CLIS, Doc};
use crate::instructions::library::{
    CantTake, Leads, Level, LevelState, Notes, Place, delete_plan, leads, level_state, put_back_plan, review_plan,
    save_plan, shares_user_folders, take_copy_plan,
};
use crate::instructions::roots::{ExtRoots, Roots, display};
use crate::projects;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use stackade_protocol::config::{
    ApplyConflict, ApplyRequest, ApplyResult, ChangeSet, ConfigPreview, ExpectedHash, FileStatus, RefuseReason,
};
use stackade_protocol::instructions::{
    CopyFix, CopyRow, CopyState, DocRef, DocSave, DocSaved, DocScope, DocView, LibraryReview, LibraryView,
};
use std::path::{Path, PathBuf};

const NOT_KNOWN: &str = "StackADE doesn't know this project.";
const LINKED: &str = "This project's .stackade folder links outside it, so StackADE doesn't read its docs.";
const USER_FOLDERS: &str =
    "This project's harness folders are your own user-level ones, so StackADE doesn't read its docs.";
const NO_DOC: &str = "No doc of that name here.";
const CHANGED: &str = "This copy changed. Check again.";
const TAKES_A_MARKER: &str = "This copy holds a line that marks StackADE's copies, so a doc can't take its text.";
const NEEDS_PROJECT: &str = "A project doc needs a project.";
const CODEX_NO_ENTRY: &str = "Codex loads it once you trust this project in Codex.";
const CODEX_UNTRUSTED: &str = "Codex doesn't trust this project, so it loads none of its instructions.";

/// Why a request stops: a sentence with its status, or an apply conflict with the files that changed.
enum Stop {
    Plain(StatusCode, String),
    Conflict(ApplyConflict),
}

impl Stop {
    fn plain(status: StatusCode, text: impl Into<String>) -> Stop {
        Stop::Plain(status, text.into())
    }

    fn unprocessable(text: impl Into<String>) -> Stop {
        Stop::plain(StatusCode::UNPROCESSABLE_ENTITY, text)
    }

    fn clash(text: impl Into<String>) -> Stop {
        Stop::plain(StatusCode::CONFLICT, text)
    }

    fn failed(err: impl std::fmt::Display) -> Stop {
        Stop::plain(StatusCode::INTERNAL_SERVER_ERROR, err.to_string())
    }

    fn changed(paths: Vec<String>) -> Stop {
        Stop::Conflict(ApplyConflict {
            reason: "changed outside StackADE".to_string(),
            paths,
        })
    }
}

impl IntoResponse for Stop {
    fn into_response(self) -> Response {
        match self {
            Stop::Plain(status, text) => (status, text).into_response(),
            Stop::Conflict(conflict) => (StatusCode::CONFLICT, Json(conflict)).into_response(),
        }
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Runs `work` off the async threads and answers its value as JSON.
async fn blocking<T, F>(st: AppState, work: F) -> Response
where
    T: Serialize + Send + 'static,
    F: FnOnce(&AppState) -> Result<T, Stop> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || work(&st)).await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(stop)) => stop.into_response(),
        Err(e) => Stop::failed(e).into_response(),
    }
}

// ---- where things are ----

/// Every CLI folder at its default under `home`. `claude_settings` is the pinned file, else `<home>/.claude/`.
pub(super) fn roots_under(home: &Path, claude_settings: Option<PathBuf>) -> ExtRoots {
    let mut roots = ExtRoots::under(home);
    if let Some(settings) = claude_settings {
        roots.claude_settings = settings;
    }
    roots
}

/// Windows roots. With `ext_home` set by a test, every CLI folder is at its default under it and the environment isn't
/// read; `claude_settings` is the pinned `claude_settings` when set, else `<ext_home>/.claude/settings.json`.
/// Otherwise the user home with CLAUDE_CONFIG_DIR, CODEX_HOME and `claude_settings_path`. Only the supported harnesses'
/// files are read (#353), so no recognised harness's variable is.
/// A unit test that names no home gets none, so no test reads the developer's.
pub(crate) fn windows_roots(st: &AppState) -> Option<ExtRoots> {
    if let Some(home) = &st.0.ext_home {
        return Some(roots_under(home, st.0.claude_settings.clone()));
    }
    if cfg!(test) {
        return None;
    }
    let home = super::files::home_dir()?;
    let env = |key: &str| std::env::var(key).ok().filter(|v| !v.trim().is_empty());
    let (claude_dir, claude_json) = match env("CLAUDE_CONFIG_DIR").map(PathBuf::from) {
        Some(dir) => {
            let json = dir.join(".claude.json");
            (dir, json)
        }
        None => (home.join(".claude"), home.join(".claude.json")),
    };
    Some(ExtRoots {
        claude_settings: st.claude_settings_path(&home),
        codex_home: env("CODEX_HOME").map_or_else(|| home.join(".codex"), PathBuf::from),
        claude_dir,
        claude_json,
        ..ExtRoots::under(&home)
    })
}

pub(crate) fn managed_entries(st: &AppState) -> Vec<ManagedEntry> {
    managed::list(&st.0.home).unwrap_or_else(|e| {
        tracing::warn!("could not read managed.json: {e:#}");
        Vec::new()
    })
}

/// The distros StackADE set up: the detected ones that hold a path of `managed.json`. This reads no distro's file.
fn managed_distros(st: &AppState, entries: &[ManagedEntry]) -> Vec<String> {
    if entries.is_empty() {
        return Vec::new();
    }
    st.distros_of_paths(entries.iter().map(|e| Path::new(&e.path)))
}

/// The managed distros that are running, and those that aren't. `wsl.exe` is asked what runs only when there is a
/// managed distro.
pub(crate) fn partition_managed_distros(st: &AppState, entries: &[ManagedEntry]) -> (Vec<String>, Vec<String>) {
    let managed = managed_distros(st, entries);
    if managed.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let running = (st.0.running_distros)();
    let is_running = |d: &String| running.iter().any(|r| r.to_lowercase() == d.to_lowercase());
    managed.into_iter().partition(is_running)
}

/// The running managed distros with their homes, the managed distros that are not running, and the running ones
/// `wsl.exe` gave no home for. A stopped distro is never asked for anything, since asking would start it. Runs
/// `wsl.exe` when StackADE manages a distro.
pub(crate) fn library_distros(st: &AppState) -> (Vec<(String, PathBuf)>, Vec<String>, Vec<String>) {
    let (running, stopped) = partition_managed_distros(st, &managed_entries(st));
    let mut homes = Vec::new();
    let mut unanswered = Vec::new();
    for distro in running {
        match st.distro_target(&distro) {
            Ok(target) => homes.push((distro, target.home)),
            Err(_) => unanswered.push(distro),
        }
    }
    (homes, stopped, unanswered)
}

/// The Windows user home, which a doc's source is shown under as `~/…`.
pub(crate) fn user_home(st: &AppState) -> PathBuf {
    windows_roots(st).map_or_else(|| st.0.home.clone(), |r| r.home)
}

fn user_docs_dir(st: &AppState) -> PathBuf {
    st.0.home.join("instructions")
}

/// `Err` holds the sentence for a folder that is there and can't be read.
fn read_user_docs(st: &AppState) -> Result<Vec<Doc>, String> {
    let home = user_home(st);
    doc::read_dir(&user_docs_dir(st), DocScope::User, &|p| display(p, None, &home))
}

/// The CLIs found on a running distro's own PATH, in CLI order; None when `wsl.exe` didn't answer (it timed out or
/// failed), which says nothing about the CLIs. Never called for a stopped distro.
fn found_in_distro(st: &AppState, distro: &str) -> Option<Vec<&'static str>> {
    let words = super::catalog::wsl_words(st);
    let asked: Vec<String> = words.iter().filter_map(|(_, word)| word.clone()).collect();
    let found = st.agents_in_distro(distro, &asked)?;
    Some(
        CLIS.into_iter()
            .filter(|cli| {
                words
                    .iter()
                    .any(|(id, word)| id == cli && word.as_ref().is_some_and(|w| found.contains(w)))
            })
            .collect(),
    )
}

/// The places, and the distros left out because `wsl.exe` didn't say which CLIs they have.
fn user_places_with(st: &AppState, docs: &[Doc], distro_homes: &[(String, PathBuf)]) -> (Vec<Place>, Vec<String>) {
    let mut places = Vec::new();
    let mut unanswered = Vec::new();
    if let Some(roots) = windows_roots(st) {
        places.push(Place {
            level: Level::User {
                roots: Roots::from_ext(&roots),
                distro: None,
            },
            docs: docs.to_vec(),
            found: found_agents(st),
        });
    }
    for (distro, home) in distro_homes {
        // A distro that didn't say which CLIs it has is left out this time, as one whose home can't be found is: read
        // as "none", every copy in it would be one to remove.
        let Some(found) = found_in_distro(st, distro) else {
            unanswered.push(distro.clone());
            continue;
        };
        places.push(Place {
            level: Level::User {
                roots: Roots::under(home),
                distro: Some(distro.clone()),
            },
            docs: docs.to_vec(),
            found,
        });
    }
    (places, unanswered)
}

/// Every user level a doc is copied into: the Windows one first, then each running managed distro's (with the CLIs
/// found on its PATH). Reads the user docs: when their folder can't be read there is no place at all, only the sentence
/// that says why, since in a place with no docs every copy is one to remove. Blocks.
pub(crate) fn user_places(st: &AppState, distro_homes: &[(String, PathBuf)]) -> Result<Vec<Place>, String> {
    Ok(user_places_with(st, &read_user_docs(st)?, distro_homes).0)
}

fn read_text(path: &Path) -> Option<String> {
    match read_disk(path) {
        Disk::Text { text, .. } => Some(text),
        _ => None,
    }
}

/// Decision 17's sentences: whether Codex loads this project's files, from the user config where the project is
/// (Windows', or the running distro's). Nothing is shown without a home to read.
fn notes_for(st: &AppState, root: &Path, distro: Option<&str>, distro_homes: &[(String, PathBuf)]) -> Notes {
    let roots = match distro {
        None => windows_roots(st).map(|r| Roots::from_ext(&r)),
        Some(d) => distro_homes
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(d))
            .map(|(_, home)| Roots::under(home)),
    };
    let Some(roots) = roots else {
        return Notes::default();
    };
    // The key the CLI knows the folder by: its Windows path, or the distro's Linux path.
    let key_of = |path: &Path| match distro {
        None => Some(path.display().to_string()),
        Some(d) => crate::wsl::to_linux(d, path),
    };
    let Some(key) = key_of(root) else {
        return Notes::default();
    };
    let config = read_text(&roots.codex.join("config.toml"));
    let git_key = root
        .ancestors()
        .find(|a| key_of(a).is_some() && a.join(".git").exists())
        .and_then(key_of);
    let codex = match project_trust(config.as_deref(), &key, git_key.as_deref()) {
        Trust::Trusted => None,
        Trust::NoEntry => Some(CODEX_NO_ENTRY.to_string()),
        Trust::Untrusted => Some(CODEX_UNTRUSTED.to_string()),
    };
    Notes {
        codex,
        codex_user_warning: user_sets_developer_instructions(config.as_deref()),
    }
}

fn stopped_note(distro: &str) -> String {
    format!("{distro} isn't running, so this project's docs can't be read.")
}

/// Why a project isn't read, as the sentence the page shows.
#[derive(Debug)]
enum Unread {
    /// StackADE doesn't read such a project, so a request that names it stops.
    Never(String),
    /// Its docs' folder couldn't be read this time, or the project couldn't be reached: Review goes on without the
    /// project.
    Failed(String),
}

impl Unread {
    /// `path`, a project's folder or its docs' folder, can't be reached: nothing is read or written through it. None
    /// when it really isn't there.
    fn unreachable(path: &Path, root: &Path, home: &Path) -> Option<Unread> {
        doc::why_not_missing(path, &|p| display(p, Some(root), home))
            .map(|why| Unread::Failed(doc::unread_folder(DocScope::Project, &why)))
    }

    fn note(self) -> String {
        match self {
            Unread::Never(note) | Unread::Failed(note) => note,
        }
    }
}

/// A project's docs and where its copies go. `Err` says why a project isn't read: a `.stackade` folder that links
/// outside the project (a cloned repo must not make StackADE read, or write, another folder), one that links nowhere, a
/// project that shares its folders with a user home, or a docs' folder that can't be read. A distro that isn't running
/// is the caller's to leave out (`resolve`).
fn read_project(
    st: &AppState,
    root: &Path,
    distro: Option<&str>,
    distro_homes: &[(String, PathBuf)],
) -> Result<Place, Unread> {
    let dir = root.join(".stackade").join("instructions");
    let home = user_home(st);
    match leads(&dir, root) {
        Leads::Inside => {}
        Leads::Outside => return Err(Unread::Never(LINKED.to_string())),
        // Never listed, even if the target is back by now: where the link leads wasn't checked.
        Leads::Unknown => {
            return Err(Unread::unreachable(&dir, root, &home)
                .unwrap_or_else(|| Unread::Failed(doc::unread_folder(DocScope::Project, doc::READ_FAILED))));
        }
    }
    // A home folder (most likely a distro's, since Windows' own is never recorded) or a CLI home set inside the project.
    let user_levels = windows_roots(st)
        .map(|r| Roots::from_ext(&r))
        .into_iter()
        .chain(distro_homes.iter().map(|(_, home)| Roots::under(home)));
    if user_levels.into_iter().any(|r| shares_user_folders(root, &r)) {
        return Err(Unread::Never(USER_FOLDERS.to_string()));
    }
    let docs = doc::read_dir(&dir, DocScope::Project, &|p| display(p, Some(root), &home)).map_err(Unread::Failed)?;
    // In a project, found decides only the teammates note on a doc's rows: a project with no docs doesn't pay for the
    // lookup (a `wsl.exe` run in a distro), and an unknown answer leaves the note out.
    let found = match distro {
        _ if docs.is_empty() => Vec::new(),
        None => found_agents(st),
        Some(d) => found_in_distro(st, d).unwrap_or_else(|| CLIS.to_vec()),
    };
    Ok(Place {
        level: Level::Project {
            root: root.to_path_buf(),
            notes: notes_for(st, root, distro, distro_homes),
        },
        docs,
        found,
    })
}

/// A project of the request: one of StackADE's, either read or with the reason it isn't.
enum Project {
    Ready { shown: String, place: Box<Place> },
    Unread { shown: String, why: Unread },
}

impl Project {
    fn shown(&self) -> &str {
        match self {
            Project::Ready { shown, .. } | Project::Unread { shown, .. } => shown,
        }
    }
}

/// The project whose root is `root`, among `projects::entries`. A distro that isn't running is never read: its project
/// is listed with `read == false`. `entries` leaves out a project whose folder doesn't answer: one whose drive or share
/// is gone is still StackADE's, so it isn't read, and the page keeps the person's own docs. One that was deleted isn't
/// known any more.
fn resolve(st: &AppState, root: &str, distro_homes: &[(String, PathBuf)]) -> Result<Project, Stop> {
    let listed = projects::entries(&st.0.home, &|| (st.0.running_distros)());
    let Some(found) = listed.into_iter().find(|l| projects::same_path(&l.info.path, root)) else {
        return projects::recorded(&st.0.home, root)
            .and_then(|shown| {
                let why = Unread::unreachable(Path::new(&shown), Path::new(&shown), &user_home(st))?;
                Some(Project::Unread { shown, why })
            })
            .ok_or_else(|| Stop::plain(StatusCode::NOT_FOUND, NOT_KNOWN));
    };
    let shown = found.info.path;
    let distro = crate::wsl::share_distro(&shown).map(str::to_string);
    if !found.read {
        let why = Unread::Never(stopped_note(distro.as_deref().unwrap_or_default()));
        return Ok(Project::Unread { shown, why });
    }
    Ok(
        match read_project(st, Path::new(&shown), distro.as_deref(), distro_homes) {
            Ok(place) => Project::Ready {
                shown,
                place: Box::new(place),
            },
            Err(why) => Project::Unread { shown, why },
        },
    )
}

/// The project's place for a request that writes: a project that isn't read answers 409 with its sentence.
fn ready_place(st: &AppState, root: &str, distro_homes: &[(String, PathBuf)]) -> Result<Place, Stop> {
    match resolve(st, root, distro_homes)? {
        Project::Ready { place, .. } => Ok(*place),
        Project::Unread { why, .. } => Err(Stop::clash(why.note())),
    }
}

// ---- the view ----

/// A distro whose copies weren't read this time, with why: it isn't running, or `wsl.exe` didn't answer.
fn waiting_row(distro: &str, note: String) -> CopyRow {
    CopyRow {
        cli: None,
        distro: Some(distro.to_string()),
        path: None,
        state: CopyState::Waiting,
        notes: vec![note],
        fixes: false,
    }
}

/// The rows of the doc at `index` in each level's state, in order.
fn rows_at(states: &[LevelState], index: usize) -> Vec<CopyRow> {
    states
        .iter()
        .filter_map(|s| s.rows.get(index))
        .flat_map(|(_, rows)| rows.iter().cloned())
        .collect()
}

fn build_view(
    st: &AppState,
    project: Option<&str>,
    distro_homes: &[(String, PathBuf)],
    stopped: &[String],
    unanswered: &[String],
) -> Result<LibraryView, Stop> {
    let home = user_home(st);
    // A folder that can't be read has no level to judge: with no docs, every copy would be one to remove.
    let (docs, (places, no_clis), user_note) = match read_user_docs(st) {
        Ok(docs) => {
            let places = user_places_with(st, &docs, distro_homes);
            (docs, places, None)
        }
        Err(why) => (Vec::new(), (Vec::new(), Vec::new()), Some(why)),
    };
    let editable = |p: &Path| st.0.config.editable(p);
    let states: Vec<LevelState> = places.iter().map(|p| level_state(p, &home, &editable)).collect();
    let user_docs = docs
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let mut rows = rows_at(&states, i);
            rows.extend(
                stopped
                    .iter()
                    .map(|d| waiting_row(d, format!("{d} isn't running, so its copies wait."))),
            );
            rows.extend(
                unanswered
                    .iter()
                    .chain(&no_clis)
                    .map(|d| waiting_row(d, format!("{d} didn't answer, so its copies wait."))),
            );
            DocView {
                doc: doc::to_protocol(d),
                rows,
            }
        })
        .collect();
    let mut view = LibraryView {
        project: None,
        project_note: None,
        user_note,
        user_docs,
        project_docs: Vec::new(),
        user_orphans: states.iter().flat_map(|s| s.orphans.iter().cloned()).collect(),
        project_orphans: Vec::new(),
        out_of_date: states.iter().map(|s| s.out_of_date).sum(),
        changed_outside: states.iter().map(|s| s.changed_outside).sum(),
        found: found_agents(st).into_iter().map(str::to_string).collect(),
    };
    if let Some(root) = project {
        let resolved = resolve(st, root, distro_homes)?;
        view.project = Some(resolved.shown().to_string());
        match resolved {
            Project::Unread { why, .. } => view.project_note = Some(why.note()),
            Project::Ready { place, .. } => {
                let state = level_state(&place, &home, &editable);
                view.project_docs = place
                    .docs
                    .iter()
                    .enumerate()
                    .map(|(i, d)| DocView {
                        doc: doc::to_protocol(d),
                        rows: rows_at(std::slice::from_ref(&state), i),
                    })
                    .collect();
                view.out_of_date += state.out_of_date;
                view.changed_outside += state.changed_outside;
                view.project_orphans = state.orphans;
            }
        }
    }
    Ok(view)
}

#[derive(Deserialize)]
pub struct ViewQuery {
    project: Option<String>,
}

/// `GET /v1/instructions?project=<root>`.
pub async fn library(State(st): State<AppState>, Query(q): Query<ViewQuery>) -> Response {
    blocking(st, move |st| {
        let (homes, stopped, unanswered) = library_distros(st);
        build_view(st, q.project.as_deref(), &homes, &stopped, &unanswered)
    })
    .await
}

// ---- saving ----

/// What a person's save of a doc turns into, checked: the doc as it will be written and the doc it replaces. A
/// recognised harness in `clis` (Copilot CLI and Qwen Code among them, which were supported once) is dropped, as a doc
/// file's `clis:` drops it when read; any other id that isn't a supported harness's is refused.
fn doc_of<'a>(req: &DocSave, dir: &Path, docs: &'a [Doc]) -> Result<(Doc, Option<&'a Doc>), Stop> {
    let mut clis = Vec::new();
    for id in &req.clis {
        match CLIS.iter().find(|c| *c == id) {
            Some(c) => clis.push(*c),
            None if crate::agents::recognised::get(id).is_some() => {}
            None => return Err(Stop::unprocessable(format!("{id} isn't a harness StackADE knows."))),
        }
    }
    let old = match &req.old_name {
        Some(name) => Some(doc::find(docs, name).ok_or_else(|| Stop::plain(StatusCode::NOT_FOUND, NO_DOC))?),
        None => None,
    };
    // A doc StackADE refused to read (a link, or over 4 MiB) is never written over: a save would go wherever it points.
    if let Some(Err(why)) = old.map(|o| doc::read_plain(&o.path)) {
        return Err(Stop::clash(why));
    }
    // A doc whose frontmatter can't be read holds the default keys, so a save would write those over the file's.
    if let Some(why) = old.and_then(Doc::frontmatter_error) {
        return Err(Stop::unprocessable(format!(
            "{why} A save would replace it, so fix the file first."
        )));
    }
    let taken: Vec<&str> = docs
        .iter()
        .filter(|d| !old.is_some_and(|o| std::ptr::eq(*d, o)))
        .map(|d| d.name.as_str())
        .collect();
    doc::check_name(&req.name, &taken).map_err(Stop::unprocessable)?;
    if old.is_some_and(|o| o.name != req.name && o.name.eq_ignore_ascii_case(&req.name)) {
        return Err(Stop::unprocessable("A new name must differ by more than case."));
    }
    let globs = doc::check_globs(&req.globs).map_err(Stop::unprocessable)?;
    doc::check_description(&req.description).map_err(Stop::unprocessable)?;
    let body = req.body.replace("\r\n", "\n");
    if let Some(n) = first_marker(&body) {
        return Err(Stop::unprocessable(doc::marker_error(n)));
    }
    // A doc keeps its own file when its name doesn't change; a new name is joined only now that it passed.
    let path = match old {
        Some(o) if o.name == req.name => o.path.clone(),
        _ => {
            let path = dir.join(format!("{}.md", req.name));
            if std::fs::symlink_metadata(&path).is_ok() {
                return Err(Stop::clash(format!("A file named {}.md is already there.", req.name)));
            }
            path
        }
    };
    let doc = Doc {
        name: req.name.clone(),
        scope: req.scope,
        path,
        description: req.description.clone(),
        clis: CLIS.into_iter().filter(|c| clis.contains(c)).collect(),
        globs,
        enabled: req.scope == DocScope::User || req.enabled,
        body,
        extra: old.map(|o| o.extra.clone()).unwrap_or_default(),
        hash: String::new(),
        error: None,
        unread: false,
        duplicate: false,
    };
    Ok((doc, old))
}

/// The hashes a preview must be applied with: the ones it showed.
fn shown_hashes(preview: &ConfigPreview) -> ApplyRequest {
    ApplyRequest {
        changeset_id: preview.changeset_id.clone(),
        expected_hashes: preview
            .files
            .iter()
            .map(|f| ExpectedHash {
                path: f.path.clone(),
                hash: f.before_hash.clone(),
            })
            .collect(),
    }
}

/// Previews a change as the person's own and applies it at once (decision 39), as `/v1/config/apply` would: a file that
/// changed since it was read is a 409 with the files named, and nothing is written.
fn apply_now(st: &AppState, cs: ChangeSet) -> Result<ApplyResult, Stop> {
    let preview = preview_of(st, cs);
    for file in &preview.files {
        if let FileStatus::Refused { reason, detail } = &file.status {
            return Err(match reason {
                RefuseReason::Conflict => Stop::changed(vec![file.path.clone()]),
                _ => Stop::unprocessable(detail.clone()),
            });
        }
    }
    if preview.files.iter().all(|f| f.status != FileStatus::Changes) {
        return Err(Stop::unprocessable("Nothing changes."));
    }
    match st.0.config.apply(&shown_hashes(&preview), now_ms()) {
        Ok(result) => Ok(result),
        Err(ApplyError::Conflict { reason, paths }) => Err(Stop::Conflict(ApplyConflict { reason, paths })),
        Err(ApplyError::UnknownChangeSet) => Err(Stop::changed(Vec::new())),
        Err(ApplyError::Failed(e)) => Err(Stop::failed(format!("{e:#}"))),
    }
}

fn save_doc(st: &AppState, req: DocSave) -> Result<DocSaved, Stop> {
    let (homes, stopped, unanswered) = library_distros(st);
    if req.scope == DocScope::Project && req.project.is_none() {
        return Err(Stop::unprocessable(NEEDS_PROJECT));
    }
    // The page's project must be one of StackADE's whichever scope is saved; only a project doc needs it read.
    let project = req.project.as_deref().map(|p| resolve(st, p, &homes)).transpose()?;
    let (dir, docs) = match (req.scope, project) {
        (DocScope::User, _) => (user_docs_dir(st), read_user_docs(st).map_err(Stop::clash)?),
        (DocScope::Project, Some(Project::Ready { place, .. })) => match &place.level {
            Level::Project { root, .. } => (root.join(".stackade").join("instructions"), place.docs.clone()),
            Level::User { .. } => return Err(Stop::failed("a project's place is a project level")),
        },
        (DocScope::Project, Some(Project::Unread { why, .. })) => return Err(Stop::clash(why.note())),
        (DocScope::Project, None) => return Err(Stop::unprocessable(NEEDS_PROJECT)),
    };
    let (doc, old) = doc_of(&req, &dir, &docs)?;
    let applied = apply_now(st, save_plan(&doc, old, req.expected_hash.as_deref()))?;
    Ok(DocSaved {
        snapshot_id: applied.snapshot_id,
        view: build_view(st, req.project.as_deref(), &homes, &stopped, &unanswered)?,
    })
}

/// `POST /v1/instructions/save`.
pub async fn save(State(st): State<AppState>, Json(req): Json<DocSave>) -> Response {
    blocking(st, move |st| save_doc(st, req)).await
}

// ---- review, delete and the copy fixes ----

fn preview_of(st: &AppState, cs: ChangeSet) -> ConfigPreview {
    st.0.config.preview_own(cs, &|_| None)
}

fn review_copies(st: &AppState, req: LibraryReview) -> Result<ConfigPreview, Stop> {
    let (homes, ..) = library_distros(st);
    // A folder that couldn't be read leaves its own copies out, never the other levels'.
    let mut unread = Vec::new();
    let project = match req.project.as_deref().map(|p| resolve(st, p, &homes)).transpose()? {
        None => None,
        Some(Project::Ready { place, .. }) => Some(*place),
        Some(Project::Unread {
            why: Unread::Failed(note),
            ..
        }) => {
            unread.push(note);
            None
        }
        Some(Project::Unread { why, .. }) => return Err(Stop::clash(why.note())),
    };
    let mut places = user_places(st, &homes).unwrap_or_else(|note| {
        unread.insert(0, note);
        Vec::new()
    });
    places.extend(project);
    let editable = |p: &Path| st.0.config.editable(p);
    let plan = review_plan(&places, &user_home(st), &editable);
    // The page reads a plan with no edit as "the copies are up to date", which nobody can say of a folder left out.
    if plan.edits.is_empty() && !unread.is_empty() {
        return Err(Stop::clash(unread.join(" ")));
    }
    Ok(preview_of(st, plan))
}

/// `POST /v1/instructions/review`.
pub async fn review(State(st): State<AppState>, Json(req): Json<LibraryReview>) -> Response {
    blocking(st, move |st| review_copies(st, req)).await
}

fn delete_doc(st: &AppState, req: DocRef) -> Result<ConfigPreview, Stop> {
    let (homes, ..) = library_distros(st);
    let places = match req.scope {
        DocScope::User => user_places(st, &homes).map_err(Stop::clash)?,
        DocScope::Project => {
            let root = req
                .project
                .as_deref()
                .ok_or_else(|| Stop::unprocessable(NEEDS_PROJECT))?;
            vec![ready_place(st, root, &homes)?]
        }
    };
    let doc = places
        .iter()
        .find_map(|p| doc::find(&p.docs, &req.name))
        .ok_or_else(|| Stop::plain(StatusCode::NOT_FOUND, NO_DOC))?;
    // A file nobody could read has no hash to delete it by, so the change could never be applied, and its copies may
    // be the only text of it that can still be read.
    if doc.unread {
        return Err(Stop::clash(doc.error.clone().unwrap_or_default()));
    }
    let editable = |p: &Path| st.0.config.editable(p);
    let cs = delete_plan(&places, &doc.name, &user_home(st), &editable);
    Ok(preview_of(st, cs))
}

/// `POST /v1/instructions/delete`.
pub async fn delete(State(st): State<AppState>, Json(req): Json<DocRef>) -> Response {
    blocking(st, move |st| delete_doc(st, req)).await
}

fn fix_copy(st: &AppState, req: CopyFix) -> Result<ConfigPreview, Stop> {
    let (homes, stopped, _) = library_distros(st);
    let place = match req.scope {
        DocScope::Project => {
            let root = req
                .project
                .as_deref()
                .ok_or_else(|| Stop::unprocessable(NEEDS_PROJECT))?;
            ready_place(st, root, &homes)?
        }
        DocScope::User => {
            let wanted = req.distro.as_deref();
            let places = user_places(st, &homes).map_err(Stop::clash)?;
            let found = places.into_iter().find(|p| match &p.level {
                Level::User { distro, .. } => match (distro, wanted) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                    _ => false,
                },
                Level::Project { .. } => false,
            });
            match (found, wanted) {
                (Some(place), _) => place,
                (None, Some(d)) if stopped.iter().any(|s| s.eq_ignore_ascii_case(d)) => {
                    return Err(Stop::clash(format!("{d} isn't running, so its copies wait.")));
                }
                (None, _) => return Err(Stop::clash(CHANGED)),
            }
        }
    };
    let doc = doc::find(&place.docs, &req.name).ok_or_else(|| Stop::plain(StatusCode::NOT_FOUND, NO_DOC))?;
    let editable = |p: &Path| st.0.config.editable(p);
    let home = user_home(st);
    let plan = if req.take_copy {
        take_copy_plan(&place, &doc.name, &req.cli, &home, &editable).map_err(|why| match why {
            CantTake::Gone => Stop::clash(CHANGED),
            CantTake::Marker => Stop::unprocessable(TAKES_A_MARKER),
        })
    } else {
        put_back_plan(&place, &doc.name, &req.cli, &home, &editable).ok_or_else(|| Stop::clash(CHANGED))
    };
    let cs = plan?;
    Ok(preview_of(st, cs))
}

/// `POST /v1/instructions/copy`.
pub async fn copy(State(st): State<AppState>, Json(req): Json<CopyFix>) -> Response {
    blocking(st, move |st| fix_copy(st, req)).await
}

#[cfg(test)]
mod tests {
    use crate::config::managed::{self, ManagedEntry};
    use crate::instructions::doc::CLIS;
    use crate::projects::{canonical, record};
    use crate::server::{AppState, DistroTarget, router};
    use axum::body::Body;
    use axum::http::{Request, StatusCode, header};
    use stackade_protocol::api::{Profile, ShellFamily};
    use stackade_protocol::config::{ApplyRequest, ConfigPreview, ExpectedHash, FileStatus};
    use stackade_protocol::instructions::{CopyState, DocSave, DocSaved, LibraryView};
    use std::fs;
    use std::path::{Path, PathBuf};
    use tower::ServiceExt;

    const TOKEN: &str = "test-token";
    const PORT: u16 = 5571;
    const DISTRO: &str = "StackadeTestDistro";

    struct Rig {
        _dir: tempfile::TempDir,
        st: AppState,
        home: PathBuf,
        ext: PathBuf,
        project: PathBuf,
    }

    fn only_three(name: &str) -> Option<PathBuf> {
        matches!(name.trim_end_matches(".exe"), "claude" | "codex" | "copilot")
            .then(|| PathBuf::from(format!(r"Z:\nowhere\{name}.exe")))
    }

    /// The three supported harnesses, with Copilot CLI and Qwen Code installed beside them.
    fn every_supported(name: &str) -> Option<PathBuf> {
        matches!(
            name.trim_end_matches(".exe"),
            "claude" | "codex" | "agy" | "copilot" | "qwen"
        )
        .then(|| PathBuf::from(format!(r"Z:\nowhere\{name}.exe")))
    }

    fn wsl_profile() -> Profile {
        Profile {
            id: "test-distro".into(),
            name: DISTRO.into(),
            command: vec!["wsl.exe".into(), "-d".into(), DISTRO.into()],
            family: ShellFamily::Wsl,
            cwd: None,
            env: Vec::new(),
            shell_integration: false,
            terminal_theme: None,
            detected: true,
        }
    }

    /// A StackADE home, a Windows user home (`ext`) and one project, with `claude`, `codex` and `copilot` found.
    fn rig_with(profiles: Vec<Profile>, shape: impl FnOnce(AppState) -> AppState) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let home = root.join("home");
        let ext = root.join("ext");
        let project = root.join("repo");
        for d in [&home, &ext, &project] {
            std::fs::create_dir_all(d).unwrap();
        }
        record(&home, &project, 1).unwrap();
        let st = AppState::new(TOKEN.into(), PORT, Vec::new(), home.clone(), profiles)
            .with_ext_home(ext.clone())
            .with_agent_path(only_three)
            .with_running_distros(Vec::new);
        Rig {
            _dir: dir,
            st: shape(st),
            home,
            ext,
            project,
        }
    }

    fn rig() -> Rig {
        rig_with(Vec::new(), |st| st)
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn doc_text(description: &str, body: &str) -> String {
        format!(
            "---\ndescription: '{description}'\nclis: [claude, codex, antigravity, qwen, copilot]\nglobs: []\n---\n{body}"
        )
    }

    fn enc(s: &str) -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }

    async fn call(
        st: &AppState,
        method: &str,
        uri: &str,
        body: Option<serde_json::Value>,
        bearer: bool,
    ) -> (StatusCode, String) {
        let mut req = Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, format!("127.0.0.1:{PORT}"))
            .header(header::CONTENT_TYPE, "application/json");
        if bearer {
            req = req.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"));
        }
        let body = body.map_or_else(Body::empty, |b| Body::from(b.to_string()));
        let res = router(st.clone()).oneshot(req.body(body).unwrap()).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), 1 << 22).await.unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    async fn view(st: &AppState, project: Option<&Path>) -> (StatusCode, String) {
        let uri = match project {
            Some(p) => format!("/v1/instructions?project={}", enc(&p.to_string_lossy())),
            None => "/v1/instructions".to_string(),
        };
        call(st, "GET", &uri, None, true).await
    }

    async fn view_ok(st: &AppState, project: Option<&Path>) -> LibraryView {
        let (status, body) = view(st, project).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    fn save_of(name: &str, body: &str) -> DocSave {
        DocSave {
            scope: stackade_protocol::instructions::DocScope::User,
            project: None,
            name: name.into(),
            old_name: None,
            description: "d".into(),
            clis: vec!["claude".into(), "codex".into()],
            globs: Vec::new(),
            enabled: true,
            body: body.into(),
            expected_hash: None,
        }
    }

    async fn post<T: serde::Serialize>(st: &AppState, route: &str, body: &T) -> (StatusCode, String) {
        call(
            st,
            "POST",
            &format!("/v1/instructions/{route}"),
            Some(serde_json::to_value(body).unwrap()),
            true,
        )
        .await
    }

    fn apply(st: &AppState, preview: &ConfigPreview) {
        let req = ApplyRequest {
            changeset_id: preview.changeset_id.clone(),
            expected_hashes: preview
                .files
                .iter()
                .map(|f| ExpectedHash {
                    path: f.path.clone(),
                    hash: f.before_hash.clone(),
                })
                .collect(),
        };
        st.0.config
            .apply(&req, 1)
            .unwrap_or_else(|e| panic!("apply failed: {e:?}"));
    }

    async fn review_and_apply(st: &AppState) {
        let (status, body) = post(st, "review", &serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        apply(st, &serde_json::from_str(&body).unwrap());
    }

    #[tokio::test]
    async fn view_lists_user_and_project_docs() {
        let r = rig();
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        write(
            &r.project.join(".stackade").join("instructions").join("api.md"),
            &doc_text("a", "Use the API.\n"),
        );
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!(v.user_docs.len(), 1);
        assert_eq!(v.project_docs.len(), 1);
        assert_eq!(v.project_note, None);
        // Copilot CLI is found, but it is a recognised harness, so the library doesn't list it.
        assert_eq!(v.found, ["claude", "codex"]);
        for d in v.user_docs.iter().chain(&v.project_docs) {
            let clis: Vec<&str> = d.rows.iter().map(|x| x.cli.as_deref().unwrap()).collect();
            assert_eq!(clis, ["claude", "codex", "antigravity"], "{}", d.doc.name);
        }
        let row = v.user_docs[0]
            .rows
            .iter()
            .find(|x| x.cli.as_deref() == Some("antigravity"))
            .unwrap();
        assert_eq!(row.state, CopyState::NoCopy);
        assert_eq!(row.notes, ["Not installed on this PC, so it gets no copy."]);
    }

    #[tokio::test]
    async fn a_doc_naming_copilot_or_qwen_loads_for_the_three_and_keeps_its_copies_updating() {
        let r = rig_with(Vec::new(), |st| st.with_agent_path(every_supported));
        let user_doc = r.home.join("instructions").join("security.md");
        let project_doc = r.project.join(".stackade").join("instructions").join("api.md");
        // Written before Copilot CLI and Qwen Code became recognised harnesses.
        let named = |body: &str| format!("---\ndescription: 'd'\nclis: [claude, qwen, codex, copilot]\n---\n{body}");
        write(&user_doc, &named("Be careful.\n"));
        write(&project_doc, &named("Use the API.\n"));
        let v = view_ok(&r.st, Some(&r.project)).await;
        for d in v.user_docs.iter().chain(&v.project_docs) {
            assert_eq!(d.doc.error, None, "{}", d.doc.name);
            assert_eq!(d.doc.clis, ["claude", "codex"], "{}", d.doc.name);
            let clis: Vec<&str> = d.rows.iter().map(|x| x.cli.as_deref().unwrap()).collect();
            assert_eq!(clis, ["claude", "codex", "antigravity"], "{}", d.doc.name);
        }
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": r.project})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        apply(&r.st, &serde_json::from_str(&body).unwrap());
        let user_copy = r.ext.join(".claude").join("rules").join("stackade-security.md");
        let project_copy = r.project.join(".claude").join("rules").join("stackade-api.md");
        assert!(fs::read_to_string(&user_copy).unwrap().contains("Be careful."));
        assert!(fs::read_to_string(&project_copy).unwrap().contains("Use the API."));
        // The doc changes on disk, still naming both: its copies follow it.
        write(&user_doc, &named("Be very careful.\n"));
        write(&project_doc, &named("Use the new API.\n"));
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert!(v.out_of_date > 0, "{v:?}");
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": r.project})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        apply(&r.st, &serde_json::from_str(&body).unwrap());
        assert!(fs::read_to_string(&user_copy).unwrap().contains("Be very careful."));
        assert!(fs::read_to_string(&project_copy).unwrap().contains("Use the new API."));
        assert!(
            fs::read_to_string(r.ext.join(".codex").join("AGENTS.md"))
                .unwrap()
                .contains("Be very careful.")
        );
        assert_eq!(view_ok(&r.st, Some(&r.project)).await.out_of_date, 0);
        // Nothing is written for a recognised harness, anywhere.
        for root in [&r.ext, &r.project] {
            for folder in [".qwen", ".copilot", ".github"] {
                assert!(!root.join(folder).exists(), "{}", root.join(folder).display());
            }
        }
    }

    #[tokio::test]
    async fn a_save_writes_only_supported_ids_and_an_unknown_id_still_fails() {
        let r = rig();
        let mut req = save_of("security", "Be careful.\n");
        req.clis = vec!["claude".into(), "copilot".into(), "qwen".into(), "antigravity".into()];
        let (status, body) = post(&r.st, "save", &req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let file = r.home.join("instructions").join("security.md");
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\nclis: [claude, antigravity]\n"), "{text}");
        // A doc on disk that names them loses them at its next save, though the page sent only the body.
        write(&file, &doc_text("s", "Old.\n"));
        let listed = view_ok(&r.st, None).await.user_docs[0].doc.clone();
        let mut again = save_of("security", "New.\n");
        again.old_name = Some("security".into());
        again.expected_hash = Some(listed.hash);
        again.clis = listed.clis;
        let (status, body) = post(&r.st, "save", &again).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("\nclis: [claude, codex, antigravity]\n"), "{text}");
        // An id that is neither supported nor recognised is refused as before, and nothing is written.
        let mut unknown = save_of("other", "x\n");
        unknown.clis = vec!["claude".into(), "gemini".into()];
        let (status, body) = post(&r.st, "save", &unknown).await;
        assert_eq!(
            (status, body.as_str()),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "gemini isn't a harness StackADE knows."
            )
        );
        assert!(!file.with_file_name("other.md").exists());
        write(&file, "---\nclis: [claude, gemini]\n---\nBe careful.\n");
        let listed = view_ok(&r.st, None).await.user_docs[0].doc.clone();
        assert_eq!(
            listed.error.as_deref(),
            Some("Line 2: clis names gemini, which isn't one of claude, codex, antigravity.")
        );
    }

    #[tokio::test]
    async fn new_user_and_project_docs_default_to_the_three() {
        let r = rig();
        write(&r.home.join("instructions").join("security.md"), "Be careful.\n");
        write(
            &r.project.join(".stackade").join("instructions").join("api.md"),
            "Use the API.\n",
        );
        let v = view_ok(&r.st, Some(&r.project)).await;
        for d in v.user_docs.iter().chain(&v.project_docs) {
            assert_eq!(d.doc.clis, ["claude", "codex", "antigravity"], "{}", d.doc.name);
        }
    }

    #[tokio::test]
    async fn unknown_project_is_404() {
        let r = rig();
        let (status, body) = view(&r.st, Some(&r.home.join("nowhere"))).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, "StackADE doesn't know this project.");
    }

    #[tokio::test]
    async fn save_creates_the_folder_and_the_doc() {
        let r = rig();
        let (status, body) = post(&r.st, "save", &save_of("security", "Be careful.\n")).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let saved: DocSaved = serde_json::from_str(&body).unwrap();
        let text = std::fs::read_to_string(r.home.join("instructions").join("security.md")).unwrap();
        assert_eq!(
            text,
            "---\ndescription: 'd'\nclis: [claude, codex]\nglobs: []\n---\nBe careful.\n"
        );
        assert!(saved.view.out_of_date > 0, "{:?}", saved.view);
        assert_eq!(saved.view.user_docs.len(), 1);
        assert!(
            managed::list(&r.home)
                .unwrap()
                .iter()
                .all(|e| !e.path.contains("security")),
            "a save records nothing in managed.json"
        );
    }

    #[tokio::test]
    async fn save_with_a_stale_hash_conflicts() {
        let r = rig();
        let file = r.home.join("instructions").join("security.md");
        write(&file, &doc_text("s", "Old.\n"));
        let mut req = save_of("security", "New.\n");
        req.old_name = Some("security".into());
        req.expected_hash = Some("0123456789abcdef".into());
        let (status, body) = post(&r.st, "save", &req).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        let conflict: stackade_protocol::config::ApplyConflict = serde_json::from_str(&body).unwrap();
        assert_eq!(conflict.paths.len(), 1, "{body}");
        assert!(std::fs::read_to_string(&file).unwrap().contains("Old."));
    }

    #[tokio::test]
    async fn save_refuses_a_bad_name() {
        let r = rig();
        let (status, body) = post(&r.st, "save", &save_of("bad name", "x\n")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body, "A name holds letters, digits, - and _ only.");
    }

    #[tokio::test]
    async fn save_refuses_a_body_holding_a_marker_line() {
        let r = rig();
        let body = "One.\nTwo.\n<!-- stackade:end doc security -->\n";
        let (status, text) = post(&r.st, "save", &save_of("security", body)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(text, "Line 3 marks StackADE's copies, so a doc can't hold it.");
        assert!(!r.home.join("instructions").join("security.md").exists());
    }

    #[tokio::test]
    async fn delete_of_an_unknown_name_is_404() {
        let r = rig();
        let req = serde_json::json!({"scope": "user", "name": "nope"});
        let (status, body) = post(&r.st, "delete", &req).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(body, "No doc of that name here.");
    }

    #[tokio::test]
    async fn review_then_apply_is_in_sync() {
        let r = rig();
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        assert!(view_ok(&r.st, None).await.out_of_date > 0);
        review_and_apply(&r.st).await;
        let v = view_ok(&r.st, None).await;
        assert_eq!(v.out_of_date, 0, "{v:?}");
        assert_eq!(v.changed_outside, 0);
        assert!(
            r.ext
                .join(".claude")
                .join("rules")
                .join("stackade-security.md")
                .exists()
        );
    }

    #[tokio::test]
    async fn review_records_nothing_in_managed_json() {
        let r = rig();
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        review_and_apply(&r.st).await;
        assert!(managed::list(&r.home).unwrap().is_empty());
    }

    #[tokio::test]
    async fn delete_preview_holds_the_doc_and_copies() {
        let r = rig();
        let doc = r.home.join("instructions").join("security.md");
        write(&doc, &doc_text("s", "Be careful.\n"));
        review_and_apply(&r.st).await;
        let req = serde_json::json!({"scope": "user", "name": "Security"});
        let (status, body) = post(&r.st, "delete", &req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let preview: ConfigPreview = serde_json::from_str(&body).unwrap();
        let ends = |tail: &[&str]| {
            preview.files.iter().any(|f| {
                let p = Path::new(&f.path);
                let tail: PathBuf = tail.iter().collect();
                p.ends_with(tail)
            })
        };
        assert!(ends(&["instructions", "security.md"]), "{:?}", preview.files);
        assert!(
            ends(&[".claude", "rules", "stackade-security.md"]),
            "{:?}",
            preview.files
        );
        assert!(doc.exists(), "a preview writes nothing");
    }

    #[tokio::test]
    async fn copy_fix_of_an_in_sync_copy_conflicts() {
        let r = rig();
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        review_and_apply(&r.st).await;
        for take_copy in [false, true] {
            let req = serde_json::json!({"scope": "user", "name": "security", "cli": "claude", "take_copy": take_copy});
            let (status, body) = post(&r.st, "copy", &req).await;
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body, "This copy changed. Check again.");
        }
    }

    /// The project's doc `security` with its copies written, and Antigravity's copy then edited by hand. Answers the
    /// doc's path, the copy's and what the copy held before the edit.
    async fn changed_copy(r: &Rig) -> (PathBuf, PathBuf, String) {
        let doc = r.project.join(".stackade").join("instructions").join("security.md");
        write(
            &doc,
            "---\ndescription: 'd'\nclis: [claude, antigravity]\nglobs: []\n---\nBe careful.\n",
        );
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": r.project})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        apply(&r.st, &serde_json::from_str(&body).unwrap());
        let copy = r.project.join(".agents").join("rules").join("stackade-security.md");
        let original = fs::read_to_string(&copy).unwrap();
        assert!(original.contains("Be careful."), "{original}");
        fs::write(&copy, original.replace("Be careful.", "Mine.")).unwrap();
        (doc, copy, original)
    }

    /// Previews a fix of Antigravity's copy and applies it. Answers the snapshot's id.
    async fn fix_and_apply(r: &Rig, take_copy: bool) -> String {
        let req = serde_json::json!({
            "scope": "project", "project": r.project, "name": "security", "cli": "antigravity", "take_copy": take_copy,
        });
        let (status, body) = post(&r.st, "copy", &req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        apply(&r.st, &serde_json::from_str(&body).unwrap());
        r.st.0.config.snapshots().list(None).unwrap()[0].id.clone()
    }

    async fn undo(st: &AppState, snapshot: &str) {
        let uri = format!("/v1/snapshots/{snapshot}/undo");
        let (status, body) = call(st, "POST", &uri, Some(serde_json::json!({})), true).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn a_changed_copy_is_put_back_and_that_can_be_undone() {
        let r = rig();
        let (doc, copy, original) = changed_copy(&r).await;
        let (doc_before, edited) = (fs::read(&doc).unwrap(), fs::read(&copy).unwrap());
        assert_eq!(view_ok(&r.st, Some(&r.project)).await.changed_outside, 1);

        let snapshot = fix_and_apply(&r, false).await;
        assert_eq!(fs::read_to_string(&copy).unwrap(), original);
        assert_eq!(fs::read(&doc).unwrap(), doc_before, "the doc is left alone");
        assert_eq!(view_ok(&r.st, Some(&r.project)).await.changed_outside, 0);
        assert!(managed::list(&r.home).unwrap().is_empty());

        undo(&r.st, &snapshot).await;
        assert_eq!(fs::read(&copy).unwrap(), edited);
    }

    #[tokio::test]
    async fn a_changed_copys_text_is_taken_into_the_doc_and_that_can_be_undone() {
        let r = rig();
        let (doc, copy, _) = changed_copy(&r).await;
        let (doc_before, edited) = (fs::read(&doc).unwrap(), fs::read(&copy).unwrap());

        let snapshot = fix_and_apply(&r, true).await;
        let text = fs::read_to_string(&doc).unwrap();
        assert!(text.contains("Mine.") && !text.contains("Be careful."), "{text}");
        assert!(text.contains("clis: [claude, antigravity]"), "{text}");
        assert!(fs::read_to_string(&copy).unwrap().contains("Mine."));
        // The other harness's copy is now behind the doc, and Review brings it up.
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!((v.changed_outside, v.out_of_date), (0, 1), "{v:?}");
        let claude = r.project.join(".claude").join("rules").join("stackade-security.md");
        assert!(fs::read_to_string(claude).unwrap().contains("Be careful."));
        assert!(managed::list(&r.home).unwrap().is_empty());

        undo(&r.st, &snapshot).await;
        assert_eq!(fs::read(&doc).unwrap(), doc_before);
        assert_eq!(fs::read(&copy).unwrap(), edited);
    }

    #[tokio::test]
    async fn without_a_managed_distro_wsl_is_not_asked_what_runs() {
        let r = rig_with(vec![wsl_profile()], |st| {
            st.with_running_distros(|| panic!("asked which distros run"))
        });
        // StackADE set up a harness on Windows only.
        managed_in(&r, &r.ext.join(".claude").join("settings.json").to_string_lossy());
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        assert_eq!(view_ok(&r.st, None).await.user_docs.len(), 1);
    }

    fn stopped_project(r: &Rig) -> String {
        let share = format!(r"\\wsl.localhost\{DISTRO}\home\u\repo");
        record(&r.home, Path::new(&share), 2).unwrap();
        share
    }

    #[tokio::test]
    async fn stopped_distro_project_reads_nothing() {
        let r = rig_with(vec![wsl_profile()], |st| st);
        let share = stopped_project(&r);
        let v = view_ok(&r.st, Some(Path::new(&share))).await;
        assert_eq!(
            v.project_note.as_deref(),
            Some("StackadeTestDistro isn't running, so this project's docs can't be read.")
        );
        assert!(v.project_docs.is_empty() && v.project_orphans.is_empty());
        assert_eq!(v.project.as_deref(), Some(share.as_str()));
    }

    #[tokio::test]
    async fn stopped_distro_project_refuses_writes() {
        let r = rig_with(vec![wsl_profile()], |st| st);
        let share = stopped_project(&r);
        let sentence = "StackadeTestDistro isn't running, so this project's docs can't be read.";
        let mut save = save_of("api", "x\n");
        save.scope = stackade_protocol::instructions::DocScope::Project;
        save.project = Some(share.clone());
        let doc = serde_json::json!({"scope": "project", "project": share, "name": "api"});
        let copy = serde_json::json!({"scope": "project", "project": share, "name": "api", "cli": "claude", "take_copy": false});
        let results = [
            post(&r.st, "save", &save).await,
            post(&r.st, "review", &serde_json::json!({"project": share})).await,
            post(&r.st, "delete", &doc).await,
            post(&r.st, "copy", &copy).await,
        ];
        for (status, body) in results {
            assert_eq!(status, StatusCode::CONFLICT, "{body}");
            assert_eq!(body, sentence);
        }
    }

    fn managed_in(r: &Rig, path: &str) {
        managed::save(
            &r.home,
            &[ManagedEntry {
                path: path.into(),
                pointer: Some("/hooks/Stop/-".into()),
                changeset_id: "c".into(),
                applied_ms: 1,
            }],
        )
        .unwrap();
    }

    #[tokio::test]
    async fn stopped_managed_distro_gets_a_waiting_row() {
        let r = rig_with(vec![wsl_profile()], |st| st);
        managed_in(&r, r"\\wsl.localhost\StackadeTestDistro\home\u\.claude\settings.json");
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        let v = view_ok(&r.st, None).await;
        for d in &v.user_docs {
            let waiting: Vec<_> = d.rows.iter().filter(|x| x.state == CopyState::Waiting).collect();
            assert_eq!(waiting.len(), 1, "{:?}", d.rows);
            assert_eq!(waiting[0].cli, None);
            assert_eq!(waiting[0].distro.as_deref(), Some(DISTRO));
            assert_eq!(
                waiting[0].notes,
                ["StackadeTestDistro isn't running, so its copies wait."]
            );
        }
    }

    #[tokio::test]
    async fn of_two_managed_distros_only_the_running_one_is_asked() {
        const STOPPED: &str = "StackadeStoppedDistro";
        let dir = tempfile::tempdir().unwrap();
        let dhome = canonical(dir.path()).join("distro-home");
        std::fs::create_dir_all(&dhome).unwrap();
        let target = DistroTarget {
            home: dhome.clone(),
            bridge: "/mnt/c/stackade-hook.exe".into(),
        };
        let stopped = Profile {
            id: "stopped-distro".into(),
            name: STOPPED.into(),
            command: vec!["wsl.exe".into(), "-d".into(), STOPPED.into()],
            ..wsl_profile()
        };
        let r = rig_with(vec![stopped, wsl_profile()], |st| {
            st.with_running_distros(|| vec![DISTRO.to_string()])
                .with_distro_target(Some(target))
                .with_distro_which(|distro, words| {
                    assert_eq!(distro, DISTRO, "a stopped distro was asked for its CLIs");
                    Some(words.to_vec())
                })
        });
        let entry = |distro: &str| ManagedEntry {
            path: format!(r"\\wsl.localhost\{distro}\home\u\.claude\settings.json"),
            pointer: Some("/hooks/Stop/-".into()),
            changeset_id: "c".into(),
            applied_ms: 1,
        };
        managed::save(&r.home, &[entry(STOPPED), entry(DISTRO)]).unwrap();
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        let (homes, stopped, unanswered) = super::library_distros(&r.st);
        assert_eq!(homes, [(DISTRO.to_string(), dhome)]);
        assert_eq!(stopped, [STOPPED]);
        assert!(unanswered.is_empty(), "{unanswered:?}");
        let v = view_ok(&r.st, None).await;
        let waiting: Vec<_> = v.user_docs[0]
            .rows
            .iter()
            .filter(|x| x.state == CopyState::Waiting)
            .collect();
        assert_eq!(waiting.len(), 1, "{:?}", v.user_docs[0].rows);
        assert_eq!(waiting[0].distro.as_deref(), Some(STOPPED));
        assert_eq!(
            waiting[0].notes,
            ["StackadeStoppedDistro isn't running, so its copies wait."]
        );
    }

    #[tokio::test]
    async fn running_distro_copies_only_found_clis() {
        let dir = tempfile::tempdir().unwrap();
        let dhome = canonical(dir.path()).join("distro-home");
        std::fs::create_dir_all(&dhome).unwrap();
        let target = DistroTarget {
            home: dhome.clone(),
            bridge: "/mnt/c/stackade-hook.exe".into(),
        };
        let r = rig_with(vec![wsl_profile()], |st| {
            st.with_running_distros(|| vec![DISTRO.to_string()])
                .with_distro_target(Some(target))
                .with_distro_which(|_, words| Some(words.iter().filter(|w| w.as_str() == "claude").cloned().collect()))
        });
        managed_in(&r, &dhome.join(".claude").join("settings.json").to_string_lossy());
        let doc = r.home.join("instructions").join("security.md");
        write(&doc, &doc_text("s", "Be careful.\n"));
        let (status, body) = post(&r.st, "review", &serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let preview: ConfigPreview = serde_json::from_str(&body).unwrap();
        let in_distro: Vec<&str> = preview
            .files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| Path::new(p).starts_with(&dhome))
            .collect();
        assert_eq!(in_distro.len(), 1, "{:?}", preview.files);
        let want: PathBuf = [".claude", "rules", "stackade-security.md"].iter().collect();
        assert!(Path::new(in_distro[0]).ends_with(want), "{in_distro:?}");
        // The Windows level is planned too, and no distro copy is waiting.
        let v = view_ok(&r.st, None).await;
        assert!(v.user_docs[0].rows.iter().all(|x| x.state != CopyState::Waiting));
        drop(r);
    }

    #[tokio::test]
    async fn a_distro_that_does_not_answer_keeps_its_copies() {
        // `wsl.exe` timing out or failing says nothing about the distro's CLIs: its copies are neither extra nor removed.
        use std::sync::atomic::{AtomicBool, Ordering};
        static ANSWERS: AtomicBool = AtomicBool::new(true);
        let dir = tempfile::tempdir().unwrap();
        let dhome = canonical(dir.path()).join("distro-home");
        std::fs::create_dir_all(&dhome).unwrap();
        let target = DistroTarget {
            home: dhome.clone(),
            bridge: "/mnt/c/stackade-hook.exe".into(),
        };
        let r = rig_with(vec![wsl_profile()], |st| {
            st.with_running_distros(|| vec![DISTRO.to_string()])
                .with_distro_target(Some(target))
                .with_distro_which(|_, words| {
                    ANSWERS
                        .load(Ordering::SeqCst)
                        .then(|| words.iter().filter(|w| w.as_str() == "claude").cloned().collect())
                })
        });
        managed_in(&r, &dhome.join(".claude").join("settings.json").to_string_lossy());
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        let (status, body) = post(&r.st, "review", &serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        apply(&r.st, &serde_json::from_str(&body).unwrap());
        let copy = dhome.join(".claude").join("rules").join("stackade-security.md");
        assert!(copy.exists());
        assert_eq!(view_ok(&r.st, None).await.out_of_date, 0);
        ANSWERS.store(false, Ordering::SeqCst);
        let v = view_ok(&r.st, None).await;
        assert_eq!(v.out_of_date, 0, "{:?}", v.user_docs[0].rows);
        assert!(v.user_docs[0].rows.iter().all(|x| x.state != CopyState::Extra));
        // The distro isn't dropped without a word: the doc says its copies wait.
        let waiting: Vec<_> = v.user_docs[0]
            .rows
            .iter()
            .filter(|x| x.state == CopyState::Waiting)
            .collect();
        assert_eq!(waiting.len(), 1, "{:?}", v.user_docs[0].rows);
        assert_eq!(waiting[0].distro.as_deref(), Some(DISTRO));
        assert_eq!(
            waiting[0].notes,
            ["StackadeTestDistro didn't answer, so its copies wait."]
        );
        drop(r);
    }

    #[tokio::test]
    async fn a_running_distro_with_no_home_gets_a_waiting_row() {
        // `wsl.exe` didn't say where the distro's home is, so nothing in it is read; the doc says its copies wait.
        let r = rig_with(vec![wsl_profile()], |st| {
            st.with_running_distros(|| vec![DISTRO.to_string()])
                .with_distro_target(None)
        });
        managed_in(&r, r"\\wsl.localhost\StackadeTestDistro\home\u\.claude\settings.json");
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        let v = view_ok(&r.st, None).await;
        let waiting: Vec<_> = v.user_docs[0]
            .rows
            .iter()
            .filter(|x| x.state == CopyState::Waiting)
            .collect();
        assert_eq!(waiting.len(), 1, "{:?}", v.user_docs[0].rows);
        assert_eq!(waiting[0].cli, None);
        assert_eq!(
            waiting[0].notes,
            ["StackadeTestDistro didn't answer, so its copies wait."]
        );
    }

    #[test]
    fn a_distro_project_whose_distro_does_not_answer_reads_no_cli_as_missing() {
        // Found decides only the teammates note in a project; an unknown answer leaves the note out.
        let r = rig_with(vec![wsl_profile()], |st| st.with_distro_which(|_, _| None));
        write(
            &r.project.join(".stackade").join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        let place = super::read_project(&r.st, &r.project, Some(DISTRO), &[]).unwrap();
        assert_eq!(place.found, CLIS.to_vec());
    }

    #[test]
    fn a_project_with_no_docs_asks_for_no_clis() {
        // Found decides only notes on a doc's rows, so a project with none doesn't pay for the lookup, which in a
        // distro is a `wsl.exe` run per project on every view.
        let r = rig_with(vec![wsl_profile()], |st| {
            st.with_distro_which(|_, _| panic!("asked the distro for its CLIs"))
        });
        let place = super::read_project(&r.st, &r.project, Some(DISTRO), &[]).unwrap();
        assert!(place.found.is_empty());
    }

    #[tokio::test]
    async fn save_refuses_over_a_doc_whose_frontmatter_cant_be_read() {
        // Its keys read as the defaults, so a save would write those over what the file holds (here a merge conflict).
        let r = rig();
        let path = r.home.join("instructions").join("security.md");
        let text = "---\ndescription: 'ours'\n<<<<<<< HEAD\nclis: [claude]\n=======\nclis: [codex]\n>>>>>>> theirs\n---\nBe careful.\n";
        write(&path, text);
        let req = DocSave {
            old_name: Some("security".into()),
            ..save_of("security", "Be careful.\n")
        };
        let (status, body) = post(&r.st, "save", &req).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
        assert!(body.starts_with("Line "), "{body}");
        assert!(
            body.ends_with(" of the frontmatter can't be read. A save would replace it, so fix the file first."),
            "{body}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), text);
    }

    #[tokio::test]
    async fn a_doc_that_isnt_utf8_is_neither_copied_nor_saved_over() {
        // Saved as Windows-1252 outside StackADE: Review would put U+FFFD in every copy, and a save would replace the
        // file's own bytes with text the page never showed.
        let r = rig();
        let path = r.home.join("instructions").join("security.md");
        let bytes = b"---\ndescription: 'Caf\xe9'\nclis: [claude, codex]\n---\nCaf\xe9 rules.\n";
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        let sentence = "This doc isn't UTF-8 text, so StackADE doesn't read it.";
        let v = view_ok(&r.st, None).await;
        let listed = &v.user_docs[0].doc;
        assert_eq!(listed.error.as_deref(), Some(sentence));
        assert_eq!(listed.body, "");
        let (status, body) = post(&r.st, "review", &serde_json::json!({})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let preview: ConfigPreview = serde_json::from_str(&body).unwrap();
        assert!(
            preview.files.iter().all(|f| f.status != FileStatus::Changes),
            "{:?}",
            preview.files
        );
        let req = DocSave {
            old_name: Some("security".into()),
            expected_hash: Some(listed.hash.clone()),
            ..save_of("security", "Café rules.\n")
        };
        let (status, body) = post(&r.st, "save", &req).await;
        assert_eq!(
            (status, body.as_str()),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                "This doc isn't UTF-8 text, so StackADE doesn't read it. A save would replace it, so fix the file first."
            )
        );
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[tokio::test]
    async fn a_save_fixes_a_doc_holding_a_marker_line() {
        let r = rig();
        let path = r.home.join("instructions").join("security.md");
        write(
            &path,
            "---\ndescription: 's'\n---\nBe careful.\n<!-- stackade:end doc security -->\n",
        );
        let v = view_ok(&r.st, None).await;
        let listed = &v.user_docs[0].doc;
        assert_eq!(
            listed.error.as_deref(),
            Some("Line 2 marks StackADE's copies, so a doc can't hold it.")
        );
        let req = DocSave {
            old_name: Some("security".into()),
            expected_hash: Some(listed.hash.clone()),
            ..save_of("security", "Be careful.\n")
        };
        let (status, body) = post(&r.st, "save", &req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!fs::read_to_string(&path).unwrap().contains("stackade:end"));
    }

    fn link_dir(link: &Path, target: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, link).or_else(|_| {
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()?
                .status;
            status
                .success()
                .then_some(())
                .ok_or_else(|| std::io::Error::other("mklink /J failed"))
        });
    }

    #[tokio::test]
    async fn a_linked_stackade_folder_is_never_read_nor_written() {
        let r = rig();
        let outside = r.home.join("outside");
        write(
            &outside.join("instructions").join("secret.md"),
            &doc_text("x", "Private.\n"),
        );
        if let Err(e) = link_dir(&r.project.join(".stackade"), &outside) {
            eprintln!("skipped: no folder link here: {e}");
            return;
        }
        let sentence = "This project's .stackade folder links outside it, so StackADE doesn't read its docs.";
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!(v.project_note.as_deref(), Some(sentence));
        assert!(v.project_docs.is_empty() && v.project_orphans.is_empty());
        let project = r.project.to_string_lossy().into_owned();
        let mut save = save_of("api", "x\n");
        save.scope = stackade_protocol::instructions::DocScope::Project;
        save.project = Some(project.clone());
        let (status, body) = post(&r.st, "save", &save).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, sentence));
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": project})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, sentence));
        assert!(!outside.join("instructions").join("api.md").exists());
    }

    #[tokio::test]
    async fn a_project_at_a_user_home_is_never_read_nor_written() {
        // Its .claude/rules is the user level's own: the two levels would plan the same files, one deleting what the
        // other writes, and the project's Codex config would be the person's own.
        let r = rig();
        record(&r.home, &r.ext, 2).unwrap();
        write(
            &r.ext.join(".stackade").join("instructions").join("api.md"),
            &doc_text("a", "Use the API.\n"),
        );
        let sentence =
            "This project's harness folders are your own user-level ones, so StackADE doesn't read its docs.";
        let v = view_ok(&r.st, Some(&r.ext)).await;
        assert_eq!(v.project_note.as_deref(), Some(sentence));
        assert!(v.project_docs.is_empty() && v.project_orphans.is_empty());
        let project = r.ext.to_string_lossy().into_owned();
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": project})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, sentence));
        assert!(!r.ext.join(".claude").join("rules").join("stackade-api.md").exists());
        // Another project is read as before.
        write(
            &r.project.join(".stackade").join("instructions").join("api.md"),
            &doc_text("a", "Use the API.\n"),
        );
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!(v.project_note, None);
        assert_eq!(v.project_docs.len(), 1);
    }

    #[tokio::test]
    async fn a_linked_doc_is_never_saved_over() {
        let r = rig();
        let target = r.home.join("elsewhere");
        fs::create_dir_all(&target).unwrap();
        let dir = r.st.0.home.join("instructions");
        fs::create_dir_all(&dir).unwrap();
        if let Err(e) = link_dir(&dir.join("security.md"), &target) {
            eprintln!("skipped: no folder link here: {e}");
            return;
        }
        let v = view_ok(&r.st, None).await;
        let listed = &v.user_docs[0].doc;
        assert_eq!(listed.name, "security");
        let sentence = "This doc is a link to another file, so StackADE doesn't read it.";
        assert_eq!(listed.error.as_deref(), Some(sentence));
        let mut save = save_of("security", "Mine.\n");
        save.old_name = Some("security".into());
        save.expected_hash = Some(listed.hash.clone());
        let (status, body) = post(&r.st, "save", &save).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, sentence));
        assert!(fs::symlink_metadata(dir.join("security.md")).is_ok());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    }

    const PROJECT_UNREAD: &str = "StackADE can't read this project's instructions folder: it isn't a folder. The copies made from its docs stay as they are.";
    const USER_UNREAD: &str = "StackADE can't read your instructions folder: it isn't a folder. The copies made from its docs stay as they are.";

    /// Puts a file where the docs' folder was, so the folder's path is there and can't be listed. The docs go aside.
    fn make_unreadable(dir: &Path) {
        fs::rename(dir, dir.with_file_name("aside")).unwrap();
        fs::write(dir, "").unwrap();
    }

    /// A user doc `security` and a project doc `api`, each with its copies written. Answers Claude Code's copy of each.
    async fn both_levels(r: &Rig) -> (PathBuf, PathBuf) {
        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be careful.\n"),
        );
        write(
            &r.project.join(".stackade").join("instructions").join("api.md"),
            &doc_text("a", "Use the API.\n"),
        );
        let preview = reviewed(r, Some(&r.project)).await;
        apply(&r.st, &preview);
        let rules = |home: &Path| home.join(".claude").join("rules");
        let copies = (
            rules(&r.ext).join("stackade-security.md"),
            rules(&r.project).join("stackade-api.md"),
        );
        assert!(copies.0.exists() && copies.1.exists());
        copies
    }

    async fn reviewed(r: &Rig, project: Option<&Path>) -> ConfigPreview {
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": project})).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        serde_json::from_str(&body).unwrap()
    }

    fn all_under(preview: &ConfigPreview, root: &Path) -> bool {
        !preview.files.is_empty() && preview.files.iter().all(|f| Path::new(&f.path).starts_with(root))
    }

    /// What save, delete and both copy fixes of the doc answer.
    async fn writes_of(r: &Rig, scope: &str, name: &str) -> Vec<(StatusCode, String)> {
        let mut save = save_of("another", "x\n");
        save.scope = serde_json::from_value(scope.into()).unwrap();
        save.project = Some(r.project.to_string_lossy().into_owned());
        let doc = serde_json::json!({"scope": scope, "project": r.project, "name": name});
        let mut answers = vec![post(&r.st, "save", &save).await, post(&r.st, "delete", &doc).await];
        for take_copy in [false, true] {
            let fix = serde_json::json!({
                "scope": scope, "project": r.project, "name": name, "cli": "claude", "take_copy": take_copy,
            });
            answers.push(post(&r.st, "copy", &fix).await);
        }
        answers
    }

    #[tokio::test]
    async fn a_project_folder_that_cant_be_read_keeps_its_copies_and_the_user_level_is_reviewed() {
        let r = rig();
        let (user_copy, project_copy) = both_levels(&r).await;
        let codex = r.project.join(".codex").join("config.toml");
        let before = (fs::read(&project_copy).unwrap(), fs::read(&codex).unwrap());
        make_unreadable(&r.project.join(".stackade").join("instructions"));

        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!(v.project_note.as_deref(), Some(PROJECT_UNREAD));
        assert!(v.project_docs.is_empty() && v.project_orphans.is_empty(), "{v:?}");
        assert_eq!((v.out_of_date, v.user_docs.len()), (0, 1), "{v:?}");
        // With nothing else to review, Review says why instead of "the copies are up to date".
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": r.project})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, PROJECT_UNREAD));
        for answer in writes_of(&r, "project", "api").await {
            assert_eq!(answer, (StatusCode::CONFLICT, PROJECT_UNREAD.to_string()));
        }

        write(
            &r.home.join("instructions").join("security.md"),
            &doc_text("s", "Be very careful.\n"),
        );
        let preview = reviewed(&r, Some(&r.project)).await;
        assert!(all_under(&preview, &r.ext), "{:?}", preview.files);
        apply(&r.st, &preview);
        assert!(fs::read_to_string(&user_copy).unwrap().contains("Be very careful."));
        assert_eq!((fs::read(&project_copy).unwrap(), fs::read(&codex).unwrap()), before);
    }

    #[tokio::test]
    async fn a_user_folder_that_cant_be_read_keeps_its_copies_and_the_project_is_reviewed() {
        let r = rig();
        let (user_copy, project_copy) = both_levels(&r).await;
        let codex = r.ext.join(".codex").join("AGENTS.md");
        let before = (fs::read(&user_copy).unwrap(), fs::read(&codex).unwrap());
        let folder = r.home.join("instructions");
        make_unreadable(&folder);

        let v = view_ok(&r.st, Some(&r.project)).await;
        assert!(v.user_docs.is_empty(), "{v:?}");
        assert_eq!(v.user_note.as_deref(), Some(USER_UNREAD));
        assert!(v.user_orphans.is_empty(), "{:?}", v.user_orphans);
        assert_eq!(v.project_note, None);
        assert_eq!((v.out_of_date, v.project_docs.len()), (0, 1), "{v:?}");
        let (status, body) = post(&r.st, "review", &serde_json::json!({})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, USER_UNREAD));
        for answer in writes_of(&r, "user", "security").await {
            assert_eq!(answer, (StatusCode::CONFLICT, USER_UNREAD.to_string()));
        }

        write(
            &r.project.join(".stackade").join("instructions").join("api.md"),
            &doc_text("a", "Use the new API.\n"),
        );
        let preview = reviewed(&r, Some(&r.project)).await;
        assert!(all_under(&preview, &r.project), "{:?}", preview.files);
        apply(&r.st, &preview);
        assert!(fs::read_to_string(&project_copy).unwrap().contains("Use the new API."));
        assert_eq!((fs::read(&user_copy).unwrap(), fs::read(&codex).unwrap()), before);
    }

    #[tokio::test]
    async fn a_user_folder_that_cant_be_read_keeps_the_copies_in_a_distro() {
        let dir = tempfile::tempdir().unwrap();
        let dhome = canonical(dir.path()).join("distro-home");
        fs::create_dir_all(&dhome).unwrap();
        let target = DistroTarget {
            home: dhome.clone(),
            bridge: "/mnt/c/stackade-hook.exe".into(),
        };
        let r = rig_with(vec![wsl_profile()], |st| {
            st.with_running_distros(|| vec![DISTRO.to_string()])
                .with_distro_target(Some(target))
                .with_distro_which(|_, words| Some(words.to_vec()))
        });
        managed_in(&r, &dhome.join(".claude").join("settings.json").to_string_lossy());
        both_levels(&r).await;
        let copy = dhome.join(".claude").join("rules").join("stackade-security.md");
        assert!(copy.exists());
        make_unreadable(&r.home.join("instructions"));
        let v = view_ok(&r.st, None).await;
        assert_eq!((v.out_of_date, v.user_orphans.len()), (0, 0), "{v:?}");
        assert_eq!(v.user_note.as_deref(), Some(USER_UNREAD));
        let (status, body) = post(&r.st, "review", &serde_json::json!({})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, USER_UNREAD));
        assert!(copy.exists());
        drop(r);
    }

    /// A link at `link` whose target is gone. False when this PC lets a test make no link.
    fn dead_link(r: &Rig, link: &Path) -> bool {
        let target = r.home.join("gone");
        fs::create_dir_all(&target).unwrap();
        if let Err(e) = link_dir(link, &target) {
            eprintln!("skipped: no folder link here: {e}");
            return false;
        }
        fs::remove_dir(&target).unwrap();
        true
    }

    /// `project` can't be reached for `why`: it is left out with the reason, its writes are refused, and the person's
    /// own docs are still shown and reviewed.
    async fn left_out(r: &Rig, project: &Path, why: &str) {
        let note = format!(
            "StackADE can't read this project's instructions folder: {why}. The copies made from its docs stay as they are."
        );
        let v = view_ok(&r.st, Some(project)).await;
        assert_eq!(v.project_note.as_deref(), Some(note.as_str()));
        assert!(v.project_docs.is_empty() && v.project_orphans.is_empty(), "{v:?}");
        assert_eq!((v.out_of_date, v.user_docs.len()), (0, 1), "{v:?}");
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": project})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, note.as_str()));
        let mut save = save_of("another", "x\n");
        save.scope = stackade_protocol::instructions::DocScope::Project;
        save.project = Some(project.to_string_lossy().into_owned());
        let doc = serde_json::json!({"scope": "project", "project": project, "name": "api"});
        for (status, body) in [post(&r.st, "save", &save).await, post(&r.st, "delete", &doc).await] {
            assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, note.as_str()));
        }

        let user_doc = r.home.join("instructions").join("security.md");
        let before = fs::read(&user_doc).unwrap();
        write(&user_doc, &doc_text("s", "Be very careful.\n"));
        let preview = reviewed(r, Some(project)).await;
        assert!(all_under(&preview, &r.ext), "{:?}", preview.files);
        fs::write(&user_doc, before).unwrap();
    }

    #[tokio::test]
    async fn a_project_whose_docs_link_leads_nowhere_is_left_out_and_the_user_level_is_reviewed() {
        let r = rig();
        let (_, project_copy) = both_levels(&r).await;
        let before = fs::read(&project_copy).unwrap();
        let folder = r.project.join(".stackade");
        fs::rename(&folder, r.project.join("aside")).unwrap();
        if !dead_link(&r, &folder) {
            return;
        }
        left_out(&r, &r.project, ".stackade links to a folder that can't be reached").await;
        // The link is the instructions folder itself.
        fs::remove_dir(&folder).or_else(|_| fs::remove_file(&folder)).unwrap();
        fs::create_dir(&folder).unwrap();
        assert!(dead_link(&r, &folder.join("instructions")));
        let why = ".stackade/instructions links to a folder that can't be reached";
        left_out(&r, &r.project, why).await;
        assert_eq!(fs::read(&project_copy).unwrap(), before);
    }

    #[tokio::test]
    async fn a_dead_link_inside_a_folder_outside_the_project_is_still_a_link_outside_it() {
        let r = rig();
        let outside = r.home.join("outside");
        fs::create_dir(&outside).unwrap();
        if !dead_link(&r, &outside.join("instructions")) {
            return;
        }
        link_dir(&r.project.join(".stackade"), &outside).unwrap();
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!(v.project_note.as_deref(), Some(super::LINKED));
        let (status, body) = post(&r.st, "review", &serde_json::json!({"project": r.project})).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, super::LINKED));
    }

    #[tokio::test]
    async fn a_known_project_that_cant_be_reached_is_left_out_and_the_user_level_is_reviewed() {
        let r = rig();
        both_levels(&r).await;
        // The project's folder is a link, as a drive mounted in a folder is, and its drive is gone.
        let mounted = r.ext.join("mounted");
        if dead_link(&r, &mounted) {
            record(&r.home, &mounted, 2).unwrap();
            left_out(&r, &mounted, "~/mounted links to a folder that can't be reached").await;
        }
        if cfg!(windows)
            && let Some(drive) = ('D'..='Z').rev().find(|d| !Path::new(&format!(r"{d}:\")).exists())
        {
            let project = PathBuf::from(format!(r"{drive}:\stackade-test\repo"));
            record(&r.home, &project, 3).unwrap();
            left_out(&r, &project, "the drive or share it is on can't be reached").await;
        }
    }

    #[tokio::test]
    async fn a_known_project_whose_folder_was_deleted_is_404() {
        let r = rig();
        fs::remove_dir(&r.project).unwrap();
        let (status, body) = view(&r.st, Some(&r.project)).await;
        assert_eq!((status, body.as_str()), (StatusCode::NOT_FOUND, super::NOT_KNOWN));
    }

    #[tokio::test]
    async fn a_user_folder_link_that_leads_nowhere_is_named_from_the_persons_home() {
        let r = rig_with(Vec::new(), |st| {
            let above = st.0.home.parent().unwrap().to_path_buf();
            st.with_ext_home(above)
        });
        if !dead_link(&r, &r.home.join("instructions")) {
            return;
        }
        assert_eq!(
            view_ok(&r.st, None).await.user_note.as_deref(),
            Some(
                "StackADE can't read your instructions folder: ~/home/instructions links to a folder that can't be reached. The copies made from its docs stay as they are."
            )
        );
    }

    #[tokio::test]
    async fn a_folder_that_isnt_there_counts_as_empty() {
        let r = rig();
        both_levels(&r).await;
        fs::remove_dir_all(r.home.join("instructions")).unwrap();
        fs::remove_dir_all(r.project.join(".stackade")).unwrap();
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert_eq!((v.project_note.as_deref(), v.user_note.as_deref()), (None, None));
        let gone = |rows: &[stackade_protocol::instructions::CopyRow]| {
            !rows.is_empty() && rows.iter().all(|x| x.state == CopyState::Extra)
        };
        assert!(gone(&v.user_orphans) && gone(&v.project_orphans), "{v:?}");
        let preview = reviewed(&r, Some(&r.project)).await;
        assert_eq!(preview.files.len() as u32, v.out_of_date, "{:?}", preview.files);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_doc_another_program_holds_keeps_its_copies_and_the_others_are_reviewed() {
        use std::os::windows::fs::OpenOptionsExt;
        let r = rig();
        let (copy, _) = both_levels(&r).await;
        let before = fs::read(&copy).unwrap();
        let dir = r.home.join("instructions");
        write(&dir.join("style.md"), &doc_text("s", "Be brief.\n"));
        let held = fs::File::options()
            .read(true)
            .share_mode(0)
            .open(dir.join("security.md"))
            .unwrap();

        let why = "This doc can't be read: another program has it open.";
        let v = view_ok(&r.st, None).await;
        let listed: Vec<_> = v
            .user_docs
            .iter()
            .map(|d| (d.doc.name.as_str(), d.doc.error.as_deref()))
            .collect();
        assert_eq!(listed, [("security", Some(why)), ("style", None)]);
        let preview = reviewed(&r, None).await;
        assert!(
            preview.files.iter().any(|f| f.path.ends_with("stackade-style.md"))
                && !preview.files.iter().any(|f| f.path.ends_with("stackade-security.md")),
            "{:?}",
            preview.files
        );
        apply(&r.st, &preview);
        assert_eq!(fs::read(&copy).unwrap(), before);
        // Delete… would take the copies too, so it isn't offered a plan for a doc whose text nobody could read.
        let doc = serde_json::json!({"scope": "user", "name": "security"});
        let (status, body) = post(&r.st, "delete", &doc).await;
        assert_eq!((status, body.as_str()), (StatusCode::CONFLICT, why));
        drop(held);
        let (status, body) = post(&r.st, "delete", &doc).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    #[tokio::test]
    async fn codex_trust_notes_come_from_the_users_config() {
        let r = rig();
        write(
            &r.project.join(".stackade").join("instructions").join("api.md"),
            &doc_text("a", "Use the API.\n"),
        );
        let codex_note = |v: &LibraryView| {
            let row = v.project_docs[0]
                .rows
                .iter()
                .find(|x| x.cli.as_deref() == Some("codex"))
                .unwrap();
            row.notes.join(" | ")
        };
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert!(
            codex_note(&v).contains("Codex loads it once you trust this project in Codex."),
            "{}",
            codex_note(&v)
        );
        let key = r.project.to_string_lossy().replace('\\', "/");
        write(
            &r.ext.join(".codex").join("config.toml"),
            &format!("[projects.'{key}']\ntrust_level = \"untrusted\"\n"),
        );
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert!(
            codex_note(&v).contains("Codex doesn't trust this project, so it loads none of its instructions."),
            "{}",
            codex_note(&v)
        );
        write(
            &r.ext.join(".codex").join("config.toml"),
            &format!("[projects.'{key}']\ntrust_level = \"trusted\"\n"),
        );
        let v = view_ok(&r.st, Some(&r.project)).await;
        assert!(!codex_note(&v).contains("trust"), "{}", codex_note(&v));
    }

    #[tokio::test]
    async fn save_writes_a_project_doc_and_renames_it() {
        let r = rig();
        let project = r.project.to_string_lossy().into_owned();
        let mut req = save_of(
            "api",
            "Use the API.
",
        );
        req.scope = stackade_protocol::instructions::DocScope::Project;
        req.project = Some(project.clone());
        let (status, body) = post(&r.st, "save", &req).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let file = r.project.join(".stackade").join("instructions").join("api.md");
        assert!(std::fs::read_to_string(&file).unwrap().contains("enabled: true"));
        let saved: DocSaved = serde_json::from_str(&body).unwrap();
        assert_eq!(saved.view.project_docs.len(), 1);
        // A rename writes the new file and removes the old one; a name that differs by case only is refused.
        let hash = saved.view.project_docs[0].doc.hash.clone();
        let mut rename = req.clone();
        rename.old_name = Some("api".into());
        rename.expected_hash = Some(hash);
        rename.name = "API".into();
        let (status, body) = post(&r.st, "save", &rename).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(body, "A new name must differ by more than case.");
        rename.name = "rest-api".into();
        let (status, body) = post(&r.st, "save", &rename).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(!file.exists());
        assert!(file.with_file_name("rest-api.md").exists());
        // A project doc without its project is refused.
        let mut lost = req;
        lost.project = None;
        lost.name = "other".into();
        assert_eq!(post(&r.st, "save", &lost).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }

    #[tokio::test]
    async fn routes_refuse_without_the_bearer() {
        let r = rig();
        for (method, uri) in [
            ("GET", "/v1/instructions"),
            ("POST", "/v1/instructions/save"),
            ("POST", "/v1/instructions/review"),
            ("POST", "/v1/instructions/delete"),
            ("POST", "/v1/instructions/copy"),
        ] {
            let (status, _) = call(&r.st, method, uri, Some(serde_json::json!({})), false).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{method} {uri}");
        }
    }
}
