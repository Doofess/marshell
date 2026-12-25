# Naming the program in front inside a WSL tab: the mechanisms compared (#432)

From the owner's claude.ai Project, 2026-12-10; copied into the repo on 2026-12-10 with names removed.

Date: 2026-12-10. A read-only study. It builds on the two notes of 2026-12-09 now in the repo: `docs/research/2026-12-09-wsl-foreground-program.md` (the "first note", which ran probes on a Windows PC) and `docs/research/2026-12-09-wsl-foreground-independent-study.md` (the "second note"). It also builds on the owner's four rulings on #432 (2026-12-09). It adds what those notes left open: the pid-namespace question, WSL 1, the shell-mark plumbing that has landed since, and a mechanism-by-mechanism verdict.

Code read: `current-directory-400` at `d6e611d` (with #434's nonce and #423's WSL dispatcher merged), and `main` at `85c3a77`.

Sources:
- microsoft/WSL source and its `doc/docs/technical-documentation/*.md`, cloned 2026-12-09.
- The WSL 2 kernel, `microsoft/WSL2-Linux-Kernel` branch `linux-msft-wsl-6.6.y`: `fs/proc/array.c`, `fs/proc/base.c`, `arch/x86/configs/config-wsl`.
- Linux man pages proc_pid_stat(5), tcgetpgrp(3), credentials(7) and pid_namespaces(7).
- Microsoft Learn: WSL file systems and interop.
- UAPI.15 (OSC 3008).

Marks:
- **verified (source)**: read in the code named.
- **verified (probe)**: run on a Windows PC, as recorded in the first note.
- **verified (doc)**: stated by a primary doc.
- **inferred**: reasoned, not run.
- **open**: only a run settles it.

---

## 1. Answer

1. **Windows has no API that lists a distro's processes or its terminal's foreground group.** The only cheap read-only window is WSL's own Plan 9 file share, `\\wsl.localhost\<distro>\…`. It serves the distro's `/`, `/proc` included (verified (source); verified (probe): about 4 ms a read, and text came back from a size-0 procfs file).
2. **Recommended mechanism, unchanged:** the tab reports the shell's Linux pid once, in a nonce-attested mark. Marshell then reads `proc\<shell>\stat` (`tpgid`) and the leader's `cmdline` through the share, only while the tab's command runs. No process is started on either side per reading. Nothing runs that the person didn't start, and the typed line is never read.
3. **New since the earlier notes: the pid-namespace worry is resolved in theory.** `/proc/<pid>/stat` reports `pgrp`, `session` and `tpgid` in the pid namespace of the procfs mount, not the reader's (verified (source), `fs/proc/base.c:803`, `array.c:518, 533, 535`). The first note read `pgrp=0` for WSL's own init processes, and that has a plain explanation: a process created with `CLONE_NEWPID` keeps its parent's group and session, which live outside the new namespace and so show as 0. A tab's shell is made by `forkpty`, which calls `setsid` inside the distro's namespace, so its numbers are real (verified (source); the result is inferred until a tab's `tpgid` is read once, ruling 1's check).
4. **Simplest place for the pid report:** the WSL dispatcher. It now holds the tab's nonce in `$n` (`shell.rs:193-211` on `current-directory-400`) and `exec`s the shell under the same pid. So one `printf` there covers bash, zsh, fish and shells with no Marshell script. That `printf` is a dash builtin, so it forks nothing.
5. **WSL 1:** the same share and the same reads. Whether WSL 1's emulated `/proc` fills `tpgid` is still **open**, because the probe PC can't run WSL 1. The code must read "can't be named" when `tpgid` is 0 or the file is missing.

---

## 2. The mechanisms

Rules (#432 and the ask): don't boot a stopped distro; no process per reading; run nothing the person didn't start; never the typed line; WSL 1 and 2.

### 2.1 `/proc` reads through `\\wsl.localhost` (or `\\wsl$`): recommended

**How it works (verified (source)):** each distro's `init` starts a Plan 9 server (`src/linux/init/plan9.cpp`, `StartPlan9Server`, called from `config.cpp:898-901`). It opens `/` (`plan9.cpp:210`) and serves it. Windows' `p9rdr.sys` mounts it as `\\wsl.localhost\<distro>` and `\\wsl$\<distro>`. A walk into another mount is refused only for drvfs, 9p and virtiofs (`src/linux/plan9/p9file.cpp:239-260`), so procfs is served. Files are read as the distro's default user (`service/exe/LxssInstance.cpp:903`, `WslCoreInstance.cpp:571`; `p9util.cpp:230-246` switches the thread's uid).

**Transport (verified (doc)):** "In WSL1 distributions, plan9 serves its filesystem through a unix socket … In WSL2 distributions, plan9 runs its filesystem through an hvsocket" (`doc/…/plan9.md`).

| | |
| --- | --- |
| Cost | 2 to 3 small file reads per reading (shell `stat`, leader `cmdline`, plus `stat` for the session check), and 2 more per wrapper level through `task/<pid>/children` (`CONFIG_PROC_CHILDREN=y`, verified (source), `config-wsl:7055`). About 4 ms a read on the probe PC (verified (probe)). Readings happen only while a command runs (`polled`, `foreground.rs`). No process anywhere. |
| Reliability | `tpgid` is the kernel's own foreground group: "the ID of the foreground process group of the controlling terminal of the process" (proc_pid_stat(5)). So `ssh box &`, Ctrl+Z, `bg`, `fg` and `ssh -f` come out right by definition. `cmdline` is the program's own argv, so `node`, `bun` and `deno` scripts are named as #406 and #422 name them. Open: whether a held file handle is served stale by `p9rdr` (closed source); reopening per read avoids the question. |
| Safety | Read-only. The share runs as the default user and sees only what that user may. `stat` and `cmdline` are world-readable unless `/proc` is mounted with `hidepid`. **Boot hazard:** opening a stopped distro's share starts it ("calls into wslservice.exe via COM to start the distribution", verified (doc), `plan9.md`). Guards are in section 3. |
| WSL 1 vs 2 | Same server code, same paths. WSL 1 runs the server only when automount or an fstab mount is on (verified (source), `config.cpp:890-901`). Both turn it off with `[fileServer] enabled=false` (verified (source), `WslDistributionConfig.h:35`). WSL 1's `tpgid` and `children`: open. |

**Pid namespaces, the first note's open question:**
- `proc_single_show` hands `do_task_stat` the namespace of the procfs **mount** (`ns = proc_pid_ns(inode->i_sb)`, `base.c:803`). `tpgid`, `sid` and `pgid` are translated into it (`array.c:518, 533, 535`) (verified (source)).
- So what the Plan 9 server's own namespace is doesn't matter. What matters is that it walks into the distro's own `/proc`, which it does: the probe read pid 1 as `init-systemd`, the distro's own init (verified (probe)).
- The zeros the probe saw for pids 1, 2, 3 and 8: WSL launches each distro's init with `CLONE_NEWPID` (verified (source), `main.cpp:3111-3132`). A child keeps its parent's process group and session, and those ids belong to the parent namespace, so they show as 0 inside the new one (pid_namespaces(7); credentials(7) for inheritance). That is the reason, and it says nothing about a reader in another namespace (inferred from those sources).
- A tab's process on WSL 2 is made by the relay's `forkpty` (verified (source), `init.cpp:1655`). `forkpty` gives the child a new session and the pty as its controlling terminal (forkpty(3) through login_tty(3)), all inside the distro's namespace, so `session`, `pgrp` and `tpgid` are real numbers there (inferred; ruling 1's check confirms).
- A systemd distro: systemd and WSL's init share the distro's one pid namespace, forked in `init.cpp:2454-2470` (verified (source)). Tabs are under the same relay path (inferred).

