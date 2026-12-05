//! Which paths the config service may write. Only the user's home folder, a project folder,
//! `<marshell home>/agents`, `<marshell home>/instructions` and the agent folders of a WSL distro whose home was looked up are open.
//! Managed and organization paths are always refused, and so is the rest of the Marshell home.
//! The folder a CLI's home variable names is open too, unless it holds the user profile or Marshell's home: such a
//! variable opens nothing, and the refusal names it. Elevation is never run.

use crate::projects::{canonical, is_inside, same_path};
use std::path::{Component, Path, PathBuf};

/// File names an organization uses to manage a CLI. They are refused wherever they are.
pub const MANAGED_NAMES: [&str; 3] = ["managed-settings.json", "managed-mcp.json", "managed_config.toml"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotAbsolute,
    Managed,
    OutsideAllowed,
    MarshellOwn,
    /// A dev build's fence (`DevFence`): the path is one of the real CLI configs.
    DevBuild,
}

/// What a dev build (`pnpm tauri dev`) may not write, so a dev run never points an installed Marshell's hooks at
/// itself (#307). The app says it is a dev build when it starts the core (`CoreConfig::dev_build`); nothing in the
/// core reads `cfg(debug_assertions)`, because tests are debug builds too.
///
/// Fenced, the real profile is closed: a path in it is refused (`Refusal::DevBuild`) unless a folder the guard opens
/// that is narrower than the profile holds it (a project, Marshell's `agents` and `instructions`, a CLI's home
/// variable) or a scratch variable names it (`scratch_profile`, `claude_settings`). A path is refused when any name it
/// goes by is: as asked, after each link along it, and where it lands, so a link neither hides a real CLI folder nor
/// leads into one.
///
/// The CLI home variables are scratch homes only beside a scratch `MARSHELL_HOME` (`paths::scratch_home`), as a live
/// check sets them all. On a plain dev run they name the person's real configs (a permanently set
/// `CODEX_HOME=D:\codex`), so they open nothing and what they name is refused (`real_named`): the owner's ruling,
/// 2026-12-05.
///
/// With no profile at all (the OS reports none and `USERPROFILE` is unset) nothing tells a real CLI config from another
/// folder, so the fence fails closed and refuses every write (#323's review).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevFence {
    /// The real user profile: the folder the OS reports (`dirs::home_dir`), which `USERPROFILE` doesn't move. None when
    /// there is none: then every write is refused.
    pub profile: Option<PathBuf>,
    /// `USERPROFILE` (`HOME` elsewhere) when it names another folder than the real profile: a live check's scratch
    /// profile, where the adapters find every CLI's `~` folders.
    pub scratch_profile: Option<PathBuf>,
    /// `MARSHELL_CLAUDE_SETTINGS`: a scratch Claude Code settings file.
    pub claude_settings: Option<PathBuf>,
    /// On a plain dev run: what the CLI home variables name, refused wherever it is. Each CLI's folder under a
    /// `USERPROFILE` (`HOME`) that isn't the real profile, the `MARSHELL_CLAUDE_SETTINGS` file, and the folder each of
    /// `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME` and `QWEN_HOME` names. Empty beside a scratch home.
    pub real_named: Vec<PathBuf>,
}

impl DevFence {
    /// The fence of this process: the profile the OS reports, and the variables as they are set. `scratch`
    /// (`paths::scratch_home`) says whether they are a live check's scratch homes.
    pub fn from_env(scratch: bool) -> Self {
        Self::from_parts(&|k| std::env::var(k).ok(), dirs::home_dir(), scratch)
    }

    /// `from_env` with the variables and the OS's profile passed in. A blank variable is unset, and a `USERPROFILE`
    /// (`HOME` elsewhere) that is the real profile is no scratch one. With no profile from the OS, `USERPROFILE` is
    /// the real profile; with neither there is no profile, and the fence refuses every write (`profile` None).
    /// Without `scratch`, the variables open nothing and what they name goes to `real_named`.
    pub fn from_parts(env: &dyn Fn(&str) -> Option<String>, os_profile: Option<PathBuf>, scratch: bool) -> Self {
        let named = |name: &str| {
            env(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let user = named(if cfg!(windows) { "USERPROFILE" } else { "HOME" });
        let claude_settings = named("MARSHELL_CLAUDE_SETTINGS");
        let (profile, scratch_profile) = match os_profile {
            Some(profile) => {
                let scratch = user.filter(|u| !same_path(&u.to_string_lossy(), &profile.to_string_lossy()));
                (profile, scratch)
            }
            None => match user {
                Some(user) => (user, None),
                // Fails closed: with no profile, the fence refuses every write.
                None => {
                    return Self {
                        profile: None,
                        scratch_profile: None,
                        claude_settings: None,
                        real_named: Vec::new(),
                    };
                }
            },
        };
        if scratch {
            return Self {
                profile: Some(profile),
                scratch_profile,
                claude_settings,
                real_named: Vec::new(),
            };
        }
        let mut real_named: Vec<PathBuf> = claude_settings.into_iter().collect();
        if let Some(user) = &scratch_profile {
            real_named.extend(REAL_CLI_NAMES.map(|name| user.join(name)));
        }
        real_named.extend(named_homes(env, &profile).into_iter().filter_map(|(_, folder)| folder));
        real_named.retain(|path| path.is_absolute());
        Self {
            profile: Some(profile),
            scratch_profile: None,
            claude_settings: None,
            real_named,
        }
    }
}

/// The CLIs' own folders and files in the real profile, which a dev build refuses even where a project or a variable
/// opens them: a variable that names one (`CODEX_HOME=~/.codex`) names the real config, not a scratch one.
const REAL_CLI_NAMES: [&str; 7] = [
    ".claude",
    ".claude.json",
    ".codex",
    ".gemini",
    ".qwen",
    ".copilot",
    ".agents",
];

/// A fence as the guard keeps it: each path both as given and resolved (`both_names`), so a link at either end is seen.
#[derive(Debug, Clone)]
struct Fence {
    /// The real profile.
    profiles: Vec<PathBuf>,
    /// Refused wherever a write reaches them: the real CLI folders in the profile (`REAL_CLI_NAMES`), and on a plain
    /// dev run what the CLI home variables name (`DevFence::real_named`).
    closed: Vec<PathBuf>,
    /// The distro homes `with_distro_homes` was given and didn't open, as `Guard::distro_homes` holds them: their
    /// agent folders are refused as the real CLI configs they are, wherever the home is.
    distros: Vec<(String, String)>,
    /// There was no profile (`DevFence::profile` None): every write is refused.
    shut: bool,
}

/// How many links `spellings` follows, one after another, before it stops: Windows itself gives up after 63.
const MAX_LINKS: usize = 63;

/// `path` by its text, tidied, and where it really is (`canonical`), each once.
fn both_names(path: &Path) -> Vec<PathBuf> {
    let given = PathBuf::from(tidy_text(path));
    let real = canonical(path);
    if same_path(&given.to_string_lossy(), &real.to_string_lossy()) {
        vec![given]
    } else {
        vec![given, real]
    }
}

/// Whether `a` and `b` are one folder by any spelling Windows opens alike (`os_spelling`), compared as `same_path` does
/// (case, a trailing separator), as written or where each really is (`canonical`), so a link to a folder is that folder.
pub(crate) fn same_folder(a: &Path, b: &Path) -> bool {
    let names = |path: &Path| {
        let spelt = os_spelling(path);
        let real = canonical(&spelt);
        [spelt, real]
    };
    let (a, b) = (names(a), names(b));
    a.iter()
        .any(|x| b.iter().any(|y| same_path(&x.to_string_lossy(), &y.to_string_lossy())))
}

/// `path` as the OS reads its text when it opens it: the `\\?\`, `\\?\UNC\` and `\\.\` forms as plain ones, every
/// separator `\` on Windows, `.` parts dropped, and on Windows each part's trailing dots and spaces dropped.
fn os_spelling(path: &Path) -> PathBuf {
    let path = plain(path);
    let text = path.to_string_lossy();
    let path = match text.strip_prefix(r"\\.\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => path.clone(),
    };
    let tidy = PathBuf::from(tidy_text(&path));
    if !cfg!(windows) {
        return tidy;
    }
    tidy.components()
        .filter_map(|part| match part {
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let name = name.trim_end_matches(['.', ' ']);
                (!name.is_empty()).then(|| std::ffi::OsString::from(name))
            }
            other => Some(other.as_os_str().to_os_string()),
        })
        .collect()
}

/// `\\?\C:\x` as `C:\x`, and `\\?\UNC\server\share\x` as `\\server\share\x`: what `read_link` gives for a junction.
fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => unverbatim(path),
    }
}

/// Every name a write to `path` goes by: `path` as asked, then the path once the first link along it is followed, and
/// so on, one link at a time. A link that can't be read ends the walk; `check` still tests where the path lands.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let mut names = vec![PathBuf::from(tidy_text(path))];
    for _ in 0..MAX_LINKS {
        let Some(next) = names.last().and_then(|last| follow_first_link(last)) else {
            break;
        };
        names.push(next);
    }
    names
}

/// `path` with its first link (a symbolic link or a junction) replaced by where it points, or None when no folder or
/// file along it is a link.
fn follow_first_link(path: &Path) -> Option<PathBuf> {
    let mut prefix = PathBuf::new();
    let mut parts = path.components();
    while let Some(part) = parts.next() {
        prefix.push(part);
        // A drive or a share is no link, and `C:` alone would name the drive's current folder.
        if !matches!(part, Component::Normal(_)) {
            continue;
        }
        let is_link = std::fs::symlink_metadata(&prefix).is_ok_and(|meta| meta.file_type().is_symlink());
        if is_link {
            let target = std::fs::read_link(&prefix).ok()?;
            let target = if target.is_absolute() {
                plain(&target)
            } else {
                prefix.parent()?.join(target)
            };
            return Some(PathBuf::from(tidy_text(&target.join(parts.as_path()))));
        }
    }
    None
}

/// Whether `path` is in an agent folder of a WSL distro's usual home (`/home/<name>`, `/root`, or the distro's root),
/// by the path's text alone, in any distro: a dev build refuses them whether or not the distro's home was looked up.
/// The folder names are the profile's (`REAL_CLI_NAMES`), which hold every one of `DISTRO_AGENT_FOLDERS`.
fn in_a_distro_home_cli_folder(path: &Path) -> bool {
    let path = unverbatim(path);
    let Some(linux) = crate::wsl::share_to_linux(&path) else {
        return false;
    };
    let parts: Vec<&str> = linux.split('/').filter(|part| !part.is_empty()).collect();
    let folder = match parts.as_slice() {
        ["home", _, folder, ..] | ["root", folder, ..] => *folder,
        [folder, ..] => *folder,
        [] => return false,
    };
    REAL_CLI_NAMES.contains(&folder)
}

/// The folders of a WSL distro's home that hold the agent CLIs' settings: nothing else in the distro is open.
const DISTRO_AGENT_FOLDERS: [&str; 5] = [".claude", ".codex", ".gemini", ".qwen", ".copilot"];

/// A WSL distro whose home Marshell has looked up (through `wsl.exe`), as the config service records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DistroHome {
    pub distro: String,
    /// The home as a Windows path, such as `\\wsl.localhost\Ubuntu\home\me`.
    pub home: PathBuf,
    /// A test pinned this home, and it is a plain folder rather than the distro's share.
    pub pinned: bool,
}

#[derive(Clone)]
pub struct Guard {
    allowed: Vec<PathBuf>,
    /// `allowed` as given, tidied but not resolved: a dev build's fence opens a project that is a link by the name it
    /// was added under (`fence_closes`).
    allowed_given: Vec<PathBuf>,
    /// Each opened distro with its home as the distro's own Linux path: its agent folders are open, by that spelling.
    distro_homes: Vec<(String, String)>,
    /// Each project folder in a distro that was not running when the guard was built: the distro and the folder's Linux
    /// path. The folder is matched by that text and never resolved, because resolving it would start the distro.
    unread: Vec<(String, String)>,
    denied: Vec<PathBuf>,
    marshell_home: PathBuf,
    /// The home variables refused for naming a folder that holds the profile or Marshell's home. They open nothing;
    /// they are kept so a refusal can name the variable (`wide_home_of`).
    wide: Vec<WideHome>,
    /// Set in a dev build (`fenced`).
    fence: Option<Fence>,
}

impl Guard {
    pub fn new(allowed: Vec<PathBuf>, denied: Vec<PathBuf>, marshell_home: PathBuf) -> Self {
        Self {
            allowed: allowed.iter().map(|p| canonical(p)).collect(),
            allowed_given: allowed.iter().map(|p| PathBuf::from(tidy_text(p))).collect(),
            distro_homes: Vec::new(),
            unread: Vec::new(),
            denied: denied.iter().map(|p| canonical(p)).collect(),
            marshell_home: canonical(&marshell_home),
            wide: Vec::new(),
            fence: None,
        }
    }

    /// The guard of a dev build: `fence`'s profile is closed but for what it says (`DevFence`). A scratch path opens
    /// nothing when it is relative, has a `..` part, is off the PC's drives (as written or where it really is, as for
    /// a home variable), is a drive's root, or is the real profile or holds it.
    pub fn fenced(mut self, fence: DevFence) -> Self {
        // No profile: the fence fails closed.
        let Some(real_profile) = fence.profile else {
            self.fence = Some(Fence {
                profiles: Vec::new(),
                closed: Vec::new(),
                distros: Vec::new(),
                shut: true,
            });
            return self;
        };
        let profile = canonical(&real_profile);
        let profile_text = profile.to_string_lossy().into_owned();
        let scratch: Vec<PathBuf> = [fence.scratch_profile, fence.claude_settings]
            .into_iter()
            .flatten()
            .filter(|p| p.is_absolute() && !p.components().any(|c| c == Component::ParentDir) && on_a_drive(p))
            .map(|p| canonical(&p))
            .filter(|p| on_a_drive(p))
            .filter(|p| !crate::projects::is_root(p) && !is_inside(&profile_text, &p.to_string_lossy()))
            .collect();
        self.allowed_given.extend(scratch.iter().cloned());
        self.allowed.extend(scratch);
        let profiles = both_names(&real_profile);
        let mut closed: Vec<PathBuf> = profiles
            .iter()
            .flat_map(|profile| REAL_CLI_NAMES.map(|name| profile.join(name)))
            .flat_map(|folder| both_names(&folder))
            .collect();
        closed.extend(fence.real_named.iter().flat_map(|path| both_names(path)));
        // A closed folder named by a share (`CODEX_HOME=\\localhost\D$\codex`) is closed by its drive's spelling too.
        let spelt: Vec<PathBuf> = closed.iter().filter_map(|folder| drive_spelling(folder)).collect();
        closed.extend(spelt);
        self.fence = Some(Fence {
            profiles,
            closed,
            distros: Vec::new(),
            shut: false,
        });
        self
    }

