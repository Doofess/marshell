# Which Windows link targets the file guard may allow (#441)

Date: 2026-12-09. Read-only research for issue #441 (parent #400, owner's ruling 3 on #437). Read against `origin/main` at `85c3a77` (`crates/core/src/server/files.rs`: `refused`, `link_target_text`, `links_refused_with`, `links_refused`) and the scout note `docs/research/2026-12-09-file-guard-link-probes.md` on `research-file-guard-links`. No link was made and no host was contacted.

Every claim is tagged:
- **[V]** verified, with the source named beside it;
- **[S]** from a secondary expert source (reverse engineering, not Microsoft documentation);
- **[I]** inferred, not documented or tested. The guard's design must not depend on an [I] claim being true; every recommendation below fails closed if it is wrong.

## Answer in short

1. **Yes, a symbolic link whose stored target is any NT path to the network is followed, and following it connects and authenticates.**
   - **What this covers:** `\DosDevices\UNC\h\s`, `\GLOBAL??\UNC\h\s`, `\Device\Mup\h\s`, `\Device\LanmanRedirector\h\s` and `\??\GLOBALROOT\Device\Mup\h\s` all name the same thing as `\\h\s`. The I/O manager follows such a symbolic link on the default "local to remote" policy, MUP sends the name to the SMB redirector, and the redirector connects and authenticates with the user's credentials (NTLM where Kerberos doesn't apply). [V] for each link in that chain except the first hop of `\DosDevices`, which is [I]. See Q1.
   - **Junctions are different:** a junction (mount point) to a network device is, by the best evidence, *not* followed. The kernel only lets a mount point land on a disk, CD-ROM, virtual-disk or tape device [S], and Microsoft documents that junctions can't reference network volumes [V]. The guard should still refuse it, since that evidence is not Microsoft's own.
