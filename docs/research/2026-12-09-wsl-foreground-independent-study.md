# What runs in front inside a WSL tab: an independent study (#432)

Written on 2026-12-09 by a second research agent, independently of the scout's `2026-12-09-wsl-foreground-program.md`; both reached the same design.

Date: 2026-12-09. Read-only study for the lead's session. Written without reading `docs/research/2026-12-09-wsl-foreground-program.md`, so the two can be compared.

Code read: `current-directory-400` at `acf5462` (and `main`). Sources read: Microsoft's open-source WSL repo (`microsoft/WSL`, cloned 2026-12-09, `src/linux/init/plan9.cpp`, `src/linux/plan9/p9file.cpp`, `p9fs.cpp`, `p9util.cpp`, `src/linux/init/config.cpp`, `init.cpp`, `main.cpp`, `src/windows/common/Redirector.cpp`, `service/exe/LxssInstance.cpp`, `WslCoreInstance.cpp`), the WSL 2 kernel config (`microsoft/WSL2-Linux-Kernel`, branch `linux-msft-wsl-6.6.y`, `arch/x86/configs/config-wsl`), wsl.dev's plan9 page, and the UAPI OSC 3008 spec.

Marks used below: **verified (source)** = read in the code named; **verified (doc)** = stated by a doc; **inferred** = reasoned, not run; **needs a live check** = only a run on Windows settles it. Nothing here was run on Windows.

---

## 1. Answer in short

**Recommend: Marshell learns the shell's Linux pid once, from the tab's own first bytes, and then reads the tab's foreground process group from the distro's `/proc` through WSL's own file share, `\\wsl.localhost\<distro>\proc\…`.**

- It is the kernel's answer (`tpgid`, the same fact `tcgetpgrp` gives native Linux in `session.rs:900`), so `&`, Ctrl+Z, `bg`, `fg` and `ssh -f` are told apart exactly. It reads the program's own argv from `/proc/<pid>/cmdline`, never the typed line.
- No process is started on either side per reading. WSL's Plan 9 file server already runs in every distro that has `\\wsl.localhost` (init starts it at boot) and serves `/` including `/proc` (**verified (source)**).
- It reads only while the tab's own `wsl.exe` is alive and only after the tab's shell has reported, so the distro is already running. Touching a stopped distro's share **does boot it** (**verified (doc)**, wsl.dev), so the guard in section 4.4 matters.
- WSL 2: the path is clear in source. WSL 1: the same server and code path, with two unknowns that need a live check (section 6).
- It names recognised harnesses, sees an ssh typed in the distro (by ssh's own argv, which #409's reader can take), and fixes #408 ruling 3's worry at its root: a Grok run in WSL reads as `grok`, never as Claude Code.

The one fact that decides it, and that no source can settle: **whether Windows' Plan 9 redirector (`p9rdr.sys`, closed source) returns the content of `/proc` files, which report size 0.** Section 7 has a two-minute PowerShell check for that. If it fails, there is no clean option left, and the WSL mark stays (option F, section 3, is the fallback that keeps every rule).

---

## 2. Why Windows sees nothing today (verified (source))

- A WSL profile tab starts `wsl.exe [-d X] --exec /bin/sh -c <dispatcher>` (`shell.rs:200`). The dispatcher (`shell.rs:145-162`) `exec`s the user's shell with Marshell's script. The pty's root process is `wsl.exe`; the Linux processes live in the distro (WSL 2: a VM; WSL 1: pico processes), not in the Windows tree under it.
- The watcher reads the Windows chain (`foreground.rs:254`, `session.rs:900-905`, `proctree.rs:163`). Under `wsl.exe` it finds no Linux program. Ruling 4 (2026-12-08) removed the typed-line fallback, so the row shows WSL's mark.
- Linux (native) already reads the pty's foreground group (`session.rs:906-918`). WSL needs the same fact from the other side of the VM.

---

## 3. Options compared

Rules from the ask: never boot a distro; no per-reading process cost; never run anything the person didn't start; WSL 1 and 2; never the typed line.

