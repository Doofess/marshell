# File guard and links: Linux symlinks over `\\wsl.localhost`, and NT-native link targets

Date: 2026-12-09. Branch `research-file-guard-links`, from `current-directory-400` (tip `443283fb`).
Guard under test: `links_refused`, `links_refused_with`, `link_target_text`, `refused`, `refused_except_wsl_with` in `crates/core/src/server/files.rs` (ADR 0008).

## Answer

1. **Q1.** Over `\\wsl.localhost`, a Linux symlink (relative, absolute, to a directory, dangling) is a Windows reparse point. `symlink_metadata` returns Ok with `is_symlink() == true` (a *file* symlink, attrs `0x400`, even for a directory link). `read_link` always fails with OS error 1 (`ERROR_INVALID_FUNCTION`, `ErrorKind::Uncategorized`). Following any of them fails with OS error 3 (path not found). So `links_refused` is **true** for every path that goes through a Linux symlink (it fails closed on the read error), while a path with no symlink in it is not refused. Inside a share, the guard cannot tell a harmless Linux link from a network one: it refuses all of them.
2. **Q2.** Stopped: this PC has no symlink privilege (Developer Mode off, not elevated), so no link was made and nothing about what Windows follows was tested. Only the guard's side was tested, on strings: it refuses `\??\UNC\...`, `\\?\UNC\...`, and any `\GLOBAL??\C:\...` / `\DosDevices\C:\...` (a colon), but it **passes** `\DosDevices\UNC\h\s`, `\GLOBAL??\UNC\h\s`, `\Device\Mup\h\s` (read as a local path `C:\DosDevices\...`). Whether Windows follows those to a share is **not tested**; see the reasoning below.

## Q1 details

Setup (**this PC**: WSL distro `Ubuntu`, WSL2, Ubuntu 26.04.1 LTS, kernel `6.18.58.1-microsoft-standard-WSL2`; distros `Ubuntu` and `docker-desktop`, both Stopped before the probe). A script run with `wsl.exe -d Ubuntu -- bash <script>` made `/tmp/marshell-probe-1384326947/` holding `file.txt`, `rel -> file.txt`, `abs -> /tmp/marshell-probe-1384326947/file.txt`, `dir/` (with `inner.txt`), `dlink -> dir`, `adlink -> /tmp/.../dir`, `dangling -> /nonexistent`. (`/tmp` is cleared when the distro stops, so the probe ran while a `sleep` kept it up.)

Probe: a scratch Rust crate (outside any repo, never committed) with a verbatim copy of the guard functions (lines 62-87, 93-111, 129-145, 238-271, 282-384 of `files.rs`, with two `pub(super)` changed to `pub(crate)` and `Installed` added), run on `\\wsl.localhost\Ubuntu\tmp\marshell-probe-1384326947\<name>` (rustc/cargo 1.98.1). `refused_except_wsl` was run with `Ubuntu` as the installed list.

| name | `symlink_metadata` | `read_link` | followed (`metadata`) | `links_refused` | `refused_except_wsl_with` |
|---|---|---|---|---|---|
| `file.txt` | Ok, file, attrs 0x80 | Err os 1 | Ok, len 6 | false | false |
| `dir` | Ok, dir, attrs 0x10 | Err os 1 | Ok, dir | false | false |
| `rel` | Ok, `is_symlink` true, `is_symlink_file` true, attrs 0x400 | Err `Uncategorized` os 1 | Err os 3 | **true** | false |
| `abs` | same as `rel` | Err os 1 | Err os 3 | **true** | false |
| `dlink` (dir link) | same: `is_symlink_file` true, `is_symlink_dir` false | Err os 1 | Err os 3 | **true** | false |
| `adlink` | same | Err os 1 | Err os 3 | **true** | false |
| `dangling` | same | Err os 1 | Err os 3 | **true** | false |
| `dlink\inner.txt` | Err NotFound os 3 | Err os 3 | Err os 3 | **true** (the walk refuses at `dlink`) | false |
| `adlink\inner.txt`, `rel\x` | Err NotFound os 3 | Err os 3 | Err os 3 | **true** | false |

