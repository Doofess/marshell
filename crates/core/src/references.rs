//! A project's references: aliases the person names in a prompt, each pointing to a file or folder inside the
//! project. They live in `<home>/projects/<id>/references.json`, where `<id>` is a hash of the project's root, so
//! nothing is written into the repo and no request names the file's location. `resolve` matches a prompt against
//! them in memory and keeps no prompt text.

use crate::config::hash::hash_bytes;
use crate::projects;
use crate::store::{self, Versioned};
use marshell_protocol::api::{Alias, AliasInfo, ProjectReferences, ReferenceNote, ReferencesUpdate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const FILE_NAME: &str = "references.json";
/// The most aliases a project has, and the most a note names.
pub const MAX_ALIASES: usize = 100;
pub const MAX_NOTE_ALIASES: usize = 8;
/// The most characters in a note (about 300 tokens).
pub const MAX_NOTE_CHARS: usize = 1200;
pub const MAX_NAME_CHARS: usize = 40;

/// The file's content.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RefDoc {
    /// The project's root as `project_id` saw it. A file whose root differs is not this project's.
    pub root: String,
    pub enabled: bool,
    pub aliases: Vec<Alias>,
}

impl Versioned for RefDoc {
    const VERSION: u32 = 1;
}

/// The file guard, as the references ask it before they touch a folder a program reported (ADR 0008): the project's
/// root, the checkout and each alias's path. A test hands over a fake one.
pub(crate) struct Guard<'a> {
    /// The text check: a network or device path, an installed WSL distro's share excepted. `Some` says why.
    pub(crate) refused: &'a dyn Fn(&str) -> Option<Refusal>,
    /// The walk: whether following the path would pass through a link the file guard refuses, one to a network
    /// location among them (`files::link_refusal`). `Some` says why.
    pub(crate) link_refusal: &'a dyn Fn(&Path) -> Option<Refusal>,
}

/// Why the guard refused a path, as the person is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// It is, or a link on the way leads to, a network location.
    Network,
    /// Any other refusal: a link Marshell can't follow safely.
    Link,
}

/// The sentence a refused `root` is answered with.
pub(crate) fn refusal_sentence(root: &str, refusal: Refusal) -> String {
    let why = match refusal {
        Refusal::Network => "it's on a network location",
        Refusal::Link => "it's reached through a link Marshell can't follow safely",
    };
    format!("Marshell won't use \"{root}\" for references: {why}.")
}

/// The kind of a refusal by the text check: a network path, or any other the guard refuses (a device path).
fn text_refusal(text: &str) -> Refusal {
    if crate::server::files::reads_as_network(text) {
        Refusal::Network
    } else {
        Refusal::Link
    }
}

/// The text check for a prompt's note, which has a time budget: WSL's distros are the ones it last named
/// (`files::remembered_distros`), so it never waits for `wsl.exe`.
fn refused_for_note(text: &str) -> Option<Refusal> {
    crate::server::files::refused_except_wsl_with(text, &crate::server::files::remembered_distros)
        .then(|| text_refusal(text))
}

/// The text check for a request from the app, which may wait up to 5 seconds for WSL to list its distros.
fn refused_for_request(text: &str) -> Option<Refusal> {
    crate::server::files::refused_except_wsl(text).then(|| text_refusal(text))
}

/// The file guard's walk against the disk (`files::link_refusal`).
fn link_refusal_on_disk(path: &Path) -> Option<Refusal> {
    crate::server::files::link_refusal(path).map(|why| match why {
        crate::server::files::LinkRefusal::Network => Refusal::Network,
        _ => Refusal::Link,
    })
}

impl Guard<'static> {
    /// The file guard against the disk, for a prompt's note.
    pub(crate) fn for_note() -> Self {
        Guard {
            refused: &refused_for_note,
            link_refusal: &link_refusal_on_disk,
        }
    }

    /// The file guard against the disk, for a request from the app.
    pub(crate) fn for_request() -> Self {
        Guard {
            refused: &refused_for_request,
            link_refusal: &link_refusal_on_disk,
        }
    }
}

impl Guard<'_> {
    /// Why `path` must not be touched, or None. The text is checked first, since the walk itself reads each folder on
    /// the way and a network path's first folder is on the network.
    pub(crate) fn refusal(&self, path: &Path) -> Option<Refusal> {
        let Some(text) = path.to_str() else {
            return Some(Refusal::Link);
        };
        (self.refused)(text).or_else(|| (self.link_refusal)(path))
    }

    /// Whether `path` must not be touched (`refusal`).
    pub(crate) fn off_limits(&self, path: &Path) -> bool {
        self.refusal(path).is_some()
    }
}

/// The root as the project's id and files keep it: canonical, links followed. Why `guard` refuses it when it does, so
/// nothing follows it.
fn guarded_root_text(root: &Path, guard: &Guard) -> Result<String, Refusal> {
    match guard.refusal(root) {
        Some(refusal) => Err(refusal),
        None => Ok(projects::canonical(root).to_string_lossy().into_owned()),
    }
}

/// `guarded_root_text` for a caller that names the root whatever the guard says (the note counter, the doctor): a
/// refused root is kept as it is written, never followed.
fn root_text(root: &Path) -> String {
    guarded_root_text(root, &Guard::for_note()).unwrap_or_else(|_| root.to_string_lossy().into_owned())
}

/// The first 16 hex characters of the SHA-256 of `text`, lowercased on Windows.
fn id_of(text: &str) -> String {
    let mut text = text.to_string();
    if cfg!(windows) {
        text = text.to_lowercase();
    }
    let mut id = hash_bytes(text.as_bytes());
    id.truncate(16);
    id
}

/// The first 16 hex characters of the SHA-256 of the canonical root, lowercased on Windows.
pub fn project_id(root: &Path) -> String {
    id_of(&root_text(root))
}

/// The references file of the project whose root is `text` (`guarded_root_text`).
fn file_of(home: &Path, text: &str) -> PathBuf {
    home.join("projects").join(id_of(text)).join(FILE_NAME)
}

/// The project's references. A missing file, or one kept for another root (a hash collision), is an empty,
/// disabled doc. The root is checked by the file guard before it is followed (`Guard::for_note`).
pub fn load(home: &Path, root: &Path) -> anyhow::Result<RefDoc> {
    load_with(home, root, &Guard::for_note())
}

