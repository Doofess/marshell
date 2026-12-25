//! Paths and distros for agents running inside WSL. CLI-neutral: nothing here knows which agent runs.
//! It works on strings, so it behaves the same on every host.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::outside::ConversationKey;
use crate::profiles::detect::{parse_wsl_list, run_wsl};

/// How long `wsl.exe --list` may take.
const LIST_TIMEOUT: Duration = Duration::from_secs(8);

/// The distro a `wsl.exe` argv names: the value after `-d`, `--distribution` or `--distribution=`.
/// `wsl.exe` reads its options up to `--exec`, `-e`, `--` or the first word that is none and no option's value (`WslMain` in
/// its `WslClient.cpp`): the rest is the Linux command, whose own `-d` doesn't count (#551). Which words of another program
/// (a distro's own launcher) take a value isn't known, so there a `-d` counts after any word.
pub fn distro_of_argv(argv: &[String]) -> Option<String> {
    // Another program's words may stand before it (`cmd.exe /c wsl.exe -d Ubuntu`).
    let wsl = argv.iter().position(|word| is_wsl_exe(word));
    let mut args = argv.iter().skip(wsl.unwrap_or(0) + 1).map(String::as_str).peekable();
    // The home folder, as `--cd ~`. Anywhere later `~` is the Linux command.
    args.next_if_eq(&"~");
    while let Some(arg) = args.next() {
        let value = match arg {
            "--exec" | "-e" | "--" => return None,
            "-d" | "--distribution" => args.next(),
            "-u" | "--user" | "--cd" | "--shell-type" => {
                args.next();
                None
            }
            option if option.starts_with('-') => option.strip_prefix("--distribution="),
            _ if wsl.is_some() => return None,
            _ => None,
        };
        if let Some(value) = value {
            return Some(value.to_string()).filter(|v| !v.is_empty());
        }
    }
    None
}

/// Whether `word`, a command's program, is `wsl` or `wsl.exe`, in any folder. Not by `program_name`, which drops any
/// ending: a person's own `wsl.cmd` or `wsl.bat` may start any distro.
fn is_wsl_exe(word: &str) -> bool {
    let file = word.rsplit(['/', '\\']).next().unwrap_or_default();
    file.eq_ignore_ascii_case("wsl") || file.eq_ignore_ascii_case("wsl.exe")
}

/// Whether this argv is one of `wsl.exe` that starts the default distro. `distro_of_argv` also finds no name in one that
/// starts another (a distro's id first, `--distribution-id <guid>`, `--system`) or that isn't `wsl.exe` (a distro's own
/// launcher), so only the options known to leave the distro alone pass, each with its value: a newer one could pick a
/// distro too. It judges the word by its name alone; which file a tab runs for it is `server::outside`'s to check.
pub fn starts_default_distro(argv: &[String]) -> bool {
    let mut words = argv.iter().map(String::as_str);
    if !words.next().is_some_and(is_wsl_exe) {
        return false;
    }
    // WSL starts the distro whose id is its first argument; anywhere later an id is the Linux command.
    if argv.get(1).is_some_and(|first| may_be_distro_id(first)) {
        return false;
    }
    while let Some(word) = words.next() {
        match word {
            // What follows is the Linux command.
            "--" | "-e" | "--exec" => return true,
            "-u" | "--user" | "--cd" | "--shell-type" => {
                if words.next().is_none() {
                    return false;
                }
            }
            // The home folder, as `--cd ~`.
            "~" => {}
            option if option.starts_with('-') => return false,
            // The Linux command itself.
            _ => return true,
        }
    }
    true
}

/// Whether WSL may read this word as a distro's id: 38 characters in braces, or 36 without. Looser than an id's own form
/// on purpose: WSL scans the word for the id's parts (`ToGuid` in its `stringshared.h`), so it takes short parts and
/// ignores what follows them, but it always needs four `-`. The scan doesn't stop at the word's end, and skips whitespace
/// before each part, so a word padded with a no-break space, say, takes parts and `-`s from the next one (#546). A space or
/// a tab doesn't count: a word that holds one is in quotes on the command line, and no id begins with a quote.
fn may_be_distro_id(word: &str) -> bool {
    // What the scan skips is what Windows' `iswspace` calls whitespace: what Rust does, and U+180E (#551).
    let skipped = |c: char| c.is_whitespace() || c == '\u{180e}';
    let padded = || word.contains(|c: char| skipped(c) && c != ' ' && c != '\t');
    match word.encode_utf16().count() {
        38 => word.starts_with('{') && word.ends_with('}'),
        36 => word.matches('-').count() >= 4 || padded(),
        _ => false,
    }
}

/// The default distro, asked of the default distro itself (`$WSL_DISTRO_NAME`), so it works on any Windows language.
/// Only a running tab's bare `wsl.exe` asks, so that distro is already running. Remembered once found; a lookup that
/// fails is tried again next time. None off Windows or when WSL won't say.
pub fn default_distro() -> Option<String> {
    cached_default(&DEFAULT, ask_default)
}

