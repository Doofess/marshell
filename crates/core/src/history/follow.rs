//! A hook-reported transcript path through a WSL distro's Linux symlinks (#437, the owner's rulings of 2026-12-11).
//! Windows can neither read nor follow such a link (`IO_REPARSE_TAG_LX_SYMLINK`), so the file guard stops at it
//! (`LinkRefusal::LinuxLink`); a caller that may start the distro asks it where the link leads, and the checking goes
//! on there. A background read never asks: it skips, or refuses, as its caller says.

use crate::server::files::LinkRefusal;
use std::path::{Path, PathBuf};

/// How a distro is asked about a Linux link. `WSL` asks `wsl.exe`; tests swap each, so none runs it.
#[derive(Clone, Copy)]
pub(crate) struct DistroAsk {
    /// The installed distros (`wsl.exe -l -q`, which starts none).
    pub installed: fn() -> Vec<String>,
    /// What `readlink -f -- <path>` printed in the distro; None when it failed or was too slow.
    pub readlink: fn(&str, &str) -> Option<String>,
    /// What `findmnt --json --list -o TARGET,FSTYPE,SOURCE,OPTIONS` printed in the distro: its whole mount table, so a
    /// path that doesn't exist yet is placed too. None when it failed or was too slow.
    pub mounts: fn(&str) -> Option<String>,
}

/// What a path is checked with: the file guard's walk, how a drive letter is told to be a network drive, and how a
/// distro is asked. `REAL` is the disk and `wsl.exe`.
#[derive(Clone, Copy)]
pub(crate) struct Links {
    pub walk: fn(&Path) -> Option<LinkRefusal>,
    pub drive_is_remote: fn(char) -> bool,
    pub ask: DistroAsk,
}

impl Links {
    pub(crate) const REAL: Links = Links {
        walk: crate::server::files::link_refusal,
        drive_is_remote: crate::server::drive_is_remote,
        ask: DistroAsk {
            installed: crate::server::files::installed_distros,
            readlink: readlink_in,
            mounts: mounts_in,
        },
    };

    /// What `AppState` and `History` start with: `REAL`, but in this crate's own tests a distro that panics when it is
    /// asked, so no test runs `wsl.exe` unless it swaps in a fake (`fake`).
    pub(crate) const DEFAULT: Links = if cfg!(test) {
        Links {
            walk: crate::server::files::link_refusal,
            drive_is_remote: crate::server::drive_is_remote,
            ask: DistroAsk {
                installed: || panic!("a test asked wsl.exe for the installed distros: swap in a fake"),
                readlink: |_, _| panic!("a test asked a distro where a link leads: swap in a fake"),
                mounts: |_| panic!("a test asked a distro for its mounts: swap in a fake"),
            },
        }
    } else {
        Links::REAL
    };
}

/// How long one question to a distro may take: as long as `wsl::LIST_TIMEOUT` gives the other WSL calls.
const ASK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(8);

/// Runs `args` in `distro` with no shell (`--exec`), through the bounded runner, which ends `wsl.exe` when it is too
/// slow. What it printed, when it exited 0.
fn ask_distro(distro: &str, args: &[&str]) -> Option<String> {
    let mut argv = vec!["-d", distro, "--exec"];
    argv.extend_from_slice(args);
    let (code, out) = crate::profiles::detect::run_wsl_capture(&argv, ASK_TIMEOUT)?;
    (code == 0).then(|| crate::profiles::detect::decode_wsl_output(&out))
}

fn readlink_in(distro: &str, path: &str) -> Option<String> {
    ask_distro(distro, &["readlink", "-f", "--", path])
}

fn mounts_in(distro: &str) -> Option<String> {
    ask_distro(
        distro,
        &["findmnt", "--json", "--list", "-o", "TARGET,FSTYPE,SOURCE,OPTIONS"],
    )
}

/// Why `follow` stopped short of a path it can vouch for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unfollowed {
    /// The file guard refused the path, or the distro's answer did.
    Refused(LinkRefusal),
    /// The path is in a WSL distro that must be asked about it (where a Linux link on its way leads, or what its file
    /// is mounted on), and `may_ask` didn't let it be asked.
    Unasked { distro: String },
}

impl From<LinkRefusal> for Unfollowed {
    fn from(why: LinkRefusal) -> Self {
        Unfollowed::Refused(why)
    }
}

/// The most Linux links one path may pass through. Reason: each costs a `wsl.exe` run, and `readlink -f` already
/// resolves a whole chain, so a second one on the way is rare and a ninth is a loop.
const MAX_LINUX_LINKS: usize = 8;

/// The mount types of a distro's own disk: the only ones read as they are, under its share (the owner's ruling 2 of
/// 2026-12-11 on #437, an allow list). A drive mount of a local drive letter is read as the Windows path behind it;
/// anything else is a network location, or an answer Marshell can't read.
const OWN_DISK: [&str; 5] = ["ext4", "btrfs", "xfs", "overlay", "tmpfs"];