/// `load` with `guard` as the file guard. A root it refuses has no references: an empty, disabled doc, and no file is
/// read.
fn load_with(home: &Path, root: &Path, guard: &Guard) -> anyhow::Result<RefDoc> {
    let Ok(text) = guarded_root_text(root, guard) else {
        return Ok(RefDoc {
            root: root.to_string_lossy().into_owned(),
            ..RefDoc::default()
        });
    };
    let found = store::read::<RefDoc>(&file_of(home, &text))?.filter(|doc| projects::same_path(&doc.root, &text));
    Ok(found.unwrap_or_else(|| RefDoc {
        root: text,
        ..RefDoc::default()
    }))
}

/// Whether any project's references may be on: a references file under the Marshell home that is turned on, or one
/// that can't be read (it may be). Reads the Marshell home alone, never a project's folder, so a prompt asks it before
/// it looks for the folder's project: with references off everywhere, nothing under the folder is read.
pub fn any_on(home: &Path) -> bool {
    let mut entries = match std::fs::read_dir(home.join("projects")) {
        Ok(entries) => entries,
        Err(err) => return err.kind() != std::io::ErrorKind::NotFound,
    };
    entries.any(|entry| {
        let Ok(entry) = entry else {
            return true;
        };
        match store::read::<RefDoc>(&entry.path().join(FILE_NAME)) {
            Ok(found) => found.is_some_and(|doc| doc.enabled),
            Err(_) => true,
        }
    })
}

/// Whether `path` stays inside the project by its text: relative, with no `..`, drive or share prefix.
fn is_relative_inside(path: &str) -> bool {
    let path = path.replace('\\', "/");
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    !(path.starts_with('/') || drive || path.split('/').any(|part| part == ".."))
}

/// Replaces the project's toggle and aliases. Names and paths are trimmed and `\` in a path becomes `/`. The `Err`
/// is the sentence to show the person. A path that doesn't exist is allowed: it shows as broken. The root is checked by
/// the file guard before it is followed (`Guard::for_request`).
pub fn save(home: &Path, update: &ReferencesUpdate) -> Result<(), String> {
    save_with(home, update, &Guard::for_request())
}

/// `save` with `guard` as the file guard. A root it refuses is refused: its id would be its unfollowed text, under
/// which no load would find the file.
fn save_with(home: &Path, update: &ReferencesUpdate, guard: &Guard) -> Result<(), String> {
    if update.aliases.len() > MAX_ALIASES {
        return Err(format!("A project can have at most {MAX_ALIASES} aliases."));
    }
    let mut aliases: Vec<Alias> = Vec::with_capacity(update.aliases.len());
    for given in &update.aliases {
        let name = given.name.trim();
        let path = given.path.trim();
        if name.is_empty() {
            return Err("An alias needs a name.".into());
        }
        if path.is_empty() {
            return Err("An alias needs a path.".into());
        }
        if name.chars().count() > MAX_NAME_CHARS {
            return Err(format!("A name can be at most {MAX_NAME_CHARS} characters."));
        }
        let lower = name.to_lowercase();
        if aliases.iter().any(|a| a.name.to_lowercase() == lower) {
            return Err(format!("Two aliases are named \"{name}\"."));
        }
        if !is_relative_inside(path) {
            return Err(format!("\"{path}\" isn't inside the project."));
        }
        aliases.push(Alias {
            name: name.to_string(),
            path: path.replace('\\', "/"),
        });
    }
    let root = Path::new(&update.root);
    let text = guarded_root_text(root, guard).map_err(|refusal| refusal_sentence(&update.root, refusal))?;
    let doc = RefDoc {
        root: text,
        enabled: update.enabled,
        aliases,
    };
    store::write(&file_of(home, &doc.root), &doc).map_err(|e| format!("The references can't be saved: {e}"))
}

/// The absolute path `path` means inside `checkout`, when it exists and stays inside (links followed). The checkout
/// and the path are each checked by `guard` before anything follows them: one it refuses is treated as missing.
fn locate(checkout: &Path, path: &str, guard: &Guard) -> Option<PathBuf> {
    if !is_relative_inside(path) {
        return None;
    }
    let joined = checkout.join(path.replace('/', std::path::MAIN_SEPARATOR_STR));
    // The walk of the joined path covers the checkout's own folders, which come first in it: the checkout followed
    // below is never one the walk would refuse.
    if guard.off_limits(&joined) {
        return None;
    }
    let real = std::fs::canonicalize(joined).ok()?;
    let base = std::fs::canonicalize(checkout).ok()?;
    // `canonical` drops Windows' `\\?\` prefix from the path that is shown.
    real.starts_with(&base).then(|| projects::canonical(&real))
}

/// The project's references with each alias's path checked against the project. The root and each path are checked by
/// the file guard before they are followed (`Guard::for_request`): one it refuses shows as broken.
pub fn info(home: &Path, root: &Path) -> anyhow::Result<ProjectReferences> {
    info_with(home, root, &Guard::for_request())
}

/// `info` with `guard` as the file guard.
fn info_with(home: &Path, root: &Path, guard: &Guard) -> anyhow::Result<ProjectReferences> {
    let doc = load_with(home, root, guard)?;
    let aliases = doc
        .aliases
        .iter()
        .map(|a| AliasInfo {
            name: a.name.clone(),
            path: a.path.clone(),
            exists: locate(root, &a.path, guard).is_some(),
        })
        .collect();
    Ok(ProjectReferences {
        root: doc.root,
        enabled: doc.enabled,
        aliases,
    })
}

/// Where `needle` first stands in `text` as a whole word (the characters just outside it are not alphanumeric) and
/// clear of the spans already taken.
fn find_word(text: &[char], needle: &[char], taken: &[(usize, usize)]) -> Option<usize> {
    if needle.is_empty() || needle.len() > text.len() {
        return None;
    }
    (0..=text.len() - needle.len()).find(|&at| {
        let end = at + needle.len();
        text[at..end] == *needle
            && (at == 0 || !text[at - 1].is_alphanumeric())
            && (end == text.len() || !text[end].is_alphanumeric())
            && taken.iter().all(|&(s, e)| end <= s || at >= e)
    })
}

