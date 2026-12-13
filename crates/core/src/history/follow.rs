//! A hook-reported transcript path through a WSL distro's Linux symlinks (#437, the owner's rulings of 2026-12-11).
//! Windows can neither read nor follow such a link (`IO_REPARSE_TAG_LX_SYMLINK`), so the file guard stops at it
//! (`LinkRefusal::LinuxLink`); a caller that may start the distro asks it where the link leads, and the checking goes
//! on there. A background read never asks: it skips, or refuses, as its caller says.

use crate::server::files::LinkRefusal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Why a distro gave no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Silence {
    /// It failed, or said too much.
    Failed,
    /// It didn't answer within the wait it was given: a distro still starting, say.
    Late,
}

/// What a distro printed, or why it printed nothing Marshell reads.
pub(crate) type Answer = Result<String, Silence>;

/// How a distro is asked about a Linux link. `WSL` asks `wsl.exe`; tests swap each, so none runs it. Each question
/// waits up to the deadline it is given: the one `follow` was given, shared by all its questions.
#[derive(Clone, Copy)]
pub(crate) struct DistroAsk {
    /// The installed distros (`wsl.exe -l -q`, which starts none), or None when WSL's list is unknown: the call failed
    /// or didn't answer in time.
    pub installed: fn(Instant) -> Option<Vec<String>>,
    /// What `readlink -- <link>` (`readlink_args`) printed in the distro: the one link's own target.
    pub readlink: fn(&str, &str, Instant) -> Answer,
    /// The distro's `/proc/self/mountinfo` (`MOUNTS_ARGS`): its whole mount table, so a path that doesn't exist yet is
    /// placed too.
    pub mounts: fn(&str, Instant) -> Answer,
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
            installed: crate::server::files::installed_distros_by,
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
                installed: |_| panic!("a test asked wsl.exe for the installed distros: swap in a fake"),
                readlink: |_, _, _| panic!("a test asked a distro where a link leads: swap in a fake"),
                mounts: |_, _| panic!("a test asked a distro for its mounts: swap in a fake"),
            },
        }
    } else {
        Links::REAL
    };
}

/// How long background work (the archive pass, a turn's copy, the bar's shown command) waits for a running distro's
/// answers about one conversation, all of them together, the installed list and Codex's `.zst` retry included: as long
/// as `wsl::LIST_TIMEOUT` gives the other WSL calls. A late one is tried again on the next pass (ruling 2 of
/// issuecomment-7630560519 on #437, and the lead's follow-up round: one budget per pass, not per question).
pub(crate) const SHORT_WAIT: Duration = Duration::from_secs(8);

/// How long a Resume, Restart or "Open in system terminal" click waits in all for a distro it may be starting: the
/// installed list, the mount table and every `readlink` hop together (ruling 2 of issuecomment-7630560519 on #437, and
/// the lead's follow-up round: one deadline per click). Reason: a stopped distro can take longer than `SHORT_WAIT` to
/// boot, and a click refused too soon only makes the person click again.
pub(crate) const CLICK_WAIT: Duration = Duration::from_secs(30);

/// The most `wsl.exe -l --running` may take, as for the other WSL calls (`wsl::LIST_TIMEOUT`).
pub(crate) const RUNNING_LIST_WAIT: Duration = Duration::from_secs(8);

/// The WSL distros that run now (`wsl.exe -l --running`, which starts none), asked afresh, within the time left until
/// `deadline` and at most `RUNNING_LIST_WAIT`. Empty when no time is left, and then `wsl.exe` isn't started (the lead's
/// follow-up round on #437: a quiet caller's running-list checks share its deadline).
pub(crate) fn running_by(deadline: Instant) -> Vec<String> {
    running_by_with(deadline, crate::wsl::list_running)
}

/// `running_by` with the lister `list` given how long it may wait, so a test sees the wait without running `wsl.exe`.
fn running_by_with(deadline: Instant, list: impl FnOnce(Duration) -> Vec<String>) -> Vec<String> {
    let wait = deadline
        .saturating_duration_since(Instant::now())
        .min(RUNNING_LIST_WAIT);
    if wait.is_zero() {
        return Vec::new();
    }
    list(wait)
}

/// Runs `args` in `distro` with no shell (`--exec`), through the bounded runner, which ends `wsl.exe` at `deadline` or
/// when it prints more than `max_bytes`. A deadline already past is `Late`, and `wsl.exe` isn't started.
fn ask_distro(distro: &str, args: &[&str], deadline: Instant, max_bytes: usize) -> Answer {
    if !cfg!(windows) {
        return Err(Silence::Failed);
    }
    let wait = deadline.saturating_duration_since(Instant::now());
    if wait.is_zero() {
        return Err(Silence::Late);
    }
    let mut cmd = std::process::Command::new("wsl.exe");
    cmd.args(["-d", distro, "--exec"]).args(args);
    heard(crate::agents::run_bounded_with(cmd, wait, None, max_bytes))
}

/// What a distro's run said: what it printed when it exited 0, `Late` when the wait ran out, and `Failed` otherwise.
fn heard(run: crate::agents::Bounded) -> Answer {
    match run {
        crate::agents::Bounded::Done(0, out, _) => Ok(crate::profiles::detect::decode_wsl_output(&out)),
        crate::agents::Bounded::Deadline => Err(Silence::Late),
        _ => Err(Silence::Failed),
    }
}

/// The most `readlink` may print. Reason: a Linux path is at most 4096 bytes (`PATH_MAX`); the rest is room for an
/// error line.
const READLINK_CAP: usize = 64 * 1024;

/// What `readlink_in` runs in the distro, with no shell: the one link's own target, with no `-f` (ruling 1 of
/// issuecomment-7630560519 on #437). Reason: `-f` makes the distro follow every link past this one, through a share
/// or a Windows junction to one seen through drvfs, before Marshell has placed it.
fn readlink_args(link: &str) -> [&str; 3] {
    ["readlink", "--", link]
}

fn readlink_in(distro: &str, path: &str, deadline: Instant) -> Answer {
    ask_distro(distro, &readlink_args(path), deadline, READLINK_CAP)
}

/// What `mounts_in` runs in the distro, with no shell (ruling 4 of 2026-12-11, issuecomment-7624903659 on #437).
/// `/proc/self/mountinfo` works: Marshell passes it to `wsl.exe` unchanged. Reason it isn't `/proc/thread-self`: a probe
/// once seemed to show `/proc/self` failing, but Git Bash's MSYS path conversion had rewritten `/proc/self/...` to
/// `/proc/<pid>/...` before `wsl.exe` saw it (the lead's correction, issuecomment-7629186520).
const MOUNTS_ARGS: [&str; 2] = ["cat", "/proc/self/mountinfo"];

/// The distro's mount table, which every distro has, read by `cat` (`MOUNTS_ARGS`), up to `MOUNT_TABLE_CAP` (ruling 4
/// of issuecomment-7626500036).
fn mounts_in(distro: &str, deadline: Instant) -> Answer {
    ask_distro(distro, &MOUNTS_ARGS, deadline, MOUNT_TABLE_CAP)
}

/// Why `follow` stopped short of a path it can vouch for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unfollowed {
    /// The file guard refused the path, or the distro's answer did.
    Refused(LinkRefusal),
    /// The file is on a network location, and no link on its way leads there: on a mapped network drive, or on a
    /// network mount inside a WSL distro (ruling 3 of issuecomment-7624903659 on #437). Nothing was read there.
    OnNetwork,
    /// The path is in a WSL distro that must be asked about it (where a Linux link on its way leads, or what its file
    /// is mounted on), and the quiet caller's check didn't let it be asked, or WSL's installed list is unknown.
    Unasked { distro: String },
    /// The path is on the share of a distro WSL doesn't list as installed. Nothing can place it, so nothing reads it:
    /// its file counts as missing.
    Unserved,
    /// The distro didn't answer within the wait `follow` was given. Its name is the installed list's spelling, which
    /// Marshell shows as the distro's name. Nothing past the question was read.
    Late { distro: String },
}

impl From<LinkRefusal> for Unfollowed {
    fn from(why: LinkRefusal) -> Self {
        Unfollowed::Refused(why)
    }
}

/// The most Linux links one path may pass through, one `readlink` each: 40, as Linux allows (`MAXSYMLINKS`; ruling 1
/// of issuecomment-7630560519 on #437). A chain any longer is refused as one Marshell can't follow.
const MAX_LINUX_LINKS: usize = 40;

/// The mount types of a distro's own disk: the only ones read as they are, under its share (the owner's ruling 2 of
/// 2026-12-11 on #437, an allow list). WSL 1's root is `lxfs`, or `wslfs` on later builds (ruling 4 of
/// issuecomment-7624903659). `overlay` isn't one: Marshell can't see what an overlay sits on (ruling 2 of
/// issuecomment-7626500036). A drive mount of a local drive letter is read as the Windows path behind it; anything else
/// is a network location, or an answer Marshell can't read.
const OWN_DISK: [&str; 6] = ["ext4", "btrfs", "xfs", "tmpfs", "lxfs", "wslfs"];

/// The most of a distro's mount table Marshell reads (ruling 4 of issuecomment-7626500036 on #437). Reason: a table is
/// a few kilobytes; one past a mebibyte is no answer Marshell can trust, and reading it would only hold memory.
const MOUNT_TABLE_CAP: usize = 1 << 20;

/// The mount types refused as a network location: CIFS/SMB, NFS, sshfs, rclone and davfs (ruling 2 of
/// issuecomment-7624903659 on #437). A drive mount whose source is a share is one too. Any other type is refused as one
/// Marshell can't follow.
const NETWORK_TYPES: [&str; 7] = ["cifs", "smb3", "nfs", "nfs4", "fuse.sshfs", "fuse.rclone", "davfs"];

/// Who asks `follow` to check a path, and so when it may read a distro's share or ask the distro.
#[derive(Clone, Copy)]
pub(crate) enum Caller<'a> {
    /// A Resume, Restart or "Open in system terminal" click, which starts the distro anyway: it asks, and while WSL's
    /// installed list is unknown it asks the distro directly (#437's follow-up round).
    Click,
    /// What starts nothing (background work, the shown command): it reads and asks only when this says so right before
    /// each, and nothing while the installed list is unknown, as for a stopped distro. The check is told when it must
    /// have answered (`running_by`).
    Quiet(&'a dyn Fn(&str, Instant) -> bool),
}

