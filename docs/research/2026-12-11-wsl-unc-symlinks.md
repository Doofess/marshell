# A Linux symlink in a WSL distro, seen from Windows through `\\wsl.localhost`; and OS error 64 versus 67

Date: 2026-12-11. Branch `research-wsl-unc-symlinks`, from `current-directory-400` (tip `6d61279f`). Ticket #437.
Builds on `2026-12-09-file-guard-link-probes.md` (same share, same result for `read_link`); this note adds the reparse tag, the raw `FSCTL` result, the dotfiles case, and the walk's branches.

## Answer

1. **Reparse point? Yes.** Opened with `FILE_FLAG_OPEN_REPARSE_POINT`, every Linux symlink (absolute, relative, to a directory, dangling, escaping) opens, with attributes `0x400` (`FILE_ATTRIBUTE_REPARSE_POINT` only, never the directory bit). `symlink_metadata().file_type().is_symlink()` is therefore true. **This PC.**
2. **Tag: `IO_REPARSE_TAG_LX_SYMLINK` = `0xA000001D`**, not `IO_REPARSE_TAG_SYMLINK` (`0xA000000C`). **This PC** (`GetFileInformationByHandleEx(FileAttributeTagInfo)`), and **documented** (MS-FSCC).
3. **Target text: not obtainable over the share.** `FSCTL_GET_REPARSE_POINT` on the open handle fails with OS error 1 (`ERROR_INVALID_FUNCTION`), `fsutil reparsepoint query` prints `Error 1: Incorrect function.`, and PowerShell's `Get-Item` shows `LinkType` and `Target` empty. So `std::fs::read_link` fails with os error 1 for both the absolute and the relative link. The target text (documented: UTF-8, layout version 2) exists only on the Linux side.
4. **A normal open does not follow it.** Following any of them fails with OS error 3 (`ERROR_PATH_NOT_FOUND`), and so does a path through a directory link (`...\claude-abs\settings.json`: os error 3, `NotFound`). No link target is ever reached from Windows, absolute or relative, so nothing can leave the share through one. (**This PC**; matches the Trail of Bits report that Windows cannot follow WSL-made LX symlinks.)
5. **Walk branches (`links_refused_with`, `files.rs`).** The walk's `read` closure calls `symlink_metadata` (Ok, is_symlink), then `read_link`, which returns `Err(os 1)`. `os 1` is not `NotFound`/`NotADirectory`, so the walk takes `Err(_) => return Some(LinkRefusal::Other)`, before `link_target_text` or `refused` ever see a target. Absolute and relative links both land there; a path under a link never gets further, because the walk stops at the link component. A dangling link, a link to a file, and a link out of the distro tree land there too. `LinkRefusal::Network` is impossible for these. A dotfiles `~/.claude -> /home/<user>/dotfiles/claude` opened through `\\wsl.localhost\<distro>\home\<user>\.claude\...` is therefore **refused as `Other`** today. Windows could not open it anyway (os 3), so refusing is not wrong, but it is the wrong *reason* to tell the user: the sentence for `Other` is about a link that can't be read, and the real fix is on the caller's side (see below).
6. **Error 64 versus 67 (this PC):** `\\wsl.localhost\<missing distro>\...` gives **67** (`ERROR_BAD_NET_NAME`); the older `\\wsl$\<missing distro>\...` gives **64** (`ERROR_NETNAME_DELETED`); a missing folder in a running distro gives 2; the bare `\\wsl.localhost` gives 161. Whether 64 is ever transient on `\\wsl.localhost` (distro or 9P server starting) was **not reproduced**; see below.

## What was run (this PC: Windows 11 Pro 10.0.26300, WSL distro `Ubuntu`, WSL2)

**Distro state, said as the brief requires:** `wsl -l -v` listed `Ubuntu` as **Stopped** (and `docker-desktop` Stopped) when I began; `wsl -l --running` printed "There are no running distributions". **I started `Ubuntu`**: the first read of `\\wsl.localhost\Ubuntu\tmp` (a directory listing, a cold start) brought it up and took 1497 ms, then a keeper script (`bash mk.sh`) held it for 150 s. I did not touch `docker-desktop`, and ran no `wsl --shutdown` or `--terminate`; Ubuntu stops by its own idle timer.