/// The note for the aliases `prompt` names, with paths in `checkout`. None when references are off, nothing
/// matches, or no matching alias has a path that exists inside `checkout`. An alias is matched whole-word and
/// case-insensitively, the longest aliases first, so a shorter alias inside a longer match is not added. The note
/// names at most 8 aliases in prompt order, cut at a whole alias to fit 1,200 characters. `render` spells a path the
/// way the agent reads it (a WSL agent reads Linux paths); an alias whose path it can't spell is dropped like a
/// missing one. The checkout and each matched alias's path are checked by the file guard before they are followed
/// (`Guard::for_note`).
pub fn resolve(
    doc: &RefDoc,
    checkout: &Path,
    prompt: &str,
    render: &dyn Fn(&Path) -> Option<String>,
) -> Option<ReferenceNote> {
    resolve_with(doc, checkout, prompt, render, &Guard::for_note())
}

/// `resolve` with `guard` as the file guard.
fn resolve_with(
    doc: &RefDoc,
    checkout: &Path,
    prompt: &str,
    render: &dyn Fn(&Path) -> Option<String>,
    guard: &Guard,
) -> Option<ReferenceNote> {
    if !doc.enabled || doc.aliases.is_empty() {
        return None;
    }
    let text: Vec<char> = prompt.to_lowercase().chars().collect();
    let mut by_length: Vec<(Vec<char>, &Alias)> = doc
        .aliases
        .iter()
        .map(|a| (a.name.trim().to_lowercase().chars().collect(), a))
        .collect();
    by_length.sort_by_key(|(chars, _)| std::cmp::Reverse(chars.len()));

    let mut taken: Vec<(usize, usize)> = Vec::new();
    let mut hits: Vec<(usize, &Alias)> = Vec::new();
    for (chars, alias) in &by_length {
        if let Some(at) = find_word(&text, chars, &taken) {
            taken.push((at, at + chars.len()));
            hits.push((at, alias));
        }
    }
    hits.sort_by_key(|&(at, _)| at);

    // A matched alias whose path is gone, or leaves the checkout, is dropped after it took its span.
    let found: Vec<(&Alias, String)> = hits
        .into_iter()
        .filter_map(|(_, alias)| {
            let path = locate(checkout, &alias.path, guard)?;
            render(&path).map(|shown| (alias, shown))
        })
        .take(MAX_NOTE_ALIASES)
        .collect();

    let parts: Vec<String> = found
        .iter()
        .map(|(alias, path)| format!("'{}' = {}", alias.name, path))
        .collect();
    let mut count = parts.len();
    let build = |n: usize| format!("References: {}.", parts[..n].join("; "));
    while count > 0 && build(count).chars().count() > MAX_NOTE_CHARS {
        count -= 1;
    }
    if count == 0 {
        return None;
    }
    Some(ReferenceNote {
        names: found[..count].iter().map(|(alias, _)| alias.name.clone()).collect(),
        note: build(count),
    })
}

/// How many days back the counter keeps and reports.
pub const NOTE_DAYS: u64 = 30;
const DAY_MS: u64 = 86_400_000;
const NOTES_FILE: &str = "reference-notes.json";

/// One day's count: how many notes were added, their size in characters, and how many notes each alias was in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct NoteDay {
    day: u64,
    notes: u32,
    chars: u64,
    aliases: BTreeMap<String, u32>,
}

/// `reference-notes.json`'s content: alias names and numbers, never a prompt or a note.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct NoteDoc {
    root: String,
    days: Vec<NoteDay>,
}

impl Versioned for NoteDoc {
    const VERSION: u32 = 1;
}

/// One counter file is read, changed and written at a time in this process, so two notes sent together lose no count.
static NOTES_LOCK: Mutex<()> = Mutex::new(());

/// The note counter of the project whose root is `text` (`root_text`).
fn notes_file(home: &Path, text: &str) -> PathBuf {
    home.join("projects").join(id_of(text)).join(NOTES_FILE)
}

/// Whether `day` is inside the window that ends on `today`: not after it, and at most `NOTE_DAYS` before it. The
/// window is 31 calendar days, so a note exactly 30 days old still counts. A day after today (a count recorded while
/// the clock was set ahead) is outside.
fn in_window(day: u64, today: u64) -> bool {
    day <= today && today - day <= NOTE_DAYS
}

/// Counts one sent note for the project. Holds alias names and numbers, never the prompt or the note.
pub fn record_note(home: &Path, root: &Path, note: &ReferenceNote, now_ms: u64) -> anyhow::Result<()> {
    let today = now_ms / DAY_MS;
    let text = root_text(root);
    let path = notes_file(home, &text);
    // The lock covers the read and the write and is never held across an `.await`: this runs on a blocking thread.
    let _guard = NOTES_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // A file that is missing, doesn't parse or belongs to another root is started again; `store::write` still refuses
    // to replace one a newer Marshell wrote. Any other read error (a sharing violation while an indexer or antivirus
    // holds the file) is returned and this note goes uncounted: starting again would write over 30 days of counts.
    // `store::read` can't tell that error from a parse failure, so the bytes are tried first.
    match std::fs::read(&path) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    let mut doc = store::read::<NoteDoc>(&path)
        .unwrap_or(None)
        .filter(|doc| projects::same_path(&doc.root, &text))
        .unwrap_or_else(|| NoteDoc {
            root: text,
            days: Vec::new(),
        });
    doc.days.retain(|d| in_window(d.day, today));
    let index = match doc.days.iter().position(|d| d.day == today) {
        Some(index) => index,
        None => {
            doc.days.push(NoteDay {
                day: today,
                ..NoteDay::default()
            });
            doc.days.len() - 1
        }
    };
    let day = &mut doc.days[index];
    day.notes = day.notes.saturating_add(1);
    day.chars = day.chars.saturating_add(note.note.chars().count() as u64);
    let names: BTreeSet<&str> = note.names.iter().map(String::as_str).collect();
    for name in names {
        let count = day.aliases.entry(name.to_string()).or_insert(0);
        *count = count.saturating_add(1);
    }
    store::write(&path, &doc)
}