/// The path `path` leads to once each Linux link on its way is followed and each WSL path is placed by what its distro
/// has mounted there, or why it can't be. Blocking.
///
/// - A path on a mapped network drive refuses as `Network` before anything reads it.
/// - A network location reached with no link on the way is the file's own: `Unfollowed::OnNetwork`, not `Network`.
/// - The file guard walks the path (`links.walk`); its refusals stand.
/// - Place before reading (ruling 1 of issuecomment-7626500036 on #437): a path on a distro's share is placed by the
///   distro's mount table (`/proc/self/mountinfo`, asked once) before the guard's walk reads anything on it. Each
///   folder on the way is put on the mount it really sits on, by the mount tree, and every one of those mounts must
///   be allowed: the distro's own disk, or a drive mount of a local letter. On a drive the path goes on as the Windows
///   path behind it; a share, a mapped drive and a known network type refuse as `Network`; any other type as `Other`.
/// - The share is read, and its distro asked, only when `caller` lets it right before each (ruling 4: reading the
///   share starts a stopped distro): a click always, quiet work when its check says so. Unasked, nothing there is
///   read: `Unfollowed::Unasked`.
/// - A Linux link the guard stops at is followed one hop at a time (ruling 1 of issuecomment-7630560519): the distro
///   is asked for that one link's own target (`readlink_args`, no `-f`), a relative target is read against the link's
///   folder, and the path it leads to is placed again before anything there is read or the next link is asked about.
///   The installed list's own spelling goes to `wsl.exe -d`. Only while that list is unknown does the path's spelling
///   go, from a click, and only a name WSL could list (`listable_name`).
/// - A distro that fails or answers oddly, a path that comes round again (a loop), and a chain past `MAX_LINUX_LINKS`,
///   refuse as `Other`.
/// - Every question, the installed list included, shares one `deadline` (`CLICK_WAIT` from a click, `SHORT_WAIT` from
///   background work's start on the conversation): a distro that hasn't answered by then is `Unfollowed::Late`, and
///   once it has passed nothing more is asked.
/// - A share path whose distro isn't installed can't be placed, so it is never read: `Unfollowed::Unserved`, asked
///   before `caller`'s check, since listing the installed distros starts none. A list that failed or was too slow is
///   unknown, not empty: a click asks the distro directly, and quiet work asks nothing (`Unfollowed::Unasked`).
pub(crate) fn follow(path: &Path, links: &Links, deadline: Instant, caller: Caller<'_>) -> Result<PathBuf, Unfollowed> {
    let mut asker = Asker {
        links,
        caller,
        deadline,
        mounts: None,
    };
    let mut current = path.to_path_buf();
    let mut hops = 0;
    // Each Linux path a link was found on: the same one again is a loop, which only goes round.
    let mut seen: Vec<String> = Vec::new();
    // A network location reached with no link on the way is the file's own (ruling 3 of issuecomment-7624903659 on
    // #437); one reached past a Linux link is the link's. The guard's walk refuses only links.
    let on_network = |hops: usize, why: Unfollowed| match why {
        Unfollowed::Refused(LinkRefusal::Network) if hops == 0 => Unfollowed::OnNetwork,
        why => why,
    };
    loop {
        // Reading a mapped network drive at all connects to its host (ADR 0008).
        if drive_letter(&current).is_some_and(links.drive_is_remote) {
            return Err(on_network(hops, LinkRefusal::Network.into()));
        }
        // A path on a distro's share is placed by the distro's mount table before anything on it is read (ruling 1 of
        // issuecomment-7626500036 on #437): reading a folder on a network mount would connect to its host.
        let share = match current.to_str().and_then(crate::wsl::share_distro) {
            Some(named) => {
                // Listing the installed distros starts none, so it comes first: a distro WSL no longer lists is
                // `Unserved` whether or not it may be asked, and the shown command agrees with the click (the
                // reviewer's Minor 2 on `5247c9bf`, issuecomment-7630560519 on #437).
                let distro = asker.installed(named)?.ok_or(Unfollowed::Unserved)?;
                asker.may(&distro)?;
                let linux = crate::wsl::share_to_linux(&current).ok_or(LinkRefusal::Other)?;
                let placed = asker.place(&distro, &linux).map_err(|why| on_network(hops, why))?;
                // On a drive: the guard walks the Windows path behind it.
                if placed.to_str().and_then(crate::wsl::share_distro).is_none() {
                    current = placed;
                    continue;
                }
                // On the distro's own disk all the way: only now is the share read, right after the caller let it.
                asker.may(&distro)?;
                Some(distro)
            }
            None => None,
        };
        match (links.walk)(&current) {
            Some(LinkRefusal::LinuxLink {
                distro: named,
                path: link,
            }) => {
                // A Linux link is only ever found on a share, of the distro the path names.
                let distro = share
                    .filter(|distro| distro.eq_ignore_ascii_case(&named))
                    .ok_or(LinkRefusal::Other)?;
                hops += 1;
                let here = crate::wsl::share_to_linux(&current).ok_or(LinkRefusal::Other)?;
                if hops > MAX_LINUX_LINKS || seen.contains(&here) {
                    return Err(LinkRefusal::Other.into());
                }
                seen.push(here);
                let linux = asker.through(&current, &distro, &link)?;
                // Placed again, the next time round, before anything there is read.
                current = share_path(&distro, &linux).ok_or(LinkRefusal::Other)?;
            }
            Some(why) => return Err(why.into()),
            // On the distro's own disk the path stands as it was given, or as the last link led.
            None => return Ok(current),
        }
    }
}

/// The share path of the Linux path `linux` in `distro`. None for a relative path.
fn share_path(distro: &str, linux: &str) -> Option<PathBuf> {
    let names = linux_names(linux)?;
    Some(PathBuf::from(format!(r"\\wsl.localhost\{distro}\{}", names.join("\\"))))
}

/// The upper-case drive letter `path` starts with, if any.
fn drive_letter(path: &Path) -> Option<char> {
    let text = path.to_str()?;
    let bytes = text.as_bytes();
    (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
        .then(|| bytes[0].to_ascii_uppercase() as char)
}

/// What one `follow` asks of a distro, each question only right after `caller` let it.
struct Asker<'a> {
    links: &'a Links,
    caller: Caller<'a>,
    /// When every question has had its answer, or the distro is late.
    deadline: Instant,
    /// The distro's mount table, once asked: one `follow` asks for it once.
    mounts: Option<(String, Vec<Mount>)>,
}

