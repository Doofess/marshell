//! Which paths the config service may write. Only the user's home folder, a project folder,
//! `<stackade home>/agents`, `<stackade home>/instructions` and the agent folders of a WSL distro whose home was looked up are open.
//! Managed and organization paths are always refused, and so is the rest of the StackADE home.
//! The folder a CLI's home variable names is open too, unless it holds the user profile or StackADE's home: such a
//! variable opens nothing, and the refusal names it. Elevation is never run.
//! A dev build writes only under its scratch roots, and never without them (`DevFence`).

use crate::projects::{canonical, is_inside, same_path};
use stackade_protocol::brand;
use std::path::{Component, Path, PathBuf};

/// File names an organization uses to manage a CLI. They are refused wherever they are.
pub const MANAGED_NAMES: [&str; 3] = ["managed-settings.json", "managed-mcp.json", "managed_config.toml"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NotAbsolute,
    Managed,
    OutsideAllowed,
    StackadeOwn,
    /// A dev build's fence (`DevFence`): the path is outside the dev build's scratch roots.
    DevBuild,
}

/// What a dev build (`pnpm tauri dev`) may write, so a dev run never points an installed StackADE's hooks at itself
/// (#307). The app says it is a dev build when it starts the core (`CoreConfig::dev_build`); nothing in the core reads
/// `cfg(debug_assertions)`, because tests are debug builds too.
///
/// An allow-list, by the owner's ruling of 2026-12-05: a dev build writes only inside a scratch root, and refuses
/// everything else (`Refusal::DevBuild`), a project, a share and a WSL distro's folder included. A deny-list of the real
/// profile's spellings kept opening holes (#323's reviews). The scratch roots exist only in a live check
/// (`STACKADE_LIVE_CHECK=1`, the owner's second ruling of that day) whose `STACKADE_HOME` names a scratch home
/// (`paths::scratch_home_from`): then they are `STACKADE_HOME`,
/// `STACKADE_DEFAULT_FOLDER`, the folder `STACKADE_CLAUDE_SETTINGS` is in, the folders `CLAUDE_CONFIG_DIR` and
/// `CODEX_HOME` name (as each CLI's adapter reads them), and `USERPROFILE` (`HOME`
/// elsewhere) when it isn't the real profile. On a plain dev run there are none, so it previews but never writes.
/// Which roots count, and how a path is matched, is `Guard::fenced`.
///
/// With no profile at all (the OS reports none and `USERPROFILE` is unset) nothing tells a scratch root from the real
/// profile, so there are no roots and every write is refused (#323's review).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevFence {
    /// The real user profile: the folder the OS reports (`dirs::home_dir`), which `USERPROFILE` doesn't move. None when
    /// there is none: then every write is refused.
    pub profile: Option<PathBuf>,
    /// The scratch roots as the variables name them, before `Guard::fenced` resolves and checks them. Empty on a plain
    /// dev run.
    pub roots: Vec<PathBuf>,
    /// Beside a scratch home: `USERPROFILE` (`HOME` elsewhere) when it names another folder than the real profile, a
    /// live check's scratch profile, where the adapters find every CLI's `~` folders. The guard opens it too.
    pub scratch_profile: Option<PathBuf>,
    /// Beside a scratch home: `STACKADE_CLAUDE_SETTINGS`, a scratch Claude Code settings file. The guard opens it too.
    pub claude_settings: Option<PathBuf>,
}

impl DevFence {
    /// The fence of this process: the profile the OS reports, and the variables as they are set. `scratch`
    /// (`paths::scratch_home`) says whether `STACKADE_HOME` names a live check's scratch home.
    pub fn from_env(scratch: bool) -> Self {
        Self::from_parts(&|k| std::env::var(k).ok(), dirs::home_dir(), scratch)
    }

    /// `from_env` with the variables and the OS's profile passed in. A blank variable is unset, and a `USERPROFILE`
    /// (`HOME` elsewhere) that is the real profile is no scratch one. With no profile from the OS, `USERPROFILE` is
    /// the real profile; with neither there is no profile, and the fence refuses every write (`profile` None).
    /// Roots are read only when `scratch` says so, `env` marks a live check (`paths::live_check_var`) and
    /// `STACKADE_HOME` in `env` is a scratch home too, so no caller opens them outside a live check or beside
    /// `~/.stackade` or `~/.stackade-dev`.
    pub fn from_parts(env: &dyn Fn(&str) -> Option<String>, os_profile: Option<PathBuf>, scratch: bool) -> Self {
        let named = |name: &str| {
            env(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let user = named(PROFILE_VAR);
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
                        roots: Vec::new(),
                        scratch_profile: None,
                        claude_settings: None,
                    };
                }
            },
        };
        let home = named(&brand::env_var("HOME"));
        // Only in a live check (`STACKADE_LIVE_CHECK=1`): without it, a permanently set `STACKADE_HOME` and CLI home
        // variables open nothing (the owner's ruling of 2026-12-05).
        let live_check = crate::paths::live_check_from(env(&crate::paths::live_check_var()).as_deref());
        let scratch = scratch
            && crate::paths::scratch_home_from(home.clone().map(PathBuf::into_os_string), live_check, Some(&profile));
        if !scratch {
            return Self {
                profile: Some(profile),
                roots: Vec::new(),
                scratch_profile: None,
                claude_settings: None,
            };
        }
        let claude_settings = named(&brand::env_var("CLAUDE_SETTINGS"));
        let mut roots: Vec<PathBuf> = home
            .into_iter()
            .chain(named(&brand::env_var("DEFAULT_FOLDER")))
            .collect();
        roots.extend(claude_settings.as_deref().and_then(Path::parent).map(Path::to_path_buf));
        roots.extend(named_homes(env, &profile).into_iter().filter_map(|(_, folder)| folder));
        roots.extend(scratch_profile.clone());
        Self {
            profile: Some(profile),
            roots,
            scratch_profile,
            claude_settings,
        }
    }
}

/// The variable that names the user profile, which the CLI adapters read for `~`.
const PROFILE_VAR: &str = if cfg!(windows) { "USERPROFILE" } else { "HOME" };

/// The real profile's folders and files a dev build's scratch root must not be, hold or be inside: every CLI's own
/// config, and StackADE's own homes. A root that is one of them, or holds one, would open the real configs.
/// `scratch_roots` guards the homes under the old name with them: the owner's backup (#722), `paths::OLD_HOME_DIR_NAMES`.
const PROFILE_GUARDED: [&str; 9] = [
    ".claude",
    ".claude.json",
    ".codex",
    ".gemini",
    // Kept though StackADE writes nothing for them (#353): Qwen Code and Copilot CLI, recognised harnesses a live check
    // may start, read these real folders, so no scratch root may be, hold or sit inside one.
    ".qwen",
    ".copilot",
    ".agents",
    brand::HOME_DIR_NAME,
    brand::DEV_HOME_DIR_NAME,
];

/// Where a write to `path` really lands, or None when that can't be told, which a dev build's fence refuses. `path`
/// must be absolute and free of `..`. Its deepest part that exists is resolved by the OS (`canonicalize`: links,
/// junctions, short names, the share behind a mapped drive), and the parts that don't exist yet are added as written.
/// A part that exists and can't be resolved (a link whose target is gone), or that can't be looked at for any reason
/// but being absent, gives None.
///
/// So does, by its text alone, a part Windows opens by another name (`odd_part`): the parts that don't exist are kept
/// as written, and `C:\x\.codex.` would be compared as itself while Windows creates `C:\x\.codex` (#323's review).
fn resolve_strictly(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let parts: Vec<Component> = path.components().filter(|c| *c != Component::CurDir).collect();
    if parts.contains(&Component::ParentDir) || parts.iter().any(odd_part) {
        return None;
    }
    for split in (1..=parts.len()).rev() {
        let base: PathBuf = parts[..split].iter().collect();
        match std::fs::symlink_metadata(&base) {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return None,
        }
        let mut out = plain(&std::fs::canonicalize(&base).ok()?);
        for part in &parts[split..] {
            let Component::Normal(name) = part else {
                return None;
            };
            out.push(name);
        }
        return Some(out);
    }
    None
}