/// What the counter holds for a project over the last 30 days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteTotals {
    pub notes: u32,
    pub chars: u64,
    /// The alias that was in the most notes, and in how many. A tie goes to the first by name.
    pub top_alias: Option<(String, u32)>,
}

/// The last 30 days' totals, or None with no note in them (or no readable counter).
pub fn note_totals(home: &Path, root: &Path, now_ms: u64) -> Option<NoteTotals> {
    let text = root_text(root);
    let doc = store::read::<NoteDoc>(&notes_file(home, &text))
        .ok()??
        .filter_root(&text)?;
    let today = now_ms / DAY_MS;
    let (mut notes, mut chars) = (0u32, 0u64);
    let mut aliases: BTreeMap<&str, u32> = BTreeMap::new();
    for day in doc.days.iter().filter(|d| in_window(d.day, today)) {
        notes = notes.saturating_add(day.notes);
        chars = chars.saturating_add(day.chars);
        for (name, count) in &day.aliases {
            let total = aliases.entry(name).or_insert(0);
            *total = total.saturating_add(*count);
        }
    }
    if notes == 0 {
        return None;
    }
    let mut top: Option<(&str, u32)> = None;
    for (name, count) in aliases {
        if top.is_none_or(|(_, best)| count > best) {
            top = Some((name, count));
        }
    }
    Some(NoteTotals {
        notes,
        chars,
        top_alias: top.map(|(name, count)| (name.to_string(), count)),
    })
}

impl NoteDoc {
    fn filter_root(self, root: &str) -> Option<Self> {
        projects::same_path(&self.root, root).then_some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use marshell_protocol::api::{Alias, ReferencesUpdate};
    use std::path::{Path, PathBuf};

    fn alias(name: &str, path: &str) -> Alias {
        Alias {
            name: name.into(),
            path: path.into(),
        }
    }

    fn doc(enabled: bool, aliases: &[(&str, &str)]) -> RefDoc {
        RefDoc {
            root: String::new(),
            enabled,
            aliases: aliases.iter().map(|(n, p)| alias(n, p)).collect(),
        }
    }

    /// A checkout with `src/LoginButton.tsx` and a few more files. Returns the folder and its canonical path.
    fn checkout() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let root = projects::canonical(dir.path());
        std::fs::create_dir_all(root.join("src")).unwrap();
        for file in [
            "LoginButton.tsx",
            "Login.tsx",
            "a.rs",
            "b.rs",
            "c.rs",
            "d.rs",
            "e.rs",
            "f.rs",
            "g.rs",
            "h.rs",
            "i.rs",
            "j.rs",
        ] {
            std::fs::write(root.join("src").join(file), "x").unwrap();
        }
        (dir, root)
    }

    /// How a Windows tab spells a path.
    fn plain(path: &Path) -> Option<String> {
        Some(path.display().to_string())
    }

    fn display(root: &Path, rel: &str) -> String {
        projects::canonical(&root.join(rel)).to_string_lossy().into_owned()
    }

    fn update(root: &Path, enabled: bool, aliases: Vec<Alias>) -> ReferencesUpdate {
        ReferencesUpdate {
            root: root.to_string_lossy().into_owned(),
            enabled,
            aliases,
        }
    }

    #[test]
    fn matches_whole_words_in_any_case() {
        let (_dir, root) = checkout();
        let d = doc(true, &[("login button", "src/LoginButton.tsx")]);
        let got = resolve(&d, &root, "Fix the Login Button now", &plain).unwrap();
        assert_eq!(got.names, vec!["login button".to_string()]);
        assert_eq!(
            got.note,
            format!(
                "References: 'login button' = {}.",
                display(&root, "src/LoginButton.tsx")
            )
        );
        // Punctuation next to the alias is a word edge.
        assert!(resolve(&d, &root, "(login button), please", &plain).is_some());
        assert!(resolve(&d, &root, "login button", &plain).is_some());
    }

    #[test]
    fn resolve_renders_paths_with_the_given_function() {
        let (_dir, root) = checkout();
        let d = doc(true, &[("a", "src/a.rs"), ("b", "src/b.rs")]);
        let a = root.join("src").join("a.rs");
        let render = |path: &Path| (path == a.as_path()).then(|| "/mnt/c/p/src/a.rs".to_string());
        let got = resolve(&d, &root, "a and b", &render).unwrap();
        // The alias whose path can't be rendered is dropped like a missing file.
        assert_eq!(got.names, vec!["a".to_string()]);
        assert_eq!(got.note, "References: 'a' = /mnt/c/p/src/a.rs.");
        assert_eq!(resolve(&d, &root, "b", &render), None);
    }

    #[test]
    fn ignores_part_of_a_word_and_plurals() {
        let (_dir, root) = checkout();
        let d = doc(true, &[("login button", "src/LoginButton.tsx")]);
        for prompt in [
            "loginbuttons",
            "relogin button",
            "login buttons",
            "xlogin button",
            "login buttonx",
        ] {
            assert_eq!(resolve(&d, &root, prompt, &plain), None, "{prompt}");
        }
    }

    #[test]
    fn a_shorter_alias_inside_a_longer_match_is_skipped() {
        let (_dir, root) = checkout();
        let d = doc(
            true,
            &[("login", "src/Login.tsx"), ("login button", "src/LoginButton.tsx")],
        );
        let got = resolve(&d, &root, "the login button", &plain).unwrap();
        assert_eq!(got.names, vec!["login button".to_string()]);
        // Used on its own, the shorter alias still matches.
        let got = resolve(&d, &root, "the login page and the login button", &plain).unwrap();
        assert_eq!(got.names, vec!["login".to_string(), "login button".to_string()]);
    }

