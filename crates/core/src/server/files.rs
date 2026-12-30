//! The files API behind the preview pane, clickable paths and quick open.
//!
//! These routes read any file the person can read, and `resolve` runs on mouse hover over text a
//! program printed, so every path goes through `refused` before the first filesystem call. Touching
//! a UNC path would send the person's NTLM hash to whoever the server name points at.
//!
//! One network-looking path stays on this PC: a path in an installed WSL distro's own share (ADR 0008). The side
//! pane's own paths admit it through `refused_except_wsl`: its folders (the tree, Changes), the
//! files it opens (`stat`, `content`, `resolve`) and the files it saves (`save`, `drafts`). It matches the parsed
//! path against the distros WSL lists, never a text prefix. Every other guard keeps `refused`: a link's target, the
//! settings folder, a launch, an address a pane open names.

use super::AppState;
use super::ignores::{IGNORE_CASE, Ignores, walk_unignored};
use super::place::{Place, place_of};
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderName, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use stackade_protocol::api::{FileList, FileMissing, FileStat, ResolveRequest, ResolveResponse, SessionInfo};
use std::io::Read;
use std::path::{Path as FsPath, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// The most bytes `content` serves for a text file.
pub const TEXT_CAP: u64 = 2 * 1024 * 1024;
/// The most bytes `content` serves for an image.
pub const IMAGE_CAP: u64 = 20 * 1024 * 1024;
/// The largest PDF `GET /v1/files/content?kind=pdf` serves: 58 MB, as much as a save of a PDF may write, so a PDF saved
/// with its notes opens again (the user's choice in 6q-6's PR review; it was 50 MB).
pub const PDF_CAP: u64 = 58 * 1024 * 1024;

/// The most a save or a draft of a PDF may carry: the largest PDF a tab opens.
pub const SAVE_PDF_CAP: u64 = PDF_CAP;
// A PDF saved with its notes must open again.
const _: () = assert!(SAVE_PDF_CAP <= PDF_CAP);

/// Whether the path names a PDF, by its extension in any case. It reads the string only.
pub fn is_pdf(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
}
/// The most candidates one `resolve` call takes.
pub const MAX_CANDIDATES: usize = 64;
/// The longest candidate `resolve` takes, in characters.
pub const MAX_CANDIDATE_LEN: usize = 1024;
/// The folder list stops here and sets `truncated`.
pub const MAX_LIST_FILES: usize = 20_000;
/// The folder list also stops after this long, so a huge folder can't hang the palette.
const LIST_BUDGET: Duration = Duration::from_secs(2);
/// Folders the walk outside a repo does not enter.
pub(super) const SKIPPED_DIRS: [&str; 5] = ["node_modules", ".git", "target", "dist", "build"];

const MODIFIED_MS: HeaderName = HeaderName::from_static("x-modified-ms");
/// The SHA-256 of the bytes `content` serves. A save names it, so it writes only over what the tab loaded.
const CONTENT_HASH: HeaderName = HeaderName::from_static("x-content-hash");

/// True for a path that must not reach the filesystem: a UNC or device path, a NUL character, and
/// on Windows a reserved device name in any component or a drive-relative form. It reads the
/// string only; the UNC and device rules hold on every platform, since the string may come from a
/// shell on another one.
pub fn refused(path: &str) -> bool {
    if path.contains('\0') {
        return true;
    }
    let sep = |c: char| c == '/' || c == '\\';
    // `\\server\share`, `//server/share`, `\\?\`, `\\.\`, `//?/`, `//./`, and the NT form `\??\`.
    let mut chars = path.chars();
    if let (Some(a), Some(b)) = (chars.next(), chars.next())
        && sep(a)
        && sep(b)
    {
        return true;
    }
    if path.starts_with(r"\??\") {
        return true;
    }
    #[cfg(windows)]
    if windows_refused(path) {
        return true;
    }
    false
}

/// The distros WSL lists as installed. A caller hands one over so the list is asked only when a path names
/// a WSL share, and a test hands over its own.
pub(crate) type Installed<'a> = &'a dyn Fn() -> Vec<String>;

/// `refused`, except that a path inside an installed WSL distro's share is not: the one network-looking
/// path that stays on this PC. The side pane's own paths use it (`refused_except_wsl`); every other
/// guard keeps `refused`.
pub(crate) fn refused_except_wsl_with(path: &str, installed: Installed) -> bool {
    let Some(distro) = wsl_distro(path) else {
        return refused(path);
    };
    // A NUL, or the rules of Windows names (a reserved name, a colon), still apply below the share.
    if path.contains('\0') {
        return true;
    }
    #[cfg(windows)]
    if windows_refused(path) {
        return true;
    }
    // Only the case of an ASCII letter doesn't count. Unicode folding would equate U+212A (Kelvin sign) with `k`, and
    // a share WSL doesn't have is not one the guard may touch.
    !installed().iter().any(|d| d.eq_ignore_ascii_case(distro))
}

/// `refused_except_wsl_with` for the distros installed on this PC: the guard of every path the side pane opens, lists,
/// reads, saves or runs git in. It asks WSL for its distros only when the path names a WSL share, and then blocks up
/// to 5 seconds, so a caller on an async thread goes through `spawn_blocking`.
pub(crate) fn refused_except_wsl(path: &str) -> bool {
    refused_except_wsl_with(path, &installed_distros)
}

/// Whether the side pane may name `path` (`!refused_except_wsl`), asked off the async threads: WSL is asked for its
/// distros when the path names a share. False when the check could not run.
pub(super) async fn admitted(path: &str) -> bool {
    let path = path.to_string();
    tokio::task::spawn_blocking(move || !refused_except_wsl(&path))
        .await
        .unwrap_or(false)
}

/// What follows two leading separators, each a `\` or a `/` in any mix (`\\`, `//`, `\/`, `/\`): Windows reads each as
/// the start of a UNC path. None for any other path. `wsl_distro` and the callers that must agree with it share this.
pub(super) fn after_two_separators(path: &str) -> Option<&str> {
    let sep = ['\\', '/'];
    path.strip_prefix(sep)?.strip_prefix(sep)
}

/// The distro a `\\wsl.localhost\<distro>\…` or `\\wsl$\<distro>\…` path names, read from the parsed path: two
/// separators and then the server as its own component, exactly `wsl.localhost` or `wsl$` (the case of a host name
/// doesn't count). None for any other path, and for one that steps up or holds a dot a name could hide, which
/// Windows would resolve before the share sees it.
pub(super) fn wsl_distro(path: &str) -> Option<&str> {
    let sep = ['\\', '/'];
    let rest = after_two_separators(path)?;
    let mut parts = rest.split(sep);
    let server = parts.next()?;
    if !(server.eq_ignore_ascii_case("wsl.localhost") || server.eq_ignore_ascii_case("wsl$")) {
        return None;
    }
    let distro = parts.next().filter(|distro| !distro.is_empty())?;
    // `.`, `..` and `... ` are all dots and spaces, and Windows drops the trailing ones of a name.
    let hides_a_dot = parts.any(|part| !part.is_empty() && part.trim_end_matches(['.', ' ']).is_empty());
    (!hides_a_dot).then_some(distro)
}

/// How long the list of installed distros is remembered, so a tree that reads the disk every 2 seconds
/// doesn't start `wsl.exe` each time.
const INSTALLED_MEMORY: Duration = Duration::from_secs(5);

/// The installed distros, as WSL lists them (`wsl.exe -l -q`, which starts none), remembered for 5 seconds.
/// Blocks up to 5 seconds when it has to ask, so a caller on an async thread goes through `spawn_blocking`.
/// Empty off Windows, and when `wsl.exe` is missing, fails or is too slow (it is then ended, so a hung WSL service
/// doesn't leave one process behind per poll), so then no share opens.
pub(crate) fn installed_distros() -> Vec<String> {
    let wsl = source();
    remembered(wsl.cache, &Instant::now, None, wsl.fetch).unwrap_or_default()
}

/// `installed_distros`, or None when WSL's list is unknown: `wsl.exe -l -q` is missing, failed, or didn't answer by
/// `deadline` (5 seconds at most). For a caller that tells an unknown list from no distro (#437's `follow`).
pub(crate) fn installed_distros_by(deadline: Instant) -> Option<Vec<String>> {
    let wsl = source();
    remembered(wsl.cache, &Instant::now, Some(deadline), wsl.fetch)
}

/// How long `wsl.exe -l -q` may take.
const LIST_WAIT: Duration = Duration::from_secs(5);

/// The installed distros WSL last listed (`installed_distros`), whatever their age, without waiting for `wsl.exe`: for
/// a reader with a time budget, the reference note. When the list is missing or older than `INSTALLED_MEMORY`, WSL is
/// asked again on a thread of its own, so the next reader has it. Empty until WSL first answered.
pub(crate) fn remembered_distros() -> Vec<String> {
    remembered_listing().unwrap_or_default()
}

/// `remembered_distros`, but None until WSL has given a list (none asked yet, or only failures so far): for a reader
/// that must never wait and finds again later what it read before WSL answered (a restored tab's project, #503).
pub(crate) fn remembered_listing() -> Listing {
    let wsl = source();
    let fetch = wsl.fetch;
    remembered_listing_now(
        wsl.cache,
        &Instant::now,
        wsl.asking,
        move || fetch(LIST_WAIT),
        wsl.spawn,
    )
}

/// Whether an ask of `remembered_distros` or `listed_or_asked_distros` runs on its own thread, so only one does.
static REFRESHING: AtomicBool = AtomicBool::new(false);

/// The installed distros, for a checkout's `gitdir:` or `commondir` that names a WSL share (#503): the list WSL last
/// gave, whatever its age, as `remembered_distros` reads it, so the reader doesn't wait once WSL has answered. Until it
/// has (a cold start, or only failures so far), the reader waits for the list as `installed_distros` does, up to 5
/// seconds, so a worktree in an installed distro keeps its checkout. `wsl.exe -l -q` starts no distro. So a caller on
/// an async thread goes through `spawn_blocking`, the registry finds a tab's project before it takes its lock, and
/// restore, which must not wait, reads `remembered_listing` instead (`projects::project_now`).
pub(crate) fn listed_or_asked_distros() -> Vec<String> {
    let wsl = source();
    listed_or_asked(wsl.cache, &Instant::now, wsl.asking, wsl.fetch, wsl.spawn)
}

/// Where the lists of distros come from: WSL, remembered in `INSTALLED`, or a test's fake (`fake_wsl::with`).
struct Source {
    cache: &'static Mutex<Option<(Instant, Listing)>>,
    asking: &'static AtomicBool,
    fetch: fn(Duration) -> Listing,
    /// Runs an ask beside the readers.
    spawn: fn(Box<dyn FnOnce() + Send>),
}

fn source() -> Source {
    #[cfg(test)]
    if let Some(fetch) = *fake_wsl::FETCH.lock().unwrap_or_else(|e| e.into_inner()) {
        return Source {
            cache: &fake_wsl::CACHE,
            asking: &fake_wsl::ASKING,
            fetch,
            // Never run: one that outlived its test would fill the next test's list.
            spawn: |_| {},
        };
    }
    Source {
        cache: &INSTALLED,
        asking: &REFRESHING,
        fetch: ask_installed,
        spawn: |job| drop(std::thread::spawn(job)),
    }
}

/// A fake WSL for the tests that reach the lists of distros through the code that uses them (#503's wiring), so no
/// test runs `wsl.exe` or reads a share for them.
#[cfg(test)]
pub(crate) mod fake_wsl {
    use super::Listing;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// What the fake answers for `wsl.exe -l -q`.
    pub(crate) type Fetch = fn(Duration) -> Listing;

    pub(super) static FETCH: Mutex<Option<Fetch>> = Mutex::new(None);
    pub(super) static CACHE: Mutex<Option<(Instant, Listing)>> = Mutex::new(None);
    pub(super) static ASKING: AtomicBool = AtomicBool::new(false);
    /// One fake at a time: it stands in for WSL in the whole process while `with` runs.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    /// Runs `f` with `fetch` as `wsl.exe -l -q`, from no list at all (a cold start). Any thread asks the fake meanwhile,
    /// and only a reader that waits asks it: the asks beside the readers never run.
    pub(crate) fn with<T>(fetch: Fetch, f: impl FnOnce() -> T) -> T {
        struct Back;
        impl Drop for Back {
            fn drop(&mut self) {
                *FETCH.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
        ASKING.store(false, Ordering::SeqCst);
        *FETCH.lock().unwrap_or_else(|e| e.into_inner()) = Some(fetch);
        let _back = Back;
        f()
    }
}

/// `listed_or_asked_distros` on `cache`: `remembered_now` when the cache holds a list WSL gave, else `remembered`
/// with the whole wait, which keeps a failed list for its 5 seconds. The checkout finder's tests run it on a cache of
/// their own.
pub(crate) fn listed_or_asked(
    cache: &'static Mutex<Option<(Instant, Listing)>>,
    now: &dyn Fn() -> Instant,
    asking: &'static AtomicBool,
    fetch: impl FnOnce(Duration) -> Listing + Send + 'static,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>),
) -> Vec<String> {
    let answered = matches!(
        cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref(),
        Some((_, Some(_)))
    );
    if answered {
        remembered_now(cache, now, asking, move || fetch(LIST_WAIT), spawn)
    } else {
        remembered(cache, now, None, fetch).unwrap_or_default()
    }
}

/// What WSL said of its installed distros: the list, or None when it is unknown (`wsl.exe -l -q` failed or was too
/// slow).
pub(crate) type Listing = Option<Vec<String>>;

/// The distros WSL listed last, and when: `installed_distros` and `remembered_distros` share it.
static INSTALLED: Mutex<Option<(Instant, Listing)>> = Mutex::new(None);

/// Asks WSL for its installed distros (`wsl.exe -l -q`, up to `wait`).
fn ask_installed(wait: Duration) -> Listing {
    listed(crate::profiles::detect::run_wsl_capture(&["-l", "-q"], wait))
}

/// The list in `cache`, whatever its age, read at once (empty when there is none). When there is none or it is older
/// than `INSTALLED_MEMORY`, and no ask is under way (`asking`), `spawn` gets the job that runs `fetch` and stores what
/// it finds.
fn remembered_now<F>(
    cache: &'static Mutex<Option<(Instant, Listing)>>,
    now: &dyn Fn() -> Instant,
    asking: &'static AtomicBool,
    fetch: F,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>),
) -> Vec<String>
where
    F: FnOnce() -> Listing + Send + 'static,
{
    remembered_listing_now(cache, now, asking, fetch, spawn).unwrap_or_default()
}

/// `remembered_now`, but None while the cache holds no list WSL gave (none yet, or only a failure).
fn remembered_listing_now<F>(
    cache: &'static Mutex<Option<(Instant, Listing)>>,
    now: &dyn Fn() -> Instant,
    asking: &'static AtomicBool,
    fetch: F,
    spawn: impl FnOnce(Box<dyn FnOnce() + Send>),
) -> Listing
where
    F: FnOnce() -> Listing + Send + 'static,
{
    let (list, fresh) = match cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
        Some((at, list)) => (list.clone(), now().saturating_duration_since(*at) < INSTALLED_MEMORY),
        None => (None, false),
    };
    if !fresh && !asking.swap(true, Ordering::SeqCst) {
        spawn(Box::new(move || {
            let list = fetch();
            *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), list));
            asking.store(false, Ordering::SeqCst);
        }));
    }
    list
}

/// The distros in what `wsl.exe -l -q` gave: its exit code and output, or None when it was not done in time. Unknown
/// (None) when it failed or was not done in time. A name has no white space, so the sentence WSL prints for a PC with
/// no distro (even with an exit code of 0) is never read as the names of some; Docker Desktop's own distros are left
/// out as `wsl::parse_distro_list` does.
fn listed(output: Option<(i32, Vec<u8>)>) -> Listing {
    let Some((0, stdout)) = output else {
        return None;
    };
    Some(
        crate::wsl::parse_distro_list(&stdout)
            .into_iter()
            .filter(|name| !name.contains(char::is_whitespace))
            .collect(),
    )
}

/// The list in `cache` while it is younger than `INSTALLED_MEMORY`, else what `fetch` finds within the time left until
/// `deadline` (at most `LIST_WAIT`), which is stored. The lock is not held while `fetch` runs `wsl.exe`.
/// - An unknown list is stored as unknown, never as an empty one (#437's follow-up round), so `follow` still tells it
///   from "not installed" while the 5 seconds keep a hung WSL from being asked on every poll.
/// - An unknown from an ask cut short by `deadline` isn't stored: it says nothing of WSL. With no time left, nothing is
///   asked. No deadline is the whole `LIST_WAIT`.
fn remembered(
    cache: &Mutex<Option<(Instant, Listing)>>,
    now: &dyn Fn() -> Instant,
    deadline: Option<Instant>,
    fetch: impl FnOnce(Duration) -> Listing,
) -> Listing {
    if let Some((at, list)) = cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && now().saturating_duration_since(*at) < INSTALLED_MEMORY
    {
        return list.clone();
    }
    let wait = deadline.map_or(LIST_WAIT, |deadline| {
        deadline.saturating_duration_since(now()).min(LIST_WAIT)
    });
    if wait.is_zero() {
        return None;
    }
    let list = fetch(wait);
    if list.is_some() || wait == LIST_WAIT {
        *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((now(), list.clone()));
    }
    list
}