### 2.2 A long-lived helper the tab already owns

The dispatcher, or the shell's script, starts a background process in the distro. That process holds the tab's tty, polls `tcgetpgrp`, and reports changes.

| | |
| --- | --- |
| Cost | Linux has no event for a change of foreground group: procfs has no inotify, and `poll` on a tty doesn't signal it (inferred from tcgetpgrp(3) and proc(5), which name no notification). The netlink proc connector does report forks, execs and exits, but it needs `CAP_NET_ADMIN` (connector docs), which a user's helper lacks. So the helper must poll. The loop forks a `sleep` each tick unless it is a builtin wait, such as bash `read -t` or zsh `zselect`; fish has none (first note, section 5). |
| Reliability | Good: it reads the same kernel fact, from the inside. |
| Safety | Breaks "run nothing the person didn't start": an extra process lives in every WSL tab. It shows in `jobs` and in the "There are stopped jobs" warning unless it is disowned. A background writer to the tty can split a TUI's escape sequence. Under `stty tostop` it gets `SIGTTOU`. The alternative, a side channel such as a file under `/mnt/c` or an interop socket, adds a writer that Marshell must trust. |
| WSL 1 vs 2 | Works on both, if the script runs. |
| Verdict | Fallback only, and only if 2.1's check fails. |