    /// Whether a dev build's fence refuses a write to `asked`, which lands at `resolved`: whether it closes any name
    /// the write goes by (`spellings`), so a link neither hides a real CLI folder nor leads into one.
    fn fence_refuses(&self, asked: &Path, resolved: &Path) -> bool {
        let Some(fence) = &self.fence else {
            return false;
        };
        if fence.shut {
            return true;
        }
        let mut names = spellings(asked);
        names.push(resolved.to_path_buf());
        names.iter().any(|name| self.fence_closes(fence, name))
    }

    /// Whether the fence closes `path`, by its text: an agent folder of a distro's home (`in_a_distro_home_cli_folder`,
    /// or a home it didn't open), a path off the PC's drives that names no drive's folder (`off_the_drives`), or, by
    /// the path as written or as its drive spells it (`drive_spelling`), one of the closed folders (`Fence::closed`)
    /// or another path in the real profile that no folder narrower than the profile opens.
    fn fence_closes(&self, fence: &Fence, path: &Path) -> bool {
        if in_a_distro_home_cli_folder(path) || fence.distros.iter().any(|(d, home)| in_agent_folder(d, home, path)) {
            return true;
        }
        if off_the_drives(path) {
            return true;
        }
        let names: Vec<PathBuf> = std::iter::once(path.to_path_buf())
            .chain(drive_spelling(path))
            .collect();
        if names
            .iter()
            .any(|name| fence.closed.iter().any(|folder| text_inside(name, folder)))
        {
            return true;
        }
        let in_profile = |name: &PathBuf| fence.profiles.iter().any(|profile| text_inside(name, profile));
        if !names.iter().any(in_profile) {
            return false;
        }
        let narrower = |open: &PathBuf| !fence.profiles.iter().any(|profile| text_inside(profile, open));
        let opens = self.open_folders();
        // Each name in the profile must be opened, so the drive spelling of a share can't hide behind the share's.
        names.iter().filter(|name| in_profile(name)).any(|name| {
            !opens
                .iter()
                .filter(|open| narrower(open))
                .any(|open| text_inside(name, open))
        })
    }

    /// The folders the guard opens, by every name the fence reads them by: as given, resolved, and as their drive
    /// spells them (`drive_spelling`), so a WSL project at `/mnt/c/Users/me/app` opens `C:\Users\me\app` as it opens
    /// itself. A project in a distro that isn't running counts by its share's spelling.
    fn open_folders(&self) -> Vec<PathBuf> {
        let unread = self
            .unread
            .iter()
            .filter_map(|(distro, linux)| crate::wsl::to_windows(distro, linux));
        let opens: Vec<PathBuf> = self
            .allowed
            .iter()
            .chain(&self.allowed_given)
            .cloned()
            .chain(unread)
            .collect();
        let spelt: Vec<PathBuf> = opens.iter().filter_map(|open| drive_spelling(open)).collect();
        opens.into_iter().chain(spelt).collect()
    }

    /// Allowed: the user's home (`dirs::home_dir`), every folder in `projects.json`, `<home>/agents` and `<home>/instructions`.
    /// A drive root in `projects.json` is skipped, also when it is spelt `C:\x\..` or reached through
    /// a link: it would open the whole drive.
    /// Also allowed: the folder each CLI's home variable names (`agent_homes`), except a folder that holds the user
    /// profile or Marshell's home: it opens nothing, and a refusal under it names the variable (`wide_home_of`).
    /// A project in a WSL distro that is not running is not read: it does not enter `allowed` (resolving it would start
    /// the distro) and is matched by its text instead (`with_unread`).
    /// Denied: `denied_for_os()`. The project list is read once, here.
    pub fn for_home(home: &Path) -> Self {
        Self::for_home_with(home, &crate::wsl::running_recent)
    }

    /// `for_home`, with the list of running WSL distros passed in, so a test can say which distros run.
    pub fn for_home_with(home: &Path, running: &dyn Fn() -> Vec<String>) -> Self {
        let mut allowed: Vec<PathBuf> = dirs::home_dir().into_iter().collect();
        let mut unread = Vec::new();
        for listed in crate::projects::entries(home, running) {
            let path = PathBuf::from(listed.info.path);
            if !listed.read {
                unread.push(path);
            } else if !crate::projects::is_root(&canonical(&path)) {
                allowed.push(path);
            }
        }
        allowed.push(home.join("agents"));
        allowed.push(home.join("instructions"));
        let homes = agent_homes(&|k| std::env::var(k).ok(), home);
        allowed.extend(homes.open);
        Self::new(allowed, denied_for_os(), home.to_path_buf())
            .with_wide_homes(homes.wide)
            .with_unread(&unread)
    }

    /// Also opens each of these project folders, all of them in a distro that is not running, by the text of the path
    /// alone: the distro and the Linux path, so `\\wsl$\ubuntu\x` and `\\wsl.localhost\Ubuntu\x` are one folder. Nothing
    /// is read from the disk. A folder that is not under a distro's share, or is the share's root (it would open the
    /// whole distro), opens nothing.
    pub fn with_unread(mut self, folders: &[PathBuf]) -> Self {
        for folder in folders {
            let folder = unverbatim(folder);
            let Some(distro) = folder.to_str().and_then(crate::wsl::share_distro) else {
                continue;
            };
            let Some(linux) = crate::wsl::share_to_linux(&folder) else {
                continue;
            };
            if linux != "/" {
                self.unread.push((distro.to_string(), linux));
            }
        }
        self
    }

    /// Whether `path` is one of the unread folders or below one, by text. The Linux path is compared with case, and what
    /// follows the folder must start at a `/`, so `/home/me2` is not in `/home/me`.
    fn in_unread(&self, path: &Path) -> bool {
        self.unread.iter().any(|(distro, folder)| {
            linux_in_share(distro, path).is_some_and(|linux| {
                linux == *folder
                    || linux
                        .strip_prefix(folder.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
            })
        })
    }

    /// Records the home variables the guard refused for being wide, so `wide_home_of` can name them. They open nothing.
    pub fn with_wide_homes(mut self, wide: Vec<WideHome>) -> Self {
        self.wide = wide;
        self
    }

    /// The refused home variable whose folder `path` is in, if any. None for a path inside an allowed folder (as
    /// `check` tests it, on the path as written), so a path the guard opens never blames a variable. Otherwise the
    /// first wide home that holds the path by its text, or by where the path really is, so a file that doesn't exist
    /// yet under a link to the wide folder is still found.
    pub fn wide_home_of(&self, path: &Path) -> Option<&WideHome> {
        let text = path.to_string_lossy();
        // A folder in an unread distro is tested first, by text: testing `allowed` resolves the path itself.
        if self.in_unread(path) || self.allowed.iter().any(|a| is_inside(&text, &a.to_string_lossy())) {
            return None;
        }
        let resolved = resolve(path).ok();
        self.wide.iter().find(|wide| {
            text_inside(path, &wide.folder)
                || resolved
                    .as_ref()
                    .is_some_and(|r| is_inside(&r.to_string_lossy(), &wide.folder.to_string_lossy()))
        })
    }

    /// Also opens `.claude`, `.codex`, `.gemini`, `.qwen` and `.copilot` in each of these distro homes, and nothing else in the distro.
    /// A home that is not under its own distro's share (`\\wsl.localhost\<distro>` or `\\wsl$\<distro>`) opens
    /// nothing, except a pinned one, which a test says is a plain folder.
    /// Fenced (a dev build), a home in a distro opens nothing either, and its agent folders are refused (`DevFence`).
    pub fn with_distro_homes(mut self, homes: &[DistroHome]) -> Self {
        for home in homes {
            if home.pinned {
                let folders = DISTRO_AGENT_FOLDERS.map(|folder| canonical(&home.home.join(folder)));
                self.allowed_given.extend(folders.iter().cloned());
                self.allowed.extend(folders);
            } else if let Some(linux) = linux_in_share(&home.distro, &home.home) {
                match &mut self.fence {
                    Some(fence) => fence.distros.push((home.distro.clone(), linux)),
                    None => self.distro_homes.push((home.distro.clone(), linux)),
                }
            }
        }
        self
    }

    /// The resolved path (links resolved) when the service may write it. A path with a `..` part is
    /// refused as `NotAbsolute` before anything is resolved: Win32 folds `..` by the path text before
    /// it opens a file, and a physical walk can't match that once a folder is missing or a link is
    /// involved, so the guard and the write could name different files.
    pub fn check(&self, path: &Path) -> Result<PathBuf, Refusal> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Refusal::NotAbsolute);
        }
        let resolved = resolve(path)?;
        let text = resolved.to_string_lossy();
        let opened = ["agents", "instructions"]
            .iter()
            .any(|folder| is_inside(&text, &self.marshell_home.join(folder).to_string_lossy()));
        if is_inside(&text, &self.marshell_home.to_string_lossy()) && !opened {
            return Err(Refusal::MarshellOwn);
        }
        let in_denied = self.denied.iter().any(|d| is_inside(&text, &d.to_string_lossy()));
        if in_denied || resolved.file_name().is_some_and(is_managed_name) {
            return Err(Refusal::Managed);
        }
        if self.fence_refuses(path, &resolved) {
            return Err(Refusal::DevBuild);
        }
        let in_allowed =
            self.in_unread(&resolved) || self.allowed.iter().any(|a| is_inside(&text, &a.to_string_lossy()));
        if in_allowed
            || self
                .distro_homes
                .iter()
                .any(|(d, home)| in_agent_folder(d, home, &resolved))
        {
            Ok(resolved)
        } else {
            Err(Refusal::OutsideAllowed)
        }
    }
}

/// What the folder of a refused home variable holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Holds {
    Profile,
    MarshellHome,
}

/// A home variable that opens nothing because its folder holds the user profile or Marshell's home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WideHome {
    pub variable: &'static str,
    /// The folder as the variable spells it (after the CLI adapter's own reading, so Qwen Code's `~` is expanded).
    pub folder: PathBuf,
    pub holds: Holds,
}

/// The folders the home variables open, and the variables refused for being wide.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AgentHomes {
    pub open: Vec<PathBuf>,
    pub wide: Vec<WideHome>,
}

/// The folder each of `COPILOT_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `QWEN_HOME` names, for a CLI whose home its
/// variable moves, as `agent_homes` gives them, with no Marshell home to protect. See `agent_homes` for the rule.
pub fn moved_agent_homes(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    moved_agent_homes_as(env, &canonical)
}

/// `moved_agent_homes`, with the lookup of where a folder really is passed in, so a test can stand in for a mapped
/// drive or a link.
fn moved_agent_homes_as(env: &dyn Fn(&str) -> Option<String>, resolve: &dyn Fn(&Path) -> PathBuf) -> Vec<PathBuf> {
    agent_homes_as(env, resolve, &profiles_of(env), None).open
}

/// The folder each of `COPILOT_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `QWEN_HOME` names, for a CLI whose home its
/// variable moves. A variable counts only when it is set, not blank, absolute and free of `..`; one that fails adds
/// nothing and the others still count. The value is read by the CLI's own adapter code, so the guard opens the folder
/// the adapter writes to and no other. A `~` form of `QWEN_HOME` is read against the user's home, and with no known
/// home it stays relative and adds nothing. On Windows the folder must be on a drive of the PC: a network share adds
/// nothing, and neither does a WSL distro's share, whose agent folders have their own rule (`with_distro_homes`). That
/// holds for the path as it is written and for where it really is, so a drive letter mapped to a share and a link that
/// leads into one add nothing either.
///
/// A folder that holds the user profile (both spellings: `dirs::home_dir` and `USERPROFILE`, or `HOME` elsewhere) or
/// Marshell's home opens nothing and is recorded in `wide`, so a refusal can name the variable. The profile itself
/// and the folders inside it are not wide: the guard opens the profile anyway. A drive root adds nothing, and is
/// recorded only when it holds the profile or Marshell's home.
pub fn agent_homes(env: &dyn Fn(&str) -> Option<String>, marshell_home: &Path) -> AgentHomes {
    agent_homes_as(env, &canonical, &profiles_of(env), Some(marshell_home))
}