/// The distro a bare `wsl.exe` starts at this moment, as WSL keeps it in the registry
/// (docs/research/2026-12-09-wsl-foreground-program.md). Unlike `default_distro`, it starts nothing and is never
/// remembered, so a default the person changed since is seen. None when there is none, and off Windows.
pub fn default_distro_now() -> Option<String> {
    default_in(current_user_text)
}

/// `default_distro_now`, `read` giving a registry text by its key and name.
fn default_in(read: impl Fn(&str, &str) -> Option<String>) -> Option<String> {
    const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
    let id = read(LXSS, "DefaultDistribution")?;
    read(&format!(r"{LXSS}\{id}"), "DistributionName")
}

/// A text value under `HKEY_CURRENT_USER`. None when it is missing, empty, of another type or too long.
#[cfg(windows)]
fn current_user_text(key: &str, name: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW};

    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (key, name) = (wide(key), wide(name));
    // A distro's name has 256 characters at most (`history::follow`).
    let mut buf = [0u16; 512];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: `key` and `name` are NUL-terminated and outlive the call; `buf` is valid for `size` bytes, and `size` is a
    // valid in/out length. The type pointer may be null.
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 {
        return None;
    }
    // `size` counts bytes and includes the terminating NUL.
    let units = (size as usize / 2).min(buf.len());
    let text = String::from_utf16(&buf[..units]).ok()?;
    let text = text.trim_end_matches('\0');
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(not(windows))]
fn current_user_text(_key: &str, _name: &str) -> Option<String> {
    None
}

/// The distro each process of a WSL tab started in, for as long as Marshell runs (#547), by the tab's id and the process's
/// generation (`Registry::generation`). It can't go stale: a running process never moves to another distro, and a Resume or
/// a Restart starts one with a generation of its own, so a late call of the one it replaced still finds that one's distro.
///
/// And the conversations whose directory was recorded under a distro that is only a guess. A guess goes with the
/// conversation, as its directory does, whichever tab holds it later. Nothing takes one back while Marshell runs: a later
/// report can keep the directory recorded before it (`History::note_event_as`), and doesn't say whether it did.
#[derive(Default)]
pub(crate) struct TabDistros {
    /// Each tab's processes by their generation: the distro each started in, None where it can't be told.
    started: HashMap<String, BTreeMap<u64, Option<String>>>,
    /// The starts that aren't over (`starting`).
    starts: Vec<TabStart>,
    /// Each conversation's guessed distros, as its directory was recorded under them.
    guesses: HashMap<ConversationKey, HashSet<String>>,
}

/// The start of the process `generation` of `tab`, with the `distro` read before it. The conversations it `reported` are
/// recorded under that one, a guess until the start is over.
struct TabStart {
    tab: String,
    generation: u64,
    distro: String,
    reported: HashSet<ConversationKey>,
}

/// What `TabDistros` knows of the distro a call's process runs in.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RanIn {
    Distro(String),
    /// Marshell started the process and can't tell its distro. No later edit of the profile tells it either.
    Unknown,
    /// The call names no process of a WSL tab that Marshell started.
    NoProcess,
}

impl TabDistros {
    /// The process `generation` of `tab` is about to start in `distro` (None: it can't be told).
    pub(crate) fn starting(&mut self, tab: &str, generation: u64, distro: Option<String>) {
        let processes = self.started.entry(tab.to_string()).or_default();
        processes.insert(generation, distro.clone());
        self.starts.extend(distro.map(|distro| TabStart {
            tab: tab.to_string(),
            generation,
            distro,
            reported: HashSet::new(),
        }));
    }

    /// The process started, and `now` is the distro a start would take after it. One that differs from the distro read
    /// before it leaves no way to tell which the process took, and what it reported meanwhile is a guess.
    pub(crate) fn started(&mut self, tab: &str, generation: u64, now: Option<String>) {
        let processes = self.started.entry(tab.to_string()).or_default();
        let before = processes.get(&generation).cloned().flatten();
        let known = before.is_some() && before == now;
        if !known {
            processes.insert(generation, None);
        }
        self.start_over(tab, generation, known);
    }

    /// The start failed, so the tab's last process is the one before it. What was reported meanwhile came from no process of
    /// this start, so it is a guess.
    pub(crate) fn not_started(&mut self, tab: &str, generation: u64) {
        if let Some(processes) = self.started.get_mut(tab) {
            processes.remove(&generation);
        }
        self.start_over(tab, generation, false);
    }

    /// The start of the process `generation` of `tab` is over. Unless its distro is `known`, what it reported is a guess.
    fn start_over(&mut self, tab: &str, generation: u64, known: bool) {
        let is_it = |start: &TabStart| start.tab == tab && start.generation == generation;
        let Some(at) = self.starts.iter().position(is_it) else {
            return;
        };
        let start = self.starts.swap_remove(at);
        for conversation in start.reported.iter().filter(|_| !known) {
            self.guess(conversation, &start.distro);
        }
    }