### 2.3 `tcgetpgrp` on the pty side

`tcgetpgrp(fd)` needs a descriptor for the terminal itself (tcgetpgrp(3)). Where is that terminal?

- **WSL 2:** the relay, a WSL process in the distro, holds the pty master (`forkpty`, `init.cpp:1655`). It streams bytes to `wslservice.exe` over hvsockets, and from there to `wsl.exe` (verified (doc), `relay.md`: "Relay standard file descriptors … information about the terminal (for instance when the terminal window is resized) … Notify Windows when the Linux process exits"). Its channels carry data, window size and exit. No message asks for the foreground group (verified (doc); a message list check in `lxinitshared.h` is inferred to match).
- **WSL 1:** the session leader holds an emulated console tty bound to the Windows console (verified (source), `SessionLeaderEntry`, `init.cpp:3338-3376`: `setsid` then `TIOCSCTTY`).
- **On Windows:** Marshell holds only the ConPTY around `wsl.exe`. ConPTY has no notion of a Linux process group (inferred: no ConPTY API names one).
- **Verdict:** Marshell can't call `tcgetpgrp` on the pty that matters, because the pty lives in the distro. Only code in the distro can (that is 2.2). Reading `tpgid` from `stat` (2.1) is the same kernel value, `tty->pgrp` (`array.c:518`), reached without code in the distro. So 2.1 **is** "tcgetpgrp on the pty side", done through a file.

### 2.4 Shell-integration marks