/// Both spellings of the user profile, each once: where the OS says it is, and what the CLI adapters read.
fn profiles_of(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    let named = env(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let mut profiles: Vec<PathBuf> = Vec::new();
    for profile in dirs::home_dir().into_iter().chain(named) {
        let text = profile.to_string_lossy();
        if !profiles.iter().any(|p| same_path(&p.to_string_lossy(), &text)) {
            profiles.push(profile);
        }
    }
    profiles
}

/// `agent_homes`, with the lookup of where a folder really is and the profiles passed in, so a test can stand in for a
/// mapped drive, a link or a profile on another drive.
fn agent_homes_as(
    env: &dyn Fn(&str) -> Option<String>,
    resolve: &dyn Fn(&Path) -> PathBuf,
    profiles: &[PathBuf],
    marshell_home: Option<&Path>,
) -> AgentHomes {
    let user_home = dirs::home_dir().unwrap_or_default();
    let mut homes = AgentHomes::default();
    for (variable, folder) in named_homes(env, &user_home) {
        let Some(folder) = folder else { continue };
        let real = resolve(&folder);
        let usable = folder.is_absolute()
            && on_a_drive(&folder)
            && on_a_drive(&real)
            && !folder.components().any(|c| c == Component::ParentDir);
        if !usable {
            continue;
        }
        // 2 comes first: one spelling of the profile can hold the other (a `USERPROFILE` above the profile the OS
        // reports), and a folder that holds a profile is wide whatever else it is.
        let holds = if profiles.iter().any(|p| holds_folder(&folder, resolve, p)) {
            Some(Holds::Profile)
        } else if profiles.iter().any(|p| is_folder(&folder, resolve, p)) {
            // 1. The profile itself adds nothing and stays open: the guard opens the whole profile whatever a
            // variable says.
            None
        } else if marshell_home.is_some_and(|m| holds_folder(&folder, resolve, m)) {
            // 3.
            Some(Holds::MarshellHome)
        } else {
            None
        };
        match holds {
            Some(holds) => homes.wide.push(WideHome {
                variable,
                folder,
                holds,
            }),
            // 4. A drive root adds nothing.
            None if crate::projects::is_root(&real) => {}
            None => homes.open.push(folder),
        }
    }
    homes
}

/// The folder each of `COPILOT_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `QWEN_HOME` names when it is set and not
/// blank, read by the CLI's own adapter code, with `user_home` for Qwen Code's `~`: the folder that CLI writes to.
fn named_homes(env: &dyn Fn(&str) -> Option<String>, user_home: &Path) -> [(&'static str, Option<PathBuf>); 4] {
    use crate::agents::{codex, copilot, qwen, skill};
    let user_home = user_home.to_path_buf();
    let set = |name: &str| env(name).is_some_and(|v| !v.trim().is_empty());
    [
        (
            "COPILOT_HOME",
            set("COPILOT_HOME").then(|| copilot::home(env, &user_home)),
        ),
        (
            "CLAUDE_CONFIG_DIR",
            set("CLAUDE_CONFIG_DIR")
                .then(|| skill::skill_path("claude", env, &user_home))
                .flatten()
                // `<dir>/skills/marshell/SKILL.md`: three levels up is the folder itself.
                .and_then(|file| file.ancestors().nth(3).map(Path::to_path_buf)),
        ),
        (
            "CODEX_HOME",
            set("CODEX_HOME")
                .then(|| {
                    codex::hooks::hooks_path(env, &user_home)
                        .parent()
                        .map(Path::to_path_buf)
                })
                .flatten(),
        ),
        ("QWEN_HOME", set("QWEN_HOME").then(|| qwen::home(env, &user_home))),
    ]
}

/// The path text with `.` and `..` folded and every separator spelt `\` on Windows, without touching the disk.
fn tidy_text(path: &Path) -> String {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Whether `path` is `folder` or in it by the text of the two alone, which `projects::is_inside` is when neither side is
/// on the disk: trailing separators are dropped, case is folded on Windows, and what follows the folder's text is a
/// separator (`task-2` is not in `task`). Nothing is resolved, so it holds for a folder that is a link or is gone.
fn text_inside(path: &Path, folder: &Path) -> bool {
    let fold = |text: String| if cfg!(windows) { text.to_ascii_lowercase() } else { text };
    let (path, folder) = (fold(tidy_text(path)), fold(tidy_text(folder)));
    if same_path(&path, &folder) {
        return true;
    }
    path.strip_prefix(folder.trim_end_matches(['/', '\\']))
        .is_some_and(|rest| rest.starts_with(['/', '\\']))
}

/// Whether `folder` is the folder `other`: the same text, or the same text once `folder` is resolved, or each is
/// inside the other (`is_inside` resolves a side that exists, and a folder can be a link to another).
fn is_folder(folder: &Path, resolve: &dyn Fn(&Path) -> PathBuf, other: &Path) -> bool {
    let (folder_text, other_text) = (folder.to_string_lossy(), other.to_string_lossy());
    same_path(&folder_text, &other_text)
        || same_path(&resolve(folder).to_string_lossy(), &other_text)
        || (is_inside(&folder_text, &other_text) && is_inside(&other_text, &folder_text))
}

/// Whether `folder` holds `other` from above: it is not `other` and `other` is in it, by the text of the two, by where
/// they are on disk, or by where `folder` really is (a link).
fn holds_folder(folder: &Path, resolve: &dyn Fn(&Path) -> PathBuf, other: &Path) -> bool {
    if is_folder(folder, resolve, other) {
        return false;
    }
    let other_text = other.to_string_lossy();
    text_inside(other, folder)
        || is_inside(&other_text, &folder.to_string_lossy())
        || is_inside(&other_text, &resolve(folder).to_string_lossy())
}

/// True on Windows for a path that starts with a drive letter (`D:\x`): not a share (`\\server\share\x`, a WSL
/// distro's `\\wsl.localhost\<distro>\x`) and not a verbatim spelling (`\\?\D:\x`). Other systems spell no share in a
/// path, so there every path counts.
fn on_a_drive(path: &Path) -> bool {
    #[cfg(windows)]
    {
        matches!(
            path.components().next(),
            Some(Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_))
        )
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        true
    }
}

/// `path` spelt from its drive when its text names a drive's folder another way, so a dev build's fence knows the real
/// profile however it is written (#323's review):
/// - a WSL distro's `\mnt\<drive>\...`: `\\wsl.localhost\Ubuntu\mnt\c\x` is `C:\x`;
/// - an admin share, `\\<host>\C$\x`, on any host: this PC's goes by many names (`localhost`, `127.0.0.1`, its own
///   name, an address), and another PC's is only ever refused more for looking like this one's;
/// - the verbatim and device forms of those and of a drive: `\\?\UNC\localhost\C$\x`, `\\.\UNC\...`, `\\?\C:\x`.
///
/// `mnt` and the drive letter are read without case, which can only refuse more. None for a path on a drive, for any
/// other path, and on other systems, which spell no drive in a path.
fn drive_spelling(path: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    let text = path.to_string_lossy().replace('/', r"\");
    let drive_and_rest = |letter: &str, rest: &[&str]| {
        let rest: Vec<&str> = rest.iter().copied().filter(|p| !p.is_empty() && *p != ".").collect();
        Some(PathBuf::from(format!(
            r"{}:\{}",
            letter.to_ascii_uppercase(),
            rest.join(r"\")
        )))
    };
    let lower = text.to_ascii_lowercase();
    let unc = if lower.starts_with(r"\\?\unc\") || lower.starts_with(r"\\.\unc\") {
        &text[r"\\?\UNC\".len()..]
    } else if let Some(device) = text.strip_prefix(r"\\?\").or_else(|| text.strip_prefix(r"\\.\")) {
        // `\\?\C:\x`: a drive in the verbatim or device form.
        let (drive, rest) = device.split_once(['\\']).unwrap_or((device, ""));
        let letter = drive.strip_suffix(':').filter(|l| is_drive_letter(l))?;
        return drive_and_rest(letter, &rest.split('\\').collect::<Vec<_>>());
    } else {
        text.strip_prefix(r"\\")?
    };
    let parts: Vec<&str> = unc.split('\\').collect();
    let [host, share, rest @ ..] = parts.as_slice() else {
        return None;
    };
    if let Some(letter) = share.strip_suffix('$').filter(|l| is_drive_letter(l)) {
        return drive_and_rest(letter, rest);
    }
    let wsl = host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$");
    match rest {
        [mnt, letter, rest @ ..] if wsl && mnt.eq_ignore_ascii_case("mnt") && is_drive_letter(letter) => {
            drive_and_rest(letter, rest)
        }
        _ => None,
    }
}

/// One ASCII letter: a drive's name.
fn is_drive_letter(text: &str) -> bool {
    text.len() == 1 && text.as_bytes()[0].is_ascii_alphabetic()
}

/// Whether a dev build's fence refuses `path` for being off the PC's drives with no drive's name for it
/// (`drive_spelling`) and outside every WSL distro's share: a share such as `\\localhost\Users\me\.claude` can be the
/// real profile by a name no text tells apart, and so can a volume's device path (`\\?\Volume{...}\Users\me`). A
/// distro's own folders keep their rule (`in_a_distro_home_cli_folder`). Never on other systems.
fn off_the_drives(path: &Path) -> bool {
    cfg!(windows)
        && !on_a_drive(path)
        && drive_spelling(path).is_none()
        && crate::wsl::share_distro(&unverbatim(path).to_string_lossy()).is_none()
}

/// `\\?\UNC\server\share\x` as `\\server\share\x`: the verbatim spelling of a share, which `canonicalize` gives.
pub fn unverbatim(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => PathBuf::from(format!(r"\\{rest}")),
        None => path.to_path_buf(),
    }
}

/// The Linux path of `path` when it is under the distro's own share. `to_linux` also maps a drive to `/mnt/<drive>`,
/// and a folder of Windows is not the distro's.
fn linux_in_share(distro: &str, path: &Path) -> Option<String> {
    let path = unverbatim(path);
    crate::wsl::under_distro(distro, &path)
        .then(|| crate::wsl::to_linux(distro, &path))
        .flatten()
}

/// Whether `path` is one of the agent folders of the distro's home, or below one. `linux_home` is the home as the
/// distro spells it, and the folders are matched by that spelling: a Linux file system tells `.Claude` from `.claude`.
/// It compares text, so `\\wsl.localhost\x` and `\\wsl$\x` say the same, and a path outside the distro's share says no.
fn in_agent_folder(distro: &str, linux_home: &str, path: &Path) -> bool {
    let Some(linux) = linux_in_share(distro, path) else {
        return false;
    };
    // `/home/me2` starts with `/home/me`, so what is left must start at a separator.
    let Some(rest) = linux
        .strip_prefix(linux_home.trim_end_matches('/'))
        .and_then(|rest| rest.strip_prefix('/'))
    else {
        return false;
    };
    let folder = rest.split('/').next().unwrap_or("");
    DISTRO_AGENT_FOLDERS.contains(&folder)
}

/// Resolves the path part by part: what exists goes through `canonical` (links and short names) and
/// what does not is appended. It never sees a `..`, because `check` refuses those first.
fn resolve(path: &Path) -> Result<PathBuf, Refusal> {
    let mut out = PathBuf::new();
    let mut exists = true;
    for part in path.components() {
        match part {
            Component::CurDir => continue,
            other => out.push(other),
        }
        if exists {
            if out.exists() {
                out = canonical(&out);
            } else if std::fs::symlink_metadata(&out).is_ok() {
                // A link whose target is gone: a write would create the target wherever it points.
                return Err(Refusal::OutsideAllowed);
            } else {
                exists = false;
            }
        }
    }
    Ok(out)
}

fn is_managed_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    // Windows drops trailing dots and spaces, and `name:stream` is the same file's other stream.
    let name = if cfg!(windows) {
        name.split(':').next().unwrap_or("").trim_end_matches(['.', ' '])
    } else {
        &name
    };
    MANAGED_NAMES.iter().any(|m| {
        if cfg!(windows) {
            name.eq_ignore_ascii_case(m)
        } else {
            name == *m
        }
    })
}

/// The folders an organization manages on this OS.
pub fn denied_for_os() -> Vec<PathBuf> {
    #[cfg(windows)]
    {
        let var = |name: &str, fallback: &str| PathBuf::from(std::env::var_os(name).unwrap_or_else(|| fallback.into()));
        vec![
            var("ProgramFiles", r"C:\Program Files"),
            var("ProgramFiles(x86)", r"C:\Program Files (x86)"),
            var("ProgramData", r"C:\ProgramData"),
            var("SystemRoot", r"C:\Windows"),
        ]
    }
    #[cfg(target_os = "macos")]
    {
        ["/Library", "/System", "/etc", "/private/etc"]
            .map(PathBuf::from)
            .to_vec()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        ["/etc", "/usr"].map(PathBuf::from).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// `root`, plus a guard that allows `root`, denies `root/org` and keeps Marshell's home at `root/home`.
    fn setup() -> (tempfile::TempDir, PathBuf, Guard) {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let guard = Guard::new(vec![root.clone()], vec![root.join("org")], root.join("home"));
        (dir, root, guard)
    }

    #[test]
    fn an_unread_folder_opens_what_is_in_it_by_either_spelling() {
        let (_dir, _root, guard) = setup();
        let guard = guard.with_unread(&[r"\\wsl$\ubuntu\home\me\app".into()]);
        for inside in [
            r"\\wsl.localhost\Ubuntu\home\me\app\.claude\settings.json",
            r"\\wsl$\UBUNTU\home\me\app",
            r"\\?\UNC\wsl.localhost\Ubuntu\home\me\app\x",
        ] {
            assert!(guard.in_unread(Path::new(inside)), "{inside}");
        }
        for outside in [
            r"\\wsl.localhost\Ubuntu\home\me\app2\x",
            r"\\wsl.localhost\Ubuntu\home\me",
            r"\\wsl.localhost\Debian\home\me\app\x",
            r"C:\home\me\app",
        ] {
            assert!(!guard.in_unread(Path::new(outside)), "{outside}");
        }
    }

    #[test]
    fn a_share_root_is_never_unread_allowed() {
        let (_dir, _root, guard) = setup();
        let guard = guard.with_unread(&[r"\\wsl.localhost\Ubuntu".into(), r"\\wsl.localhost\Ubuntu\".into()]);
        assert!(guard.unread.is_empty());
    }

    #[test]
    fn an_unread_folder_is_never_resolved() {
        let (_dir, root, guard) = setup();
        let guard = guard.with_unread(&[r"\\wsl.localhost\Ubuntu\home\me\app".into()]);
        assert!(guard.check(&root.join("proj").join("x.json")).is_ok());
        // A check could reach the share only through a folder held in `allowed`.
        assert!(
            guard
                .allowed
                .iter()
                .all(|a| crate::wsl::share_distro(&a.to_string_lossy()).is_none())
        );
    }

    /// A home whose `projects.json` holds an ordinary folder and one in the distro `MarshellTestDistro`, which no PC
    /// has.
    fn home_with_a_project_in_a_distro() -> (tempfile::TempDir, tempfile::TempDir) {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let doc = serde_json::json!({
            "version": 1,
            "projects": [
                { "path": r"\\wsl.localhost\MarshellTestDistro\home\me\app", "last_used_ms": 2 },
                { "path": folder.path().to_string_lossy(), "last_used_ms": 1 },
            ],
        });
        fs::write(home.path().join("projects.json"), doc.to_string()).unwrap();
        (home, folder)
    }

    #[test]
    fn for_home_keeps_a_project_in_a_stopped_distro_out_of_the_folders_it_resolves() {
        let (home, folder) = home_with_a_project_in_a_distro();
        let guard = Guard::for_home_with(home.path(), &|| vec![]);
        assert!(guard.allowed.contains(&canonical(folder.path())));
        assert!(
            guard
                .allowed
                .iter()
                .all(|a| crate::wsl::share_distro(&a.to_string_lossy()).is_none()),
            "{:?}",
            guard.allowed
        );
        assert_eq!(
            guard.unread,
            [("MarshellTestDistro".to_string(), "/home/me/app".to_string())]
        );
        let inside = Path::new(r"\\wsl.localhost\MarshellTestDistro\home\me\app\.claude\settings.json");
        assert!(guard.check(inside).is_ok());
        // Outside every allowed folder and the user profile: a file at the root of the temp folder's drive.
        let drive_root = home.path().ancestors().last().unwrap();
        assert_eq!(
            guard.check(&drive_root.join("marshell-guard-probe.json")),
            Err(Refusal::OutsideAllowed)
        );
    }

    #[test]
    fn wide_home_of_leaves_a_path_in_an_unread_folder_alone() {
        let (_dir, _root, guard) = setup();
        let wide = WideHome {
            variable: "CODEX_HOME",
            folder: PathBuf::from(r"\\wsl.localhost\Ubuntu\home"),
            holds: Holds::Profile,
        };
        let guard = guard
            .with_unread(&[r"\\wsl.localhost\Ubuntu\home\me\app".into()])
            .with_wide_homes(vec![wide]);
        let inside = Path::new(r"\\wsl.localhost\Ubuntu\home\me\app\.codex\config.toml");
        assert!(guard.wide_home_of(inside).is_none());
    }

    #[test]
    fn a_file_in_an_allowed_folder_passes() {
        let (_dir, root, guard) = setup();
        let path = root.join("proj").join(".claude").join("settings.json");
        let resolved = guard.check(&path).unwrap();
        assert!(resolved.ends_with("settings.json"));
    }

    #[test]
    fn a_managed_folder_is_refused_even_inside_an_allowed_one() {
        let (_dir, root, guard) = setup();
        assert_eq!(guard.check(&root.join("org").join("x.json")), Err(Refusal::Managed));
    }

    #[test]
    fn managed_file_names_are_refused_anywhere() {
        let (_dir, root, guard) = setup();
        for name in MANAGED_NAMES {
            assert_eq!(guard.check(&root.join("a").join(name)), Err(Refusal::Managed), "{name}");
        }
        if cfg!(windows) {
            let upper = root.join("a").join("MANAGED-SETTINGS.JSON");
            assert_eq!(guard.check(&upper), Err(Refusal::Managed));
            let dotted = root.join("a").join("managed-settings.json.");
            assert_eq!(guard.check(&dotted), Err(Refusal::Managed));
            let stream = root.join("a").join("managed-settings.json:x");
            assert_eq!(guard.check(&stream), Err(Refusal::Managed));
        }
    }

    #[test]
    fn a_root_in_projects_json_allows_nothing() {
        let home = tempfile::tempdir().unwrap();
        // The drive root of the temp folder: a file directly under it is outside the user's home.
        let drive_root = home.path().ancestors().last().unwrap().to_path_buf();
        let doc = serde_json::json!({
            "version": 1,
            "projects": [{ "path": drive_root.to_string_lossy(), "last_used_ms": 1 }],
        });
        fs::write(home.path().join("projects.json"), doc.to_string()).unwrap();
        let guard = Guard::for_home(home.path());
        let file = drive_root.join("marshell-guard-probe.json");
        assert_eq!(guard.check(&file), Err(Refusal::OutsideAllowed));
    }

    #[test]
    fn a_projects_json_entry_that_folds_to_a_root_allows_nothing() {
        let home = tempfile::tempdir().unwrap();
        let drive_root = home.path().ancestors().last().unwrap().to_path_buf();
        // `<root>\<existing folder>\..` is the drive root once `..` is applied.
        let first = home.path().components().nth(if cfg!(windows) { 2 } else { 1 }).unwrap();
        let spelt = drive_root.join(first.as_os_str()).join("..");
        let doc = serde_json::json!({
            "version": 1,
            "projects": [{ "path": spelt.to_string_lossy(), "last_used_ms": 1 }],
        });
        fs::write(home.path().join("projects.json"), doc.to_string()).unwrap();
        let guard = Guard::for_home(home.path());
        let file = drive_root.join("marshell-guard-probe.json");
        assert_eq!(guard.check(&file), Err(Refusal::OutsideAllowed));
    }

    #[test]
    fn outside_every_allowed_folder_is_refused() {
        let (_dir, _root, guard) = setup();
        let other = tempfile::tempdir().unwrap();
        assert_eq!(guard.check(&other.path().join("x.json")), Err(Refusal::OutsideAllowed));
    }

    #[test]
    fn dot_dot_is_refused() {
        let (_dir, root, guard) = setup();
        // Win32 resolves `..` by the path text and a physical walk would not, so no `..` is allowed,
        // whether the folder before it exists or not.
        assert_eq!(guard.check(&root.join("a/../../x.json")), Err(Refusal::NotAbsolute));
        fs::create_dir(root.join("a")).unwrap();
        assert_eq!(guard.check(&root.join("a/../../x.json")), Err(Refusal::NotAbsolute));
        assert_eq!(guard.check(&root.join("a/../x.json")), Err(Refusal::NotAbsolute));
    }

    #[test]
    fn marshell_home_is_closed_except_agents() {
        let (_dir, root, guard) = setup();
        assert_eq!(
            guard.check(&root.join("home").join("managed.json")),
            Err(Refusal::MarshellOwn)
        );
        assert_eq!(guard.check(&root.join("home")), Err(Refusal::MarshellOwn));
        let chain = root
            .join("home")
            .join("agents")
            .join("claude")
            .join("statusline-chain.json");
        assert!(guard.check(&chain).is_ok());
    }

    #[test]
    fn instructions_folder_is_admitted() {
        let (_dir, root, _guard) = setup();
        let home = root.join("home");
        // With the folder allowed, the Marshell-home test lets it through.
        let guard = Guard::new(vec![home.join("instructions")], vec![], home.clone());
        assert!(guard.check(&home.join("instructions").join("a.md")).is_ok());
        // `for_home` lists it among the allowed folders (the profile's folder would let it through anyway).
        let guard = Guard::for_home_with(&home, &|| Vec::new());
        assert!(guard.allowed.contains(&canonical(&home.join("instructions"))));
    }

    #[test]
    fn rest_of_home_stays_closed() {
        let (_dir, root, _guard) = setup();
        let home = root.join("home");
        let guard = Guard::new(vec![home.join("instructions")], vec![], home.clone());
        assert_eq!(guard.check(&home.join("settings.json")), Err(Refusal::MarshellOwn));
        assert!(guard.check(&home.join("instructions-x").join("a.md")).is_err());
        assert_eq!(
            guard.check(&home.join("instructions-x").join("a.md")),
            Err(Refusal::MarshellOwn)
        );
    }

    #[test]
    fn relative_path_is_refused() {
        let (_dir, _root, guard) = setup();
        assert_eq!(
            guard.check(Path::new(".claude/settings.json")),
            Err(Refusal::NotAbsolute)
        );
    }

    /// A folder link at `link` to `target`; a junction on Windows without developer mode.
    fn link_dir(link: &Path, target: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_dir(target, link).or_else(|_| {
            // Without developer mode a junction still works, and `canonical` resolves it the same way.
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

    #[test]
    fn a_link_out_of_the_allowed_folder_is_refused() {
        let (_dir, root, guard) = setup();
        let target = tempfile::tempdir().unwrap();
        if let Err(e) = link_dir(&root.join("link"), target.path()) {
            eprintln!("skipped: cannot create a symlink here: {e}");
            return;
        }
        assert_eq!(
            guard.check(&root.join("link").join("x.json")),
            Err(Refusal::OutsideAllowed)
        );
        // A `..` is refused before anything is resolved, so it can't leave through the link's target.
        assert_eq!(
            guard.check(&root.join("link").join("..").join("x.json")),
            Err(Refusal::NotAbsolute)
        );
    }

    #[test]
    fn missing_dot_dot_then_a_link_is_refused() {
        let (_dir, root, guard) = setup();
        let target = tempfile::tempdir().unwrap();
        if let Err(e) = link_dir(&root.join("link"), target.path()) {
            eprintln!("skipped: cannot create a symlink here: {e}");
            return;
        }
        // `nope` doesn't exist, so the old walk stopped resolving, stepped back over `..` and
        // never looked at `link`; the write would have landed in `target`.
        let sneaky = root.join("nope").join("..").join("link").join("new.json");
        assert_eq!(guard.check(&sneaky), Err(Refusal::NotAbsolute));
    }

    fn distro_home(distro: &str, home: &str) -> DistroHome {
        DistroHome {
            distro: distro.to_string(),
            home: PathBuf::from(home),
            pinned: false,
        }
    }

    #[test]
    fn a_distros_agent_folders_are_admitted() {
        let home = "/home/u";
        for path in [
            r"\\wsl.localhost\Ubuntu\home\u\.claude\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.codex\hooks.json",
            r"\\wsl.localhost\Ubuntu\home\u\.gemini\config\hooks.json",
            r"\\wsl.localhost\Ubuntu\home\u\.claude",
            // The other spellings of the same share: `\\wsl$`, a case-insensitive distro name, `/`, and the
            // verbatim form that `canonicalize` gives.
            r"\\wsl$\Ubuntu\home\u\.claude\settings.json",
            r"\\WSL.LOCALHOST\ubuntu\home\u\.codex\hooks.json",
            "//wsl.localhost/Ubuntu/home/u/.claude/settings.json",
            r"\\?\UNC\wsl.localhost\Ubuntu\home\u\.gemini\config\hooks.json",
        ] {
            assert!(in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
        // A root user's home with a trailing slash, and a home that is the distro's root.
        let root_path = Path::new(r"\\wsl.localhost\Ubuntu\root\.claude\settings.json");
        assert!(in_agent_folder("Ubuntu", "/root/", root_path));
        assert!(in_agent_folder(
            "Ubuntu",
            "/",
            Path::new(r"\\wsl.localhost\Ubuntu\.codex\hooks.json")
        ));
        assert!(!in_agent_folder(
            "Ubuntu",
            "/",
            Path::new(r"\\wsl.localhost\Ubuntu\etc\x")
        ));
    }

    #[test]
    fn a_distro_qwen_folder_is_admitted() {
        let home = "/home/u";
        for path in [
            r"\\wsl.localhost\Ubuntu\home\u\.qwen\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.qwen\skills\marshell\SKILL.md",
            r"\\wsl$\Ubuntu\home\u\.qwen",
            "//wsl.localhost/Ubuntu/home/u/.qwen/settings.json",
        ] {
            assert!(in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
        // Only the folder itself: a look-alike, another case, a nested one and the home's other files stay refused.
        for path in [
            r"\\wsl.localhost\Ubuntu\home\u\.qwen.bak\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.Qwen\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\qwen\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\notes\.qwen\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.qwen\..\.bashrc",
            r"\\wsl.localhost\Ubuntu\home\u\.config\qwen\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.agents\skills\marshell\SKILL.md",
            r"\\wsl.localhost\Ubuntu\home\u\.bashrc",
        ] {
            assert!(!in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
    }

    #[test]
    fn a_distro_copilot_folder_is_admitted() {
        let home = "/home/u";
        for path in [
            r"\\wsl.localhost\Ubuntu\home\u\.copilot\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.copilot\hooks\marshell.json",
            r"\\wsl$\Ubuntu\home\u\.copilot",
            "//wsl.localhost/Ubuntu/home/u/.copilot/hooks/marshell.json",
        ] {
            assert!(in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
        // Only the folder itself, and nothing else of the distro's home beside the five.
        for path in [
            r"\\wsl.localhost\Ubuntu\home\u\.copilot.bak\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.Copilot\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\copilot\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\notes\.copilot\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.copilot\..\.bashrc",
            r"\\wsl.localhost\Ubuntu\home\u\.config\copilot\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.agents\skills\marshell\SKILL.md",
            r"\\wsl.localhost\Ubuntu\home\u\.bashrc",
        ] {
            assert!(!in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
        assert_eq!(DISTRO_AGENT_FOLDERS.len(), 5);
    }

    #[test]
    fn the_rest_of_a_distro_stays_refused() {
        let home = "/home/u";
        for path in [
            r"\\wsl.localhost\Ubuntu\home\u\.bashrc",
            r"\\wsl.localhost\Ubuntu\home\u",
            r"\\wsl.localhost\Ubuntu\etc\x",
            r"\\wsl.localhost\Ubuntu\home\u\notes\.claude\x",
            // The home's own text is a prefix of this one, but it is another folder.
            r"\\wsl.localhost\Ubuntu\home\u2\.claude\settings.json",
            // Linux tells these from the agent folders.
            r"\\wsl.localhost\Ubuntu\home\u\.Claude\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.claude.bak\x",
            r"\\wsl.localhost\Ubuntu\home\u\.claude.\x",
            // Another distro, a share on another server, and a Windows folder.
            r"\\wsl.localhost\Debian\home\u\.claude\settings.json",
            r"\\server\share\home\u\.claude\settings.json",
            r"C:\home\u\.claude\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.claude\..\.bashrc",
        ] {
            assert!(!in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
        // A distro's `/mnt/c` is a Windows folder, which the distro's share does not hold.
        let windows = Path::new(r"C:\Users\me\.claude\settings.json");
        assert!(!in_agent_folder("Ubuntu", "/mnt/c/Users/me", windows));
    }

    #[test]
    fn a_home_outside_its_distro_opens_nothing() {
        let guard = Guard::new(vec![], vec![], PathBuf::from("/marshell"));
        let homes = [
            distro_home("Ubuntu", r"C:\Users\me"),
            distro_home("Ubuntu", r"\\server\share\home\u"),
            distro_home("Ubuntu", r"\\wsl.localhost\Debian\home\u"),
            distro_home("Ubuntu", "relative"),
        ];
        assert!(guard.with_distro_homes(&homes).distro_homes.is_empty());
        let opened = Guard::new(vec![], vec![], PathBuf::from("/marshell"))
            .with_distro_homes(&[distro_home("Ubuntu", r"\\?\UNC\wsl$\ubuntu\home\u")]);
        assert_eq!(opened.distro_homes, [("Ubuntu".to_string(), "/home/u".to_string())]);
    }

    /// A guard with the fake distro's home open and its `locked` folder denied.
    #[cfg(windows)]
    fn distro_guard(denied: Vec<PathBuf>) -> Guard {
        let home = distro_home("MarshellTestDistro", r"\\wsl.localhost\MarshellTestDistro\home\u");
        Guard::new(vec![], denied, PathBuf::from(r"C:\marshell-test-home")).with_distro_homes(&[home])
    }

    #[cfg(windows)]
    #[test]
    fn the_guard_checks_a_distros_paths_the_same_way() {
        let guard = distro_guard(vec![]);
        let base = r"\\wsl.localhost\MarshellTestDistro\home\u";
        for path in [
            r".claude\settings.json",
            r".codex\hooks.json",
            r".gemini\config\hooks.json",
        ] {
            assert!(guard.check(Path::new(&format!(r"{base}\{path}"))).is_ok(), "{path}");
        }
        for path in [r".bashrc", r"..\..\etc\x", r".claude\..\.bashrc"] {
            assert!(guard.check(Path::new(&format!(r"{base}\{path}"))).is_err(), "{path}");
        }
        let other = r"\\wsl.localhost\MarshellOtherDistro\home\u\.claude\settings.json";
        assert_eq!(guard.check(Path::new(other)), Err(Refusal::OutsideAllowed));
    }

    #[cfg(windows)]
    #[test]
    fn managed_and_denied_rules_still_apply_in_a_distro() {
        let base = r"\\wsl.localhost\MarshellTestDistro\home\u";
        let denied = vec![PathBuf::from(format!(r"{base}\.codex\locked"))];
        let guard = distro_guard(denied);
        for name in MANAGED_NAMES {
            let path = format!(r"{base}\.claude\{name}");
            assert_eq!(guard.check(Path::new(&path)), Err(Refusal::Managed), "{name}");
        }
        let in_denied = format!(r"{base}\.codex\locked\hooks.json");
        assert_eq!(guard.check(Path::new(&in_denied)), Err(Refusal::Managed));
        // Its neighbour in the same agent folder is still open.
        let neighbour = format!(r"{base}\.codex\hooks.json");
        assert!(guard.check(Path::new(&neighbour)).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn windows_denies_program_files() {
        let (_dir, root, _guard) = setup();
        let guard = Guard::new(vec![PathBuf::from("C:\\")], denied_for_os(), root.join("home"));
        let settings = Path::new(r"C:\Program Files\ClaudeCode\settings.json");
        assert_eq!(guard.check(settings), Err(Refusal::Managed));
        let codex = Path::new(r"C:\ProgramData\OpenAI\Codex\requirements.toml");
        assert_eq!(guard.check(codex), Err(Refusal::Managed));
    }

    // ---- a CLI home that its variable moves outside the profile ----

    /// An environment of just these variables.
    fn vars<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    /// A guard that allows only what `moved_agent_homes` gives for these variables, with Marshell's home at
    /// `D:\m\home` and `D:\org` denied.
    #[cfg(windows)]
    fn moved_guard(pairs: &[(&str, &str)]) -> Guard {
        Guard::new(
            moved_agent_homes(&vars(pairs)),
            vec![PathBuf::from(r"D:\org")],
            PathBuf::from(r"D:\m\home"),
        )
    }

    #[cfg(windows)]
    #[test]
    fn a_copilot_home_outside_the_profile_is_admitted() {
        let home = r"D:\work\copilot-home";
        let guard = moved_guard(&[("COPILOT_HOME", home)]);
        for file in [r"settings.json", r"hooks\marshell.json", r"skills\marshell\SKILL.md"] {
            let path = PathBuf::from(format!(r"{home}\{file}"));
            assert!(guard.check(&path).is_ok(), "{file}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_beside_the_copilot_home_stays_closed() {
        let guard = moved_guard(&[("COPILOT_HOME", r"D:\work\copilot-home")]);
        for path in [r"D:\work\other\x.json", r"D:\work\copilot-home-2\x.json"] {
            assert_eq!(guard.check(Path::new(path)), Err(Refusal::OutsideAllowed), "{path}");
        }
    }

    #[test]
    fn moved_agent_homes_refuses_a_root_a_relative_path_a_dot_dot_and_a_blank() {
        for value in [r"D:\", "copilot-home", r"D:\a\..\b", "  ", ""] {
            for name in ["COPILOT_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "QWEN_HOME"] {
                let given = [(name, value)];
                assert!(moved_agent_homes(&vars(&given)).is_empty(), "{name}={value:?}");
            }
        }
        assert!(moved_agent_homes(&|_| None).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_copilot_home_inside_marshells_home_is_still_marshells_own() {
        let guard = moved_guard(&[("COPILOT_HOME", r"D:\m\home\cp")]);
        let path = Path::new(r"D:\m\home\cp\settings.json");
        assert_eq!(guard.check(path), Err(Refusal::MarshellOwn));
    }

    #[cfg(windows)]
    #[test]
    fn a_copilot_home_under_a_denied_folder_is_still_managed() {
        let guard = moved_guard(&[("COPILOT_HOME", r"D:\org\cp")]);
        let path = Path::new(r"D:\org\cp\settings.json");
        assert_eq!(guard.check(path), Err(Refusal::Managed));
    }

    #[cfg(windows)]
    #[test]
    fn a_managed_file_name_in_the_copilot_home_is_still_refused() {
        let guard = moved_guard(&[("COPILOT_HOME", r"D:\work\copilot-home")]);
        let path = Path::new(r"D:\work\copilot-home\managed-settings.json");
        assert_eq!(guard.check(path), Err(Refusal::Managed));
    }

    #[cfg(windows)]
    #[test]
    fn each_cli_home_variable_opens_its_own_folder() {
        let given = [
            ("COPILOT_HOME", r"D:\w\cp"),
            ("CLAUDE_CONFIG_DIR", r"D:\w\cl"),
            ("CODEX_HOME", r"D:\w\cx"),
            ("QWEN_HOME", r"D:\w\qw"),
        ];
        let homes = moved_agent_homes(&vars(&given));
        let expected: Vec<PathBuf> = [r"D:\w\cp", r"D:\w\cl", r"D:\w\cx", r"D:\w\qw"]
            .map(PathBuf::from)
            .to_vec();
        assert_eq!(homes, expected);
        let guard = moved_guard(&given);
        for path in [
            r"D:\w\cl\settings.json",
            r"D:\w\cx\hooks.json",
            r"D:\w\qw\settings.json",
        ] {
            assert!(guard.check(Path::new(path)).is_ok(), "{path}");
        }
        assert_eq!(
            guard.check(Path::new(r"D:\w\other\settings.json")),
            Err(Refusal::OutsideAllowed)
        );
    }

    #[cfg(windows)]
    #[test]
    fn a_bad_home_variable_does_not_close_the_others() {
        let given = [("CODEX_HOME", r"D:\"), ("QWEN_HOME", r"D:\w\qw")];
        assert_eq!(moved_agent_homes(&vars(&given)), vec![PathBuf::from(r"D:\w\qw")]);
    }

    /// A home on a network share or in a WSL distro is not opened this way: a distro's agent folders have their own
    /// rule (`with_distro_homes`), and a share is not the PC's own disk.
    #[cfg(windows)]
    #[test]
    fn a_home_on_a_share_or_in_a_distro_adds_nothing() {
        for value in [
            r"\\server\share\copilot-home",
            r"\\wsl.localhost\Ubuntu\home\u\.copilot",
            r"\\wsl$\Ubuntu\home\u",
            r"\\?\UNC\server\share\copilot-home",
            "//server/share/copilot-home",
            // A verbatim spelling is not how a person sets a home either.
            r"\\?\D:\w\cp",
        ] {
            for name in ["COPILOT_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "QWEN_HOME"] {
                let given = [(name, value), ("QWEN_RUNTIME_DIR", r"D:\w\rt")];
                assert!(moved_agent_homes(&vars(&given)).is_empty(), "{name}={value}");
            }
        }
    }

    /// A drive letter can stand for a share (a mapped drive), and a link on a drive can lead into one: the rule is about
    /// where the folder really is.
    #[cfg(windows)]
    #[test]
    fn a_home_that_really_is_on_a_share_adds_nothing() {
        let really = |path: &Path| match path.to_str() {
            Some(r"Z:\copilot") => PathBuf::from(r"\\server\share\copilot"),
            Some(r"D:\link") => PathBuf::from(r"\\wsl.localhost\Ubuntu\home\u"),
            _ => path.to_path_buf(),
        };
        for value in [r"Z:\copilot", r"D:\link"] {
            for name in ["COPILOT_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "QWEN_HOME"] {
                let given = [(name, value)];
                assert!(
                    moved_agent_homes_as(&vars(&given), &really).is_empty(),
                    "{name}={value}"
                );
            }
        }
        // A folder that really is where it says still counts.
        assert_eq!(
            moved_agent_homes_as(&vars(&[("COPILOT_HOME", r"D:\w\cp")]), &really),
            vec![PathBuf::from(r"D:\w\cp")]
        );
    }

    // ---- a home variable that names a folder holding the profile or Marshell's home (slice 6s) ----

    const HOME_VARIABLES: [&str; 4] = ["COPILOT_HOME", "CLAUDE_CONFIG_DIR", "CODEX_HOME", "QWEN_HOME"];

    /// `agent_homes_as` with nothing resolved (a folder is where its text says) and Marshell's home at `D:\m\home`.
    #[cfg(windows)]
    fn homes_of(pairs: &[(&str, &str)], profiles: &[&str]) -> AgentHomes {
        let profiles: Vec<PathBuf> = profiles.iter().map(PathBuf::from).collect();
        agent_homes_as(
            &vars(pairs),
            &|p| p.to_path_buf(),
            &profiles,
            Some(Path::new(r"D:\m\home")),
        )
    }

    #[cfg(windows)]
    fn wide(variable: &'static str, folder: &str, holds: Holds) -> WideHome {
        WideHome {
            variable,
            folder: PathBuf::from(folder),
            holds,
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_home_variable_that_holds_the_profile_opens_nothing() {
        for name in HOME_VARIABLES {
            let homes = homes_of(&[(name, r"D:\u")], &[r"D:\u\me"]);
            assert!(homes.open.is_empty(), "{name}");
            assert_eq!(homes.wide, vec![wide(name, r"D:\u", Holds::Profile)], "{name}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn the_profile_itself_and_a_folder_in_it_stay_open() {
        let given = [("CODEX_HOME", r"D:\u\me"), ("COPILOT_HOME", r"D:\u\me\.copilot")];
        let homes = homes_of(&given, &[r"D:\u\me"]);
        assert_eq!(
            homes.open,
            vec![PathBuf::from(r"D:\u\me\.copilot"), PathBuf::from(r"D:\u\me")]
        );
        assert!(homes.wide.is_empty());
    }

    /// `USERPROFILE` can name a folder that holds the profile the OS reports. A home variable naming that folder
    /// still holds a profile, so it opens nothing, although it is "a profile" by the other spelling.
    #[cfg(windows)]
    #[test]
    fn a_profile_spelling_that_holds_the_other_profile_opens_nothing() {
        for name in HOME_VARIABLES {
            let homes = homes_of(&[(name, r"D:\u")], &[r"D:\u\me", r"D:\u"]);
            assert!(homes.open.is_empty(), "{name}");
            assert_eq!(homes.wide, vec![wide(name, r"D:\u", Holds::Profile)], "{name}");
        }
        // The inner profile itself still opens, whichever spelling comes first.
        for profiles in [[r"D:\u\me", r"D:\u"], [r"D:\u", r"D:\u\me"]] {
            let homes = homes_of(&[("CODEX_HOME", r"D:\u\me")], &profiles);
            assert_eq!(homes.open, vec![PathBuf::from(r"D:\u\me")]);
            assert!(homes.wide.is_empty());
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_home_variable_that_holds_marshells_home_opens_nothing() {
        let homes = homes_of(&[("CODEX_HOME", r"D:\m")], &[r"D:\u\me"]);
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"D:\m", Holds::MarshellHome)]);
        // Marshell's home and a folder in it are not wide: `check` calls them Marshell's own.
        for folder in [r"D:\m\home", r"D:\m\home\x"] {
            let homes = homes_of(&[("CODEX_HOME", folder)], &[r"D:\u\me"]);
            assert!(homes.wide.is_empty(), "{folder}");
            assert_eq!(homes.open, vec![PathBuf::from(folder)], "{folder}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_that_holds_both_names_the_profile() {
        let homes = agent_homes_as(
            &vars(&[("CODEX_HOME", r"D:\w")]),
            &|p| p.to_path_buf(),
            &[PathBuf::from(r"D:\w\me")],
            Some(Path::new(r"D:\w\mh")),
        );
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"D:\w", Holds::Profile)]);
    }

    #[cfg(windows)]
    #[test]
    fn case_and_a_trailing_separator_do_not_hide_a_wide_home() {
        for value in [r"d:\U\", r"d:\U", r"D:\u\", r"D:/u/"] {
            let homes = homes_of(&[("CODEX_HOME", value)], &[r"D:\u\me"]);
            assert!(homes.open.is_empty(), "{value}");
            assert_eq!(homes.wide.len(), 1, "{value}");
            assert_eq!(homes.wide[0].holds, Holds::Profile, "{value}");
            assert_eq!(homes.wide[0].variable, "CODEX_HOME", "{value}");
        }
        // The profile spelt in another case is still the profile, so it stays open.
        let homes = homes_of(&[("CODEX_HOME", r"d:\U\ME\")], &[r"D:\u\me"]);
        assert!(homes.wide.is_empty());
        assert_eq!(homes.open.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn a_link_to_a_wide_folder_opens_nothing() {
        let really = |path: &Path| match path.to_str() {
            Some(r"D:\link") => PathBuf::from(r"D:\u"),
            _ => path.to_path_buf(),
        };
        let profiles = [PathBuf::from(r"D:\u\me")];
        let homes = agent_homes_as(
            &vars(&[("CODEX_HOME", r"D:\link")]),
            &really,
            &profiles,
            Some(Path::new(r"D:\m\home")),
        );
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"D:\link", Holds::Profile)]);
    }

    #[test]
    fn a_profile_that_is_a_link_is_still_held_by_its_parent() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = canonical(dir.path());
        fs::create_dir_all(tmp.join("real").join("me")).unwrap();
        fs::create_dir_all(tmp.join("Users")).unwrap();
        if let Err(e) = link_dir(&tmp.join("Users").join("me"), &tmp.join("real").join("me")) {
            eprintln!("skipped: cannot create a symlink here: {e}");
            return;
        }
        let profiles = [tmp.join("Users").join("me")];
        let mh = tmp.join("mh");
        for folder in [tmp.join("Users"), tmp.join("real")] {
            let given = [("CODEX_HOME", folder.to_string_lossy().into_owned())];
            let env = |k: &str| given.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone());
            let homes = agent_homes_as(&env, &canonical, &profiles, Some(&mh));
            assert!(homes.open.is_empty(), "{}", folder.display());
            assert_eq!(homes.wide.len(), 1, "{}", folder.display());
            assert_eq!(homes.wide[0].holds, Holds::Profile, "{}", folder.display());
        }
    }

    #[test]
    fn a_file_under_a_link_to_a_wide_folder_names_the_variable() {
        let dir = tempfile::tempdir().unwrap();
        let tmp = canonical(dir.path());
        fs::create_dir_all(tmp.join("u").join("me")).unwrap();
        if let Err(e) = link_dir(&tmp.join("link"), &tmp.join("u")) {
            eprintln!("skipped: cannot create a symlink here: {e}");
            return;
        }
        let profiles = [tmp.join("u").join("me")];
        let mh = tmp.join("mh");
        let value = tmp.join("link").to_string_lossy().into_owned();
        let env = |k: &str| (k == "CODEX_HOME").then(|| value.clone());
        let homes = agent_homes_as(&env, &canonical, &profiles, Some(&mh));
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide.len(), 1);
        let guard = Guard::new(homes.open, vec![], mh).with_wide_homes(homes.wide);
        let file = tmp.join("link").join("hooks.json");
        assert!(!file.exists());
        assert_eq!(guard.wide_home_of(&file).map(|w| w.variable), Some("CODEX_HOME"));
    }

    #[cfg(windows)]
    #[test]
    fn a_drive_root_that_holds_the_profile_is_named() {
        let homes = homes_of(&[("CODEX_HOME", r"D:\")], &[r"D:\u\me"]);
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"D:\", Holds::Profile)]);
        // A root that holds neither is dropped without a record, as before.
        let homes = homes_of(&[("CODEX_HOME", r"E:\")], &[r"D:\u\me"]);
        assert_eq!(homes, AgentHomes::default());
    }

    #[cfg(windows)]
    #[test]
    fn a_path_in_an_allowed_folder_never_names_a_wide_home() {
        let guard = Guard::new(vec![PathBuf::from(r"D:\u\me")], vec![], PathBuf::from(r"D:\m\home"))
            .with_wide_homes(vec![wide("CODEX_HOME", r"D:\u", Holds::Profile)]);
        assert_eq!(guard.wide_home_of(Path::new(r"D:\u\me\x.json")), None);
        assert!(guard.wide_home_of(Path::new(r"D:\u\x.json")).is_some());
    }

    #[cfg(windows)]
    #[test]
    fn the_second_spelling_of_the_profile_counts() {
        let homes = homes_of(&[("CODEX_HOME", r"E:\scratch")], &[r"D:\u\me", r"E:\scratch\home"]);
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"E:\scratch", Holds::Profile)]);
    }

    #[cfg(windows)]
    #[test]
    fn a_wide_home_does_not_close_the_others() {
        let given = [("CODEX_HOME", r"D:\u"), ("QWEN_HOME", r"D:\w\qw")];
        let homes = homes_of(&given, &[r"D:\u\me"]);
        assert_eq!(homes.open, vec![PathBuf::from(r"D:\w\qw")]);
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"D:\u", Holds::Profile)]);
    }

    #[test]
    fn qwens_tilde_is_the_profile_and_stays_open() {
        let Some(profile) = dirs::home_dir() else {
            return;
        };
        let mh = tempfile::tempdir().unwrap();
        let homes = agent_homes_as(
            &vars(&[("QWEN_HOME", "~")]),
            &canonical,
            std::slice::from_ref(&profile),
            Some(mh.path()),
        );
        assert!(homes.wide.is_empty());
        assert_eq!(homes.open, vec![profile]);
    }

    #[cfg(windows)]
    #[test]
    fn a_write_under_a_wide_home_is_refused_and_names_it() {
        let homes = homes_of(&[("CODEX_HOME", r"D:\u")], &[r"D:\u\me"]);
        let guard = Guard::new(homes.open, vec![], PathBuf::from(r"D:\m\home")).with_wide_homes(homes.wide);
        let file = Path::new(r"D:\u\hooks.json");
        assert_eq!(guard.check(file), Err(Refusal::OutsideAllowed));
        assert_eq!(guard.wide_home_of(file).map(|w| w.variable), Some("CODEX_HOME"));
        assert_eq!(guard.wide_home_of(Path::new(r"D:\elsewhere\x.json")), None);
    }

    // ---- a dev build (#307) ----

    /// A stand-in for the real profile, the guard a release build makes for it (the profile open, Marshell's home in
    /// it), and the fence a dev build with no scratch variable puts round it.
    fn dev_setup() -> (tempfile::TempDir, PathBuf, Guard, DevFence) {
        let dir = tempfile::tempdir().unwrap();
        let profile = canonical(dir.path()).join("me");
        fs::create_dir_all(&profile).unwrap();
        let mh = profile.join(".marshell-dev");
        let guard = Guard::new(
            vec![profile.clone(), mh.join("agents"), mh.join("instructions")],
            vec![],
            mh,
        );
        let fence = DevFence {
            profile: Some(profile.clone()),
            scratch_profile: None,
            claude_settings: None,
            real_named: Vec::new(),
        };
        (dir, profile, guard, fence)
    }

    #[test]
    fn a_dev_build_refuses_the_real_cli_configs_and_a_release_build_does_not() {
        let (_dir, profile, release, fence) = dev_setup();
        let dev = release.clone().fenced(fence);
        for file in [
            profile.join(".claude").join("settings.json"),
            profile.join(".claude.json"),
            profile.join(".codex").join("config.toml"),
            profile.join(".codex").join("hooks.json"),
            profile.join(".gemini").join("config").join("hooks.json"),
            profile.join(".qwen").join("settings.json"),
            profile.join(".copilot").join("settings.json"),
            profile.join(".agents").join("skills").join("marshell").join("SKILL.md"),
        ] {
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
            assert!(release.check(&file).is_ok(), "{}", file.display());
        }
    }

    #[test]
    fn a_dev_build_still_writes_projects_its_own_folders_and_the_scratch_homes() {
        let (_dir, profile, release, mut fence) = dev_setup();
        let project = profile.join("code").join("app");
        let scratch = profile.join("AppData").join("Local").join("Temp").join("lc");
        fence.scratch_profile = Some(scratch.join("home"));
        fence.claude_settings = Some(scratch.join("claude-settings.json"));
        let codex_home = scratch.join("cx");
        let mut allowed = release.allowed.clone();
        allowed.extend([project.clone(), codex_home.clone()]);
        let dev = Guard::new(allowed, vec![], profile.join(".marshell-dev")).fenced(fence);
        for open in [
            project.join(".claude").join("settings.json"),
            project.join("AGENTS.md"),
            profile.join(".marshell-dev").join("agents").join("x.md"),
            profile.join(".marshell-dev").join("instructions").join("x.md"),
            scratch.join("home").join(".claude").join("settings.json"),
            scratch.join("home").join(".gemini").join("config").join("hooks.json"),
            scratch.join("claude-settings.json"),
            codex_home.join("hooks.json"),
        ] {
            assert!(dev.check(&open).is_ok(), "{}", open.display());
        }
        for shut in [
            profile.join("notes.txt"),
            scratch.join("claude-settings.json.bak"),
            scratch.join("other").join("x.json"),
        ] {
            assert_eq!(dev.check(&shut), Err(Refusal::DevBuild), "{}", shut.display());
        }
    }

    /// `CODEX_HOME=~/.codex` names the real folder, not a scratch one; a project in a real CLI folder, or a scratch
    /// variable that names one, opens it no more.
    #[test]
    fn a_dev_build_refuses_a_real_cli_folder_whatever_opens_it() {
        let (_dir, profile, release, mut fence) = dev_setup();
        fence.scratch_profile = Some(profile.join(".gemini"));
        fence.claude_settings = Some(profile.join(".claude").join("settings.json"));
        let mut allowed = release.allowed.clone();
        allowed.extend([profile.join(".codex"), profile.join(".qwen").join("proj")]);
        let dev = Guard::new(allowed, vec![], profile.join(".marshell-dev")).fenced(fence);
        for file in [
            profile.join(".codex").join("hooks.json"),
            profile.join(".qwen").join("proj").join("QWEN.md"),
            profile.join(".gemini").join("config").join("hooks.json"),
            profile.join(".claude").join("settings.json"),
        ] {
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }

    /// The guard a release build makes for `profile` with these projects open, and the same guard a dev build fences.
    fn dev_pair(profile: &Path, projects: &[PathBuf], fence: DevFence) -> (Guard, Guard) {
        let mh = profile.join(".marshell-dev");
        let mut allowed = vec![profile.to_path_buf(), mh.join("agents"), mh.join("instructions")];
        allowed.extend(projects.iter().cloned());
        let release = Guard::new(allowed, vec![], mh);
        let dev = release.clone().fenced(fence);
        (release, dev)
    }

    /// `~\.claude` a junction to a dotfiles project outside the profile: the write lands in the project, but it is
    /// still the real Claude Code settings, by the path as asked.
    #[test]
    fn a_dev_build_refuses_a_real_cli_folder_that_links_out_of_the_profile() {
        let (dir, profile, _release, fence) = dev_setup();
        let dotfiles = canonical(dir.path()).join("dotfiles");
        fs::create_dir_all(dotfiles.join("claude")).unwrap();
        if let Err(e) = link_dir(&profile.join(".claude"), &dotfiles.join("claude")) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let (release, dev) = dev_pair(&profile, std::slice::from_ref(&dotfiles), fence);
        let file = profile.join(".claude").join("settings.json");
        assert!(release.check(&file).is_ok());
        assert_eq!(dev.check(&file), Err(Refusal::DevBuild));
    }

    /// `~\.claude\skills` a junction into a dotfiles project inside the profile: the project opens the place the write
    /// lands, but the path as asked is in the real `.claude`.
    #[test]
    fn a_dev_build_refuses_a_link_inside_a_real_cli_folder() {
        let (_dir, profile, _release, fence) = dev_setup();
        let dotfiles = profile.join("dotfiles");
        fs::create_dir_all(dotfiles.join("skills")).unwrap();
        fs::create_dir_all(profile.join(".claude")).unwrap();
        if let Err(e) = link_dir(&profile.join(".claude").join("skills"), &dotfiles.join("skills")) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let (release, dev) = dev_pair(&profile, std::slice::from_ref(&dotfiles), fence);
        let file = profile.join(".claude").join("skills").join("marshell").join("SKILL.md");
        assert!(release.check(&file).is_ok());
        assert_eq!(dev.check(&file), Err(Refusal::DevBuild));
    }

    /// `~\.claude\settings.json` a file link into a project: refused by the path as asked. A file link needs developer
    /// mode or an administrator on Windows, so the test is skipped where it can't make one.
    #[test]
    fn a_dev_build_refuses_a_real_cli_file_that_links_into_a_project() {
        let (dir, profile, _release, fence) = dev_setup();
        let dotfiles = canonical(dir.path()).join("dotfiles");
        fs::create_dir_all(&dotfiles).unwrap();
        fs::create_dir_all(profile.join(".claude")).unwrap();
        fs::write(dotfiles.join("settings.json"), "{}").unwrap();
        let link = profile.join(".claude").join("settings.json");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(dotfiles.join("settings.json"), &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(dotfiles.join("settings.json"), &link);
        if let Err(e) = made {
            eprintln!("skipped: cannot create a file link here: {e}");
            return;
        }
        let (release, dev) = dev_pair(&profile, std::slice::from_ref(&dotfiles), fence);
        assert!(release.check(&link).is_ok());
        assert_eq!(dev.check(&link), Err(Refusal::DevBuild));
    }

    /// Every link along the way counts, not only the first and the last name: a project's link into a closed folder of
    /// the profile, itself a link back out to another project, is refused.
    #[test]
    fn a_dev_build_checks_every_link_along_the_way() {
        let (dir, profile, _release, fence) = dev_setup();
        let outside = canonical(dir.path());
        let (project, other) = (outside.join("proj"), outside.join("other"));
        fs::create_dir_all(&project).unwrap();
        fs::create_dir_all(other.join("x")).unwrap();
        let made = link_dir(&profile.join("notes"), &other.join("x"))
            .and_then(|()| link_dir(&project.join("a"), &profile.join("notes")));
        if let Err(e) = made {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let (release, dev) = dev_pair(&profile, &[project.clone(), other], fence);
        let file = project.join("a").join("x.md");
        assert!(release.check(&file).is_ok());
        assert_eq!(dev.check(&file), Err(Refusal::DevBuild));
    }

    /// A project that is a link stays open by the path as asked: the fence closes the real CLI folders, not a project
    /// because of how it is reached.
    #[test]
    fn a_dev_build_still_writes_a_project_that_is_a_link() {
        let (dir, profile, _release, fence) = dev_setup();
        let real = canonical(dir.path()).join("real");
        fs::create_dir_all(&real).unwrap();
        if let Err(e) = link_dir(&profile.join("proj"), &real) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let (_release, dev) = dev_pair(&profile, &[profile.join("proj")], fence);
        for file in [
            profile.join("proj").join("AGENTS.md"),
            profile.join("proj").join(".claude").join("settings.json"),
        ] {
            assert!(dev.check(&file).is_ok(), "{}", file.display());
        }
    }

    /// A dev build refuses a distro's agent folders in its usual homes by the path's shape alone, with no lookup: a
    /// project at the home itself, in a fresh `~/.marshell-dev`, opens none of them. The project's own files stay
    /// open.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_refuses_any_distros_agent_folders_by_shape() {
        let (_dir, _profile, release, fence) = dev_setup();
        let home = r"\\wsl.localhost\MarshellTestDistro\home\me";
        let root = r"\\wsl$\MarshellTestDistro\root";
        let release = release.with_unread(&[PathBuf::from(home), PathBuf::from(root)]);
        let dev = release.clone().fenced(fence);
        for file in [
            format!(r"{home}\.claude\settings.json"),
            format!(r"{home}\.codex\hooks.json"),
            format!(r"{home}\.gemini\config\hooks.json"),
            format!(r"{home}\.qwen\settings.json"),
            format!(r"{home}\.copilot\settings.json"),
            format!(r"{home}\.claude.json"),
            r"\\wsl.localhost\MarshellTestDistro\home\me\.codex\config.toml".to_string(),
            r"\\?\UNC\wsl.localhost\MarshellTestDistro\home\me\.claude\settings.json".to_string(),
            format!(r"{root}\.codex\config.toml"),
        ] {
            let file = PathBuf::from(&file);
            assert!(release.check(&file).is_ok(), "{file:?}");
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{file:?}");
        }
        for file in [
            format!(r"{home}\proj\AGENTS.md"),
            format!(r"{home}\proj\.claude\settings.json"),
        ] {
            assert!(dev.check(Path::new(&file)).is_ok(), "{file}");
        }
    }

    /// `USERPROFILE` above the real profile, or at a drive's root, is no scratch profile: it opens nothing beside the
    /// profile either.
    #[test]
    fn a_scratch_profile_that_holds_the_real_one_or_a_drive_opens_nothing() {
        let (dir, profile, release, mut fence) = dev_setup();
        let above = canonical(dir.path());
        fence.scratch_profile = Some(above.clone());
        let dev = release.clone().fenced(fence.clone());
        assert_eq!(
            dev.check(&above.join("beside").join("x.json")),
            Err(Refusal::OutsideAllowed)
        );
        assert_eq!(dev.check(&profile.join("x.json")), Err(Refusal::DevBuild));

        let root: PathBuf = above.ancestors().last().unwrap().to_path_buf();
        fence.scratch_profile = Some(root.clone());
        let dev = release.clone().fenced(fence.clone());
        assert_eq!(
            dev.check(&above.join("beside").join("x.json")),
            Err(Refusal::OutsideAllowed)
        );

        // A scratch path off the PC's drives (a share, a WSL distro's) opens nothing, as a home variable there doesn't.
        #[cfg(windows)]
        {
            let share = PathBuf::from(r"\\wsl.localhost\MarshellTestDistro\home\u");
            fence.scratch_profile = Some(share.clone());
            fence.claude_settings = Some(share.join("claude.json"));
            let dev = release.fenced(fence);
            // The distro's `.claude` is refused as the real CLI folder it is, whatever names it.
            assert_eq!(
                dev.check(&share.join(".claude").join("settings.json")),
                Err(Refusal::DevBuild)
            );
            assert_eq!(dev.check(&share.join("claude.json")), Err(Refusal::OutsideAllowed));
        }
    }

    /// A distro's agent folders are its real CLI configs, and no scratch variable moves them: a dev build opens none.
    /// A home a test pinned is a plain folder and stays open.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_refuses_a_distros_cli_configs() {
        let (_dir, profile, release, fence) = dev_setup();
        let base = r"\\wsl.localhost\MarshellTestDistro\home\u";
        let pinned = profile.join("AppData").join("Local").join("Temp").join("distro");
        let homes = [
            distro_home("MarshellTestDistro", base),
            DistroHome {
                distro: "MarshellPinnedDistro".to_string(),
                home: pinned.clone(),
                pinned: true,
            },
        ];
        let dev = release.fenced(fence).with_distro_homes(&homes);
        let real = PathBuf::from(format!(r"{base}\.claude\settings.json"));
        assert_eq!(dev.check(&real), Err(Refusal::DevBuild));
        assert!(dev.check(&pinned.join(".claude").join("settings.json")).is_ok());
    }

    #[cfg(windows)]
    #[test]
    fn a_dev_fence_reads_the_scratch_variables() {
        let os = Some(PathBuf::from(r"D:\u\me"));
        let fence = DevFence::from_parts(
            &vars(&[
                ("USERPROFILE", r"D:\lc\home"),
                ("MARSHELL_CLAUDE_SETTINGS", r"D:\lc\claude.json"),
            ]),
            os.clone(),
            true,
        );
        assert_eq!(
            fence,
            DevFence {
                profile: Some(PathBuf::from(r"D:\u\me")),
                scratch_profile: Some(PathBuf::from(r"D:\lc\home")),
                claude_settings: Some(PathBuf::from(r"D:\lc\claude.json")),
                real_named: Vec::new(),
            }
        );
        // Unset, blank, or the real profile by another case: no scratch at all.
        for env in [
            vars(&[]),
            vars(&[("USERPROFILE", "  "), ("MARSHELL_CLAUDE_SETTINGS", "")]),
            vars(&[("USERPROFILE", r"d:\U\ME\")]),
        ] {
            let fence = DevFence::from_parts(&env, os.clone(), true);
            assert_eq!((fence.scratch_profile, fence.claude_settings), (None, None));
        }
        // With no profile from the system, `USERPROFILE` is taken as the real one; with neither, there is none and
        // nothing opens.
        let fence = DevFence::from_parts(&vars(&[("USERPROFILE", r"D:\u\me")]), None, true);
        assert_eq!(
            (fence.profile, fence.scratch_profile),
            (Some(PathBuf::from(r"D:\u\me")), None)
        );
        let none = DevFence::from_parts(&vars(&[("MARSHELL_CLAUDE_SETTINGS", r"D:\lc\claude.json")]), None, true);
        assert_eq!((none.profile, none.claude_settings), (None, None));
    }

    /// `path`, a folder on a drive, as a WSL distro's `/mnt/<drive>` spells it through the distro's share.
    #[cfg(windows)]
    fn through_mnt(distro: &str, path: &Path) -> PathBuf {
        let linux = crate::wsl::to_linux(distro, path).unwrap();
        assert!(linux.starts_with("/mnt/"), "{linux}");
        PathBuf::from(format!(r"\\wsl.localhost\{distro}{}", linux.replace('/', r"\")))
    }

    /// `path`, a folder on a drive, through `prefix` and the drive's admin share: `\\localhost\` makes
    /// `\\localhost\C$\...`.
    #[cfg(windows)]
    fn through_admin_share(prefix: &str, path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        let (drive, rest) = text.split_once(':').unwrap();
        PathBuf::from(format!(r"{prefix}{drive}${rest}"))
    }

    /// Other spellings of the real profile: a WSL distro's `/mnt/c` and an admin share (`\\localhost\C$`) are the
    /// profile's own folders, so a dev build refuses its real `.claude` by them even where a project covers them. Any
    /// other share into the profile is refused too, and a `/mnt/d/work` project off the profile stays open.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_refuses_the_profile_by_its_other_spellings() {
        let (dir, profile, _release, fence) = dev_setup();
        let distro = "MarshellTestDistro";
        let below_drive = profile.to_string_lossy().split_once(r":\").unwrap().1.to_string();
        let mut prefixes = vec![
            r"\\localhost\".to_string(),
            r"\\127.0.0.1\".to_string(),
            r"\\?\UNC\localhost\".to_string(),
        ];
        prefixes.extend(std::env::var("COMPUTERNAME").ok().map(|pc| format!(r"\\{pc}\")));
        let mut shared: Vec<PathBuf> = prefixes.iter().map(|p| through_admin_share(p, &profile)).collect();
        // A share named `Users` of `C:\Users`: no text tells a share into the profile from any other share.
        shared.push(PathBuf::from(format!(r"\\localhost\{below_drive}")));
        // Every spelling is opened as a project of its own; the WSL ones through a distro that isn't running.
        let mnt_profile = through_mnt(distro, &profile);
        let mnt_outside = through_mnt(distro, &canonical(dir.path()).join("work"));
        let unread = [mnt_profile.clone(), mnt_outside.clone()];
        let (release, dev) = dev_pair(&profile, &shared, fence);
        let (release, dev) = (release.with_unread(&unread), dev.with_unread(&unread));
        let mut refused: Vec<PathBuf> = shared.iter().map(|folder| folder.join(".claude")).collect();
        refused.push(mnt_profile.join(".claude"));
        for folder in &refused {
            let file = folder.join("settings.json");
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
        // With no project over them (a release build refuses them anyway), a dev build refuses these as the profile's
        // too: `/MNT/C` in capitals, the device form of an admin share, and a volume's device path.
        let upper = mnt_profile.to_string_lossy().replace(r"\mnt\", r"\MNT\").to_uppercase();
        for folder in [
            PathBuf::from(upper),
            through_admin_share(r"\\.\UNC\localhost\", &profile),
            PathBuf::from(format!(
                r"\\?\Volume{{00000000-0000-0000-0000-000000000000}}\{below_drive}"
            )),
        ] {
            let file = folder.join(".claude").join("settings.json");
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
        let open = mnt_outside.join("AGENTS.md");
        assert!(dev.check(&open).is_ok(), "{}", open.display());
    }

    /// A WSL project at `/mnt/c/Users/me/code/app`, in the profile, stays open in a dev build, as the same folder by
    /// its drive spelling is: the fence reads it as `C:\Users\me\code\app`, a folder narrower than the profile.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_still_writes_a_wsl_project_in_the_profile() {
        let (_dir, profile, _release, fence) = dev_setup();
        let project = through_mnt("MarshellTestDistro", &profile.join("code").join("app"));
        let (_release, dev) = dev_pair(&profile, &[], fence);
        let dev = dev.with_unread(std::slice::from_ref(&project));
        let file = project.join("AGENTS.md");
        assert!(dev.check(&file).is_ok(), "{}", file.display());
    }

    /// A dev build that finds no profile (the OS reports none and `USERPROFILE` is unset) can't tell a real CLI config
    /// from any other folder, so it fails closed: a permanent `CODEX_HOME=D:\codex`, which `agent_homes` opens as
    /// `for_home` does, is refused, and so is a project's file, live check or not.
    #[test]
    fn a_dev_build_with_no_profile_refuses_every_write() {
        let dir = tempfile::tempdir().unwrap();
        let root = canonical(dir.path());
        let (codex, project, home) = (root.join("codex"), root.join("proj"), root.join("home"));
        let codex_text = codex.to_string_lossy().into_owned();
        let env = move |name: &str| (name == "CODEX_HOME").then(|| codex_text.clone());
        let mut allowed = agent_homes(&env, &home).open;
        assert_eq!(allowed, std::slice::from_ref(&codex));
        allowed.push(project.clone());
        let release = Guard::new(allowed, vec![], home);
        for scratch in [false, true] {
            let dev = release.clone().fenced(DevFence::from_parts(&env, None, scratch));
            for file in [codex.join("hooks.json"), project.join("AGENTS.md")] {
                assert!(release.check(&file).is_ok(), "{}", file.display());
                assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
            }
        }
    }

    /// The owner's ruling (2026-12-05): on a plain dev run (`MARSHELL_HOME` defaulted) the CLI home variables are the
    /// person's real configs, so they open nothing and what they name is refused. Beside a scratch home (a live check)
    /// they are scratch homes and open.
    #[cfg(windows)]
    #[test]
    fn a_plain_dev_run_reads_the_cli_home_variables_as_real_configs() {
        let os = Some(PathBuf::from(r"D:\u\me"));
        let env = vars(&[
            ("USERPROFILE", r"D:\other"),
            ("MARSHELL_CLAUDE_SETTINGS", r"D:\lc\claude.json"),
            ("CODEX_HOME", r"D:\codex"),
        ]);
        let plain = DevFence::from_parts(&env, os.clone(), false);
        assert_eq!((plain.scratch_profile, plain.claude_settings), (None, None));
        for named in [
            r"D:\lc\claude.json",
            r"D:\other\.claude",
            r"D:\other\.gemini",
            r"D:\codex",
        ] {
            assert!(plain.real_named.contains(&PathBuf::from(named)), "{named}");
        }
        let live = DevFence::from_parts(&env, os, true);
        assert!(live.real_named.is_empty());
        assert_eq!(live.claude_settings, Some(PathBuf::from(r"D:\lc\claude.json")));
    }

    /// A plain dev run refuses what `CODEX_HOME` and `MARSHELL_CLAUDE_SETTINGS` name outside the profile (a permanently
    /// set `CODEX_HOME=D:\codex` is the person's real config); a live check's dev run writes them.
    #[test]
    fn a_plain_dev_run_refuses_a_cli_home_variable_a_live_check_opens() {
        let (dir, profile, _release, _fence) = dev_setup();
        let outside = canonical(dir.path());
        let (codex, settings) = (outside.join("codex"), outside.join("lc").join("claude.json"));
        let (codex_text, settings_text) = (
            codex.to_string_lossy().into_owned(),
            settings.to_string_lossy().into_owned(),
        );
        let env = move |name: &str| match name {
            "CODEX_HOME" => Some(codex_text.clone()),
            "MARSHELL_CLAUDE_SETTINGS" => Some(settings_text.clone()),
            _ => None,
        };
        for scratch in [true, false] {
            let fence = DevFence::from_parts(&env, Some(profile.clone()), scratch);
            // The guard opens the `CODEX_HOME` folder, as `for_home` does through `agent_homes`.
            let (_release, dev) = dev_pair(&profile, std::slice::from_ref(&codex), fence);
            for file in [codex.join("hooks.json"), settings.clone()] {
                if scratch {
                    assert!(dev.check(&file).is_ok(), "{}", file.display());
                } else {
                    assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
                }
            }
        }
    }

    /// `~\.claude` a junction to `.claude` in a dotfiles project: a write asked by the project's own path, with no link
    /// along it, is still the real Claude Code settings. Only the closed folder's resolved name (`both_names`) sees it.
    #[test]
    fn a_dev_build_refuses_a_real_cli_folder_asked_by_its_link_target() {
        let (dir, profile, _release, fence) = dev_setup();
        let dotfiles = canonical(dir.path()).join("dotfiles");
        fs::create_dir_all(dotfiles.join(".claude")).unwrap();
        if let Err(e) = link_dir(&profile.join(".claude"), &dotfiles.join(".claude")) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let (release, dev) = dev_pair(&profile, std::slice::from_ref(&dotfiles), fence);
        let file = dotfiles.join(".claude").join("settings.json");
        assert!(release.check(&file).is_ok());
        assert_eq!(dev.check(&file), Err(Refusal::DevBuild));
    }

    /// On a plain dev run `CODEX_HOME` names the real Codex config. When it names a link, a write asked by where the
    /// link leads is refused too: `real_named` is matched by its resolved name (`both_names`).
    #[test]
    fn a_plain_dev_run_refuses_a_cli_home_variable_link_asked_by_its_target() {
        let (dir, profile, _release, _fence) = dev_setup();
        let outside = canonical(dir.path());
        let (link, target) = (outside.join("codex-link"), outside.join("codex"));
        fs::create_dir_all(&target).unwrap();
        if let Err(e) = link_dir(&link, &target) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let link_text = link.to_string_lossy().into_owned();
        let env = move |name: &str| (name == "CODEX_HOME").then(|| link_text.clone());
        let fence = DevFence::from_parts(&env, Some(profile.clone()), false);
        // The guard opens the `CODEX_HOME` folder, as `for_home` does through `agent_homes`: where the link leads.
        let (release, dev) = dev_pair(&profile, std::slice::from_ref(&link), fence);
        let file = target.join("hooks.json");
        assert!(release.check(&file).is_ok());
        assert_eq!(dev.check(&file), Err(Refusal::DevBuild));
    }

    // ---- a dev build's allow-list (the owner's ruling of 2026-12-05) ----

    /// A live check's layout in a temp folder (`out`): a stand-in for the real profile (`me`), and a scratch folder in
    /// its temp folder holding a scratch root for each variable a live check sets.
    struct Live {
        _dir: tempfile::TempDir,
        /// The temp folder, outside the profile.
        out: PathBuf,
        profile: PathBuf,
        vars: Vec<(&'static str, PathBuf)>,
    }

    const PROFILE_VAR: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

    fn live() -> Live {
        let dir = tempfile::tempdir().unwrap();
        let out = canonical(dir.path());
        let profile = out.join("me");
        let lc = profile.join("AppData").join("Local").join("Temp").join("lc");
        let vars = vec![
            ("MARSHELL_HOME", lc.join("home")),
            ("MARSHELL_DEFAULT_FOLDER", lc.join("projects")),
            ("MARSHELL_CLAUDE_SETTINGS", lc.join("claude").join("settings.json")),
            ("CLAUDE_CONFIG_DIR", lc.join("claude-config")),
            ("CODEX_HOME", lc.join("codex")),
            ("COPILOT_HOME", lc.join("copilot")),
            ("QWEN_HOME", lc.join("qwen")),
            (PROFILE_VAR, lc.join("user")),
        ];
        for (name, path) in &vars {
            let folder = if *name == "MARSHELL_CLAUDE_SETTINGS" {
                path.parent().unwrap()
            } else {
                path.as_path()
            };
            fs::create_dir_all(folder).unwrap();
        }
        Live {
            _dir: dir,
            out,
            profile,
            vars,
        }
    }

    impl Live {
        fn var(&self, name: &str) -> PathBuf {
            self.vars.iter().find(|(n, _)| *n == name).unwrap().1.clone()
        }

        fn set(&mut self, name: &'static str, path: PathBuf) {
            self.vars.retain(|(n, _)| *n != name);
            self.vars.push((name, path));
        }

        fn env(&self) -> Box<dyn Fn(&str) -> Option<String>> {
            let vars: Vec<(String, String)> = self
                .vars
                .iter()
                .map(|(n, p)| (n.to_string(), p.to_string_lossy().into_owned()))
                .collect();
            Box::new(move |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
        }

        /// The guard a release build makes here with these projects open, as `for_home` does (the profile, Marshell's
        /// `agents` and `instructions`, the projects, the CLI home variables' folders), and the same guard a dev build
        /// fences; `scratch` says whether `MARSHELL_HOME` is a scratch home.
        fn guards(&self, projects: &[PathBuf], scratch: bool) -> (Guard, Guard) {
            let home = self.var("MARSHELL_HOME");
            let env = self.env();
            let mut allowed = vec![self.profile.clone(), home.join("agents"), home.join("instructions")];
            allowed.extend(projects.iter().cloned());
            allowed.extend(agent_homes(&*env, &home).open);
            let release = Guard::new(allowed, vec![], home);
            let fence = DevFence::from_parts(&*env, Some(self.profile.clone()), scratch);
            let dev = release.clone().fenced(fence);
            (release, dev)
        }
    }

    /// Beside a scratch home, a dev build writes under each scratch root, also through a junction that lands inside
    /// one, as a release build does.
    #[test]
    fn a_dev_build_with_a_scratch_home_writes_under_each_scratch_root() {
        let l = live();
        let app = l.var("MARSHELL_DEFAULT_FOLDER").join("app");
        let sub = l.var("CODEX_HOME").join("sub");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&sub).unwrap();
        let linked = app.join("linked");
        let junction = link_dir(&linked, &sub);
        let (release, dev) = l.guards(std::slice::from_ref(&app), true);
        let home = l.var("MARSHELL_HOME");
        let mut open = vec![
            home.join("agents").join("x.md"),
            home.join("instructions").join("x.md"),
            app.join("AGENTS.md"),
            app.join(".claude").join("settings.json"),
            l.var("MARSHELL_CLAUDE_SETTINGS"),
            l.var("CLAUDE_CONFIG_DIR")
                .join("skills")
                .join("marshell")
                .join("SKILL.md"),
            l.var("CODEX_HOME").join("hooks.json"),
            l.var("COPILOT_HOME").join("settings.json"),
            l.var("QWEN_HOME").join("settings.json"),
            l.var(PROFILE_VAR).join(".gemini").join("config").join("hooks.json"),
        ];
        match junction {
            Ok(()) => open.push(linked.join("x.json")),
            Err(e) => eprintln!("skipped the junction case: cannot create a junction here: {e}"),
        }
        for file in open {
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert!(dev.check(&file).is_ok(), "{}", file.display());
        }
    }

    /// Beside a scratch home, a dev build refuses whatever is outside its roots, by every spelling the reviews of #323
    /// found to reach the real profile, though a release build opens each: a project outside the roots, its `\\?\`
    /// form, a WSL distro's `/mnt/c` and `/c` (`[automount] root = /`) mounts, the profile through a junction out of
    /// it and its link's target. Admin shares and other shares are refused too.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_with_a_scratch_home_refuses_every_spelling_outside_its_roots() {
        let l = live();
        let dotfiles = l.out.join("dotfiles");
        let project = l.out.join("proj");
        for folder in [dotfiles.join("claude"), dotfiles.join(".codex"), project.clone()] {
            fs::create_dir_all(folder).unwrap();
        }
        let junctions = link_dir(&l.profile.join(".claude"), &dotfiles.join("claude"))
            .and_then(|()| link_dir(&l.profile.join(".codex"), &dotfiles.join(".codex")));
        let profile_text = l.profile.to_string_lossy().into_owned();
        let (drive, below) = profile_text.split_once(r":\").unwrap();
        let drive = drive.to_ascii_lowercase();
        let distro = "MarshellTestDistro";
        let mnt = PathBuf::from(format!(r"\\wsl.localhost\{distro}\mnt\{drive}\{below}"));
        let root_mount = PathBuf::from(format!(r"\\wsl.localhost\{distro}\{drive}\{below}"));
        let unread = [mnt.clone(), root_mount.clone()];
        let (release, dev) = l.guards(&[project.clone(), dotfiles.clone()], true);
        let (release, dev) = (release.with_unread(&unread), dev.with_unread(&unread));
        let mut both = vec![
            project.join("AGENTS.md"),
            PathBuf::from(format!(r"\\?\{}", project.join("AGENTS.md").display())),
            mnt.join(".claude").join("settings.json"),
            root_mount.join(".claude").join("settings.json"),
            root_mount.join("code").join("AGENTS.md"),
        ];
        match junctions {
            Ok(()) => both.extend([
                l.profile.join(".claude").join("settings.json"),
                dotfiles.join(".codex").join("config.toml"),
            ]),
            Err(e) => eprintln!("skipped the junction cases: cannot create a junction here: {e}"),
        }
        for file in &both {
            assert!(release.check(file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(file), Err(Refusal::DevBuild), "{}", file.display());
        }
        let claude = l.profile.join(".claude").join("settings.json");
        for file in [
            through_admin_share(r"\\localhost\", &claude),
            through_admin_share(r"\\?\UNC\localhost\", &claude),
            PathBuf::from(r"\\localhost\marshell-no-share\x.json"),
        ] {
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }

    /// A junction inside a scratch root that leads out of it is refused, to a folder a release build opens or to the
    /// real profile's own CLI folder.
    #[test]
    fn a_junction_in_a_scratch_root_that_leads_out_of_it_is_refused() {
        let l = live();
        let elsewhere = l.out.join("elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        fs::create_dir_all(l.profile.join(".claude")).unwrap();
        let codex = l.var("CODEX_HOME");
        let made = link_dir(&codex.join("out"), &elsewhere)
            .and_then(|()| link_dir(&codex.join("real"), &l.profile.join(".claude")));
        if let Err(e) = made {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        let (release, dev) = l.guards(std::slice::from_ref(&elsewhere), true);
        for file in [
            codex.join("out").join("hooks.json"),
            codex.join("real").join("settings.json"),
        ] {
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }

    /// A plain dev run (no scratch home) has no roots: it writes nothing, not a project, not Marshell's own folders,
    /// and not what the CLI home variables name.
    #[test]
    fn a_plain_dev_run_writes_nothing() {
        let l = live();
        let app = l.profile.join("code").join("app");
        let (release, dev) = l.guards(std::slice::from_ref(&app), false);
        for file in [
            app.join("AGENTS.md"),
            l.var("MARSHELL_HOME").join("agents").join("x.md"),
            l.var("MARSHELL_DEFAULT_FOLDER").join("app").join("AGENTS.md"),
            l.var("MARSHELL_CLAUDE_SETTINGS"),
            l.var("CODEX_HOME").join("hooks.json"),
            l.var("QWEN_HOME").join("settings.json"),
            l.var(PROFILE_VAR).join(".claude").join("settings.json"),
        ] {
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }

    /// A scratch root that is the real profile, holds it, is a junction to it, or holds where one of its CLI folders
    /// really is, opens nothing.
    #[test]
    fn a_scratch_root_that_is_or_holds_the_real_profile_opens_nothing() {
        let mut l = live();
        let dots = l.out.join("dots");
        fs::create_dir_all(dots.join("claude")).unwrap();
        let app = l.profile.join("code").join("app");
        fs::create_dir_all(&app).unwrap();
        let link_me = l.out.join("link-me");
        let made =
            link_dir(&link_me, &l.profile).and_then(|()| link_dir(&l.profile.join(".claude"), &dots.join("claude")));
        if let Err(e) = made {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        // The profile itself, a folder above it, a junction to it, and where its `.claude` really is.
        l.set("CODEX_HOME", l.profile.clone());
        l.set("MARSHELL_DEFAULT_FOLDER", l.out.clone());
        l.set("QWEN_HOME", link_me.clone());
        l.set("COPILOT_HOME", dots.clone());
        let beside = l.out.join("beside");
        let (release, dev) = l.guards(&[app.clone(), beside.clone()], true);
        for file in [
            l.profile.join("notes.json"),
            beside.join("AGENTS.md"),
            link_me.join("code").join("app").join("AGENTS.md"),
            dots.join("other.json"),
        ] {
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }
}