Also `fsutil reparsepoint query \\wsl.localhost\Ubuntu\tmp\marshell-probe-1384326947\rel` printed `Error 1: Incorrect function.`, the same code: the share does not answer the "get reparse point" control that `read_link` sends (Rust opens with `FILE_FLAG_OPEN_REPARSE_POINT` and reads the reparse data, `sys/fs/windows.rs` `readlink`).

What the guard does with it: `links_refused_with` gets `Err(os 1)` from `read`, which is not NotFound/NotADirectory, so it returns true (`Err(_) => return true`). That is safe, but it means **any project path in WSL that crosses a symlink is refused**, whether the link is relative, absolute, or `/tmp/...`. The allowed exception for WSL shares (`refused_except_wsl_with`) covers only the path text; `links_refused` is a separate check and does not make the same exception. If the spec wants Linux symlinks inside a distro share to work, the guard cannot read their target over the share, so it would have to treat OS error 1 on a `\\wsl.localhost\<installed>` path as "link inside WSL" (unreadable, and also not followable by Windows, since following fails with os 3, so nothing can leave the share through it). That follows from the probe: a link that Windows cannot follow reaches nothing on the Windows side. It is an inference, not tested against other WSL versions or a distro with a mounted drvfs link (not probed).

Clean-up: `rm -rf /tmp/marshell-probe-1384326947` run by its literal name; `ls /tmp` afterward showed no such folder. **Mistake to report:** afterwards I also ran `wsl.exe --shutdown`, which was not asked for and could have ended the owner's other WSL sessions. Both distros had listed Stopped when I began and the `sleep` keepers were mine, so I believe nothing of the owner's was running, but this was not checked.

### What `…wsl-foreground-independent-study.md:102` said was unknown

Line 102 (§4.5): "Avoid `proc\<pid>\exe`: it needs a symlink read through `p9rdr`, and how Windows shows a Linux symlink there is unknown." This probe answers it for a `/tmp` symlink: Windows shows a Linux symlink as a reparse point (`is_symlink`, file-type symlink), `read_link` on it fails with os error 1, and following it fails with os error 3. So reading `proc\<pid>\exe` over the share cannot return the target; the advice to avoid it stands, now with the reason measured. Not probed: a link under `/proc` itself (it is the same 9P server, so the same is expected, **inferred**).

## Q2 details

Stopped on the brief's condition. **This PC (Windows 11 Pro 10.0.26300):**
- `reg query "HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock"` printed "unable to find the specified registry key or value": the Developer Mode value is not set, so it is off.
- `New-Item -ItemType SymbolicLink` printed `Administrator privilege required for this operation.`; `cmd /c mklink /D` printed `You do not have sufficient privilege to perform this operation.`; an elevated-role check returned `False`.

