# Which program is in front inside a WSL tab (2026-12-09)

Question (#432): in a WSL tab Windows sees only `wsl.exe`. How can Marshell learn which program is in front inside the distro, to name a recognised harness on the row and to see an `ssh` typed in the distro, with these owner's rulings: boot no distro that is not running, no per-reading process cost, run nothing the person did not start, never fall back to the typed line, cover WSL 1 and WSL 2?

Marks: **proven** = run or read on this PC today, or read in the source at the pinned commit. **read** = taken from code or docs, not run. **not probed** = could not be tried here. **this PC** = Windows 11 10.0.26300.10075, WSL 3.0.5.0 (kernel 6.18.58.1), Ubuntu (WSL version 2, from `wsl.exe -l -v` and `HKCU\...\Lxss`). **WSL source** = `github.com/microsoft/WSL` at `9920f35a0e98b0f77c0e1109e94c622a779ee24b` (master head when read, 2026-12-09; later commits can move line numbers).

## Answer

1. **Windows exposes nothing about the distro's processes through an API.** The only cheap, read-only channel found is the **plan9 share** (`\\wsl.localhost\<distro>\proc\...`), which serves the distro's own `/` including `/proc`. **Proven on this PC today**: a Windows process read `\\wsl.localhost\Ubuntu\proc\<pid>\stat` and got the text back (so the size-0 procfs file is not a problem through `p9rdr`), five reads took 22 ms, a directory listing of `/proc` 89 ms (section 2). No process is started on either side.
2. **The one hard guard: the share starts a stopped distro.** Microsoft's WSL docs say opening `\\wsl.localhost\<distro>` calls `wslservice.exe` to start it. So Marshell may read it only while the tab's own `wsl.exe` session is alive, and takes the distro name from the profile, never from the shell (section 4).
3. **What is needed from the distro is one number, once:** the Linux pid of the tab's shell. Windows cannot see it. The tab's shell already runs Marshell's script, so the script can report `$$` once, in the nonce-attested mark of `2026-12-09-prompt-marker-nonce.md`. Windows then reads `/proc/<pid>/stat`: field 8 `tpgid` is "the ID of the foreground process group of the controlling terminal" (proc_pid_stat(5)), and `/proc/<tpgid>/cmdline` names the program. This is the Linux `foreground_group` that `session.rs` already has, read through a file instead of `tcgetpgrp`.
4. **Recommendation: option B** (section 6): the script reports its pid once; Windows reads procfs through the share while the command runs. It runs nothing in the distro, has no per-reading process, never touches the typed line, and `tpgid` is by definition the group in front, so `ssh box &` is not in front (the case the nonce note could not close for WSL).
5. **Not proven, and these decide it:** that `tpgid` and `pgrp` are filled in, in the reader's pid namespace, for a real tab's shell (the only processes in the running distro today were WSL's own, and their `pgrp` and `session` read 0, section 2); that a held handle is not served from a stale cache; and everything about WSL 1. **A helper that reports from inside the distro (option C) is the fallback, not the pick**, for the reasons in section 5.

## 1. What WSL exposes of the distro's processes (what each costs, whether it boots)

| Channel | What it gives | Cost | Boots a stopped distro? | Verdict |
|---|---|---|---|---|
| Windows process tree | `wsl.exe`, a child `wsl.exe`, `conhost` (`2026-12-08-ssh-tabs.md`, this PC) | none | no | no distro-side process, as the issue says |
| `wslservice.exe` COM, `wslapi.dll` | register, launch, configure distros | not a process list | launching does | no API lists a distro's processes (WSL docs, `wsl.exe.md`, `wslservice.exe.md`; **not found**: any `ListProcesses`; I searched the technical docs index and Microsoft Learn) |
| `wsl.exe -l --running` | which distros run (proven: printed `Ubuntu (Default)` just before the commit) | a `wsl.exe` process per call | no | good as a guard only, not per reading |
| `wsl.exe -d X --exec cat /proc/...` | anything | a Windows process and a new Linux process per reading (the relay `forkpty`s, WSL source `init.cpp:1655`) | not a running one, yes a stopped one | refused: a per-reading process, and a process the person did not start |
| Relay and session leader | WSL2: `init` forks a session leader, which forks a **relay**; the relay `forkpty`s and `exec`s the user process, and talks to `wsl.exe` over hvsockets (WSL docs `session-leader.md`, `relay.md`; `init.cpp:1517`, `:1655`) | n/a | n/a | the tab's shell therefore has a **real Linux pty** (the relay holds the master), so `tpgid` is meaningful. The relay's own pid is not published to Windows. |
| hvsocket | the relay's three channels belong to `wslservice.exe` | would need our own listener in the distro | n/a | refused: runs code, and no public API for another client |
| WSL plugin | Windows DLL started with the VM (Microsoft Learn, "WSL Plugins") | registry key, a DLL, code in the VM | n/a | refused: runs code the person did not start |
| **plan9 share** `\\wsl.localhost\<d>` | the distro's `/` (the server does `open("/")`, `plan9.cpp` in `RunPlan9Server`), including `/proc`: a walk across a mount is refused only for drvfs, 9p and virtiofs mounts (`p9file.cpp`, "Check if this is a mount point") | one 9P round trip set per file (the proven numbers below); #41301 (closed 2026-08-18) measured a per-request fixed cost in the server (`/proc/<tid>/mountinfo` re-parse, six credential syscalls), #41312 (merged 2026-08-11) removed the mountinfo part for same-filesystem walks. Our rate is a handful of files a second, not an editor's thousands | **yes** (Microsoft Learn, WSL interop: `wsl.localhost` "can auto-start the distribution"; WSL docs `plan9.md`: `p9rdr.sys` "calls into `wslservice.exe` via COM to start the distribution") | **the one usable channel**, behind the guard in section 4 |

- **plan9 serves both versions** (WSL docs `plan9.md`: WSL 1 through a unix socket, WSL 2 through an hvsocket). The same server code answers both (read).
- **The share's identity** is the distro's default user (`m_Root->Uid`, `p9file.cpp`). `/proc/<pid>/stat`, `comm` and `cmdline` are world-readable unless the distro mounts `/proc` with `hidepid` (a default `/proc` does not; read, kernel docs). `/proc/<pid>/exe` is not: it needs ptrace access, so use `cmdline`.
- **Marshell already uses the share** for hooks and history (`2026-10-31-wsl-agents-live-check.md`: files under `\\wsl.localhost\Marshell-LC\...`, 4.2 s for a Remove after a cold restart, 1.7 s for a restore preview; those include a cold distro and work around it, so they say nothing about the per-read cost here).

## 2. Probes on this PC, read-only (2026-12-09)

- `wsl.exe -l -v` (at the start): `Ubuntu Stopped 2`, `docker-desktop Stopped 2`. `wsl.exe -l --running` (same time): "There are no running distributions". I touched no distro then. Some minutes later, with no action of mine, `wsl.exe -l --running` printed `Ubuntu (Default)` (something else started it), so I probed that and nothing else, and re-ran `wsl.exe -l --running` in the same command before reading (it printed Ubuntu).
- `wsl.exe --version` (proven): WSL 3.0.5.0, kernel 6.18.58.1-1, WSLg 1.0.79. `wsl.exe --status` (proven): "WSL1 is not supported with your current machine configuration. Please enable the "Windows Subsystem for Linux" optional component to use WSL1." **WSL 1 cannot be probed on this PC.**
- Registry (proven, names and values used only): `HKCU\Software\Microsoft\Windows\CurrentVersion\Lxss` has `DefaultDistribution` set, and per distro `DistributionName` and `Version`: `Ubuntu Version=2`, `docker-desktop Version=2`. So the profile's distro and its WSL version can be read without a process. (Read-only; user-specific keys not copied here.)
- The share (proven), PowerShell, only after the `-l --running` check above: `[IO.Directory]::GetDirectories('\\wsl.localhost\Ubuntu\proc')` took **89 ms** and returned 4 numeric entries; `[IO.File]::ReadAllText('...\proc\1\stat')` five times took **22 ms** in all (about 4 ms each, no warm-up discounted). The text came back non-empty, so a size-0 procfs file is served through `p9rdr`. Parsed after the last `)`: pid 1 `comm=init-systemd`, 2 `init-systemd(Ub` (its `comm` is 15 characters, truncated: `comm` is cut at TASK_COMM_LEN 16 including the NUL, proc_pid_stat(5)), 3 `init-watcher`, 8 `init`, every one with `tty=58624` (major 229, the hvc console), `pgrp=0`, `session=0`, `tpgid=0`.
- **What that does not show.** There was no tab shell in that distro (only WSL's own four processes), so no `tpgid` of a tab was read. And `pgrp=0` and `session=0` for processes whose group is certainly not 0 (pid 1) mean the numbers are **relative to the reader's pid namespace** (proc_pid_stat(5) and pid_namespaces(7) say a pid not visible to the reader shows as 0): the plan9 server is not in the namespace those four processes' groups live in. WSL docs `init.md`: each WSL2 distro runs in its own mount, pid and UTS namespace, and `plan9` is created by `init` there. Whether a **user** shell's `tpgid` is visible from the server's namespace is **not probed** and is the first thing to try (section 8).

## 3. The tab's pty and its foreground group

- **Found where?** The shell's own pid, `$$`, in the distro's namespace. Windows has no way to ask for it. `wsl.exe`'s `child` and the relay are not published. The script reports it once (section 6).
- **Read (read, proc_pid_stat(5), proven fields on this PC):** `/proc/<shell>/stat`, parse after the **last** `)` (a `comm` can hold spaces and parentheses; the proven `init-systemd(Ub` shows it), field 5 `pgrp`, 6 `session`, 7 `tty_nr`, 8 `tpgid`, 22 `starttime`. The shell is at its prompt when `tpgid == pgrp` of the shell (as `session.rs:913` does: `group == pid` returns an empty chain). Otherwise `tpgid` is the group in front.
- **The name:** `/proc/<tpgid>/cmdline` (NUL-separated). Not `comm`: 15 characters, and the name an npm-installed agent shows is `node`; `agent_in` already reads `argv` for that case on Windows (`foreground.rs:254-266`). The group leader (pid == tpgid) is the first process of a pipeline. If the leader has exited and the group lives on, `/proc/<tpgid>` does not exist: report "something runs that cannot be named" (`Reading = None`, as today).
- **Pid reuse.** Record `starttime` (field 22) of the shell when the pid is first reported; if a later read of that pid has another `starttime`, or `tty_nr` of 0, drop the report and wait for a new mark.
- **Per reading, reads (read):** `stat` of the shell (1), and only if `tpgid != pgrp`, `cmdline` of the leader (1, plus `stat` if the chain's parent is wanted). Two to three files at most, and only while a command runs (`polled()`/`at_prompt`, `foreground.rs:62-67, 203-205`, which already skips a shell at its prompt).
- **Cost of a held handle** (not probed): opening the shell's `stat` once and re-reading from offset 0 would skip the open and walk. Whether `p9rdr` then serves a cached page (a stale `tpgid`) is unknown: test it (section 8).

## 4. Guards the constraints need

- **No boot.** Read the share only when the tab's `wsl.exe` session is alive (`Session::has_exited()` false, the check `polled()` makes before every reading), because a live `wsl.exe` session keeps its distro running (read: Microsoft's systemd page says services do not keep an instance alive, implying sessions do; not probed), and re-check just before the first read after a restart. Residual race: the session ends between the check and the open, and `p9rdr` starts the distro. It is a window of one read, and **not closed** by anything found; list it as a limit. A stronger guard is to enumerate `\\wsl.localhost\` (documented: lists running distros, Microsoft Learn release notes build 18342; same service call as the start path, not probed for whether it boots) once per reading before the read; I do not recommend it without a probe.
- **The distro name comes from the profile's `-d`, else from `HKCU\...\Lxss\DefaultDistribution` plus `DistributionName`** (proven readable), **never from the shell**. `$WSL_DISTRO_NAME` is set by `init` in the session (`init.cpp:639`, `WSL_DISTRO_NAME_ENV`); the script may send it only as a cross-check. A forged or wrong name from a mark would otherwise open `\\wsl.localhost\<name>` and could start that other distro.
- **Nothing is run in the distro:** the only addition inside is one `printf` in a script that already runs. No new process, no listener.
- **A foreground report never relaxes #411's prompt-state gate** (input is allowed only at the local shell's attested `Prompt`). It names a program for the row, and nothing else.
- **WSL 1:** same share, same read; whether `tty_nr` and `tpgid` are filled in by the `lxcore` `/proc` is **not found** and **not probed** (WSL 1 is not available on this PC, proven). WSL 1 Linux processes are "subsystem processes" that Windows tracks (Microsoft Learn, "Windows kernel-mode process and thread manager"); whether a Toolhelp snapshot lists them under `wsl.exe`, and so whether `proctree.rs` would see them already, is **not probed**. Until someone with WSL 1 runs section 8, the answer for WSL 1 is "unknown", and the code must read "cannot be named" (no row change) when `tpgid` is 0 or `/proc/<pid>` is missing, never guess.

## 5. Options compared

| | A: Windows only (process tree) | B: script reports its pid once, Windows reads procfs over the share | C: helper in the distro reports the foreground itself (OSC mark) | D: `wsl.exe --exec` per reading |
|---|---|---|---|---|
| Boots a stopped distro | no | not with the guard; a one-read race (limit) | no | yes if stopped |
| Per-reading process | none | none (file reads) | a **fork per tick** unless the loop is a shell builtin (bash `read -t 1 -u <fd>`; zsh `zselect`; fish has no timed `read`, so it must fork `sleep`) | one Windows and one Linux process |
| Runs something the person did not start | no | no (one `printf` in the script already running) | **yes**: a long-lived background process per tab, shown in `jobs` and in the "stopped jobs" exit warning unless it is a disowned subshell | yes |
| Uses the typed line | no | no | no | no |
| Sees a harness in front | no (only `wsl.exe`) | yes: `cmdline` of the leader (`node` + script for npm agents) | yes | yes |
| Sees `ssh box` in front | no | yes: leader `cmdline` is `ssh`; **`ssh box &` is not in front** (not `tpgid`) | yes, same | yes |
| WSL 1 | n/a | unknown (`/proc` fidelity not probed) | works if the script runs | works |
| Terminal stream | none | none (the pid comes once; foreground is a file read, not output) | a background loop writes OSC into the tab while a TUI draws: a write can split another program's escape sequence unless it is a single `write` and only on change; two writers on one pty | none |
| A prompt-time hook alone | | | **cannot work**: at the C mark the program has not started, so a hook can only report `$$` | |

**Verdict:** B; C only if B's discriminator fails. The discriminator is whether the share returns procfs content for a real tab shell's `tpgid` and `cmdline`, cheaply and fresh. Proven so far: it returns procfs text and is about 4 ms a read here (section 2). Not proven: the tab's `tpgid` (pid namespace, section 2), freshness of a held handle, and WSL 1.

### The threat model, against the nonce note

- **B puts nothing about the foreground on the terminal.** Only the pid crosses it once, and it is the shell's, in the attested `633;P;...;<nonce>` form of `2026-12-09-prompt-marker-nonce.md` (a per-tab secret, cleared from the environment by the script, forwarded by neither `ssh` nor nested shells). A remote shell, a server banner or a `cat`-ed file cannot forge it, so cannot point Marshell at another pid.
- **Without the nonce work** (if #400's nonce does not land) the pid mark would be unattested and a remote shell could name any pid of the distro, which names a wrong program on the row. B should wait for the nonce or ship with the pid mark accepted only before the first prompt and only once. It cannot make `ssh` look in front, because the row says ssh only when the read finds an `ssh` as the group in front, and a remote cannot move `tpgid`.
- **Local code running as the same user** can read the share and `/proc` itself, and forge anything the nonce guards (the nonce note's section 2: the nonce is readable from `/proc/<ppid>/environ`, proven there). B does not worsen that.
- **C** would write foreground marks into the stream: they carry the nonce too, and have the stream hazards above. A forged one would have to know the nonce.

## 6. Recommended design (B)

1. **Script:** after its first prompt, once, emit `633;P;LinuxPid=<$$>;<nonce>` (and optionally `WslDistro=$WSL_DISTRO_NAME;<nonce>`, a cross-check only). bash and zsh: `$$` is a builtin, no fork; fish: `$fish_pid`. Re-emit after `exec` of another shell (the pid is the same) is not needed; the `starttime` check covers reuse. `crates/core/shell/marshell.{bash,zsh,fish}`; the WSL dispatcher (`shell.rs:145-162`) `exec`s the shell, so `$$` is the dispatcher's own pid and the relay's child.
2. **Scanner:** a new attested `P;LinuxPid=` mark sets `Session.linux_pid`, set once and cleared when the session restarts. Only a WSL tab accepts it.
3. **`Session::foreground_chain_pids`** gets a WSL branch: path = `\\wsl.localhost\<profile distro>\proc\<pid>\stat` then `cmdline`, returning `Vec<(pid, name)>` as `foreground.rs:254` expects; `name` through `detect::program_name` from `cmdline`'s argv0, and `agent_in`'s `argv` closure reads the leader's `cmdline` for `node`. Return `None` ("cannot be read, keep the row") when the file is missing, `tpgid` is 0, or `starttime` changed.
4. **ssh:** an `ssh` leader is "in front" without the nonce rule's `Run`-state guess, because `tpgid` is the front. Apply the `ssh.rs` "opens a remote shell" test to its `cmdline` (a remote command or `-N` is not a shell) **(#409 wip; not on the base)**.
5. **Guards:** section 4. **The typed line is not read** for WSL tabs: `foreground_of`'s `command_line` fallback (`foreground.rs:290-307`) must not be passed one for a WSL tab, or the program is never named from it (the base takes it today only when no process could be read; for WSL tabs that would show the typed line, which #406 and #409 moved away from).
6. **Row:** a recognised harness in front names the row (`Foreground.agent`); an unrecognised program shows its `argv0` name; "cannot be read" keeps today's `wsl.exe` row.

Files: `crates/core/shell/*`, `crates/core/src/pty/osc133.rs` (the one mark), `crates/core/src/pty/session.rs` (a `Linux` branch in `foreground_chain_pids`, cfg `windows` + a WSL tab), a small `crates/core/src/pty/wslproc.rs` (read, parse after `)`, `starttime`), `foreground.rs` (no change to the rule; the WSL tab's chain comes from the new branch).

## 7. Test cases (unit tests on the parser can run now; the rest need a running distro and a real tab)

Parser (no distro): `stat` after the last `)` with spaces and parentheses in `comm`; `tpgid` 0, -1; missing file; `starttime` change; `cmdline` with NULs, empty, and 4 KB.

Live, in a WSL tab (**not run**: no tab shell existed in the one running distro):
- at the prompt: `tpgid == pgrp`: no foreground, no `cmdline` read.
- `claude` (native binary): leader `cmdline` names it. An npm `claude`: `node` and a script path (name through `argv`).
- `ssh box` (to a host the tester controls): `ssh` in front. `ssh box &`: not in front. `ssh box`, Ctrl+Z, `bg`, `fg`: front only while foreground.
- a pipeline `a | b`: leader is `a`; `a` exits before `b`: leader missing: "cannot be named".
- `sudo claude`: `sudo` is the leader; `cmdline` names `sudo`, not the agent (a limit; reading its child needs `children`).
- a nested `bash`: names `bash`. `tmux`: names `tmux`, and the agent inside it is **not** seen (a limit).
- the tab closing during a read; the distro being terminated by `wsl --terminate` while a tab is open: no read after the session ends, and **assert the distro stays stopped**.
- a distro whose `/proc` is mounted `hidepid=2`: `cmdline` unreadable: "cannot be named".
- WSL 1 distro: `tpgid` filled in? (unknown).
- timing: 100 readings of `stat`, a held handle vs reopen, to see the cost and whether the handle returns a stale value.

## 8. Probe recipe for someone with a running WSL distro and a tab (what I could not do)

1. In a tab of a **running** distro: `echo $$` (pid P) and `ps -o pid,pgid,tpgid,comm -p $$` (all in the distro).
2. From Windows, PowerShell: `wsl.exe -l --running` (must list it), then `Get-Content \\wsl.localhost\<distro>\proc\P\stat`. Compare field 5 and 8 with `ps`. If `pgrp` and `tpgid` read 0, the share's server cannot see the tab's groups (the pid-namespace case): option B fails and C is the fallback.
3. Run `sleep 300` in the tab, repeat: `tpgid` must change to the `sleep`'s pid, and `\\wsl.localhost\<distro>\proc\<tpgid>\cmdline` must show `sleep`, `300`.
4. Time 100 reads; open one handle and `Seek` to 0 and re-read around the `sleep` starting and ending: is the value fresh?
5. Repeat on a WSL 1 distro.

## What changes in earlier notes

- `2026-12-09-prompt-marker-nonce.md`, section 4, the row "WSL tab: `ssh box` inside the distro ... the attested `E;<line>` is the only source" and the paragraph "WSL" that follows: that relies on the typed line, which #400's ruling 4 and ruling 3 of 2026-12-09 on #408 refuse. This note replaces it with the foreground group read from procfs (`tpgid`), and `ssh box &` in WSL is then not in front without the shell-builtin limit.
- `2026-12-08-ssh-tabs.md`, line 26: "Reading `/proc` through `wsl.exe` would be a new, heavier mechanism; not recommended" still stands for `wsl.exe`. The share is a different mechanism: no process, about 4 ms a read here, a start-the-distro risk guarded by the live session.
- `2026-10-31-wsl-agents-live-check.md`, limit 5 ("before the first hook a WSL row names Windows interop children, such as `wslhost`"): with B the leader's `cmdline` replaces the Windows interop child. Not tested.

## Not found, not probed

- **A real tab's `tpgid` over the share**: the running distro had only WSL's own four processes, and I started nothing. The pid-namespace question (section 2) is open.
- **Freshness of a held handle**, and `p9rdr` caching: closed source (WSL docs list `P9rdr.sys` and `p9np.dll` as not open sourced).
- **WSL 1**: not available here; `tpgid` in `lxcore` `/proc`, and whether Windows lists WSL 1 processes under `wsl.exe`, not found.
- **Whether `\\wsl.localhost\` enumeration starts a distro**: docs say it lists running ones; not probed.
- **A helper's real cost** (option C) in each shell: not built.
- **hidepid / `children`** on other distros' `/proc`.
- Scratch: `...\scratchpad\scout-wslfg\init.cpp` (WSL `init.cpp` at the pinned commit, for reading). No other file was written, no profile touched, nothing killed, no remote host contacted.