    #[test]
    fn aliases_are_listed_in_prompt_order_and_capped() {
        let (_dir, root) = checkout();
        let names = ["ka", "kb", "kc", "kd", "ke", "kf", "kg", "kh", "ki", "kj"];
        let files = [
            "a.rs", "b.rs", "c.rs", "d.rs", "e.rs", "f.rs", "g.rs", "h.rs", "i.rs", "j.rs",
        ];
        let pairs: Vec<(&str, String)> = names.iter().zip(files).map(|(n, f)| (*n, format!("src/{f}"))).collect();
        let pairs: Vec<(&str, &str)> = pairs.iter().map(|(n, p)| (*n, p.as_str())).collect();
        let d = doc(true, &pairs);
        // The prompt names them in reverse order.
        let prompt = "kj ki kh kg kf ke kd kc kb ka";
        let got = resolve(&d, &root, prompt, &plain).unwrap();
        assert_eq!(got.names, ["kj", "ki", "kh", "kg", "kf", "ke", "kd", "kc"]);
        assert!(got.note.chars().count() <= 1200);
        assert!(got.note.starts_with("References: 'kj' = "));
        assert!(got.note.ends_with('.'));
    }

    #[test]
    fn the_note_is_cut_at_a_whole_alias() {
        let (_dir, root) = checkout();
        let long = "n".repeat(150);
        let mut pairs = Vec::new();
        for i in 0..8 {
            let rel = format!("src/{long}{i}.txt");
            std::fs::write(root.join(&rel), "x").unwrap();
            pairs.push((format!("w{i}"), rel));
        }
        let d = RefDoc {
            root: String::new(),
            enabled: true,
            aliases: pairs.iter().map(|(n, p)| alias(n, p)).collect(),
        };
        let got = resolve(&d, &root, "w0 w1 w2 w3 w4 w5 w6 w7", &plain).unwrap();
        assert!(got.note.chars().count() <= 1200, "{}", got.note.chars().count());
        assert!(!got.names.is_empty() && got.names.len() < 8, "{:?}", got.names);
        // Every kept alias is whole, and the first ones are kept.
        let expected: Vec<String> = got
            .names
            .iter()
            .map(|n| {
                let i: usize = n[1..].parse().unwrap();
                format!("'{n}' = {}", display(&root, &pairs[i].1))
            })
            .collect();
        assert_eq!(got.note, format!("References: {}.", expected.join("; ")));
        assert_eq!(got.names[0], "w0");
    }

    #[test]
    fn a_missing_or_escaping_path_is_never_sent() {
        let (dir, root) = checkout();
        let missing = doc(true, &[("gone", "src/gone.rs")]);
        assert_eq!(resolve(&missing, &root, "see gone", &plain), None);
        let up = doc(true, &[("up", "../x")]);
        assert_eq!(resolve(&up, &root, "see up", &plain), None);
        // An absolute path is refused even when it points inside the checkout.
        let inside = root.join("src").join("a.rs").to_string_lossy().into_owned();
        let abs = doc(true, &[("abs", &inside)]);
        assert_eq!(resolve(&abs, &root, "see abs", &plain), None);
        // The good alias still goes when a broken one is named beside it.
        let mixed = doc(true, &[("gone", "src/gone.rs"), ("ok", "src/a.rs")]);
        let got = resolve(&mixed, &root, "gone and ok", &plain).unwrap();
        assert_eq!(got.names, vec!["ok".to_string()]);
        drop(dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_checkout_is_never_sent() {
        let (_dir, root) = checkout();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("src").join("out")).unwrap();
        let d = doc(true, &[("secret", "src/out/secret.txt")]);
        assert_eq!(resolve(&d, &root, "read secret", &plain), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_junction_out_of_the_checkout_is_never_sent() {
        let (_dir, root) = checkout();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), "x").unwrap();
        let link = root.join("src").join("out");
        let made = std::process::Command::new("cmd")
            .arg("/C")
            .arg("mklink")
            .arg("/J")
            .arg(&link)
            .arg(outside.path())
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
        assert!(link.join("secret.txt").exists(), "the junction reaches the file");
        let d = doc(true, &[("secret", "src/out/secret.txt")]);
        assert_eq!(resolve(&d, &root, "read secret", &plain), None);
        let home = tempfile::tempdir().unwrap();
        save(home.path(), &update(&root, true, d.aliases.clone())).unwrap();
        let shown = info(home.path(), &root).unwrap();
        assert!(!shown.aliases[0].exists, "{:?}", shown.aliases);
        // Remove the junction itself first, so cleanup never walks into the target.
        std::fs::remove_dir(&link).unwrap();
    }

    /// The text check of `Guard::for_note` without asking WSL: a network or device path is refused.
    fn text_refused(text: &str) -> Option<Refusal> {
        crate::server::refused(text).then_some(Refusal::Network)
    }

    /// A walk that refuses nothing.
    fn open_walk(_: &Path) -> Option<Refusal> {
        None
    }

    // #504: an alias's path is walked by the file guard before it is followed, so a link on the way to a network
    // location (a junction to `\\host\share`) is never read or stat'ed, and the alias is dropped like a missing one.
    #[test]
    fn an_alias_the_walk_refuses_is_never_sent() {
        let (_dir, root) = checkout();
        let d = doc(true, &[("a", "src/a.rs"), ("b", "src/b.rs")]);
        let refused = root.join("src").join("a.rs");
        let asked = std::cell::RefCell::new(Vec::new());
        let walk = |path: &Path| {
            asked.borrow_mut().push(path.to_path_buf());
            (path == refused).then_some(Refusal::Network)
        };
        let guard = Guard {
            refused: &text_refused,
            link_refusal: &walk,
        };
        let got = resolve_with(&d, &root, "a and b", &plain, &guard).unwrap();
        assert_eq!(got.names, vec!["b".to_string()]);
        assert!(asked.borrow().contains(&refused), "{:?}", asked.borrow());
        // The same alias, when the walk lets it through, is sent.
        let open = Guard {
            refused: &text_refused,
            link_refusal: &open_walk,
        };
        let got = resolve_with(&d, &root, "a and b", &plain, &open).unwrap();
        assert_eq!(got.names, vec!["a".to_string(), "b".to_string()]);
    }

    // #504: a project's root behind a link the walk refuses is never followed to find its id: it has no references,
    // even when they were saved, and turned on, while it was local.
    #[test]
    fn a_root_the_walk_refuses_has_no_references() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        save(home.path(), &update(&root, true, vec![alias("a", "src/a.rs")])).unwrap();
        let asked = std::cell::RefCell::new(Vec::new());
        let walk = |path: &Path| {
            asked.borrow_mut().push(path.to_path_buf());
            Some(Refusal::Link)
        };
        let guard = Guard {
            refused: &text_refused,
            link_refusal: &walk,
        };
        let got = load_with(home.path(), &root, &guard).unwrap();
        assert!(!got.enabled && got.aliases.is_empty(), "{got:?}");
        assert_eq!(*asked.borrow(), vec![root.clone()]);
        let open = Guard {
            refused: &text_refused,
            link_refusal: &open_walk,
        };
        assert!(load_with(home.path(), &root, &open).unwrap().enabled);
    }