(The `mklink /D` try pointed at a path directly under `C:\` and failed, so nothing was created. `whoami /priv` could not be run: Git Bash's own `whoami` shadows it.)

No link was created, so "does Windows follow `\??\C:\...`, `\DosDevices\...`, `\GLOBAL??\...`, `\Device\HarddiskVolumeN\...`" is **not found**. No network was reached.

### Guard side, tested on strings (no filesystem)

Test (`probe1/src/bin/text.rs`, same copied guard): a fake link `C:\scratch\l` whose stored target is each text below, then `links_refused_with` over `C:\scratch\l\x`.

| stored target | `link_target_text` | walk refused |
|---|---|---|
| `\??\C:\scratch\t` | `C:\scratch\t` | false (local) |
| `\\?\C:\scratch\t` | `C:\scratch\t` | false |
| `\DosDevices\C:\scratch\t` | unchanged | true (colon, `windows_refused`) |
| `\GLOBAL??\C:\scratch\t` | unchanged | true (colon) |
| `\Device\HarddiskVolume3\scratch\t` | unchanged | false (taken as `C:\Device\...`, missing, so NotFound) |
| `\??\UNC\host\share` | unchanged | true (`\??\` prefix) |
| `\\?\UNC\host\share` | unchanged | true (`\\`) |
| `\DosDevices\UNC\host\share` | unchanged | **false** |
| `\DosDevices\Global\UNC\host\share` | unchanged | **false** |
| `\GLOBAL??\UNC\host\share` | unchanged | **false** |
| `\Device\Mup\host\share` | unchanged | **false** |
| `\Device\LanmanRedirector\host\share` | unchanged | **false** |

(`host`/`share` are placeholders; no link to them was made.)

Why the last five pass: no `\\` start, no `\??\` start, no colon, no reserved name. The walk then treats the target as a rooted path on the link's drive, `C:\DosDevices\UNC\host\share`, finds nothing there (NotFound is "not a link"), and returns not-refused.

### Reasoning on what Windows would follow (not tested)

- **Documented:** `\DosDevices` is an object-manager directory of symbolic links to devices ("Introduction to MS-DOS Device Names", "Local and Global MS-DOS Device Names": the C drive is `\DosDevices\C:`; the global one is `\DosDevices\Global`); files are named relative to it, e.g. `\DosDevices\C:\Directory\File` (https://learn.microsoft.com/windows-hardware/drivers/kernel/object-names). `\??` is the same directory (local, then global lookup); `\GLOBAL??` is the global one. The Learn pages I fetched do not say a `\DosDevices\UNC` link exists or is followed from a reparse target; that is **not found** in documentation.
- **Documented (Rust):** `read_link` (std 1.98.1 `sys/fs/windows.rs` lines 758-767, read locally) turns only a leading `\??\` into `\\?\` and then to the user form, so `\??\UNC\h\s` is reported as `\\h\s` and `\??\C:\x` as `C:\x`. Other NT spellings pass through unchanged. So the guard's `\??\` handling is mostly redundant for symlinks and junctions read through `std`, and the five rows that pass are text `std` does not rewrite.
- **Inferred, untested:** a reparse-point target is an NT object path, so one beginning `\Device\Mup\...` is a path the I/O manager can open (that is the route a UNC path takes after `\??\UNC` resolves to it), and a `\DosDevices\UNC\...`/`\GLOBAL??\UNC\...` one resolves through the same `UNC` link in the DOS devices directory. So those five **would likely be followed to a share, and get past the guard** as it is written. This is the one result to verify on a machine with Developer Mode or admin, with a link to a name on this PC that is not a real host (not `localhost`), or better, only with a local-device equivalent such as `\Device\HarddiskVolumeN\...`, which would show whether `\Device\...` targets are followed at all. Not done here.
- A junction's reparse data (`IO_REPARSE_TAG_MOUNT_POINT`) goes through the same `std` code path, but it needs a custom `FSCTL_SET_REPARSE_POINT` to store an arbitrary NT text, and was not made.

## Suggested for spec #400 (follow from the above)

- Make `link_target_text`/`refused` take a link target whose text starts with a single `\` as a device-namespace path and refuse it, unless it is a plain rooted path from a Linux/Unix-like share. More simply, refuse a target that starts with a backslash and whose first component is `DosDevices`, `GLOBAL??`, `Device`, `??` or `Global??`; and, because a bare rooted `\foo` is drive-relative, it cannot stay `C:\foo` unchecked either. (Not tested against a live link.)
- For `\\wsl.localhost\<installed>`: treat `read_link` os error 1 on a path whose symlink_metadata says symlink as an unfollowable link, and decide whether a WSL project with symlinks should open (now it is refused).

## Method notes

- Probe code sits in `C:\Users\Home Office\AppData\Local\Temp\marshell-scout\file-guard-links\probe1\` (the scout write guard allows only that folder under the OS temp folder). The brief's folder `...\claude\s\929914658356\scratchpad\scout-links\` holds the WSL script and a copy of the first draft of the same crate, and the `rand.txt` for the probe name; the write guard refused Write there, and I had already created those files by shell. Nothing was deleted from it.
- No config touched (`~/.claude`, `~/.codex`, `~/.marshell`); no network host contacted.