/// The path `path` leads to once each Linux link on its way is followed and each WSL path is placed by what its distro
/// has mounted there, or why it can't be. Blocking.
///
/// - A path on a mapped network drive refuses as `Network` before anything reads it.
/// - The file guard walks the path (`links.walk`); its refusals stand.
/// - A path on a distro's share is read, and its distro asked, only when `may_ask` says so right before each (ruling 4:
///   reading the share starts a stopped distro). Unasked, nothing there is read: `Unfollowed::Unasked`.
/// - A Linux link the guard stops at is followed where the distro says (`readlink -f`); the distro must be installed,
///   and the installed list's own spelling goes to `wsl.exe -d`, never the path's.
/// - Every Linux path reached, a link's target and the file's own path alike (ruling 3), is placed by the distro's
///   mount table (`findmnt`, asked once): its own disk stays under its share and the guard walks it again; a drive
///   mount of a local letter goes on as the Windows path behind it, wherever the distro mounts it; a share, a mapped
///   drive, CIFS, NFS and any other type refuse as `Network`.
/// - A distro that fails, is too slow or answers oddly, and a chain past `MAX_LINUX_LINKS`, refuse as `Other`.
/// - A share path whose distro isn't installed is returned as it is: nothing serves it, so its file reads as missing.
pub(crate) fn follow(path: &Path, links: &Links, may_ask: &dyn Fn(&str) -> bool) -> Result<PathBuf, Unfollowed> {
    let mut asker = Asker {
        links,
        may_ask,
        mounts: None,
    };
    let mut current = path.to_path_buf();
    let mut hops = 0;
    loop {
        // Reading a mapped network drive at all connects to its host (ADR 0008).
        if drive_letter(&current).is_some_and(links.drive_is_remote) {
            return Err(LinkRefusal::Network.into());
        }
        let share = current.to_str().and_then(crate::wsl::share_distro).map(str::to_string);
        if let Some(distro) = &share {
            asker.may(distro)?;
        }
        match (links.walk)(&current) {
            Some(LinkRefusal::LinuxLink { distro, path: link }) => {
                hops += 1;
                if hops > MAX_LINUX_LINKS {
                    return Err(LinkRefusal::Other.into());
                }
                let distro = asker.installed(&distro).ok_or(LinkRefusal::Other)?;
                let linux = asker.through(&current, &distro, &link)?;
                current = asker.place(&distro, &linux)?;
            }
            Some(why) => return Err(why.into()),
            None => {
                let Some(distro) = share else {
                    return Ok(current);
                };
                let Some(distro) = asker.installed(&distro) else {
                    return Ok(current);
                };
                let linux = crate::wsl::share_to_linux(&current).ok_or(LinkRefusal::Other)?;
                let placed = asker.place(&distro, &linux)?;
                // On the distro's own disk: the path stands as it was given. On a drive: the guard walks it there.
                if placed.to_str().and_then(crate::wsl::share_distro).is_some() {
                    return Ok(current);
                }
                current = placed;
            }
        }
    }
}

/// The upper-case drive letter `path` starts with, if any.
fn drive_letter(path: &Path) -> Option<char> {
    let text = path.to_str()?;
    let bytes = text.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| bytes[0].to_ascii_uppercase() as char)
}

/// What one `follow` asks of a distro, each question only right after `may_ask` let it.
struct Asker<'a> {
    links: &'a Links,
    may_ask: &'a dyn Fn(&str) -> bool,
    /// The distro's mount table, once asked: one `follow` asks for it once.
    mounts: Option<(String, Vec<Mount>)>,
}

impl Asker<'_> {
    fn may(&self, distro: &str) -> Result<(), Unfollowed> {
        if (self.may_ask)(distro) {
            Ok(())
        } else {
            Err(Unfollowed::Unasked {
                distro: distro.to_string(),
            })
        }
    }

    /// The installed list's own spelling of `distro`, or None when it isn't installed. Listing starts no distro.
    fn installed(&self, distro: &str) -> Option<String> {
        (self.links.ask.installed)()
            .into_iter()
            .find(|name| name.eq_ignore_ascii_case(distro))
    }

    /// The Linux path `current` names once the link `link` on its way leads where `distro` says.
    fn through(&self, current: &Path, distro: &str, link: &str) -> Result<String, Unfollowed> {
        let linux = crate::wsl::share_to_linux(current).ok_or(LinkRefusal::Other)?;
        let rest = linux
            .strip_prefix(link)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            .ok_or(LinkRefusal::Other)?;
        self.may(distro)?;
        let target = (self.links.ask.readlink)(distro, link)
            .as_deref()
            .and_then(one_linux_path)
            .ok_or(LinkRefusal::Other)?;
        let followed = format!("{}{rest}", target.trim_end_matches('/'));
        Ok(if followed.is_empty() { "/".into() } else { followed })
    }

    /// Where Windows reads `linux` in `distro` from, by what is mounted there.
    fn place(&mut self, distro: &str, linux: &str) -> Result<PathBuf, Unfollowed> {
        let links = self.links;
        let table = self.table(distro)?;
        let names = linux_names(linux).ok_or(LinkRefusal::Other)?;
        if names.iter().any(|name| !plain_name(name)) {
            return Err(LinkRefusal::Other.into());
        }
        let (depth, mount) = mount_of(table, &names).ok_or(LinkRefusal::Other)?;
        match mount_kind(mount) {
            MountKind::OwnDisk => Ok(PathBuf::from(format!(r"\\wsl.localhost\{distro}\{}", names.join("\\")))),
            MountKind::Drive { letter, base } => {
                if (links.drive_is_remote)(letter) {
                    return Err(LinkRefusal::Network.into());
                }
                let below: Vec<&str> = base
                    .iter()
                    .map(String::as_str)
                    .chain(names[depth..].iter().copied())
                    .collect();
                let text = format!("{letter}:\\{}", below.join("\\"));
                // A reserved name (`C:\x\CON`) would open a device.
                if crate::server::refused(&text) {
                    return Err(LinkRefusal::Other.into());
                }
                Ok(PathBuf::from(text))
            }
            MountKind::Network => Err(LinkRefusal::Network.into()),
            MountKind::Odd => Err(LinkRefusal::Other.into()),
        }
    }

    /// `distro`'s mount table, asked for the first time it is needed.
    fn table(&mut self, distro: &str) -> Result<&[Mount], Unfollowed> {
        if !matches!(&self.mounts, Some((asked, _)) if asked == distro) {
            self.may(distro)?;
            let table = (self.links.ask.mounts)(distro)
                .as_deref()
                .and_then(mount_table)
                .ok_or(LinkRefusal::Other)?;
            self.mounts = Some((distro.to_string(), table));
        }
        match &self.mounts {
            Some((_, table)) => Ok(table),
            None => Err(LinkRefusal::Other.into()),
        }
    }
}

