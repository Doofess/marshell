# WSL tab foreground via `\\wsl.localhost\<distro>\proc`: tests 1 and 5 run on this PC (#432)

Date: 2026-12-10. Read-only probes for the design in section 2.1 of the mechanisms study (`2026-12-10-wsl-foreground-mechanisms.md`, kept outside the repo) and `2026-12-09-wsl-foreground-program.md`. It runs the study's section 5, test 1 (namespace sanity) and test 5 (stale handle), and times a read. The owner's 2026-12-10 ruling that WSL 1 is unsupported applies, so nothing here concerns WSL 1.

Marks: **verified** (command and output given) or **inferred**.

**This PC:** WSL 3.0.5.0, kernel 6.18.58.1-microsoft-standard-WSL2, Windows 10.0.26300.10075. Distros: `Ubuntu` (26.04.1, WSL 2, default, `systemd=true` in `/etc/wsl.conf`, pid 1 is `systemd`) and `docker-desktop` (WSL 2).

## 1. Answer

1. **Test 1 passes.** Through the share, a tab-style shell's `stat` shows nonzero `pgrp`, `session` and `tpgid`. `pgrp` and `session` equal `ps`, and `tpgid` equals the foreground group of the moment, and it changes to the `sleep` group while `sleep 30` runs. The distro was systemd-based. **No non-systemd distro was probed** (see section 5).
2. **Test 5: no stale content.** A handle held open and rewound (`Seek(0)`) gave the same bytes as a fresh open on every read, across the start and the end of a foreground change. 0 mismatches in 30 pairs, plus the `sleep 30` check. A held handle read again without a rewind returns 0 bytes (EOF), so a held handle must seek to 0 first.
3. **Time per read:** 0.83 ms for a fresh open, read and close of `stat`; 0.47 ms for a held, rewound read; 1.01 ms for a fresh `cmdline` read. That is lower than the first note's 4 ms.
4. **One correction to the test's wording.** "Equal to `ps -o pid,pgid,sid,tpgid -p $$` inside the distro" holds for `pgid` and `sid` only. `ps` itself runs as the foreground group, so in-shell `ps` prints its own group as `tpgid` (475 below), not the shell's idle value (473). The shell's own idle value is read with a builtin (`read < /proc/$$/stat`, no fork), and the foreground value is checked with `ps` from a second `wsl.exe` session. Both agree with the share.

## 2. Setup (verified)

- **Distros were stopped at the start** (`wsl -l -v`: `Ubuntu Stopped`, `docker-desktop Stopped`). I had to start `Ubuntu`: it was started by the first probe command (`wsl -d Ubuntu -- bash -i`). Nothing else was started. `docker-desktop` was left stopped (it is Docker's internal distro, not a place for probes). No `wsl --shutdown` or `wsl -t`. After the runs `Ubuntu` is `Running` (WSL's idle timeout will stop it). A `login -- home_office` / `-bash` on `pts/1` (pid 397) appeared after the distro booted; it is not mine and was left alone.
- **How the shell got its pty.** `wsl.exe -d Ubuntu -- bash --norc -i`, started from a PowerShell script with stdin, stdout and stderr redirected to pipes. Even so, the shell has a controlling terminal: `ps` printed `TT pts/0` and `tty_nr=34816` (major 136, minor 0), and `SID == PID`. That is what a relay `forkpty` gives (inferred from the `forkpty` source reading in the study: `setsid`, then the pty as the controlling terminal). A shell started by Marshell's ConPTY would take the same relay path, but I did not run one under ConPTY. **Inferred** that it is equal.
- **Shell pid:** learned once from `echo SHELLPID=$$`. Path read: `\\wsl.localhost\Ubuntu\proc\<pid>\stat`, with `[IO.File]::ReadAllText` (fresh) and a `FileStream` opened `Read`, share `ReadWrite,Delete` (held).
- Writes: the probe script and its outputs are in `%TEMP%\marshell-scout\wsl-foreground\` (`probe.ps1`, `run2.txt`). Nothing was written inside the distro. The only processes started in it were `bash`, `ps`, `sleep`, and one `kill` of the `sleep` I had started, by pid.

## 3. Test 1: namespace sanity (verified, run 2)

Shell: `bash --norc -i`, pid 473, run under `wsl.exe` pid 15316.

**Idle.** In-shell builtin read, `read -r L < /proc/$$/stat`, then `ps -o pid,pgid,sid,tpgid,tty,cmd -p $$`:

```
BUILTIN 473 (bash) R 469 473 473 34816 473 4194560 ...
    PID    PGID     SID   TPGID TT       CMD
    473     473     473     475 pts/0    bash --norc -i