Probe folder: `/tmp/marshell-probe-<random>`, made and removed by the script, never anywhere near a home folder or `~/.claude`. Contents (a dotfiles layout in miniature):
- `dotfiles/claude/settings.json` (a file), `dotfiles/claude/s-rel -> settings.json`
- `home/claude-abs -> <probe>/dotfiles/claude` (absolute, to a directory)
- `home/claude-rel -> ../dotfiles/claude` (relative, to a directory)
- `home/dangling -> /nonexistent`, `home/escape -> ../../../../etc`

Probe: a PowerShell script with a small `Add-Type` C# P/Invoke (scratch folder `<tmp>\marshell-scout\wsl-unc-symlinks\`, outside any repo): `CreateFileW` with `FILE_FLAG_BACKUP_SEMANTICS` (+ `FILE_FLAG_OPEN_REPARSE_POINT` for the first line of each pair), then `GetFileInformationByHandleEx(FileAttributeTagInfo)` and `DeviceIoControl(FSCTL_GET_REPARSE_POINT)`. Output (trimmed; `tag` is the reparse tag from the tag-info call):

| path under the probe | open with `OPEN_REPARSE_POINT` | normal open | `FSCTL_GET_REPARSE_POINT` | `Get-Item -Force` |
|---|---|---|---|---|
| `dotfiles\claude\settings.json` (plain file) | ok, attrs `0x80`, tag `0x00000000` | ok, same | err 1 | Attr Normal |
| `dotfiles\claude\s-rel` (relative, file) | ok, attrs `0x400`, tag `0xa000001d` | **err 3** | err 1 | Attr ReparsePoint, LinkType and Target empty |
| `home\claude-abs` (absolute, dir) | ok, attrs `0x400`, tag `0xa000001d` | **err 3** | err 1 | same |
| `home\claude-rel` (relative, dir) | ok, attrs `0x400`, tag `0xa000001d` | **err 3** | err 1 | same |
| `home\dangling` | ok, `0x400`, `0xa000001d` | err 3 | err 1 | same |
| `home\escape` (relative, out of tree) | ok, `0x400`, `0xa000001d` | err 3 | err 1 | same |
| `home\claude-abs\settings.json` | err 3 | err 3 | - | "Cannot find path" |
| `home\claude-rel\settings.json` | err 3 | err 3 | - | "Cannot find path" |

`fsutil reparsepoint query '\\wsl.localhost\Ubuntu\tmp\<probe>\home\claude-abs'` printed `Error 1: Incorrect function.`

Not run this time: a Rust `symlink_metadata`/`read_link` call. The earlier note ran them on this PC (rustc 1.98.1) on the same share and got `is_symlink` true and `read_link` os error 1 for `rel`, `abs`, `dlink`, `adlink`, `dangling`; this note's `FSCTL` result (the call `read_link` makes) is the same error, so I did not repeat it.

Cleanup: the script's own `rm` had not yet run when I looked (its 150 s `sleep` was still going), so I removed by literal name, `rm -rf /tmp/marshell-probe-<random> /tmp/marshell-probe-<random>.name` (the first try through Git Bash's path rewriting did nothing; the second, inside `bash -c`, worked). Then `ls -d /tmp/marshell*` printed `No such file or directory`. Nothing else in the distro was touched.

## Documented

- `IO_REPARSE_TAG_LX_SYMLINK` is `0xA000001D`, "Used by the Windows Subsystem for Linux (WSL) to represent a UNIX symbolic link"; `IO_REPARSE_TAG_SYMLINK` is `0xA000000C`. https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fscc/c8e77b37-3909-4fe6-a4ea-2b9d423b1ee4 (updated 2025-11-21). It is a name-surrogate-style link tag (`0xA...`), owned by Microsoft.
- Its data: `Version` (4 bytes, "MUST be set to 2") then `Target`, "an array of 8-byte characters" (UTF-8), no flags and no relative bit. https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fscc/68337353-9153-4ee1-ac6b-419839c3b7ad. So even where Windows did read it, absolute versus relative would be told only by whether the text starts with `/`.
- Windows does not follow LX symlinks: Trail of Bits found `NtCreateFile` "fails with an `STATUS_IO_REPARSE_TAG_NOT_HANDLED` error" and that Windows "couldn't follow any symlinks created by WSL"; the target is not readable from Windows. https://blog.trailofbits.com/2024/02/12/why-windows-cant-follow-wsl-symlinks/ (2024-02-12; about the filesystem in general, it does not mention `\\wsl$`). This PC's os error 3 on the follow is how the `\\wsl.localhost` redirector surfaces the same refusal.

## Error 64 and 67