#[cfg(windows)]
fn windows_refused(path: &str) -> bool {
    let bytes = path.as_bytes();
    // `C:foo` is relative to the drive's current folder, and a colon past the drive letter names
    // an alternate data stream. `C:` and `C:\x` are the only forms with a colon.
    let drive = bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':';
    if drive && bytes.get(2).is_some_and(|b| *b != b'/' && *b != b'\\') {
        return true;
    }
    if drive && bytes.len() == 2 {
        return true;
    }
    if path[if drive { 2 } else { 0 }..].contains(':') {
        return true;
    }
    path.split(['/', '\\']).any(reserved_name)
}

/// Whether a path component is a DOS device name: `CON`, `NUL.txt`, `com1 `, `LPT¹`, `CONIN$`.
#[cfg(windows)]
fn reserved_name(component: &str) -> bool {
    // Windows ignores trailing dots and spaces, and everything from the first dot is an extension.
    let trimmed = component.trim_end_matches(['.', ' ']);
    let stem = trimmed.split('.').next().unwrap_or("").trim_end_matches(' ');
    let upper = stem.to_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") {
        return true;
    }
    let mut rest = ["COM", "LPT"].iter().filter_map(|p| upper.strip_prefix(p));
    rest.any(|digit| {
        let mut it = digit.chars();
        matches!((it.next(), it.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
    })
}

/// `\\?\C:\x` as `C:\x`. None for `\\?\UNC\...`, which is a network path.
pub(super) fn strip_verbatim(path: &std::path::Path) -> Option<String> {
    let text = path.to_str()?;
    if text.starts_with(r"\\?\UNC\") {
        return None;
    }
    Some(text.strip_prefix(r"\\?\").unwrap_or(text).to_string())
}

/// The most links one path may pass through before it is refused as a loop.
const MAX_LINK_HOPS: usize = 40;

/// Why the link walk refused a path, for a caller that tells the user: the path leads through a link to a network
/// location, a folder on the way can't be read, it passes a Linux symlink of a WSL distro, or it is refused for any
/// other reason (too many links or a loop, a link that can't be read, a target that isn't text, a volume GUID, an
/// empty or rooted target, a reserved name, a Linux link outside a distro's share). A caller that doesn't act on
/// the last two kinds treats them as it treats any refusal; one that does matches every variant, with no `_` arm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum LinkRefusal {
    Network,
    Other,
    /// A folder or file on the way couldn't be read, twice, and nothing says it is a link. It isn't a link Windows
    /// can't read: a share that dropped the read (OS error 64 on `\\wsl.localhost`), a denied folder.
    UnreadableFolder,
    /// A Linux symlink of a WSL distro (`IO_REPARSE_TAG_LX_SYMLINK`), which Windows can neither read nor follow:
    /// the distro's name and the link's own path inside it (`/home/me/.claude`), so the caller can ask the distro
    /// where it leads.
    LinuxLink {
        distro: String,
        path: String,
    },
}

/// What the link walk found at one folder or file on the way, as `read` reports it.
#[derive(Debug)]
pub(crate) enum Entry {
    /// Not a link.
    Plain,
    /// A link, and where it points.
    Link(PathBuf),
    /// A Linux symlink of a WSL distro: a link whose target Windows can't read.
    LinuxLink,
}

/// A read of one folder or file on the way that failed. `link` says whether the entry was already known to be a
/// link when it failed (reading its target failed), or it wasn't (looking at it failed).
#[derive(Debug)]
pub(crate) struct Unread {
    error: std::io::Error,
    link: bool,
}

#[cfg(test)]
impl From<Option<PathBuf>> for Entry {
    fn from(target: Option<PathBuf>) -> Self {
        target.map_or(Entry::Plain, Entry::Link)
    }
}

/// Whether a target `refused` or the Windows allow-list turned away is written as a network path: a UNC path
/// (`\\h\s`, `//h/s`), or a device or NT path (`\\?\`, `\\.\`, `\??\`, `\DosDevices\`, `\GLOBAL??\`, `\Device\`,
/// `\GLOBALROOT\`, `\Sessions\`) that names `UNC`, `Mup` or a network redirector. A volume GUID, a pipe, a disk
/// device and a plain rooted path, even `\unc\x`, are not, and neither is a path that starts with one `/`
/// (`/Device/Mup/h/s`) or a `\` or `\\?\` path with a `/` inside it (`\Device/Mup/h/s`, `\\?\UNC/h/s`): an NT path
/// has no `/` separator. It reads the text only, and it only picks the sentence the user gets: the walk refuses
/// either way. The references use it to pick their sentence too (#504).
pub(crate) fn reads_as_network(text: &str) -> bool {
    let sep = |c: char| c == '/' || c == '\\';
    let mut chars = text.chars();
    if !chars.next().is_some_and(sep) {
        return false;
    }
    // One `/` first is no NT path, which has no such separator, and no UNC path (that takes two). Windows reads it
    // as a folder on the drive, so `/Device/Mup/h/s` is not a network location.
    if text.starts_with('/') && !text.starts_with("//") {
        return false;
    }
    // An NT path led by one `\` or by `\\?\` has no `/` inside it either (`\Device/Mup/h/s`, `\\?\UNC/h/s`). A UNC
    // path (`\\h\s/x`, `//h/s`) takes a `/` as a separator and stays a network path.
    let one_backslash = text.starts_with('\\') && !text[1..].starts_with(sep);
    if (one_backslash || text.starts_with(r"\\?\")) && text.contains('/') {
        return false;
    }
    let mut parts = text.split(sep).filter(|p| !p.is_empty()).peekable();
    let mut device = false;
    if chars.next().is_some_and(sep) {
        // `\\?\` and `\\.\` lead to a device; any other `\\x` is a server.
        if parts.next_if(|p| matches!(*p, "?" | ".")).is_none() {
            return true;
        }
        device = true;
    }
    let network = |p: &str| {
        matches!(
            p.to_ascii_lowercase().as_str(),
            "unc" | "mup" | "lanmanredirector" | "webdavredirector" | "rdpdr"
        ) || p.starts_with(';')
    };
    let root = |p: &str| {
        matches!(
            p.to_ascii_lowercase().as_str(),
            "??" | "dosdevices" | "global??" | "global" | "globalroot" | "device"
        )
    };
    // Only the part right after the root names counts, never one further down: `\Device\HarddiskVolume3\mup\x` is a
    // local folder called `mup`. The root names can stack (`\GLOBALROOT\Device\Mup`, `\DosDevices\Global\UNC`), and
    // `\Sessions\<id>\DosDevices\<logon id>\UNC` puts an id after two of them, which are skipped with them.
    // A network name first in a rooted path with no device prefix (`\unc\x`, `\mup\x`) is a folder on the drive, as
    // Windows reads it: only after `\\?\` or `\\.\` does it name the network.
    let Some(first) = parts.next() else { return false };
    if network(first) {
        return device;
    }
    let mut part = first;
    let mut in_session = false;
    loop {
        let lower = part.to_ascii_lowercase();
        if lower == "sessions" {
            in_session = true;
            parts.next();
        } else if lower == "dosdevices" && in_session {
            in_session = false;
            parts.next();
        } else if !(in_session || root(part)) {
            return network(part);
        } else if in_session {
            // Only `\Sessions\<id>\DosDevices` continues a session path.
            return false;
        }
        match parts.next() {
            Some(next) => part = next,
            None => return false,
        }
    }
}

/// A link target as text for `refused`, or why it is turned away before that. Windows writes a junction's or a
/// symlink's local target as `\??\C:\x` or `\\?\C:\x`, which are not network paths, so those lose the prefix. The UNC
/// forms keep theirs and stay refused.
///
/// On Windows only a drive path (`C:\x`, `C:/x`) or a relative one goes on. An empty target and one that starts with
/// `\` or `/` are refused. Reason: a link's stored target is an NT object path, so `\DosDevices\UNC\h\s`,
/// `\GLOBAL??\UNC\h\s`, `\Device\Mup\h\s` and `\Device\LanmanRedirector\h\s` are all the share `\\h\s`, and Windows
/// follows a local symlink to them by default and sends the user's credentials. `read_link` rewrites only a leading
/// `\??\` and drops the relative flag, so a target that starts with `\` or `/` can't be read as local. Only a drive
/// path or a relative path can (`docs/research/2026-12-09-link-target-allow-list-441.md`). A list of the first
/// parts of NT paths would miss the roots it doesn't name, and their names ignore case. Off Windows a `/x` target
/// is ordinary and a `\` is a filename character, so there only `refused` reads it.
fn link_target_text(target: &std::path::Path) -> Result<String, LinkRefusal> {
    let mut text = target.to_str().ok_or(LinkRefusal::Other)?;
    for prefix in [r"\??\", r"\\?\"] {
        if let Some(rest) = text.strip_prefix(prefix) {
            let b = rest.as_bytes();
            let drive = b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/');
            if drive {
                text = rest;
                break;
            }
        }
    }
    #[cfg(windows)]
    if text.is_empty() || text.starts_with(['\\', '/']) {
        return Err(if reads_as_network(text) {
            LinkRefusal::Network
        } else {
            LinkRefusal::Other
        });
    }
    Ok(text.to_string())
}

/// Why following `path` would pass through a link whose target is refused, or through more than
/// `MAX_LINK_HOPS` links; `None` when it wouldn't. It walks the components from the root and asks `read` about each
/// folder or file reached: what it is (`Entry`), or why it couldn't be read. A missing path is not a link; any
/// other failure is asked once more, and a second one refuses. Nothing is asked past a refused target, and `read`
/// must not follow links itself.
///
/// A target that is a drive-letter path is also refused, as `Network`, when `drive_is_remote` says its drive is a
/// network drive (a mapped `H:`): the link leaves this PC all the same, and what is kept there is never read, resumed
/// or archived (the owner's ruling of 2026-12-11, #497). `drive_is_remote` is asked with the drive's upper-case
/// letter, once per link whose target is a drive path, never for a relative target and never for the drive the path
/// itself sits on.
fn links_refused_on(
    path: &std::path::Path,
    read: &impl Fn(&std::path::Path) -> Result<Entry, Unread>,
    drive_is_remote: &dyn Fn(char) -> bool,
) -> Option<LinkRefusal> {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::path::Component;

    /// A path component that owns its text, so a link's target can be put in front of the rest.
    enum Part {
        Prefix(OsString),
        Root,
        Current,
        Parent,
        Name(OsString),
    }
    fn parts(path: &std::path::Path) -> impl Iterator<Item = Part> + '_ {
        path.components().map(|c| match c {
            Component::Prefix(p) => Part::Prefix(p.as_os_str().to_os_string()),
            Component::RootDir => Part::Root,
            Component::CurDir => Part::Current,
            Component::ParentDir => Part::Parent,
            Component::Normal(n) => Part::Name(n.to_os_string()),
        })
    }

    let mut rest: VecDeque<Part> = parts(path).collect();
    let mut current = PathBuf::new();
    let mut hops = 0;
    while let Some(part) = rest.pop_front() {
        match part {
            Part::Prefix(p) => current = PathBuf::from(p),
            Part::Root => current.push(Component::RootDir.as_os_str()),
            Part::Current => {}
            Part::Parent => {
                current.pop();
            }
            Part::Name(name) => {
                current.push(name);
                // A failed read is asked once more: a share can drop one read and serve the next.
                // The entry stays known to be a link if either read found it so.
                let read_twice = read(&current).or_else(|first| match first.error.kind() {
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory => Err(first),
                    _ => read(&current).map_err(|second| Unread {
                        link: first.link || second.link,
                        ..second
                    }),
                });
                let target = match read_twice {
                    Ok(Entry::Plain) => continue,
                    Ok(Entry::Link(target)) => target,
                    Ok(Entry::LinuxLink) => return Some(linux_link_in_distro(&current).unwrap_or(LinkRefusal::Other)),
                    Err(e)
                        if matches!(
                            e.error.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) =>
                    {
                        continue;
                    }
                    Err(Unread { link: true, .. }) => return Some(LinkRefusal::Other),
                    Err(Unread { link: false, .. }) => return Some(LinkRefusal::UnreadableFolder),
                };
                hops += 1;
                if hops > MAX_LINK_HOPS {
                    return Some(LinkRefusal::Other);
                }
                match link_target_text(&target) {
                    Ok(text) if refused(&text) => {
                        return Some(if reads_as_network(&text) {
                            LinkRefusal::Network
                        } else {
                            LinkRefusal::Other
                        });
                    }
                    Ok(text) => {
                        if drive_letter_of(&text).is_some_and(drive_is_remote) {
                            return Some(LinkRefusal::Network);
                        }
                    }
                    Err(why) => return Some(why),
                }
                // The target replaces the link: a relative one starts in the folder holding it.
                current.pop();
                for part in parts(&target).collect::<Vec<_>>().into_iter().rev() {
                    rest.push_front(part);
                }
            }
        }
    }
    None
}

/// The upper-case drive letter a link target (as `link_target_text` leaves it) starts with: `H` for `H:\x` and `h:/x`.
/// `None` for a relative target, a rooted one and a drive-relative one (`H:x`, which `refused` turns away).
fn drive_letter_of(text: &str) -> Option<char> {
    match text.as_bytes() {
        [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic() => Some(letter.to_ascii_uppercase() as char),
        _ => None,
    }
}

/// `links_refused_on` against the disk: `symlink_metadata` never follows, and a Windows junction
/// counts as a link. A link `read_link` can't read is an error, so the path is refused. A target on a network drive is
/// refused by the drive's type (`attachments::drive_is_remote`, which reads no share). `Some` says why.
pub(crate) fn link_refusal(path: &std::path::Path) -> Option<LinkRefusal> {
    links_refused_on(
        path,
        &|p| {
            let kind = std::fs::symlink_metadata(p)
                .map_err(|error| Unread { error, link: false })?
                .file_type();
            entry_of(kind.is_symlink(), || reparse_tag(p), || std::fs::read_link(p))
        },
        &super::attachments::drive_is_remote,
    )
}

/// `links_refused_on` for a test whose links lie on no network drive: the existing tests read no drive's type.
#[cfg(test)]
fn links_refused_with(
    path: &std::path::Path,
    read: &impl Fn(&std::path::Path) -> Result<Entry, Unread>,
) -> Option<LinkRefusal> {
    links_refused_on(path, read, &|_| false)
}

/// The reparse tag of `path`, read without following it. None when it can't be read, and off Windows.
#[cfg(windows)]
fn reparse_tag(path: &std::path::Path) -> Option<u32> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FileAttributeTagInfo,
        GetFileInformationByHandleEx,
    };

    // Opened through std, which prefixes a path too long for the plain form. The flags open the link itself (never
    // its target), and no access is asked for, only the attributes below.
    let file = std::fs::OpenOptions::new()
        .access_mode(0)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO {
        FileAttributes: 0,
        ReparseTag: 0,
    };
    // SAFETY: the handle is valid for as long as `file` is, and `info` is a local of the size the call is given.
    let read = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle() as _,
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast(),
            std::mem::size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    };
    (read != 0).then_some(info.ReparseTag)
}

#[cfg(not(windows))]
fn reparse_tag(_path: &std::path::Path) -> Option<u32> {
    None
}

/// The reparse tag of a WSL distro's Linux symlink, `IO_REPARSE_TAG_LX_SYMLINK` (MS-FSCC 2.1.2.1).
const IO_REPARSE_TAG_LX_SYMLINK: u32 = 0xA000_001D;

/// `LinkRefusal::LinuxLink` for a Linux link at `path`, when `path` is inside a `\\wsl.localhost` or `\\wsl$`
/// distro's share: its distro and its Linux path. None anywhere else, so a Linux link there stays a plain refusal.
fn linux_link_in_distro(path: &std::path::Path) -> Option<LinkRefusal> {
    let text = path.to_str()?;
    let distro = wsl_distro(text)?;
    // `wsl_distro` has checked the shape: two separators, the server, the distro, then the Linux path.
    let names = || text.split(['\\', '/']).skip(3).filter(|part| !part.is_empty());
    // Windows drops a trailing dot from a name and a trailing space from the link's own, so the text kept here may not
    // be the name it checked. Such a path names no Linux path: the walk refuses it as it does any other.
    // A `:` (a stream suffix such as `::$DATA`) may be read by the share as another name, so it names none either.
    if names().any(|part| part.ends_with(['.', ' ']) || part.contains(':')) {
        return None;
    }
    let rest = names().skip(1);
    let mut linux = String::new();
    for part in rest {
        linux.push('/');
        linux.push_str(part);
    }
    if linux.is_empty() {
        linux.push('/');
    }
    Some(LinkRefusal::LinuxLink {
        distro: distro.to_string(),
        path: linux,
    })
}