    /// The process `generation` of `tab`, or its last for None, reports `conversation`: what is known of the distro it runs
    /// in. A report that comes before its start is over is kept for `started` to judge.
    pub(crate) fn reported(
        &mut self,
        tab: &str,
        generation: Option<u64>,
        conversation: Option<&ConversationKey>,
    ) -> RanIn {
        let processes = self.started.get(tab);
        let process = processes.and_then(|processes| match generation {
            Some(generation) => processes.get_key_value(&generation),
            None => processes.last_key_value(),
        });
        let Some((&generation, distro)) = process else {
            return RanIn::NoProcess;
        };
        let is_it = |start: &&mut TabStart| start.tab == tab && start.generation == generation;
        if let Some(start) = self.starts.iter_mut().find(is_it) {
            start.reported.extend(conversation.cloned());
        }
        distro.clone().map_or(RanIn::Unknown, RanIn::Distro)
    }

    /// What is known of the distro the process `generation` of `tab` runs in.
    pub(crate) fn ran_in(&self, tab: &str, generation: u64) -> RanIn {
        match self.started.get(tab).and_then(|processes| processes.get(&generation)) {
            Some(distro) => distro.clone().map_or(RanIn::Unknown, RanIn::Distro),
            None => RanIn::NoProcess,
        }
    }

    /// Whether Marshell started the last process of `tab` and can't tell its distro.
    pub(crate) fn last_is_unknown(&self, tab: &str) -> bool {
        let last = self.started.get(tab).and_then(BTreeMap::last_key_value);
        last.is_some_and(|(_, distro)| distro.is_none())
    }

    /// Whether every process of `tab` that Marshell started ran in `distro`.
    pub(crate) fn all_ran_in(&self, tab: &str, distro: &str) -> bool {
        let mut processes = self.started.get(tab).into_iter().flat_map(BTreeMap::values);
        processes.all(|ran_in| ran_in.as_ref().is_some_and(|name| name.eq_ignore_ascii_case(distro)))
    }

    /// The directory of `conversation` is recorded under `distro`, which is only a guess.
    pub(crate) fn guess(&mut self, conversation: &ConversationKey, distro: &str) {
        let distros = self.guesses.entry(conversation.clone()).or_default();
        distros.insert(distro.to_string());
    }

    /// Whether any conversation's directory is recorded under `distro` by a guess, for a `tab` that Marshell started a WSL
    /// process in; false for any other tab.
    pub(crate) fn any_guess(&self, tab: &str, distro: &str) -> bool {
        let starting = self.starts.iter().filter(|start| !start.reported.is_empty());
        let mut guesses = (self.guesses.values().flatten()).chain(starting.map(|start| &start.distro));
        self.started.contains_key(tab) && guesses.any(|guess| guess.eq_ignore_ascii_case(distro))
    }

    /// A distro that a report of `conversation` was recorded under by a guess: the first by name of several.
    pub(crate) fn guess_of(&self, conversation: &ConversationKey) -> Option<String> {
        let starting = (self.starts.iter()).filter(|start| start.reported.contains(conversation));
        let guesses = self.guesses.get(conversation).into_iter().flatten();
        guesses.chain(starting.map(|start| &start.distro)).min().cloned()
    }

    /// Whether the directory of `conversation`, on the share of `distro`, may be recorded there by a guess.
    pub(crate) fn guessed(&self, conversation: &ConversationKey, distro: &str) -> bool {
        let is_it = |guess: &String| guess.eq_ignore_ascii_case(distro);
        self.guesses.get(conversation).is_some_and(|g| g.iter().any(is_it))
            || (self.starts.iter()).any(|start| is_it(&start.distro) && start.reported.contains(conversation))
    }
}

/// The default distro `default_distro` remembers, once found.
static DEFAULT: Mutex<Option<String>> = Mutex::new(None);