2. **The guard sees text after Rust's `read_link`, which rewrites only a leading `\??\`.** So the forms that slip through today are exactly the targets whose text starts with a single `\` (not `\??\`). Every `\\`-form, including the ones Rust produces from `\??\GLOBALROOT\…`, `\??\Volume{…}\…` and `\??\UNC\…`, is already refused. [V] from Rust std source.
3. **The minimal allow-list** is (a) a drive-absolute path `X:\…` or `X:/…` and (b) a relative path, meaning one that doesn't start with `\`, `/` or a drive letter. Both still pass through `refused` for colons, reserved names and NUL. Everything else is refused, an empty target included. A volume GUID path is local [V/I] but refused today; allowing it is optional (see "Volume GUID paths").
4. **The new rules must be Windows-only** (`cfg(windows)`), because `links_refused` also runs on Linux and macOS, where `/x` is an ordinary absolute target and `\` is an ordinary filename character.

## What the guard actually receives

`links_refused` reads each link with `std::fs::read_link`. What it gets back on Windows is this:

- **The link types it reads:** a symbolic link (`IO_REPARSE_TAG_SYMLINK`) and a junction (`IO_REPARSE_TAG_MOUNT_POINT`). Any other tag errors with "Unsupported reparse point type", and the guard refuses on that error. A junction is always treated as absolute. [V] Rust std `library/std/src/sys/fs/windows.rs`, `File::readlink`.
- **What it returns:** the reparse buffer's *SubstituteName*, never the PrintName. [V] same source. The MS-FSCC symbolic-link buffer defines SubstituteName as "a pathname identifying the target", with a flag that says whether it is a full path or relative to the link's folder [V] (MS-FSCC 2.1.2.4).
- **How it rewrites the text:** only when the target is absolute *and* begins with `\??\`. It then turns `\??\` into `\\?\` and calls `from_wide_to_user_path` [V], which does this [V] (Rust std `library/std/src/sys/args/windows.rs`):
  - `\\?\X:\…` becomes `X:\…`, for any letter, only when the path fits in 260 code units and `GetFullPathNameW` gives the same text back. Otherwise the text stays `\\?\X:\…`.
  - `\\?\UNC\…` becomes `\\…`. The match is case-sensitive: `\\?\unc\…` stays verbatim.
  - Everything else is left as `\\?\…`. That includes `\\?\Volume{…}\…` and `\\?\GLOBALROOT\…`.
- **Every other target text comes back byte for byte:** a relative target, or an absolute one that doesn't start with `\??\` (`\DosDevices\…`, `\GLOBAL??\…`, `\Device\…`). [V]
- **The relative flag is lost:** `read_link` doesn't return it. The guard can't tell a relative target `\foo` from an absolute NT path `\Device\Mup\h\s` by the text alone. [V] (the return type is a bare `PathBuf`)

The guard's own probe confirms the hole on strings: `\DosDevices\UNC\h\s`, `\DosDevices\Global\UNC\h\s`, `\GLOBAL??\UNC\h\s`, `\Device\Mup\h\s` and `\Device\LanmanRedirector\h\s` all pass, because the walk treats them as rooted paths on the link's drive (`C:\Device\Mup\…`), finds nothing there and moves on (scout note, Q2 table).

## Q1. Does Windows follow each form, and does it reach the network?

### The shared chain

1. **The I/O manager follows an ordinary open through a symbolic link.** When `CreateFile` opens an existing file that is a symbolic link without `FILE_FLAG_OPEN_REPARSE_POINT`, "the handle returned is a handle to the target". [V] "Symbolic Link Effects on File Systems Functions", learn.microsoft.com/windows/win32/fileio/symbolic-link-effects-on-file-systems-functions
2. **An absolute target is an NT object-manager path, parsed from the object-manager root.**
   - The NT namespace "begins at the root, recognisable by `\`", and `Global??` is where the Win32 namespace lives. [V] "Naming Files, Paths, and Namespaces", learn.microsoft.com/windows/win32/fileio/naming-a-file
   - A path is handed to the object manager in its `\??\C:\…` form. [V] J. Kuhne (Microsoft), "DOS to NT: A Path's Journey", learn.microsoft.com/archive/blogs/jeremykuhne/dos-to-nt-a-paths-journey
   - That the I/O manager re-parses a symlink's absolute SubstituteName from the root, so any absolute NT name works as a target, is [S]. Forshaw's "A Link to the Past" (2015) shows the reparse in `IopParseDevice` and uses object-manager directories such as `\RPC Control` as link targets. It is also the standard reading of MS-FSCC's "full path name" flag value.
3. **The lookup order for `\??` and `\DosDevices`:** a name is looked up first in the caller's logon-session (local) DOS devices directory, then in the global one, and "the local name shadows the global name". [V] "Local and Global MS-DOS Device Names", learn.microsoft.com/windows-hardware/drivers/kernel/local-and-global-ms-dos-device-names. The C drive is named `\DosDevices\C:`. [V] "Introduction to MS-DOS Device Names". That `\DosDevices` is itself an object-manager symbolic link to `\??` is [I]: it is visible in WinObj, but no Learn page says so.
4. **The `UNC` link:** the DOS device namespace holds "a specific link for UNCs called, not surprisingly, 'UNC'". [V] Kuhne, "Path format overview". Kuhne lists `\\?\UNC\Server\Share\…` and `\\?\GLOBALROOT\Device\Mup\…` among the equivalent spellings of one path [V] ("DOS to NT"). That `UNC` points at `\Device\Mup` is [I], though it is consistent with both pages.
5. **What `GLOBALROOT` is:** a symlink in `Global??` that makes "the path that follows look at the root of the system object manager rather than a session-dependent path". [V] "Naming Files, Paths, and Namespaces"
6. **What MUP does with the name:** MUP "channels all remote file system accesses using a UNC name to a network redirector". It resolves a prefix by asking, in order, the TS client (RDPNP), the SMB redirector (LanmanWorkstation) and the WebDAV redirector (WebClient), and stops at the first to claim it. Mapped network drives also go through MUP. [V] "Support for UNC Naming and MUP", learn.microsoft.com/windows-hardware/drivers/ifs/support-for-unc-naming-and-mup
7. **Redirector device names:**
   - "An IRP_MJ_CREATE issued to the device name of a network redirector (`\Device\LanmanRedirector\server\share`, for example) will be targeted to that network redirector without going through MUP prefix resolution". [V]
   - For a redirector built on the Vista model, its device name "becomes a symbolic link to the MUP device object" (`\Device\Mup`). [V]
   - Both from "MUP Changes in Microsoft Windows Vista", learn.microsoft.com/windows-hardware/drivers/ifs/mup-changes-in-microsoft-windows-vista
8. **Symlink evaluation policy:**
   - Symbolic links are classed L2L, L2R, R2L and R2R. [V] "fsutil behavior" (SymlinkEvaluation), learn.microsoft.com/windows-server/administration/windows-commands/fsutil-behavior
   - The defaults are L2L and L2R **enabled**, R2L and R2R disabled. [V] (Microsoft archive blog "The symbolic link cannot be followed because its type is disabled", which shows the `fsutil behavior query` output and says R2R is off "by default")
   - The kernel computes Local or Network from the target's device type and enforces these rules for symbolic links. [S] Forshaw 2015
   - So **a local symlink to a network target is followed by default.**
9. **Credentials:**
   - SMB NTLM blocking exists only on Windows 11 24H2+ and Server 2025 clients, and it is something "you have the option to configure", not on by default.
   - Its stated purpose is to stop "bad actors from tricking clients into sending NTLM requests to malicious servers".
   - [V] "Block NTLM connections on SMB", learn.microsoft.com/windows-server/storage/file-server/smb-ntlm-blocking
   - That the SMB client offers the user's current logon credentials on connect without a prompt is [I], though it is the well-known basis of the attack the guard exists for.

### Per form

| Stored target (SubstituteName) | Text the guard sees | Today | Symlink followed to the network? | Junction followed? |
|---|---|---|---|---|
| `\??\UNC\h\s` | `\\h\s` | refused | yes [V chain] | no [S] |
| `\DosDevices\UNC\h\s` | unchanged | **passes** | yes: `\DosDevices` → `\??` [I] → `UNC` → MUP [V] | no [S] |
| `\DosDevices\Global\UNC\h\s` | unchanged | **passes** | yes, through the global directory [V] | no [S] |
| `\GLOBAL??\UNC\h\s` | unchanged | **passes** | yes [V chain] | no [S] |
| `\Device\Mup\h\s` | unchanged | **passes** | yes, MUP directly [V] | no [S] |
| `\Device\Mup\;LanmanRedirector\…` | unchanged | **passes** | yes [I] (MUP's internal prefix form) | no [S] |
| `\Device\LanmanRedirector\h\s` | unchanged | **passes** | yes, straight to the SMB redirector [V] | no [S] |
| `\Device\WebDavRedirector\…`, `\Device\RdpDr\…` | unchanged | **passes** | yes, other network providers [I] | no [S] |
| `\??\GLOBALROOT\Device\Mup\h\s` | `\\?\GLOBALROOT\…` | refused | yes [V] | no [S] |
| `\??\Volume{GUID}\x` | `\\?\Volume{GUID}\x` | refused | local volume [V/I], see below | yes, the normal mount-point target [I] |
| `\??\C:\x` | `C:\x` | allowed | local, unless `C:` is shadowed (below) | yes |
| `\Device\HarddiskVolume3\x` | unchanged | passes (as `C:\Device\…`) | local, but the guard walks the wrong path [I] | yes |
| relative `..\x` | unchanged | allowed | same volume [V] (MS-FSCC: relative to the link's folder) | n/a |

**Why junctions differ.**
- The kernel only lets a mount point reparse resolve to a disk, CD-ROM, virtual-disk or tape device; anything else fails with `STATUS_IO_REPARSE_DATA_INVALID`. [S] Forshaw 2015, `IopParseDevice` pseudo-code.
- Microsoft says a junction may link "directories located on different local volumes on the same computer", and that references to mapped network volumes "aren't permitted". [V] "Hard links and junctions", learn.microsoft.com/windows/win32/fileio/hard-links-and-junctions
- **Whether MUP resolves the prefix (and so connects) before that check runs** is [I]. The check is on the device object the name resolved to, which suggests it runs before any IRP reaches MUP.
- Either way the guard refuses, so nothing depends on it.

**RedirectionGuard doesn't change this.** It is opt-in per process, blocks only junctions made by non-admin users, and doesn't cover symbolic links. [V] MSRC blog "RedirectionGuard: Mitigating unsafe junction traversal in Windows" (2025-06) and `PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY` on Learn.

**What the attacker needs.** Making a symbolic link takes admin or Developer Mode [V] (MSRC RedirectionGuard post). The realistic source is therefore a link that already exists on disk: one checked out by git with `core.symlinks`, unpacked from an archive, or made on a Developer-Mode machine. The SubstituteName of a link made with `CreateSymbolicLinkW` follows the Win32 rules, but anything that writes reparse data with `FSCTL_SET_REPARSE_POINT` can store any NT text (MS-FSCC defines no format check) [V/I].

## Q2. The minimal allow-list

Apply these to the text `read_link` returns, on Windows only. A target is allowed only if it matches A or B, and it must then still pass `refused`, so a colon past the drive, a reserved name or a NUL is still refused.

**A. Drive-absolute:** an ASCII letter, then `:`, then `\` or `/`. This is what Rust makes of `\??\X:\…` when the path is short, and what `link_target_text` makes of `\\?\X:\…` and `\??\X:\…` when it is long.
- Local as far as the user's own device map says. `X:` is looked up in the logon session's DOS devices first [V]. So a *mapped network drive* letter (`Z:` from `net use`) would be followed to its server [V: mapped drives go through MUP].
- That is no worse than today, since `refused` already allows a plain `Z:\x` typed or hovered path, and only code already running as the user can change the device map.
- If the owner wants mapped drives closed too, that is a separate guard on every path, not just link targets: `GetDriveTypeW` returning `DRIVE_REMOTE`. It is a product decision, and not part of #441.

**B. Relative:** text that doesn't start with `\` or `/`, has no drive prefix (`C:x` is already refused by `windows_refused`) and isn't empty. It resolves against the link's own folder [V] (MS-FSCC 2.1.2.4). The walk already does that. The walk's handling of `..` (popping a folder) matches Win32 for a relative target [I].

**Refused: everything else, including:**
- **any text starting with `\\` or `//`** (already refused): UNC, `\\?\…`, `\\.\…`, `\\?\GLOBALROOT\…`, `\\?\UNC\…`, `\\?\Volume{…}` (but see below);
- **any text starting with a single `\`** (new). This covers every NT-namespace spelling at once (`\??\`, `\DosDevices\`, `\GLOBAL??\`, `\Global??\`, `\Device\…`, `\GLOBALROOT\…`, `\RPC Control\…`, `\BaseNamedObjects\…`, `\Sessions\…`) and a rooted `\foo`. A first-component list ("DosDevices, GLOBAL??, Device, ??") is weaker: the object manager has more roots (`\GLOBALROOT`, `\RPC Control`, `\Sessions\0\DosDevices\<luid>`) and its names are case-insensitive [I], so a list invites the bypass #441 is fixing.
  - **Cost:** none for links with a drive or a relative target [I]. A link made with `CreateSymbolicLinkW`, `mklink` or git gets a `\??\X:\…` substitute when absolute (so Rust returns `X:\…` or `\\?\X:\…`), or a relative text when relative. **Correction (owner's rulings 46 and 52, 2026-12-10):** a root-relative target `\foo`, made with `mklink`, is *not* stored as the absolute `\??\C:\foo`. Windows stores it as a relative-flagged link whose text is `\foo`, and reads it from the root of the drive the path is on (`CreateSymbolicLinkW`, "root relative"; the Project note `2026-12-09-raw-link-reader-441.md`). `read_link` drops the flag, so the guard refuses these ordinary `mklink` links. That is **a known limit for #400**, named in the PR. Telling them from NT paths takes a reader of the raw reparse data, which is the follow-up #454.
  - **Why it isn't safe to read `\foo` as `C:\foo`:** `read_link` drops the relative flag [V], so the guard can't tell whether `\foo` is relative or an NT path. A relative-flagged `\foo` is read from the root of the drive the path is on, and an NT path such as `\Device\Mup\h\s` is not, so refusing both is the price of not reading the flag (#454).
- **any text starting with a single `/`** (new, Windows only). An NT path has no `/` separator, so an absolute `/Device/Mup/…` would fail to resolve [I]. A WSL-made symlink with an absolute Linux target is an `IO_REPARSE_TAG_LX_SYMLINK`, which `read_link` already can't read [V] (std's tag match), so nothing ordinary is lost. Today `/x` is read as `C:\x`; refusing it fails closed. This is a small change of behaviour, so name it in the PR.
- **an empty target** (new). Today the walk pops to the link's parent folder and continues, so an empty target is treated as "the folder holding the link". What the kernel does with an empty SubstituteName is [I] (most likely an error). Refuse it.
- **text that isn't UTF-8** (already refused: `to_str()` is None).

### Volume GUID paths (optional third entry)

- **What they are:** `\\?\Volume{GUID}\` is "assigned to a volume when the volume is first installed and when the volume is formatted" [V] ("Naming a Volume", learn.microsoft.com/windows/win32/fileio/naming-a-volume). A folder mount point ("mount in the following empty NTFS folder", `mountvol`) is a mount-point reparse to such a volume [V: Adi Oltean (Microsoft), "NTFS Curiosities part 2": mount points "are actually implemented using the NTFS reparse point technology"]. That the stored text is `\??\Volume{GUID}\` is [I].
- **Are they local?** Learn doesn't state that volume GUID paths are for local volumes only. Network shares are reached through MUP and redirectors, not the mount manager's volumes [V, MUP docs], so a GUID name for a share would have to be defined by code already running as the user [I]. A junction can't land on a network device anyway [S].
- **Today:** such a link is refused, because Rust returns `\\?\Volume{…}\…` and that starts with `\\`. So a project inside a folder-mounted volume is refused.
- **Recommendation:** keep refusing in #441, which is today's result and what the ticket asks ("anything it can't read as a plain local drive path"). Note it as a follow-up if a user hits it.
- **If the owner allows it later:** accept exactly `\\?\Volume{` + 8-4-4-4-12 hex + `}` + `\` and the rest, and only from a junction. The walk then continues from that verbatim prefix, which `Path::components` parses as a `Prefix`.

## Recommended rule, as code shape (not a patch)

In `link_target_text`, under `#[cfg(windows)]`, after the existing `\??\`/`\\?\` strip:

```text
let t = <text after strip>;
if t.is_empty() { return None }                       // empty target
if starts with '\' or '/' { return None }             // NT namespace, rooted, \\-forms
// left: "X:\…", "X:/…", or relative text; `refused` then rejects "C:x", other colons, reserved names
```

`None` already means "refused" at the call site (`is_none_or`).

The reason line for the guard comment (the global rule that each guard carries its reason):

> A link's stored target is an NT object path: `\DosDevices\UNC\h\s`, `\GLOBAL??\UNC\…`, `\Device\Mup\…` and `\Device\LanmanRedirector\…` are all the share `\\h\s`, and Windows follows a local symlink to them by default, sending the user's credentials. `read_link` rewrites only a leading `\??\`, and drops the relative flag, so a target starting with `\` or `/` can't be read as local. Only a drive path or a relative path is.

On Linux and macOS leave `link_target_text` as is: a `/x` target is normal there, and a `\` is a filename character.

## Test cases

All tests are on target text through `links_refused_with` with a fake `read` (as the existing tests at `files.rs:1477` and on, and the scout's `text.rs`), so no link to a host is ever made. Placeholder host `192.0.2.1` (TEST-NET-1) as in the existing tests. Windows-only unless marked.

**Refused (new, the #441 hole):**

| # | Stored target |
|---|---|
| 1 | `\DosDevices\UNC\192.0.2.1\share` |
| 2 | `\DosDevices\Global\UNC\192.0.2.1\share` |
| 3 | `\GLOBAL??\UNC\192.0.2.1\share` |
| 4 | `\Global??\UNC\192.0.2.1\share` (case) |
| 5 | `\Device\Mup\192.0.2.1\share` |
| 6 | `\device\mup\192.0.2.1\share` (case) |
| 7 | `\Device\Mup\;LanmanRedirector\192.0.2.1\share` |
| 8 | `\Device\LanmanRedirector\192.0.2.1\share` |
| 9 | `\Device\WebDavRedirector\192.0.2.1\share` |
| 10 | `\GLOBALROOT\Device\Mup\192.0.2.1\share` |
| 11 | `\Sessions\0\DosDevices\00000000-00000000\UNC\192.0.2.1\share` |
| 12 | `\RPC Control\x` |
| 13 | `\Device\HarddiskVolume3\x` (local, but not readable as a drive path) |
| 14 | `\x` (rooted, ambiguous once the relative flag is lost) |
| 15 | `/Device/Mup/192.0.2.1/share` |
| 16 | `/x` |
| 17 | empty string |
| 18 | `\DosDevices\C:\x` (already refused by the colon rule; keep it refused for the new reason) |

**Refused (today, must stay refused):**

| # | Stored target |
|---|---|
| 19 | `\??\UNC\192.0.2.1\share` (as stored, a relative-flag case) |
| 20 | `\\192.0.2.1\share` (what `read_link` makes of `\??\UNC\…`) |
| 21 | `//192.0.2.1/share` |
| 22 | `\\?\UNC\192.0.2.1\share` |
| 23 | `\\?\unc\192.0.2.1\share` (lowercase, which Rust leaves verbatim) |
| 24 | `\\.\UNC\192.0.2.1\share` |
| 25 | `\\?\GLOBALROOT\Device\Mup\192.0.2.1\share` |
| 26 | `\\.\GLOBALROOT\Device\Mup\192.0.2.1\share` |
| 27 | `\\?\Volume{26a21bda-a627-11d7-9931-806e6f6e6963}\x` (local, kept refused per #441; flip only if the owner allows volume GUIDs) |
| 28 | `\\wsl.localhost\Ubuntu\x` (link targets use `refused`, not the WSL exception) |
| 29 | `C:x`, `C:\x:stream`, `C:\CON`, a target with a NUL |

**Allowed (must keep today's result):**

| # | Stored target |
|---|---|
| 30 | `\??\C:\scratch\t` and `\\?\C:\scratch\t` |
| 31 | `C:\scratch\t` and `C:/scratch/t` |
| 32 | `\\?\C:\` + a path over 260 characters (Rust leaves it verbatim; `link_target_text` strips it) |
| 33 | `..\t`, `.\t`, `t`, `sub\t`, `../t` |
| 34 | a chain: relative link → drive link → plain folder, under `MAX_LINK_HOPS` |
| 35 | a relative link whose `..` steps climb to the drive root and back down (local) |

**Mixed walks:**

| # | Case |
|---|---|
| 36 | Link A → `..\B`, where B is a link → `\Device\Mup\…`: refused at B |
| 37 | Link A → `C:\x`, where `C:\x\y` is a link → `\GLOBAL??\UNC\…`, and the path is `A\y\z`: refused |

**Not Windows (`cfg(not(windows))`):**

| # | Case |
|---|---|
| 38 | Target `/home/u/x` allowed (today's result) |
| 39 | Target `\Device\Mup\h\s` allowed: a relative filename there |
| 40 | Target `//h/s` refused (today's result) |

**Optional, needs a machine with Developer Mode or admin; never a real host.** With a real link made through `CreateSymbolicLinkW` to `\??\C:\…`, a relative target and a rooted `\foo`, read back with `read_link`:
- check that the texts are `C:\…` and the relative text, and that the rooted `\foo` comes back as `\foo` (the correction under "Cost" above: it is relative-flagged, not stored absolute);
- check that the guard allows the first two and refuses the rooted one, the known limit (#454).

Don't make a link to `\Device\Mup\…`, even to a TEST-NET address: following it starts an SMB connection attempt.

## Sources

- Rust std, `File::readlink`: rust.googlesource.com/rust/+/HEAD/library/std/src/sys/fs/windows.rs; `from_wide_to_user_path`: …/library/std/src/sys/args/windows.rs
- MS-FSCC 2.1.2.4, Symbolic Link Reparse Data Buffer: learn.microsoft.com/openspecs/windows_protocols/ms-fscc/b41f1cbf-10df-4a47-98d4-1c52a833d913
- Symbolic Link Effects on File Systems Functions: learn.microsoft.com/windows/win32/fileio/symbolic-link-effects-on-file-systems-functions
- Hard links and junctions: learn.microsoft.com/windows/win32/fileio/hard-links-and-junctions
- Naming Files, Paths, and Namespaces (GLOBALROOT, NT namespace, Global??): learn.microsoft.com/windows/win32/fileio/naming-a-file
- Naming a Volume: learn.microsoft.com/windows/win32/fileio/naming-a-volume
- Local and Global MS-DOS Device Names; Introduction to MS-DOS Device Names: learn.microsoft.com/windows-hardware/drivers/kernel/…
- Support for UNC Naming and MUP; MUP Changes in Microsoft Windows Vista: learn.microsoft.com/windows-hardware/drivers/ifs/…
- fsutil behavior (SymlinkEvaluation): learn.microsoft.com/windows-server/administration/windows-commands/fsutil-behavior
- "The symbolic link cannot be followed because its type is disabled" (defaults): learn.microsoft.com/archive/blogs/junfeng/the-symbolic-link-cannot-be-followed-because-its-type-is-disabled
- J. Kuhne, "Path format overview" and "DOS to NT: A Path's Journey": learn.microsoft.com/archive/blogs/jeremykuhne/…
- A. Oltean, "NTFS Curiosities (part 2)": learn.microsoft.com/archive/blogs/adioltean/ntfs-curiosities-part-2-volumes-volume-names-and-mount-points
- Block NTLM connections on SMB: learn.microsoft.com/windows-server/storage/file-server/smb-ntlm-blocking
- RedirectionGuard: microsoft.com/en-us/msrc/blog/2025/06/redirectionguard-mitigating-unsafe-junction-traversal-in-windows
- [S] J. Forshaw, "A Link to the Past: Abusing Symbolic Links on Windows" (2015), copy at doczz.net/doc/92939/a-link-to-the-past