/// What one folder or file on the way is, from what the disk said about it: whether it is a link, its reparse tag
/// (asked only for a link), and its target (asked only for a link that isn't a Linux one). A target that can't be
/// read fails as a link that was known to be one.
fn entry_of(
    is_link: bool,
    tag: impl FnOnce() -> Option<u32>,
    target: impl FnOnce() -> std::io::Result<PathBuf>,
) -> Result<Entry, Unread> {
    if !is_link {
        return Ok(Entry::Plain);
    }
    if tag() == Some(IO_REPARSE_TAG_LX_SYMLINK) {
        return Ok(Entry::LinuxLink);
    }
    target().map(Entry::Link).map_err(|error| Unread { error, link: true })
}

/// Whether `link_refusal` refuses the path, for the callers that don't say why.
pub(crate) fn links_refused(path: &std::path::Path) -> bool {
    link_refusal(path).is_some()
}

pub(super) fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// `~`, `~/x` and `~\x` against the home folder. Anything else is returned as it is.
fn expand_home(candidate: &str) -> Option<String> {
    let Some(rest) = candidate.strip_prefix('~') else {
        return Some(candidate.to_string());
    };
    if !(rest.is_empty() || rest.starts_with(['/', '\\'])) {
        return Some(candidate.to_string());
    }
    let home = home_dir()?;
    let rest = rest.trim_start_matches(['/', '\\']);
    Some(home.join(rest).to_string_lossy().into_owned())
}

/// `\\?\UNC\server\share\x` as `\\server\share\x`: the form `canonicalize` gives a share, as the guard reads it.
fn unc_of_verbatim(path: &std::path::Path) -> Option<String> {
    let rest = path.to_str()?.strip_prefix(r"\\?\UNC\")?;
    Some(format!(r"\\{rest}"))
}

/// The canonical path of `path` when it is a regular file (after following symlinks). Every network path is refused,
/// an installed WSL distro's too: the compaction window's settings files are read through it, and ADR 0008 admits the
/// distro's share only to the side pane (`existing_file_in_side_pane`).
pub(crate) fn existing_file(path: &str) -> Option<String> {
    existing_file_by(path, &refused)
}

/// `existing_file` for the side pane: a file in an installed WSL distro counts, and any other network path never does.
fn existing_file_in_side_pane(path: &str) -> Option<String> {
    existing_file_by(path, &refused_except_wsl)
}

/// The canonical path of `path` when it is a regular file and `refuse` does not refuse the path or its canonical form.
fn existing_file_by(path: &str, refuse: &dyn Fn(&str) -> bool) -> Option<String> {
    // A link on the way may lead to a network path, so the links are read before anything follows them.
    if refuse(path) || links_refused(std::path::Path::new(path)) {
        return None;
    }
    let canonical = std::fs::canonicalize(path).ok()?;
    // A share comes back as `\\?\UNC\…`, which the guard reads in its plain form.
    let text = strip_verbatim(&canonical).or_else(|| unc_of_verbatim(&canonical))?;
    // A symlink may lead somewhere the string did not show.
    if refuse(&text) || !std::fs::metadata(&canonical).ok()?.is_file() {
        return None;
    }
    Some(text)
}

/// One candidate against the bases in order. The first base where the file exists wins.
fn resolve_one(candidate: &str, bases: &[PathBuf]) -> Option<String> {
    if candidate.is_empty() || refused_except_wsl(candidate) {
        return None;
    }
    let expanded = expand_home(candidate)?;
    if refused_except_wsl(&expanded) {
        return None;
    }
    if std::path::Path::new(&expanded).is_absolute() {
        return existing_file_in_side_pane(&expanded);
    }
    bases.iter().find_map(|base| {
        let joined = base.join(&expanded).to_string_lossy().into_owned();
        // The base is whatever the shell reported, so the joined path is checked again.
        existing_file_in_side_pane(&joined)
    })
}

/// The checkout the session was launched in: the nearest folder above the launch folder (or it
/// itself) with a `.git` folder or file. A linked worktree has a `.git` file, so this is the
/// worktree, where `projects::repo_root` gives the main checkout. None outside git.
pub(super) fn checkout_of(row: &SessionInfo) -> Option<PathBuf> {
    if row.cwd.is_empty() || off_limits(std::path::Path::new(&row.cwd)) {
        return None;
    }
    checkout_above(std::path::Path::new(&row.cwd))
}

/// Whether the core may not touch this path: a network or device path (an installed WSL distro's share excepted), or
/// a link that leads to one. Every folder the side pane reads or runs git in goes through it.
pub(super) fn off_limits(path: &std::path::Path) -> bool {
    off_limits_with(path, &installed_distros, &links_refused)
}

/// `off_limits` with the installed distros from `installed` and the links read by `links`.
pub(super) fn off_limits_with(
    path: &std::path::Path,
    installed: Installed,
    links: &dyn Fn(&std::path::Path) -> bool,
) -> bool {
    path.to_str()
        .is_none_or(|text| refused_except_wsl_with(text, installed))
        || links(path)
}

/// The checkout `folder` is in, with the user's home folder as `dirs` names it.
pub(super) fn checkout_above(folder: &std::path::Path) -> Option<PathBuf> {
    checkout_above_with(folder, dirs::home_dir().as_deref())
}

/// The first folder from `folder` upward that holds `.git` (a folder or a file), canonical. File
/// system checks only, never git. Two cases end the walk with no checkout: a `.git` that is a link
/// (it may point anywhere, as `ignores::git_dir` rules), and the home folder's own `.git` when
/// `folder` is below home (6t decision 11: a dotfiles repo is not every project's checkout).
fn checkout_above_with(folder: &std::path::Path, home: Option<&std::path::Path>) -> Option<PathBuf> {
    let home = home.map(crate::projects::canonical);
    for dir in folder.ancestors() {
        let Ok(meta) = std::fs::symlink_metadata(dir.join(".git")) else {
            continue;
        };
        let kind = meta.file_type();
        if kind.is_symlink() {
            return None;
        }
        if !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        let found = crate::projects::canonical(dir);
        if home.as_ref() == Some(&found) && crate::projects::canonical(folder) != found {
            return None;
        }
        return Some(found);
    }
    None
}

/// Where a session's project folder is, and whether git may run there.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Root {
    /// The launch folder's checkout: the only place git runs.
    Checkout(PathBuf),
    /// A folder inside a checkout that git must not run in (the shell reported it); its rules come from `Ignores`.
    InCheckout { root: PathBuf, checkout: PathBuf },
    /// A folder in no checkout.
    Plain(PathBuf),
}

impl Root {
    pub(super) fn path(&self) -> &std::path::Path {
        match self {
            Root::Checkout(root) | Root::Plain(root) | Root::InCheckout { root, .. } => root,
        }
    }
}

/// The folders a session's relative paths are tried against, most specific first: the tab's current directory, the
/// launch folder, the launch folder's checkout (the project root when that finds nothing).
fn bases_of(row: &SessionInfo, place: &Place) -> Vec<PathBuf> {
    let top = checkout_of(row).unwrap_or_else(|| PathBuf::from(&row.project));
    place
        .dir()
        .map(FsPath::to_path_buf)
        .into_iter()
        .chain([PathBuf::from(&row.cwd), top])
        .filter(|p| !p.as_os_str().is_empty())
        .collect()
}

/// The session's row, or the shell panel's while `tab` is its shell. The panel is read first: `take_and_adopt`
/// adds the row while it holds the panel, so a reader that finds the panel empty finds the row.
pub(super) fn row_of(st: &AppState, tab: &str) -> Option<SessionInfo> {
    if let Some(row) = st.panel_row(tab) {
        return Some(row);
    }
    st.registry().snapshot().sessions.into_iter().find(|s| s.tab_id == tab)
}