/// Whether a path part is one Windows opens by another name: it ends in a dot or a space, which Windows drops, or it
/// holds a `:`, which names a stream of a file or folder (`x::$INDEX_ALLOCATION` is the folder `x`). A drive's own
/// `C:` is a prefix, not a part. Only Windows does so, as with `os_spelling` and `is_managed_name`: elsewhere such a
/// name is opened as written (#323's review).
fn odd_part(part: &Component) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let Component::Normal(name) = part else {
        return false;
    };
    let name = name.to_string_lossy();
    name.ends_with(['.', ' ']) || name.contains(':')
}

/// `path` as written, tidied, and where it really is (`resolve_strictly`) when that can be told.
fn names_of(path: &Path) -> Vec<PathBuf> {
    let mut names = vec![PathBuf::from(tidy_text(path))];
    names.extend(resolve_strictly(path));
    names
}

/// The scratch roots that count, each where it really is (`resolve_strictly`). A root counts only when it is on a
/// drive of this PC as written and where it really is, is no drive's root, does not hold or equal the real `profile`,
/// and is not, does not hold and is not inside any of the profile's guarded folders (`PROFILE_GUARDED` and
/// `paths::OLD_HOME_DIR_NAMES`), each by its text and where it really is. So a "scratch" root that is really the
/// profile, or a link to it, opens nothing, while a root inside the profile, such as a live check's folder in `%TEMP%`,
/// counts.
/// A guarded folder that is a link whose target is gone is guarded where that target would be too (`guarded_names`);
/// when that can't be told, no root counts.
fn scratch_roots(profile: &Path, named: &[PathBuf]) -> Vec<PathBuf> {
    let profiles = names_of(profile);
    let guarded: Option<Vec<Vec<PathBuf>>> = profiles
        .iter()
        .flat_map(|profile| {
            let names = PROFILE_GUARDED.iter().chain(&crate::paths::OLD_HOME_DIR_NAMES);
            names.map(move |name| profile.join(name))
        })
        .map(|folder| guarded_names(&folder))
        .collect();
    // Fails closed: a guarded folder whose place can't be told could be any root.
    let Some(guarded) = guarded.map(|names| names.concat()) else {
        return Vec::new();
    };
    named
        .iter()
        // By the text first, so a share or a distro's folder is never opened to find out (that could start a distro).
        .filter(|root| on_a_drive(root))
        .filter_map(|root| resolve_strictly(root))
        .filter(|root| on_a_drive(root) && !crate::projects::is_root(root))
        .filter(|root| !profiles.iter().any(|profile| text_inside(profile, root)))
        .filter(|root| {
            !guarded
                .iter()
                .any(|folder| text_inside(folder, root) || text_inside(root, folder))
        })
        .collect()
}

/// The names a guarded folder of the real profile goes by: its text, and where it really is when that can be told
/// (`names_of`). A folder that exists but can't be resolved, such as a junction to a folder that is gone, is named by
/// its link's target too, as far as that resolves, since the CLI reads that target once a write creates it (#323's
/// review). None when the folder can't be looked at, or is such a link and its target can't be told, which includes a
/// target not spelt with a drive letter.
fn guarded_names(folder: &Path) -> Option<Vec<PathBuf>> {
    match std::fs::symlink_metadata(folder) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(names_of(folder)),
        Err(_) => return None,
        Ok(_) => {}
    }
    let mut names = vec![PathBuf::from(tidy_text(folder))];
    if let Some(real) = resolve_strictly(folder) {
        names.push(real);
        return Some(names);
    }
    let target = plain(&std::fs::read_link(folder).ok()?);
    // A relative link's target is beside the link.
    let target = PathBuf::from(tidy_text(&folder.parent()?.join(target)));
    // Fails closed: a target with no drive letter can still be a local folder (`\\?\Volume{…}\x`, `\\localhost\C$\x`)
    // that a root names by its drive letter, and it isn't opened to find out (that could start a WSL distro).
    if !on_a_drive(&target) {
        return None;
    }
    names.push(resolve_strictly(&target)?);
    names.push(target);
    Some(names)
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

/// The folders of a WSL distro's home that hold the agent CLIs' settings: nothing else in the distro is open.
/// Only the three supported harnesses': StackADE writes nothing for a recognised harness (#353).
const DISTRO_AGENT_FOLDERS: [&str; 3] = [".claude", ".codex", ".gemini"];

/// A WSL distro whose home StackADE has looked up (through `wsl.exe`), as the config service records it.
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
    /// Each opened distro with its home as the distro's own Linux path: its agent folders are open, by that spelling.
    distro_homes: Vec<(String, String)>,
    /// Each project folder in a distro that was not running when the guard was built: the distro and the folder's Linux
    /// path. The folder is matched by that text and never resolved, because resolving it would start the distro.
    unread: Vec<(String, String)>,
    denied: Vec<PathBuf>,
    stackade_home: PathBuf,
    /// The home variables refused for naming a folder that holds the profile or StackADE's home. They open nothing;
    /// they are kept so a refusal can name the variable (`wide_home_of`).
    wide: Vec<WideHome>,
    /// Set in a dev build (`fenced`): its scratch roots, each where it really is. Empty: every write is refused.
    dev_roots: Option<Vec<PathBuf>>,
}

impl Guard {
    pub fn new(allowed: Vec<PathBuf>, denied: Vec<PathBuf>, stackade_home: PathBuf) -> Self {
        Self {
            allowed: allowed.iter().map(|p| canonical(p)).collect(),
            distro_homes: Vec::new(),
            unread: Vec::new(),
            denied: denied.iter().map(|p| canonical(p)).collect(),
            stackade_home: canonical(&stackade_home),
            wide: Vec::new(),
            dev_roots: None,
        }
    }

    /// The guard of a dev build: it writes only inside `fence`'s scratch roots that count (`scratch_roots`), and only
    /// where this guard would write anyway (`DevFence`). With no profile there are none, and every write is refused.
    /// A scratch `USERPROFILE` and `STACKADE_CLAUDE_SETTINGS` are opened too, when they are inside a root that counts:
    /// a release build's guard opens neither.
    pub fn fenced(mut self, fence: DevFence) -> Self {
        let roots = match &fence.profile {
            Some(profile) => scratch_roots(profile, &fence.roots),
            None => Vec::new(),
        };
        let in_a_root =
            |path: &PathBuf| resolve_strictly(path).is_some_and(|real| roots.iter().any(|r| text_inside(&real, r)));
        let opened: Vec<PathBuf> = [fence.scratch_profile, fence.claude_settings]
            .into_iter()
            .flatten()
            .filter(|path| on_a_drive(path) && in_a_root(path))
            .collect();
        self.allowed.extend(opened.iter().map(|path| canonical(path)));
        self.dev_roots = Some(roots);
        self
    }

    /// Whether a dev build's fence refuses a write to `path`: it does unless `path` is written on a drive of this PC
    /// and lands (`resolve_strictly`) on a drive of this PC, inside a scratch root. So no spelling of a share, a WSL
    /// distro or a device path gets past it, and a link inside a root counts by where it leads.
    fn fence_refuses(&self, path: &Path) -> bool {
        let Some(roots) = &self.dev_roots else {
            return false;
        };
        // By the text first, so a share or a distro's folder is never opened to find out (that could start a distro).
        if !on_a_drive(path) {
            return true;
        }
        let Some(real) = resolve_strictly(path) else {
            return true;
        };
        !(on_a_drive(&real) && roots.iter().any(|root| text_inside(&real, root)))
    }