/// Asks the default distro its name (up to `LIST_TIMEOUT`).
fn ask_default() -> Option<String> {
    let out = run_wsl(&["--exec", "sh", "-c", r#"printf %s "$WSL_DISTRO_NAME""#], LIST_TIMEOUT);
    let name = String::from_utf8_lossy(&out);
    let name = name.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    Some(name.to_string()).filter(|n| !n.is_empty())
}

/// A distro's own host name (`uname -n`), the one its shells put in an OSC 7: the Windows PC's name, or the
/// `[network] hostname` its `wsl.conf` gives it. `distro` None is the default distro. Runs no profile (`--exec`), through
/// the bounded runner; blocks up to 8 seconds. None off Windows and when WSL doesn't say.
pub fn distro_host(distro: Option<&str>) -> Option<String> {
    let mut args = Vec::new();
    if let Some(distro) = distro {
        args.extend(["-d", distro]);
    }
    args.extend(["--exec", "uname", "-n"]);
    let (code, out) = crate::profiles::detect::run_wsl_capture(&args, LIST_TIMEOUT)?;
    let text = crate::profiles::detect::decode_wsl_output(&out);
    let host = text.trim();
    (code == 0 && !host.is_empty() && !host.contains(char::is_whitespace) && crate::pty::osc133::is_clean(host))
        .then(|| host.to_string())
}

/// The remembered default distro, else what `fetch` finds, which is remembered only when it found one. The lock is
/// not held while `fetch` runs `wsl.exe`.
fn cached_default(cache: &Mutex<Option<String>>, fetch: impl FnOnce() -> Option<String>) -> Option<String> {
    if let Some(found) = cache.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        return Some(found);
    }
    let found = fetch()?;
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some(found.clone());
    Some(found)
}

/// Docker Desktop's internal distros, which are not shells to launch in nor homes to clean.
fn is_internal_distro(name: &str) -> bool {
    name == "docker-desktop" || name == "docker-desktop-data"
}

/// The distros worth listing: `names` without Docker Desktop's internal ones.
pub fn user_distros(names: Vec<String>) -> Vec<String> {
    names.into_iter().filter(|name| !is_internal_distro(name)).collect()
}

/// The user's distros from the raw bytes of `wsl.exe -l -q` (UTF-16LE, usually with a BOM).
pub fn parse_distro_list(bytes: &[u8]) -> Vec<String> {
    user_distros(parse_wsl_list(bytes))
}

/// The installed distros, from `wsl.exe -l -q`. Blocks up to `timeout`, so async callers go through `spawn_blocking`.
/// Empty off Windows and when `wsl.exe` is missing, fails or is too slow.
pub fn list_distros(timeout: Duration) -> Vec<String> {
    parse_distro_list(&run_wsl(&["-l", "-q"], timeout))
}

/// The distros that are running now, from `wsl.exe -l --running -q`. Listing starts nothing. Blocks up to `timeout`, so
/// async callers go through `spawn_blocking`. Empty off Windows and when `wsl.exe` is missing, fails or is too slow;
/// when none runs the output is a sentence, not a name, which the caller never matches to a detected distro.
pub fn list_running(timeout: Duration) -> Vec<String> {
    parse_distro_list(&run_wsl(&["-l", "--running", "-q"], timeout))
}

/// How long `running_recent` remembers the list of running distros.
const RUNNING_MEMORY: Duration = Duration::from_secs(5);

/// The distros that are running now, as `list_running` gives them, remembered for 5 seconds so that one page load asks
/// `wsl.exe` once. Blocks up to 8 seconds when it has to ask. Empty off Windows and when `wsl.exe` is missing, fails or
/// is too slow.
pub fn running_recent() -> Vec<String> {
    static RECENT: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);
    recent_or(&RECENT, &Instant::now, || list_running(LIST_TIMEOUT))
}

/// The list remembered in `cache` when it was stored less than `RUNNING_MEMORY` before `now()`, else what `fetch` finds,
/// which is remembered. The list is stamped with the time after `fetch` returns, so an answer that took 5 seconds or
/// more is still remembered for the full 5 seconds. The lock is held only to read or store, never while `fetch` runs
/// `wsl.exe`.
fn recent_or(
    cache: &Mutex<Option<(Instant, Vec<String>)>>,
    now: &dyn Fn() -> Instant,
    fetch: impl FnOnce() -> Vec<String>,
) -> Vec<String> {
    if let Some((at, list)) = cache.lock().unwrap_or_else(|e| e.into_inner()).as_ref()
        && now().saturating_duration_since(*at) < RUNNING_MEMORY
    {
        return list.clone();
    }
    let list = fetch();
    *cache.lock().unwrap_or_else(|e| e.into_inner()) = Some((now(), list.clone()));
    list
}

/// `linux_home` as a path under the distro's own share. None for an empty or relative home, one with `..`, and one
/// outside the share (a home under `/mnt/c` is a folder of Windows, and a distro's files must never land there).
pub fn home_in_share(distro: &str, linux_home: &str) -> Option<PathBuf> {
    to_windows(distro, linux_home).filter(|home| under_distro(distro, home))
}

/// A distro's home as a path under its share, asked of the distro itself (`$HOME`). Starts the distro if it is
/// stopped and blocks up to `timeout`, so async callers go through `spawn_blocking`.
pub fn distro_home(distro: &str, timeout: Duration) -> Option<PathBuf> {
    // A Linux program's output through `--exec` is UTF-8.
    let out = run_wsl(
        &["-d", distro, "--exec", "sh", "-c", r#"printf "%s\n" "$HOME""#],
        timeout,
    );
    let out = String::from_utf8_lossy(&out);
    let home = out.lines().next()?.trim_end_matches('\r');
    home_in_share(distro, home)
}

/// A distro name that can sit in a UNC path as one component.
fn valid_distro(distro: &str) -> bool {
    !distro.is_empty() && !distro.contains(['/', '\\', '\0'])
}

/// The components of a path, split on the separators. None when one is `..`. Empty and `.` components are dropped.
fn components<'a>(text: &'a str, separators: &[char]) -> Option<Vec<&'a str>> {
    let parts: Vec<&str> = text
        .split(separators)
        .filter(|part| !part.is_empty() && *part != ".")
        .collect();
    (!parts.contains(&"..")).then_some(parts)
}