/// A name that reads as itself in a Windows path: not `.` or `..`, and no `\`, `:` or control character.
fn plain_name(name: &str) -> bool {
    name != "." && name != ".." && !name.chars().any(|c| c == '\\' || c == ':' || c.is_control())
}

/// What a mount is, for what `follow` does with a path on it.
#[derive(Debug, PartialEq, Eq)]
enum MountKind {
    /// The distro's own disk.
    OwnDisk,
    /// A drive mount (drvfs) of a drive letter, or of a folder on one: the letter and the folder's names.
    Drive { letter: char, base: Vec<String> },
    /// A network location: a share as the source, or any type that is neither the distro's own disk nor a drive mount.
    Network,
    /// An answer Marshell can't read: a drive mount with no drive letter, or two that disagree, or a type with no name.
    Odd,
}

/// Whether `text` names a share: `\\host\share`, `//host/share`, or drvfs's `UNC\host\share`.
fn names_a_share(text: &str) -> bool {
    text.starts_with(r"\\")
        || text.starts_with("//")
        || text.get(..4).is_some_and(|head| head.eq_ignore_ascii_case(r"UNC\"))
}

fn mount_kind(mount: &Mount) -> MountKind {
    let source = mount.source.as_deref().unwrap_or_default();
    // drvfs over 9P writes its options as one `aname=drvfs;path=C:\;...` option among the comma-separated ones.
    let options: Vec<&str> = mount.options.as_deref().unwrap_or_default().split([',', ';']).collect();
    let path_option = options.iter().find_map(|option| option.strip_prefix("path="));
    if names_a_share(source) || path_option.is_some_and(names_a_share) {
        return MountKind::Network;
    }
    let fstype = mount.fstype.as_str();
    if OWN_DISK.contains(&fstype) {
        return MountKind::OwnDisk;
    }
    let drive_mount = fstype == "drvfs" || (fstype == "9p" && options.contains(&"aname=drvfs"));
    if !drive_mount {
        // CIFS, NFS, sshfs, rclone, davfs, a 9P server, and any type Marshell doesn't know (ruling 2).
        return if fstype.is_empty() || fstype.chars().any(|c| c.is_whitespace() || c.is_control()) {
            MountKind::Odd
        } else {
            MountKind::Network
        };
    }
    let from_source = drive_base(source);
    // WSL 2 names the drive in `path=`, and its source is that drive or the word `drvfs`; WSL 1's has no `path=`.
    let drive = match path_option {
        Some(path) => drive_base(path).filter(|drive| from_source.as_ref() == Some(drive) || source == "drvfs"),
        None => from_source,
    };
    match drive {
        Some((letter, base)) => MountKind::Drive { letter, base },
        None => MountKind::Odd,
    }
}

/// The drive letter, upper case, and the folder names of `C:`, `C:\` or `C:\Users`. None for anything else, a `.`, `..`
/// or `:` among the names included.
fn drive_base(text: &str) -> Option<(char, Vec<String>)> {
    let mut chars = text.chars();
    let letter = chars.next().filter(char::is_ascii_alphabetic)?.to_ascii_uppercase();
    let rest = chars.as_str().strip_prefix(':')?;
    if !rest.is_empty() && !rest.starts_with(['\\', '/']) {
        return None;
    }
    let names: Vec<String> = rest
        .split(['\\', '/'])
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect();
    names.iter().all(|name| plain_name(name)).then_some((letter, names))
}

/// One row of a distro's mount table, as `findmnt --json --list` names its columns. A column findmnt adds, or a nested
/// `children` list (a findmnt that ignored `--list`), fails the parse: a mount Marshell didn't read could be a network
/// one below the path.
#[derive(Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Mount {
    target: String,
    fstype: String,
    source: Option<String>,
    options: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct MountTable {
    filesystems: Vec<Mount>,
}

/// The mounts `answer` lists. None for anything but findmnt's JSON with exactly the four columns asked for.
fn mount_table(answer: &str) -> Option<Vec<Mount>> {
    serde_json::from_str::<MountTable>(answer)
        .ok()
        .map(|table| table.filesystems)
}

/// The names of an absolute Linux path, empty ones dropped. None for a relative path.
fn linux_names(path: &str) -> Option<Vec<&str>> {
    path.starts_with('/')
        .then(|| path.split('/').filter(|name| !name.is_empty()).collect())
}

/// The mount the Linux path of `names` is on, with how many of its names its target takes: the deepest one whose target
/// holds it, and of two at one target the later, which hides the earlier. None when none holds it. The path need not
/// exist (a conversation not written yet): only the table is read.
fn mount_of<'a>(table: &'a [Mount], names: &[&str]) -> Option<(usize, &'a Mount)> {
    table
        .iter()
        .filter_map(|mount| {
            let target = linux_names(&mount.target)?;
            names.starts_with(&target).then_some((target.len(), mount))
        })
        // `max_by_key` keeps the last of equal keys: the mount made last at a target.
        .max_by_key(|(depth, _)| *depth)
}

/// The one absolute Linux path `answer` holds, a trailing line end aside. None for more than one line, a relative
/// path, a control character or a `\`, and a name Windows would read as another: one ending in `.` or a space (Windows
/// drops them), or holding a `:` (a stream suffix).
fn one_linux_path(answer: &str) -> Option<String> {
    let path = answer.strip_suffix('\n').unwrap_or(answer);
    let path = path.strip_suffix('\r').unwrap_or(path);
    if !path.starts_with('/') || path.chars().any(|c| c.is_control() || c == '\\') {
        return None;
    }
    let odd = |name: &str| name.ends_with(['.', ' ']) || name.contains(':');
    (!path.split('/').any(odd)).then(|| path.to_string())
}

/// A fake WSL distro for the crate's tests of what follows a transcript path: `NoSuchDistro6k`, a name no real distro
/// has, in which each `/home/<user>/.claude` is a Linux link (a dotfiles `~/.claude`) to the local folder `link_to`
/// names, seen through `/mnt/<drive>`, or to a folder on a CIFS mount (`link_to_share`). The fake guard stops at such
/// a link and passes every other path to the real walk, which never sees the distro's share. Each test takes its own
/// user, so tests that run at once don't share one.
#[cfg(test)]
pub(crate) mod fake {
    use super::{DistroAsk, Links};
    use crate::server::files::LinkRefusal;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Mutex;

    pub(crate) const DISTRO: &str = "NoSuchDistro6k";

    /// Where each user's link leads, as the distro says, by the link's path.
    static TARGETS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    /// The network mounts `link_to_share` added, by target: the share each mounts.
    static SHARES: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
    /// How many times the distro was asked where each link leads.
    static ASKED: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

    fn link_of(user: &str) -> String {
        format!("/home/{user}/.claude")
    }

    /// Makes `user`'s `~/.claude` a link to `folder`, a local folder.
    pub(crate) fn link_to(user: &str, folder: &Path) {
        let text = folder.to_str().unwrap();
        let (drive, rest) = text.split_once(":\\").unwrap();
        let target = format!("/mnt/{}/{}", drive.to_ascii_lowercase(), rest.replace('\\', "/"));
        TARGETS.lock().unwrap().insert(link_of(user), target);
    }

    /// Makes `user`'s `~/.claude` a link to a folder on a CIFS mount of `//nas/<user>` at `/srv/<user>`.
    pub(crate) fn link_to_share(user: &str) {
        TARGETS
            .lock()
            .unwrap()
            .insert(link_of(user), format!("/srv/{user}/claude"));
        SHARES
            .lock()
            .unwrap()
            .insert(format!("/srv/{user}"), format!("//nas/{user}"));
    }

    /// How many times the distro was asked where `user`'s link leads.
    pub(crate) fn asked(user: &str) -> usize {
        ASKED.lock().unwrap().get(&link_of(user)).copied().unwrap_or(0)
    }

    /// The Linux path a Claude hook in the distro reports for `user`'s conversation `id`.
    pub(crate) fn transcript(user: &str, id: &str) -> String {
        format!("{}/projects/-home-{user}-proj/{id}.jsonl", link_of(user))
    }

    fn walk(path: &Path) -> Option<LinkRefusal> {
        if crate::wsl::share_distro(path.to_str()?).is_some() {
            let linux = crate::wsl::share_to_linux(path)?;
            let user = linux.strip_prefix("/home/")?.split('/').next()?;
            let link = link_of(user);
            return linux.starts_with(&format!("{link}/")).then(|| LinkRefusal::LinuxLink {
                distro: DISTRO.into(),
                path: link,
            });
        }
        crate::server::files::link_refusal(path)
    }

    fn readlink(_: &str, link: &str) -> Option<String> {
        *ASKED.lock().unwrap().entry(link.to_string()).or_default() += 1;
        TARGETS.lock().unwrap().get(link).map(|target| format!("{target}\n"))
    }

    /// The fake distro's mount table: its own disk at `/`, each Windows drive at `/mnt/<drive>` as WSL 2 mounts it,
    /// and the CIFS mounts `link_to_share` added.
    fn mounts(_: &str) -> Option<String> {
        let mut rows = vec![serde_json::json!({
            "target": "/", "fstype": "ext4", "source": "/dev/sdc", "options": "rw,relatime"
        })];
        for drive in 'a'..='z' {
            let upper = drive.to_ascii_uppercase();
            rows.push(serde_json::json!({
                "target": format!("/mnt/{drive}"),
                "fstype": "9p",
                "source": format!("{upper}:\\"),
                "options": format!("rw,noatime,aname=drvfs;path={upper}:\\;uid=1000;gid=1000"),
            }));
        }
        for (target, share) in SHARES.lock().unwrap().iter() {
            rows.push(serde_json::json!({
                "target": target, "fstype": "cifs", "source": share, "options": "rw,relatime"
            }));
        }
        Some(serde_json::json!({ "filesystems": rows }).to_string())
    }

    /// The fake distro, which answers.
    pub(crate) fn links() -> Links {
        Links {
            walk,
            drive_is_remote: |_| false,
            ask: DistroAsk {
                installed: || vec![DISTRO.into()],
                readlink,
                mounts,
            },
        }
    }

    /// The fake distro, for a test that it is never asked: asking it panics.
    pub(crate) fn never_asked() -> Links {
        Links {
            ask: DistroAsk {
                installed: || panic!("the distro was asked"),
                readlink: |_, _| panic!("the distro was asked"),
                mounts: |_| panic!("the distro was asked"),
            },
            ..links()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    thread_local! {
        /// What the fake distro was asked on this test's thread, in order.
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn asked() -> Vec<String> {
        ASKED.with_borrow(Clone::clone)
    }

    fn ask(question: String) {
        ASKED.with_borrow_mut(|asked| asked.push(question));
    }

    fn installed() -> Vec<String> {
        vec!["Ubuntu".into()]
    }

    /// A dotfiles distro: `/home/me/.claude` is a link to `/home/me/dotfiles/claude`, `/home/me/z` to the mapped drive
    /// `/mnt/z/x`, `/home/me/c` to `/mnt/c/Users/me`, `/home/me/nas` to a CIFS mount, `/home/me/odd` answers two lines.
    fn readlink(distro: &str, path: &str) -> Option<String> {
        ask(format!("readlink {distro} {path}"));
        let target = match path {
            "/home/me/.claude" => "/home/me/dotfiles/claude",
            "/home/me/z" => "/mnt/z/x",
            "/home/me/c" => "/mnt/c/Users/me",
            "/home/me/nas" => "/srv/nas",
            "/home/me/odd" => "/home/me/a\n/home/me/b",
            "/home/me/rel" => "home/me/x",
            "/home/me/dot" => "/home/me/x.",
            "/home/me/loop" => "/home/me/loop2",
            "/home/me/loop2" => "/home/me/loop",
            _ => return None,
        };
        Some(format!("{target}\n"))
    }

    /// A row of a fake mount table.
    fn row(target: &str, fstype: &str, source: &str, options: &str) -> serde_json::Value {
        serde_json::json!({ "target": target, "fstype": fstype, "source": source, "options": options })
    }

    fn table(rows: Vec<serde_json::Value>) -> Option<String> {
        Some(serde_json::json!({ "filesystems": rows }).to_string())
    }

    /// The distro's own disk at `/`, and the drives `C:` and `Z:` where WSL 2 mounts them.
    fn disk_and_drives() -> Vec<serde_json::Value> {
        vec![
            row("/", "ext4", "/dev/sdc", "rw,relatime"),
            row("/mnt/c", "9p", r"C:\", r"rw,noatime,aname=drvfs;path=C:\;uid=1000"),
            row("/mnt/z", "9p", r"Z:\", r"rw,noatime,aname=drvfs;path=Z:\;uid=1000"),
        ]
    }

    /// The usual table, with a CIFS mount at `/srv/nas`.
    fn mounts(distro: &str) -> Option<String> {
        ask(format!("findmnt {distro}"));
        let mut rows = disk_and_drives();
        rows.push(row("/srv/nas", "cifs", "//nas/share", "rw"));
        table(rows)
    }

    fn fake_ask() -> DistroAsk {
        DistroAsk {
            installed,
            readlink,
            mounts,
        }
    }

    /// The share path of `linux` in Ubuntu, as the hook reports it.
    fn share(linux: &str) -> PathBuf {
        PathBuf::from(format!(r"\\wsl.localhost\Ubuntu{}", linux.replace('/', "\\")))
    }

    /// The walk the file guard makes on this fake distro: a path that passes one of the fake links stops there, and
    /// every other path passes, except `Z:\x\...`'s `refused.jsonl`, which a Windows link refuses.
    fn walk(path: &Path) -> Option<LinkRefusal> {
        let text = path.to_str().unwrap();
        if text.ends_with(r"refused.jsonl") {
            return Some(LinkRefusal::Network);
        }
        let linux = crate::wsl::share_to_linux(path)?;
        [
            "/home/me/.claude",
            "/home/me/z",
            "/home/me/c",
            "/home/me/nas",
            "/home/me/odd",
            "/home/me/rel",
        ]
        .into_iter()
        .chain(["/home/me/dot", "/home/me/loop", "/home/me/loop2", "/home/me/gone"])
        .find(|link| linux == *link || linux.starts_with(&format!("{link}/")))
        .map(|link| LinkRefusal::LinuxLink {
            distro: "ubuntu".into(),
            path: link.into(),
        })
    }

    fn local_drives(_: char) -> bool {
        false
    }

    fn z_is_mapped(letter: char) -> bool {
        letter == 'Z'
    }

    fn links() -> Links {
        Links {
            walk,
            drive_is_remote: local_drives,
            ask: fake_ask(),
        }
    }

    fn always(_: &str) -> bool {
        true
    }

    fn refused(why: LinkRefusal) -> Result<PathBuf, Unfollowed> {
        Err(Unfollowed::Refused(why))
    }

    #[test]
    fn a_dotfiles_link_inside_the_distro_is_followed_under_its_share() {
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, Ok(share("/home/me/dotfiles/claude/projects/p/abc-1.jsonl")));
        // The installed list's spelling goes to `-d`, never the path's.
        assert_eq!(asked(), ["readlink Ubuntu /home/me/.claude", "findmnt Ubuntu"]);
    }

    #[test]
    fn a_path_with_no_linux_link_off_any_distro_asks_nothing() {
        let local = PathBuf::from(r"C:\Users\me\.claude\projects\abc-1.jsonl");
        assert_eq!(follow(&local, &links(), &always), Ok(local));
        assert!(asked().is_empty(), "{:?}", asked());
    }

    #[test]
    fn a_distro_that_may_not_be_asked_is_never_asked() {
        let got = follow(&share("/home/me/.claude/abc-1.jsonl"), &links(), &|_| false);
        assert_eq!(
            got,
            Err(Unfollowed::Unasked {
                distro: "Ubuntu".into()
            })
        );
        assert!(asked().is_empty(), "{:?}", asked());
    }

    #[test]
    fn a_distro_that_isnt_installed_is_refused_unasked() {
        let mut none = links();
        none.ask.installed = Vec::new;
        let got = follow(&share("/home/me/.claude/abc-1.jsonl"), &none, &always);
        assert_eq!(got, refused(LinkRefusal::Other));
        assert!(asked().is_empty(), "{:?}", asked());
    }

    #[test]
    fn a_network_mount_inside_the_distro_is_a_network_location() {
        let got = follow(&share("/home/me/nas/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, refused(LinkRefusal::Network));
    }

    #[test]
    fn a_link_to_a_windows_drive_is_checked_as_that_windows_path() {
        // A local drive: the Windows path goes on, and the guard checks it.
        assert_eq!(
            follow(&share("/home/me/c/.claude/abc-1.jsonl"), &links(), &always),
            Ok(PathBuf::from(r"C:\Users\me\.claude\abc-1.jsonl"))
        );
        // A refusal the guard finds on the Windows side stands.
        assert_eq!(
            follow(&share("/home/me/c/refused.jsonl"), &links(), &always),
            refused(LinkRefusal::Network)
        );
        // A mapped network drive is a network location.
        let mut mapped = links();
        mapped.drive_is_remote = z_is_mapped;
        assert_eq!(
            follow(&share("/home/me/z/abc-1.jsonl"), &mapped, &always),
            refused(LinkRefusal::Network)
        );
    }

    #[test]
    fn a_distro_that_fails_or_answers_oddly_is_refused() {
        for linux in [
            // `readlink` failed.
            "/home/me/gone/abc-1.jsonl",
            // Two lines, a relative path, a name Windows would read as another.
            "/home/me/odd/abc-1.jsonl",
            "/home/me/rel/abc-1.jsonl",
            "/home/me/dot/abc-1.jsonl",
        ] {
            assert_eq!(
                follow(&share(linux), &links(), &always),
                refused(LinkRefusal::Other),
                "{linux}"
            );
        }
        let mut no_mounts = links();
        no_mounts.ask.mounts = |_| None;
        assert_eq!(
            follow(&share("/home/me/.claude/abc-1.jsonl"), &no_mounts, &always),
            refused(LinkRefusal::Other)
        );
        // Not findmnt's JSON, a column more than asked for, and a tree findmnt nested though `--list` was given.
        let mut odd_tables = links();
        for answer in [
            |_: &str| Some("ext4\n".to_string()),
            |_: &str| {
                table(vec![serde_json::json!({
                    "target": "/", "fstype": "ext4", "source": "/dev/sdc", "options": "rw", "label": "x"
                })])
            },
            |_: &str| {
                table(vec![serde_json::json!({
                    "target": "/", "fstype": "ext4", "source": "/dev/sdc", "options": "rw", "children": []
                })])
            },
        ] {
            odd_tables.ask.mounts = answer;
            assert_eq!(
                follow(&share("/home/me/.claude/abc-1.jsonl"), &odd_tables, &always),
                refused(LinkRefusal::Other)
            );
        }
    }

    #[test]
    fn a_loop_of_linux_links_stops_at_the_cap() {
        let got = follow(&share("/home/me/loop/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, refused(LinkRefusal::Other));
    }

    /// Mounts a distro may hold beside its own disk, for the allow list (ruling 2 of 2026-12-11 on #437, the review's
    /// Important 1).
    fn wide_mounts(distro: &str) -> Option<String> {
        ask(format!("findmnt {distro}"));
        let mut rows = disk_and_drives();
        rows.extend([
            row("/srv/nas", "cifs", "//nas/share", "rw"),
            // `mount -t drvfs '\\nas\share' ~/unc`.
            row(
                "/home/me/unc",
                "9p",
                r"\\nas\share",
                r"rw,aname=drvfs;path=UNC\nas\share;uid=1000",
            ),
            // The same, its source given only in `path=`.
            row("/home/me/unc2", "9p", "drvfs", r"rw,aname=drvfs;path=\\nas\share"),
            // A mapped `Z:` mounted where no drive letter shows: `mount -t drvfs Z: /mnt/nas`.
            row("/mnt/nas", "9p", r"Z:\", r"rw,aname=drvfs;path=Z:\;uid=1000"),
            // A local folder of `C:` mounted on its own.
            row(
                "/home/me/win",
                "9p",
                r"C:\Users",
                r"rw,aname=drvfs;path=C:\Users;uid=1000",
            ),
            // WSL 1's drive mounts have no `path=`.
            row("/home/me/wsl1", "drvfs", r"C:\", "rw,noatime,case=off"),
            // A CIFS mount below a folder of the distro's own disk.
            row("/home/me/deep/projects", "cifs", "//nas/p", "rw"),
            row("/home/me/weird", "fuse.weirdfs", "weird", "rw"),
            row("/home/me/rclone", "fuse.rclone", "remote:", "rw"),
            row("/home/me/drivers", "9p", "drivers", "ro,aname=drivers"),
            row("/home/me/oddsrc", "drvfs", "somewhere", "rw"),
            row("/home/me/mismatch", "9p", r"C:\", r"rw,aname=drvfs;path=D:\"),
        ]);
        table(rows)
    }

    fn wide() -> Links {
        Links {
            ask: DistroAsk {
                mounts: wide_mounts,
                ..fake_ask()
            },
            drive_is_remote: z_is_mapped,
            ..links()
        }
    }

    /// The Important 1 of the review of `d13f2709`: a Windows share the distro mounts through drvfs is reported as `9p`
    /// or `drvfs` and was followed, so Windows connected to its host. Only the distro's own disk and a drive mount of a
    /// local drive letter are followed; a UNC source, a mapped drive anywhere, CIFS and any unknown type are a network
    /// location, and a drive mount Marshell can't read is refused as one it can't follow.
    #[test]
    fn only_the_distros_own_disk_and_local_drives_are_followed() {
        let wide = wide();
        for linux in [
            "/home/me/unc/abc-1.jsonl",
            "/home/me/unc2/abc-1.jsonl",
            "/mnt/nas/x/abc-1.jsonl",
            "/mnt/z/x/abc-1.jsonl",
            "/srv/nas/abc-1.jsonl",
            "/home/me/weird/abc-1.jsonl",
            "/home/me/rclone/abc-1.jsonl",
            "/home/me/drivers/abc-1.jsonl",
        ] {
            assert_eq!(
                follow(&share(linux), &wide, &always),
                refused(LinkRefusal::Network),
                "{linux}"
            );
        }
        for linux in ["/home/me/oddsrc/abc-1.jsonl", "/home/me/mismatch/abc-1.jsonl"] {
            assert_eq!(
                follow(&share(linux), &wide, &always),
                refused(LinkRefusal::Other),
                "{linux}"
            );
        }
        // A local drive, wherever it is mounted, is read as the Windows path behind it.
        for (linux, windows) in [
            ("/mnt/c/Users/me/abc-1.jsonl", r"C:\Users\me\abc-1.jsonl"),
            ("/home/me/win/me/abc-1.jsonl", r"C:\Users\me\abc-1.jsonl"),
            ("/home/me/wsl1/x/abc-1.jsonl", r"C:\x\abc-1.jsonl"),
        ] {
            assert_eq!(
                follow(&share(linux), &wide, &always),
                Ok(PathBuf::from(windows)),
                "{linux}"
            );
        }
        // The distro's own disk keeps its share path.
        let own = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&own, &wide, &always), Ok(own));
    }

    /// The same mounts reached through a Linux link: a mapped `Z:` at `/mnt/nas` was read as a folder of the distro.
    #[test]
    fn a_link_to_a_drive_mount_is_checked_by_what_is_mounted_there() {
        fn readlink(distro: &str, path: &str) -> Option<String> {
            ask(format!("readlink {distro} {path}"));
            let target = match path {
                "/home/me/mapped" => "/mnt/nas/x",
                "/home/me/share" => "/home/me/unc/x",
                "/home/me/local" => "/home/me/win/me",
                _ => return None,
            };
            Some(format!("{target}\n"))
        }
        fn walk(path: &Path) -> Option<LinkRefusal> {
            let linux = crate::wsl::share_to_linux(path)?;
            ["/home/me/mapped", "/home/me/share", "/home/me/local"]
                .into_iter()
                .find(|link| linux.starts_with(&format!("{link}/")))
                .map(|link| LinkRefusal::LinuxLink {
                    distro: "Ubuntu".into(),
                    path: link.into(),
                })
        }
        let linked = Links {
            walk,
            ask: DistroAsk { readlink, ..wide().ask },
            ..wide()
        };
        for linux in ["/home/me/mapped/abc-1.jsonl", "/home/me/share/abc-1.jsonl"] {
            assert_eq!(
                follow(&share(linux), &linked, &always),
                refused(LinkRefusal::Network),
                "{linux}"
            );
        }
        assert_eq!(
            follow(&share("/home/me/local/abc-1.jsonl"), &linked, &always),
            Ok(PathBuf::from(r"C:\Users\me\abc-1.jsonl"))
        );
    }

    /// `[automount] root = /` mounts the drives at `/c` and `/z`: those are drives, and `/mnt/c` is a folder of the
    /// distro's own disk.
    #[test]
    fn a_drive_mount_root_other_than_mnt_is_honoured() {
        fn root_mounts(distro: &str) -> Option<String> {
            ask(format!("findmnt {distro}"));
            table(vec![
                row("/", "ext4", "/dev/sdc", "rw"),
                row("/c", "9p", r"C:\", r"rw,aname=drvfs;path=C:\"),
                row("/z", "9p", r"Z:\", r"rw,aname=drvfs;path=Z:\"),
            ])
        }
        let root = Links {
            ask: DistroAsk {
                mounts: root_mounts,
                ..fake_ask()
            },
            drive_is_remote: z_is_mapped,
            ..links()
        };
        assert_eq!(
            follow(&share("/c/Users/me/abc-1.jsonl"), &root, &always),
            Ok(PathBuf::from(r"C:\Users\me\abc-1.jsonl"))
        );
        assert_eq!(
            follow(&share("/z/x/abc-1.jsonl"), &root, &always),
            refused(LinkRefusal::Network)
        );
        let folder = share("/mnt/c/x/abc-1.jsonl");
        assert_eq!(follow(&folder, &root, &always), Ok(folder));
    }

    /// Ruling 3 of 2026-12-11 on #437: the file's own mount is checked, not only a link's target, so a network mount
    /// below the target, and a transcript stored straight on one with no link, are network locations. A path on the
    /// distro's own disk asks the distro once.
    #[test]
    fn the_files_own_mount_is_checked() {
        fn readlink(distro: &str, path: &str) -> Option<String> {
            ask(format!("readlink {distro} {path}"));
            (path == "/home/me/below").then(|| "/home/me/deep\n".to_string())
        }
        fn walk(path: &Path) -> Option<LinkRefusal> {
            let linux = crate::wsl::share_to_linux(path)?;
            linux.starts_with("/home/me/below/").then(|| LinkRefusal::LinuxLink {
                distro: "Ubuntu".into(),
                path: "/home/me/below".into(),
            })
        }
        let deep = Links {
            walk,
            ask: DistroAsk { readlink, ..wide().ask },
            ..wide()
        };
        assert_eq!(
            follow(&share("/home/me/below/projects/p/abc-1.jsonl"), &deep, &always),
            refused(LinkRefusal::Network)
        );
        assert_eq!(
            follow(&share("/srv/nas/claude/abc-1.jsonl"), &links(), &always),
            refused(LinkRefusal::Network)
        );
        // A plain path on the distro's own disk: the distro is asked for its mounts, once.
        ASKED.with_borrow_mut(Vec::clear);
        let plain = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&plain, &links(), &always), Ok(plain));
        assert_eq!(asked(), ["findmnt Ubuntu"]);
    }

    /// A transcript stored straight on a mapped network drive (a WSL tab's `/mnt/z`, kept as `Z:\...`) is a network
    /// location too, before any read of it.
    #[test]
    fn a_path_on_a_mapped_drive_is_a_network_location() {
        let mut mapped = links();
        mapped.drive_is_remote = z_is_mapped;
        mapped.walk = |path| panic!("{} was read", path.display());
        assert_eq!(
            follow(Path::new(r"Z:\x\.claude\abc-1.jsonl"), &mapped, &always),
            refused(LinkRefusal::Network)
        );
    }

    /// A path on a distro's share that may not be asked about is never read: not its links, and not its own mount.
    #[test]
    fn an_unasked_path_on_a_share_is_never_read() {
        let mut unread = links();
        unread.walk = |path| panic!("{} was read", path.display());
        assert_eq!(
            follow(&share("/home/me/work/abc-1.jsonl"), &unread, &|_| false),
            Err(Unfollowed::Unasked {
                distro: "Ubuntu".into()
            })
        );
        assert!(asked().is_empty(), "{:?}", asked());
    }

    /// Ruling 4 of 2026-12-11 on #437: whether the distro may be asked is asked right before each question, never once
    /// for many: before its share is read, before `readlink`, and before `findmnt`. A distro that stopped meanwhile is
    /// asked nothing more.
    #[test]
    fn may_ask_is_asked_right_before_each_question() {
        let may_ask = |distro: &str| {
            ask(format!("may ask {distro}"));
            true
        };
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &may_ask);
        assert_eq!(got, Ok(share("/home/me/dotfiles/claude/projects/p/abc-1.jsonl")));
        assert_eq!(
            asked(),
            [
                "may ask Ubuntu",
                "may ask Ubuntu",
                "readlink Ubuntu /home/me/.claude",
                "may ask Ubuntu",
                "findmnt Ubuntu",
                "may ask Ubuntu",
            ]
        );
        ASKED.with_borrow_mut(Vec::clear);
        let calls = std::cell::Cell::new(0);
        let stops = |_: &str| {
            calls.set(calls.get() + 1);
            calls.get() <= 2
        };
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &stops);
        assert!(matches!(got, Err(Unfollowed::Unasked { .. })), "{got:?}");
        assert_eq!(asked(), ["readlink Ubuntu /home/me/.claude"]);
    }

    #[test]
    fn any_other_refusal_of_the_guard_stands() {
        for why in [LinkRefusal::Network, LinkRefusal::Other, LinkRefusal::UnreadableFolder] {
            let mut refusing = links();
            refusing.walk = match why {
                LinkRefusal::Network => |_| Some(LinkRefusal::Network),
                LinkRefusal::Other => |_| Some(LinkRefusal::Other),
                _ => |_| Some(LinkRefusal::UnreadableFolder),
            };
            assert_eq!(follow(Path::new(r"C:\x\abc-1.jsonl"), &refusing, &always), refused(why));
        }
    }
}