    /// Whether a dev build's fence refuses `path` by its text alone, before anything opens it: it is not written on a
    /// plain drive letter (a share, a WSL distro's folder, a verbatim or device spelling). A caller that got
    /// `Refusal::DevBuild` for such a path doesn't resolve it either (`check_unfenced`), since that could start a
    /// stopped distro (#323's review, round 3). Always false in a release build.
    pub fn fenced_by_text(&self, path: &Path) -> bool {
        self.dev_roots.is_some() && !on_a_drive(path)
    }

    /// Allowed: the user's home (`dirs::home_dir`), every folder in `projects.json`, `<home>/agents` and `<home>/instructions`.
    /// A drive root in `projects.json` is skipped, also when it is spelt `C:\x\..` or reached through
    /// a link: it would open the whole drive.
    /// Also allowed: the folder each CLI's home variable names (`agent_homes`), except a folder that holds the user
    /// profile or StackADE's home: it opens nothing, and a refusal under it names the variable (`wide_home_of`).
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

    /// Also opens `.claude`, `.codex` and `.gemini` in each of these distro homes, and nothing else in the distro.
    /// A home that is not under its own distro's share (`\\wsl.localhost\<distro>` or `\\wsl$\<distro>`) opens
    /// nothing, except a pinned one, which a test says is a plain folder.
    /// Fenced (a dev build), a distro's folders stay refused all the same: they are on no drive of this PC (`DevFence`).
    pub fn with_distro_homes(mut self, homes: &[DistroHome]) -> Self {
        for home in homes {
            if home.pinned {
                self.allowed
                    .extend(DISTRO_AGENT_FOLDERS.map(|folder| canonical(&home.home.join(folder))));
            } else if let Some(linux) = linux_in_share(&home.distro, &home.home) {
                self.distro_homes.push((home.distro.clone(), linux));
            }
        }
        self
    }

    /// The resolved path (links resolved) when the service may write it. A path with a `..` part is
    /// refused as `NotAbsolute` before anything is resolved: Win32 folds `..` by the path text before
    /// it opens a file, and a physical walk can't match that once a folder is missing or a link is
    /// involved, so the guard and the write could name different files.
    /// A dev build's fence (`fence_refuses`) comes next, before the path is resolved here, so a share or a distro's
    /// folder is refused without being opened.
    pub fn check(&self, path: &Path) -> Result<PathBuf, Refusal> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Refusal::NotAbsolute);
        }
        if self.fence_refuses(path) {
            return Err(Refusal::DevBuild);
        }
        self.release_rules(path)
    }

    /// `check` as a release build runs it: every rule but a dev build's fence. What a dev build may read (#323's
    /// review: the fence opens nothing to read), and the reason a dev build's refusal names first when a release build
    /// refuses the path too. It resolves the path, a share's or a distro's included, as a release build does, so a dev
    /// build never calls it for a path the fence refused by its text (`fenced_by_text`).
    pub fn check_unfenced(&self, path: &Path) -> Result<PathBuf, Refusal> {
        if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
            return Err(Refusal::NotAbsolute);
        }
        self.release_rules(path)
    }

    /// The rules after the `..` check and the fence, which a release build and a dev build share.
    fn release_rules(&self, path: &Path) -> Result<PathBuf, Refusal> {
        let resolved = resolve(path)?;
        let text = resolved.to_string_lossy();
        let opened = ["agents", "instructions"]
            .iter()
            .any(|folder| is_inside(&text, &self.stackade_home.join(folder).to_string_lossy()));
        if is_inside(&text, &self.stackade_home.to_string_lossy()) && !opened {
            return Err(Refusal::StackadeOwn);
        }
        let in_denied = self.denied.iter().any(|d| is_inside(&text, &d.to_string_lossy()));
        if in_denied || resolved.file_name().is_some_and(is_managed_name) {
            return Err(Refusal::Managed);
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
    StackadeHome,
}

/// A home variable that opens nothing because its folder holds the user profile or StackADE's home.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WideHome {
    pub variable: &'static str,
    /// The folder as the variable spells it, after the CLI adapter's own reading.
    pub folder: PathBuf,
    pub holds: Holds,
}

/// The folders the home variables open, and the variables refused for being wide.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct AgentHomes {
    pub open: Vec<PathBuf>,
    pub wide: Vec<WideHome>,
}

/// The folder each of `CLAUDE_CONFIG_DIR` and `CODEX_HOME` names, for a CLI whose home its
/// variable moves, as `agent_homes` gives them, with no StackADE home to protect. See `agent_homes` for the rule.
pub fn moved_agent_homes(env: &dyn Fn(&str) -> Option<String>) -> Vec<PathBuf> {
    moved_agent_homes_as(env, &canonical)
}

/// `moved_agent_homes`, with the lookup of where a folder really is passed in, so a test can stand in for a mapped
/// drive or a link.
fn moved_agent_homes_as(env: &dyn Fn(&str) -> Option<String>, resolve: &dyn Fn(&Path) -> PathBuf) -> Vec<PathBuf> {
    agent_homes_as(env, resolve, &profiles_of(env), None).open
}