/// A distro's Linux path as a Windows path: a drive under `/mnt`, otherwise the distro's UNC share.
/// None for a relative or empty path, or one with a `..` component.
pub fn to_windows(distro: &str, linux: &str) -> Option<PathBuf> {
    if !linux.starts_with('/') {
        return None;
    }
    let parts = components(linux, &['/'])?;
    // A backslash would turn one Linux component into several Windows ones.
    if parts.iter().any(|part| part.contains(['\\', '\0'])) {
        return None;
    }
    if let [mnt, drive, rest @ ..] = parts.as_slice()
        && *mnt == "mnt"
        && let [letter] = drive.as_bytes()
        && letter.is_ascii_alphabetic()
    {
        let drive = letter.to_ascii_uppercase() as char;
        return Some(PathBuf::from(format!("{drive}:\\{}", rest.join("\\"))));
    }
    if !valid_distro(distro) {
        return None;
    }
    Some(PathBuf::from(format!(r"\\wsl.localhost\{distro}\{}", parts.join("\\"))))
}

/// What follows `\\wsl.localhost\<distro>` or `\\wsl$\<distro>` in the path. None for any other path or a `..`.
fn under_share<'a>(distro: &str, text: &'a str) -> Option<Vec<&'a str>> {
    if !valid_distro(distro) {
        return None;
    }
    let rest = text.strip_prefix(r"\\").or_else(|| text.strip_prefix("//"))?;
    let (host, rest) = rest.split_once(['\\', '/'])?;
    let (share, rest) = rest.split_once(['\\', '/']).unwrap_or((rest, ""));
    let on_wsl = host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$");
    if !on_wsl || share.to_lowercase() != distro.to_lowercase() {
        return None;
    }
    components(rest, &['\\', '/'])
}

/// A Windows path as the distro sees it. None for another distro, a network share, or a relative path.
pub fn to_linux(distro: &str, windows: &Path) -> Option<String> {
    let text = windows.to_str()?;
    if let Some(parts) = under_share(distro, text) {
        return Some(format!("/{}", parts.join("/")));
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let rest = &text[2..];
        if !rest.is_empty() && !rest.starts_with(['\\', '/']) {
            return None;
        }
        let parts = components(rest, &['\\', '/'])?;
        let drive = bytes[0].to_ascii_lowercase() as char;
        return Some(
            std::iter::once(format!("/mnt/{drive}"))
                .chain(parts.iter().map(|part| format!("/{part}")))
                .collect(),
        );
    }
    None
}

/// A `\\wsl.localhost\<distro>\..` or `\\wsl$\<distro>\..` path as that distro sees it, the distro read from the path.
/// None for any other path.
pub fn share_to_linux(path: &Path) -> Option<String> {
    let text = path.to_str()?;
    let rest = text.strip_prefix(r"\\").or_else(|| text.strip_prefix("//"))?;
    let (_, rest) = rest.split_once(['\\', '/'])?;
    let distro = rest.split(['\\', '/']).next()?;
    under_share(distro, text).map(|parts| format!("/{}", parts.join("/")))
}

/// The distro of a path under `\\wsl.localhost\<distro>` or `\\wsl$\<distro>`, as the path spells it. Either separator
/// works, the host is compared without case, and a leading `\\?\UNC\` is accepted. None for any other path and for an
/// empty distro name. It reads the text only.
pub fn share_distro(path: &str) -> Option<&str> {
    let rest = match path.strip_prefix(r"\\?\UNC\") {
        Some(rest) => rest,
        None => path.strip_prefix(r"\\").or_else(|| path.strip_prefix("//"))?,
    };
    let (host, rest) = rest.split_once(['\\', '/'])?;
    if !host.eq_ignore_ascii_case("wsl.localhost") && !host.eq_ignore_ascii_case("wsl$") {
        return None;
    }
    let distro = rest.split(['\\', '/']).next()?;
    valid_distro(distro).then_some(distro)
}

