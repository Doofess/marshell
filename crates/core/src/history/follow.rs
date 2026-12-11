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
    /// What `findmnt -n -o FSTYPE --target <path>` printed in the distro; None when it failed or was too slow.
    pub fstype: fn(&str, &str) -> Option<String>,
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
            fstype: fstype_in,
        },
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

fn fstype_in(distro: &str, path: &str) -> Option<String> {
    ask_distro(distro, &["findmnt", "-n", "-o", "FSTYPE", "--target", path])
}

/// The most Linux links one path may pass through. Reason: each costs two `wsl.exe` runs, and `readlink -f` already
/// resolves a whole chain, so a second one on the way is rare and a ninth is a loop.
const MAX_LINUX_LINKS: usize = 8;

/// The mount types a distro reaches over the network: CIFS/SMB, NFS and sshfs (ruling 5).
const NETWORK_MOUNTS: [&str; 5] = ["cifs", "smb3", "nfs", "nfs4", "fuse.sshfs"];

/// The path `path` leads to once each Linux link on its way is followed, or why it can't be. The file guard checks it
/// first (`links.walk`); a Linux link it stops at is followed only when `may_ask` lets its distro be asked, and is
/// otherwise the refusal itself, for the caller to act on. Asked, the distro must be installed (the list's own
/// spelling goes to `wsl.exe`, never the path's), says where the link leads (`readlink -f`) and what is mounted there
/// (`findmnt`):
/// - a network mount refuses as `Network`;
/// - under `/mnt/<drive>`, the Windows path behind it goes on: a mapped network drive refuses as `Network`, and the
///   guard checks the rest;
/// - anywhere else in the distro, the guard checks the path again under `\\wsl.localhost\<distro>`.
///
/// A distro that isn't installed, a `wsl.exe` that fails, is too slow or answers oddly, and a chain past
/// `MAX_LINUX_LINKS` refuse as `Other`. Blocking.
pub(crate) fn follow(path: &Path, links: &Links, may_ask: &dyn Fn(&str) -> bool) -> Result<PathBuf, LinkRefusal> {
    let mut current = path.to_path_buf();
    let mut hops = 0;
    loop {
        let (distro, link) = match (links.walk)(&current) {
            None => return Ok(current),
            Some(LinkRefusal::LinuxLink { distro, path }) => (distro, path),
            Some(other) => return Err(other),
        };
        if !may_ask(&distro) {
            return Err(LinkRefusal::LinuxLink { distro, path: link });
        }
        hops += 1;
        if hops > MAX_LINUX_LINKS {
            return Err(LinkRefusal::Other);
        }
        current = hop(&current, &distro, &link, links)?;
    }
}

/// `current` with the Linux link `link` on its way replaced by where its distro says it leads, as a Windows path.
fn hop(current: &Path, distro: &str, link: &str, links: &Links) -> Result<PathBuf, LinkRefusal> {
    // The installed list's own spelling goes to `-d`: the path's text never reaches `wsl.exe`'s options.
    let installed = (links.ask.installed)();
    let distro = installed
        .iter()
        .find(|name| name.eq_ignore_ascii_case(distro))
        .ok_or(LinkRefusal::Other)?;
    // What follows the link on the way, as the distro names it.
    let linux = crate::wsl::share_to_linux(current).ok_or(LinkRefusal::Other)?;
    let rest = linux
        .strip_prefix(link)
        .filter(|rest| rest.is_empty() || rest.starts_with('/'))
        .ok_or(LinkRefusal::Other)?;
    let target = (links.ask.readlink)(distro, link)
        .as_deref()
        .and_then(one_linux_path)
        .ok_or(LinkRefusal::Other)?;
    // Asked before the target is followed, and before `/mnt/<drive>` is mapped: a CIFS mount may sit at `/mnt/n`.
    let mount = (links.ask.fstype)(distro, &target)
        .as_deref()
        .and_then(one_word)
        .ok_or(LinkRefusal::Other)?;
    if NETWORK_MOUNTS.contains(&mount.as_str()) {
        return Err(LinkRefusal::Network);
    }
    let followed = format!("{}{rest}", target.trim_end_matches('/'));
    let windows = crate::wsl::to_windows(distro, &followed).ok_or(LinkRefusal::Other)?;
    let text = windows.to_str().ok_or(LinkRefusal::Other)?;
    let bytes = text.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        if (links.drive_is_remote)(bytes[0].to_ascii_uppercase() as char) {
            return Err(LinkRefusal::Network);
        }
        // A reserved name (`C:\x\CON`) would open a device.
        if crate::server::refused(text) {
            return Err(LinkRefusal::Other);
        }
    }
    Ok(windows)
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

/// The one word `answer` holds, a trailing line end aside. None for none or more.
fn one_word(answer: &str) -> Option<String> {
    let word = answer.trim_end_matches(['\n', '\r']);
    (!word.is_empty() && !word.chars().any(|c| c.is_whitespace() || c.is_control())).then(|| word.to_string())
}