/// The folder each of `CLAUDE_CONFIG_DIR` and `CODEX_HOME` names, for a CLI whose home its variable moves
/// (`named_homes`: a recognised harness's variable opens nothing). A variable counts only when it is set, not blank,
/// absolute and free of `..`; one that fails adds nothing and the others still count. The value is read by the CLI's
/// own adapter code, so the guard opens the folder the adapter writes to and no other. On Windows the folder must be on a drive of the PC: a network share adds
/// nothing, and neither does a WSL distro's share, whose agent folders have their own rule (`with_distro_homes`). That
/// holds for the path as it is written and for where it really is, so a drive letter mapped to a share and a link that
/// leads into one add nothing either.
///
/// A folder that holds the user profile (both spellings: `dirs::home_dir` and `USERPROFILE`, or `HOME` elsewhere) or
/// StackADE's home opens nothing and is recorded in `wide`, so a refusal can name the variable. The profile itself
/// and the folders inside it are not wide: the guard opens the profile anyway. A drive root adds nothing, and is
/// recorded only when it holds the profile or StackADE's home.
pub fn agent_homes(env: &dyn Fn(&str) -> Option<String>, stackade_home: &Path) -> AgentHomes {
    agent_homes_as(env, &canonical, &profiles_of(env), Some(stackade_home))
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
    stackade_home: Option<&Path>,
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
        } else if stackade_home.is_some_and(|m| holds_folder(&folder, resolve, m)) {
            // 3.
            Some(Holds::StackadeHome)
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

/// The folder each of `CLAUDE_CONFIG_DIR` and `CODEX_HOME` names when it is set and not blank, read by the CLI's own
/// adapter code: the folder that CLI writes to. Only the supported harnesses' variables count: StackADE writes nothing
/// for a recognised harness, so `COPILOT_HOME` and `QWEN_HOME` open nothing (#353).
fn named_homes(env: &dyn Fn(&str) -> Option<String>, user_home: &Path) -> [(&'static str, Option<PathBuf>); 2] {
    use crate::agents::{codex, skill};
    let user_home = user_home.to_path_buf();
    let set = |name: &str| env(name).is_some_and(|v| !v.trim().is_empty());
    [
        (
            "CLAUDE_CONFIG_DIR",
            set("CLAUDE_CONFIG_DIR")
                .then(|| skill::skill_path("claude", env, &user_home))
                .flatten()
                // `<dir>/skills/stackade/SKILL.md`: three levels up is the folder itself.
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

    /// A part ending in a dot or a space, or holding a `:`, is opened by another name only on Windows, so only there is
    /// it odd. Runs on every OS.
    #[test]
    fn only_windows_opens_an_odd_part_by_another_name() {
        for name in ["x.", "x ", "x::$INDEX_ALLOCATION", ".codex."] {
            let part = Component::Normal(std::ffi::OsStr::new(name));
            assert_eq!(odd_part(&part), cfg!(windows), "{name}");
        }
        for name in ["x", ".codex", "x.y"] {
            assert!(!odd_part(&Component::Normal(std::ffi::OsStr::new(name))), "{name}");
        }
        assert!(!odd_part(&Component::RootDir));
    }

    /// `root`, plus a guard that allows `root`, denies `root/org` and keeps StackADE's home at `root/home`.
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

    /// A home whose `projects.json` holds an ordinary folder and one in the distro `StackadeTestDistro`, which no PC
    /// has.
    fn home_with_a_project_in_a_distro() -> (tempfile::TempDir, tempfile::TempDir) {
        let home = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let doc = serde_json::json!({
            "version": 1,
            "projects": [
                { "path": r"\\wsl.localhost\StackadeTestDistro\home\me\app", "last_used_ms": 2 },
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
            [("StackadeTestDistro".to_string(), "/home/me/app".to_string())]
        );
        let inside = Path::new(r"\\wsl.localhost\StackadeTestDistro\home\me\app\.claude\settings.json");
        assert!(guard.check(inside).is_ok());
        // Outside every allowed folder and the user profile: a file at the root of the temp folder's drive.
        let drive_root = home.path().ancestors().last().unwrap();
        assert_eq!(
            guard.check(&drive_root.join("stackade-guard-probe.json")),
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
        let file = drive_root.join("stackade-guard-probe.json");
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
        let file = drive_root.join("stackade-guard-probe.json");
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
    fn stackade_home_is_closed_except_agents() {
        let (_dir, root, guard) = setup();
        assert_eq!(
            guard.check(&root.join("home").join("managed.json")),
            Err(Refusal::StackadeOwn)
        );
        assert_eq!(guard.check(&root.join("home")), Err(Refusal::StackadeOwn));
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
        // With the folder allowed, the StackADE-home test lets it through.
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
        assert_eq!(guard.check(&home.join("settings.json")), Err(Refusal::StackadeOwn));
        assert!(guard.check(&home.join("instructions-x").join("a.md")).is_err());
        assert_eq!(
            guard.check(&home.join("instructions-x").join("a.md")),
            Err(Refusal::StackadeOwn)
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

    /// #353: Qwen Code and Copilot CLI are recognised harnesses, and StackADE writes nothing of theirs, so their folders
    /// in a distro's home are refused like any other: only the three supported harnesses' folders are open.
    #[test]
    fn a_distro_qwen_or_copilot_folder_is_refused() {
        let home = "/home/u";
        let paths = [
            r"\\wsl.localhost\Ubuntu\home\u\.qwen\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.qwen\skills\stackade\SKILL.md",
            r"\\wsl$\Ubuntu\home\u\.qwen",
            "//wsl.localhost/Ubuntu/home/u/.qwen/settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.copilot\settings.json",
            r"\\wsl.localhost\Ubuntu\home\u\.copilot\hooks\stackade.json",
            r"\\wsl$\Ubuntu\home\u\.copilot",
            "//wsl.localhost/Ubuntu/home/u/.copilot/hooks/stackade.json",
        ];
        for path in paths {
            assert!(!in_agent_folder("Ubuntu", home, Path::new(path)), "{path}");
        }
        // A pinned home, a plain folder, opens them no more than a distro's share does.
        let dir = tempfile::tempdir().unwrap();
        let pinned = canonical(dir.path());
        let guard = Guard::new(vec![], vec![], pinned.join("stackade")).with_distro_homes(&[DistroHome {
            distro: "StackadePinnedDistro".to_string(),
            home: pinned.clone(),
            pinned: true,
        }]);
        for folder in [".qwen", ".copilot"] {
            let file = pinned.join(folder).join("settings.json");
            assert_eq!(guard.check(&file), Err(Refusal::OutsideAllowed), "{}", file.display());
        }
        assert!(guard.check(&pinned.join(".claude").join("settings.json")).is_ok());
        assert_eq!(&DISTRO_AGENT_FOLDERS[..], &[".claude", ".codex", ".gemini"]);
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
        let guard = Guard::new(vec![], vec![], PathBuf::from("/stackade"));
        let homes = [
            distro_home("Ubuntu", r"C:\Users\me"),
            distro_home("Ubuntu", r"\\server\share\home\u"),
            distro_home("Ubuntu", r"\\wsl.localhost\Debian\home\u"),
            distro_home("Ubuntu", "relative"),
        ];
        assert!(guard.with_distro_homes(&homes).distro_homes.is_empty());
        let opened = Guard::new(vec![], vec![], PathBuf::from("/stackade"))
            .with_distro_homes(&[distro_home("Ubuntu", r"\\?\UNC\wsl$\ubuntu\home\u")]);
        assert_eq!(opened.distro_homes, [("Ubuntu".to_string(), "/home/u".to_string())]);
    }

    /// A guard with the fake distro's home open and its `locked` folder denied.
    #[cfg(windows)]
    fn distro_guard(denied: Vec<PathBuf>) -> Guard {
        let home = distro_home("StackadeTestDistro", r"\\wsl.localhost\StackadeTestDistro\home\u");
        Guard::new(vec![], denied, PathBuf::from(r"C:\stackade-test-home")).with_distro_homes(&[home])
    }

    #[cfg(windows)]
    #[test]
    fn the_guard_checks_a_distros_paths_the_same_way() {
        let guard = distro_guard(vec![]);
        let base = r"\\wsl.localhost\StackadeTestDistro\home\u";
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
        let other = r"\\wsl.localhost\StackadeOtherDistro\home\u\.claude\settings.json";
        assert_eq!(guard.check(Path::new(other)), Err(Refusal::OutsideAllowed));
    }

    #[cfg(windows)]
    #[test]
    fn managed_and_denied_rules_still_apply_in_a_distro() {
        let base = r"\\wsl.localhost\StackadeTestDistro\home\u";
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

    /// A guard that allows only what `moved_agent_homes` gives for these variables, with StackADE's home at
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
    fn a_codex_home_outside_the_profile_is_admitted() {
        let home = r"D:\work\codex-home";
        let guard = moved_guard(&[("CODEX_HOME", home)]);
        for file in [r"config.toml", r"hooks.json", r"rules\stackade.md"] {
            let path = PathBuf::from(format!(r"{home}\{file}"));
            assert!(guard.check(&path).is_ok(), "{file}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn a_folder_beside_the_codex_home_stays_closed() {
        let guard = moved_guard(&[("CODEX_HOME", r"D:\work\codex-home")]);
        for path in [r"D:\work\other\x.json", r"D:\work\codex-home-2\x.json"] {
            assert_eq!(guard.check(Path::new(path)), Err(Refusal::OutsideAllowed), "{path}");
        }
    }

    #[test]
    fn moved_agent_homes_refuses_a_root_a_relative_path_a_dot_dot_and_a_blank() {
        for value in [r"D:\", "codex-home", r"D:\a\..\b", "  ", ""] {
            for name in HOME_VARIABLES {
                let given = [(name, value)];
                assert!(moved_agent_homes(&vars(&given)).is_empty(), "{name}={value:?}");
            }
        }
        assert!(moved_agent_homes(&|_| None).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn a_codex_home_inside_stackades_home_is_still_stackades_own() {
        let guard = moved_guard(&[("CODEX_HOME", r"D:\m\home\cx")]);
        let path = Path::new(r"D:\m\home\cx\hooks.json");
        assert_eq!(guard.check(path), Err(Refusal::StackadeOwn));
    }

    #[cfg(windows)]
    #[test]
    fn a_codex_home_under_a_denied_folder_is_still_managed() {
        let guard = moved_guard(&[("CODEX_HOME", r"D:\org\cx")]);
        let path = Path::new(r"D:\org\cx\hooks.json");
        assert_eq!(guard.check(path), Err(Refusal::Managed));
    }

    #[cfg(windows)]
    #[test]
    fn a_managed_file_name_in_the_codex_home_is_still_refused() {
        let guard = moved_guard(&[("CODEX_HOME", r"D:\work\codex-home")]);
        let path = Path::new(r"D:\work\codex-home\managed-settings.json");
        assert_eq!(guard.check(path), Err(Refusal::Managed));
    }

    #[cfg(windows)]
    #[test]
    fn each_cli_home_variable_opens_its_own_folder() {
        let given = [("CLAUDE_CONFIG_DIR", r"D:\w\cl"), ("CODEX_HOME", r"D:\w\cx")];
        let homes = moved_agent_homes(&vars(&given));
        let expected: Vec<PathBuf> = [r"D:\w\cl", r"D:\w\cx"].map(PathBuf::from).to_vec();
        assert_eq!(homes, expected);
        let guard = moved_guard(&given);
        for path in [r"D:\w\cl\settings.json", r"D:\w\cx\hooks.json"] {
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
        // `CLAUDE_CONFIG_DIR` is read first, so the bad one comes before the good one: a drive root, and a value that
        // isn't usable at all.
        for bad in [r"D:\", r"D:\a\..\b"] {
            let given = [("CLAUDE_CONFIG_DIR", bad), ("CODEX_HOME", r"D:\w\cx")];
            assert_eq!(
                moved_agent_homes(&vars(&given)),
                vec![PathBuf::from(r"D:\w\cx")],
                "{bad}"
            );
        }
    }

    /// A home on a network share or in a WSL distro is not opened this way: a distro's agent folders have their own
    /// rule (`with_distro_homes`), and a share is not the PC's own disk.
    #[cfg(windows)]
    #[test]
    fn a_home_on_a_share_or_in_a_distro_adds_nothing() {
        for value in [
            r"\\server\share\codex-home",
            r"\\wsl.localhost\Ubuntu\home\u\.codex",
            r"\\wsl$\Ubuntu\home\u",
            r"\\?\UNC\server\share\codex-home",
            "//server/share/codex-home",
            // A verbatim spelling is not how a person sets a home either.
            r"\\?\D:\w\cx",
        ] {
            for name in HOME_VARIABLES {
                let given = [(name, value)];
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
            Some(r"Z:\codex") => PathBuf::from(r"\\server\share\codex"),
            Some(r"D:\link") => PathBuf::from(r"\\wsl.localhost\Ubuntu\home\u"),
            _ => path.to_path_buf(),
        };
        for value in [r"Z:\codex", r"D:\link"] {
            for name in HOME_VARIABLES {
                let given = [(name, value)];
                assert!(
                    moved_agent_homes_as(&vars(&given), &really).is_empty(),
                    "{name}={value}"
                );
            }
        }
        // A folder that really is where it says still counts.
        assert_eq!(
            moved_agent_homes_as(&vars(&[("CODEX_HOME", r"D:\w\cx")]), &really),
            vec![PathBuf::from(r"D:\w\cx")]
        );
    }

    /// #353: Copilot CLI and Qwen Code are recognised harnesses, and StackADE writes nothing of theirs, so their home
    /// variables open nothing: not in a release build, and not as a dev build's scratch roots in a live check.
    #[cfg(windows)]
    #[test]
    fn a_recognised_harnesss_home_variable_opens_nothing() {
        let given = [("COPILOT_HOME", r"D:\w\cp"), ("QWEN_HOME", r"D:\w\qw")];
        assert_eq!(moved_agent_homes(&vars(&given)), Vec::<PathBuf>::new());
        let guard = moved_guard(&given);
        for path in [r"D:\w\cp\settings.json", r"D:\w\qw\settings.json"] {
            assert_eq!(guard.check(Path::new(path)), Err(Refusal::OutsideAllowed), "{path}");
        }
        // Nor one that holds the profile: it is no home of the guard's, so no refusal names it.
        let homes = homes_of(&[("COPILOT_HOME", r"D:\u"), ("QWEN_HOME", "~")], &[r"D:\u\me"]);
        assert_eq!(homes, AgentHomes::default());
        let live = [
            ("STACKADE_HOME", r"D:\lc\home"),
            ("COPILOT_HOME", r"D:\lc\copilot"),
            ("QWEN_HOME", r"D:\lc\qwen"),
            ("STACKADE_LIVE_CHECK", "1"),
        ];
        let fence = DevFence::from_parts(&vars(&live), Some(PathBuf::from(r"D:\u\me")), true);
        assert_eq!(fence.roots, [PathBuf::from(r"D:\lc\home")]);
    }

    // ---- a home variable that names a folder holding the profile or StackADE's home (slice 6s) ----

    const HOME_VARIABLES: [&str; 2] = ["CLAUDE_CONFIG_DIR", "CODEX_HOME"];

    /// `agent_homes_as` with nothing resolved (a folder is where its text says) and StackADE's home at `D:\m\home`.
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
        let given = [("CODEX_HOME", r"D:\u\me"), ("CLAUDE_CONFIG_DIR", r"D:\u\me\.claude")];
        let homes = homes_of(&given, &[r"D:\u\me"]);
        assert_eq!(
            homes.open,
            vec![PathBuf::from(r"D:\u\me\.claude"), PathBuf::from(r"D:\u\me")]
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
    fn a_home_variable_that_holds_stackades_home_opens_nothing() {
        let homes = homes_of(&[("CODEX_HOME", r"D:\m")], &[r"D:\u\me"]);
        assert!(homes.open.is_empty());
        assert_eq!(homes.wide, vec![wide("CODEX_HOME", r"D:\m", Holds::StackadeHome)]);
        // StackADE's home and a folder in it are not wide: `check` calls them StackADE's own.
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

    /// StackADE's home inside the profile (`~/.stackade`): a variable naming the profile holds StackADE's home, yet it
    /// is the profile, which stays open (rule 1 before rule 3).
    #[cfg(windows)]
    #[test]
    fn a_home_variable_naming_the_profile_that_holds_stackades_home_stays_open() {
        let homes = agent_homes_as(
            &vars(&[("CODEX_HOME", r"D:\u\me")]),
            &|p| p.to_path_buf(),
            &[PathBuf::from(r"D:\u\me")],
            Some(Path::new(r"D:\u\me\.stackade")),
        );
        assert_eq!(homes.open, vec![PathBuf::from(r"D:\u\me")]);
        assert!(homes.wide.is_empty());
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
        // `CLAUDE_CONFIG_DIR` is read first, so the wide one comes before the open one.
        let given = [("CLAUDE_CONFIG_DIR", r"D:\u"), ("CODEX_HOME", r"D:\w\cx")];
        let homes = homes_of(&given, &[r"D:\u\me"]);
        assert_eq!(homes.open, vec![PathBuf::from(r"D:\w\cx")]);
        assert_eq!(homes.wide, vec![wide("CLAUDE_CONFIG_DIR", r"D:\u", Holds::Profile)]);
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

    /// A stand-in for the real profile, the guard a release build makes for it (the profile open, StackADE's home in
    /// it), and the fence a dev build with no scratch variable puts round it.
    fn dev_setup() -> (tempfile::TempDir, PathBuf, Guard, DevFence) {
        let dir = tempfile::tempdir().unwrap();
        let profile = canonical(dir.path()).join("me");
        fs::create_dir_all(&profile).unwrap();
        let mh = profile.join(".stackade-dev");
        let guard = Guard::new(
            vec![profile.clone(), mh.join("agents"), mh.join("instructions")],
            vec![],
            mh,
        );
        let fence = DevFence {
            profile: Some(profile.clone()),
            roots: Vec::new(),
            scratch_profile: None,
            claude_settings: None,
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
            profile.join(".agents").join("skills").join("stackade").join("SKILL.md"),
        ] {
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
            assert!(release.check(&file).is_ok(), "{}", file.display());
        }
    }

    /// A scratch root that is, holds or is inside one of the real profile's CLI folders (`CODEX_HOME=~/.codex` names
    /// the real folder, not a scratch one), or StackADE's own homes, opens nothing; nor does a scratch `USERPROFILE`
    /// or `STACKADE_CLAUDE_SETTINGS` there.
    #[test]
    fn a_scratch_root_in_a_real_cli_folder_opens_nothing() {
        let (_dir, profile, release, mut fence) = dev_setup();
        fence.scratch_profile = Some(profile.join(".gemini"));
        fence.claude_settings = Some(profile.join(".claude").join("settings.json"));
        fence.roots = vec![
            profile.join(".gemini"),
            profile.join(".claude"),
            profile.join(".codex"),
            profile.join(".qwen").join("proj"),
            profile.join(".stackade").join("agents"),
        ];
        let mut allowed = release.allowed.clone();
        allowed.extend([profile.join(".codex"), profile.join(".qwen").join("proj")]);
        let dev = Guard::new(allowed, vec![], profile.join(".stackade-dev")).fenced(fence);
        for file in [
            profile.join(".codex").join("hooks.json"),
            profile.join(".qwen").join("proj").join("QWEN.md"),
            profile.join(".gemini").join("config").join("hooks.json"),
            profile.join(".claude").join("settings.json"),
            profile.join(".stackade").join("agents").join("x.md"),
        ] {
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }

    /// The homes under the old name are the owner's backup (#722): a scratch root that is one, is inside one or is a
    /// link to one opens nothing.
    #[test]
    fn a_scratch_root_in_a_home_under_the_old_name_opens_nothing() {
        // The old names (#722).
        for name in [".marshell", ".marshell-dev"] {
            let (_dir, profile, release, mut fence) = dev_setup();
            let old = profile.join(name);
            fs::create_dir_all(&old).unwrap();
            let mut roots = vec![old.clone(), old.join("agents")];
            let link = profile.join("link");
            match link_dir(&link, &old) {
                Ok(()) => roots.push(link),
                Err(e) => eprintln!("skipped the link case: cannot create a junction here: {e}"),
            }
            for root in roots {
                let file = root.join("x.md");
                fence.roots = vec![root];
                let dev = release.clone().fenced(fence.clone());
                assert!(release.check(&file).is_ok(), "{}", file.display());
                assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
            }
        }
    }

    /// A dev build refuses everything in a WSL distro, its projects and agent folders alike, by the path's text: no
    /// spelling of a distro's share is on a drive of this PC, and none is opened to find out.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_refuses_everything_in_a_wsl_distro() {
        let (_dir, profile, release, mut fence) = dev_setup();
        fence.roots = vec![profile.join("AppData").join("Local").join("Temp").join("lc")];
        let home = r"\\wsl.localhost\StackadeTestDistro\home\me";
        let root = r"\\wsl$\StackadeTestDistro\root";
        let release = release.with_unread(&[PathBuf::from(home), PathBuf::from(root)]);
        let dev = release.clone().fenced(fence);
        for file in [
            format!(r"{home}\.claude\settings.json"),
            format!(r"{home}\.codex\hooks.json"),
            format!(r"{home}\.claude.json"),
            r"\\?\UNC\wsl.localhost\StackadeTestDistro\home\me\.claude\settings.json".to_string(),
            format!(r"{root}\.codex\config.toml"),
            format!(r"{home}\proj\AGENTS.md"),
            format!(r"{home}\proj\.claude\settings.json"),
        ] {
            let file = PathBuf::from(&file);
            assert!(release.check(&file).is_ok(), "{file:?}");
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{file:?}");
        }
    }

    /// A scratch root at a drive's root, or off this PC's drives (a share, a WSL distro's folder), opens nothing; nor
    /// does a scratch `USERPROFILE` or `STACKADE_CLAUDE_SETTINGS` there.
    #[test]
    fn a_scratch_root_at_a_drive_root_or_off_the_drives_opens_nothing() {
        let (dir, _profile, release, mut fence) = dev_setup();
        let above = canonical(dir.path());
        let drive_root: PathBuf = above.ancestors().last().unwrap().to_path_buf();
        fence.roots = vec![drive_root];
        let dev = release.clone().fenced(fence.clone());
        let beside = above.join("beside").join("x.json");
        assert_eq!(dev.check(&beside), Err(Refusal::DevBuild));

        #[cfg(windows)]
        {
            let share = PathBuf::from(r"\\wsl.localhost\StackadeTestDistro\home\u");
            fence.roots = vec![share.clone()];
            fence.scratch_profile = Some(share.clone());
            fence.claude_settings = Some(share.join("claude.json"));
            let dev = release.fenced(fence);
            for file in [share.join(".claude").join("settings.json"), share.join("claude.json")] {
                assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
            }
        }
    }

    /// A distro's agent folders are refused in a dev build even once their home is looked up. A home a test pinned is
    /// a plain folder, open inside a scratch root.
    #[cfg(windows)]
    #[test]
    fn a_dev_build_refuses_a_distros_cli_configs() {
        let (_dir, profile, release, mut fence) = dev_setup();
        let base = r"\\wsl.localhost\StackadeTestDistro\home\u";
        let pinned = profile.join("AppData").join("Local").join("Temp").join("distro");
        fence.roots = vec![pinned.clone()];
        let homes = [
            distro_home("StackadeTestDistro", base),
            DistroHome {
                distro: "StackadePinnedDistro".to_string(),
                home: pinned.clone(),
                pinned: true,
            },
        ];
        let release = release.with_distro_homes(&homes);
        let dev = release.clone().fenced(fence);
        let real = PathBuf::from(format!(r"{base}\.claude\settings.json"));
        assert!(release.check(&real).is_ok());
        assert_eq!(dev.check(&real), Err(Refusal::DevBuild));
        assert!(dev.check(&pinned.join(".claude").join("settings.json")).is_ok());
    }

    /// Beside a scratch home in a live check (`STACKADE_LIVE_CHECK=1`), each variable a live check sets names a scratch
    /// root; on a plain dev run, beside a default home, or without the marker, none does. A blank variable, or a
    /// `USERPROFILE` that is the real profile, names none.
    #[cfg(windows)]
    #[test]
    fn a_dev_fence_reads_the_scratch_roots_only_beside_a_scratch_home() {
        let os = Some(PathBuf::from(r"D:\u\me"));
        let pairs = [
            ("STACKADE_HOME", r"D:\lc\home"),
            ("STACKADE_DEFAULT_FOLDER", r"D:\lc\projects"),
            ("STACKADE_CLAUDE_SETTINGS", r"D:\lc\claude\settings.json"),
            ("CLAUDE_CONFIG_DIR", r"D:\lc\cc"),
            ("CODEX_HOME", r"D:\lc\codex"),
            ("COPILOT_HOME", r"D:\lc\copilot"),
            ("QWEN_HOME", r"D:\lc\qwen"),
            ("USERPROFILE", r"D:\lc\user"),
            ("STACKADE_LIVE_CHECK", "1"),
        ];
        let fence = DevFence::from_parts(&vars(&pairs), os.clone(), true);
        let mut roots: Vec<String> = fence.roots.iter().map(|r| r.display().to_string()).collect();
        roots.sort();
        assert_eq!(
            roots,
            // No `COPILOT_HOME` or `QWEN_HOME`: StackADE writes nothing for a recognised harness (#353).
            [
                r"D:\lc\cc",
                r"D:\lc\claude",
                r"D:\lc\codex",
                r"D:\lc\home",
                r"D:\lc\projects",
                r"D:\lc\user",
            ]
        );
        assert_eq!(fence.scratch_profile, Some(PathBuf::from(r"D:\lc\user")));
        assert_eq!(
            fence.claude_settings,
            Some(PathBuf::from(r"D:\lc\claude\settings.json"))
        );

        // A plain dev run, one whose `STACKADE_HOME` is a default home, and one without the live-check marker (a
        // permanently set `STACKADE_HOME` and `CODEX_HOME`) have no roots.
        let mut defaulted = pairs.to_vec();
        defaulted[0] = ("STACKADE_HOME", r"D:\u\me\.stackade-dev");
        let mut unmarked = pairs.to_vec();
        unmarked.retain(|(name, _)| *name != "STACKADE_LIVE_CHECK");
        let mut not_one = pairs.to_vec();
        not_one[8] = ("STACKADE_LIVE_CHECK", "true");
        for (env, scratch) in [
            (vars(&pairs), false),
            (vars(&defaulted), true),
            (vars(&unmarked), true),
            (vars(&not_one), true),
        ] {
            let fence = DevFence::from_parts(&env, os.clone(), scratch);
            assert!(fence.roots.is_empty(), "{:?}", fence.roots);
            assert_eq!((fence.scratch_profile, fence.claude_settings), (None, None));
        }
        // Blank, or the real profile by another case: no scratch profile and no root for it.
        let marker = ("STACKADE_LIVE_CHECK", "1");
        for env in [
            vars(&[("STACKADE_HOME", r"D:\lc\home"), ("USERPROFILE", "  "), marker]),
            vars(&[("STACKADE_HOME", r"D:\lc\home"), ("USERPROFILE", r"d:\U\ME\"), marker]),
        ] {
            let fence = DevFence::from_parts(&env, os.clone(), true);
            assert_eq!(fence.scratch_profile, None);
            assert_eq!(fence.roots, [PathBuf::from(r"D:\lc\home")]);
        }
        // With no profile from the system, `USERPROFILE` is taken as the real one; with neither, there is none and
        // there are no roots.
        let fence = DevFence::from_parts(&vars(&[("USERPROFILE", r"D:\u\me")]), None, true);
        assert_eq!(
            (fence.profile, fence.scratch_profile),
            (Some(PathBuf::from(r"D:\u\me")), None)
        );
        let none = DevFence::from_parts(&vars(&pairs[..7]), None, true);
        assert_eq!((none.profile, none.roots), (None, Vec::new()));
    }

    /// `path`, a folder on a drive, through `prefix` and the drive's admin share: `\\localhost\` makes
    /// `\\localhost\C$\...`.
    #[cfg(windows)]
    fn through_admin_share(prefix: &str, path: &Path) -> PathBuf {
        let text = path.to_string_lossy();
        let (drive, rest) = text.split_once(':').unwrap();
        PathBuf::from(format!(r"{prefix}{drive}${rest}"))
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

    fn live() -> Live {
        let dir = tempfile::tempdir().unwrap();
        let out = canonical(dir.path());
        let profile = out.join("me");
        let lc = profile.join("AppData").join("Local").join("Temp").join("lc");
        let vars = vec![
            ("STACKADE_HOME", lc.join("home")),
            ("STACKADE_DEFAULT_FOLDER", lc.join("projects")),
            ("STACKADE_CLAUDE_SETTINGS", lc.join("claude").join("settings.json")),
            ("CLAUDE_CONFIG_DIR", lc.join("claude-config")),
            ("CODEX_HOME", lc.join("codex")),
            (PROFILE_VAR, lc.join("user")),
        ];
        for (name, path) in &vars {
            let folder = if *name == "STACKADE_CLAUDE_SETTINGS" {
                path.parent().unwrap()
            } else {
                path.as_path()
            };
            fs::create_dir_all(folder).unwrap();
        }
        // A live check sets its marker beside the scratch variables; `guards`' `scratch` still says whether they count.
        let mut vars = vars;
        vars.push(("STACKADE_LIVE_CHECK", PathBuf::from("1")));
        Live {
            _dir: dir,
            out,
            profile,
            vars,
        }
    }

    /// An environment of variables, as `DevFence::from_parts` reads one.
    type Env = dyn Fn(&str) -> Option<String>;

    impl Live {
        fn var(&self, name: &str) -> PathBuf {
            self.vars.iter().find(|(n, _)| *n == name).unwrap().1.clone()
        }

        fn set(&mut self, name: &'static str, path: PathBuf) {
            self.vars.retain(|(n, _)| *n != name);
            self.vars.push((name, path));
        }

        fn env(&self) -> Box<Env> {
            let vars: Vec<(String, String)> = self
                .vars
                .iter()
                .map(|(n, p)| (n.to_string(), p.to_string_lossy().into_owned()))
                .collect();
            Box::new(move |k: &str| vars.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()))
        }

        /// The guard a release build makes here with these projects open, as `for_home` does (the profile, StackADE's
        /// `agents` and `instructions`, the projects, the CLI home variables' folders), and the same guard a dev build
        /// fences; `scratch` says whether `STACKADE_HOME` is a scratch home.
        fn guards(&self, projects: &[PathBuf], scratch: bool) -> (Guard, Guard) {
            let home = self.var("STACKADE_HOME");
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
        let app = l.var("STACKADE_DEFAULT_FOLDER").join("app");
        let sub = l.var("CODEX_HOME").join("sub");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&sub).unwrap();
        let linked = app.join("linked");
        let junction = link_dir(&linked, &sub);
        let (release, dev) = l.guards(std::slice::from_ref(&app), true);
        let home = l.var("STACKADE_HOME");
        let mut open = vec![
            home.join("agents").join("x.md"),
            home.join("instructions").join("x.md"),
            app.join("AGENTS.md"),
            app.join(".claude").join("settings.json"),
            l.var("STACKADE_CLAUDE_SETTINGS"),
            l.var("CLAUDE_CONFIG_DIR")
                .join("skills")
                .join("stackade")
                .join("SKILL.md"),
            l.var("CODEX_HOME").join("hooks.json"),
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
        let distro = "StackadeTestDistro";
        let mnt = PathBuf::from(format!(r"\\wsl.localhost\{distro}\mnt\{drive}\{below}"));
        let root_mount = PathBuf::from(format!(r"\\wsl.localhost\{distro}\{drive}\{below}"));
        let unread = [mnt.clone(), root_mount.clone()];
        let (release, dev) = l.guards(&[project.clone(), dotfiles.clone()], true);
        let (release, dev) = (release.with_unread(&unread), dev.with_unread(&unread));
        let mut both = vec![
            project.join("AGENTS.md"),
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
        // A release build refuses these anyway; a dev build refuses them as well, by their text.
        let claude = l.profile.join(".claude").join("settings.json");
        for file in [
            PathBuf::from(format!(r"\\?\{}", claude.display())),
            PathBuf::from(format!(r"\\?\{}", project.join("AGENTS.md").display())),
            through_admin_share(r"\\localhost\", &claude),
            through_admin_share(r"\\?\UNC\localhost\", &claude),
            PathBuf::from(r"\\localhost\stackade-no-share\x.json"),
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

    /// A plain dev run (no scratch home) has no roots: it writes nothing, not a project, not StackADE's own folders,
    /// and not what the CLI home variables name.
    #[test]
    fn a_plain_dev_run_writes_nothing() {
        let l = live();
        let app = l.profile.join("code").join("app");
        let (release, dev) = l.guards(std::slice::from_ref(&app), false);
        for file in [
            app.join("AGENTS.md"),
            l.var("STACKADE_HOME").join("agents").join("x.md"),
            l.var("STACKADE_DEFAULT_FOLDER").join("app").join("AGENTS.md"),
            l.var("STACKADE_CLAUDE_SETTINGS"),
            l.var("CODEX_HOME").join("hooks.json"),
            l.var("CLAUDE_CONFIG_DIR").join("settings.json"),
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
        l.set("STACKADE_DEFAULT_FOLDER", l.out.clone());
        l.set("CLAUDE_CONFIG_DIR", link_me.clone());
        l.set("STACKADE_CLAUDE_SETTINGS", dots.join("settings.json"));
        let beside = l.out.join("beside");
        let (release, dev) = l.guards(&[app.clone(), beside.clone(), dots.clone()], true);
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

    // ---- spellings Windows opens otherwise (#323's review of 2975195b) ----

    /// The scratch roots a fenced guard counts.
    fn counted(dev: &Guard) -> &[PathBuf] {
        dev.dev_roots.as_deref().unwrap()
    }

    /// `CODEX_HOME=<profile>\.codex.` with no `~/.codex`: Windows drops the trailing dot when it makes the folder, so a
    /// write under it would create the real `~/.codex/hooks.json`. The root opens nothing.
    #[test]
    fn a_dotted_root_naming_a_real_cli_folder_that_does_not_exist_yet_opens_nothing() {
        let mut l = live();
        let dotted = l.profile.join(".codex.");
        l.set("CODEX_HOME", dotted.clone());
        let (_release, dev) = l.guards(&[], true);
        assert!(
            counted(&dev)
                .iter()
                .all(|root| !root.to_string_lossy().contains(".codex")),
            "{:?}",
            counted(&dev)
        );
        assert_eq!(dev.check(&dotted.join("hooks.json")), Err(Refusal::DevBuild));
    }

    /// `STACKADE_CLAUDE_SETTINGS=<profile>\.claude.\settings.json` with no `~/.claude`: its folder is no root, and the
    /// file isn't opened.
    #[test]
    fn a_claude_settings_file_in_a_dotted_real_folder_opens_nothing() {
        let mut l = live();
        let settings = l.profile.join(".claude.").join("settings.json");
        l.set("STACKADE_CLAUDE_SETTINGS", settings.clone());
        let (_release, dev) = l.guards(&[], true);
        assert!(
            counted(&dev)
                .iter()
                .all(|root| !root.to_string_lossy().contains(".claude")),
            "{:?}",
            counted(&dev)
        );
        assert_eq!(dev.check(&settings), Err(Refusal::DevBuild));
    }

    /// A root whose part ends in a space, or names a stream (`::$INDEX_ALLOCATION`, the folder itself), is another
    /// spelling of a folder Windows opens: it opens nothing.
    #[test]
    fn a_root_spelt_with_a_trailing_space_or_a_stream_opens_nothing() {
        for name in [".codex::$INDEX_ALLOCATION", ".codex "] {
            let (_dir, profile, release, mut fence) = dev_setup();
            let root = profile.join(name);
            fence.roots = vec![root.clone()];
            let dev = release.fenced(fence);
            assert_eq!(counted(&dev), &[] as &[PathBuf], "{name:?}");
            assert_eq!(dev.check(&root.join("hooks.json")), Err(Refusal::DevBuild), "{name:?}");
        }
    }

    /// `~/.codex` is a junction to a folder that is gone (`D:\dotfiles\codex`): the real Codex reads that folder once a
    /// write creates it, so a root naming it opens nothing.
    #[test]
    fn a_root_naming_the_missing_target_of_a_real_cli_folders_link_opens_nothing() {
        let mut l = live();
        let target = l.out.join("dotfiles").join("codex");
        fs::create_dir_all(&target).unwrap();
        if let Err(e) = link_dir(&l.profile.join(".codex"), &target) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        fs::remove_dir(&target).unwrap();
        assert!(fs::symlink_metadata(l.profile.join(".codex")).is_ok() && !target.exists());
        l.set("CODEX_HOME", target.clone());
        let (_release, dev) = l.guards(&[], true);
        assert!(
            counted(&dev).iter().all(|root| !text_inside(root, &target)),
            "{:?}",
            counted(&dev)
        );
        assert_eq!(dev.check(&target.join("hooks.json")), Err(Refusal::DevBuild));
        // The other roots still count, the one after `CODEX_HOME` (the scratch profile) included.
        assert!(dev.check(&l.var("CLAUDE_CONFIG_DIR").join("settings.json")).is_ok());
        assert!(dev.check(&l.var(PROFILE_VAR).join(".gemini").join("x.json")).is_ok());
    }

    /// `~/.codex` is a junction to a folder that is gone, spelt by its volume (`\\?\Volume{…}\…\dotfiles\codex`), which
    /// is a local folder though no drive letter names it: no root counts, since its place can't be told by the text.
    #[cfg(windows)]
    #[test]
    fn a_real_cli_folders_link_to_a_missing_folder_spelt_without_a_drive_letter_drops_every_root() {
        let mut l = live();
        let dotfiles = l.out.join("dotfiles");
        fs::create_dir_all(&dotfiles).unwrap();
        let text = dotfiles.to_string_lossy().into_owned();
        let (drive, below) = text.split_once(r":\").unwrap();
        let out = std::process::Command::new("mountvol")
            .arg(format!(r"{drive}:\"))
            .arg("/L")
            .output()
            .unwrap();
        let volume = String::from_utf8_lossy(&out.stdout).trim().to_string();
        assert!(volume.starts_with(r"\\?\Volume{"), "{volume:?}");
        let target = PathBuf::from(format!(r"{volume}{below}\codex"));
        if let Err(e) = link_dir(&l.profile.join(".codex"), &target) {
            eprintln!("skipped: cannot create a junction here: {e}");
            return;
        }
        assert!(!dotfiles.join("codex").exists());
        l.set("CODEX_HOME", dotfiles.join("codex"));
        let (_release, dev) = l.guards(&[], true);
        assert_eq!(counted(&dev), &[] as &[PathBuf]);
        assert_eq!(
            dev.check(&dotfiles.join("codex").join("hooks.json")),
            Err(Refusal::DevBuild)
        );
    }

    /// Inside a root that counts, a path with a part that ends in a dot or a space, or holds a `:`, is refused by its
    /// text, whether that part exists or not.
    #[test]
    fn an_asked_path_with_a_dotted_part_inside_a_root_is_refused() {
        let l = live();
        let codex = l.var("CODEX_HOME");
        fs::create_dir_all(codex.join("sub")).unwrap();
        let (release, dev) = l.guards(&[], true);
        assert!(dev.check(&codex.join("sub").join("hooks.json")).is_ok());
        for file in [
            codex.join("sub.").join("hooks.json"),
            codex.join("new.").join("hooks.json"),
            codex.join("sub ").join("hooks.json"),
            codex.join("hooks.json."),
            codex.join("hooks.json:x"),
            codex.join("sub::$INDEX_ALLOCATION").join("hooks.json"),
        ] {
            assert!(release.check(&file).is_ok(), "{}", file.display());
            assert_eq!(dev.check(&file), Err(Refusal::DevBuild), "{}", file.display());
        }
    }
}
