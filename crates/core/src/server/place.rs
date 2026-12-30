//! Where a tab is, for the side pane: the one route Files, Changes, GitHub and search read the tab's directory
//! through. It is the current directory the core keeps for the tab (`SessionInfo::current_dir`, which the registry
//! updates from the shell's and the harness's reports), so a tab with a running process, an ended one that has no
//! session and the shell panel's shell all answer alike, and no reader keeps a copy of its own.
//!
//! The answer is a place the core opened, or `Unopenable`: the directory exactly as it was reported and the reason,
//! as one plain sentence. Nothing else stands in for it silently. The one fallback is the launch directory when the
//! current one is gone (it is then said, `Open::fell_back`), and when the launch directory is gone too the place is
//! unopenable for every panel alike.
//!
//! On Windows a reported Linux path is made a path this PC opens: `/mnt/<drive>/…` and a Git Bash's `/<drive>/…` go
//! through their drive, and any other path of a WSL tab through the share of the distro the tab itself runs in
//! (`distro_of`), never through a guess at it. Elsewhere a `/…` path is a local path as it always was.

use super::AppState;
use super::files::{Installed, installed_distros, links_refused, off_limits_with, wsl_distro};
use crate::projects::trim_separators;
use crate::wsl::RanIn;
use stackade_protocol::api::{Profile, SessionInfo, ShellFamily, SshTarget};
use std::path::{Path, PathBuf};

/// Why a reported directory can't be opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Why {
    /// A network or device path, or a link to one.
    Network,
    /// A path in a WSL distro's share, and WSL lists no such distro.
    DistroNotInstalled,
    /// A path in a WSL distro's share, and WSL listed no distro at all (it failed or was too slow).
    WslSilent,
    /// A path with no form this PC can open: a Linux path in a tab that has no distro, or one that steps up.
    NotHere,
    /// A Linux path in a WSL tab whose distro can't be named.
    NoDistro,
    /// The directory is gone, and it is the only folder the tab has (it never moved, or it has no launch folder).
    Gone,
    /// The directory and a different folder the tab started in are both gone.
    GoneWithLaunch,
    /// The tab is on another machine, over `ssh`: its place is that machine (`user@host`), and no folder of this PC.
    Remote,
}

impl Why {
    /// The sentence a person reads, for the panel `panel` ("Files" or "Changes").
    pub(super) fn sentence(self, shown: &str, panel: &str) -> String {
        match self {
            Why::Network => format!("{shown} is on a network share, so {panel} doesn't read it."),
            Why::DistroNotInstalled => {
                format!("{shown} is in a WSL distro that isn't installed, so {panel} doesn't read it.")
            }
            Why::WslSilent => format!("WSL didn't answer, so {panel} can't read {shown}."),
            // The path may well exist (Git Bash's /usr/bin does); it has no form this PC can open.
            Why::NotHere => format!("StackADE can't tell where {shown} is on this PC, so {panel} can't open it."),
            Why::NoDistro => format!("{panel} can't tell which WSL distro {shown} is in."),
            Why::Gone => format!("{shown} no longer exists."),
            Why::GoneWithLaunch => format!("{shown} and the folder this terminal started in no longer exist."),
            Why::Remote => format!("This terminal is on {shown} over SSH, so {panel} doesn't show its files."),
        }
    }
}

/// Where a tab is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
    /// A folder the core opens.
    Open {
        /// The folder as this PC opens it.
        dir: PathBuf,
        /// The directory as it was reported (the launch directory's text when `fell_back`).
        shown: String,
        /// The reported directory that is gone, when this is the folder the tab started in instead.
        fell_back: Option<String>,
    },
    /// The directory, exactly as it was reported, that the core can't open, and why.
    Unopenable { shown: String, why: Why },
    /// The tab has no directory.
    Nowhere,
}

/// What a reader says when there is no folder to read.
pub(super) const NO_FOLDER: &str = "This terminal has no folder.";

impl Place {
    /// The folder, when there is one to open.
    pub(super) fn dir(&self) -> Option<&Path> {
        match self {
            Place::Open { dir, .. } => Some(dir),
            _ => None,
        }
    }

    /// The directory as it was reported, when there is one.
    pub(super) fn shown(&self) -> Option<&str> {
        match self {
            Place::Open { shown, .. } | Place::Unopenable { shown, .. } => Some(shown),
            Place::Nowhere => None,
        }
    }

    /// The sentence that says the reported directory is gone and its launch folder shows instead, when it is.
    pub(super) fn note(&self) -> Option<String> {
        match self {
            Place::Open {
                fell_back: Some(gone), ..
            } => Some(format!(
                "{gone} no longer exists, so this shows the folder the terminal started in."
            )),
            _ => None,
        }
    }

    /// The one sentence for a place with no folder to read, for the panel `panel`.
    pub(super) fn sentence(&self, panel: &str) -> String {
        match self {
            Place::Unopenable { shown, why } => why.sentence(shown, panel),
            _ => NO_FOLDER.to_string(),
        }
    }
}

/// What a tab's directory is read with: the platform, the tab's WSL distro, and the disk. A test hands over its own.
struct Reading<'a> {
    /// Whether this PC is Windows, where a reported Linux path is mapped.
    windows: bool,
    /// The distro of a WSL tab: None for a tab of any other shell. The closure names it, or None when it can't.
    wsl: Option<&'a dyn Fn() -> Option<String>>,
    /// The distros WSL lists as installed.
    installed: Installed<'a>,
    /// Whether a link on the way leads somewhere the core may not go.
    links: &'a dyn Fn(&Path) -> bool,
    /// Whether the path is a folder.
    is_dir: &'a dyn Fn(&Path) -> bool,
}