/// Whether the path is under the distro's UNC share, as `\\wsl.localhost\<distro>` or `\\wsl$\<distro>`.
pub fn under_distro(distro: &str, path: &Path) -> bool {
    path.to_str().and_then(|text| under_share(distro, text)).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(text: &str) -> Option<PathBuf> {
        Some(PathBuf::from(text))
    }

    #[test]
    fn to_windows_maps_mnt_drives() {
        assert_eq!(to_windows("Ubuntu", "/mnt/c/Users/x"), win(r"C:\Users\x"));
        assert_eq!(to_windows("Ubuntu", "/mnt/D"), win(r"D:\"));
        assert_eq!(to_windows("Ubuntu", "/mnt/C/x"), win(r"C:\x"));
        assert_eq!(to_windows("Ubuntu", "/mnt/c/"), win(r"C:\"));
        assert_eq!(to_windows("Ubuntu", "/mnt/c/x/"), win(r"C:\x"));
    }

    #[test]
    fn to_windows_maps_the_rest_to_the_distro_unc() {
        assert_eq!(
            to_windows("Ubuntu", "/tmp/s11/proj"),
            win(r"\\wsl.localhost\Ubuntu\tmp\s11\proj")
        );
        assert_eq!(
            to_windows("Ubuntu", "/mnt/wsl/x"),
            win(r"\\wsl.localhost\Ubuntu\mnt\wsl\x")
        );
        assert_eq!(to_windows("Ubuntu", "/mnt"), win(r"\\wsl.localhost\Ubuntu\mnt"));
        assert_eq!(to_windows("Ubuntu", "/mnt/"), win(r"\\wsl.localhost\Ubuntu\mnt"));
        assert_eq!(to_windows("Ubuntu", "/"), win(r"\\wsl.localhost\Ubuntu\"));
        assert_eq!(to_windows("Ubuntu", "/home/a/"), win(r"\\wsl.localhost\Ubuntu\home\a"));
        assert_eq!(
            to_windows("My Distro", "/home/a"),
            win(r"\\wsl.localhost\My Distro\home\a")
        );
        assert_eq!(
            to_windows("Ubuntu-24.04", "/srv"),
            win(r"\\wsl.localhost\Ubuntu-24.04\srv")
        );
    }

    #[test]
    fn to_windows_refuses_relative_dotdot_and_empty() {
        assert_eq!(to_windows("Ubuntu", "tmp/x"), None);
        assert_eq!(to_windows("Ubuntu", "/tmp/../etc"), None);
        assert_eq!(to_windows("Ubuntu", "/mnt/c/../x"), None);
        assert_eq!(to_windows("Ubuntu", ".."), None);
        assert_eq!(to_windows("Ubuntu", ""), None);
        // A backslash would turn one Linux component into several Windows ones.
        assert_eq!(to_windows("Ubuntu", r"/tmp/a\..\b"), None);
        assert_eq!(to_windows("", "/tmp"), None);
        assert_eq!(to_windows(r"a\b", "/tmp"), None);
    }

    #[test]
    fn to_linux_inverts() {
        let linux = |distro, text| to_linux(distro, Path::new(text));
        assert_eq!(
            linux("Ubuntu", r"\\wsl.localhost\ubuntu\home\a"),
            Some("/home/a".into())
        );
        assert_eq!(linux("Ubuntu", r"\\wsl$\Ubuntu\home\a"), Some("/home/a".into()));
        assert_eq!(linux("Ubuntu", r"\\wsl.localhost\Ubuntu\"), Some("/".into()));
        assert_eq!(linux("Ubuntu", r"\\wsl.localhost\Ubuntu"), Some("/".into()));
        assert_eq!(
            linux("My Distro", r"\\wsl.localhost\My Distro\a b"),
            Some("/a b".into())
        );
        assert_eq!(linux("Ubuntu", r"C:\x\y"), Some("/mnt/c/x/y".into()));
        assert_eq!(linux("Ubuntu", r"c:\x"), Some("/mnt/c/x".into()));
        assert_eq!(linux("Ubuntu", r"D:\"), Some("/mnt/d".into()));
        assert_eq!(linux("Ubuntu", r"\\server\share\x"), None);
        assert_eq!(linux("Ubuntu", r"\\wsl.localhost\Debian\x"), None);
        assert_eq!(linux("Ubuntu", r"\\wsl.localhost\Ubuntu2\x"), None);
        assert_eq!(linux("Ubuntu", r"\\wsl.localhost\Ubuntu\a\..\b"), None);
        assert_eq!(linux("Ubuntu", r"C:\x\..\y"), None);
        assert_eq!(linux("Ubuntu", r"C:x"), None);
        assert_eq!(linux("Ubuntu", r"x\y"), None);
        assert_eq!(linux("Ubuntu", ""), None);
        assert_eq!(linux("", r"\\wsl.localhost\\x"), None);
    }

    #[test]
    fn a_share_path_reads_as_its_distro_sees_it() {
        let seen = |text| share_to_linux(Path::new(text));
        assert_eq!(
            seen(r"\\wsl.localhost\Ubuntu\home\a\.codex\skills\x\SKILL.md"),
            Some("/home/a/.codex/skills/x/SKILL.md".into())
        );
        assert_eq!(seen(r"\\wsl$\My Distro\home\a"), Some("/home/a".into()));
        assert_eq!(seen(r"C:\Users\a\.codex\skills\x\SKILL.md"), None);
        assert_eq!(seen(r"\\server\share\x"), None);
        assert_eq!(seen(r"\\wsl.localhost\Ubuntu\a\..\b"), None);
    }

    #[test]
    fn to_linux_round_trips_to_windows() {
        for linux in ["/", "/home/a", "/mnt/wsl/x", "/mnt/c/Users/x", "/mnt/d"] {
            let windows = to_windows("My Distro", linux).unwrap();
            assert_eq!(to_linux("My Distro", &windows).as_deref(), Some(linux));
        }
    }

    #[test]
    fn under_distro_accepts_only_that_distro() {
        let under = |distro, text| under_distro(distro, Path::new(text));
        assert!(under("Ubuntu", r"\\wsl.localhost\Ubuntu\home\a\.claude\x.jsonl"));
        assert!(under("Ubuntu", r"\\wsl$\ubuntu\home\a"));
        assert!(under("Ubuntu", r"\\WSL.LOCALHOST\UBUNTU\home"));
        assert!(under("My Distro", r"\\wsl.localhost\My Distro\home"));
        assert!(!under("Ubuntu", r"\\wsl.localhost\Debian\home"));
        assert!(!under("Ubuntu", r"\\wsl.localhost\Ubuntu-24.04\home"));
        assert!(!under("Ubuntu", r"\\server\share\home"));
        assert!(!under("Ubuntu", r"\\server\wsl.localhost\Ubuntu\home"));
        assert!(!under("Ubuntu", r"C:\Users\a"));
        assert!(!under("Ubuntu", r"\\wsl.localhost\Ubuntu\home\..\..\Debian"));
        assert!(!under("Ubuntu", r"\\wsl.localhost\Ubuntu\a\..\b"));
        assert!(!under("Ubuntu", r"\\?\UNC\wsl.localhost\Ubuntu\home"));
        assert!(!under("Ubuntu", ""));
        assert!(!under("", r"\\wsl.localhost\\home"));
    }

    #[test]
    fn a_distro_home_is_the_distros_own_share() {
        assert_eq!(
            home_in_share("Ubuntu", "/home/me"),
            win(r"\\wsl.localhost\Ubuntu\home\me")
        );
        // A home on a Windows drive, an empty or relative one, and one with `..`: none.
        for home in [
            "/mnt/c/Users/me",
            "/mnt/c",
            "/mnt/c/Users/x y",
            "",
            "me",
            "/home/../mnt/c/x",
        ] {
            assert_eq!(home_in_share("Ubuntu", home), None, "{home:?}");
        }
        assert_eq!(home_in_share("", "/home/me"), None);
    }

    #[test]
    fn the_distro_list_drops_docker_desktops_own() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in "Ubuntu\r\ndocker-desktop\r\nDebian\r\ndocker-desktop-data\r\n".encode_utf16() {
            bytes.extend(unit.to_le_bytes());
        }
        assert_eq!(parse_distro_list(&bytes), ["Ubuntu", "Debian"]);
        assert!(parse_distro_list(&[]).is_empty());
        assert_eq!(
            user_distros(vec!["docker-desktop".into(), "Docker-Desktop-Mine".into()]),
            ["Docker-Desktop-Mine"]
        );
    }

    #[test]
    fn a_failed_default_lookup_is_tried_again_and_a_found_one_is_kept() {
        let cache = Mutex::new(None);
        let calls = std::cell::Cell::new(0);
        let fetch = |answer: Option<&str>| {
            calls.set(calls.get() + 1);
            answer.map(String::from)
        };
        assert_eq!(cached_default(&cache, || fetch(None)), None);
        assert_eq!(cached_default(&cache, || fetch(None)), None);
        assert_eq!(calls.get(), 2);
        assert_eq!(
            cached_default(&cache, || fetch(Some("Ubuntu"))).as_deref(),
            Some("Ubuntu")
        );
        assert_eq!(calls.get(), 3);
        assert_eq!(
            cached_default(&cache, || fetch(Some("Debian"))).as_deref(),
            Some("Ubuntu")
        );
        assert_eq!(calls.get(), 3);
    }

    /// The values WSL keeps (docs/research/2026-12-09-wsl-foreground-program.md): the default distro's id, and each
    /// distro's name under its id.
    #[test]
    fn the_default_now_is_the_name_of_the_distro_the_registry_points_at() {
        const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
        let named = |default: Option<&'static str>| {
            default_in(move |key, name| match (key.strip_prefix(LXSS)?, name) {
                ("", "DefaultDistribution") => default.map(str::to_string),
                (r"\{aaaa}", "DistributionName") => Some("Ubuntu".into()),
                (r"\{bbbb}", "DistributionName") => Some("My Distro".into()),
                _ => None,
            })
        };
        assert_eq!(named(Some("{aaaa}")).as_deref(), Some("Ubuntu"));
        assert_eq!(named(Some("{bbbb}")).as_deref(), Some("My Distro"));
        // One no distro has, and no default at all.
        assert_eq!(named(Some("{cccc}")), None);
        assert_eq!(named(None), None);
    }

    /// Read-only: every Windows user has a locale name.
    #[cfg(windows)]
    #[test]
    fn a_registry_text_is_read_and_a_missing_one_is_none() {
        let locale = current_user_text(r"Control Panel\International", "LocaleName");
        assert!(
            locale.as_deref().is_some_and(|l| !l.is_empty() && !l.contains('\0')),
            "{locale:?}"
        );
        assert_eq!(
            current_user_text(r"Control Panel\International", "MarshellNoSuchValue"),
            None
        );
        assert_eq!(current_user_text(r"Software\MarshellNoSuchKey", "LocaleName"), None);
    }

    #[test]
    fn distro_of_argv_reads_each_form() {
        let argv = |parts: &[&str]| parts.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            distro_of_argv(&argv(&["wsl.exe", "-d", "My Distro"])).as_deref(),
            Some("My Distro")
        );
        assert_eq!(
            distro_of_argv(&argv(&["wsl.exe", "--distribution", "Debian"])).as_deref(),
            Some("Debian")
        );
        assert_eq!(
            distro_of_argv(&argv(&["wsl.exe", "--distribution=Ubuntu-24.04"])).as_deref(),
            Some("Ubuntu-24.04")
        );
        assert_eq!(distro_of_argv(&argv(&["wsl.exe"])), None);
        assert_eq!(distro_of_argv(&argv(&["wsl.exe", "-d"])), None);
        assert_eq!(distro_of_argv(&argv(&["wsl.exe", "--distribution="])), None);
        // After --exec the rest is the Linux command, not wsl.exe's own options.
        assert_eq!(distro_of_argv(&argv(&["wsl.exe", "--exec", "tool", "-d", "x"])), None);
    }

    /// #551: `wsl.exe` reads its options up to the first word that is neither one nor an option's value. That word begins
    /// the Linux command, whose own `-d` names no distro.
    #[test]
    fn distro_of_argv_stops_where_the_linux_command_begins() {
        let named = |parts: &[&str]| distro_of_argv(&parts.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        for command in [
            &["wsl.exe", "ls", "-d"][..],
            &["wsl.exe", "ls", "-d", "x"],
            &["wsl.exe", "ls", "-d", "--exec", "bash"],
            &["wsl.exe", "~", "ls", "--distribution", "x"],
            &["wsl.exe", "-u", "root", "ls", "--distribution=x"],
            // `~` is the home folder only as the first word.
            &["wsl.exe", "-u", "root", "~", "-d", "x"],
            // The value of another option.
            &["wsl.exe", "-u", "-d", "x"],
            &["wsl.exe", "01234567-89ab-cdef-0123-456789abcdef", "-d", "x"],
        ] {
            assert_eq!(named(command), None, "{command:?}");
        }
        for command in [
            &["wsl.exe", "-d", "Ubuntu", "ls", "-d", "x"][..],
            &["wsl.exe", "~", "-d", "Ubuntu"],
            &["wsl.exe", "--cd", "/srv", "-d", "Ubuntu"],
            &["wsl.exe", "--shell-type", "login", "--distribution", "Ubuntu"],
            &["wsl.exe", "--user", "me", "--distribution=Ubuntu"],
            &["wsl.exe", "--some-new-option", "-d", "Ubuntu"],
            // Another program that runs `wsl.exe`, and one whose words Marshell doesn't know.
            &["cmd.exe", "/c", r"C:\Windows\System32\WSL.EXE", "-d", "Ubuntu"],
            &["marshell-test-distro.exe", "run", "-d", "Ubuntu"],
        ] {
            assert_eq!(named(command).as_deref(), Some("Ubuntu"), "{command:?}");
        }
    }

    #[test]
    fn the_running_list_is_remembered_for_five_seconds() {
        let cache = Mutex::new(None);
        let calls = std::cell::Cell::new(0);
        let fetch = |name: &str| {
            calls.set(calls.get() + 1);
            vec![name.to_string()]
        };
        let start = Instant::now();
        let clock = std::cell::Cell::new(start);
        let now = || clock.get();
        assert_eq!(recent_or(&cache, &now, || fetch("Ubuntu")), ["Ubuntu"]);
        clock.set(start + Duration::from_secs(4));
        assert_eq!(recent_or(&cache, &now, || fetch("Debian")), ["Ubuntu"]);
        assert_eq!(calls.get(), 1);
        clock.set(start + Duration::from_secs(6));
        assert_eq!(recent_or(&cache, &now, || fetch("Debian")), ["Debian"]);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn a_slow_answer_is_remembered_from_when_it_arrived() {
        let cache = Mutex::new(None);
        let calls = std::cell::Cell::new(0);
        let t0 = Instant::now();
        let clock = std::cell::Cell::new(t0);
        let now = || clock.get();
        // The first answer takes 6 seconds to arrive.
        let slow = || {
            calls.set(calls.get() + 1);
            clock.set(t0 + Duration::from_secs(6));
            vec!["Ubuntu".to_string()]
        };
        let quick = || {
            calls.set(calls.get() + 1);
            vec!["Debian".to_string()]
        };
        assert_eq!(recent_or(&cache, &now, slow), ["Ubuntu"]);
        assert_eq!(calls.get(), 1);
        // One second after it arrived it is remembered, though it was asked for 7 seconds ago.
        clock.set(t0 + Duration::from_secs(7));
        assert_eq!(recent_or(&cache, &now, quick), ["Ubuntu"]);
        assert_eq!(calls.get(), 1);
        // Six seconds after it arrived it is not.
        clock.set(t0 + Duration::from_secs(12));
        assert_eq!(recent_or(&cache, &now, quick), ["Debian"]);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn share_distro_names_the_distro_of_a_share_path() {
        assert_eq!(share_distro(r"\\wsl.localhost\Ubuntu\home\me"), Some("Ubuntu"));
        assert_eq!(share_distro("//wsl$/ubuntu/home"), Some("ubuntu"));
        assert_eq!(share_distro(r"\\WSL.LOCALHOST\Debian"), Some("Debian"));
        assert_eq!(share_distro(r"\\?\UNC\wsl.localhost\Ubuntu\x"), Some("Ubuntu"));
        assert_eq!(share_distro(r"\\wsl.localhost\My Distro\x"), Some("My Distro"));
        assert_eq!(share_distro(r"C:\dev"), None);
        assert_eq!(share_distro(r"\\server\share\x"), None);
        assert_eq!(share_distro(r"\\wsl.localhost\"), None);
    }
}