    // #504: a root or checkout the text check refuses (a network path) is refused by its text alone, before the walk,
    // which would itself read the share's first folder. Here the text check refuses a local checkout that the fake
    // walk would let through, so without the text check its references would load and its alias would be sent.
    #[test]
    fn a_root_or_checkout_the_text_check_refuses_is_refused_before_the_walk() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        save(home.path(), &update(&root, true, vec![alias("a", "src/a.rs")])).unwrap();
        let shown = root.to_string_lossy().into_owned();
        let text = |t: &str| t.starts_with(shown.as_str()).then_some(Refusal::Network);
        let asked = std::cell::Cell::new(0);
        let walk = |_: &Path| {
            asked.set(asked.get() + 1);
            None
        };
        let guard = Guard {
            refused: &text,
            link_refusal: &walk,
        };
        let got = load_with(home.path(), &root, &guard).unwrap();
        assert!(!got.enabled && got.aliases.is_empty(), "{got:?}");
        let d = doc(true, &[("a", "src/a.rs")]);
        assert_eq!(resolve_with(&d, &root, "a", &plain, &guard), None);
        assert_eq!(asked.get(), 0, "the walk was asked about a path its text refused");
    }

    // #504: the app's list shows an alias whose path the walk refuses as broken, never following it.
    #[test]
    fn info_shows_an_alias_the_walk_refuses_as_broken() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let aliases = vec![alias("a", "src/a.rs"), alias("b", "src/b.rs")];
        save(home.path(), &update(&root, true, aliases)).unwrap();
        let refused = root.join("src").join("a.rs");
        let walk = |path: &Path| (path == refused).then_some(Refusal::Link);
        let guard = Guard {
            refused: &text_refused,
            link_refusal: &walk,
        };
        let got = info_with(home.path(), &root, &guard).unwrap();
        let seen: Vec<(&str, bool)> = got.aliases.iter().map(|a| (a.name.as_str(), a.exists)).collect();
        assert_eq!(seen, [("a", false), ("b", true)]);
    }

    // #504: a root the guard refuses is never saved: its id would be its unfollowed text, a file no load finds. The
    // sentence says why, by the guard's refusal.
    #[test]
    fn a_root_the_guard_refuses_is_never_saved() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let shown = root.to_string_lossy().into_owned();
        for (refusal, why) in [
            (Refusal::Network, "it's on a network location"),
            (
                Refusal::Link,
                "it's reached through a link Marshell can't follow safely",
            ),
        ] {
            let walk = |_: &Path| Some(refusal);
            let guard = Guard {
                refused: &text_refused,
                link_refusal: &walk,
            };
            assert_eq!(
                save_with(home.path(), &update(&root, true, vec![alias("a", "src/a.rs")]), &guard),
                Err(format!("Marshell won't use \"{shown}\" for references: {why}."))
            );
        }
        assert!(!home.path().join("projects").exists());
    }

    // #504: the text check names a network path as one, and any other path it refuses as one it can't follow.
    #[test]
    fn the_text_check_says_why() {
        let guard = Guard::for_request();
        assert_eq!(
            guard.refusal(Path::new(r"\\sharehost.invalid\share\p")),
            Some(Refusal::Network)
        );
        assert_eq!(guard.refusal(Path::new(r"\\?\Volume{x}\p")), Some(Refusal::Link));
    }

    // #504: whether any project has its references on is read from the Marshell home alone, so a prompt with them off
    // everywhere reads nothing under its folder.
    #[test]
    fn any_on_reads_the_home_alone() {
        let (_dir, root) = checkout();
        let (_other_dir, other) = checkout();
        let home = tempfile::tempdir().unwrap();
        assert!(!any_on(home.path()), "an empty home");
        // A counter alone is no references file.
        record_note(home.path(), &root, &note(&["a"], "n"), DAY).unwrap();
        save(home.path(), &update(&root, false, vec![alias("a", "src/a.rs")])).unwrap();
        assert!(!any_on(home.path()), "references saved off");
        save(home.path(), &update(&other, true, vec![alias("a", "src/a.rs")])).unwrap();
        assert!(any_on(home.path()), "another project's references on");
        save(home.path(), &update(&other, false, vec![])).unwrap();
        assert!(!any_on(home.path()), "turned off again");
    }

    // #504: a references file that can't be read may be on, so the gate lets the prompt through to `load`, which
    // decides as it did before.
    #[test]
    fn a_references_file_that_cant_be_read_may_be_on() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("projects").join("0123456789abcdef");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(FILE_NAME), "not json").unwrap();
        assert!(any_on(home.path()));
    }

    // #504: the note and the app's list ask the real file guard. A link inside the checkout whose target is spelt by
    // its volume (`\\?\Volume{…}\…`) is one it refuses, as it refuses a link to `\\host\share`, though this one leads
    // back to the checkout on this PC's own disk: a regressed guard follows it there, never to a network.
    #[cfg(windows)]
    #[test]
    fn a_link_the_file_guard_refuses_is_never_sent() {
        let (_dir, root) = checkout();
        let text = root.join("src").to_string_lossy().into_owned();
        let (drive, below) = text.split_once(r":\").unwrap();
        let out = std::process::Command::new("mountvol")
            .arg(format!(r"{drive}:\"))
            .arg("/L")
            .output()
            .unwrap();
        let volume = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(volume.starts_with(r"\\?\Volume{"), "{volume:?}");
        let link = root.join("vol");
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(format!(r"{volume}{below}"))
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stdout));
        assert!(link.join("a.rs").exists(), "the link reaches the file");
        let d = doc(true, &[("a", "vol/a.rs"), ("b", "src/b.rs")]);
        let got = resolve(&d, &root, "a and b", &plain).unwrap();
        assert_eq!(got.names, vec!["b".to_string()]);
        let home = tempfile::tempdir().unwrap();
        save(home.path(), &update(&root, true, d.aliases.clone())).unwrap();
        let shown = info(home.path(), &root).unwrap();
        let seen: Vec<(&str, bool)> = shown.aliases.iter().map(|a| (a.name.as_str(), a.exists)).collect();
        assert_eq!(seen, [("a", false), ("b", true)]);
        // Remove the link itself first, so cleanup never walks into the target.
        std::fs::remove_dir(&link).unwrap();
    }

    #[test]
    fn disabled_sends_nothing() {
        let (_dir, root) = checkout();
        let d = doc(false, &[("login button", "src/LoginButton.tsx")]);
        assert_eq!(resolve(&d, &root, "Fix the Login Button now", &plain), None);
    }

    #[test]
    fn save_refuses_bad_updates() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let try_save = |aliases: Vec<Alias>| save(home.path(), &update(&root, true, aliases));

        assert_eq!(
            try_save(vec![alias("  ", "src/a.rs")]),
            Err("An alias needs a name.".into())
        );
        assert_eq!(try_save(vec![alias("a", "  ")]), Err("An alias needs a path.".into()));
        let long = "x".repeat(41);
        assert_eq!(
            try_save(vec![alias(&long, "src/a.rs")]),
            Err("A name can be at most 40 characters.".into())
        );
        // Forty characters is fine, and characters are counted, not bytes.
        assert_eq!(try_save(vec![alias(&"é".repeat(40), "src/a.rs")]), Ok(()));
        assert_eq!(
            try_save(vec![alias("Login", "src/a.rs"), alias(" login ", "src/b.rs")]),
            Err("Two aliases are named \"login\".".into())
        );
        assert_eq!(
            try_save(vec![alias("up", "../x")]),
            Err("\"../x\" isn't inside the project.".into())
        );
        assert_eq!(
            try_save(vec![alias("up", "src/../../x")]),
            Err("\"src/../../x\" isn't inside the project.".into())
        );
        assert_eq!(
            try_save(vec![alias("abs", "/etc/passwd")]),
            Err("\"/etc/passwd\" isn't inside the project.".into())
        );
        assert_eq!(
            try_save(vec![alias("drive", "C:/Windows")]),
            Err("\"C:/Windows\" isn't inside the project.".into())
        );
        assert_eq!(
            try_save(vec![alias("unc", "\\\\server\\share")]),
            Err("\"\\\\server\\share\" isn't inside the project.".into())
        );
        // More than 100 is refused first, before the per-alias checks.
        let many: Vec<Alias> = (0..101).map(|_| alias("", "")).collect();
        assert_eq!(try_save(many), Err("A project can have at most 100 aliases.".into()));
        // Exactly 100 is fine.
        let hundred: Vec<Alias> = (0..100).map(|i| alias(&format!("n{i}"), "src/a.rs")).collect();
        assert_eq!(try_save(hundred), Ok(()));
    }

    #[test]
    fn save_trims_and_stores_forward_slashes() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        save(
            home.path(),
            &update(&root, true, vec![alias("  Login Button ", "  src\\LoginButton.tsx ")]),
        )
        .unwrap();
        let loaded = load(home.path(), &root).unwrap();
        assert_eq!(loaded.aliases, vec![alias("Login Button", "src/LoginButton.tsx")]);
    }

    #[test]
    fn save_then_load_round_trips() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let empty = load(home.path(), &root).unwrap();
        assert!(!empty.enabled && empty.aliases.is_empty());

        let aliases = vec![alias("login button", "src/LoginButton.tsx"), alias("src", "src")];
        save(home.path(), &update(&root, true, aliases.clone())).unwrap();
        let loaded = load(home.path(), &root).unwrap();
        assert!(loaded.enabled);
        assert_eq!(loaded.aliases, aliases);
        assert_eq!(loaded.root, projects::canonical(&root).to_string_lossy());
    }

    #[test]
    fn info_marks_broken_paths() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        // A path that isn't there is allowed in a save.
        save(
            home.path(),
            &update(
                &root,
                true,
                vec![
                    alias("ok", "src/a.rs"),
                    alias("folder", "src"),
                    alias("gone", "src/gone.rs"),
                ],
            ),
        )
        .unwrap();
        let got = info(home.path(), &root).unwrap();
        assert!(got.enabled);
        let seen: Vec<(&str, bool)> = got.aliases.iter().map(|a| (a.name.as_str(), a.exists)).collect();
        assert_eq!(seen, [("ok", true), ("folder", true), ("gone", false)]);
        assert_eq!(got.root, projects::canonical(&root).to_string_lossy());
    }

    #[test]
    fn the_file_lives_under_the_root_hash() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let id = project_id(&root);
        assert_eq!(id.len(), 16);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
        save(home.path(), &update(&root, true, vec![alias("a", "src/a.rs")])).unwrap();
        assert!(home.path().join("projects").join(&id).join("references.json").is_file());
        #[cfg(windows)]
        {
            let shouted = PathBuf::from(root.to_string_lossy().to_uppercase());
            assert_eq!(project_id(&shouted), id);
        }
        let (_other_dir, other) = checkout();
        assert_ne!(project_id(&other), id);
    }

    #[test]
    fn a_doc_for_another_root_is_treated_as_missing() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let path = home
            .path()
            .join("projects")
            .join(project_id(&root))
            .join("references.json");
        let stranger = RefDoc {
            root: "/somewhere/else".into(),
            enabled: true,
            aliases: vec![alias("a", "src/a.rs")],
        };
        crate::store::write(&path, &stranger).unwrap();
        let got = load(home.path(), &root).unwrap();
        assert!(!got.enabled && got.aliases.is_empty());
    }

    const DAY: u64 = 86_400_000;

    fn note(names: &[&str], text: &str) -> ReferenceNote {
        ReferenceNote {
            names: names.iter().map(|n| n.to_string()).collect(),
            note: text.into(),
        }
    }

    fn notes_file(home: &Path, root: &Path) -> PathBuf {
        home.join("projects")
            .join(project_id(root))
            .join("reference-notes.json")
    }

    #[test]
    fn a_note_is_counted_with_its_aliases() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let first = note(
            &["app", "login"],
            "References: 'app' = /p/src/a.rs; 'login' = /p/src/b.rs.",
        );
        let second = note(&["app"], "References: 'app' = /p/src/a.rs.");
        record_note(home.path(), &root, &first, 5 * DAY + 10).unwrap();
        record_note(home.path(), &root, &second, 5 * DAY + 20).unwrap();
        let totals = note_totals(home.path(), &root, 5 * DAY + 30).unwrap();
        assert_eq!(
            totals,
            NoteTotals {
                notes: 2,
                chars: (first.note.chars().count() + second.note.chars().count()) as u64,
                top_alias: Some(("app".into(), 2)),
            }
        );
        assert!(notes_file(home.path(), &root).is_file());
    }

    #[test]
    fn the_first_alias_by_name_wins_a_tie() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        record_note(home.path(), &root, &note(&["zed", "app"], "n"), DAY).unwrap();
        let totals = note_totals(home.path(), &root, DAY).unwrap();
        assert_eq!(totals.top_alias, Some(("app".into(), 1)));
    }

    #[test]
    fn a_day_older_than_thirty_is_dropped() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        record_note(home.path(), &root, &note(&["old"], "old note"), 10).unwrap();
        record_note(home.path(), &root, &note(&["new"], "new note"), 31 * DAY + 10).unwrap();
        let totals = note_totals(home.path(), &root, 31 * DAY + 20).unwrap();
        assert_eq!(totals.notes, 1);
        assert_eq!(totals.top_alias, Some(("new".into(), 1)));
        let text = std::fs::read_to_string(notes_file(home.path(), &root)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["days"].as_array().unwrap().len(), 1, "{text}");
        // Thirty days back is still inside the window.
        assert_eq!(note_totals(home.path(), &root, 61 * DAY).unwrap().notes, 1);
        assert_eq!(note_totals(home.path(), &root, 62 * DAY), None);
    }

    #[test]
    fn a_day_after_today_is_outside_the_window() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        // Recorded while the clock was set ahead.
        record_note(home.path(), &root, &note(&["ahead"], "ahead note"), 100 * DAY + 10).unwrap();
        assert_eq!(note_totals(home.path(), &root, 10 * DAY), None);
        // Pruning uses the same window, so the next note drops the day from the file.
        record_note(home.path(), &root, &note(&["now"], "now note"), 10 * DAY).unwrap();
        let text = std::fs::read_to_string(notes_file(home.path(), &root)).unwrap();
        let value: serde_json::Value = serde_json::from_str(&text).unwrap();
        let days: Vec<u64> = value["days"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["day"].as_u64().unwrap())
            .collect();
        assert_eq!(days, [10], "{text}");
        assert_eq!(note_totals(home.path(), &root, 10 * DAY).unwrap().notes, 1);
    }

    #[test]
    fn no_note_is_none() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        assert_eq!(note_totals(home.path(), &root, DAY), None);
    }

    #[test]
    fn the_file_holds_no_note_text() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let path = root.join("src").join("a.rs");
        let text = format!("References: 'app' = {}.", path.display());
        record_note(home.path(), &root, &note(&["app"], &text), DAY).unwrap();
        let kept = std::fs::read_to_string(notes_file(home.path(), &root)).unwrap();
        assert!(!kept.contains("References:"), "{kept}");
        assert!(!kept.contains("a.rs"), "{kept}");
    }

    #[test]
    fn a_file_kept_for_another_root_is_started_again() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let stranger = NoteDoc {
            root: "/somewhere/else".into(),
            days: vec![NoteDay {
                day: 1,
                notes: 9,
                chars: 9,
                aliases: [("x".to_string(), 9)].into(),
            }],
        };
        crate::store::write(&notes_file(home.path(), &root), &stranger).unwrap();
        assert_eq!(note_totals(home.path(), &root, DAY), None);
        record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).unwrap();
        let totals = note_totals(home.path(), &root, DAY).unwrap();
        assert_eq!((totals.notes, totals.chars), (1, 4));
    }

    #[test]
    fn two_threads_lose_no_count() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (home, root) = (home.path().to_path_buf(), root.clone());
                std::thread::spawn(move || {
                    for _ in 0..25 {
                        record_note(&home, &root, &note(&["app"], "abcd"), 3 * DAY).unwrap();
                    }
                })
            })
            .collect();
        for handle in handles {
            handle.join().unwrap();
        }
        let totals = note_totals(home.path(), &root, 3 * DAY).unwrap();
        assert_eq!((totals.notes, totals.chars), (200, 800));
        assert_eq!(totals.top_alias, Some(("app".into(), 200)));
    }

    /// A passing sharing violation (an indexer or antivirus holding the file) is no reason to start the counter again.
    #[cfg(windows)]
    #[test]
    fn a_counter_that_cant_be_read_for_now_keeps_its_counts() {
        use std::os::windows::fs::OpenOptionsExt;
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).unwrap();
        record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(notes_file(home.path(), &root))
            .unwrap();
        assert!(record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).is_err());
        drop(held);
        let totals = note_totals(home.path(), &root, DAY).unwrap();
        assert_eq!(totals.notes, 2);
    }

    /// The same hold, but one that still lets the file be replaced: the counter used to be written over.
    #[cfg(windows)]
    #[test]
    fn a_counter_held_open_but_replaceable_is_not_written_over() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_DELETE: u32 = 4;
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).unwrap();
        record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_DELETE)
            .open(notes_file(home.path(), &root))
            .unwrap();
        assert!(record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).is_err());
        drop(held);
        assert_eq!(note_totals(home.path(), &root, DAY).unwrap().notes, 2);
    }

    #[test]
    fn a_counter_that_cant_be_written_is_an_error() {
        let (_dir, root) = checkout();
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("projects")).unwrap();
        std::fs::write(home.path().join("projects").join(project_id(&root)), "a file").unwrap();
        assert!(record_note(home.path(), &root, &note(&["app"], "abcd"), DAY).is_err());
        assert_eq!(note_totals(home.path(), &root, DAY), None);
    }
}