| Kind of mark | Gives | Verdict |
| --- | --- | --- |
| The typed line (`633;E`) | What the person typed | Ruled out (#406, #409, #400 ruling 4) |
| systemd's OSC 3008 `type=command` | `cmdline`: "the full command line of the invoked command", as the shell invokes it (verified (doc), UAPI.15), and only on distros with systemd 257+ and its `profile.d` script | The typed line again. A hint for the ssh row's remote part only, as #409 uses it |
| A mark at `preexec` or `PS0` naming the program | Nothing yet: the program hasn't started when the hook runs (first note, section 5) | Can't work |
| **The shell's pid, once** (`$$`) | The key that makes 2.1 work | **Recommended, as the carrier only** |
| The window title (OSC 0/2) | Whatever the program sets | Spoofable and inconsistent. Not a naming source |

The pid mark, given what has landed:
- **Where:** in the dispatcher, before its `case`, using the nonce it already holds:
  `printf '\033]633;P;LinuxPid=%s;%s\033\\' "$$" "$n"`
  `sh -c` keeps its pid through `exec "$s"`, so `$$` is the shell's pid on every branch, the `*)` fallback included (inferred from POSIX `exec`). A launch line, `wsl.exe --exec bash -lc "<line>; exec bash -l"`, takes the same `printf` at its front; `$$` is that `bash -lc`, and `exec bash -l` keeps it.
- **Attestation:** the nonce (#434), plus position. Accept the first `LinuxPid` of a generation only, before the first attested prompt mark, and only in a WSL tab. A `cat`-ed file, a nested shell or a remote prompt has no nonce (#434's design).
- **The distro name** comes from the profile's `-d` or `HKCU\…\Lxss\DefaultDistribution`, never from the mark. A forged name would open, and so start, another distro (first note, section 4; adopted on #432). `$WSL_DISTRO_NAME` (verified (source), `config.cpp:884`) may be sent as a cross-check only.
- **What the mark can't do:** move `tpgid`. A forged pid can at most point at a process on the same tty and in the same session, which the session and tty check in 3.2 rejects. The input gate (#411) never reads it.

### 2.5 `wsl.exe` and WSL interop

| Channel | Verdict |
| --- | --- |
| `wsl.exe -d X --exec cat /proc/…` or `ps` per reading | A Windows process and a Linux process per reading (the relay `forkpty`s each time), and it starts a stopped distro. Breaks the cost rule and the boot rule |
| `wsl.exe -l --running` | Lists without starting (first note, proven). One `wsl.exe` per call, so a guard after a failed read only (ruling 3) |
| WSL interop (`$WSL_INTEROP`, `/run/WSL/<pid>_interop`) | Goes one way, Linux to Windows: it lets `/init` ask Windows to start a `.exe` (verified (doc), `interop.md`). It offers no query into Linux. Not usable |
| `wslapi.dll` and `wslservice` COM | Register, launch and configure. No process list (first note, not found) |
| WSL plugins | A DLL loaded into the WSL service. Runs code the person didn't start. Out |

---

## 3. Design notes beyond the earlier notes

### 3.1 Never booting a distro (ruling 3 applied)

- Read only while the tab's own session is alive (`!session.has_exited()`), only after an attested `LinuxPid` for this generation, and only from the profile's distro.
- After any failed read of the shell's `stat`, stop for this generation. If readings should resume, confirm with `wsl.exe -l --running` first (ruling 3).
- The accepted residual: one read can start a distro whose shutdown began between the liveness check and the open.

### 3.2 One reading

1. `proc\<P>\stat`. Parse after the last `)`. Take `pgrp` (5), `session` (6), `tty_nr` (7), `tpgid` (8) and `starttime` (22). Remember `session`, `tty_nr` and `starttime` the first time.
   - `starttime` changed or `tty_nr == 0`: drop the pid.
   - `tpgid == pgrp` or `tpgid <= 0`: nothing in front.
2. `proc\<tpgid>\stat`. Its `session` and `tty_nr` must match the shell's, or the pass names nothing.
3. `proc\<tpgid>\cmdline`, split on NUL. If the leader has exited (no file), something runs that can't be named, so keep the row.
4. Optional: walk `task\<pid>\children` (newest by `starttime`, up to `MAX_DEPTH`) for `npx`, `pnpm dlx`, `bunx` and `sudo`.
5. Hand the chain and the argv reader to `foreground_of` and `agent_in`. When a hook and the reading disagree, the reading wins (ruling 2).

Give the WSL reads a deadline per pass, so a slow share can't hold up other tabs.

---

## 4. WSL 1 vs WSL 2

| | WSL 2 | WSL 1 |
| --- | --- | --- |
| Who makes the tab's process | The relay `forkpty`s a pty child (verified (source)) | The session leader forks; the child runs on the session leader's emulated console tty (verified (doc), `session-leader.md`; source `init.cpp:3338-3376`) |
| Plan 9 server | Always, unless `fileServer.enabled=false` (verified (source)) | Only with automount or fstab, plus the same switch (verified (source)) |
| `tpgid`, `pgrp` in `stat` | Real kernel values in the distro's namespace (verified (source) for the kernel; a tab's own reading still open) | **Open**: lxcore emulates procfs. Job control works there (inferred), so it tracks a foreground group, but whether `stat` shows it isn't known |
| `task/*/children` | Yes (`CONFIG_PROC_CHILDREN=y`, verified (source)) | **Open** |
| Pid namespace | One per distro; the share sees it (verified (probe): pid 1 is the distro's init) | No namespaces (inferred) |
| Probe PC | Probed | Not installable there ("WSL1 is not supported with your current machine configuration", verified (probe)) |

---

## 5. Test cases

These add to section 5 of the second note and section 7 of the first, without repeating them.

1. **Namespace sanity** (ruling 1's check): a tab's shell `stat` read through the share shows nonzero `pgrp`, `session` and `tpgid`, and they equal `ps -o pid,pgid,sid,tpgid -p $$` inside the distro. Do it on a plain distro and on a systemd one.
2. **The dispatcher mark:** for bash, zsh, fish and `dash` as the login shell, the first attested mark is `LinuxPid=<pid>`, and `<pid>` equals `$$` inside the shell.
3. **Launch line:** `wsl.exe --exec bash -lc "<line>; exec bash -l"` reports one pid, and after the line ends the left-behind shell's prompt reads `tpgid == pgrp`.
4. **Forgery:** a `LinuxPid` without the nonce, after the first prompt, a second one, or one in a non-WSL tab: each is ignored.
5. **Stale handle:** reopen per read, compared with a held handle across `sleep 5` starting and ending, so the result shows whether `p9rdr` caches.
6. **Boot guard:** run `wsl -t <distro>` while a tab runs `sleep 100`. Afterwards, `wsl -l --running` doesn't list the distro, and Marshell opened nothing under its share after the session ended.
7. **`fileServer.enabled=false`:** nothing is named, no error shows, and the pass isn't delayed past its deadline.
8. **WSL 1** (a machine that has it): items 1 and 2, and whether `children` exists.

## 6. Known limits

- A typed `wsl` in a PowerShell or cmd tab has no dispatcher, no pid and no name.
- `tmux` and `screen` show only themselves (as on native Linux).
- `/proc` mounted with `hidepid`, with the tab run as a non-default user: not named.
- `fileServer.enabled=false`, or WSL 1 with automount and fstab both off: not named.
- A program that rewrites its own title (`process.title`) is named by its own claim, as on Windows and Linux.
- The shutdown race (ruling 3).
- WSL 1 is unverified until someone with WSL 1 runs test 8.

## 7. What this note changes in the earlier ones

- First note, sections 2 and 8, "the pid-namespace case": the kernel reports `stat` in the procfs mount's namespace, and the zeros come from init's `CLONE_NEWPID` inheritance. So a 0 for a **tab's** shell would mean a WSL bug or a WSL 1 gap, not a namespace mismatch.
- First note, section 6, item 1 (emit from the bash, zsh and fish scripts after the first prompt): emitting from the dispatcher instead is simpler since #423 put the nonce there, and it also covers shells with no script.
- Second note, section 4.1: the distro name comes from the profile or registry, never from the mark (first note, adopted on #432).

Sources:
- microsoft/WSL source (`src/linux/init/{plan9,config,init,main}.cpp`, `src/linux/plan9/{p9file,p9fs,p9util}.cpp`, `src/windows/service/exe/{LxssInstance,WslCoreInstance}.cpp`) and technical docs (`plan9.md`, `relay.md`, `session-leader.md`, `interop.md`, `init.md`): https://github.com/microsoft/WSL
- WSL 2 kernel 6.6: https://github.com/microsoft/WSL2-Linux-Kernel (branch `linux-msft-wsl-6.6.y`)
- Man pages: proc_pid_stat(5), tcgetpgrp(3), forkpty(3), pid_namespaces(7), credentials(7): https://man7.org/linux/man-pages/
- wsl.dev plan9 page: https://wsl.dev/technical-documentation/plan9/
- Microsoft Learn, WSL file systems: https://learn.microsoft.com/windows/wsl/filesystems
- UAPI.15 OSC 3008: https://uapi-group.org/specifications/specs/osc_context/