| # | Option | What runs | Per-reading cost | Boots a distro? | WSL 1 / 2 | Typed line? | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **A** | **Pid report + `/proc` over `\\wsl.localhost` (9P)** | Nothing new: WSL's own 9P server | 3 to ~6 small file reads over hvsocket / unix socket, no process | No, with the guard (4.4) | 2: yes (source). 1: likely, needs a live check | No: kernel `tpgid` + the process's own `cmdline` | **Recommend** |
| B | `wsl.exe -d X --exec cat /proc/…` or `ps` per reading | A Windows `wsl.exe` and a Linux process each second per busy tab | A process pair per reading (tens of ms, plus a relay) | Yes if the distro stopped between readings | both | No | Rejected: per-reading process cost |
| C | A helper the dispatcher starts in the distro, watching its tty's `tcgetpgrp` and reporting | A long-lived process per tab the person didn't start | Polling inside the distro (or netlink proc connector, which needs `CAP_NET_ADMIN`) | No | both | No | Rejected: runs something unasked. Writing to the tty from the background also interleaves with a TUI's escape sequences and hits `SIGTTOU` under `stty tostop` (inferred) |
| D | Shell reports the typed line (`633;E`) | Nothing | One printf | No | both | **Yes** | Ruled out (#406, #409, ruling 4) |
| E | systemd's OSC 3008 `type=command` context | Nothing | None | No | Only distros with systemd 257+ and its `profile.d` script | **Yes**: `cmdline` is "the full command line of the invoked command" as the shell invokes it (verified (doc), UAPI.15) | Ruled out as a name source. Still a hint for the remote part, as #409 uses it |
| F | Keep WSL's mark (status quo) | Nothing | None | No | both | No | The fallback when A's live check fails |
| G | Window title (OSC 0/2) | Nothing | None | No | both | No, but the program says what it likes | Rejected: any program can claim any name; many set none, and Ubuntu's default `PS1` sets the title too |
| H | WSL 1 pico processes through Windows process APIs | Nothing | Process snapshot | No | **1 only**; no parent link to `wsl.exe` (inferred) | No | Rejected: WSL 1 only, no tab link |
| I | `LD_PRELOAD` or an exec wrapper | Code inside every program | Per exec | No | both | No | Rejected: invasive, changes every program's environment |
| J | Hooks (#408) | The harness's own hook | None | No | both | No | Already there for the three supported harnesses; recognised harnesses have none |

A wins on every rule. Its only cost is file reads, and its only open question is a Windows driver's behaviour, which a short run settles.

---

## 4. Design of option A

### 4.1 The pid report (where the shell's Linux pid comes from)

Marshell can't map `wsl.exe`'s Windows pid to a Linux pid (inferred: the relay is WSL's, no API). So the tab tells Marshell, once, before anything of the person's runs.

- **Where:** the dispatcher (`shell.rs:145-162`), before its `exec`. `/bin/sh -c` keeps its pid across `exec "$s"`, so `$$` there **is** the shell's pid for bash, zsh, fish and the `*)` fallback (a shell with no Marshell script). `printf` is a builtin in dash and bash, so no fork (inferred from dash/bash; dash's `printf` is a builtin).
- **What:** one OSC 633 property, so `Osc633Strip` keeps it out of recordings, like `HARNESS_END_PREFIX` (`osc133.rs:45`):
  `printf '\033]633;P;MarshellWsl=%s;%s;%s\033\\' "$$" "${WSL_DISTRO_NAME:-}" "<nonce>"`
  - `WSL_DISTRO_NAME` is set by WSL's init in every distro, WSL 1 and 2 (**verified (source)**: `init/config.cpp:884`, `init.cpp:639`). It names the share, so Marshell needn't guess the default distro (`wsl.rs:34`, which runs `wsl.exe`).
  - Nonce: the per-tab nonce from #409's design, through `WSLENV` with `MARSHELL_NONCE/u` (this project's nonce review, section 4.3). If the nonce isn't there yet, **position** is enough: accept only the **first** `MarshellWsl` of a generation, and only before the first prompt mark. Nothing of the person's has run before the dispatcher's first `printf` (WSL's own warnings carry no OSC). A later one (a `cat`-ed file, a nested tab, a remote) is ignored.
- **Launch lines too:** `integrate_with_command` runs a WSL line as `wsl.exe --exec bash -lc "<line>; exec bash -l"` (`shell.rs:215`, test at `:369-374`). Prefix the same `printf` there: `$$` is that `bash -lc`, and `exec bash -l` keeps it. Command tabs and the launcher's WSL path then get readings too.
- **Validate before use:** the distro name with `valid_distro` (`wsl.rs:166`); the pid as a positive decimal.

### 4.2 One reading (per watcher pass, only while a command runs)

All paths are `\\wsl.localhost\<distro>\proc\…`. Fields of `stat` are counted after the last `)` (comm can hold spaces and parens; `mod.rs` already parses Linux `stat` this way, `parent_pid`).

1. Read `proc\<shell>\stat`. Take `pgrp` (field 5), `session` (6), `tty_nr` (7), `tpgid` (8) and `starttime` (22).
   - On the first reading of a generation, remember `session`, `tty_nr` and `starttime`. On later ones, a changed `starttime` means the pid was reused: stop reading this generation.
   - `tpgid == pgrp` (the shell's own group) or `tpgid <= 0`: **nothing in front**. Use `pgrp`, not the pid: the shell may not be its session's leader under WSL's relay (inferred), but with job control it leads its own group.
2. Read `proc\<tpgid>\stat`. Its `session` and `tty_nr` must match the shell's. Else nothing is named this pass (a stale group or a process on another tty).
3. Read `proc\<tpgid>\cmdline` (NUL-separated, so split on `\0`, not on spaces; `split_args` off Windows splits on whitespace, `mod.rs`). That is the leader's argv, in its own words.
4. Walk down for wrappers (`npx`, `pnpm dlx`, `bunx`, `sudo`, `uv run`): `proc\<pid>\task\<pid>\children` lists a process's children. **Verified (config)**: the WSL 2 6.6 kernel sets `CONFIG_PROC_CHILDREN=y`. Take the newest child (highest `starttime`) each step, up to `MAX_DEPTH`, as `chain_in` does on Windows (`proctree.rs:170`). WSL 1: unknown (section 6).
5. Build the chain, outermost first, with `program_name(comm)` per process (as native Linux does at `session.rs:917`), and hand it plus the argv reader to the existing `foreground_of` / `agent_in` (`foreground.rs:295`, `detect.rs:624`). `node`, `bun`, `deno` scripts then name their harness by script path as today (#406, #422). Check `agent_of_node` (`detect.rs:599`) on Linux-style paths (`/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js`, `~/.nvm/…`); native Linux needs that already.

Where it plugs in: in `Session::foreground_chain_pids` (`session.rs:900`) or just above it in `read` (`foreground.rs:254`). When the tab's root is `wsl.exe` and the generation holds a validated report, use the distro chain instead of the Windows one. `started_of` then takes the distro chain's first program, so `displacing_agent` (`foreground.rs:184`) works in WSL as elsewhere. A typed `wsl` in a PowerShell tab has no report and keeps today's behaviour.

### 4.3 Cost

- Per reading: 3 reads (shell `stat`, leader `stat`, leader `cmdline`), plus 2 per wrapper level. No process. Readings happen only while a command runs, at the watcher's 1 s pace (`foreground.rs:24`, `polled`).
- Each is a UNC open through MUP and `p9rdr` to the distro's 9P server over hvsocket (WSL 2) or a unix socket (WSL 1) (**verified (source)**, `plan9.cpp:285-330`). Expected low single-digit milliseconds each (**inferred**; section 7 measures it).
- Reads stay off the async runtime (the pass is already in `spawn_blocking`). Give the WSL part a deadline per pass (for example 250 ms) so a stuck share can't stall the other tabs: run it on its own thread and drop a late answer, as `fresh()` drops a stale one.

### 4.4 Never booting a distro

- `p9rdr.sys` "calls into wslservice.exe via COM to start the distribution" on access (**verified (doc)**, wsl.dev plan9 page; the user-callback ioctl is in `Redirector.cpp:209`, **verified (source)**). So a read must never reach a stopped distro.
- Guard: read only while the tab's own process is alive (`!session.has_exited()`, already in `polled`), only after a validated report for this generation, and stop for the generation on the first failed read of the shell's `stat`. A WSL tab's `wsl.exe` keeps its distro up, and `wsl -t` or `--shutdown` ends `wsl.exe` (**inferred**).
- What's left: a window of milliseconds between a shutdown and `wsl.exe`'s exit, in which one read could reboot the distro. Rare, but it breaks the rule's letter. Closing it needs a running-distro check that costs a `wsl.exe` (`wsl.rs:112`), so do that check only **after** a failed read, never before each one. It can't undo a boot already started; list the window as a known limit, or ask the owner whether it's acceptable.

### 4.5 Who reads as whom

- The share is served as the distro's default user (**verified (source)**: `LxssInstance.cpp:903` and `WslCoreInstance.cpp:571` pass `m_defaultUid`; `p9fs.cpp:74-117` and `p9util.cpp:230-246` switch the thread's fs uid).
- `stat`, `cmdline` and `task/*/children` are world-readable on Linux, so a tab started as another user (`wsl -u root`) still reads (**inferred**, standard procfs modes). A distro that mounts `/proc` with `hidepid=1/2` hides other users' processes: then a tab run as someone other than the default user isn't named.
- The 9P server walks into other mounts but refuses drvfs, 9p and virtiofs ones (`p9file.cpp:239-260`, **verified (source)**). procfs isn't refused, so `/proc` is served.
- systemd distros: init forks, and systemd and WSL's init share one pid namespace per distro (`main.cpp:3111-3132` clones `CLONE_NEWPID` once per distro; `init.cpp:2454-2470` forks for systemd inside it). So `$$` matches the share's `/proc` (**inferred from source**, needs a live check on a systemd distro).
- Avoid `proc\<pid>\exe`: it needs a symlink read through `p9rdr`, and how Windows shows a Linux symlink there is unknown. `comm` plus `cmdline` are enough, as on native Linux.

### 4.6 Trust

- The report is attested (nonce, or first-before-prompt). A forged one could at most point Marshell at another process **on the same tty and in the same session** (step 2), so it could mislabel the row but reaches nothing else. Every read is read-only.
- A program can rewrite its own `cmdline` and `comm` (`process.title` in node, `setproctitle`). That is the program's own claim about itself, the same trust as the Windows command line Marshell reads today. It isn't the typed line.

---

## 5. Test cases

Unit (Rust, pure functions; fixtures are `stat`, `cmdline` and `children` strings, no Windows needed):

1. `stat` parse with a comm holding spaces and `)`: `1234 (my (odd) prog) S 1 1234 1234 34817 5678 …` gives pgrp 1234, session 1234, tty 34817, tpgid 5678.
2. `tpgid == pgrp` gives nothing in front; `tpgid` of `-1` or `0` gives nothing in front.
3. Leader on another tty or session: nothing named (`None`, the row keeps what it had).
4. `starttime` changed since the first reading: readings stop for that generation.
5. `cmdline` split on NUL keeps spaces in an argument (`node\0/home/a b/cli.js\0`), and a trailing NUL gives no empty word.
6. Chain from `children`: `npx` (node) → `claude` (node with Claude Code's `cli.js`) names Claude Code; `bunx grok` names Grok via #422's path; `sudo` → `sudo` → `codex` names Codex.
7. Report parser: the first `633;P;MarshellWsl=<pid>;<distro>;<nonce>` before the first prompt mark is taken. A second one is ignored, and so is one after a prompt mark, a bad nonce, a non-numeric pid, and a distro with `\`, `/` or NUL.
8. The dispatcher string holds the `printf` **before** the first `exec` on every path, the `[ -n "$d" ] || exec "$s" -l` early exit included (extend `wsl_dispatcher_*` tests, `shell.rs:499-530`).
9. `integrate_with_command` for WSL starts with the report `printf`, and the line keeps its quoting.
10. Ruling 3 regression: a hook says Claude Code while the distro chain reads `grok`. The row says Grok and never Claude Code. (Which source wins between a hook's report and a reading needs a rule; section 8.)
11. A typed `wsl` in a PowerShell tab (no report): behaviour unchanged, WSL's mark, nothing named.
12. Guard: with the session exited, or after a failed shell `stat` read, no path under `\\wsl.localhost` is opened (inject the reader as a closure, as `foreground_of` takes `argv`).

Live checks (Windows, real distros, distro already running):

13. WSL 2 Ubuntu, bash: run `claude`, `codex`, `agy` (supported), then `grok`, `aider`, `qwen` (recognised, where installed or as stand-ins by full path). Each is named, the mark changes back at the prompt.
14. Same with zsh and fish as the login shell, and with a shell Marshell has no script for (`dash`): still named, since the report comes from the dispatcher.
15. `ssh box` in the distro: the row shows ssh, and #409's reader gets ssh's own argv. `ssh box &`, `ssh -f box sleep 60` and Ctrl+Z then `bg`: not in front.
16. `npx @anthropic-ai/claude-code`, `pnpm dlx`, `bunx`: named through the children walk.
17. `sudo -i` then `claude` (Ubuntu 24.04's sudo uses a new pty by default, inferred): note what is named.
18. A systemd distro (`systemd=true` in `wsl.conf`): `$$` matches `\\wsl.localhost\<d>\proc\$$\stat`.
19. WSL 1 distro: steps 13 and 16; record whether `tpgid` and `children` exist.
20. `wsl -t <distro>` while a WSL tab runs `sleep 100`: the tab ends, and `wsl -l --running` a few seconds later doesn't list the distro (no reboot by Marshell).
21. Ten busy WSL tabs: the watcher pass time with and without the WSL reads.
22. `fileServer.enabled=false` in `/etc/wsl.conf`: nothing named, no errors shown, no stall.

---

## 6. Known limits (to list in the PR or the slice)

- **Typed `wsl` in a PowerShell or cmd tab** isn't named: no dispatcher, no report. Scanning the distro's `/proc/*/environ` for the tab's nonce would find it, but that costs one read per process each pass. Not recommended.
- **WSL 1:**
  - its 9P server needs automount or an fstab mount for its socket (**verified (source)**, `config.cpp:890-901`);
  - whether lxcore fills `tpgid` in `stat` and offers `task/*/children` is unknown (**needs a live check**). Without `children`, wrappers (`npx`) aren't walked, and only the group leader is named.
- **`fileServer.enabled=false`** in `wsl.conf` (**verified (source)**, `WslDistributionConfig.h:35`) or the feature flag that disables the 9P server: no share, so nothing is named.
- **tmux or screen** in the distro: the harness runs under the tmux server, not the tab's tty group. Only `tmux` is seen, the same as on native Linux.
- **`hidepid`** on `/proc`, with the tab run as a non-default user: not named.
- **The shutdown race** in 4.4.
- **Harness started from WSL through interop** (`codex.exe` run from bash): the Linux leader is WSL's `/init` binfmt handler with the Windows path in its argv (**inferred**). Needs a rule to take the `.exe` from argv, or it stays unnamed.
- **A program that renames itself** (`process.title`) is named by its own claim, the same as today on Windows and Linux.

---

## 7. Two-minute check that decides A (for the owner; touches only a distro that is already running)

In a WSL tab: `echo $$ $WSL_DISTRO_NAME`, then run `sleep 300`. In a PowerShell window, after `wsl -l --running` shows the distro (if it doesn't, stop: the next lines would boot it):

```powershell
$d = 'Ubuntu'; $p = 1234   # from echo above
$root = "\\wsl.localhost\$d\proc"
$s = [IO.File]::ReadAllText("$root\$p\stat"); $s          # non-empty? (the deciding fact)
$f = $s.Substring($s.LastIndexOf(')') + 2).Split(' ')
$tpgid = $f[5]; "pgrp=$($f[2]) session=$($f[3]) tty=$($f[4]) tpgid=$tpgid"
[IO.File]::ReadAllText("$root\$tpgid\cmdline") -replace "`0", ' '    # expect: sleep 300
[IO.File]::ReadAllText("$root\$tpgid\task\$tpgid\children")           # exists? (empty for sleep)
(Measure-Command { 1..100 | % { [IO.File]::ReadAllText("$root\$p\stat") > $null } }).TotalMilliseconds / 100
```

Then press Ctrl+C in the WSL tab and read `stat` again: `tpgid` must now equal `pgrp`, which shows there is no stale cache. Repeat on a WSL 1 distro if there is one.

- If `stat` comes back empty or fails, A is out and F (WSL's mark) stays.
- If it works, the last line gives the per-read cost to compare with 4.3.

---

## 8. Questions for the owner

1. **Hook vs reading.** In WSL, when the hook says one harness and the distro chain says another (ruling 3's Grok case), the reading should win. That matches #406's "name from what runs". Recommend: the reading wins.
2. **The shutdown race** (4.4). Accept it as a known limit, or require a running-distro check before each read, which costs a `wsl.exe` per read and breaks the cost rule. Recommend: accept it, and check only after a failed read.
3. **Scope.** The report also makes the WSL ssh row honest (#409's "WSL's ssh is read from its command line only" limit goes away). Recommend folding that into the same slice.

Sources:
- microsoft/WSL source, cloned 2026-12-09 (files listed at the top).
- WSL 2 kernel config: https://github.com/microsoft/WSL2-Linux-Kernel (branch `linux-msft-wsl-6.6.y`, `arch/x86/configs/config-wsl`, `CONFIG_PROC_CHILDREN=y`).
- wsl.dev, Plan 9 server: https://wsl.dev/technical-documentation/plan9/
- UAPI.15 OSC 3008: https://uapi-group.org/specifications/specs/osc_context/
- This project's nonce review: `docs/research/2026-12-09-prompt-marker-nonce-review.md`