```

The builtin read (no fork, so the shell itself is foreground) gives `pgrp 473, session 473, tty_nr 34816, tpgid 473`. `ps` gives `pgid 473, sid 473` and `tpgid 475`, which is `ps`'s own group (it was the foreground group while it ran).

**Through the share, idle** (after `ps` ended):

```
473 (bash) S 469 473 473 34816 473 4194560 736 420 ...
state ppid pgrp session tty_nr tpgid starttime
S     469  473  473     34816  473   9749
```

`pgrp 473 = pgid`, `session 473 = sid`, `tpgid 473 =` the builtin's idle value. All nonzero.

**While `sleep 30` ran** in that shell:

```
share:   S 469 473 473 34816 483 ...     (pgrp 473, session 473, tpgid 483)
ground truth, a second wsl.exe session: ps -o pid,pgid,sid,tpgid,tty,stat,cmd -s 473
    473     473     473     483 pts/0    Ss   bash --norc -i
    483     483     473     483 pts/0    S+   sleep 30
```

`tpgid` went from 473 to 483, and 483 is `sleep`'s pgid and pid. The leader's own `stat` through the share: `ppid 473, pgrp 483, session 473, tty_nr 34816`, so the section 3.2 checks (leader `session` and `tty_nr` equal the shell's) pass. `cmdline` of pid 483 through the share: `sleep<NUL>30<NUL>`.

**After the `sleep` ended**: share `tpgid 473` again.

An earlier run (run 1, same script with the wrong ground-truth call, which threw) showed the same pattern for shell 339: idle `tpgid 339`, in `sleep 30` `tpgid 438`, `ps` in-shell `tpgid 430` (its own group).

**Namespace.** The distro is a systemd one, and pid 1 shows as `1 (systemd) S 0 1 1 0 -1 ...` through the share (pgrp 1, session 1). WSL's own `/init` processes (pids 2, 3, 8) show `pgid 0 sid 0` in `ps -e` inside the distro, which matches the first note's zeros and the `CLONE_NEWPID` explanation. A tab's shell is not affected: its numbers are real. So the study's inferred claim holds on this PC (verified).

## 4. Test 5: stale handle (verified, run 2)

- Held handle opened while the shell was idle (`tpgid 473`). First read: 317 bytes. A second read with no rewind: **0 bytes**.
- During `sleep 30`: the held handle rewound with `Seek(0,'Begin')` returned `tpgid 483`, byte-for-byte equal to a fresh open (`held==fresh: True`). A second handle opened mid-sleep also equalled the fresh read.
- After the `sleep` ended: held and rewound `tpgid 473`, equal to fresh.
- Poll of `sleep 5; echo SLEEP5DONE`, every 250 ms for 8 s, a fresh read and a held rewound read per tick: `tpgid` was 2314 (the `sleep`'s group) from t=0.02 s to 4.88 s and 473 from 5.15 s on, **identical in both columns in all 30 rows; mismatch rows: 0**. The change shows within one tick on both.

So the Windows Plan 9 client did not serve stale content from a held handle in this run, as long as each read starts at offset 0. This does not prove it is never cached (`p9rdr.sys` is closed source), only that it did not here, with tick spacing of 250 ms and about 5 s of change. **Inferred:** reopening per read is still the safer choice and costs 0.36 ms more.

## 5. Time per read (verified, run 2, `Ubuntu` running, 300 reads each, Stopwatch)

| Read | Time |
| --- | --- |
| `stat`, fresh open, read, close | 0.83 ms |
| `stat`, held handle, `Seek(0)` and read | 0.47 ms |
| `cmdline`, fresh open | 1.01 ms (100 reads) |

One reading is `stat` of the shell, `stat` of the leader and `cmdline` of the leader: about 2.7 ms. The first note's 4 ms per read was an earlier, colder run. One timing run on one PC.

## 6. What this does not cover, and what it says to the design

- **Only one distro, and it is systemd.** The default distro is the systemd one, so the "default" and "systemd" cases are the same run. A non-systemd distro (a plain distro) is **not tested**: the only other distro is `docker-desktop`, which I did not boot.
- **Not under ConPTY or Marshell's dispatcher.** The shell was started by `wsl.exe` with piped stdio, not by Marshell. The dispatcher's `exec` of the shell and its `printf` mark were not run (study's tests 2 to 4).
- **A boot hazard seen in practice:** the first probe command started `Ubuntu` because the share and `wsl.exe` start a stopped distro. The study's section 3.1 guard stands.
- **Nothing contradicts the design.** Two refinements. (1) Test 1's wording about `ps -o ... tpgid` (answer, point 4). (2) A held handle needs `Seek(0)` before each read, or it returns 0 bytes: if Marshell keeps a handle, that is a must; reopening avoids it.
- **Fresh `cmdline`:** the `sleep` leader's argv came back NUL-separated through a size-0 file, as the first note found.