impl Reading<'_> {
    /// `text` (a directory as a shell reported it) as this PC opens it. Reads the text only.
    fn local_form(&self, text: &str) -> Result<PathBuf, Why> {
        // A Windows path, a share, or any path on a PC that is not Windows is its own.
        if !self.windows || !text.starts_with('/') || text.starts_with("//") {
            return Ok(PathBuf::from(text));
        }
        let Some(distro) = self.wsl else {
            // Git Bash's `/c/dev/x` is `C:\dev\x`. Any other path is the shell's own and names nothing here.
            let drive = text[1..].split('/').next().unwrap_or_default();
            let is_drive = drive.len() == 1 && drive.as_bytes()[0].is_ascii_alphabetic();
            return if is_drive {
                crate::wsl::to_windows("", &format!("/mnt{text}")).ok_or(Why::NotHere)
            } else {
                Err(Why::NotHere)
            };
        };
        // `/mnt/<drive>/…` needs no distro. `..` is never followed.
        if let Some(through_drive) = crate::wsl::to_windows("", text) {
            return Ok(through_drive);
        }
        if text.split('/').any(|part| part == "..") {
            return Err(Why::NotHere);
        }
        let name = distro().ok_or(Why::NoDistro)?;
        crate::wsl::to_windows(&name, text).ok_or(Why::NotHere)
    }

    /// Why `dir` may not be touched, or None when it may.
    fn off_limits(&self, dir: &Path) -> Option<Why> {
        if !off_limits_with(dir, self.installed, self.links) {
            return None;
        }
        let share = dir.to_str().and_then(wsl_distro);
        Some(match share {
            Some(_) if (self.installed)().is_empty() => Why::WslSilent,
            Some(distro) if !(self.installed)().iter().any(|d| d.eq_ignore_ascii_case(distro)) => {
                Why::DistroNotInstalled
            }
            _ => Why::Network,
        })
    }

    /// The place `row` is in: the other machine while it runs `ssh`, else its current directory, else where it started.
    fn place(&self, row: &SessionInfo) -> Place {
        match self.current_place(row) {
            Ok(place) => place,
            Err(reported) => self.launch_place(row, reported),
        }
    }

    /// The place `row` is in without its launch directory: the other machine while it runs `ssh`, else its current
    /// directory. Err where `place` falls back to the launch directory, which this reads nothing of: the tab reported no
    /// directory (None), or the one it reported (Some) is gone.
    fn current_place<'r>(&self, row: &'r SessionInfo) -> Result<Place, Option<&'r str>> {
        if let Some(ssh) = &row.ssh {
            let shown = match &ssh.target {
                Some(SshTarget {
                    user: Some(user), host, ..
                }) => format!("{user}@{host}"),
                Some(SshTarget { host, .. }) => host.clone(),
                None => "another machine".to_string(),
            };
            return Ok(Place::Unopenable {
                shown,
                why: Why::Remote,
            });
        }
        let Some(shown) = row.current_dir.as_deref().filter(|dir| !dir.is_empty()) else {
            return Err(None);
        };
        let unopenable = |why| {
            Ok(Place::Unopenable {
                shown: shown.to_string(),
                why,
            })
        };
        let dir = match self.local_form(shown) {
            // Off Windows a `/…` path is absolute by its text (the test hands over `windows: false` on a Windows PC).
            Ok(dir) if dir.is_absolute() || (!self.windows && shown.starts_with('/')) => dir,
            Ok(_) => return unopenable(Why::NotHere),
            Err(why) => return unopenable(why),
        };
        if let Some(why) = self.off_limits(&dir) {
            return unopenable(why);
        }
        if (self.is_dir)(&dir) {
            return Ok(Place::Open {
                dir,
                shown: shown.to_string(),
                fell_back: None,
            });
        }
        // The folder is gone: the tab shows where it started, and says so, when that is still there.
        Err(Some(shown))
    }

    /// The place `row` is in by its launch directory, for a tab that reported no directory (`reported` None) or one that
    /// is gone (Some).
    fn launch_place(&self, row: &SessionInfo, reported: Option<&str>) -> Place {
        if row.cwd.is_empty() {
            return match reported {
                Some(shown) => Place::Unopenable {
                    shown: shown.to_string(),
                    why: Why::Gone,
                },
                None => Place::Nowhere,
            };
        }
        let dir = PathBuf::from(&row.cwd);
        if let Some(why) = self.off_limits(&dir) {
            return Place::Unopenable {
                shown: row.cwd.clone(),
                why,
            };
        }
        if !(self.is_dir)(&dir) {
            // The folder the tab started in is gone as well: both are said, with the reported one first, unless they
            // are one folder.
            return match reported {
                Some(shown) if !is_launch_dir(shown, &row.cwd) => Place::Unopenable {
                    shown: shown.to_string(),
                    why: Why::GoneWithLaunch,
                },
                _ => Place::Unopenable {
                    shown: reported.unwrap_or(&row.cwd).to_string(),
                    why: Why::Gone,
                },
            };
        }
        Place::Open {
            dir,
            shown: row.cwd.clone(),
            fell_back: reported.map(str::to_string),
        }
    }
}