**This PC**, `GetFileAttributesW`, with the call's elapsed time:

| path | result |
|---|---|
| `\\wsl.localhost\NoSuchDistro\tmp` | error 67, 3 ms |
| `\\wsl.localhost\NoSuchDistro` | error 67, 2 ms |
| `\\wsl.localhost\Ubuntu\no-such-folder-xyz` (running) | error 2, 0 ms |
| `\\wsl$\NoSuchDistro\tmp` | **error 64**, 3 ms |
| `\\wsl.localhost` | error 161 (`ERROR_BAD_PATHNAME`), 0 ms |
| `\\nosuchhost-marshell-probe\share` (a plain SMB name) | error 53 (`ERROR_BAD_NETPATH`), 1321 ms |

Reading: on this build the `\\wsl.localhost` provider answers an unknown distro with 67, so a distro that is not registered is "bad net name", not 64. Error 64 appeared for the old `\\wsl$` alias on a name that is not a distro. A **stopped but installed** distro is not an error at all: the first access starts it (1497 ms, listing succeeded), so a Windows caller that waits gets a normal answer rather than 64 or 67.

**Not found:** a documented rule for when `\\wsl.localhost` gives 64, and any case of 64 being transient while the distro or the 9P server is starting. I searched Microsoft Learn (WSL troubleshooting page, Q&A threads on "specified network name is no longer available") and the microsoft/WSL issues (queries `ERROR_NETNAME_DELETED`, `error 64`, "network name is no longer available"); the hits were about a distro that failed to start, VPN or networking, or Explorer unable to open the share, with no statement of the code. A Japanese write-up (dev.classmethod.jp, 2026) describes `\\wsl.localhost\Ubuntu` failing while `\\wsl$\Ubuntu` still worked and says to restart, so the share can go bad when the WSL service is unhealthy. 64 meaning "the connection to the 9P server went away" (the Windows generic meaning of `ERROR_NETNAME_DELETED`: a network name is no longer available, as when a session drops) is **inferred**, not shown. I did not stop the distro to test a restart: Ubuntu was stopped by me only through idle, and a shutdown would have ended other sessions.

## What this means for the #437 walk (`resume_session`, `files.rs`)

Read: `resume_session` (`sessions.rs` ~1440) at tip `6d61279f` does not walk links: it calls `sidecar_allowed_in(...)` and `Path::is_file()` on the transcript path. (So the walk is the change #437 adds.) `link_refusal`/`links_refused` (`files.rs` ~491) reads each component with `symlink_metadata` and, for a symlink, `read_link`.

- A transcript under a plain WSL path (no link): `symlink_metadata` Ok, not a symlink: `None`; not refused. Fine.
- A transcript path through a dotfiles link (`~/.claude -> .../dotfiles/claude`, absolute or relative), as seen from Windows: the walk reaches the link component, `read_link` = os 1, `Err(_) => Some(LinkRefusal::Other)`. **Refused as `Other`.** `is_file()` on that path would be false anyway (os 3), so Resume would have found no transcript even without the walk: a `Resume::Fresh` or `NO_CONVERSATION` outcome today, not a crash.
- The hazard for #437 is therefore not a link that points to a network, but the walk's `Other` on an unreadable link on `\\wsl.localhost\<installed distro>`: it can turn "Windows can't see this file" into a refusal message. If WSL Resume should work for dotfiles users, Marshell cannot read the transcript through `\\wsl.localhost\<distro>\home\<user>\.claude\...` at all, because Windows cannot follow the link. The path has to be resolved Linux-side (for instance the distro's `readlink -f`, run in the distro, then the resolved `/home/<user>/dotfiles/claude/...` read over the share), or the user told once that the folder is a Linux link. This is a design point for the lead, not tested here.
- For the guard: an os 1 from `read_link` on a path that is under `\\wsl.localhost\<installed distro>\` and whose `symlink_metadata` is a symlink can be classified as a "Linux link, unreadable and not followable": not network, so not `Network`. Whether it should stay `Other` (a fixed sentence) or get its own is the lead's choice; the evidence says nothing can escape the share through it.

## Unknown

- Error 64 on `\\wsl.localhost`, and whether it is transient at distro or 9P start: not reproduced, not documented.
- Other WSL versions or builds (this is one PC); a link on `/mnt/c` (drvfs) or other mounts under the share: not probed.
- Whether any build of `p9rdr` returns the LX target through `FSCTL_GET_REPARSE_POINT`; this PC's does not.