/// POST /v1/sessions/{tab}/resolve
pub async fn resolve(State(st): State<AppState>, Path(tab): Path<String>, Json(req): Json<ResolveRequest>) -> Response {
    let Some(row) = row_of(&st, &tab) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if req.candidates.len() > MAX_CANDIDATES || req.candidates.iter().any(|c| c.chars().count() > MAX_CANDIDATE_LEN) {
        return (
            StatusCode::BAD_REQUEST,
            format!("At most {MAX_CANDIDATES} paths of {MAX_CANDIDATE_LEN} characters."),
        )
            .into_response();
    }
    let done = tokio::task::spawn_blocking(move || {
        let bases = bases_of(&row, &place_of(&st, &row));
        req.candidates
            .iter()
            .map(|c| resolve_one(c, &bases))
            .collect::<Vec<_>>()
    })
    .await;
    match done {
        Ok(paths) => Json(ResolveResponse { paths }).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[derive(Deserialize)]
pub struct FileQuery {
    path: String,
    kind: Option<String>,
}

/// The path as a `PathBuf` when it may be read: absolute and not refused, a file in an installed WSL distro's share
/// excepted, with the installed distros from `installed`.
fn checked_with(path: &str, installed: Installed) -> Result<PathBuf, (StatusCode, &'static str)> {
    if refused_except_wsl_with(path, installed) {
        return Err((StatusCode::BAD_REQUEST, "That path can't be read."));
    }
    let path = PathBuf::from(path);
    if !path.is_absolute() {
        return Err((StatusCode::BAD_REQUEST, "The path must be absolute."));
    }
    Ok(path)
}

pub(super) fn modified_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// Opens a regular file. None for a missing path, a folder or a device. On Unix the open does not
/// block, so a FIFO swapped in after the check can't hang the thread.
pub(super) fn open_regular(path: &std::path::Path) -> Option<(std::fs::File, std::fs::Metadata)> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    meta.is_file().then_some((file, meta))
}

/// Whether a file that didn't open is known to be gone: nothing is at `path`, and the nearest part of it that is there
/// can be reached. A locked or forbidden file is still there; under a drive that isn't there nothing of the path is; and
/// a link on the way that leads nowhere, which may be to a drive that isn't plugged in, doesn't say.
fn known_gone(path: &std::path::Path) -> bool {
    let not_found = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    if !matches!(std::fs::symlink_metadata(path), Err(e) if not_found(&e)) {
        return false;
    }
    for above in path.ancestors().skip(1) {
        match std::fs::symlink_metadata(above) {
            Ok(_) => return std::fs::metadata(above).is_ok(),
            Err(e) if not_found(&e) => {}
            Err(_) => return false,
        }
    }
    false
}

/// `checked_with` for this PC's distros, and the links on the way are read too. All of it off the async threads: the
/// distros are asked of WSL when the path names a share.
async fn checked_links(path: &str) -> Result<PathBuf, (StatusCode, &'static str)> {
    let path = path.to_string();
    let done = tokio::task::spawn_blocking(move || {
        let path = checked_with(&path, &installed_distros)?;
        if links_refused(&path) {
            return Err((StatusCode::BAD_REQUEST, "That path can't be read."));
        }
        Ok(path)
    })
    .await;
    done.unwrap_or(Err((
        StatusCode::INTERNAL_SERVER_ERROR,
        "The path could not be checked.",
    )))
}

/// GET /v1/files/stat
pub async fn stat(State(st): State<AppState>, Query(q): Query<FileQuery>) -> Response {
    let path = match checked_links(&q.path).await {
        Ok(p) => p,
        Err(refusal) => return refusal.into_response(),
    };
    let home = st.home().to_path_buf();
    let found = tokio::task::spawn_blocking(move || {
        let Some((_, meta)) = open_regular(&path) else {
            return Err(FileMissing {
                gone: known_gone(&path),
            });
        };
        // Why a save of it would be refused, so the tab opens read-only and says so.
        let read_only = match crate::userfiles::guard::save_refusal(&path, &home) {
            Some(why) => Some(why.word()),
            None => meta.permissions().readonly().then_some("attribute"),
        };
        Ok((meta, read_only))
    })
    .await;
    match found {
        Ok(Ok((meta, read_only))) => Json(FileStat {
            size: meta.len(),
            modified_ms: modified_ms(&meta),
            read_only: read_only.map(str::to_string),
        })
        .into_response(),
        Ok(Err(missing)) => (StatusCode::NOT_FOUND, Json(missing)).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// The Content-Type for a file name's extension. Text kinds, HTML included, are `text/plain`: the
/// frontend renders them itself, and the core never serves anything a webview would run.
fn content_type(path: &std::path::Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "txt" | "text" | "md" | "markdown" | "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "json" | "jsonc"
        | "toml" | "yaml" | "yml" | "css" | "scss" | "html" | "htm" | "xml" | "csv" | "log" | "ini" | "cfg"
        | "conf" | "env" | "sh" | "bash" | "zsh" | "ps1" | "bat" | "cmd" | "py" | "rb" | "go" | "java" | "kt" | "c"
        | "h" | "cpp" | "hpp" | "cs" | "swift" | "sql" | "lock" | "gitignore" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// What reading a file ended in.
enum Outcome {
    /// The bytes, when the file was modified, and the bytes' hash.
    Bytes(Vec<u8>, u64, String),
    TooLarge {
        size: u64,
    },
    Missing,
}

/// Reads at most `cap` bytes. It reads `cap + 1` at most, so a file that grows can't pass the cap.
fn read_capped(path: &std::path::Path, cap: u64) -> Outcome {
    let Some((file, meta)) = open_regular(path) else {
        return Outcome::Missing;
    };
    if meta.len() > cap {
        return Outcome::TooLarge { size: meta.len() };
    }
    let mut bytes = Vec::new();
    if file.take(cap + 1).read_to_end(&mut bytes).is_err() {
        return Outcome::Missing;
    }
    if bytes.len() as u64 > cap {
        // It grew after the check: the size is what it is now.
        let size = open_regular(path).map_or(0, |(_, m)| m.len()).max(bytes.len() as u64);
        return Outcome::TooLarge { size };
    }
    let hash = crate::config::hash::hash_bytes(&bytes);
    Outcome::Bytes(bytes, modified_ms(&meta), hash)
}

/// GET /v1/files/content
pub async fn content(Query(q): Query<FileQuery>) -> Response {
    let path = match checked_links(&q.path).await {
        Ok(p) => p,
        Err(refusal) => return refusal.into_response(),
    };
    let cap = match q.kind.as_deref() {
        Some("text") => TEXT_CAP,
        Some("image") => IMAGE_CAP,
        Some("pdf") => PDF_CAP,
        _ => return (StatusCode::BAD_REQUEST, "The kind is text, image or pdf.").into_response(),
    };
    let ctype = content_type(&path);
    let read = tokio::task::spawn_blocking(move || read_capped(&path, cap)).await;
    match read {
        Ok(Outcome::Bytes(bytes, modified, hash)) => (
            [
                (header::CONTENT_TYPE, ctype.to_string()),
                (MODIFIED_MS, modified.to_string()),
                (CONTENT_HASH, hash),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            ],
            bytes,
        )
            .into_response(),
        Ok(Outcome::TooLarge { size }) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({ "size": size, "limit": cap })),
        )
            .into_response(),
        Ok(Outcome::Missing) => StatusCode::NOT_FOUND.into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

/// `path` relative to `root` with `/` separators. None when it is not under `root` or not UTF-8.
fn relative(root: &std::path::Path, path: &std::path::Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("/"))
}

/// Whether every folder between `root` and the file `rel` names (relative, `/` or `\` separated) is a
/// plain folder: never a symlink or junction, wherever it points. Git for Windows walks into
/// junctions, so its lists are filtered here, as the walk and the tree never enter one. `folders`
/// remembers each folder's answer, so a big list costs one check per folder.
pub(super) fn under_plain_folders(
    root: &std::path::Path,
    rel: &str,
    folders: &mut std::collections::HashMap<PathBuf, bool>,
) -> bool {
    let rel = std::path::Path::new(rel);
    let Some(parent) = rel.parent() else {
        return false;
    };
    let mut folder = root.to_path_buf();
    for part in parent.components() {
        let std::path::Component::Normal(name) = part else {
            return false;
        };
        folder.push(name);
        let plain = *folders.entry(folder.clone()).or_insert_with(|| {
            std::fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
        });
        if !plain {
            return false;
        }
    }
    true
}

/// Whether `path` is a regular file the list may show. A link is followed only after its target is
/// checked, and the folders above the file are checked once each (`safe_folders` remembers them).
fn is_listable(path: &std::path::Path, safe_folders: &mut std::collections::HashSet<PathBuf>) -> bool {
    if let Some(folder) = path.parent()
        && !safe_folders.contains(folder)
    {
        if links_refused(folder) {
            return false;
        }
        safe_folders.insert(folder.to_path_buf());
    }
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    if meta.file_type().is_symlink() {
        return !links_refused(path) && std::fs::metadata(path).is_ok_and(|m| m.is_file());
    }
    meta.is_file()
}

/// The paths in a checkout's index, in git's (byte) order.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Tracked {
    pub files: Vec<String>,
    /// The deadline stopped git before it finished, so `files` is only the start of the index.
    pub cut: bool,
    /// `files` case-folded and sorted, where the file system ignores case; empty elsewhere.
    folded: Vec<String>,
}

impl Tracked {
    pub(super) fn new(files: Vec<String>, cut: bool) -> Self {
        let folded = if IGNORE_CASE {
            let mut folded: Vec<String> = files.iter().map(|f| f.to_lowercase()).collect();
            folded.sort_unstable();
            folded.dedup();
            folded
        } else {
            Vec::new()
        };
        Self { files, cut, folded }
    }

    /// Whether the index holds `rel` (`/`-separated, relative to the checkout). Where the file system
    /// ignores case, a name renamed only in case on disk still matches the index's spelling, so the
    /// walk doesn't list it a second time.
    pub(super) fn has(&self, rel: &str) -> bool {
        self.files.binary_search_by(|f| f.as_str().cmp(rel)).is_ok()
            || (IGNORE_CASE && self.folded.binary_search(&rel.to_lowercase()).is_ok())
    }
}

/// What the tracked list asks git, and nothing else: no `--others`, no `--exclude-standard`.
const TRACKED_ARGS: [&str; 3] = ["ls-files", "--cached", "-z"];

/// Reads `ls-files -z` output as it arrives, in chunks that may end inside a path.
#[derive(Default)]
struct TrackedReader {
    files: Vec<String>,
    pending: Vec<u8>,
}

impl TrackedReader {
    fn push(&mut self, chunk: &[u8]) {
        self.pending.extend_from_slice(chunk);
        let mut start = 0;
        while let Some(n) = self.pending[start..].iter().position(|b| *b == 0) {
            Self::add(&mut self.files, &self.pending[start..start + n]);
            start += n + 1;
        }
        self.pending.drain(..start);
    }

    /// A path listed twice in a row (a conflicted file, once per stage) is kept once. A path that is not
    /// UTF-8 can't be listed, so it is left out.
    fn add(files: &mut Vec<String>, name: &[u8]) {
        let Ok(name) = std::str::from_utf8(name) else {
            return;
        };
        if !name.is_empty() && files.last().is_none_or(|last| last != name) {
            files.push(name.to_string());
        }
    }

    /// The list, or None when git did not run to the end or the deadline.
    fn finish(mut self, stopped: crate::git::Stopped) -> Option<Tracked> {
        match stopped {
            crate::git::Stopped::Done => {
                let rest = std::mem::take(&mut self.pending);
                Self::add(&mut self.files, &rest);
                Some(Tracked::new(self.files, false))
            }
            // A half-read path at the end is dropped.
            crate::git::Stopped::Deadline => Some(Tracked::new(self.files, true)),
            _ => None,
        }
    }
}

/// Runs git for the index's paths. None when git can't run or exits with an error.
fn run_git_tracked(checkout: &FsPath, deadline: Instant) -> Option<Tracked> {
    let mut reader = TrackedReader::default();
    let never = std::sync::atomic::AtomicBool::new(false);
    let stopped = crate::git::stream(checkout, &TRACKED_ARGS, deadline, &never, |chunk| {
        reader.push(chunk);
        true
    })
    .ok()?;
    reader.finish(stopped)
}

/// The index file's length and modified time, or None while there is no index yet (its arrival is a
/// change).
type IndexStamp = Option<(u64, Option<std::time::SystemTime>)>;

/// The checkout's index stamp, or None when its git folder can't be followed: then nothing says when
/// the index changes.
fn index_stamp(checkout: &FsPath) -> Option<IndexStamp> {
    let index = super::ignores::git_dir(checkout)?.join("index");
    Some(
        std::fs::metadata(index)
            .ok()
            .map(|meta| (meta.len(), meta.modified().ok())),
    )
}

/// The most checkouts whose tracked list is kept.
const TRACKED_KEPT: usize = 8;

/// How much time a tracked read was given: a request's whole budget (the list's, the tree's), or what
/// was left of one (the search's, after `git grep`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Budget {
    Whole,
    Leftover,
}

/// The tracked lists of the last checkouts asked for, each with the index stamp it was read under.
/// Least recently used first.
struct TrackedCache(Mutex<Vec<(PathBuf, IndexStamp, Arc<Tracked>)>>);

impl TrackedCache {
    const fn new() -> Self {
        TrackedCache(Mutex::new(Vec::new()))
    }

    /// The kept list while the index is unchanged, else the answer of `run`. The answer is kept when
    /// the index can be watched, and a cut answer only when it was read with a whole budget (a huge
    /// repo then runs git once per index, not once per request). The stamp is read before `run`, so an
    /// answer is never filed under a newer index than it read. The lock is never held while `run` works.
    fn get_or_run(
        &self,
        checkout: &FsPath,
        deadline: Instant,
        budget: Budget,
        run: &dyn Fn(&FsPath, Instant) -> Option<Tracked>,
    ) -> Option<Arc<Tracked>> {
        let stamp = index_stamp(checkout);
        if let Some(stamp) = &stamp {
            let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(at) = kept.iter().position(|(p, s, _)| p == checkout && s == stamp) {
                let entry = kept.remove(at);
                let found = entry.2.clone();
                kept.push(entry);
                return Some(found);
            }
        }
        let answer = Arc::new(run(checkout, deadline)?);
        let Some(stamp) = stamp.filter(|_| budget == Budget::Whole || !answer.cut) else {
            return Some(answer);
        };
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        kept.retain(|(p, _, _)| p != checkout);
        kept.push((checkout.to_path_buf(), stamp, answer.clone()));
        if kept.len() > TRACKED_KEPT {
            kept.remove(0);
        }
        Some(answer)
    }
}

static TRACKED: TrackedCache = TrackedCache::new();

/// The paths in `checkout`'s index, read with a request's whole budget and kept until the index file's
/// length or modified time changes (on FAT or exFAT, 2 s time resolution, two writes in one tick with
/// the same length keep the older answer until the next write). None when git can't run or fails;
/// `cut` when the deadline stopped it.
pub(super) fn git_tracked(checkout: &FsPath, deadline: Instant) -> Option<Arc<Tracked>> {
    TRACKED.get_or_run(checkout, deadline, Budget::Whole, &run_git_tracked)
}

/// `git_tracked` for a caller with only what is left of its budget: a cut answer is used once and not
/// kept, so a short read never stands in for a whole one.
pub(super) fn git_tracked_leftover(checkout: &FsPath, deadline: Instant) -> Option<Arc<Tracked>> {
    TRACKED.get_or_run(checkout, deadline, Budget::Leftover, &run_git_tracked)
}

/// What `walk_unignored` finds under `root`, as the list shows it. A file link is kept only when its
/// target is listable. Stops, with `capped`, at the first file beyond `room`.
fn walk_listed(
    ignores: &mut Ignores,
    root: &FsPath,
    deadline: Instant,
    skip: &dyn Fn(&str) -> bool,
    room: usize,
) -> (Vec<String>, bool) {
    let mut files = Vec::new();
    let mut capped = false;
    let mut safe_folders = std::collections::HashSet::new();
    let never = std::sync::atomic::AtomicBool::new(false);
    let stopped = walk_unignored(ignores, root, deadline, &never, skip, &mut |rel, is_link| {
        if is_link && !is_listable(&root.join(rel), &mut safe_folders) {
            return true;
        }
        if files.len() >= room {
            capped = true;
            return false;
        }
        files.push(rel.to_string());
        true
    });
    (files, capped || stopped == crate::git::Stopped::Deadline)
}

/// The files of a project folder, sorted, and whether the list was cut short. In a checkout git's
/// index gives the tracked files and the walk, with the checkout's ignore rules, the rest; where git
/// can't run the walk gives them all. Git runs only for `Root::Checkout`.
fn list_root(
    root: &Root,
    limit: Duration,
    tracked: &dyn Fn(&FsPath, Instant) -> Option<Arc<Tracked>>,
) -> (Vec<String>, bool) {
    let deadline = Instant::now() + limit;
    let (mut files, truncated) = match root {
        Root::Plain(root) => walk_files(root, deadline),
        Root::InCheckout { root, checkout } => walk_listed(
            &mut Ignores::new(checkout, root),
            root,
            deadline,
            &|_| false,
            MAX_LIST_FILES,
        ),
        Root::Checkout(root) => {
            let found = tracked(root, deadline);
            let mut files = Vec::new();
            let mut cut = false;
            if let Some(found) = &found {
                cut = found.cut;
                // Folders already read link by link, so a big repo costs one check per folder.
                let mut safe_folders = std::collections::HashSet::new();
                let mut plain = std::collections::HashMap::new();
                for name in &found.files {
                    if files.len() >= MAX_LIST_FILES || Instant::now() >= deadline {
                        cut = true;
                        break;
                    }
                    // Files the index lists but the disk lacks, submodule folders and files under a
                    // folder link are left out.
                    if under_plain_folders(root, name, &mut plain) && is_listable(&root.join(name), &mut safe_folders) {
                        files.push(name.clone());
                    }
                }
            }
            let room = MAX_LIST_FILES.saturating_sub(files.len());
            let skip = |rel: &str| found.as_ref().is_some_and(|f| f.has(rel));
            let (untracked, walk_cut) = walk_listed(&mut Ignores::new(root, root), root, deadline, &skip, room);
            files.extend(untracked);
            (files, cut || walk_cut)
        }
    };
    files.sort();
    (files, truncated)
}
/// The files under `root` outside a repo. Symlinked and junctioned folders are not entered, and a
/// linked file is listed only when its target passes `links_refused` and is a file.
fn walk_files(root: &std::path::Path, deadline: Instant) -> (Vec<String>, bool) {
    let mut files = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            if files.len() >= MAX_LIST_FILES || Instant::now() >= deadline {
                files.sort();
                return (files, true);
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                let skipped = entry.file_name().to_str().is_some_and(|n| SKIPPED_DIRS.contains(&n));
                if !skipped {
                    folders.push(path);
                }
            } else if kind.is_file()
                || (kind.is_symlink() && !links_refused(&path) && std::fs::metadata(&path).is_ok_and(|m| m.is_file()))
            {
                files.extend(relative(root, &path));
            }
        }
    }
    files.sort();
    (files, false)
}

/// The first of these that is a folder the core may touch, spelled as the disk spells it. A folder in an installed WSL
/// distro counts (`refused_except_wsl_with`, the distros from `installed`); any other network path never does.
fn first_folder_with(candidates: impl IntoIterator<Item = PathBuf>, installed: Installed) -> Option<PathBuf> {
    let allowed = |s: &str| !refused_except_wsl_with(s, installed);
    candidates
        .into_iter()
        .find(|p| p.to_str().is_some_and(|s| !s.is_empty() && allowed(s)) && !links_refused(p) && p.is_dir())
        .map(|p| crate::projects::canonical(&p))
        // A symlink may have led somewhere the string did not show.
        .filter(|p| p.to_str().is_some_and(allowed))
}

/// The project folder of a session and whether it is a git checkout: the checkout that holds the tab's current
/// directory, at its root however deep in it the tab is, and the directory itself outside any checkout (Slice #400
/// decision 4). It is the checkout Changes reads, since both start from the same `Place`. The root goes through
/// `first_folder_with`; None when the tab is nowhere, or in a place the core may not touch.
///
/// Git runs only in the checkout the tab was launched in (`Root::Checkout`). Any other checkout is a
/// `Root::InCheckout`: the current directory is learned from what the terminal printed, and git run in a checkout
/// nobody chose would run the commands a hostile `.git/config` names (`core.fsmonitor`).
pub(super) fn project_root(row: &SessionInfo, place: &Place) -> Option<Root> {
    project_root_with(row, place, &installed_distros)
}

/// The folder `project_root` roots `place` at, and whether it is a checkout: the checkout holding the place's folder,
/// or the folder itself. It reads only that folder and the folders above it, with the distros from `installed`, and
/// never the launch folder: what a background reader may read (`current_project`, #524).
pub(super) fn tree_root_with(place: &Place, installed: Installed) -> Option<(PathBuf, bool)> {
    let dir = first_folder_with([place.dir()?.to_path_buf()], installed)?;
    let Some(checkout) = checkout_above(&dir) else {
        return Some((dir, false));
    };
    Some((first_folder_with([checkout], installed)?, true))
}

/// `project_root` with the installed distros from `installed`.
fn project_root_with(row: &SessionInfo, place: &Place, installed: Installed) -> Option<Root> {
    let (root, checkout) = tree_root_with(place, installed)?;
    if !checkout {
        return Some(Root::Plain(root));
    }
    let launched_here = checkout_of(row)
        .is_some_and(|launch| crate::projects::same_path(&launch.to_string_lossy(), &root.to_string_lossy()));
    Some(if launched_here {
        Root::Checkout(root)
    } else {
        Root::InCheckout {
            checkout: root.clone(),
            root,
        }
    })
}