/// Whether `reported`, a directory a tab reported, is its launch directory `launch`, as the window's `namesDir` has it
/// (`src/features/pane/dirs.ts`). Two Linux paths are one letter for letter; a Windows path ignores case, the separator's
/// kind and a trailing one, and is also named as a Git Bash (`/c/…`) or WSL (`/mnt/c/…`) shell spells it. By text alone:
/// a report is never read here (ADR 0008).
pub(super) fn is_launch_dir(reported: &str, launch: &str) -> bool {
    // Two leading separators are a share, not a Linux path.
    let is_linux = |path: &str| path.starts_with('/') && !path[1..].starts_with(['/', '\\']);
    let same_windows = |path: &str| {
        let (path, launch) = (path.replace('/', r"\"), launch.replace('/', r"\"));
        trim_separators(&path).eq_ignore_ascii_case(trim_separators(&launch))
    };
    match (is_linux(reported), is_linux(launch)) {
        (true, true) => reported == launch,
        (false, true) => false,
        (false, false) => same_windows(reported),
        (true, false) => crate::wsl::to_windows("", reported)
            .or_else(|| crate::wsl::to_windows("", &format!("/mnt{reported}")))
            .is_some_and(|windows| same_windows(&windows.to_string_lossy())),
    }
}

/// The place the tab `row` is in. Blocking: it reads the disk, and asks WSL for its distros when the tab is in one.
pub(super) fn place_of(st: &AppState, row: &SessionInfo) -> Place {
    place_with(st, row, &installed_distros)
}

/// `place_of` for a reader with a time budget (the reference note): the installed distros are the ones WSL last listed
/// (`files::remembered_distros`), so it never waits for `wsl.exe`, which is asked on a thread of its own when the list
/// is missing or old. Until WSL first answered, a path in its share has no place. Blocking: it reads the disk.
pub(super) fn remembered_place_of(st: &AppState, row: &SessionInfo) -> Place {
    place_with(st, row, &super::files::remembered_distros)
}

/// `place_of` for background work, which never starts a WSL distro (#437's ruling 4): the distros whose shares it may
/// read are `installed` (the caller's, never WSL's own list). Blocking: it reads the disk.
pub(super) fn quiet_place_of(st: &AppState, row: &SessionInfo, installed: Installed) -> Place {
    place_with(st, row, installed)
}

/// `quiet_place_of` without the launch directory, which it reads nothing of: None where the place falls back to it
/// (the tab reported no directory, or the one it reported is gone), so a caller judges that folder first (#524).
/// Blocking: it reads the disk.
pub(super) fn quiet_current_place_of(st: &AppState, row: &SessionInfo, installed: Installed) -> Option<Place> {
    read_with(st, row, installed, |reading| reading.current_place(row).ok())
}

/// Whether `text`, a directory the tab `row` reported, is on a mapped network drive (`AppState::drive_is_remote_fn`), by
/// the drive of the path this PC opens for it (`Reading::local_form`: Git Bash's `/<drive>/…` and a WSL tab's
/// `/mnt/<drive>/…` go through their drive), never by its text alone. It reads nothing and asks no WSL distro (the
/// owner's rulings 44 and 48 on #410).
pub(super) fn on_network_drive(st: &AppState, row: &SessionInfo, text: &str) -> bool {
    // A distro's share has no drive, so no distro is named for one.
    let no_distro = || None;
    let reading = Reading {
        windows: cfg!(windows),
        wsl: wsl_profile(st, row).map(|_| &no_distro as &dyn Fn() -> Option<String>),
        installed: &Vec::new,
        links: &|_| false,
        is_dir: &|_| false,
    };
    let opened = reading.local_form(text).unwrap_or_else(|_| PathBuf::from(text));
    let bytes = opened.as_os_str().as_encoded_bytes();
    bytes.len() >= 2
        && bytes[1] == b':'
        && bytes[0].is_ascii_alphabetic()
        && (st.drive_is_remote_fn())(bytes[0].to_ascii_uppercase() as char)
}

/// The WSL distros that reading the place of `row` (`place_of`) reaches into, which that read would start if one were
/// stopped: the distro a WSL tab is in (`distro_of`), and the distro of a share the tab's current or launch directory
/// names. None for a WSL tab whose profile names no distro, or whose distro can't be told: the caller reads nothing of it.
/// An automatic start (the Sidebar Shell's) reads a place only while every one of them runs (the owner's ruling 53 on
/// #412).
pub(super) fn distros_reached(st: &AppState, row: &SessionInfo) -> Option<Vec<String>> {
    let mut distros = Vec::new();
    if let Some(profile) = wsl_profile(st, row) {
        crate::wsl::distro_of_argv(&profile.command)?;
        // Not the one the profile names: the place reads the share of the distro the tab is in, which must run.
        distros.push(distro_of(st, row, &profile)?);
    }
    for dir in [row.current_dir.as_deref(), Some(row.cwd.as_str())]
        .into_iter()
        .flatten()
    {
        // The place's own parser (`off_limits`): a spelling it opens as a share is one whose distro is asked about.
        if let Some(distro) = wsl_distro(dir) {
            distros.push(distro.to_string());
        }
    }
    Some(distros)
}

/// Whether `text`, a directory the tab `row` reported, is a Linux one of a WSL tab whose distro can't be told
/// (`Why::NoDistro`, #553). By its text and what StackADE knows of the tab alone: it reads nothing and asks WSL nothing, so
/// what only shows a plan may ask it.
pub(super) fn in_untold_distro(st: &AppState, row: &SessionInfo, text: &str) -> bool {
    opened_as(st, row, text) == Err(Why::NoDistro)
}

/// The path this PC opens for `text`, a directory the tab `row` reported: the one every read of the tab's place goes to,
/// for a check that comes before the read (#551). It reads the text only and asks WSL nothing, as `in_untold_distro`.
pub(super) fn opened_as(st: &AppState, row: &SessionInfo, text: &str) -> Result<PathBuf, Why> {
    read_with(st, row, &Vec::new, |reading| reading.local_form(text))
}

/// `path`, one this PC opens, as what runs in the tab `row` names it: in a WSL tab as the distro the tab is in does
/// (`distro_of`, #553), anywhere else as it is. None for a path that distro can't name, one on another's share among them.
/// Where the distro can't be told, only a path on a drive has a name (no distro is called ""). A program in a distro opens
/// no Windows spelling, so it is never given one. Reads the text only.
pub(super) fn as_tab_names(st: &AppState, row: &SessionInfo, path: &Path) -> Option<String> {
    match wsl_profile(st, row) {
        Some(profile) => crate::wsl::to_linux(&distro_of(st, row, &profile).unwrap_or_default(), path),
        None => Some(path.display().to_string()),
    }
}

/// The tab `row`'s profile, when it is a WSL one.
fn wsl_profile(st: &AppState, row: &SessionInfo) -> Option<Profile> {
    st.profiles_snapshot()
        .profiles
        .into_iter()
        .find(|p| p.id == row.profile_id)
        .filter(|p| p.family == ShellFamily::Wsl)
}

/// The distro the Linux directory of the WSL tab `row`, of the profile `profile`, is in (#553): the one the process that
/// put the tab there started in (`AppState::tab_distros`), whatever the default distro or the profile became since. Where
/// no process StackADE started did (a tab restored there, a row made for a folder alone), the one the profile names. None
/// when it can't be told: the default distro is never taken for it, since reading a directory on the share of the wrong
/// distro starts that one. Asks WSL nothing.
fn distro_of(st: &AppState, row: &SessionInfo, profile: &Profile) -> Option<String> {
    let registry = st.registry();
    // The registry has forgotten a panel's shell that ended, while its row still names it (`AppState::panel_row`).
    let panels = || row.generation.filter(|_| !registry.is_open(&row.tab_id));
    let ran_in = match registry.dir_generation(&row.tab_id).or_else(panels) {
        Some(process) => st.tab_distros().ran_in(&row.tab_id, process),
        None => RanIn::NoProcess,
    };
    match ran_in {
        RanIn::Distro(distro) => Some(distro),
        RanIn::Unknown => None,
        RanIn::NoProcess => crate::wsl::distro_of_argv(&profile.command),
    }
}

/// `place_of` with the installed distros from `installed`.
fn place_with(st: &AppState, row: &SessionInfo, installed: Installed) -> Place {
    read_with(st, row, installed, |reading| reading.place(row))
}

/// What `read` makes of the tab `row` with the disk's reading and the installed distros from `installed`.
fn read_with<T>(st: &AppState, row: &SessionInfo, installed: Installed, read: impl FnOnce(&Reading) -> T) -> T {
    let profile = wsl_profile(st, row);
    let distro = || distro_of(st, row, profile.as_ref()?);
    read(&Reading {
        windows: cfg!(windows),
        wsl: profile.as_ref().map(|_| &distro as &dyn Fn() -> Option<String>),
        installed,
        links: &links_refused,
        is_dir: &|dir| dir.is_dir(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    use stackade_protocol::api::SessionMode;
    use stackade_protocol::api::{CommandState, SessionState};

    fn row(cwd: &str, current: Option<&str>) -> SessionInfo {
        SessionInfo {
            tab_id: "t1".into(),
            name: "s1".into(),
            agent: None,
            harness: None,
            profile_id: "p".into(),
            cwd: cwd.into(),
            current_dir: current.map(str::to_string),
            ssh: None,
            project: cwd.into(),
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

    /// A PC with these distros installed, no link anywhere and these folders (every absolute path when `only` is None).
    struct Pc<'a> {
        windows: bool,
        installed: Vec<&'a str>,
        wsl: Option<Option<&'a str>>,
        only: Option<Vec<&'a str>>,
    }

    impl<'a> Pc<'a> {
        fn windows() -> Self {
            Pc {
                windows: true,
                installed: Vec::new(),
                wsl: None,
                only: None,
            }
        }
        fn installed(mut self, distros: &[&'a str]) -> Self {
            self.installed = distros.to_vec();
            self
        }
        /// The tab is a WSL shell in this distro (None: one whose distro can't be named).
        fn wsl(mut self, distro: Option<&'a str>) -> Self {
            self.wsl = Some(distro);
            self
        }
        fn folders(mut self, only: &[&'a str]) -> Self {
            self.only = Some(only.to_vec());
            self
        }
        fn place(&self, row: &SessionInfo) -> Place {
            let list = || self.installed.iter().map(|d| d.to_string()).collect();
            let name = self.wsl.flatten().map(str::to_string);
            let distro = || name.clone();
            Reading {
                windows: self.windows,
                wsl: self.wsl.map(|_| &distro as &dyn Fn() -> Option<String>),
                installed: &list,
                links: &|_| false,
                is_dir: &|dir| {
                    self.only
                        .as_ref()
                        .is_none_or(|only| only.iter().any(|d| Path::new(d) == dir))
                },
            }
            .place(row)
        }
    }

    fn open(dir: &str, shown: &str) -> Place {
        Place::Open {
            dir: PathBuf::from(dir),
            shown: shown.into(),
            fell_back: None,
        }
    }

    fn unopenable(shown: &str, why: Why) -> Place {
        Place::Unopenable {
            shown: shown.into(),
            why,
        }
    }

    #[test]
    fn a_tab_is_where_it_reported_and_not_where_it_started() {
        let tab = row(r"C:\work", Some(r"C:\work\src"));
        assert_eq!(Pc::windows().place(&tab), open(r"C:\work\src", r"C:\work\src"));
    }

    #[test]
    fn a_tab_with_no_current_directory_is_where_it_started() {
        let pc = Pc::windows();
        assert_eq!(pc.place(&row(r"C:\work", None)), open(r"C:\work", r"C:\work"));
        assert_eq!(pc.place(&row(r"C:\work", Some(""))), open(r"C:\work", r"C:\work"));
    }

    #[test]
    fn a_tab_with_no_directory_at_all_is_nowhere() {
        assert_eq!(Pc::windows().place(&row("", None)), Place::Nowhere);
    }

    /// Story 21: the tab keeps its panels when its directory is deleted, and says so.
    #[test]
    fn a_current_directory_that_is_gone_shows_the_launch_folder_and_says_so() {
        let tab = row(r"C:\work", Some(r"C:\work\deleted"));
        let place = Pc::windows().folders(&[r"C:\work"]).place(&tab);
        assert_eq!(
            place,
            Place::Open {
                dir: PathBuf::from(r"C:\work"),
                shown: r"C:\work".into(),
                fell_back: Some(r"C:\work\deleted".into()),
            }
        );
        assert_eq!(
            place.note().as_deref(),
            Some(r"C:\work\deleted no longer exists, so this shows the folder the terminal started in.")
        );
        // A place that is not a fallback has nothing to say.
        assert_eq!(open(r"C:\work", r"C:\work").note(), None);
    }

    /// Both are gone: no panel shows a folder the tab is not in, and each says the same sentence. Two different
    /// folders are both named.
    #[test]
    fn a_tab_whose_launch_folder_is_gone_too_is_unopenable() {
        let tab = row(r"C:\work", Some(r"C:\work\deleted"));
        let place = Pc::windows().folders(&[]).place(&tab);
        assert_eq!(place, unopenable(r"C:\work\deleted", Why::GoneWithLaunch));
        assert_eq!(
            place.sentence("Files"),
            r"C:\work\deleted and the folder this terminal started in no longer exist."
        );
        assert_eq!(place.sentence("Files"), place.sentence("Changes"));
    }

    /// A tab that never moved has one folder, said once.
    #[test]
    fn a_tab_that_never_moved_and_whose_folder_is_gone_says_it_once() {
        let place = Pc::windows().folders(&[]).place(&row(r"C:\work", None));
        assert_eq!(place, unopenable(r"C:\work", Why::Gone));
        assert_eq!(place.sentence("Files"), r"C:\work no longer exists.");
        assert_eq!(place.sentence("Files"), place.sentence("Changes"));
        // A report of the launch folder itself, in another case, is the same folder.
        let place = Pc::windows().folders(&[]).place(&row(r"C:\work", Some(r"c:\WORK")));
        assert_eq!(place.sentence("Changes"), r"c:\WORK no longer exists.");
    }

    /// A tab with no launch folder on record has no starting folder to name.
    #[test]
    fn a_gone_directory_in_a_tab_with_no_launch_folder_names_no_starting_folder() {
        let place = Pc::windows().folders(&[]).place(&row("", Some(r"C:\work\deleted")));
        assert_eq!(place, unopenable(r"C:\work\deleted", Why::Gone));
        assert_eq!(place.sentence("Files"), r"C:\work\deleted no longer exists.");
    }

    /// The tab is in a network folder: it is refused as it is, and the launch folder doesn't stand in for it, so
    /// Files and Changes both say the same thing.
    #[test]
    fn a_network_folder_is_refused_and_never_replaced_by_the_launch_folder() {
        for share in [
            r"\\192.0.2.1\share\proj",
            r"\\wsl.localhost.evil\Ubuntu\home",
            r"\\?\UNC\wsl.localhost\Ubuntu\home",
            r"\\.\pipe\x",
        ] {
            let tab = row(r"C:\work", Some(share));
            assert_eq!(
                Pc::windows().installed(&["Ubuntu"]).place(&tab),
                unopenable(share, Why::Network),
                "{share}"
            );
        }
        assert_eq!(
            unopenable(r"\\192.0.2.1\share", Why::Network).sentence("Changes"),
            r"\\192.0.2.1\share is on a network share, so Changes doesn't read it."
        );
    }

    #[test]
    fn a_folder_in_an_installed_distro_is_open_and_in_no_other_is_not() {
        let share = r"\\wsl.localhost\Ubuntu\home\me\proj";
        let tab = row(r"C:\work", Some(share));
        assert_eq!(Pc::windows().installed(&["Ubuntu"]).place(&tab), open(share, share));
        assert_eq!(
            Pc::windows().installed(&["Debian"]).place(&tab),
            unopenable(share, Why::DistroNotInstalled)
        );
        let old = r"\\wsl$\Ubuntu\home\me\proj";
        assert_eq!(
            Pc::windows().installed(&["Ubuntu"]).place(&row(r"C:\work", Some(old))),
            open(old, old)
        );
    }

    /// `wsl.exe -l -q` failing or timing out lists no distro: Files and Changes say WSL didn't answer, not that the
    /// folder is on a network share.
    #[test]
    fn a_wsl_that_lists_nothing_is_said_to_be_silent() {
        let share = r"\\wsl.localhost\Ubuntu\home\me";
        let place = Pc::windows().place(&row(r"C:\work", Some(share)));
        assert_eq!(place, unopenable(share, Why::WslSilent));
        assert_eq!(
            place.sentence("Files"),
            r"WSL didn't answer, so Files can't read \\wsl.localhost\Ubuntu\home\me."
        );
    }

    #[test]
    fn a_wsl_tabs_mnt_directory_opens_through_its_drive_and_shows_what_was_reported() {
        let tab = row(r"C:\work", Some("/mnt/d/src/my app"));
        // No distro is needed for it, so none is asked.
        let asked = std::cell::Cell::new(false);
        let distro = || {
            asked.set(true);
            Some("Ubuntu".to_string())
        };
        let reading = Reading {
            windows: true,
            wsl: Some(&distro),
            installed: &Vec::new,
            links: &|_| false,
            is_dir: &|_| true,
        };
        assert_eq!(reading.place(&tab), open(r"D:\src\my app", "/mnt/d/src/my app"));
        assert!(!asked.get());
    }

    #[test]
    fn a_wsl_tabs_linux_directory_opens_through_its_distros_share() {
        let tab = row(r"C:\work", Some("/home/me/proj"));
        assert_eq!(
            Pc::windows().wsl(Some("Ubuntu")).installed(&["Ubuntu"]).place(&tab),
            open(r"\\wsl.localhost\Ubuntu\home\me\proj", "/home/me/proj")
        );
        // A distro WSL doesn't list is no share to open, and not the launch folder either.
        assert_eq!(
            Pc::windows().wsl(Some("Ubuntu")).installed(&["Debian"]).place(&tab),
            unopenable("/home/me/proj", Why::DistroNotInstalled)
        );
    }

    #[test]
    fn a_wsl_tab_whose_distro_cannot_be_named_is_unopenable() {
        let tab = row(r"C:\work", Some("/home/me/proj"));
        let place = Pc::windows().wsl(None).place(&tab);
        assert_eq!(place, unopenable("/home/me/proj", Why::NoDistro));
        assert_eq!(
            place.sentence("Files"),
            "Files can't tell which WSL distro /home/me/proj is in."
        );
    }

    /// Distros no PC has. Nothing below reads a share of one.
    #[cfg(windows)]
    const A: &str = "NoSuchDistro553a";
    #[cfg(windows)]
    const B: &str = "NoSuchDistro553b";
    #[cfg(windows)]
    const C: &str = "NoSuchDistro553c";

    /// A state with the WSL profile "wsl" that runs `command`, where A is both the default distro StackADE remembers and
    /// the one WSL's registry key names.
    #[cfg(windows)]
    fn wsl_state(home: &Path, command: &[&str]) -> AppState {
        let st = AppState::new("t".into(), 1, Vec::new(), home.to_path_buf(), Vec::new())
            .with_tab_path(|| None)
            .with_running_distros(Vec::new)
            .with_default_distro(|| Some(A.into()))
            .with_default_distro_now(|| Some(A.into()));
        profile_is(&st, ShellFamily::Wsl, command);
        st
    }

    /// The profile "wsl" is of `family` and runs `command` from now on.
    #[cfg(windows)]
    fn profile_is(st: &AppState, family: ShellFamily, command: &[&str]) {
        st.0.profiles.lock().unwrap().profiles = vec![Profile {
            id: "wsl".into(),
            name: "WSL".into(),
            command: command.iter().map(|word| word.to_string()).collect(),
            family,
            cwd: None,
            env: Vec::new(),
            shell_integration: true,
            terminal_theme: None,
            detected: false,
        }];
    }

    #[cfg(windows)]
    fn relaunch() -> crate::registry::Relaunch {
        crate::registry::Relaunch {
            elevated: false,
            profile_id: "wsl".into(),
            agent: None,
            cwd: r"C:\work".into(),
            mode: None,
            name: "WSL".into(),
            preset: None,
        }
    }

    /// The process `generation` of the tab `tab` starts in `distro` (None: StackADE can't tell which).
    #[cfg(windows)]
    fn starts(st: &AppState, tab: &str, generation: u64, distro: Option<&str>) {
        let distro = distro.map(String::from);
        st.tab_distros().starting(tab, generation, distro.clone());
        st.tab_distros().started(tab, generation, distro);
        st.registry().process_started(tab, generation);
    }

    /// A tab "t1" whose process started in `distro` and reported `/home/u`: its process's generation.
    #[cfg(windows)]
    fn tab_in(st: &AppState, distro: Option<&str>) -> u64 {
        let generation = st.registry().reserve("t1", relaunch());
        starts(st, "t1", generation, distro);
        st.registry().report_dir("t1", generation, "/home/u");
        generation
    }

    /// The path this PC opens for the directory the tab `tab` is in, as every reader of its place maps it. It reads
    /// nothing.
    #[cfg(windows)]
    fn opened(st: &AppState, tab: &str) -> Result<PathBuf, Why> {
        opened_for(st, &super::super::files::row_of(st, tab).unwrap())
    }

    #[cfg(windows)]
    fn opened_for(st: &AppState, row: &SessionInfo) -> Result<PathBuf, Why> {
        read_with(st, row, &Vec::new, |reading| {
            reading.local_form(row.current_dir.as_deref().unwrap())
        })
    }

    #[cfg(windows)]
    fn home_in(distro: &str) -> Result<PathBuf, Why> {
        Ok(PathBuf::from(format!(r"\\wsl.localhost\{distro}\home\u")))
    }

    /// #553: a tab's Linux directory is on the share of the distro the tab started in, though the default distro, the one
    /// StackADE remembers and the one its profile names since are others.
    #[cfg(windows)]
    #[test]
    fn a_linux_directory_is_in_the_distro_its_tab_started_in() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]);
        tab_in(&st, Some(B));
        assert_eq!(opened(&st, "t1"), home_in(B));
        profile_is(&st, ShellFamily::Wsl, &["wsl.exe", "-d", C]);
        assert_eq!(opened(&st, "t1"), home_in(B));
    }

    /// #553: the directory is the one of the process that reported it. While a Restart starts the next one, which may wait
    /// for the person's yes, the tab is still where the old one was, and a start that fails leaves it there.
    #[cfg(windows)]
    #[test]
    fn a_linux_directory_stays_in_its_process_distro_until_the_next_one_started() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]);
        tab_in(&st, Some(B));
        let (_, failed) = st.registry().begin_restart("t1", None::<SessionMode>).unwrap();
        st.tab_distros().starting("t1", failed, Some(C.into()));
        assert_eq!(opened(&st, "t1"), home_in(B), "while it starts");
        st.tab_distros().not_started("t1", failed);
        assert_eq!(opened(&st, "t1"), home_in(B), "it failed");
        let (_, next) = st.registry().begin_restart("t1", None::<SessionMode>).unwrap();
        starts(&st, "t1", next, Some(C));
        st.registry().report_dir("t1", next, "/home/u");
        assert_eq!(opened(&st, "t1"), home_in(C));
    }

    /// #553: the shell panel's shell has a distro of its own too, which the tab it becomes keeps.
    #[cfg(windows)]
    #[test]
    fn the_panels_linux_directory_is_in_the_distro_its_shell_started_in() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]);
        let generation = crate::pty::next_generation();
        starts(&st, "p", generation, Some(B));
        let at_start = || Some("/home/u".to_string());
        let project = String::new();
        (st.registry()).open_panel("p", relaunch(), project.clone(), generation, at_start);
        let mut row = row(r"C:\work", st.registry().current_dir("p").as_deref());
        row.tab_id = "p".into();
        row.profile_id = "wsl".into();
        row.generation = Some(generation);
        assert_eq!(opened_for(&st, &row), home_in(B), "in the panel");
        (st.registry()).adopt("p", relaunch(), project.clone(), generation, || None);
        assert_eq!(opened(&st, "p"), home_in(B), "as a tab");
        // One that ended in the panel, whose row can still be asked for until the panel is opened again.
        st.registry().close("p");
        (st.registry()).open_panel("p", relaunch(), project, generation, at_start);
        st.registry().mark_exited("p", generation, 0);
        assert_eq!(opened_for(&st, &row), home_in(B), "ended in the panel");
    }

    /// #553: where the distro a tab started in can't be told, its Linux directory is nowhere, never on the share of the
    /// default distro nor of the one its profile names since. Its place on a drive needs no distro.
    #[cfg(windows)]
    #[test]
    fn a_tab_whose_distro_cant_be_told_has_no_place_for_a_linux_directory() {
        use super::super::files::fake_wsl;
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]);
        let generation = tab_in(&st, None);
        for command in [&["wsl.exe"][..], &["wsl.exe", "-d", A]] {
            profile_is(&st, ShellFamily::Wsl, command);
            let tab = st.registry().row("t1").unwrap();
            // Every reader's own way in, with a WSL that lists no distro, so no share is read.
            fake_wsl::with(
                |_| None,
                || {
                    let nowhere = unopenable("/home/u", Why::NoDistro);
                    assert_eq!(place_of(&st, &tab), nowhere, "{command:?}");
                    assert_eq!(quiet_place_of(&st, &tab, &Vec::new), nowhere, "{command:?}");
                    assert_eq!(remembered_place_of(&st, &tab), nowhere, "{command:?}");
                },
            );
        }
        st.registry().report_dir("t1", generation, "/mnt/d/src");
        assert_eq!(opened(&st, "t1"), Ok(PathBuf::from(r"D:\src")));
    }

    /// #553: a directory no process of the tab put it in (a tab a saved layout brought back, a conversation's folder with
    /// no tab) is in the distro its profile names, as before, and nowhere when that names none.
    #[cfg(windows)]
    #[test]
    fn a_directory_no_process_reported_is_in_the_distro_its_profile_names() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe", "-d", C]);
        for tab in ["", "restored"] {
            let mut row = row("", Some("/home/u"));
            row.tab_id = tab.into();
            row.profile_id = "wsl".into();
            profile_is(&st, ShellFamily::Wsl, &["wsl.exe", "-d", C]);
            assert_eq!(opened_for(&st, &row), home_in(C), "{tab:?}");
            profile_is(&st, ShellFamily::Wsl, &["wsl.exe"]);
            assert_eq!(opened_for(&st, &row), Err(Why::NoDistro), "{tab:?}");
        }
    }

    /// What the agent of the tab "t1" is told of `path`.
    #[cfg(windows)]
    fn named(st: &AppState, path: &str) -> Option<String> {
        let row = super::super::files::row_of(st, "t1").unwrap();
        as_tab_names(st, &row, Path::new(path))
    }

    /// #553: an agent in a WSL tab is told a path as the distro its tab started in names it, though StackADE remembers
    /// another default. A path of another distro has no name there.
    #[cfg(windows)]
    #[test]
    fn a_path_is_named_by_the_tabs_own_distro_while_another_default_is_remembered() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]);
        tab_in(&st, Some(B));
        let file = |distro: &str| format!(r"\\wsl.localhost\{distro}\home\u\proj\login.rs");
        assert_eq!(named(&st, &file(B)).as_deref(), Some("/home/u/proj/login.rs"));
        assert_eq!(named(&st, r"C:\proj\login.rs").as_deref(), Some("/mnt/c/proj/login.rs"));
        assert_eq!(named(&st, &file(A)), None);
    }

    /// #553: so it is while StackADE remembers no default, as at the first prompt: never by a Windows spelling, which no
    /// program in a distro opens.
    #[cfg(windows)]
    #[test]
    fn a_path_is_named_by_the_tabs_own_distro_while_no_default_is_remembered() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]).with_default_distro(|| None);
        tab_in(&st, Some(B));
        let file = format!(r"\\wsl.localhost\{B}\home\u\proj\login.rs");
        assert_eq!(named(&st, &file).as_deref(), Some("/home/u/proj/login.rs"));
    }

    /// #553: in a distro that can't be told, a path on a drive has a name (every distro has it there), and one on a
    /// distro's share has none. A tab that isn't WSL is told the path as it is.
    #[cfg(windows)]
    #[test]
    fn in_a_distro_that_cant_be_told_only_a_path_on_a_drive_has_a_name() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]).with_default_distro(|| None);
        tab_in(&st, None);
        assert_eq!(named(&st, r"C:\proj\login.rs").as_deref(), Some("/mnt/c/proj/login.rs"));
        let file = format!(r"\\wsl.localhost\{A}\home\u\proj\login.rs");
        assert_eq!(named(&st, &file), None);
        profile_is(&st, ShellFamily::PowerShell, &["pwsh.exe"]);
        assert_eq!(named(&st, r"C:\proj\login.rs").as_deref(), Some(r"C:\proj\login.rs"));
    }

    /// A tab that isn't WSL has no distro, whatever the default is: Git Bash's directories go through their drive.
    #[cfg(windows)]
    #[test]
    fn a_tab_that_is_not_wsl_has_no_distro() {
        let home = tempfile::tempdir().unwrap();
        let st = wsl_state(home.path(), &["wsl.exe"]);
        profile_is(&st, ShellFamily::Posix, &["bash.exe"]);
        let generation = st.registry().reserve("t1", relaunch());
        st.registry().process_started("t1", generation);
        for (reported, opens) in [("/home/u", Err(Why::NotHere)), ("/c/dev", Ok(PathBuf::from(r"C:\dev")))] {
            st.registry().report_dir("t1", generation, reported);
            assert_eq!(opened(&st, "t1"), opens, "{reported}");
        }
    }

    /// #553: an automatic start asks whether the distro the place reads runs, not the one the profile names since: reading
    /// a stopped one's share starts it (the owner's ruling 53 on #412). A tab whose distro can't be told, or whose profile
    /// names none, is not read.
    #[cfg(windows)]
    #[test]
    fn the_distro_a_place_reaches_into_is_the_one_its_tab_started_in() {
        for (started_in, reached) in [(Some(B), Some(vec![B.to_string()])), (None, None)] {
            let home = tempfile::tempdir().unwrap();
            let st = wsl_state(home.path(), &["wsl.exe"]);
            tab_in(&st, started_in);
            let tab = st.registry().row("t1").unwrap();
            assert_eq!(distros_reached(&st, &tab), None, "{started_in:?}, none named");
            profile_is(&st, ShellFamily::Wsl, &["wsl.exe", "-d", C]);
            assert_eq!(distros_reached(&st, &tab), reached, "{started_in:?}, C named");
        }
    }

    #[test]
    fn a_path_that_steps_up_is_not_opened() {
        let tab = row(r"C:\work", Some("/mnt/c/../Windows"));
        assert_eq!(
            Pc::windows().wsl(Some("Ubuntu")).installed(&["Ubuntu"]).place(&tab),
            unopenable("/mnt/c/../Windows", Why::NotHere)
        );
        let msys = row(r"C:\work", Some("/c/../Windows"));
        assert_eq!(Pc::windows().place(&msys), unopenable("/c/../Windows", Why::NotHere));
    }

    /// Git Bash reports `/c/dev/repoB` (`stackade.bash`): the tab follows `cd` through the drive, and shows the text
    /// the shell reported.
    #[test]
    fn a_git_bash_directory_opens_through_its_drive() {
        for (reported, opened) in [("/c/dev/repoB", r"C:\dev\repoB"), ("/d", r"D:\"), ("/D/x y", r"D:\x y")] {
            let tab = row(r"C:\work", Some(reported));
            assert_eq!(Pc::windows().place(&tab), open(opened, reported), "{reported}");
        }
    }

    /// #677: Git Bash and WSL spell the launch folder `C:\work` their own way. When it is gone, it is named once.
    #[test]
    fn a_gone_launch_folder_in_a_shells_own_spelling_is_named_once() {
        for reported in ["/c/work", "/C/Work", "/mnt/c/work"] {
            let tab = row(r"C:\work", Some(reported));
            let pc = if reported.starts_with("/mnt/") {
                Pc::windows().wsl(None)
            } else {
                Pc::windows()
            };
            let place = pc.folders(&[]).place(&tab);
            assert_eq!(place, unopenable(reported, Why::Gone), "{reported}");
            assert_eq!(place.sentence("Files"), format!("{reported} no longer exists."));
        }
    }

    /// #677: two Linux folders whose names differ in case alone are two folders, so both are named.
    #[test]
    fn two_gone_linux_folders_that_differ_in_case_are_both_named() {
        let mut pc = Pc::windows().folders(&[]);
        pc.windows = false;
        let place = pc.place(&row("/home/me/App", Some("/home/me/app")));
        assert_eq!(place, unopenable("/home/me/app", Why::GoneWithLaunch));
    }

    /// #677: a reported directory is the launch directory as the window's `namesDir` has it (`src/features/pane/dirs.ts`):
    /// a Linux path letter for letter, a Windows one in any case and with either separator, and a drive's as a Git Bash or
    /// WSL shell spells it. By its text alone: none of these is on this PC.
    #[test]
    fn a_reported_directory_is_the_launch_one_as_its_file_system_compares_them() {
        for (reported, launch, same) in [
            ("/home/me/app", "/home/me/app", true),
            ("/home/me/app", "/home/me/App", false),
            ("/mnt/c/work", "/mnt/c/Work", false),
            (r"c:\WORK", r"C:\work", true),
            ("C:/work/", r"C:\work", true),
            (r"C:\", "c:/", true),
            (r"C:\work", r"C:\work2", false),
            ("//Server/share/x", r"\\server\share\x\", true),
            ("/c/Work", r"C:\work", true),
            ("/mnt/c/Work/", "c:/work", true),
            ("/c", r"C:\", true),
            ("/c/work/src", r"C:\work", false),
            ("/d/work", r"C:\work", false),
            ("/c/other/../work", r"C:\work", false),
            ("/home/me", r"C:\home\me", false),
            // A network path, whatever it would be with one slash less.
            ("//c/work", r"C:\work", false),
            ("/tmp", "", false),
        ] {
            assert_eq!(is_launch_dir(reported, launch), same, "{reported} and {launch}");
        }
    }

    /// A Git Bash path with no drive (`/usr/bin`, `/tmp`) is on no disk this PC opens, and the tab is not moved to its
    /// launch folder: it is said.
    #[test]
    fn another_msys_path_in_a_non_wsl_tab_is_unopenable_with_a_sentence() {
        for reported in ["/usr/bin", "/tmp", "/home/me", "/cc/x"] {
            let tab = row(r"C:\work", Some(reported));
            let place = Pc::windows().place(&tab);
            assert_eq!(place, unopenable(reported, Why::NotHere), "{reported}");
            assert_eq!(
                place.sentence("Changes"),
                format!("StackADE can't tell where {reported} is on this PC, so Changes can't open it.")
            );
        }
    }

    #[test]
    fn a_relative_directory_is_unopenable() {
        let tab = row(r"C:\work", Some("src/lib"));
        assert_eq!(Pc::windows().place(&tab), unopenable("src/lib", Why::NotHere));
    }

    /// Off Windows a `/…` path is a local path as it was before: no WSL or Git Bash mapping applies.
    #[test]
    fn off_windows_a_slash_path_is_local() {
        let mut pc = Pc::windows();
        pc.windows = false;
        let tab = row("/home/me", Some("/home/me/proj"));
        assert_eq!(pc.place(&tab), open("/home/me/proj", "/home/me/proj"));
        let tab = row("/home/me", Some("/c/dev"));
        assert_eq!(pc.place(&tab), open("/c/dev", "/c/dev"));
    }

    /// Finding 4: a launch folder that is not a folder is not opened as one, so no reader walks up to an ancestor.
    #[test]
    fn a_launch_folder_that_is_gone_is_unopenable_and_not_open() {
        let tab = row(r"C:\work\gone", None);
        assert_eq!(
            Pc::windows().folders(&[r"C:\work"]).place(&tab),
            unopenable(r"C:\work\gone", Why::Gone)
        );
    }

    #[test]
    fn a_launch_folder_on_a_share_is_unopenable() {
        let tab = row(r"\\192.0.2.1\share", None);
        assert_eq!(
            Pc::windows().place(&tab),
            unopenable(r"\\192.0.2.1\share", Why::Network)
        );
    }

    /// Story 33: a tab on another machine over SSH has no folder on this PC, whatever its current directory (the local
    /// shell's, from before `ssh`) or its remote one says. Every panel says where it is instead.
    #[test]
    fn a_tab_on_another_machine_over_ssh_has_no_local_folder() {
        use stackade_protocol::api::{SshInfo, SshTarget};
        let on = |target: Option<SshTarget>, directory: Option<&str>| SessionInfo {
            ssh: Some(SshInfo {
                target,
                directory: directory.map(str::to_string),
            }),
            ..row(r"C:\work", Some(r"C:\work\src"))
        };
        let target = |user: Option<&str>, host: &str| SshTarget {
            user: user.map(str::to_string),
            host: host.into(),
            port: Some(22),
        };
        let place = Pc::windows().place(&on(Some(target(Some("me"), "192.0.2.20")), Some("/srv/app")));
        assert_eq!(place, unopenable("me@192.0.2.20", Why::Remote));
        assert_eq!(
            place.sentence("Files"),
            "This terminal is on me@192.0.2.20 over SSH, so Files doesn't show its files."
        );
        assert_eq!(
            Pc::windows().place(&on(Some(target(None, "box")), None)),
            unopenable("box", Why::Remote)
        );
        let unknown = Pc::windows().place(&on(None, None));
        assert_eq!(unknown, unopenable("another machine", Why::Remote));
        assert_eq!(
            unknown.sentence("Changes"),
            "This terminal is on another machine over SSH, so Changes doesn't show its files."
        );
    }

    #[test]
    fn the_sentence_of_a_place_with_no_folder_to_read_is_one_plain_line() {
        assert_eq!(Place::Nowhere.sentence("Files"), NO_FOLDER);
        assert_eq!(open("C:/x", "C:/x").sentence("Files"), NO_FOLDER);
    }
}