/// A fake WSL distro for the crate's tests of what follows a transcript path: `NoSuchDistro6k`, a name no real distro
/// has, in which each `/home/<user>/.claude` is a Linux link (a dotfiles `~/.claude`) to the local folder `link_to`
/// names, seen through `/mnt/<drive>`. The fake guard stops at such a link and passes every other path to the real
/// walk, which never sees the distro's share. Each test takes its own user, so tests that run at once don't share one.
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

    /// The fake distro, which answers.
    pub(crate) fn links() -> Links {
        Links {
            walk,
            drive_is_remote: |_| false,
            ask: DistroAsk {
                installed: || vec![DISTRO.into()],
                readlink,
                fstype: |_, _| Some("ext4\n".into()),
            },
        }
    }

    /// The fake distro, for a test that it is never asked: asking it panics.
    pub(crate) fn never_asked() -> Links {
        Links {
            ask: DistroAsk {
                installed: || panic!("the distro was asked"),
                readlink: |_, _| panic!("the distro was asked"),
                fstype: |_, _| panic!("the distro was asked"),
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

    fn fstype(distro: &str, path: &str) -> Option<String> {
        ask(format!("findmnt {distro} {path}"));
        Some(if path == "/srv/nas" { "cifs\n" } else { "ext4\n" }.into())
    }

    fn fake_ask() -> DistroAsk {
        DistroAsk {
            installed,
            readlink,
            fstype,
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

    #[test]
    fn a_dotfiles_link_inside_the_distro_is_followed_under_its_share() {
        let got = follow(&share("/home/me/.claude/projects/p/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, Ok(share("/home/me/dotfiles/claude/projects/p/abc-1.jsonl")));
        // The installed list's spelling goes to `-d`, never the path's, and the mount is asked before it is followed.
        assert_eq!(
            asked(),
            [
                "readlink Ubuntu /home/me/.claude",
                "findmnt Ubuntu /home/me/dotfiles/claude"
            ]
        );
    }

    #[test]
    fn a_path_with_no_linux_link_asks_nothing() {
        let plain = share("/home/me/work/abc-1.jsonl");
        assert_eq!(follow(&plain, &links(), &always), Ok(plain));
        let local = PathBuf::from(r"C:\Users\me\.claude\projects\abc-1.jsonl");
        assert_eq!(follow(&local, &links(), &always), Ok(local));
        assert!(asked().is_empty(), "{:?}", asked());
    }

    #[test]
    fn a_distro_that_may_not_be_asked_is_never_asked_and_the_link_is_the_answer() {
        let got = follow(&share("/home/me/.claude/abc-1.jsonl"), &links(), &|_| false);
        assert_eq!(
            got,
            Err(LinkRefusal::LinuxLink {
                distro: "ubuntu".into(),
                path: "/home/me/.claude".into()
            })
        );
        assert!(asked().is_empty(), "{:?}", asked());
    }

    #[test]
    fn a_distro_that_isnt_installed_is_refused_unasked() {
        let mut none = links();
        none.ask.installed = Vec::new;
        let got = follow(&share("/home/me/.claude/abc-1.jsonl"), &none, &always);
        assert_eq!(got, Err(LinkRefusal::Other));
        assert!(asked().is_empty(), "{:?}", asked());
    }

    #[test]
    fn a_network_mount_inside_the_distro_is_a_network_location() {
        let got = follow(&share("/home/me/nas/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, Err(LinkRefusal::Network));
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
            Err(LinkRefusal::Network)
        );
        // A mapped network drive is a network location.
        let mut mapped = links();
        mapped.drive_is_remote = z_is_mapped;
        assert_eq!(
            follow(&share("/home/me/z/abc-1.jsonl"), &mapped, &always),
            Err(LinkRefusal::Network)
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
                Err(LinkRefusal::Other),
                "{linux}"
            );
        }
        let mut no_mount = links();
        no_mount.ask.fstype = |_, _| None;
        assert_eq!(
            follow(&share("/home/me/.claude/abc-1.jsonl"), &no_mount, &always),
            Err(LinkRefusal::Other)
        );
        let mut two_words = links();
        two_words.ask.fstype = |_, _| Some("ext4 extra\n".into());
        assert_eq!(
            follow(&share("/home/me/.claude/abc-1.jsonl"), &two_words, &always),
            Err(LinkRefusal::Other)
        );
    }

    #[test]
    fn a_loop_of_linux_links_stops_at_the_cap() {
        let got = follow(&share("/home/me/loop/abc-1.jsonl"), &links(), &always);
        assert_eq!(got, Err(LinkRefusal::Other));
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
            assert_eq!(follow(Path::new(r"C:\x\abc-1.jsonl"), &refusing, &always), Err(why));
        }
    }
}