impl Asker<'_> {
    /// Whether `distro`'s share may be read and the distro asked now: only before the deadline (the reviewer's
    /// Important on `22ccc67c`, #437), and for a quiet caller only when its check, told that same deadline, says so.
    fn may(&self, distro: &str) -> Result<(), Unfollowed> {
        self.in_time(distro)?;
        match self.caller {
            Caller::Click => Ok(()),
            Caller::Quiet(may_ask) if may_ask(distro, self.deadline) => Ok(()),
            Caller::Quiet(_) => Err(Self::unasked(distro)),
        }
    }

    fn unasked(distro: &str) -> Unfollowed {
        Unfollowed::Unasked {
            distro: distro.to_string(),
        }
    }

    /// `Late` once the deadline has passed: the next question to `distro` isn't asked.
    fn in_time(&self, distro: &str) -> Result<(), Unfollowed> {
        if Instant::now() < self.deadline {
            Ok(())
        } else {
            Err(Self::silent(distro, Silence::Late))
        }
    }

    /// Why `distro` gave no answer: `Late`, or an answer Marshell can't follow.
    fn silent(distro: &str, why: Silence) -> Unfollowed {
        match why {
            Silence::Late => Unfollowed::Late {
                distro: distro.to_string(),
            },
            Silence::Failed => LinkRefusal::Other.into(),
        }
    }

    /// The installed list's own spelling of `distro`, or None when it isn't installed. Listing starts no distro.
    ///
    /// While the list is unknown (WSL's list failed or was too slow; #437's follow-up round), a click gets `distro` as
    /// the path spells it, and whether it is installed is left to the distro itself; quiet work is `Unasked`, as for a
    /// stopped distro, whatever the running list says.
    fn installed(&self, distro: &str) -> Result<Option<String>, Unfollowed> {
        self.in_time(distro)?;
        match (self.links.ask.installed)(self.deadline) {
            Some(list) => Ok(list.into_iter().find(|name| name.eq_ignore_ascii_case(distro))),
            // The path came from a hook (ADR 0008), and its spelling would go to `wsl.exe -d`.
            None if !listable_name(distro) => Err(LinkRefusal::Other.into()),
            None => match self.caller {
                Caller::Click => Ok(Some(distro.to_string())),
                Caller::Quiet(_) => Err(Self::unasked(distro)),
            },
        }
    }

    /// The Linux path `current` names once the one link `link` on its way leads where `distro` says it does
    /// (`link_target`). Nothing past that link is asked about here: the caller places the path again first.
    fn through(&self, current: &Path, distro: &str, link: &str) -> Result<String, Unfollowed> {
        let linux = crate::wsl::share_to_linux(current).ok_or(LinkRefusal::Other)?;
        let rest = linux
            .strip_prefix(link)
            .filter(|rest| rest.is_empty() || rest.starts_with('/'))
            .ok_or(LinkRefusal::Other)?;
        self.may(distro)?;
        self.in_time(distro)?;
        let answer = (self.links.ask.readlink)(distro, link, self.deadline).map_err(|why| Self::silent(distro, why))?;
        let target = link_target(link, &answer).ok_or(LinkRefusal::Other)?;
        let followed = format!("{}{rest}", target.trim_end_matches('/'));
        Ok(if followed.is_empty() { "/".into() } else { followed })
    }

    /// Where Windows reads `linux` in `distro` from, by the mounts its folders sit on (`mounts_on_the_way`). Every one
    /// of them must be allowed: the distro's own disk, or a drive mount of a local letter. A network one anywhere on the
    /// way refuses as `Network`; failing that, any other refuses as `Other`. The last mount says where the path is read:
    /// under the distro's share, or as the Windows path behind a drive.
    fn place(&mut self, distro: &str, linux: &str) -> Result<PathBuf, Unfollowed> {
        let links = self.links;
        let names = linux_names(linux).ok_or(LinkRefusal::Other)?;
        if names.iter().any(|name| !plain_name(name)) {
            return Err(LinkRefusal::Other.into());
        }
        let table = self.table(distro)?;
        let way = mounts_on_the_way(table, &names).ok_or(LinkRefusal::Other)?;
        let mut kinds: Vec<(usize, MountKind)> = way.iter().map(|(depth, mount)| (*depth, mount_kind(mount))).collect();
        let network = |kind: &MountKind| match kind {
            MountKind::Network => true,
            MountKind::Drive { letter, .. } => (links.drive_is_remote)(*letter),
            MountKind::OwnDisk | MountKind::Odd => false,
        };
        if kinds.iter().any(|(_, kind)| network(kind)) {
            return Err(LinkRefusal::Network.into());
        }
        if kinds.iter().any(|(_, kind)| *kind == MountKind::Odd) {
            return Err(LinkRefusal::Other.into());
        }
        let (depth, last) = kinds.pop().ok_or(LinkRefusal::Other)?;
        match last {
            MountKind::OwnDisk => share_path(distro, linux).ok_or(LinkRefusal::Other.into()),
            MountKind::Drive { letter, base } => {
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
            self.in_time(distro)?;
            let answer = (self.links.ask.mounts)(distro, self.deadline).map_err(|why| Self::silent(distro, why))?;
            let table = Some(answer)
                .filter(|answer| answer.len() <= MOUNT_TABLE_CAP)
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

/// A name WSL could list as a distro's: ASCII letters, digits, `.`, `_` and `-`, WSL's own rule for a name it installs
/// or imports (`^[a-zA-Z0-9._-]{1,256}$`, `LxssUserSessionImpl::s_ValidateDistroName` in microsoft/WSL's
/// `src/windows/service/exe/LxssUserSession.cpp`, commit f39f5134), and not starting with `-`, so it never reads as an
/// option of `wsl.exe`. Reason: while the installed list is unknown the path's own spelling is passed to `wsl.exe -d`,
/// and the path came from a hook.
fn listable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A name that reads as itself in a Windows path: not `.` or `..`, no `\`, `:` or control character, and not ending in
/// `.` or a space, which Windows drops (as `link_target` refuses them in a link's target).
fn plain_name(name: &str) -> bool {
    name != "."
        && name != ".."
        && !name.ends_with(['.', ' '])
        && !name.chars().any(|c| c == '\\' || c == ':' || c.is_control())
}

/// What a mount is, for what `follow` does with a path on it.
#[derive(Debug, PartialEq, Eq)]
enum MountKind {
    /// The distro's own disk.
    OwnDisk,
    /// A drive mount (drvfs) of a drive letter, or of a folder on one: the letter and the folder's names.
    Drive { letter: char, base: Vec<String> },
    /// A network location: a share as the source, or a known network type (`NETWORK_TYPES`).
    Network,
    /// An answer Marshell can't read: a drive mount with no drive letter, or two that disagree, or a type it doesn't
    /// know.
    Odd,
}

/// Whether `text` names a share: `\\host\share`, `//host/share`, or drvfs's `UNC\host\share`.
fn names_a_share(text: &str) -> bool {
    text.starts_with(r"\\")
        || text.starts_with("//")
        || text.get(..4).is_some_and(|head| head.eq_ignore_ascii_case(r"UNC\"))
}

fn mount_kind(mount: &Mount) -> MountKind {
    let source = mount.source.as_str();
    // drvfs over 9P writes its options as one `aname=drvfs;path=C:\;...` option among the comma-separated ones.
    let options: Vec<&str> = mount.options.split([',', ';']).collect();
    let path_option = options.iter().find_map(|option| option.strip_prefix("path="));
    if names_a_share(source) || path_option.is_some_and(names_a_share) {
        return MountKind::Network;
    }
    let fstype = mount.fstype.as_str();
    if OWN_DISK.contains(&fstype) {
        return MountKind::OwnDisk;
    }
    // WSL mounts a drive as drvfs (WSL 1), 9P or virtiofs; a virtiofs one's source is the share's tag, which names no
    // drive, so it is read only when its source or `path=` does.
    let drive_mount = fstype == "drvfs" || fstype == "virtiofs" || (fstype == "9p" && options.contains(&"aname=drvfs"));
    if !drive_mount {
        // Only a known network type is a network location; any type Marshell doesn't know is one it can't follow
        // (ruling 2 of issuecomment-7624903659 on #437).
        return if NETWORK_TYPES.contains(&fstype) {
            MountKind::Network
        } else {
            MountKind::Odd
        };
    }
    let from_source = drive_base(source);
    // WSL 2 names the drive in `path=`, and its source is that drive or, over virtio 9P, a tag (`drvfs`, `drvfsa`);
    // WSL 1's has no `path=`. A source drive that disagrees with `path=` is an answer Marshell can't read.
    let drive = match path_option {
        Some(path) => drive_base(path).filter(|drive| from_source.as_ref().is_none_or(|from| from == drive)),
        None => from_source,
    };
    // A bound folder of the drive (`mount --bind /mnt/c/Users ~/win`) shows that folder as its root.
    let root = linux_names(&mount.root).filter(|names| names.iter().all(|name| plain_name(name)));
    match (drive, root) {
        (Some((letter, mut base)), Some(root)) => {
            base.extend(root.into_iter().map(String::from));
            MountKind::Drive { letter, base }
        }
        _ => MountKind::Odd,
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

/// One line of a distro's `/proc/self/mountinfo`: the folder of its filesystem it shows (`root`, `/` but for a bound
/// folder), where, its type, its source and the filesystem's own options.
#[derive(Debug)]
struct Mount {
    /// The mount's id, and the id of the mount it was made on.
    id: u64,
    parent: u64,
    root: String,
    target: String,
    fstype: String,
    source: String,
    options: String,
}

/// The mounts `answer` lists, one per line of `/proc/self/mountinfo`. None when any line is odd: a mount Marshell
/// didn't read could be a network one below the path.
fn mount_table(answer: &str) -> Option<Vec<Mount>> {
    answer.lines().map(mount_line).collect()
}

/// One line of `/proc/self/mountinfo` (proc(5)): `id parent major:minor root target options [optional fields] -
/// fstype source super-options`. Read strictly: the ids are numbers, the target is absolute, each escape in the root,
/// target, type and source is the kernel's three octal digits (`\040` a space, `\134` a `\`), and the type and the
/// options aren't empty. The super options come last and are the filesystem's own text, which 9P prints unescaped
/// (`path=C:\`), so they are kept as they are, spaces included. No control character anywhere.
fn mount_line(line: &str) -> Option<Mount> {
    // U+FFFD: bytes that weren't UTF-8, which the answer's decoding replaced, so the name isn't the mount's own.
    if line.chars().any(|c| c.is_control() || c == char::REPLACEMENT_CHARACTER) {
        return None;
    }
    let number = |field: &str| !field.is_empty() && field.bytes().all(|b| b.is_ascii_digit());
    let mut fields = line.split(' ');
    let (id, parent, device) = (fields.next()?, fields.next()?, fields.next()?);
    let (major, minor) = device.split_once(':')?;
    if !(number(id) && number(parent) && number(major) && number(minor)) {
        return None;
    }
    let (id, parent) = (id.parse().ok()?, parent.parse().ok()?);
    let root = unescape(fields.next()?).filter(|root| !root.is_empty())?;
    let target = unescape(fields.next()?).filter(|target| target.starts_with('/'))?;
    if fields.next()?.is_empty() {
        return None;
    }
    // The optional fields (`shared:1`, `master:2`, `unbindable`), up to the `-` that ends them.
    loop {
        match fields.next()? {
            "-" => break,
            "" => return None,
            _ => {}
        }
    }
    let fstype = unescape(fields.next()?).filter(|fstype| !fstype.is_empty())?;
    // A source can be empty (`mount -t tmpfs '' /x`), which the kernel prints as nothing between two spaces.
    let source = unescape(fields.next()?)?;
    let options = fields.collect::<Vec<_>>().join(" ");
    if options.is_empty() {
        return None;
    }
    Some(Mount {
        id,
        parent,
        root,
        target,
        fstype,
        source,
        options,
    })
}

/// `field` with each of the kernel's octal escapes (`\040`) read back. None for a `\` that starts no such escape, or
/// bytes that aren't UTF-8.
fn unescape(field: &str) -> Option<String> {
    let bytes = field.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'\\' {
            out.push(bytes[at]);
            at += 1;
            continue;
        }
        let digits = bytes.get(at + 1..at + 4)?;
        if !digits.iter().all(|d| (b'0'..=b'7').contains(d)) {
            return None;
        }
        let value = digits.iter().fold(0u32, |value, d| value * 8 + u32::from(d - b'0'));
        out.push(u8::try_from(value).ok()?);
        at += 4;
    }
    String::from_utf8(out).ok()
}

/// The names of an absolute Linux path, empty ones dropped. None for a relative path.
fn linux_names(path: &str) -> Option<Vec<&str>> {
    path.starts_with('/')
        .then(|| path.split('/').filter(|name| !name.is_empty()).collect())
}

/// The mounts the folders of the Linux path `names` really sit on, from `/` down, each with how many of the names its
/// target takes; the last is the one the path itself is on. Read from the mount tree (ruling 1 of
/// issuecomment-7626500036 on #437), not from the targets alone: a mount over a folder is one made on the mount that
/// folder sits on (its parent id), so a later mount over an ancestor hides a deeper one made before it, and of mounts
/// stacked at one target the one made on top of the others is read. None when the table isn't one tree Marshell can
/// read: two mounts share an id, `/` has no one root, or two mounts at one place are made on one parent. The path need
/// not exist (a conversation not written yet): only the table is read.
fn mounts_on_the_way<'a>(table: &'a [Mount], names: &[&str]) -> Option<Vec<(usize, &'a Mount)>> {
    let mut ids: Vec<u64> = table.iter().map(|mount| mount.id).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() != table.len() {
        return None;
    }
    // The root is the bottom of the stack at `/`: a mount there made on no other mount there.
    let at_root = |mount: &Mount| is_at(mount, &[]);
    let bottoms: Vec<&Mount> = table
        .iter()
        .filter(|mount| at_root(mount) && !table.iter().any(|under| under.id == mount.parent && at_root(under)))
        .collect();
    let [bottom] = bottoms[..] else {
        return None;
    };
    let mut on = top_of(table, bottom, &[])?;
    let mut way = vec![(0, on)];
    for depth in 1..=names.len() {
        let folder = &names[..depth];
        // A folder no mount was made over sits on the mount its parent folder does.
        if let Some(over) = made_on(table, on, folder)? {
            on = top_of(table, over, folder)?;
            way.push((depth, on));
        }
    }
    Some(way)
}

/// The mount `table` has made on `on` at `folder`: none or one. None when there are two, since which is on top can't
/// be told.
fn made_on<'a>(table: &'a [Mount], on: &Mount, folder: &[&str]) -> Option<Option<&'a Mount>> {
    let mut over = table
        .iter()
        .filter(|mount| mount.parent == on.id && mount.id != on.id && is_at(mount, folder));
    let first = over.next();
    over.next().is_none().then_some(first)
}

/// The top of the stack of mounts at `folder` that starts at `mount`: what a path there reads. None when the stack
/// can't be read as one (`made_on`), or is longer than the table, which only a loop would make.
fn top_of<'a>(table: &'a [Mount], mut mount: &'a Mount, folder: &[&str]) -> Option<&'a Mount> {
    for _ in 0..=table.len() {
        match made_on(table, mount, folder)? {
            Some(over) => mount = over,
            None => return Some(mount),
        }
    }
    None
}

/// Whether `mount`'s target is the folder whose names are `folder` (`/` for none).
fn is_at(mount: &Mount, folder: &[&str]) -> bool {
    linux_names(&mount.target).is_some_and(|target| target == folder)
}

/// The absolute Linux path the link `link` leads to, when `readlink` printed `answer`: its one target, a trailing line
/// end aside, read against the link's folder when it is relative (ruling 1 of issuecomment-7630560519 on #437).
/// - A `.` is dropped, and a `..` before any name of the target's own goes up from the folder it starts in, but never
///   above `/`. Reason it is exact: that folder is the link's own, or `/`, and the guard's walk found no link above
///   the link.
/// - A `..` after a name of the target's own is refused. Reason: that name could be a link itself, and Linux would go
///   up from where it leads, which only asking the distro about it would tell.
/// - None, too, for an empty answer or more than one line, a control character or a `\`, and a name Windows would read
///   as another: one ending in `.` or a space (Windows drops them), or holding a `:` (a stream suffix).
fn link_target(link: &str, answer: &str) -> Option<String> {
    let target = answer.strip_suffix('\n').unwrap_or(answer);
    let target = target.strip_suffix('\r').unwrap_or(target);
    if target.is_empty() || target.chars().any(|c| c.is_control() || c == '\\') {
        return None;
    }
    let mut names: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        let mut folder = linux_names(link)?;
        folder.pop()?;
        folder
    };
    let mut own = false;
    for name in target.split('/') {
        match name {
            "" | "." => {}
            ".." if own => return None,
            ".." => {
                names.pop();
            }
            name if name.ends_with(['.', ' ']) || name.contains(':') => return None,
            name => {
                names.push(name);
                own = true;
            }
        }
    }
    Some(format!("/{}", names.join("/")))
}

/// A fake WSL distro for the crate's tests of what follows a transcript path: `NoSuchDistro6k`, a name no real distro
/// has, in which a `/home/<user>/.claude` is a Linux link (a dotfiles `~/.claude`) to the local folder `link_to`
/// names, seen through `/mnt/<drive>`, or to a folder on a CIFS mount (`link_to_share`), or a plain folder, which
/// `home_on_share` can put on a CIFS mount. The fake guard stops at such a link, passes every other path on the share,
/// and passes each path off it to the real walk. Walking a path on a CIFS mount panics, since the real walk would have
/// connected to its host: a share read before its path was placed fails the test. Its mount table is `/proc/self/mountinfo` as WSL 2 writes it. Each
/// test takes its own user, so tests that run at once don't share one.
#[cfg(test)]
pub(crate) mod fake {
    use super::{Answer, DistroAsk, Links, Silence};
    use crate::server::files::LinkRefusal;
    use std::collections::BTreeMap;
    use std::path::Path;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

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

    /// Puts `user`'s whole home, its `~/.claude` included, on a CIFS mount of `//nas/<user>`, with no link on the way.
    pub(crate) fn home_on_share(user: &str) {
        SHARES
            .lock()
            .unwrap()
            .insert(format!("/home/{user}"), format!("//nas/{user}"));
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
            // The walk reads each folder on the way, so a path on a CIFS mount would have connected to its host.
            let on_share = SHARES
                .lock()
                .unwrap()
                .keys()
                .any(|mount| linux == *mount || linux.starts_with(&format!("{mount}/")));
            assert!(!on_share, "a network share was read: {linux}");
            let user = linux.strip_prefix("/home/")?.split('/').next()?;
            let link = link_of(user);
            // Only a `~/.claude` made a link (`link_to`, `link_to_share`) is one.
            let linked = TARGETS.lock().unwrap().contains_key(&link);
            return (linked && linux.starts_with(&format!("{link}/"))).then(|| LinkRefusal::LinuxLink {
                distro: DISTRO.into(),
                path: link,
            });
        }
        crate::server::files::link_refusal(path)
    }

    fn readlink(_: &str, link: &str, _: Instant) -> Answer {
        *ASKED.lock().unwrap().entry(link.to_string()).or_default() += 1;
        TARGETS
            .lock()
            .unwrap()
            .get(link)
            .map(|target| format!("{target}\n"))
            .ok_or(Silence::Failed)
    }

    /// The fake distro's mount table: its own disk at `/`, each Windows drive at `/mnt/<drive>` as WSL 2 mounts it,
    /// and the CIFS mounts `link_to_share` added.
    fn mounts(_: &str, _: Instant) -> Answer {
        let mut lines =
            vec!["61 66 8:32 / / rw,relatime shared:1 - ext4 /dev/sdc rw,discard,errors=remount-ro".to_string()];
        for (at, drive) in ('a'..='z').enumerate() {
            let upper = drive.to_ascii_uppercase();
            lines.push(format!(
                r"{id} 61 0:{id} / /mnt/{drive} rw,noatime shared:{id} - 9p {upper}:\134 rw,dirsync,aname=drvfs;path={upper}:\;uid=1000;gid=1000;symlinkroot=/mnt/,mmap,access=client,msize=65536,trans=fd,rfd=5,wfd=5",
                id = 70 + at
            ));
        }
        for (at, (target, share)) in SHARES.lock().unwrap().iter().enumerate() {
            lines.push(format!(
                "{id} 61 0:{id} / {target} rw,relatime shared:{id} - cifs {share} rw,vers=3.1.1,cache=strict",
                id = 200 + at
            ));
        }
        Ok(lines.iter().map(|line| format!("{line}\n")).collect())
    }

    /// How long the slow fake distro takes to answer (`slow`): past background work's wait, within a click's.
    const SLOW_START: Duration = Duration::from_secs(20);

    /// Whether an asker with `deadline` waits at least `SLOW_START` from now.
    fn waits_for_a_slow_start(deadline: Instant) -> bool {
        deadline.saturating_duration_since(Instant::now()) >= SLOW_START
    }

    /// The fake distro while it is still starting: it answers each question only when the asker waits at least
    /// `SLOW_START` more, and is `Late` to any nearer deadline.
    pub(crate) fn slow() -> Links {
        Links {
            ask: DistroAsk {
                readlink: |distro, link, deadline| {
                    if !waits_for_a_slow_start(deadline) {
                        return Err(Silence::Late);
                    }
                    readlink(distro, link, deadline)
                },
                mounts: |distro, deadline| {
                    if !waits_for_a_slow_start(deadline) {
                        return Err(Silence::Late);
                    }
                    mounts(distro, deadline)
                },
                ..links().ask
            },
            ..links()
        }
    }

    /// The fake distro when it never answers: each question is `Late`, however long the asker waits.
    pub(crate) fn silent() -> Links {
        Links {
            ask: DistroAsk {
                readlink: |_, _, _| Err(Silence::Late),
                mounts: |_, _| Err(Silence::Late),
                ..links().ask
            },
            ..links()
        }
    }

    /// The fake distro, which answers.
    pub(crate) fn links() -> Links {
        Links {
            walk,
            drive_is_remote: |_| false,
            ask: DistroAsk {
                installed: |_| Some(vec![DISTRO.into()]),
                readlink,
                mounts,
            },
        }
    }

    /// The fake distro while it is stopped: reading its share or asking it anything panics, since either would start
    /// it. WSL still lists it as installed, which starts nothing. A path off the share goes to the real walk.
    pub(crate) fn stopped() -> Links {
        let never = never_asked();
        Links {
            walk: |path| {
                if path.to_str().and_then(crate::wsl::share_distro).is_some() {
                    panic!("a stopped distro's share was read: {}", path.display());
                }
                crate::server::files::link_refusal(path)
            },
            ask: DistroAsk {
                installed: |_| Some(vec![DISTRO.into()]),
                ..never.ask
            },
            ..never
        }
    }

    /// The fake distro, for a test that it is never asked: asking it panics.
    pub(crate) fn never_asked() -> Links {
        Links {
            ask: DistroAsk {
                installed: |_| panic!("the distro was asked"),
                readlink: |_, _, _| panic!("the distro was asked"),
                mounts: |_, _| panic!("the distro was asked"),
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

    /// `super::follow` for work that asks a distro only when `may_ask` says so, its questions waiting `CLICK_WAIT` in
    /// all. A test of the wait calls `super::follow`; a click's own answers are `click`'s.
    fn follow(path: &Path, links: &Links, may_ask: &dyn Fn(&str) -> bool) -> Result<PathBuf, Unfollowed> {
        super::follow(
            path,
            links,
            Instant::now() + CLICK_WAIT,
            Caller::Quiet(&|distro, _| may_ask(distro)),
        )
    }

    /// `super::follow` as a click asks.
    fn click(path: &Path, links: &Links) -> Result<PathBuf, Unfollowed> {
        super::follow(path, links, Instant::now() + CLICK_WAIT, Caller::Click)
    }

    fn installed() -> Option<Vec<String>> {
        Some(vec!["Ubuntu".into()])
    }

    /// A dotfiles distro: `/home/me/.claude` is a link to `/home/me/dotfiles/claude`, `/home/me/z` to the mapped drive
    /// `/mnt/z/x`, `/home/me/c` to `/mnt/c/Users/me`, `/home/me/nas` to a CIFS mount, `/home/me/odd` answers two lines.
    fn readlink(distro: &str, path: &str, _: Instant) -> Answer {
        ask(format!("readlink {distro} {path}"));
        let target = match path {
            "/home/me/.claude" => "/home/me/dotfiles/claude",
            "/home/me/z" => "/mnt/z/x",
            "/home/me/c" => "/mnt/c/Users/me",
            "/home/me/nas" => "/srv/nas",
            "/home/me/odd" => "/home/me/a\n/home/me/b",
            "/home/me/dot" => "/home/me/x.",
            "/home/me/loop" => "/home/me/loop2",
            "/home/me/loop2" => "/home/me/loop",
            _ => return Err(Silence::Failed),
        };
        Ok(format!("{target}\n"))
    }

    /// A line of a fake `/proc/self/mountinfo` with no ids, its target and source escaped as the kernel escapes them.
    /// `table` numbers it.
    fn row(target: &str, fstype: &str, source: &str, options: &str) -> String {
        let escape = |text: &str| text.replace('\\', r"\134").replace(' ', r"\040");
        format!(
            "0:1 / {} rw,relatime - {fstype} {} {options}",
            escape(target),
            escape(source)
        )
    }

    /// The table of `rows`, each given an id by its place: the first is the root, mounted from outside the table, and
    /// every other one is mounted on it.
    fn table(rows: Vec<String>) -> Answer {
        Ok(rows
            .iter()
            .enumerate()
            .map(|(at, row)| format!("{} {} {row}\n", at + 1, if at == 0 { 0 } else { 1 }))
            .collect())
    }

    /// The distro's own disk at `/`, and the drives `C:` and `Z:` where WSL 2 mounts them.
    fn disk_and_drives() -> Vec<String> {
        vec![
            row("/", "ext4", "/dev/sdc", "rw,relatime"),
            row("/mnt/c", "9p", r"C:\", r"rw,noatime,aname=drvfs;path=C:\;uid=1000"),
            row("/mnt/z", "9p", r"Z:\", r"rw,noatime,aname=drvfs;path=Z:\;uid=1000"),
        ]
    }

    /// The usual table, with a CIFS mount at `/srv/nas`.
    fn mounts(distro: &str, _: Instant) -> Answer {
        ask(format!("mountinfo {distro}"));
        let mut rows = disk_and_drives();
        rows.push(row("/srv/nas", "cifs", "//nas/share", "rw"));
        table(rows)
    }

    fn fake_ask() -> DistroAsk {
        DistroAsk {
            installed: |_| installed(),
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
        // Each read of the share is logged, so a test sees whether it came before the path was placed.
        ask(format!("walk {linux}"));
        [
            "/home/me/.claude",
            "/home/me/z",
            "/home/me/c",
            "/home/me/nas",
            "/home/me/odd",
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

    /// A file on a network location reached through no link (ruling 3 of issuecomment-7624903659 on #437).
    fn on_network() -> Result<PathBuf, Unfollowed> {
        Err(Unfollowed::OnNetwork)
    }

    #[test]
    fn a_dotfiles_link_inside_the_distro_is_followed_under_its_share() {
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, Ok(share("/home/me/dotfiles/claude/projects/p/abc-1.jsonl")));
        // The installed list's spelling goes to `-d`, never the path's. Each path is placed before it is walked, the
        // link's target too, and the mount table is asked for once.
        assert_eq!(
            asked(),
            [
                "mountinfo Ubuntu",
                "walk /home/me/.claude/projects/p/abc-1.jsonl",
                "readlink Ubuntu /home/me/.claude",
                "walk /home/me/dotfiles/claude/projects/p/abc-1.jsonl",
            ]
        );
    }

    /// Place before reading (ruling 1 of issuecomment-7626500036 on #437, the review's finding 1 on `c193962d`): a
    /// share path is placed by the distro's mount table before the guard's walk reads anything on it, so a file on a
    /// network mount with no link on its way is refused with nothing on the share read.
    #[test]
    fn a_share_path_is_placed_before_anything_on_it_is_read() {
        assert_eq!(
            follow(&share("/srv/nas/claude/abc-1.jsonl"), &links(), &always),
            on_network()
        );
        assert_eq!(asked(), ["mountinfo Ubuntu"]);
        ASKED.with_borrow_mut(Vec::clear);
        let own = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&own, &links(), &always), Ok(own));
        assert_eq!(asked(), ["mountinfo Ubuntu", "walk /home/me/work/abc-1.jsonl"]);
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

    /// A share path of a distro WSL doesn't list can't be placed, so nothing on it is read, and nothing is asked.
    #[test]
    fn a_distro_that_isnt_installed_is_never_read() {
        let mut none = links();
        none.ask.installed = |_| Some(Vec::new());
        let got = follow(&share("/home/me/.claude/abc-1.jsonl"), &none, &always);
        assert_eq!(got, Err(Unfollowed::Unserved));
        assert!(asked().is_empty(), "{:?}", asked());
    }

    /// #437's follow-up round (the reviewer's Minor on `follow.rs:231`): an installed list that failed or was too slow
    /// is unknown, never "not installed". A click goes on to ask the distro directly, by the path's own spelling; work
    /// that starts nothing asks nothing, as for a stopped distro, even where its own check would let it.
    #[test]
    fn a_click_asks_a_distro_directly_when_the_installed_list_is_unknown() {
        let mut unknown = links();
        unknown.ask.installed = |_| None;
        let path = share("/home/me/.claude/abc-1.jsonl");
        assert_eq!(
            click(&path, &unknown),
            Ok(share("/home/me/dotfiles/claude/abc-1.jsonl"))
        );
        assert_eq!(
            asked(),
            [
                "mountinfo Ubuntu",
                "walk /home/me/.claude/abc-1.jsonl",
                "readlink Ubuntu /home/me/.claude",
                "walk /home/me/dotfiles/claude/abc-1.jsonl",
            ]
        );
        ASKED.with_borrow_mut(Vec::clear);
        for quiet in [&always as &dyn Fn(&str) -> bool, &|_: &str| false] {
            assert_eq!(
                follow(&path, &unknown, quiet),
                Err(Unfollowed::Unasked {
                    distro: "Ubuntu".into()
                })
            );
        }
        assert!(asked().is_empty(), "{:?}", asked());
    }

    /// With the installed list unknown, the path's own spelling would go to `wsl.exe -d`, and the path came from a hook
    /// (ADR 0008): a name no WSL distro has (only ASCII letters, digits, `.`, `_` and `-`, never first) refuses as one
    /// Marshell can't follow, and nothing is asked.
    #[test]
    fn a_distro_name_wsl_could_not_have_listed_is_never_asked() {
        let mut unknown = links();
        unknown.ask.installed = |_| None;
        for name in [
            "-x",
            "--exec",
            "Ub untu",
            "Ub\u{7}",
            "Ubuntu:1",
            "\u{212A}ali",
            "Ub\"untu",
        ] {
            let path = PathBuf::from(format!(r"\\wsl.localhost\{name}\home\me\proj\abc-1.jsonl"));
            assert_eq!(click(&path, &unknown), refused(LinkRefusal::Other), "{name:?}");
        }
        assert!(asked().is_empty(), "{:?}", asked());
        // The names WSL gives are asked, and the path is placed on the distro's own disk.
        for name in ["Ubuntu-24.04", "kali-linux", "my_distro.2"] {
            let path = PathBuf::from(format!(r"\\wsl.localhost\{name}\home\me\proj\abc-1.jsonl"));
            assert_eq!(click(&path, &unknown), Ok(path.clone()), "{name:?}");
        }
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
            // Two lines, and a name Windows would read as another. A relative target is no longer odd: it resolves
            // against the link's folder (`a_relative_target_resolves_against_the_links_folder`).
            "/home/me/odd/abc-1.jsonl",
            "/home/me/dot/abc-1.jsonl",
        ] {
            assert_eq!(
                follow(&share(linux), &links(), &always),
                refused(LinkRefusal::Other),
                "{linux}"
            );
        }
        let mut no_mounts = links();
        no_mounts.ask.mounts = |_, _| Err(Silence::Failed);
        assert_eq!(
            follow(&share("/home/me/.claude/abc-1.jsonl"), &no_mounts, &always),
            refused(LinkRefusal::Other)
        );
        // One odd line beside a good one refuses the whole table: a mount Marshell didn't read could be a network one.
        fn beside_the_disk(odd: &str) -> Answer {
            mountinfo(&["1 0 0:1 / / rw - ext4 /dev/sdc rw", odd])
        }
        let mut odd_tables = links();
        for answer in [
            // Not mountinfo at all.
            |_: &str, _: Instant| Ok("ext4\n".to_string()),
            // No `-` after the optional fields.
            |_: &str, _: Instant| beside_the_disk("2 1 0:2 / /srv rw shared:2 cifs //nas/s rw"),
            // Nothing after the source.
            |_: &str, _: Instant| beside_the_disk("2 1 0:2 / /srv rw - cifs //nas/s"),
            // A `\` that starts no octal escape, in the source and in the target.
            |_: &str, _: Instant| beside_the_disk(r"2 1 0:2 / /srv rw - 9p C:\ rw,aname=drvfs;path=C:\"),
            |_: &str, _: Instant| beside_the_disk(r"2 1 0:2 / /srv\x rw - ext4 /dev/sdd rw"),
            // An id that isn't a number, a device with no `:`, a relative target, an empty type.
            |_: &str, _: Instant| beside_the_disk("x 1 0:2 / /srv rw - ext4 /dev/sdd rw"),
            |_: &str, _: Instant| beside_the_disk("2 1 02 / /srv rw - ext4 /dev/sdd rw"),
            |_: &str, _: Instant| beside_the_disk("2 1 0:2 / srv rw - ext4 /dev/sdd rw"),
            |_: &str, _: Instant| beside_the_disk("2 1 0:2 / /srv rw -  /dev/sdd rw"),
            // Two spaces among the optional fields, and a control character.
            |_: &str, _: Instant| beside_the_disk("2 1 0:2 / /srv rw  - ext4 /dev/sdd rw"),
            |_: &str, _: Instant| beside_the_disk("2 1 0:2 / /srv rw - ext4 /dev/sdd rw\u{7}"),
        ] {
            odd_tables.ask.mounts = answer;
            assert_eq!(
                follow(&share("/home/me/.claude/abc-1.jsonl"), &odd_tables, &always),
                refused(LinkRefusal::Other)
            );
        }
        // The same table without the odd line is read.
        odd_tables.ask.mounts = |_, _| table(vec![row("/", "ext4", "/dev/sdc", "rw")]);
        assert_eq!(
            follow(&share("/home/me/.claude/abc-1.jsonl"), &odd_tables, &always),
            Ok(share("/home/me/dotfiles/claude/abc-1.jsonl"))
        );
    }

    /// Ruling 2 of issuecomment-7630560519 on #437: a distro that hasn't answered within the wait is `Late`, named by
    /// the installed list's spelling, and nothing past the late question is read or asked. Only a run that ran out of
    /// time is late; any other failure is an answer Marshell can't follow.
    #[test]
    fn a_distro_that_doesnt_answer_in_time_is_late() {
        let late = || {
            Err(Unfollowed::Late {
                distro: "Ubuntu".into(),
            })
        };
        let lowercase = PathBuf::from(r"\\wsl.localhost\ubuntu\home\me\.claude\abc-1.jsonl");
        let mut slow_table = links();
        slow_table.ask.mounts = |_, _| Err(Silence::Late);
        assert_eq!(follow(&lowercase, &slow_table, &always), late());
        assert!(asked().is_empty(), "{:?}", asked());
        let mut slow_link = links();
        slow_link.ask.readlink = |distro, link, _| {
            ask(format!("readlink {distro} {link}"));
            Err(Silence::Late)
        };
        assert_eq!(follow(&lowercase, &slow_link, &always), late());
        assert_eq!(
            asked(),
            [
                "mountinfo Ubuntu",
                "walk /home/me/.claude/abc-1.jsonl",
                "readlink Ubuntu /home/me/.claude",
            ]
        );
        assert_eq!(heard(crate::agents::Bounded::Deadline), Err(Silence::Late));
        for failed in [
            crate::agents::Bounded::NotStarted,
            crate::agents::Bounded::TooMuch,
            crate::agents::Bounded::Done(1, b"/x\n".to_vec(), Vec::new()),
        ] {
            assert_eq!(heard(failed), Err(Silence::Failed));
        }
        assert_eq!(
            heard(crate::agents::Bounded::Done(0, b"/x\n".to_vec(), Vec::new())),
            Ok("/x\n".to_string())
        );
    }

    /// Every question is given the one deadline `follow` was (the lead's follow-up round on #437): the installed list,
    /// the mount table and each `readlink` hop of a chain, whether a click's or background work's.
    #[test]
    fn every_question_is_given_the_one_deadline() {
        thread_local! {
            static DEADLINES: RefCell<Vec<(&'static str, Instant)>> = const { RefCell::new(Vec::new()) };
        }
        fn given(question: &'static str, deadline: Instant) {
            DEADLINES.with_borrow_mut(|given| given.push((question, deadline)));
        }
        let mut timed = chain_links(3);
        timed.ask.installed = |deadline| {
            given("installed", deadline);
            installed()
        };
        timed.ask.mounts = |distro, deadline| {
            given("mounts", deadline);
            mounts(distro, deadline)
        };
        timed.ask.readlink = |distro, link, deadline| {
            given("readlink", deadline);
            (chain_links(3).ask.readlink)(distro, link, deadline)
        };
        let path = share("/home/me/h0/abc-1.jsonl");
        for wait in [CLICK_WAIT, SHORT_WAIT] {
            DEADLINES.with_borrow_mut(Vec::clear);
            let deadline = Instant::now() + wait;
            assert_eq!(
                super::follow(&path, &timed, deadline, Caller::Click),
                Ok(share("/home/me/end/abc-1.jsonl"))
            );
            // The installed list is looked at again as each hop's path is placed; the table is asked for once.
            assert_eq!(
                DEADLINES.with_borrow(Clone::clone),
                [
                    ("installed", deadline),
                    ("mounts", deadline),
                    ("readlink", deadline),
                    ("installed", deadline),
                    ("readlink", deadline),
                    ("installed", deadline),
                    ("readlink", deadline),
                    ("installed", deadline),
                ]
            );
        }
        assert!(SHORT_WAIT < CLICK_WAIT);
        assert_eq!(CLICK_WAIT, Duration::from_secs(30));
    }

    /// One budget per `follow`, not per question (the lead's follow-up round on #437): the installed list, the mount
    /// table and each `readlink` hop share it, and once it is spent the next question isn't asked: the distro is `Late`.
    #[test]
    fn every_question_shares_one_budget() {
        // Each slow fake answers just after the deadline it was given, so the budget is spent however loaded the PC.
        fn past(deadline: Instant) {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(10));
        }
        let budget = Duration::from_secs(1);
        let late = |distro: &str| Err(Unfollowed::Late { distro: distro.into() });
        let path = share("/home/me/.claude/abc-1.jsonl");
        // An installed list that took the whole budget leaves none for the mount table.
        let mut slow_list = links();
        slow_list.ask.installed = |deadline| {
            past(deadline);
            installed()
        };
        assert_eq!(
            super::follow(&path, &slow_list, Instant::now() + budget, Caller::Click),
            late("Ubuntu")
        );
        assert!(asked().is_empty(), "{:?}", asked());
        // A mount table that took it leaves none for the link, nor for reading the share.
        let mut slow_table = links();
        slow_table.ask.mounts = |distro, deadline| {
            let answer = mounts(distro, deadline);
            past(deadline);
            answer
        };
        assert_eq!(
            super::follow(&path, &slow_table, Instant::now() + budget, Caller::Click),
            late("Ubuntu")
        );
        assert_eq!(asked(), ["mountinfo Ubuntu"]);
        // A budget already spent asks nothing at all, not even the installed list.
        ASKED.with_borrow_mut(Vec::clear);
        let spent = Instant::now();
        past(spent);
        let lowercase = PathBuf::from(r"\\wsl.localhost\ubuntu\home\me\.claude\abc-1.jsonl");
        assert_eq!(
            super::follow(&lowercase, &never_listed(), spent, Caller::Click),
            late("ubuntu")
        );
        assert!(asked().is_empty(), "{:?}", asked());
    }

    /// The reviewer's Important on `22ccc67c` (#437): a quiet caller's own check, whether the distro runs (`wsl.exe -l
    /// --running`), is a question too. Each is told the one deadline `follow` was, so the running list waits only the
    /// time left.
    #[test]
    fn a_quiet_check_is_told_the_one_deadline() {
        thread_local! {
            static TOLD: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
        }
        let runs = |_: &str, by: Instant| {
            TOLD.with_borrow_mut(|told| told.push(by));
            true
        };
        let deadline = Instant::now() + SHORT_WAIT;
        let got = super::follow(
            &share("/home/me/.claude/abc-1.jsonl"),
            &links(),
            deadline,
            Caller::Quiet(&runs),
        );
        assert_eq!(got, Ok(share("/home/me/dotfiles/claude/abc-1.jsonl")));
        let told = TOLD.with_borrow(Clone::clone);
        assert!(told.len() >= 4, "{told:?}");
        assert!(told.iter().all(|by| *by == deadline), "{deadline:?}: {told:?}");
    }

    /// The real running list (`running_by`, through `running_by_with`) waits only the time left until its deadline, at
    /// most `RUNNING_LIST_WAIT`, and isn't asked at all once the deadline has passed (the re-review of `2d12e62c`, #437).
    #[test]
    fn the_running_list_waits_only_the_time_left_and_at_most_its_own_wait() {
        let told = std::cell::Cell::new(None);
        let list = |wait: Duration| {
            told.set(Some(wait));
            vec!["Ubuntu".to_string()]
        };
        // Two seconds left: it waits no longer.
        let before = Instant::now();
        assert_eq!(running_by_with(before + Duration::from_secs(2), list), ["Ubuntu"]);
        let wait = told.take().expect("the list was asked");
        assert!(wait <= Duration::from_secs(2), "{wait:?}");
        assert!(wait > Duration::from_secs(1), "{wait:?}");
        // A minute left: it waits its own 8 seconds.
        assert_eq!(
            running_by_with(Instant::now() + Duration::from_secs(60), list),
            ["Ubuntu"]
        );
        assert_eq!(told.take(), Some(RUNNING_LIST_WAIT));
        assert_eq!(RUNNING_LIST_WAIT, Duration::from_secs(8));
        // The deadline has passed: nothing is asked, and no distro counts as running.
        let past = |_: Duration| -> Vec<String> { panic!("the running list was asked past its deadline") };
        assert!(running_by_with(Instant::now(), past).is_empty());
        assert!(running_by_with(before, past).is_empty());
    }

    /// The same: once the deadline has passed, a quiet caller's check isn't made at all, and the distro is `Late`.
    #[test]
    fn a_quiet_check_is_never_made_past_the_deadline() {
        let mut slow_list = links();
        slow_list.ask.installed = |deadline| {
            std::thread::sleep(deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(10));
            installed()
        };
        let never = |_: &str, _: Instant| -> bool { panic!("the running list was asked past the deadline") };
        let got = super::follow(
            &share("/home/me/.claude/abc-1.jsonl"),
            &slow_list,
            Instant::now() + Duration::from_millis(200),
            Caller::Quiet(&never),
        );
        assert_eq!(
            got,
            Err(Unfollowed::Late {
                distro: "Ubuntu".into()
            })
        );
        assert!(asked().is_empty(), "{:?}", asked());
    }

    /// `links`, but listing the installed distros panics.
    fn never_listed() -> Links {
        let mut never = links();
        never.ask.installed = |_| panic!("the installed distros were listed");
        never
    }

    /// Ruling 1 of issuecomment-7630560519 on #437: a loop is refused as one Marshell can't follow, as soon as a path
    /// comes round again, not only at the cap.
    #[test]
    fn a_loop_of_linux_links_is_refused() {
        let got = follow(&share("/home/me/loop/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, refused(LinkRefusal::Other));
        let readlinks = asked().into_iter().filter(|q| q.starts_with("readlink")).count();
        assert_eq!(readlinks, 2, "{:?}", asked());
    }

    /// Ruling 1 of issuecomment-7630560519 on #437: the distro is asked for one link's own target, `readlink` with no
    /// `-f`, argv only, so it follows nothing past that link: not a link on a share, nor a Windows junction to one seen
    /// through drvfs.
    #[test]
    fn the_distro_is_asked_for_one_links_own_target() {
        assert_eq!(
            readlink_args("/home/me/.claude").as_slice(),
            ["readlink", "--", "/home/me/.claude"].as_slice()
        );
    }

    /// A link to the next link, `hops` long: `/home/me/h0` leads to `h1`, a target relative to its folder, and so on;
    /// the last leads to `/home/me/end`.
    fn chain_links(hops: usize) -> Links {
        thread_local! {
            static HOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        }
        HOPS.set(hops);
        fn hop(linux: &str) -> Option<usize> {
            linux.strip_prefix("/home/me/h")?.split('/').next()?.parse().ok()
        }
        Links {
            walk: |path| {
                let linux = crate::wsl::share_to_linux(path)?;
                ask(format!("walk {linux}"));
                hop(&linux).map(|n| LinkRefusal::LinuxLink {
                    distro: "Ubuntu".into(),
                    path: format!("/home/me/h{n}"),
                })
            },
            ask: DistroAsk {
                readlink: |distro, link, _| {
                    ask(format!("readlink {distro} {link}"));
                    let next = hop(link).ok_or(Silence::Failed)? + 1;
                    Ok(if next < HOPS.get() {
                        format!("h{next}\n")
                    } else {
                        "/home/me/end\n".into()
                    })
                },
                ..fake_ask()
            },
            ..links()
        }
    }

    /// Ruling 1 of issuecomment-7630560519 on #437: up to 40 links on one path are followed, one at a time, as Linux
    /// allows; a 41st is refused as one Marshell can't follow.
    #[test]
    fn up_to_forty_links_are_followed_one_at_a_time() {
        let path = share("/home/me/h0/abc-1.jsonl");
        assert_eq!(
            follow(&path, &chain_links(40), &always),
            Ok(share("/home/me/end/abc-1.jsonl"))
        );
        let log = asked();
        assert_eq!(log.iter().filter(|q| q.starts_with("readlink")).count(), 40);
        // Each hop is placed, then walked, before the next link is asked about.
        assert_eq!(
            log[..6],
            [
                "mountinfo Ubuntu",
                "walk /home/me/h0/abc-1.jsonl",
                "readlink Ubuntu /home/me/h0",
                "walk /home/me/h1/abc-1.jsonl",
                "readlink Ubuntu /home/me/h1",
                "walk /home/me/h2/abc-1.jsonl",
            ]
        );
        assert_eq!(follow(&path, &chain_links(41), &always), refused(LinkRefusal::Other));
    }

    /// Ruling 1 of issuecomment-7630560519 on #437: a relative target resolves against the link's folder. Its leading
    /// `..` and `.` are read there (the walk found no link above the link), and `..` past `/` stays at `/`. A `..`
    /// after a name the target gives can't be read without knowing whether that name is a link, so it is refused.
    #[test]
    fn a_relative_target_resolves_against_the_links_folder() {
        fn readlink(distro: &str, link: &str, _: Instant) -> Answer {
            ask(format!("readlink {distro} {link}"));
            let target = match link {
                "/home/me/.claude" => "dotfiles/claude",
                "/home/me/up/.claude" => "../dotfiles/./claude/",
                "/home/me/top/.claude" => "../../../../../srv/x",
                "/home/me/mid/.claude" => "dotfiles/../claude",
                _ => return Err(Silence::Failed),
            };
            Ok(format!("{target}\n"))
        }
        fn walk(path: &Path) -> Option<LinkRefusal> {
            let linux = crate::wsl::share_to_linux(path)?;
            ask(format!("walk {linux}"));
            [
                "/home/me/.claude",
                "/home/me/up/.claude",
                "/home/me/top/.claude",
                "/home/me/mid/.claude",
            ]
            .into_iter()
            .find(|link| linux.starts_with(&format!("{link}/")))
            .map(|link| LinkRefusal::LinuxLink {
                distro: "Ubuntu".into(),
                path: link.into(),
            })
        }
        let relative = Links {
            walk,
            ask: DistroAsk { readlink, ..fake_ask() },
            ..links()
        };
        for (linux, followed) in [
            (
                "/home/me/.claude/p/abc-1.jsonl",
                "/home/me/dotfiles/claude/p/abc-1.jsonl",
            ),
            (
                "/home/me/up/.claude/p/abc-1.jsonl",
                "/home/me/dotfiles/claude/p/abc-1.jsonl",
            ),
            ("/home/me/top/.claude/p/abc-1.jsonl", "/srv/x/p/abc-1.jsonl"),
        ] {
            assert_eq!(
                follow(&share(linux), &relative, &always),
                Ok(share(followed)),
                "{linux}"
            );
        }
        assert_eq!(
            follow(&share("/home/me/mid/.claude/p/abc-1.jsonl"), &relative, &always),
            refused(LinkRefusal::Other)
        );
    }

    /// Ruling 1 of issuecomment-7630560519 on #437: each hop's target is placed before the next is followed, so a link
    /// whose target is on a network mount stops there. The path past it, a link on the share itself here, is never
    /// read and the distro is never asked about it.
    #[test]
    fn a_path_past_an_unplaced_hop_is_never_asked_about() {
        fn readlink(distro: &str, link: &str, _: Instant) -> Answer {
            ask(format!("readlink {distro} {link}"));
            match link {
                "/home/me/tonas" => Ok("/srv/nas/next\n".into()),
                // A link on the share, back to the distro's own disk: reading it would have connected to the host.
                "/srv/nas/next" => Ok("/home/me/dotfiles\n".into()),
                _ => Err(Silence::Failed),
            }
        }
        fn walk(path: &Path) -> Option<LinkRefusal> {
            let linux = crate::wsl::share_to_linux(path)?;
            ask(format!("walk {linux}"));
            ["/home/me/tonas", "/srv/nas/next"]
                .into_iter()
                .find(|link| linux.starts_with(&format!("{link}/")))
                .map(|link| LinkRefusal::LinuxLink {
                    distro: "Ubuntu".into(),
                    path: link.into(),
                })
        }
        let hops = Links {
            walk,
            ask: DistroAsk { readlink, ..fake_ask() },
            ..links()
        };
        assert_eq!(
            follow(&share("/home/me/tonas/abc-1.jsonl"), &hops, &always),
            refused(LinkRefusal::Network)
        );
        let log = asked();
        assert!(!log.iter().any(|q| q.contains("/srv/nas")), "{log:?}");
        assert_eq!(log.iter().filter(|q| q.starts_with("readlink")).count(), 1, "{log:?}");
    }

    /// Mounts a distro may hold beside its own disk, for the allow list (ruling 2 of 2026-12-11 on #437, the review's
    /// Important 1).
    fn wide_mounts(distro: &str, _: Instant) -> Answer {
        ask(format!("mountinfo {distro}"));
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
            row("/home/me/smb3", "smb3", "//nas/s", "rw"),
            row("/home/me/nfs", "nfs", "nas:/export", "rw"),
            row("/home/me/nfs4", "nfs4", "nas:/export", "rw"),
            row("/home/me/sshfs", "fuse.sshfs", "me@nas:", "rw"),
            row("/home/me/davfs", "davfs", "https://nas/dav", "rw"),
            row("/home/me/drivers", "9p", "drivers", "ro,aname=drivers"),
            row("/home/me/fuse", "fuse", "something", "rw"),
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
    /// local drive letter are followed. A UNC source, a mapped drive anywhere, and the known network types (CIFS/SMB,
    /// NFS, sshfs, rclone, davfs) are a network location; any other type, and a drive mount Marshell can't read, are
    /// refused as a link it can't follow (ruling 2 of issuecomment-7624903659).
    #[test]
    fn only_the_distros_own_disk_and_local_drives_are_followed() {
        let wide = wide();
        // No link on the way: the file is on a network location.
        for linux in [
            "/home/me/unc/abc-1.jsonl",
            "/home/me/unc2/abc-1.jsonl",
            "/mnt/nas/x/abc-1.jsonl",
            "/mnt/z/x/abc-1.jsonl",
            "/srv/nas/abc-1.jsonl",
            "/home/me/rclone/abc-1.jsonl",
            "/home/me/smb3/abc-1.jsonl",
            "/home/me/nfs/abc-1.jsonl",
            "/home/me/nfs4/abc-1.jsonl",
            "/home/me/sshfs/abc-1.jsonl",
            "/home/me/davfs/abc-1.jsonl",
        ] {
            assert_eq!(follow(&share(linux), &wide, &always), on_network(), "{linux}");
        }
        for linux in [
            "/home/me/oddsrc/abc-1.jsonl",
            "/home/me/mismatch/abc-1.jsonl",
            "/home/me/weird/abc-1.jsonl",
            "/home/me/drivers/abc-1.jsonl",
            "/home/me/fuse/abc-1.jsonl",
        ] {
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
        fn readlink(distro: &str, path: &str, _: Instant) -> Answer {
            ask(format!("readlink {distro} {path}"));
            let target = match path {
                "/home/me/mapped" => "/mnt/nas/x",
                "/home/me/share" => "/home/me/unc/x",
                "/home/me/local" => "/home/me/win/me",
                _ => return Err(Silence::Failed),
            };
            Ok(format!("{target}\n"))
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
        fn root_mounts(distro: &str, _: Instant) -> Answer {
            ask(format!("mountinfo {distro}"));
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
        assert_eq!(follow(&share("/z/x/abc-1.jsonl"), &root, &always), on_network());
        let folder = share("/mnt/c/x/abc-1.jsonl");
        assert_eq!(follow(&folder, &root, &always), Ok(folder));
    }

    /// Ruling 3 of 2026-12-11 on #437: the file's own mount is checked, not only a link's target, so a network mount
    /// below the target, and a transcript stored straight on one with no link, are network locations. A path on the
    /// distro's own disk asks the distro once.
    #[test]
    fn the_files_own_mount_is_checked() {
        fn readlink(distro: &str, path: &str, _: Instant) -> Answer {
            ask(format!("readlink {distro} {path}"));
            (path == "/home/me/below")
                .then(|| "/home/me/deep\n".to_string())
                .ok_or(Silence::Failed)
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
        // Reached through a link, the network location is the link's.
        assert_eq!(
            follow(&share("/home/me/below/projects/p/abc-1.jsonl"), &deep, &always),
            refused(LinkRefusal::Network)
        );
        // With no link, the file itself is on one (ruling 3 of issuecomment-7624903659).
        assert_eq!(
            follow(&share("/srv/nas/claude/abc-1.jsonl"), &links(), &always),
            on_network()
        );
        // A plain path on the distro's own disk: the distro is asked for its mounts, once, before the path is walked.
        ASKED.with_borrow_mut(Vec::clear);
        let plain = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&plain, &links(), &always), Ok(plain));
        assert_eq!(asked(), ["mountinfo Ubuntu", "walk /home/me/work/abc-1.jsonl"]);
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
            on_network()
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
    /// for many: before its share is read, before `readlink`, and before its mount table. A distro that stopped meanwhile is
    /// asked nothing more.
    #[test]
    fn may_ask_is_asked_right_before_each_question() {
        let may_ask = |distro: &str| {
            ask(format!("may ask {distro}"));
            true
        };
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &may_ask);
        assert_eq!(got, Ok(share("/home/me/dotfiles/claude/projects/p/abc-1.jsonl")));
        let log = asked();
        assert_eq!(
            log,
            [
                "may ask Ubuntu",
                "may ask Ubuntu",
                "mountinfo Ubuntu",
                "may ask Ubuntu",
                "walk /home/me/.claude/projects/p/abc-1.jsonl",
                "may ask Ubuntu",
                "readlink Ubuntu /home/me/.claude",
                "may ask Ubuntu",
                "may ask Ubuntu",
                "walk /home/me/dotfiles/claude/projects/p/abc-1.jsonl",
            ]
        );
        // Each question to the distro, and each read of its share, comes right after `may_ask` let it.
        for (at, entry) in log
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.starts_with("may ask"))
        {
            assert!(at > 0 && log[at - 1].starts_with("may ask"), "{entry} at {at}: {log:?}");
        }
        ASKED.with_borrow_mut(Vec::clear);
        let calls = std::cell::Cell::new(0);
        let stops = |_: &str| {
            calls.set(calls.get() + 1);
            calls.get() <= 3
        };
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &stops);
        assert!(matches!(got, Err(Unfollowed::Unasked { .. })), "{got:?}");
        assert_eq!(
            asked(),
            ["mountinfo Ubuntu", "walk /home/me/.claude/projects/p/abc-1.jsonl"]
        );
    }

    /// Mount tables as WSL writes `/proc/self/mountinfo` (ruling 4 of 2026-12-11, issuecomment-7624903659 on #437): the
    /// kernel escapes a `\` or a space in a source or a mount point (`\134`, `\040`); 9p prints its options as they are.
    fn mountinfo(lines: &[&str]) -> Answer {
        Ok(lines.iter().map(|line| format!("{line}\n")).collect())
    }

    /// WSL 2: its own disk, `C:` over 9P on a socket, `Z:` over virtio 9P (a tag, not a letter, as its source), a
    /// share mounted through drvfs, CIFS, NFS at a folder whose name holds a space, and a folder of `C:` bound
    /// elsewhere (its root is the folder).
    fn wsl2_mountinfo(distro: &str, _: Instant) -> Answer {
        ask(format!("mountinfo {distro}"));
        mountinfo(&[
            r"61 66 8:32 / / rw,relatime shared:1 - ext4 /dev/sdc rw,discard,errors=remount-ro,data=ordered",
            r"66 61 0:36 / /proc rw,nosuid,nodev,noexec,noatime shared:13 - proc proc rw",
            r"67 66 0:4 net:[4026531840] /run/netns/x rw shared:14 - nsfs nsfs rw",
            r"70 61 0:52 / /mnt/c rw,noatime shared:30 - 9p C:\134 rw,dirsync,aname=drvfs;path=C:\;uid=1000;gid=1000;symlinkroot=/mnt/,mmap,access=client,msize=65536,trans=fd,rfd=5,wfd=5",
            r"71 61 0:53 / /mnt/z rw,noatime shared:31 master:2 - 9p drvfs rw,dirsync,aname=drvfs;path=Z:\;uid=1000;gid=1000;symlinkroot=/mnt/,mmap,access=client,msize=262144,trans=virtio",
            r"80 61 0:60 / /home/me/unc rw,relatime shared:40 - 9p \134\134nas\134share rw,aname=drvfs;path=UNC\nas\share;uid=1000;gid=1000;symlinkroot=/mnt/,mmap,access=client,msize=65536,trans=fd,rfd=7,wfd=7",
            r"81 61 0:61 / /srv/nas rw,relatime shared:41 - cifs //nas/share rw,vers=3.1.1,cache=strict,username=me,uid=0,noforceuid,gid=0,noforcegid,addr=192.0.2.1,file_mode=0755,dir_mode=0755",
            r"82 61 0:62 / /home/me/my\040nas rw,relatime - nfs4 nas:/export rw,vers=4.2,addr=192.0.2.2",
            r"83 61 0:52 /Users /home/me/win rw,noatime shared:30 - 9p C:\134 rw,dirsync,aname=drvfs;path=C:\;uid=1000;gid=1000",
        ])
    }

    /// The table is `/proc/self/mountinfo`, read strictly: its optional fields up to the `-`, and its escapes.
    #[test]
    fn the_mount_table_is_read_from_mountinfo() {
        let wsl2 = Links {
            ask: DistroAsk {
                mounts: wsl2_mountinfo,
                ..fake_ask()
            },
            drive_is_remote: local_drives,
            ..links()
        };
        let own = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&own, &wsl2, &always), Ok(own));
        for (linux, windows) in [
            ("/mnt/c/Users/me/abc-1.jsonl", r"C:\Users\me\abc-1.jsonl"),
            ("/mnt/z/x/abc-1.jsonl", r"Z:\x\abc-1.jsonl"),
            // A bound folder of a drive: its root is the folder, so `win/me` is `C:\Users\me`.
            ("/home/me/win/me/abc-1.jsonl", r"C:\Users\me\abc-1.jsonl"),
        ] {
            assert_eq!(
                follow(&share(linux), &wsl2, &always),
                Ok(PathBuf::from(windows)),
                "{linux}"
            );
        }
        for linux in [
            "/home/me/unc/abc-1.jsonl",
            "/srv/nas/abc-1.jsonl",
            // `\040` is a space: the NFS mount is at `/home/me/my nas`.
            "/home/me/my nas/abc-1.jsonl",
        ] {
            assert_eq!(follow(&share(linux), &wsl2, &always), on_network(), "{linux}");
        }
        assert_eq!(asked().iter().filter(|q| q.starts_with("mountinfo")).count(), 7);
    }

    /// Ruling 4 of issuecomment-7624903659 on #437: no new limits for WSL 1. Its root is `lxfs` (`wslfs` on later
    /// builds), the distro's own disk, and its drives are `drvfs` with no `path=`.
    #[test]
    fn a_wsl1_root_is_the_distros_own_disk() {
        fn lxfs(distro: &str, _: Instant) -> Answer {
            ask(format!("mountinfo {distro}"));
            mountinfo(&[
                r"2 0 0:2 / / rw,noatime - lxfs rootfs rw",
                r"7 2 0:7 / /mnt/c rw,noatime - drvfs C:\134 rw,uid=1000,gid=1000,case=off",
            ])
        }
        fn wslfs(distro: &str, _: Instant) -> Answer {
            ask(format!("mountinfo {distro}"));
            mountinfo(&[
                r"2 0 0:2 / / rw,noatime - wslfs rootfs rw",
                r"7 2 0:7 / /mnt/c rw,noatime - drvfs C:\134 rw,uid=1000,gid=1000,case=off",
            ])
        }
        for mounts in [lxfs as fn(&str, Instant) -> Answer, wslfs] {
            let wsl1 = Links {
                ask: DistroAsk { mounts, ..fake_ask() },
                ..links()
            };
            let own = share("/home/me/work/abc-1.jsonl");
            assert_eq!(follow(&own, &wsl1, &always), Ok(own));
            assert_eq!(
                follow(&share("/mnt/c/x/abc-1.jsonl"), &wsl1, &always),
                Ok(PathBuf::from(r"C:\x\abc-1.jsonl"))
            );
        }
    }

    /// Ruling 4 of issuecomment-7624903659 on #437: a drive mount over virtiofs is treated like one over 9P: followed
    /// only to a local drive letter its source or `path=` names. The letter-sourced lines here are hypothetical: WSL
    /// mounts a virtiofs share by a tag its service makes up (a GUID, or `drvfs` with a child share;
    /// `WslCoreVm::AddVirtioFsShare`, `MountVirtioFs` in WSL's `drvfs.cpp`), which names no drive. So a real virtiofs
    /// drive mount is refused as one Marshell can't follow (the GUID line), never followed and never a network location.
    #[test]
    fn a_virtiofs_mount_is_followed_only_when_it_names_a_local_drive() {
        fn virtiofs(distro: &str, _: Instant) -> Answer {
            ask(format!("mountinfo {distro}"));
            mountinfo(&[
                r"61 66 8:32 / / rw,relatime shared:1 - ext4 /dev/sdc rw,discard,errors=remount-ro",
                r"70 61 0:52 / /mnt/c rw,noatime shared:30 - virtiofs C:\134 rw",
                r"71 61 0:53 / /mnt/z rw,noatime shared:31 - virtiofs Z:\134 rw",
                r"72 61 0:54 / /mnt/d rw,noatime shared:32 - virtiofs 5f9b0c8e-0e5b-4f9a-9b1e-2f7c3a1d4e6f rw",
                r"73 61 0:55 / /home/me/unc rw,noatime - virtiofs \134\134nas\134share rw",
            ])
        }
        let links = Links {
            ask: DistroAsk {
                mounts: virtiofs,
                ..fake_ask()
            },
            drive_is_remote: z_is_mapped,
            ..links()
        };
        assert_eq!(
            follow(&share("/mnt/c/x/abc-1.jsonl"), &links, &always),
            Ok(PathBuf::from(r"C:\x\abc-1.jsonl"))
        );
        for linux in ["/mnt/z/x/abc-1.jsonl", "/home/me/unc/abc-1.jsonl"] {
            assert_eq!(follow(&share(linux), &links, &always), on_network(), "{linux}");
        }
        assert_eq!(
            follow(&share("/mnt/d/x/abc-1.jsonl"), &links, &always),
            refused(LinkRefusal::Other)
        );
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

    /// A real WSL 2 mount table: Ubuntu on kernel 6.18, read on the owner's PC on 2026-12-11, all 40 lines, with no
    /// personal data in them; `/proc/self/mountinfo` prints the same 40 lines (issuecomment-7629186520 on #437). The
    /// root's parent (69) isn't in the table, and each drive's source is escaped (`C:\134`).
    const UBUNTU_MOUNTINFO: &str = r#"79 85 0:31 / /usr/lib/modules/6.18.58.1-microsoft-standard-WSL2 rw,nosuid,nodev,noatime - overlay none rw,lowerdir=/modules/6.18.58.1-microsoft-standard-WSL2/modules,upperdir=/lib/modules/6.18.58.1-microsoft-standard-WSL2/rw/upper,workdir=/lib/modules/6.18.58.1-microsoft-standard-WSL2/rw/work,uuid=on
80 85 8:16 /6.18.58.1-microsoft-standard-WSL2/linux-headers /usr/src/linux-headers-6.18.58.1-microsoft-standard-WSL2 ro,relatime - ext4 /dev/sdb ro
81 85 0:34 / /mnt/wsl rw,relatime shared:1 - tmpfs none rw
82 85 0:36 / /usr/lib/wsl/drivers ro,nosuid,nodev,noatime - 9p drivers ro,aname=drivers;fmask=222;dmask=222,cache=0x5,access=client,msize=65536,trans=fd,rfd=8,wfd=8
85 69 8:48 / / rw,relatime - ext4 /dev/sdd rw,discard,errors=remount-ro,data=ordered
86 85 0:40 / /mnt/wslg rw,relatime shared:2 - tmpfs none rw
87 86 8:48 / /mnt/wslg/distro ro,relatime shared:3 - ext4 /dev/sdd rw,discard,errors=remount-ro,data=ordered
113 85 0:57 / /usr/lib/wsl/lib rw,nosuid,nodev,noatime - overlay none rw,lowerdir=/gpu_lib_packaged:/gpu_lib_inbox,upperdir=/gpu_lib/rw/upper,workdir=/gpu_lib/rw/work,uuid=on
114 85 0:2 /init /init ro - rootfs rootfs rw,size=3026508k,nr_inodes=756627
115 85 0:6 / /dev rw,nosuid,relatime shared:14 - devtmpfs none rw,size=3026508k,nr_inodes=756627,mode=755
116 85 0:24 / /sys rw,nosuid,nodev,noexec,noatime shared:15 - sysfs sysfs rw
117 85 0:61 / /proc rw,nosuid,nodev,noexec,noatime shared:16 - proc proc rw
118 115 0:62 / /dev/pts rw,nosuid,noexec,noatime shared:17 - devpts devpts rw,gid=5,mode=620,ptmxmode=000
119 85 0:63 / /run rw,nosuid,nodev shared:18 - tmpfs none rw,mode=755
120 119 0:64 / /run/lock rw,nosuid,nodev,noexec,noatime shared:19 - tmpfs none rw
121 119 0:65 / /run/shm rw,nosuid,nodev,noatime shared:20 - tmpfs none rw
122 115 0:65 / /dev/shm rw,nosuid,nodev,noatime shared:20 - tmpfs none rw
123 119 0:66 / /run/user rw,nosuid,nodev,noexec,noatime shared:21 - tmpfs none rw,mode=755
124 117 0:35 / /proc/sys/fs/binfmt_misc rw,relatime shared:22 - binfmt_misc binfmt_misc rw
125 116 0:25 / /sys/fs/cgroup rw,nosuid,nodev,noexec,relatime shared:23 - cgroup2 cgroup2 rw,nsdelegate
130 86 0:42 /etc/versions.txt /mnt/wslg/versions.txt rw,relatime shared:24 - overlay none rw,lowerdir=/systemvhd,upperdir=/system/rw/upper,workdir=/system/rw/work,uuid=on
132 86 0:42 /usr/share/doc /mnt/wslg/doc rw,relatime shared:25 - overlay none rw,lowerdir=/systemvhd,upperdir=/system/rw/upper,workdir=/system/rw/work,uuid=on
134 85 0:40 /.X11-unix /tmp/.X11-unix ro,relatime shared:2 - tmpfs none rw
135 85 0:70 / /mnt/a rw,noatime - 9p A:\134 rw,aname=drvfs;path=A:\;uid=1000;gid=1000;symlinkroot=/mnt/,cache=0x5,access=client,msize=65536,trans=fd,rfd=6,wfd=6
136 85 0:71 / /mnt/c rw,noatime - 9p C:\134 rw,aname=drvfs;path=C:\;uid=1000;gid=1000;symlinkroot=/mnt/,cache=0x5,access=client,msize=65536,trans=fd,rfd=6,wfd=6
137 123 0:40 /run/user /run/user rw,relatime shared:2 - tmpfs none rw
138 124 0:63 /wsl/binfmt-status-lock /proc/sys/fs/binfmt_misc/status rw,nosuid,nodev shared:18 - tmpfs none rw,mode=755
139 119 0:72 / /run/credentials/systemd-journald.service rw,nosuid,nodev,noexec,relatime,nosymfollow shared:26 - tmpfs none ro,size=1024k,nr_inodes=1024,mode=700,noswap
140 115 0:39 / /dev/mqueue rw,nosuid,nodev,noexec,relatime shared:27 - mqueue mqueue rw
141 116 0:13 / /sys/kernel/tracing rw,nosuid,nodev,noexec,relatime shared:28 - tracefs tracefs rw
142 115 0:73 / /dev/hugepages rw,nosuid,nodev,relatime shared:29 - hugetlbfs hugetlbfs rw,pagesize=2M
143 116 0:8 / /sys/kernel/debug rw,nosuid,nodev,noexec,relatime shared:30 - debugfs debugfs rw
144 85 0:74 / /tmp rw,nosuid,nodev - tmpfs tmpfs rw,size=3031632k,nr_inodes=1048576
145 116 0:75 / /sys/kernel/config rw,nosuid,nodev,noexec,relatime shared:31 - configfs configfs rw
146 116 0:76 / /sys/fs/fuse/connections rw,nosuid,nodev,noexec,relatime shared:32 - fusectl fusectl rw
148 119 0:78 / /run/credentials/systemd-resolved.service rw,nosuid,nodev,noexec,relatime,nosymfollow shared:34 - tmpfs none ro,size=1024k,nr_inodes=1024,mode=700,noswap
164 144 0:40 /.X11-unix /tmp/.X11-unix ro,relatime shared:2 - tmpfs none rw
196 119 0:87 / /run/credentials/getty@tty1.service rw,nosuid,nodev,noexec,relatime,nosymfollow shared:332 - tmpfs none ro,size=1024k,nr_inodes=1024,mode=700,noswap
269 137 0:88 / /run/user/1000 rw,nosuid,nodev,relatime shared:339 - tmpfs tmpfs rw,size=606324k,nr_inodes=151581,mode=700,uid=1000,gid=1000
271 86 0:88 / /mnt/wslg/run/user/1000 rw,nosuid,nodev,relatime shared:339 - tmpfs tmpfs rw,size=606324k,nr_inodes=151581,mode=700,uid=1000,gid=1000
"#;

    fn ubuntu_mountinfo(distro: &str, _: Instant) -> Answer {
        ask(format!("mountinfo {distro}"));
        Ok(UBUNTU_MOUNTINFO.to_string())
    }

    /// A transcript placed by the real table: one in the home on the distro's own disk stays under its share, one under
    /// `/mnt/c` is read as `C:\...`, a disk mounted below a tmpfs is still the distro's own, and an overlay or the
    /// drivers' 9P share is refused as one Marshell can't follow.
    #[test]
    fn a_real_wsl2_mount_table_places_a_transcript() {
        let real = Links {
            drive_is_remote: local_drives,
            ..with_mounts(ubuntu_mountinfo)
        };
        for linux in [
            // `u`, since this module's fake walk makes `/home/me/.claude` a link.
            "/home/u/.claude/projects/x/abc-1.jsonl",
            "/tmp/x/abc-1.jsonl",
            "/mnt/wslg/distro/x/abc-1.jsonl",
        ] {
            let path = share(linux);
            assert_eq!(follow(&path, &real, &always), Ok(path), "{linux}");
        }
        for (linux, windows) in [
            (
                "/mnt/c/Users/me/.claude/projects/x/abc-1.jsonl",
                r"C:\Users\me\.claude\projects\x\abc-1.jsonl",
            ),
            ("/mnt/a/x/abc-1.jsonl", r"A:\x\abc-1.jsonl"),
        ] {
            assert_eq!(
                follow(&share(linux), &real, &always),
                Ok(PathBuf::from(windows)),
                "{linux}"
            );
        }
        for linux in ["/usr/lib/wsl/lib/x/abc-1.jsonl", "/usr/lib/wsl/drivers/x/abc-1.jsonl"] {
            assert_eq!(
                follow(&share(linux), &real, &always),
                refused(LinkRefusal::Other),
                "{linux}"
            );
        }
        // The same table with `A:` a mapped network drive: a transcript there is on a network location.
        let mapped = Links {
            drive_is_remote: |letter| letter == 'A',
            ..real
        };
        assert_eq!(follow(&share("/mnt/a/x/abc-1.jsonl"), &mapped, &always), on_network());
    }

    /// The mount table is read from `/proc/self/mountinfo`, as rulings 4 of issuecomment-7624903659 and 1 of
    /// issuecomment-7626500036 on #437 say. With the argument passed unchanged, `wsl.exe -d Ubuntu --exec cat
    /// /proc/self/mountinfo` prints the whole table (the lead's correction, issuecomment-7629186520): the failure once
    /// seen came from Git Bash rewriting `/proc/self/...` before `wsl.exe` saw it.
    #[test]
    fn the_mount_table_is_read_from_proc_self_mountinfo() {
        assert_eq!(MOUNTS_ARGS, ["cat", "/proc/self/mountinfo"]);
    }

    /// The links of a distro whose mount table is `mounts`, with `Z:` a mapped network drive.
    fn with_mounts(mounts: fn(&str, Instant) -> Answer) -> Links {
        Links {
            ask: DistroAsk { mounts, ..fake_ask() },
            drive_is_remote: z_is_mapped,
            ..links()
        }
    }

    /// The review's finding 2 on `c193962d`, under ruling 1 of issuecomment-7626500036 on #437: a path is placed by the
    /// mount tree, not by the deepest target that holds it. A mount over a folder is made on the mount that folder sits
    /// on (its parent id), so a later mount over an ancestor hides a deeper one made before it, and of mounts stacked at
    /// one target the last made is the one read.
    #[test]
    fn a_later_mount_over_an_ancestor_hides_a_deeper_one() {
        fn hidden(distro: &str, _: Instant) -> Answer {
            ask(format!("mountinfo {distro}"));
            mountinfo(&[
                "1 0 0:1 / / rw - ext4 /dev/sdc rw",
                // `/home/me/deep` on the disk, then a share over `/home/me`: `deep` is now a folder of the share.
                "2 1 0:2 / /home/me/deep rw - ext4 /dev/sdd rw",
                "3 1 0:3 / /home/me rw - cifs //nas/home rw",
                // A share at `/srv/old`, then a tmpfs over `/srv`: the share is hidden, `old` a folder of the tmpfs.
                "4 1 0:4 / /srv/old rw - cifs //nas/old rw",
                "5 1 0:5 / /srv rw - tmpfs tmpfs rw",
                // Made over `/data` once it was mounted: the second hides the first.
                "6 1 0:6 / /data rw - ext4 /dev/sde rw",
                "7 6 0:7 / /data rw - nfs4 nas:/data rw",
                // A share mounted on the hidden `/srv/old` share's tree is out of reach too.
                "8 4 0:8 / /srv/old/deeper rw - nfs nas:/deeper rw",
                // A share made on the tmpfs over `/srv`, at `/srv/live`, is on the way.
                "9 5 0:9 / /srv/live rw - cifs //nas/live rw",
            ])
        }
        let tree = with_mounts(hidden);
        for linux in [
            "/home/me/deep/abc-1.jsonl",
            "/data/abc-1.jsonl",
            "/srv/live/abc-1.jsonl",
        ] {
            assert_eq!(follow(&share(linux), &tree, &always), on_network(), "{linux}");
        }
        for linux in ["/srv/old/abc-1.jsonl", "/srv/old/deeper/abc-1.jsonl"] {
            let path = share(linux);
            assert_eq!(follow(&path, &tree, &always), Ok(path), "{linux}");
        }
        // Nothing placed on a share was read.
        let walked: Vec<String> = asked().into_iter().filter(|q| q.starts_with("walk")).collect();
        assert_eq!(
            walked,
            ["walk /srv/old/abc-1.jsonl", "walk /srv/old/deeper/abc-1.jsonl"]
        );
    }

    /// Every mount on the way is checked, not only the one the file is on: a distro drive mounted below a share, or a
    /// disk mounted below one, is still reached through the share.
    #[test]
    fn every_mount_on_the_way_must_be_allowed() {
        fn below(distro: &str, _: Instant) -> Answer {
            ask(format!("mountinfo {distro}"));
            mountinfo(&[
                "1 0 0:1 / / rw - ext4 /dev/sdc rw",
                "2 1 0:2 / /srv/nas rw - cifs //nas/share rw",
                "3 2 0:3 / /srv/nas/disk rw - ext4 /dev/sdd rw",
                r"4 2 0:4 / /srv/nas/c rw - 9p C:\134 rw,aname=drvfs;path=C:\",
                "5 1 0:5 / /home/me/odd rw - fuse.weirdfs weird rw",
                "6 5 0:6 / /home/me/odd/disk rw - ext4 /dev/sde rw",
                "7 1 0:7 / /home/me/odd2 rw - fuse.weirdfs weird rw",
                "8 7 0:8 / /home/me/odd2/nas rw - cifs //nas/x rw",
            ])
        }
        let tree = with_mounts(below);
        for linux in [
            "/srv/nas/disk/abc-1.jsonl",
            "/srv/nas/c/x/abc-1.jsonl",
            // A network mount anywhere on the way names the refusal.
            "/home/me/odd2/nas/abc-1.jsonl",
        ] {
            assert_eq!(follow(&share(linux), &tree, &always), on_network(), "{linux}");
        }
        assert_eq!(
            follow(&share("/home/me/odd/disk/abc-1.jsonl"), &tree, &always),
            refused(LinkRefusal::Other)
        );
        assert!(!asked().iter().any(|q| q.starts_with("walk")), "{:?}", asked());
    }

    /// A table Marshell can't read as one tree is refused as one it can't follow: no root, two roots, two mounts with
    /// one id, two mounts at one place on one parent, a parent loop at a target.
    #[test]
    fn a_mount_table_that_isnt_one_tree_is_refused() {
        for answer in [
            // No mount at `/`.
            |_: &str, _: Instant| mountinfo(&["2 1 0:2 / /srv rw - ext4 /dev/sdd rw"]),
            // Two roots, neither on the other.
            |_: &str, _: Instant| {
                mountinfo(&[
                    "1 0 0:1 / / rw - ext4 /dev/sdc rw",
                    "2 0 0:2 / / rw - cifs //nas/root rw",
                ])
            },
            // Two mounts with one id.
            |_: &str, _: Instant| {
                mountinfo(&[
                    "1 0 0:1 / / rw - ext4 /dev/sdc rw",
                    "1 1 0:2 / /home rw - ext4 /dev/sdd rw",
                ])
            },
            // Two at `/home` on the root: which is on top can't be told.
            |_: &str, _: Instant| {
                mountinfo(&[
                    "1 0 0:1 / / rw - ext4 /dev/sdc rw",
                    "2 1 0:2 / /home rw - ext4 /dev/sdd rw",
                    "3 1 0:3 / /home rw - ext4 /dev/sde rw",
                ])
            },
            // A root made on itself.
            |_: &str, _: Instant| mountinfo(&["1 1 0:1 / / rw - ext4 /dev/sdc rw"]),
        ] {
            let odd = with_mounts(answer);
            assert_eq!(
                follow(&share("/home/me/abc-1.jsonl"), &odd, &always),
                refused(LinkRefusal::Other)
            );
        }
        // A share stacked over the root hides the whole disk.
        let stacked = with_mounts(|_, _| {
            mountinfo(&[
                "1 0 0:1 / / rw - ext4 /dev/sdc rw",
                "2 1 0:2 / / rw - cifs //nas/root rw",
            ])
        });
        assert_eq!(follow(&share("/home/me/abc-1.jsonl"), &stacked, &always), on_network());
    }

    /// Ruling 2 of issuecomment-7626500036 on #437: Marshell can't see what an overlay sits on, so a path on one is
    /// refused as a link it can't follow.
    #[test]
    fn an_overlay_is_not_the_distros_own_disk() {
        let overlay = with_mounts(|_, _| {
            mountinfo(&[
                "1 0 0:1 / / rw - overlay overlay rw,lowerdir=/a,upperdir=/b,workdir=/c",
                "2 1 0:2 / /home rw - ext4 /dev/sdd rw",
            ])
        });
        assert_eq!(
            follow(&share("/srv/abc-1.jsonl"), &overlay, &always),
            refused(LinkRefusal::Other)
        );
        // A disk mounted on the overlay is still reached through it.
        assert_eq!(
            follow(&share("/home/me/abc-1.jsonl"), &overlay, &always),
            refused(LinkRefusal::Other)
        );
    }

    /// The review's finding 5 on `c193962d`, under ruling 4 of issuecomment-7626500036 on #437: a name ending in `.` or
    /// a space reads as another in a Windows path (Windows drops them), so such a path is refused before it is read, on
    /// the distro's own disk and on a drive alike, as `link_target` refuses a link's target.
    #[test]
    fn a_name_windows_would_read_as_another_is_refused() {
        for linux in [
            "/home/me/x./abc-1.jsonl",
            "/home/me/x /abc-1.jsonl",
            "/mnt/c/x./abc-1.jsonl",
            "/mnt/c/x /abc-1.jsonl",
        ] {
            assert_eq!(
                follow(&share(linux), &links(), &always),
                refused(LinkRefusal::Other),
                "{linux}"
            );
        }
        assert!(!asked().iter().any(|q| q.starts_with("walk")), "{:?}", asked());
    }

    /// Ruling 4 of issuecomment-7626500036 on #437: the mount table is capped at 1 MiB. A longer answer is refused as one
    /// Marshell can't read; one just under is read.
    #[test]
    fn the_mount_table_is_capped_at_one_mib() {
        /// The usual disk and drives, with tmpfs mounts below `/run/x` up to `size` bytes, each line valid.
        fn padded(size: usize) -> String {
            let mut text = table(disk_and_drives()).unwrap();
            let mut id = 100;
            loop {
                let line = format!("{id} 1 0:{id} / /run/x/{id:0>40} rw - tmpfs tmpfs rw\n");
                if text.len() + line.len() > size {
                    break;
                }
                text.push_str(&line);
                id += 1;
            }
            text
        }
        let over = with_mounts(|_, _| {
            let mut text = padded(1 << 20);
            text.push_str("999999 1 0:9 / /run/y rw - tmpfs tmpfs rw\n");
            Ok(text)
        });
        assert_eq!(
            follow(&share("/home/me/work/abc-1.jsonl"), &over, &always),
            refused(LinkRefusal::Other)
        );
        let under = with_mounts(|_, _| Ok(padded(1 << 20)));
        let own = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&own, &under, &always), Ok(own));
    }
}