/// GET /v1/sessions/{tab}/files
pub async fn list(State(st): State<AppState>, Path(tab): Path<String>) -> Response {
    let Some(row) = row_of(&st, &tab) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let done = tokio::task::spawn_blocking(move || {
        let place = place_of(&st, &row);
        let Some(found) = project_root(&row, &place) else {
            return Err(place.sentence("Files"));
        };
        let root = found.path().to_path_buf();
        let (files, truncated) = list_root(&found, LIST_BUDGET, &git_tracked);
        Ok((root, files, truncated, place))
    })
    .await;
    match done {
        Ok(Ok((root, files, truncated, place))) => Json(FileList {
            root: strip_verbatim(&root).unwrap_or_default(),
            files,
            truncated,
            shown: place.shown().map(str::to_string),
            note: place.note(),
        })
        .into_response(),
        Ok(Err(sentence)) => (StatusCode::NOT_FOUND, sentence).into_response(),
        Err(_) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row_in(cwd: &FsPath) -> SessionInfo {
        use stackade_protocol::api::{CommandState, SessionState};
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
            generation: None,
        }
    }

    fn open(dir: &FsPath) -> Place {
        Place::Open {
            dir: dir.to_path_buf(),
            shown: dir.to_string_lossy().into_owned(),
            fell_back: None,
        }
    }

    /// Slice #400 decision 4 (it amends review 6r-2's second decision): the tree is rooted at the checkout that holds
    /// the tab's directory, however deep in it the tab is, and at the directory itself outside any checkout.
    #[test]
    fn the_tree_is_rooted_at_the_checkout_holding_the_current_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let repo = base.join("repo");
        let other = base.join("other");
        let plain = base.join("plain");
        for dir in [repo.join("sub").join("deep"), other.join("sub"), plain.clone()] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(other.join(".git")).unwrap();
        let row = row_in(&repo);
        // Deep in the launch checkout: its root, and git may run there.
        assert_eq!(
            project_root(&row, &open(&repo.join("sub").join("deep"))),
            Some(Root::Checkout(repo.clone()))
        );
        assert_eq!(project_root(&row, &open(&repo)), Some(Root::Checkout(repo.clone())));
        // In another checkout: that checkout's root, and git never runs there (a hostile `.git/config`).
        assert_eq!(
            project_root(&row, &open(&other.join("sub"))),
            Some(Root::InCheckout {
                root: other.clone(),
                checkout: other.clone()
            })
        );
        // Outside any checkout: the folder itself.
        assert_eq!(project_root(&row, &open(&plain)), Some(Root::Plain(plain)));
    }

    #[test]
    fn a_launch_in_a_subfolder_is_rooted_at_its_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let row = row_in(&repo.join("sub"));
        assert_eq!(project_root(&row, &open(&repo.join("sub"))), Some(Root::Checkout(repo)));
    }

    #[test]
    fn a_tab_with_no_folder_or_a_refused_one_has_no_root() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let row = row_in(&base);
        assert_eq!(project_root(&row, &Place::Nowhere), None);
        let shown = r"\\192.0.2.1\share".to_string();
        assert_eq!(
            project_root(
                &row,
                &Place::Unopenable {
                    shown,
                    why: crate::server::place::Why::Network
                }
            ),
            None
        );
    }

    #[test]
    fn a_repo_in_the_home_folder_counts_only_for_the_home_folder_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let home = crate::projects::canonical(tmp.path()).join("home");
        let x = home.join("projects").join("x");
        let y = home.join("projects").join("y");
        std::fs::create_dir_all(&x).unwrap();
        std::fs::create_dir_all(y.join("src")).unwrap();
        std::fs::create_dir_all(home.join(".git")).unwrap();
        std::fs::create_dir_all(y.join(".git")).unwrap();
        assert_eq!(checkout_above_with(&x, Some(&home)), None);
        assert_eq!(checkout_above_with(&home, Some(&home)), Some(home.clone()));
        assert_eq!(checkout_above_with(&y.join("src"), Some(&home)), Some(y));
        // Without a known home folder the repo above counts, as it did.
        assert_eq!(checkout_above_with(&x, None), Some(home));
    }

    #[test]
    fn a_dot_git_link_ends_the_walk_up_with_no_checkout() {
        let tmp = tempfile::tempdir().unwrap();
        let base = crate::projects::canonical(tmp.path());
        let outer = base.join("outer");
        let inner = outer.join("inner");
        let target = base.join("elsewhere");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        std::fs::create_dir_all(outer.join(".git")).unwrap();
        if !link_dir(&target, &inner.join(".git")) {
            eprintln!("skipped: this OS refused the link");
            return;
        }
        assert_eq!(checkout_above_with(&inner, None), None);
        assert_eq!(checkout_above_with(&outer, None), Some(outer));
    }

    /// A folder link at `link` to `target`: a symlink, else on Windows a junction. False when refused.
    fn link_dir(target: &std::path::Path, link: &std::path::Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            if std::os::windows::fs::symlink_dir(target, link).is_ok() {
                return true;
            }
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|o| o.status.success())
        }
    }

    fn git(root: &std::path::Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn put(root: &std::path::Path, rel: &str, text: &str) {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A temp folder (canonical, as the core's roots are) and the guard that removes it.
    fn temp() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let root = crate::projects::canonical(tmp.path());
        (tmp, root)
    }

    /// A temp checkout made by git.
    fn repo() -> (tempfile::TempDir, PathBuf) {
        let (tmp, root) = temp();
        git(&root, &["init", "-q"]);
        (tmp, root)
    }

    /// A temp folder with an empty `.git` folder: a checkout to the core, and no git is run in it.
    fn fake_repo() -> (tempfile::TempDir, PathBuf) {
        let (tmp, root) = temp();
        std::fs::create_dir(root.join(".git")).unwrap();
        (tmp, root)
    }

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    /// The whole list, under a time limit no machine reaches: a person's 2 s can pass before git answers
    /// on a busy machine (#634). A cut list is named before a test looks at what it holds.
    #[track_caller]
    fn whole_list(root: &Root, tracked: &dyn Fn(&FsPath, Instant) -> Option<Arc<Tracked>>) -> Vec<String> {
        let (files, truncated) = list_root(root, Duration::from_secs(600), tracked);
        assert!(!truncated, "the list was cut short, in a folder this small by time");
        files
    }

    #[test]
    fn a_list_out_of_time_is_cut_and_says_so() {
        let (_tmp, root) = fake_repo();
        put(&root, "a.txt", "");
        let kinds = [
            Root::Plain(root.clone()),
            Root::Checkout(root.clone()),
            Root::InCheckout {
                root: root.clone(),
                checkout: root,
            },
        ];
        for (kind, root) in kinds.iter().enumerate() {
            // No time at all: every machine is too slow for it.
            let (files, truncated) = list_root(root, Duration::ZERO, &|_, _| None);
            assert!(truncated, "kind {kind}");
            assert!(files.is_empty(), "kind {kind}: {files:?}");
        }
    }

    #[test]
    fn in_a_checkout_untracked_files_follow_gitignore() {
        let (_tmp, root) = repo();
        put(&root, "keep.log", "");
        git(&root, &["add", "-f", "keep.log"]);
        put(&root, ".gitignore", "*.log\n");
        put(&root, "a.log", "");
        put(&root, "b.txt", "");
        let files = whole_list(&Root::Checkout(root), &git_tracked);
        assert_eq!(files, [".gitignore", "b.txt", "keep.log"]);
    }

    #[cfg(windows)]
    #[test]
    fn in_a_checkout_a_junction_in_an_untracked_folder_is_never_walked() {
        let (_tmp, root) = repo();
        let (_other, elsewhere) = temp();
        for i in 0..50 {
            put(&elsewhere, &format!("f{i}.txt"), "");
        }
        put(&root, "new/real.txt", "");
        if !link_dir(&elsewhere, &root.join("new/link")) {
            eprintln!("skipped: this OS refused the link");
            return;
        }
        let files = whole_list(&Root::Checkout(root), &git_tracked);
        assert_eq!(files, ["new/real.txt"]);
    }

    #[test]
    fn a_reported_folder_in_a_checkout_lists_without_its_ignored_files() {
        let (_tmp, repo) = fake_repo();
        put(&repo, ".gitignore", "*.log\n");
        put(&repo, "sub/a.txt", "");
        put(&repo, "sub/b.log", "");
        put(&repo, "top.txt", "");
        let root = Root::InCheckout {
            root: repo.join("sub"),
            checkout: repo,
        };
        let files = whole_list(&root, &|_, _| panic!("git ran"));
        assert_eq!(files, ["a.txt"]);
    }

    #[test]
    fn the_tracked_list_reads_only_the_index() {
        assert_eq!(TRACKED_ARGS, ["ls-files", "--cached", "-z"]);
    }

    #[test]
    fn the_tracked_list_is_read_again_only_when_the_index_changes() {
        let (_tmp, root) = repo();
        put(&root, "a.txt", "");
        git(&root, &["add", "a.txt"]);
        let cache = TrackedCache::new();
        let runs = std::cell::Cell::new(0);
        let ask = || {
            cache
                .get_or_run(&root, far(), Budget::Whole, &|dir, deadline| {
                    runs.set(runs.get() + 1);
                    run_git_tracked(dir, deadline)
                })
                .unwrap()
        };
        assert_eq!(ask().files, ["a.txt"]);
        assert_eq!(ask().files, ["a.txt"]);
        assert_eq!(runs.get(), 1);
        put(&root, "b.txt", "");
        git(&root, &["add", "b.txt"]);
        let third = ask();
        assert_eq!(runs.get(), 2);
        assert_eq!(third.files, ["a.txt", "b.txt"]);
        assert!(third.has("b.txt") && !third.has("c.txt"));
    }

    #[test]
    fn a_cut_tracked_list_is_kept_until_the_index_changes() {
        let (_tmp, root) = fake_repo();
        let cache = TrackedCache::new();
        let runs = std::cell::Cell::new(0);
        let ask = || {
            cache
                .get_or_run(&root, far(), Budget::Whole, &|_, _| {
                    runs.set(runs.get() + 1);
                    Some(Tracked::new(vec!["a.txt".into()], true))
                })
                .unwrap()
        };
        assert!(ask().cut);
        assert!(ask().cut);
        assert_eq!(runs.get(), 1);
        // The index appears: a new key, so git is asked again.
        put(&root, ".git/index", "x");
        assert!(ask().cut);
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn a_cut_tracked_list_read_in_leftover_time_is_used_once() {
        // PR review of 6t: the search reads the list with what `git grep` left of its 3 s, so a cut
        // answer from it must not stand in for the file list's whole 2 s read.
        let (_tmp, root) = fake_repo();
        let cache = TrackedCache::new();
        let runs = std::cell::Cell::new(0);
        let ask = |budget, cut| {
            cache
                .get_or_run(&root, far(), budget, &|_, _| {
                    runs.set(runs.get() + 1);
                    Some(Tracked::new(vec!["a.txt".into()], cut))
                })
                .unwrap()
        };
        assert!(ask(Budget::Leftover, true).cut);
        assert!(ask(Budget::Leftover, true).cut);
        assert_eq!(runs.get(), 2, "a leftover cut answer is not kept");
        assert!(!ask(Budget::Whole, false).cut);
        assert!(
            !ask(Budget::Leftover, true).cut,
            "a kept whole answer serves the search"
        );
        assert_eq!(runs.get(), 3);
    }

    #[test]
    fn a_whole_tracked_list_read_in_leftover_time_is_kept() {
        let (_tmp, root) = fake_repo();
        let cache = TrackedCache::new();
        let runs = std::cell::Cell::new(0);
        let ask = || {
            cache
                .get_or_run(&root, far(), Budget::Leftover, &|_, _| {
                    runs.set(runs.get() + 1);
                    Some(Tracked::new(vec!["a.txt".into()], false))
                })
                .unwrap()
        };
        ask();
        ask();
        assert_eq!(runs.get(), 1);
    }

    #[test]
    fn a_checkout_whose_git_folder_cant_be_followed_is_read_every_time() {
        // PR review of 6t: with no git folder there is no index to watch, so a kept list would never go
        // stale. A `gitdir:` naming a network path is not followed (6t decision 10), and is never touched.
        let (_tmp, root) = temp();
        put(&root, ".git", "gitdir: //srv/share/x.git\n");
        assert!(super::super::ignores::git_dir(&root).is_none());
        let cache = TrackedCache::new();
        let runs = std::cell::Cell::new(0);
        let ask = || {
            cache
                .get_or_run(&root, far(), Budget::Whole, &|_, _| {
                    runs.set(runs.get() + 1);
                    Some(Tracked::new(vec!["a.txt".into()], false))
                })
                .unwrap()
        };
        assert_eq!(ask().files, ["a.txt"]);
        assert_eq!(ask().files, ["a.txt"]);
        assert_eq!(runs.get(), 2);
    }

    #[test]
    fn the_tracked_cache_keeps_8_checkouts() {
        let checkouts: Vec<_> = (0..9).map(|_| fake_repo()).collect();
        let cache = TrackedCache::new();
        let runs = std::cell::Cell::new(0);
        let ask = |root: &std::path::Path| {
            cache
                .get_or_run(root, far(), Budget::Whole, &|_, _| {
                    runs.set(runs.get() + 1);
                    Some(Tracked::default())
                })
                .unwrap();
        };
        for (_, root) in &checkouts {
            ask(root);
        }
        assert_eq!(runs.get(), 9);
        ask(&checkouts[8].1);
        assert_eq!(runs.get(), 9, "the ninth is kept");
        ask(&checkouts[0].1);
        assert_eq!(runs.get(), 10, "the first was dropped");
    }

    #[test]
    fn a_conflicted_file_is_listed_once() {
        let mut reader = TrackedReader::default();
        reader.push(b"a.txt\0a.txt\0a.");
        reader.push(b"txt\0b.txt\0");
        let tracked = reader.finish(crate::git::Stopped::Done).unwrap();
        assert_eq!(tracked.files, ["a.txt", "b.txt"]);
        assert!(!tracked.cut);
    }

    #[test]
    fn without_git_a_checkout_is_listed_by_its_rules() {
        let (_tmp, root) = fake_repo();
        put(&root, ".gitignore", "*.log\n");
        put(&root, "a.log", "");
        put(&root, "b.txt", "");
        let files = whole_list(&Root::Checkout(root), &|_, _| None);
        assert_eq!(files, [".gitignore", "b.txt"]);
    }

    #[test]
    fn the_tracked_check_ignores_case_where_the_file_system_does() {
        let t = Tracked::new(vec!["Readme.md".into(), "Src/a.rs".into()], false);
        assert!(t.has("Readme.md") && t.has("Src/a.rs"));
        assert_eq!(
            t.has("README.md") && t.has("src/a.rs"),
            cfg!(any(windows, target_os = "macos"))
        );
        assert!(!t.has("Readme.txt") && !t.has("src/b.rs"));
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn a_file_renamed_only_in_case_is_listed_once() {
        // Final review of 6t: the index still holds the old case and the disk the new one, so the walk
        // must not list the disk's spelling as a second, untracked file.
        let (_tmp, root) = fake_repo();
        put(&root, "README.md", "");
        put(&root, "src/a.rs", "");
        put(&root, "new.txt", "");
        let tracked = |_: &FsPath, _: Instant| {
            Some(Arc::new(Tracked::new(
                vec!["Readme.md".into(), "Src/a.rs".into()],
                false,
            )))
        };
        let files = whole_list(&Root::Checkout(root), &tracked);
        assert_eq!(files, ["Readme.md", "Src/a.rs", "new.txt"]);
    }

    #[test]
    fn a_pdf_saved_with_its_notes_can_be_opened_again() {
        // PR review of 6q-6: a PDF tab opens 58 MB, as much as a save of a PDF may write.
        assert_eq!(PDF_CAP, 58 * 1024 * 1024);
    }

    #[test]
    fn refuses_unc_device_and_nul_paths_everywhere() {
        for p in [
            r"\\srv\share\a",
            "//srv/share/a",
            r"\\?\C:\a",
            r"\\.\pipe\x",
            "//?/C:/a",
            "//./pipe/x",
            r"\??\C:\a",
            "/home/u/a\0b",
        ] {
            assert!(refused(p), "{p:?} should be refused");
        }
    }

    /// `refused_except_wsl_with` against a fixed list of installed distros.
    fn wsl_refused(path: &str, installed: &[&str]) -> bool {
        refused_except_wsl_with(path, &|| installed.iter().map(|d| d.to_string()).collect())
    }

    #[test]
    fn an_installed_distros_share_is_opened_on_an_exact_match() {
        for p in [
            r"\\wsl.localhost\Ubuntu",
            r"\\wsl.localhost\Ubuntu\home\me\proj",
            r"\\wsl$\Ubuntu\home\me\proj",
            // Either separator, and the host and the distro in any case, as Windows reads them.
            "//wsl.localhost/Ubuntu/home/me",
            r"\\WSL.LOCALHOST\ubuntu\home",
            r"\\wsl$\UBUNTU\a/b\c",
        ] {
            assert!(!wsl_refused(p, &["Ubuntu", "Debian"]), "{p:?} should open");
        }
        // The distro the path names is the one that counts, not the first of the list.
        assert!(!wsl_refused(r"\\wsl.localhost\Debian\x", &["Ubuntu", "Debian"]));
    }

    /// The read paths (the viewer's `stat` and `content`, `resolve`) take a file in an installed distro and no other
    /// share (ADR 0008), and every folder the side pane reads goes through `off_limits_with`.
    #[test]
    fn the_read_paths_take_an_installed_distros_file_and_no_other_share() {
        let list = || vec!["Ubuntu".to_string()];
        let share = r"\\wsl.localhost\Ubuntu\home\me\a.rs";
        assert_eq!(checked_with(share, &list), Ok(PathBuf::from(share)));
        for no in [
            r"\\wsl.localhost\Debian\home\me\a.rs",
            r"\\192.0.2.1\share\a.rs",
            r"\\wsl.localhost.evil\Ubuntu\a.rs",
        ] {
            assert!(checked_with(no, &list).is_err(), "{no}");
            assert_eq!(
                existing_file_by(no, &|p| refused_except_wsl_with(p, &list)),
                None,
                "{no}"
            );
            assert!(off_limits_with(FsPath::new(no), &list, &|_| false), "{no}");
        }
        assert!(!off_limits_with(
            FsPath::new(r"\\wsl.localhost\Ubuntu\home\me"),
            &list,
            &|_| false
        ));
        // A link that leads somewhere the core may not go keeps a folder off limits, whatever its text says.
        assert!(off_limits_with(FsPath::new(r"C:\work"), &list, &|_| true));
    }

    #[test]
    fn a_shares_canonical_form_reads_as_its_plain_unc_path() {
        assert_eq!(
            unc_of_verbatim(FsPath::new(r"\\?\UNC\wsl.localhost\Ubuntu\home")).as_deref(),
            Some(r"\\wsl.localhost\Ubuntu\home")
        );
        assert_eq!(unc_of_verbatim(FsPath::new(r"\\?\C:\x")), None);
        assert_eq!(unc_of_verbatim(FsPath::new(r"C:\x")), None);
    }

    #[test]
    fn a_look_alike_of_the_wsl_server_is_refused() {
        for p in [
            r"\\wsl.localhost.example.com\Ubuntu\home",
            r"\\wsl.localhost@SSL\Ubuntu\home",
            r"\\wsl.localhost@8080\Ubuntu\home",
            r"\\wsl.localhost.\Ubuntu\home",
            r"\\wsl.localhost:445\Ubuntu\home",
            r"\\wsl.localhostevil\Ubuntu\home",
            r"\\evilwsl.localhost\Ubuntu\home",
            r"\\wsl$.example.com\Ubuntu\home",
            r"\\wsl$x\Ubuntu\home",
            r"\\wsl\Ubuntu\home",
            r"\\wsl.localhost\\Ubuntu\home",
            // The text starts like a WSL share, but the server is another one.
            r"\\192.0.2.1\wsl.localhost\Ubuntu",
            r"\\evil\Ubuntu\wsl.localhost",
            r"\\evil\wsl$\Ubuntu",
            // A third separator, a bare server and a missing distro.
            r"\\\wsl.localhost\Ubuntu\home",
            r"\\wsl.localhost",
            r"\\wsl.localhost\",
            r"\\wsl$",
        ] {
            assert!(wsl_refused(p, &["Ubuntu"]), "{p:?} should be refused");
        }
    }

    #[test]
    fn the_verbatim_and_device_forms_of_a_wsl_share_are_refused() {
        for p in [
            r"\\?\UNC\wsl.localhost\Ubuntu\home",
            r"\\?\UNC\wsl$\Ubuntu\home",
            "//?/UNC/wsl.localhost/Ubuntu/home",
            r"\\.\UNC\wsl.localhost\Ubuntu\home",
            r"\\?\wsl.localhost\Ubuntu\home",
            r"\\.\wsl.localhost\Ubuntu\home",
            r"\??\UNC\wsl.localhost\Ubuntu\home",
        ] {
            assert!(wsl_refused(p, &["Ubuntu"]), "{p:?} should be refused");
        }
    }

    #[test]
    fn a_distro_that_is_not_installed_is_refused() {
        for p in [
            r"\\wsl.localhost\Debian\home",
            r"\\wsl$\Debian",
            // Names that read like an installed one.
            r"\\wsl.localhost\Ubuntu.\home",
            r"\\wsl.localhost\Ubuntu \home",
            r"\\wsl.localhost\Ubuntu-22.04\home",
            r"\\wsl.localhost\Ubuntu2\home",
            r"\\wsl.localhost\Ubunt\home",
            r"\\wsl.localhost\Ubuntu@SSL\home",
            r"\\wsl.localhost\..\home",
            r"\\wsl.localhost\.\home",
        ] {
            assert!(wsl_refused(p, &["Ubuntu"]), "{p:?} should be refused");
        }
        // WSL lists none, or can't be asked.
        assert!(wsl_refused(r"\\wsl.localhost\Ubuntu\home", &[]));
    }

    #[test]
    fn a_name_that_only_folds_to_an_installed_distro_is_refused() {
        // U+212A (Kelvin sign) lowercases to `k`, and U+0130 (dotted capital I) to `i` and a dot: Unicode case folding
        // would admit a share WSL doesn't have. Only the case of the ASCII letters doesn't count.
        for p in [
            "\\\\wsl.localhost\\\u{212a}ali-linux\\home",
            "\\\\wsl$\\\u{212a}ALI-LINUX",
            "\\\\wsl.localhost\\kal\u{130}-linux\\home",
        ] {
            assert!(wsl_refused(p, &["kali-linux"]), "{p:?} should be refused");
        }
        assert!(!wsl_refused(r"\\wsl.localhost\KALI-Linux\home", &["kali-linux"]));
        // A distro with a non-ASCII name opens only under that very spelling.
        assert!(!wsl_refused(
            "\\\\wsl.localhost\\\u{e9}t\u{e9}\\home",
            &["\u{e9}t\u{e9}"]
        ));
        assert!(wsl_refused(
            "\\\\wsl.localhost\\\u{c9}T\u{c9}\\home",
            &["\u{e9}t\u{e9}"]
        ));
    }

    #[test]
    fn what_wsl_prints_is_taken_as_a_list_only_when_it_exited_cleanly_and_names_distros() {
        let utf16 = |text: &str| -> Vec<u8> {
            std::iter::once(0xfeff_u16)
                .chain(text.encode_utf16())
                .flat_map(u16::to_le_bytes)
                .collect()
        };
        let names = utf16("Ubuntu\r\nkali-linux\r\ndocker-desktop\r\n");
        assert_eq!(
            listed(Some((0, names.clone()))),
            Some(vec!["Ubuntu".to_string(), "kali-linux".to_string()])
        );
        // Not done in time (and then ended), or a failure: the list is unknown, whatever it printed, never "no
        // distro" (#437's follow-up round).
        assert_eq!(listed(None), None);
        assert_eq!(listed(Some((1, names))), None);
        // A sentence for a PC with WSL and no distro is no distro's name, even when WSL exits with 0.
        for sentence in [
            "Windows Subsystem for Linux has no installed distributions.\r\n",
            "Windows Subsystem for Linux has no installed distributions.\r\nYou can resolve this by installing a distribution.\r\n",
            "There are no running distributions.\r\n",
        ] {
            assert_eq!(listed(Some((0, utf16(sentence)))), Some(Vec::new()), "{sentence}");
        }
    }

    #[test]
    fn every_other_network_path_is_refused_whatever_wsl_lists() {
        for p in [
            r"\\server\share\a",
            "//server/share/a",
            r"\\192.0.2.1\Ubuntu\home",
            r"\\localhost\Ubuntu\home",
            r"\\Ubuntu\wsl.localhost\home",
            r"\\?\C:\a",
            r"\\.\pipe\x",
            r"\??\C:\a",
            "/\\server/share",
        ] {
            assert!(
                wsl_refused(p, &["Ubuntu", "server", "share", "192.0.2.1"]),
                "{p:?} should be refused"
            );
        }
    }

    #[test]
    fn a_wsl_path_that_steps_out_of_its_distro_or_hides_a_dot_is_refused() {
        for p in [
            r"\\wsl.localhost\Ubuntu\..\Debian\home",
            r"\\wsl.localhost\Ubuntu\home\..\..\..\x",
            "//wsl.localhost/Ubuntu/home/../../x",
            r"\\wsl.localhost\Ubuntu\home\.\x",
            // Windows drops trailing dots and spaces, which turns these into `..`.
            r"\\wsl.localhost\Ubuntu\home\... \x",
            r"\\wsl.localhost\Ubuntu\home\.. \x",
            "\\\\wsl.localhost\\Ubuntu\\home\0\\x",
        ] {
            assert!(wsl_refused(p, &["Ubuntu"]), "{p:?} should be refused");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_wsl_path_keeps_the_windows_name_rules() {
        for p in [
            r"\\wsl.localhost\Ubuntu\home\NUL",
            r"\\wsl.localhost\Ubuntu\home\con.txt",
            r"\\wsl.localhost\Ubuntu\home\a.txt:stream",
            r"\\wsl.localhost\Ubuntu\C:\x",
        ] {
            assert!(wsl_refused(p, &["Ubuntu"]), "{p:?} should be refused");
        }
        assert!(!wsl_refused(r"\\wsl.localhost\Ubuntu\home\console.rs", &["Ubuntu"]));
    }

    #[test]
    fn the_distro_list_is_asked_only_for_a_wsl_share() {
        let asked = std::cell::Cell::new(0);
        let list = || {
            asked.set(asked.get() + 1);
            vec!["Ubuntu".to_string()]
        };
        for p in [
            r"C:\a\b",
            "/home/u",
            r"\\server\share",
            r"\\?\UNC\wsl.localhost\Ubuntu",
            r"\\wsl.localhost.example.com\Ubuntu",
            r"\\wsl.localhost",
        ] {
            refused_except_wsl_with(p, &list);
        }
        assert_eq!(asked.get(), 0);
        refused_except_wsl_with(r"\\wsl.localhost\Ubuntu\x", &list);
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn a_reported_folder_on_another_share_is_skipped_for_the_next_candidate() {
        let tmp = tempfile::tempdir().unwrap();
        let local = tmp.path().to_path_buf();
        // None of these reaches the disk: each is refused by its text. The list names the servers too, so only the
        // exact WSL match could let one through.
        let list = || vec!["Ubuntu".to_string(), "192.0.2.1".to_string(), "server".to_string()];
        for share in [
            r"\\192.0.2.1\share\proj",
            r"\\server\share",
            r"\\wsl.localhost.example.com\Ubuntu\home",
            r"\\wsl.localhost@SSL\Ubuntu\home",
            r"\\?\UNC\wsl.localhost\Ubuntu\home",
            r"\\wsl.localhost\Debian\home",
        ] {
            let found = first_folder_with([PathBuf::from(share), local.clone()], &list);
            assert_eq!(found, Some(crate::projects::canonical(&local)), "{share}");
            assert_eq!(first_folder_with([PathBuf::from(share)], &list), None, "{share}");
        }
    }

    #[test]
    fn the_distro_list_is_remembered_for_five_seconds() {
        let cache = Mutex::new(None);
        let start = Instant::now();
        let asked = std::cell::Cell::new(0);
        let fetch = |_| {
            asked.set(asked.get() + 1);
            Some(vec![format!("Ubuntu{}", asked.get())])
        };
        let far = Some(start + Duration::from_secs(60));
        let listed = |name: &str| Some(vec![name.to_string()]);
        assert_eq!(remembered(&cache, &|| start, far, fetch), listed("Ubuntu1"));
        let later = |secs| move || start + Duration::from_secs(secs);
        assert_eq!(remembered(&cache, &later(4), far, fetch), listed("Ubuntu1"));
        assert_eq!(asked.get(), 1);
        assert_eq!(remembered(&cache, &later(6), far, fetch), listed("Ubuntu2"));
        // The new list is remembered from when it was stored.
        assert_eq!(remembered(&cache, &later(10), far, fetch), listed("Ubuntu2"));
        assert_eq!(asked.get(), 2);
    }

    /// #437's follow-up round: a `wsl.exe -l -q` that failed or was too slow leaves the list unknown, never "no distro".
    /// The unknown is remembered for the same 5 seconds, so a hung WSL isn't asked again on every poll, but only after
    /// an ask that had its whole wait: one cut short by a nearer deadline says nothing of WSL.
    #[test]
    fn a_failed_distro_list_is_remembered_as_unknown_not_as_no_distro() {
        let start = Instant::now();
        let far = Some(start + Duration::from_secs(60));
        let later = |secs| move || start + Duration::from_secs(secs);
        let waits = std::cell::RefCell::new(Vec::new());
        let fails = |wait| {
            waits.borrow_mut().push(wait);
            None
        };
        let answers = |wait| {
            waits.borrow_mut().push(wait);
            Some(vec!["Ubuntu".to_string()])
        };
        let cache = Mutex::new(None);
        assert_eq!(remembered(&cache, &|| start, far, fails), None);
        assert_eq!(remembered(&cache, &later(4), far, answers), None);
        assert_eq!(*waits.borrow(), [LIST_WAIT]);
        // Asked again once the 5 seconds have passed.
        assert_eq!(
            remembered(&cache, &later(6), far, answers),
            Some(vec!["Ubuntu".to_string()])
        );
        // An ask with 2 seconds left waits 2 seconds, and its failure isn't remembered.
        waits.borrow_mut().clear();
        let cache = Mutex::new(None);
        let near = Some(start + Duration::from_secs(2));
        assert_eq!(remembered(&cache, &|| start, near, fails), None);
        assert_eq!(
            remembered(&cache, &later(1), far, answers),
            Some(vec!["Ubuntu".to_string()])
        );
        assert_eq!(*waits.borrow(), [Duration::from_secs(2), LIST_WAIT]);
    }

    /// The side pane's own list (`installed_distros`) has the whole wait, on the real clock: its failure is remembered
    /// too, so a hung WSL isn't asked again on every tree poll.
    #[test]
    fn the_side_panes_failed_distro_list_is_remembered() {
        let cache = Mutex::new(None);
        let asked = std::cell::Cell::new(0);
        let fails = |_| {
            asked.set(asked.get() + 1);
            None
        };
        assert_eq!(remembered(&cache, &Instant::now, None, fails), None);
        assert_eq!(remembered(&cache, &Instant::now, None, fails), None);
        assert_eq!(asked.get(), 1);
    }

    /// A reader with a time budget (the reference note) gets the list WSL last gave, whatever its age, and never waits
    /// for `wsl.exe`: a list that is missing or old is asked for again on a thread of its own, one at a time.
    #[test]
    fn the_remembered_distro_list_is_read_without_asking_wsl() {
        static CACHE: Mutex<Option<(Instant, Listing)>> = Mutex::new(None);
        static ASKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let start = Instant::now();
        let later = |secs| move || start + Duration::from_secs(secs);
        let jobs: std::cell::RefCell<Vec<Box<dyn FnOnce() + Send>>> = Default::default();
        let spawn = |job: Box<dyn FnOnce() + Send>| jobs.borrow_mut().push(job);
        let fetch = || Some(vec!["Ubuntu".to_string()]);
        // Nothing listed yet: nothing to read, and one ask starts beside the reader.
        assert!(remembered_now(&CACHE, &|| start, &ASKING, fetch, spawn).is_empty());
        assert!(remembered_now(&CACHE, &|| start, &ASKING, fetch, spawn).is_empty());
        assert_eq!(jobs.borrow().len(), 1, "one ask at a time");
        jobs.borrow_mut().pop().unwrap()();
        assert_eq!(remembered_now(&CACHE, &later(4), &ASKING, fetch, spawn), ["Ubuntu"]);
        assert!(jobs.borrow().is_empty(), "a fresh list is not asked for again");
        // An old list is still read at once, and asked for again.
        let renamed = || Some(vec!["Debian".to_string()]);
        assert_eq!(remembered_now(&CACHE, &later(60), &ASKING, renamed, spawn), ["Ubuntu"]);
        jobs.borrow_mut().pop().unwrap()();
        assert_eq!(remembered_now(&CACHE, &later(61), &ASKING, renamed, spawn), ["Debian"]);
    }

    /// #503: a checkout's pointer into a WSL share is judged against the list WSL last gave, whatever its age, and asked
    /// for again beside the reader when old; only while WSL has never given a list does the reader wait for one, so a
    /// worktree in a distro keeps its checkout on a cold start. A list that failed is no list: it is asked for again once
    /// its 5 seconds have passed.
    #[test]
    fn a_pointer_into_wsl_waits_for_the_distro_list_only_until_wsl_first_answers() {
        use std::sync::atomic::{AtomicBool, AtomicUsize};
        static CACHE: Mutex<Option<(Instant, Listing)>> = Mutex::new(None);
        static ASKING: AtomicBool = AtomicBool::new(false);
        static WAITED: AtomicUsize = AtomicUsize::new(0);
        static ANSWER: Mutex<Listing> = Mutex::new(None);
        let start = Instant::now();
        let later = |secs| move || start + Duration::from_secs(secs);
        let jobs: std::cell::RefCell<Vec<Box<dyn FnOnce() + Send>>> = Default::default();
        let spawn = |job: Box<dyn FnOnce() + Send>| jobs.borrow_mut().push(job);
        let fetch = |wait: Duration| {
            assert_eq!(wait, LIST_WAIT);
            WAITED.fetch_add(1, Ordering::SeqCst);
            ANSWER.lock().unwrap().clone()
        };
        let answer = |list: Listing| *ANSWER.lock().unwrap() = list;
        // WSL fails: nothing is followed, and the failure is kept for its 5 seconds.
        assert!(listed_or_asked(&CACHE, &|| start, &ASKING, fetch, spawn).is_empty());
        assert!(listed_or_asked(&CACHE, &later(4), &ASKING, fetch, spawn).is_empty());
        assert_eq!(WAITED.load(Ordering::SeqCst), 1);
        // Then it answers, and the reader waits for that answer: it has none to read.
        answer(Some(vec!["Ubuntu".into()]));
        assert_eq!(listed_or_asked(&CACHE, &later(6), &ASKING, fetch, spawn), ["Ubuntu"]);
        assert_eq!(WAITED.load(Ordering::SeqCst), 2);
        assert!(jobs.borrow().is_empty(), "the reader asked, nothing beside it");
        // Once WSL has answered, an old list is read at once and asked for again beside the reader.
        answer(Some(vec!["Debian".into()]));
        assert_eq!(listed_or_asked(&CACHE, &later(60), &ASKING, fetch, spawn), ["Ubuntu"]);
        assert_eq!(WAITED.load(Ordering::SeqCst), 2, "the reader didn't wait");
        assert_eq!(jobs.borrow().len(), 1);
        jobs.borrow_mut().pop().unwrap()();
        assert_eq!(listed_or_asked(&CACHE, &later(61), &ASKING, fetch, spawn), ["Debian"]);
        // A PC whose WSL lists no distro is answered too: no wait for it again.
        answer(Some(Vec::new()));
        listed_or_asked(&CACHE, &later(120), &ASKING, fetch, spawn);
        jobs.borrow_mut().pop().unwrap()();
        let waited = WAITED.load(Ordering::SeqCst);
        assert!(listed_or_asked(&CACHE, &later(200), &ASKING, fetch, spawn).is_empty());
        assert_eq!(WAITED.load(Ordering::SeqCst), waited);
    }

    #[test]
    fn a_path_off_the_wsl_server_keeps_the_strict_rules() {
        assert!(!wsl_refused(r"C:\a\b.rs", &[]));
        assert!(!wsl_refused("/home/u/a", &[]));
        assert!(wsl_refused("/home/u/a\0b", &["Ubuntu"]));
        assert_eq!(wsl_refused("src/a.rs", &[]), refused("src/a.rs"));
    }

    #[test]
    fn allows_ordinary_paths() {
        for p in [
            r"C:\a\b.rs",
            "C:/a/b.rs",
            "/home/u/a",
            "src/a.rs",
            "a/b//c.rs",
            "~/x",
            "my.con.rs",
        ] {
            assert!(!refused(p), "{p:?} should be allowed");
        }
    }

    #[cfg(windows)]
    #[test]
    fn refuses_reserved_names_and_drive_relative_paths_on_windows() {
        for p in [
            r"C:\dir\NUL",
            "con.txt",
            "COM1",
            r"a\Com9.log\b",
            "src/lpt3",
            "PRN.",
            "aux .txt",
            "CONIN$",
            r"C:\x\conout$",
            "COM\u{b9}",
            "COM0",
            r"C:foo",
            "C:",
            r"C:\a\b.txt:stream",
            "nul:x",
        ] {
            assert!(refused(p), "{p:?} should be refused");
        }
        for p in ["console.rs", "COM10", "com.rs", "nulls", r"C:\a\b.rs"] {
            assert!(!refused(p), "{p:?} should be allowed");
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn reserved_names_are_ordinary_files_off_windows() {
        assert!(!refused("con.txt"));
        assert!(!refused("a:b"));
    }

    #[test]
    fn strips_the_verbatim_prefix_and_refuses_unc_results() {
        let p = |s: &str| strip_verbatim(std::path::Path::new(s));
        assert_eq!(p(r"\\?\C:\a\b").as_deref(), Some(r"C:\a\b"));
        assert_eq!(p(r"C:\a\b").as_deref(), Some(r"C:\a\b"));
        assert_eq!(p(r"\\?\UNC\srv\share\a"), None);
    }

    /// A link reader over a table: Some(target) for a listed link, None for anything else. It logs
    /// every path it is asked about.
    struct Links {
        table: Vec<(PathBuf, PathBuf)>,
        asked: std::cell::RefCell<Vec<PathBuf>>,
    }

    impl Links {
        fn new(table: &[(&PathBuf, &str)]) -> Self {
            Links {
                table: table.iter().map(|(l, t)| ((*l).clone(), PathBuf::from(t))).collect(),
                asked: Default::default(),
            }
        }

        fn refused(&self, path: &std::path::Path) -> bool {
            links_refused_with(path, &|p: &std::path::Path| {
                self.asked.borrow_mut().push(p.to_path_buf());
                Ok(self.table.iter().find(|(l, _)| l == p).map(|(_, t)| t.clone()).into())
            })
            .is_some()
        }
    }

    fn base() -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" })
    }

    #[test]
    fn a_link_to_a_unc_share_refuses_the_path_and_nothing_past_it_is_asked() {
        let link = base().join("proj").join("link");
        let links = Links::new(&[(&link, r"\\192.0.2.1\share")]);
        assert!(links.refused(&link.join("deep").join("x.txt")));
        let asked = links.asked.borrow();
        assert_eq!(asked.last(), Some(&link), "asked {asked:?}");
        assert!(
            !asked.iter().any(|p| p.starts_with(&link) && p != &link),
            "asked {asked:?}"
        );
    }

    /// A link inside a distro's share that leads out of it is refused as any link is: the guard that opens the distro's
    /// files (`refused_except_wsl_with`) is not the one a link's target goes through.
    #[cfg(windows)]
    #[test]
    fn a_link_inside_a_distro_that_leads_to_a_network_path_is_refused() {
        let link = PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\link");
        for target in [
            r"\\192.0.2.1\share",
            "//192.0.2.1/share",
            r"\\?\UNC\192.0.2.1\share",
            r"\\wsl.localhost.example.com\Ubuntu\home",
            r"\\wsl.localhost@SSL\Ubuntu\home",
        ] {
            let links = Links::new(&[(&link, target)]);
            assert!(links.refused(&link.join("x.txt")), "{target}");
            // The link is found on the way down from the distro's own root.
            assert_eq!(links.asked.borrow().last(), Some(&link), "{target}");
        }
        // A link to a folder of the same distro is no network path, and the rest is checked there.
        let inside = Links::new(&[(&link, r"C:\work")]);
        assert!(!inside.refused(&link.join("x.txt")));
    }

    #[test]
    fn a_link_whose_target_is_a_device_or_nt_path_is_refused() {
        let link = base().join("link");
        for target in [
            r"\\?\UNC\192.0.2.1\share",
            r"\??\UNC\192.0.2.1\share",
            "//192.0.2.1/share",
        ] {
            let links = Links::new(&[(&link, target)]);
            assert!(links.refused(&link), "{target}");
        }
    }

    #[test]
    fn a_link_to_a_local_folder_is_followed_and_the_rest_is_checked_there() {
        let (link, real) = (base().join("a").join("link"), base().join("b").join("real"));
        let links = Links::new(&[(&link, real.to_str().unwrap())]);
        assert!(!links.refused(&link.join("x.txt")));
        assert!(links.asked.borrow().contains(&real.join("x.txt")));
        // A relative target is read against the folder holding the link.
        let rel = Links::new(&[(&link, "sibling")]);
        assert!(!rel.refused(&link.join("x.txt")));
        assert!(
            rel.asked
                .borrow()
                .contains(&base().join("a").join("sibling").join("x.txt"))
        );
        // A link further along the way is found too.
        let (inner, bad) = (real.join("inner"), r"\\192.0.2.1\share");
        let chain = Links::new(&[(&link, real.to_str().unwrap()), (&inner, bad)]);
        assert!(chain.refused(&link.join("inner").join("x.txt")));
    }

    #[test]
    fn a_junction_style_nt_target_to_a_drive_is_not_a_network_path() {
        let link = base().join("link");
        for target in [r"\??\C:\work\x", r"\\?\C:\work\x"] {
            let links = Links::new(&[(&link, target)]);
            assert!(!links.refused(&link), "{target}");
        }
    }

    /// The link `base()/link` with each target in turn: whether the walk refuses the link itself.
    fn target_refused(target: &str) -> bool {
        let link = base().join("link");
        Links::new(&[(&link, target)]).refused(&link)
    }

    /// The targets of `docs/research/2026-12-09-link-target-allow-list-441.md`, cases 1 to 18: every one is an NT
    /// object path or a rooted or empty text, which `read_link` hands back as it was stored. Each is refused on its
    /// text, so no link to a host is ever made.
    #[cfg(windows)]
    #[test]
    fn a_link_target_in_windows_internal_device_form_is_refused() {
        for target in [
            r"\DosDevices\UNC\192.0.2.1\share",
            r"\DosDevices\Global\UNC\192.0.2.1\share",
            r"\GLOBAL??\UNC\192.0.2.1\share",
            r"\Global??\UNC\192.0.2.1\share",
            r"\Device\Mup\192.0.2.1\share",
            r"\device\mup\192.0.2.1\share",
            r"\Device\Mup\;LanmanRedirector\192.0.2.1\share",
            r"\Device\LanmanRedirector\192.0.2.1\share",
            r"\Device\WebDavRedirector\192.0.2.1\share",
            r"\GLOBALROOT\Device\Mup\192.0.2.1\share",
            r"\Sessions\0\DosDevices\00000000-00000000\UNC\192.0.2.1\share",
            r"\RPC Control\x",
            r"\Device\HarddiskVolume3\x",
            r"\x",
            "/Device/Mup/192.0.2.1/share",
            "/x",
            "",
            r"\DosDevices\C:\x",
        ] {
            assert!(target_refused(target), "{target:?}");
        }
    }

    /// Cases 19 to 29: the targets refused before this rule, which stay refused.
    #[test]
    fn a_link_target_refused_before_stays_refused() {
        for target in [
            r"\??\UNC\192.0.2.1\share",
            r"\\192.0.2.1\share",
            "//192.0.2.1/share",
            r"\\?\UNC\192.0.2.1\share",
            r"\\?\unc\192.0.2.1\share",
            r"\\.\UNC\192.0.2.1\share",
            r"\\?\GLOBALROOT\Device\Mup\192.0.2.1\share",
            r"\\.\GLOBALROOT\Device\Mup\192.0.2.1\share",
            r"\\?\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x",
            r"\\wsl.localhost\Ubuntu\x",
            "x\0y",
        ] {
            assert!(target_refused(target), "{target:?}");
        }
    }

    /// Cases 29 (the Windows name rules) and 30 to 35: a drive path, in any of the forms Windows stores it in, and a
    /// relative path keep today's result.
    #[cfg(windows)]
    #[test]
    fn a_drive_or_relative_link_target_is_still_allowed() {
        for target in [
            r"\??\C:\scratch\t",
            r"\\?\C:\scratch\t",
            r"C:\scratch\t",
            "C:/scratch/t",
            r"..\t",
            r".\t",
            "t",
            r"sub\t",
            "../t",
        ] {
            assert!(!target_refused(target), "{target:?}");
        }
        // A drive path Rust leaves verbatim because it is over 260 characters.
        let long = format!(r"\\?\C:\{}", ["long"; 80].join(r"\"));
        assert!(long.len() > 260);
        assert!(!target_refused(&long));
        for target in [r"C:x", r"C:\x:stream", r"C:\CON"] {
            assert!(target_refused(target), "{target:?}");
        }
        // Climbing to the drive root and down again stays on the drive.
        assert!(!target_refused(r"..\..\..\..\t"));
    }

    #[cfg(windows)]
    #[test]
    fn a_chain_of_allowed_links_is_followed_and_a_bad_link_on_it_refuses() {
        let (proj, b) = (base().join("proj"), base().join("b"));
        let a = proj.join("a");
        // Relative link, then a drive link, then a plain folder: three hops, all fine.
        let folder = base().join("folder");
        let ok = Links::new(&[(&a, r"..\b"), (&b, folder.to_str().unwrap())]);
        assert!(!ok.refused(&a.join("x")));
        assert!(ok.asked.borrow().contains(&folder.join("x")));
        // Case 36: the relative link leads to a link whose target is an NT network path.
        let bad = Links::new(&[(&a, r"..\b"), (&b, r"\Device\Mup\192.0.2.1\share")]);
        assert!(bad.refused(&a.join("x")));
        // Case 37: a drive link, and below it a link to a `\GLOBAL??` target.
        let (a, y) = (base().join("a"), base().join("x").join("y"));
        let deep = Links::new(&[(&a, r"C:\x"), (&y, r"\GLOBAL??\UNC\192.0.2.1\share")]);
        assert!(deep.refused(&a.join("y").join("z")));
    }

    /// The walk of `path` over a table of links, with `remote` standing in for "is this drive a network drive": a
    /// mapped drive can't be made in a test (#497). It logs the letters it was asked about.
    #[cfg(windows)]
    fn walk_with_remote(
        path: &std::path::Path,
        table: &[(&PathBuf, &str)],
        remote: &[char],
    ) -> (Option<LinkRefusal>, Vec<char>) {
        let links = Links::new(table);
        let asked = std::cell::RefCell::new(Vec::new());
        let is_remote = |letter: char| {
            asked.borrow_mut().push(letter);
            remote.contains(&letter)
        };
        let why = links_refused_on(
            path,
            &|p: &std::path::Path| Ok(links.table.iter().find(|(l, _)| l == p).map(|(_, t)| t.clone()).into()),
            &is_remote,
        );
        (why, asked.into_inner())
    }

    /// The owner's ruling of 2026-12-11 (#497): a link whose target is a drive-letter path on a mapped network drive is
    /// refused as `Network`, in each form Windows stores a drive target in, so a conversation kept there is never
    /// resumed or archived (the ruling of 2026-12-09).
    #[cfg(windows)]
    #[test]
    fn a_link_to_a_folder_on_a_remote_drive_is_refused_as_network() {
        let link = base().join("Users").join("me").join(".claude");
        for target in [
            r"H:\claude",
            "H:/claude",
            r"h:\claude",
            r"\??\H:\claude",
            r"\\?\H:\claude",
            r"H:\",
        ] {
            let (why, _) = walk_with_remote(&link.join("projects").join("a.jsonl"), &[(&link, target)], &['H']);
            assert_eq!(why, Some(LinkRefusal::Network), "{target:?}");
        }
    }

    /// The walk asks about the drive of a target and no other: not the drive the link sits on, not a relative target,
    /// and nothing is asked past a refused target.
    #[cfg(windows)]
    #[test]
    fn only_a_drive_letter_target_asks_whether_its_drive_is_remote() {
        let link = base().join("link");
        let (why, asked) = walk_with_remote(&link, &[(&link, r"h:\x")], &['H']);
        assert_eq!(why, Some(LinkRefusal::Network));
        assert_eq!(asked, ['H'], "the drive letter is asked upper-case, once");
        for target in ["sibling", r"..\sibling", r"sub\t"] {
            let (why, asked) = walk_with_remote(&link, &[(&link, target)], &['C', 'H']);
            assert_eq!(why, None, "{target:?}");
            assert!(asked.is_empty(), "{target:?} asked {asked:?}");
        }
        // The path itself is no link, so the drive it sits on is never asked either.
        let (why, asked) = walk_with_remote(&base().join("a").join("b"), &[], &['C']);
        assert_eq!((why, asked), (None, Vec::new()));
    }

    /// A link to a folder on a local drive is followed, and the rest of the path is checked there.
    #[cfg(windows)]
    #[test]
    fn a_link_to_a_folder_on_a_local_drive_is_still_followed() {
        let link = base().join("a").join("link");
        let real = PathBuf::from(r"D:\work\real");
        let (why, asked) = walk_with_remote(&link.join("x.txt"), &[(&link, r"D:\work\real")], &['H']);
        assert_eq!(why, None);
        assert_eq!(asked, ['D']);
        // Followed: a link further along on that drive is found.
        let inner = real.join("inner");
        let (why, _) = walk_with_remote(
            &link.join("inner").join("x.txt"),
            &[(&link, r"D:\work\real"), (&inner, r"\\192.0.2.1\share")],
            &['H'],
        );
        assert_eq!(why, Some(LinkRefusal::Network));
    }

    /// The same holds for a link met later in the walk and for a chain of links, however the first hops lead there.
    #[cfg(windows)]
    #[test]
    fn a_remote_drive_target_further_along_or_down_a_chain_is_refused_as_network() {
        // Met later: the first link is to a local folder, and a link inside it leads to the remote drive.
        let (a, inner) = (base().join("a"), PathBuf::from(r"D:\real\inner"));
        let table = [(&a, r"D:\real"), (&inner, r"H:\claude")];
        let (why, asked) = walk_with_remote(&a.join("inner").join("x"), &table, &['H']);
        assert_eq!(why, Some(LinkRefusal::Network));
        assert_eq!(asked, ['D', 'H']);
        // A chain: a relative link, then a drive link to a local folder, then one to the remote drive.
        let (proj_a, b) = (base().join("proj").join("a"), base().join("b"));
        let d = PathBuf::from(r"D:\d");
        let table = [(&proj_a, r"..\b"), (&b, r"D:\d"), (&d, r"H:\claude")];
        let (why, _) = walk_with_remote(&proj_a.join("x"), &table, &['H']);
        assert_eq!(why, Some(LinkRefusal::Network));
        // The same chain, with nothing remote, is followed to its end.
        let (why, _) = walk_with_remote(&proj_a.join("x"), &table, &[]);
        assert_eq!(why, None);
    }

    /// The reason a link is refused, for the caller that tells the user why. A target read as a network path is
    /// `Network`; anything else is `Other`.
    fn reason_of(target: &str) -> Option<LinkRefusal> {
        let link = base().join("link");
        links_refused_with(&link, &|p: &std::path::Path| {
            Ok((p == link).then(|| PathBuf::from(target)).into())
        })
    }

    #[test]
    fn a_link_to_a_network_path_is_refused_as_network() {
        for target in [
            r"\\192.0.2.1\share",
            "//192.0.2.1/share",
            r"\\?\UNC\192.0.2.1\share",
            r"\\?\unc\192.0.2.1\share",
            r"\\.\UNC\192.0.2.1\share",
            r"\\?\GLOBALROOT\Device\Mup\192.0.2.1\share",
            r"\\.\GLOBALROOT\Device\Mup\192.0.2.1\share",
            r"\??\UNC\192.0.2.1\share",
            r"\\wsl.localhost\Ubuntu\x",
            // A UNC path is no NT path, so a `/` inside it changes nothing.
            r"\\192.0.2.1\share/x",
            "//192.0.2.1/share/x",
            r"//192.0.2.1\share",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Network), "{target:?}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_link_in_an_nt_network_form_is_refused_as_network() {
        for target in [
            r"\DosDevices\UNC\192.0.2.1\share",
            r"\DosDevices\Global\UNC\192.0.2.1\share",
            r"\GLOBAL??\UNC\192.0.2.1\share",
            r"\Global??\UNC\192.0.2.1\share",
            r"\Device\Mup\192.0.2.1\share",
            r"\device\mup\192.0.2.1\share",
            r"\Device\Mup\;LanmanRedirector\192.0.2.1\share",
            r"\Device\LanmanRedirector\192.0.2.1\share",
            r"\Device\WebDavRedirector\192.0.2.1\share",
            r"\GLOBALROOT\Device\Mup\192.0.2.1\share",
            r"\Sessions\0\DosDevices\00000000-00000000\UNC\192.0.2.1\share",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Network), "{target:?}");
        }
    }

    /// An NT path has no `/` separator, so a target that starts with one `/` can't be an absolute NT path, and as a
    /// root-relative link it is a folder on the drive; a `\` or `\\?\` path with a `/` inside it is no NT path either
    /// (the owner's ruling of 2026-12-10). Each is refused as `Other`, never as a network path (#441).
    #[cfg(windows)]
    #[test]
    fn a_slash_written_nt_target_is_refused_as_other() {
        for target in [
            "/Device/Mup/192.0.2.1/share",
            "/GLOBAL??/UNC/192.0.2.1/share",
            "/DosDevices/UNC/192.0.2.1/share",
            "/GLOBALROOT/Device/Mup/192.0.2.1/share",
            r"\Device/Mup/192.0.2.1/share",
            r"\Device\Mup/192.0.2.1\share",
            r"\DosDevices\UNC/192.0.2.1\share",
            r"\GLOBAL??/UNC\192.0.2.1\share",
            r"\GLOBALROOT\Device/Mup\192.0.2.1\share",
            r"\\?\UNC/192.0.2.1/share",
            r"\\?\UNC\192.0.2.1/share",
            r"\\?\GLOBALROOT\Device\Mup/192.0.2.1\share",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Other), "{target:?}");
        }
    }

    #[test]
    fn any_other_refused_link_is_refused_as_other() {
        // A volume GUID is local, and a device path that is no share is no network path.
        for target in [
            r"\\?\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x",
            r"\??\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x",
            r"\\.\pipe\x",
            "x\0y",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Other), "{target:?}");
        }
        assert_eq!(reason_of("sibling"), None);
    }

    #[cfg(windows)]
    #[test]
    fn a_rooted_empty_or_unreadable_windows_target_is_refused_as_other() {
        for target in [
            "",
            r"\x",
            "/x",
            r"\foo\mup",
            r"\RPC Control\x",
            r"\Device\HarddiskVolume3\x",
            r"\DosDevices\C:\x",
            r"C:x",
            r"C:\CON",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Other), "{target:?}");
        }
    }

    /// A network name only counts right after the NT root names, never further down the path: a folder or file called
    /// `mup` or `UNC` below a local device is no share, so the user isn't told it leads to the network (#441).
    #[cfg(windows)]
    #[test]
    fn a_network_name_deeper_in_a_local_nt_path_is_refused_as_other() {
        for target in [
            r"\DosDevices\C:\unc\x",
            r"\Device\HarddiskVolume3\mup\x",
            r"\Device\HarddiskVolume3\UNC",
            r"\GLOBALROOT\Device\HarddiskVolume3\LanmanRedirector",
            r"\Sessions\0\DosDevices\00000000-00000000\C:\unc\x",
            r"\Sessions\0\Windows\mup",
            "/Device/HarddiskVolume3/mup/x",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Other), "{target:?}");
        }
    }

    /// A rooted local folder whose first part is a network name is a folder on the drive, as Windows reads it, so the
    /// user isn't told it leads to the network (#441). Windows refuses it all the same.
    #[cfg(windows)]
    #[test]
    fn a_rooted_local_folder_with_a_network_name_is_refused_as_other() {
        for target in [
            r"\unc\x",
            r"\UNC\x",
            r"\mup\x",
            r"\LanmanRedirector\x",
            r"\;x\y",
            "/unc/x",
            "/mup",
        ] {
            assert_eq!(reason_of(target), Some(LinkRefusal::Other), "{target:?}");
        }
    }

    #[test]
    fn a_loop_too_many_links_an_unreadable_link_and_a_target_that_is_not_text_are_refused_as_other() {
        let (a, b) = (base().join("a"), base().join("b"));
        let looped = [(a.clone(), b.clone()), (b.clone(), a.clone())];
        let read = |p: &std::path::Path| Ok(looped.iter().find(|(l, _)| l == p).map(|(_, t)| t.clone()).into());
        assert_eq!(links_refused_with(&a, &read), Some(LinkRefusal::Other));
        let denied = |_: &std::path::Path| Err(unread(std::io::ErrorKind::PermissionDenied.into(), true));
        assert_eq!(links_refused_with(&a, &denied), Some(LinkRefusal::Other));
        #[cfg(windows)]
        let not_text = {
            use std::os::windows::ffi::OsStringExt;
            PathBuf::from(std::ffi::OsString::from_wide(&[0x61, 0xD800, 0x62]))
        };
        #[cfg(unix)]
        let not_text = {
            use std::os::unix::ffi::OsStrExt;
            PathBuf::from(std::ffi::OsStr::from_bytes(&[0x61, 0xFF, 0x62]))
        };
        let link = base().join("link");
        let read = |p: &std::path::Path| Ok((p == link).then(|| not_text.clone()).into());
        assert_eq!(links_refused_with(&link, &read), Some(LinkRefusal::Other));
    }

    /// Cases 38 to 40: off Windows a `/x` target is an ordinary absolute path and a `\` is a filename character.
    #[cfg(not(windows))]
    #[test]
    fn off_windows_a_rooted_target_is_ordinary_and_a_double_slash_is_not() {
        assert!(!target_refused("/home/u/x"));
        assert!(!target_refused(r"\Device\Mup\h\s"));
        assert!(target_refused("//h/s"));
    }

    #[test]
    fn link_loops_and_long_chains_are_refused() {
        let (a, b) = (base().join("a"), base().join("b"));
        let looped = Links::new(&[(&a, b.to_str().unwrap()), (&b, a.to_str().unwrap())]);
        assert!(looped.refused(&a.join("x")));
        let itself = Links::new(&[(&a, a.to_str().unwrap())]);
        assert!(itself.refused(&a));
        // 41 links in a row is one too many; 40 is fine.
        let names: Vec<PathBuf> = (0..=41).map(|i| base().join(format!("l{i}"))).collect();
        let table: Vec<(&PathBuf, &str)> = (0..41).map(|i| (&names[i], names[i + 1].to_str().unwrap())).collect();
        assert!(Links::new(&table).refused(&names[0]));
        assert!(!Links::new(&table[1..]).refused(&names[1]));
    }

    #[test]
    fn a_reader_error_other_than_missing_refuses_and_missing_is_fine() {
        let p = base().join("a").join("b");
        let missing = |_: &std::path::Path| Err(unread(std::io::ErrorKind::NotFound.into(), false));
        assert_eq!(links_refused_with(&p, &missing), None);
        let denied = |_: &std::path::Path| Err(unread(std::io::ErrorKind::PermissionDenied.into(), false));
        assert!(links_refused_with(&p, &denied).is_some());
    }

    /// Windows sometimes answers a read on `\\wsl.localhost` with OS error 64 (ERROR_NETNAME_DELETED) once and then
    /// reads fine, so the walk asks again, once. The error is injected, never a real share (#490).
    #[test]
    fn a_read_that_fails_once_is_asked_again_and_the_walk_goes_on() {
        let p = base().join("a").join("b");
        let calls = std::cell::Cell::new(0);
        let dropped_once = |_: &std::path::Path| {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Err(unread(std::io::Error::from_raw_os_error(64), false))
            } else {
                Ok(Entry::Plain)
            }
        };
        assert_eq!(links_refused_with(&p, &dropped_once), None);
        // `a` twice, then `b`.
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn a_read_that_fails_twice_on_an_entry_not_known_to_be_a_link_is_an_unreadable_folder() {
        let p = base().join("a").join("b");
        let calls = std::cell::Cell::new(0);
        let dropped = |_: &std::path::Path| {
            calls.set(calls.get() + 1);
            Err(unread(std::io::Error::from_raw_os_error(64), false))
        };
        assert_eq!(links_refused_with(&p, &dropped), Some(LinkRefusal::UnreadableFolder));
        // One read and its one retry; nothing past the folder is asked.
        assert_eq!(calls.get(), 2);
    }

    /// A link whose target can't be read is as it was: `Other`, not an unreadable folder (#490).
    #[test]
    fn a_link_whose_target_cant_be_read_is_still_refused_as_other() {
        let p = base().join("a").join("link");
        let unreadable = |_: &std::path::Path| Err(unread(std::io::Error::from_raw_os_error(64), true));
        assert_eq!(links_refused_with(&p, &unreadable), Some(LinkRefusal::Other));
    }

    /// The PC can't make a Linux link without a distro, so the tag is injected (#490).
    #[test]
    fn a_link_tagged_as_a_linux_symlink_is_a_linux_link_and_its_target_is_never_read() {
        let never = || -> std::io::Result<PathBuf> { panic!("a Linux link's target is not asked for") };
        let entry = entry_of(true, || Some(IO_REPARSE_TAG_LX_SYMLINK), never);
        assert!(matches!(entry, Ok(Entry::LinuxLink)), "{entry:?}");
        assert_eq!(IO_REPARSE_TAG_LX_SYMLINK, 0xA000_001D);
    }

    #[test]
    fn a_link_with_any_other_tag_is_read_and_a_plain_entry_is_never_asked_about() {
        for tag in [None, Some(0xA000_000C), Some(0xA000_0003)] {
            let entry = entry_of(true, || tag, || Ok(PathBuf::from("t")));
            assert!(matches!(&entry, Ok(Entry::Link(t)) if t == "t"), "{tag:?}: {entry:?}");
        }
        let entry = entry_of(
            false,
            || panic!("a plain entry has no tag asked"),
            || panic!("a plain entry has no target asked"),
        );
        assert!(matches!(entry, Ok(Entry::Plain)), "{entry:?}");
        // A link whose target can't be read fails as a link that was known to be one.
        let entry = entry_of(true, || None, || Err(std::io::Error::from_raw_os_error(1)));
        assert!(matches!(entry, Err(Unread { link: true, .. })), "{entry:?}");
    }

    /// The tag reader against a temp folder only: a plain file has no reparse tag, and a missing path has none to read.
    #[test]
    fn the_tag_of_a_plain_file_is_none_or_zero_and_a_missing_path_has_none() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(matches!(reparse_tag(&file), None | Some(0)));
        assert_eq!(reparse_tag(&tmp.path().join("missing")), None);
    }

    /// A junction at `link` to `target`, made with `mklink /J` so its tag is always the mount point's.
    #[cfg(windows)]
    fn junction(target: &std::path::Path, link: &std::path::Path) {
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .is_ok_and(|o| o.status.success());
        assert!(made, "mklink /J {link:?}");
    }

    /// The reader reads a real tag: a junction in a temp folder is `IO_REPARSE_TAG_MOUNT_POINT` (#490).
    #[cfg(windows)]
    #[test]
    fn the_tag_of_a_junction_is_the_mount_point_tag() {
        let tmp = tempfile::tempdir().unwrap();
        let (target, link) = (tmp.path().join("target"), tmp.path().join("link"));
        std::fs::create_dir(&target).unwrap();
        junction(&target, &link);
        assert_eq!(reparse_tag(&link), Some(0xA000_0003));
    }

    /// A path past the old 260-character limit reads its tag too: the reader opens it through std, which prefixes it.
    #[cfg(windows)]
    #[test]
    fn the_tag_of_a_junction_at_a_long_path_is_read() {
        let tmp = tempfile::tempdir().unwrap();
        let (target, short) = (tmp.path().join("target"), tmp.path().join("short"));
        std::fs::create_dir(&target).unwrap();
        junction(&target, &short);
        let mut deep = tmp.path().to_path_buf();
        for _ in 0..6 {
            deep.push("d".repeat(50));
        }
        std::fs::create_dir_all(&deep).unwrap();
        // `cmd` can't make a link at a path this long, so the junction is made short and moved.
        let link = deep.join("link");
        std::fs::rename(&short, &link).unwrap();
        assert!(link.as_os_str().len() > 300, "{}", link.as_os_str().len());
        assert_eq!(reparse_tag(&link), Some(0xA000_0003));
    }

    /// Windows drops a trailing dot from a component, and a trailing space from the link's own name, so the text the
    /// walk kept isn't the name Windows checked: no Linux path is named for it (#490).
    #[test]
    fn a_linux_link_whose_path_has_a_name_windows_would_normalise_is_not_named() {
        for path in [
            r"\\wsl.localhost\Ubuntu\home\me\.claude.\projects\x.jsonl",
            r"\\wsl.localhost\Ubuntu\home\me.\link",
            r"\\wsl.localhost\Ubuntu\home\link.",
            r"\\wsl.localhost\Ubuntu\home\link ",
            r"\\wsl.localhost\Ubuntu.\home\link",
            r"\\wsl$\Ubuntu \home\link",
        ] {
            assert_eq!(linux_link_in_distro(std::path::Path::new(path)), None, "{path}");
        }
    }

    /// A `:` in a name after the server (a stream suffix such as `::$DATA`) may be read by the share as another name
    /// than the text kept here, so no Linux path is named for it either (#490).
    #[test]
    fn a_linux_link_whose_path_has_a_colon_is_not_named() {
        for path in [
            r"\\wsl.localhost\Ubuntu\home\link::$DATA",
            r"\\wsl.localhost\Ubuntu\home\me:x\link",
            r"\\wsl.localhost\Ubuntu:x\home\link",
            r"\\wsl$\Ubuntu\C:\link",
        ] {
            assert_eq!(linux_link_in_distro(std::path::Path::new(path)), None, "{path}");
        }
    }

    /// A link found by the first read whose retry fails before it knows that: the entry was still known to be a link.
    #[test]
    fn a_retry_that_fails_earlier_than_the_first_read_still_knows_the_entry_is_a_link() {
        let p = base().join("a").join("link");
        let calls = std::cell::Cell::new(0);
        let read = |_: &std::path::Path| {
            calls.set(calls.get() + 1);
            Err(unread(
                std::io::Error::from_raw_os_error(if calls.get() == 1 { 1 } else { 64 }),
                calls.get() == 1,
            ))
        };
        assert_eq!(links_refused_with(&p, &read), Some(LinkRefusal::Other));
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_linux_link_in_a_distros_share_names_the_distro_and_its_linux_path() {
        for (path, distro, linux) in [
            (r"\\wsl.localhost\Ubuntu\home\me\.claude", "Ubuntu", "/home/me/.claude"),
            (r"\\wsl$\Debian\a", "Debian", "/a"),
            ("//wsl.localhost/Ubuntu/home//me/link", "Ubuntu", "/home/me/link"),
            (r"\\WSL.LOCALHOST\Ubuntu-22.04\x\y", "Ubuntu-22.04", "/x/y"),
        ] {
            assert_eq!(
                linux_link_in_distro(std::path::Path::new(path)),
                Some(LinkRefusal::LinuxLink {
                    distro: distro.into(),
                    path: linux.into()
                }),
                "{path}"
            );
        }
    }

    /// A Linux link outside a distro's share isn't one anyone can ask a distro about: it stays a refusal (#490).
    #[test]
    fn a_linux_link_outside_a_distros_share_is_not_named() {
        for path in [
            r"C:\x\link",
            "/home/me/link",
            r"\\192.0.2.1\share\link",
            r"\\wsl.localhost.example.com\Ubuntu\home\link",
            r"\\wsl.localhost\Ubuntu\home\..\link",
            r"\\?\UNC\wsl.localhost\Ubuntu\home\link",
            r"\\wsl.localhost",
        ] {
            assert_eq!(linux_link_in_distro(std::path::Path::new(path)), None, "{path}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_walk_stops_at_a_linux_link_in_a_distro_and_reports_it() {
        let link = PathBuf::from(r"\\wsl.localhost\Ubuntu\home\me\.claude");
        let asked = std::cell::RefCell::new(Vec::new());
        let read = |p: &std::path::Path| {
            asked.borrow_mut().push(p.to_path_buf());
            Ok(if p == link { Entry::LinuxLink } else { Entry::Plain })
        };
        assert_eq!(
            links_refused_with(&link.join("projects").join("a.jsonl"), &read),
            Some(LinkRefusal::LinuxLink {
                distro: "Ubuntu".into(),
                path: "/home/me/.claude".into()
            })
        );
        assert_eq!(asked.borrow().last(), Some(&link), "nothing past the link is asked");
    }

    /// The same entry outside a distro's share is refused as `Other` (#490).
    #[test]
    fn the_walk_refuses_a_linux_link_outside_a_distro_as_other() {
        let link = base().join("proj").join("link");
        let read = |p: &std::path::Path| Ok(if p == link { Entry::LinuxLink } else { Entry::Plain });
        assert_eq!(links_refused_with(&link, &read), Some(LinkRefusal::Other));
    }

    /// A failed read, for a test's `read`: `link` says whether the entry was already known to be a link.
    fn unread(error: std::io::Error, link: bool) -> Unread {
        Unread { error, link }
    }

    #[test]
    fn content_types_come_from_the_extension() {
        let ct = |s: &str| content_type(std::path::Path::new(s));
        assert_eq!(ct("a.PNG"), "image/png");
        assert_eq!(ct("a.svg"), "image/svg+xml");
        assert_eq!(ct("a.PDF"), "application/pdf");
        assert_eq!(ct("a.rs"), "text/plain; charset=utf-8");
        // Never text/html: the frontend renders HTML itself.
        assert_eq!(ct("index.html"), "text/plain; charset=utf-8");
        assert_eq!(ct("a.exe"), "application/octet-stream");
        assert_eq!(ct("noext"), "application/octet-stream");
    }

    #[test]
    fn relative_paths_use_forward_slashes() {
        let root = std::path::Path::new("root");
        assert_eq!(relative(root, &root.join("a").join("b.rs")).as_deref(), Some("a/b.rs"));
        assert_eq!(relative(root, std::path::Path::new("other/x")), None);
    }
}
