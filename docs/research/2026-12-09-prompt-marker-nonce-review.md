# Telling a background ssh from one in front, and a remote prompt from the local one (2026-12-09)

_Written on 2026-12-09 by a second research agent, from the code and from the scout's note `2026-12-09-prompt-marker-nonce.md`._

A second, independent design for the problem in #409's ruling of 2026-12-09 11:18 UTC ("ask the shell": a per-tab random value in Marshell's own prompt marks). It was written from the code first, then compared with the local scout's note `docs/research/2026-12-09-prompt-marker-nonce.md` (section 9).

**Read only.** No code was changed and nothing was run against a real machine.

**Base:** `current-directory-400` at `ca90198` (it includes the scout's note, `f0ab129`). `crates/core/src/ssh.rs` and `registry/ssh.rs` (#409's work in progress) are **not** on that branch. Anything this note says about them comes from #409's criteria and the scout's note.

**Marks:**
- **verified (source)**: read in source at the branch head, or in OpenSSH source.
- **read (docs)**: taken from documentation.
- **inferred**: reasoned, not run.

Nothing here was run on Windows. The scout's PC probes are cited as theirs.

## 1. Answer

1. **The per-tab nonce is the right design, and on Windows it is the only clean one.** It does one job: it makes "the local shell is at its own prompt" a fact that a remote shell, a `cat`-ed file or a background writer can't fake. The rest follows from that. The rule "an ssh is in front when an interactive ssh is alive and the local shell is not at an attested prompt" is the same as the scout's.
2. **On Linux and macOS the kernel already answers.** `session.rs:906-918` reads the pty's foreground process group (`tcgetpgrp` through `process_group_leader`). That tells front from back exactly for `&`, Ctrl+Z, `bg`, `fg`, `-f` and ControlPersist (**verified source**). The nonce is a Windows answer, WSL included. On a native Linux tab it adds only the `cat`-ed-file and remote-prompt protection for #411.
3. **Six amendments to the scout's design.** Each is backed in the sections below.
   - **(a)** Don't bake the nonce literally into `PS1`/`PS0`. Many people `export PS1`, and then every child process inherits the nonce, and a nested `bash` prints valid attested prompts (section 4.2).
   - **(b)** Add `MARSHELL_NONCE/u` to `WSLENV`, not a bare name (section 4.3).
   - **(c)** Only an attested `A` puts the shell at `Prompt`. A `D` carries the exit code only (section 5).
   - **(d)** #411's gate needs more than "attested Prompt": a lost `C` mark leaves the state at `Prompt` while a program runs (section 7).
   - **(e)** The scout's WSL row is wrong. Today only `marshell.ps1` emits `633;E`, so a WSL bash, zsh or fish tab has no attested typed line, and an ssh inside the distro is not seen at all (section 6).
   - **(f)** The "shell loop beside a background ssh" limit is wider than a loop. It also covers `fg %1` of an older job, `wait` and `read`. And three of the named cases (`-f`, ControlPersist, Ctrl+Z) mostly can't happen with Windows OpenSSH (section 6).

## 2. How the code decides today (verified source)

- `Session` sets `running = false` on any `Finished` or `PromptStart` mark and `running = true` on `Executed` (`crates/core/src/pty/session.rs:574-586`). The scanner takes a `133;A|C|D` from anywhere in the stream (`osc133.rs:221-225`, `START = "133;"`).
- The watcher skips reading processes when `ever_executed && !command_running` (`server/foreground.rs:203-210`, `at_prompt`). So a remote shell's `133;A` or `133;D` makes the tab look idle while the local shell is still blocked in `ssh`. That is the hole #409 patched with `Look::ForSsh` and held reports.
- On Windows, the "foreground chain" is the **newest child at each level**, by creation time (`pty/proctree.rs:167-187`). It is not a foreground group: Windows has none.
- `Osc633Strip` drops every OSC 633 from recordings (`pty/record.rs:357-380`), so a 633 mark never replays from a recording file. OSC 133 is kept.
- The shell scripts emit:
  - `marshell.bash`: 133 C (PS0, or a DEBUG trap), D and OSC 7 from `PROMPT_COMMAND`, and A inside `PS1`. The guard `*'133;A'*` skips adding A when `PS1` already has one.
  - `marshell.zsh`: D, 7 and A (inside `PS1`, same guard) from precmd, and C from preexec.
  - `marshell.fish`: events only, so a prompt theme does not matter.
  - `marshell.ps1`: D, 7 and A from the wrapped `prompt`. C and `633;E` come from the wrapped `PSConsoleHostReadLine`, so with no PSReadLine there is no C at all.
  - cmd: `PROMPT` carries D, A and `9;9`, and **no C** (`shell.rs:136-142`).
- Delivery paths:
  - bash: `--init-file`, and the script sources the user's rc **first**.
  - zsh: a `ZDOTDIR` shim.
  - fish: `-C`, which runs after `config.fish`.
  - PowerShell: `-NoExit -Command`, which runs after `$PROFILE`.
  - WSL: `wsl.exe --exec /bin/sh -c <dispatcher>`, which `exec`s the user's shell (`shell.rs:145-162`, `:164-205`).

## 3. Options compared

| Option | Tells background ssh from front | Tells remote prompt from local | Shells | Cost | Verdict |
|---|---|---|---|---|---|
| **A. Per-tab nonce in attested 633 marks** (chosen) | Yes, through local state: at an attested prompt nothing local is in front | Yes | PowerShell 5.1 and 7, bash, zsh, fish, WSL; not cmd | One printf per mark, scanner change, env plumbing | **Recommend** |
| B. Host field (OSC 7 host, iTerm2 `RemoteHost`, OSC 3008 `type=remote`) | No | Only if the remote is honest and named differently. It fails on `ssh localhost`, and on a WSL distro whose hostname is the PC's (the owner's ruling 1 counts that as this PC) | any | none | Hint only, for the ssh row's remote part |
| C. Prompt hook reports `jobs -p` | Partly: stale after `fg`, blind to `-f`, ControlPersist and native Windows children | No | bash, zsh, fish | A fork per prompt in bash < 5.3 (`${ …; }` is 5.3 only), plus pid→winpid mapping | Reject; at most a later refinement (section 6.4) |
| D. Out-of-band channel (prompt hook calls the local API or a named pipe) | Same as A | Yes, nothing is in the stream | PowerShell cheaply; bash only through `/dev/tcp` | A secret in the env anyway, a fork per prompt in Git Bash, and **loses ordering** with the output (a prompt reported before its bytes are drawn) | Reject: same secret as A, more moving parts, worse timing. VS Code chose in-band too |
| E. Windows process view (`GetConsoleProcessList`, chain, job objects) | No: a foreground and a background `ssh.exe` share one console and Windows has no foreground group (**read docs**, scout's citations) | No | any | none extra | Keep only to find *that* an ssh is alive |
| F. Kernel foreground group (`tcgetpgrp`) | **Yes, exactly** | Yes: foreground group == shell means at its prompt | Linux and macOS only; not reachable from Windows for a WSL pty | none, already in `session.rs:906` | Use it wherever it exists; no nonce needed for state there |
| G. MSYS `/proc/<pid>/stat` `tpgid` through Git's bash | Maybe for MSYS processes only, and not proven for a ConPTY tab (scout's probe had no tty) | No | Git Bash | A process per tick | Reject |

A beats D because it needs no new process, keeps ordering, and has prior art (VS Code `VSCODE_NONCE`; Marshell's own `633;P;MarshellEnd=<secret>`, `osc133.rs:43-45`).

## 4. Delivery of the nonce

### 4.1 Making and carrying it
- 128 random bits as 32 hex characters, one per spawn (beside `end_secret`), compared in the session's scanner.
- Env var `MARSHELL_NONCE`, through `brand::env_var("NONCE")`. Not argv: Marshell's own watcher and any same-user tool read command lines with the weakest right (`proctree.rs:189-192`). An agent that runs `Get-CimInstance Win32_Process | select CommandLine` would print it. Avoid names ssh forwards (`LANG`, `LC_*`) (agree with scout).
- **Read and clear as the very first lines, before the integration guard and before any rc**, so a re-sourced script still clears it.

| Shell | Who sees the variable before it is cleared | Note |
|---|---|---|
| bash (Git Bash, WSL) | nothing: `--init-file`'s first line runs before `/etc/profile` and `~/.bashrc` | **verified source**: the rc is sourced from inside `marshell.bash`, so the read can go above it |
| zsh | `/etc/zshenv` and anything it starts: zsh reads it **before** `$ZDOTDIR/.zshenv` (**read docs**, zsh startup order) | small, accept |
| fish | `config.fish`, `conf.d/*` and their children: `-C` runs after them | accept, same as VS Code |
| PowerShell 5.1 and 7 | `$PROFILE` and its children: `-Command` runs after the profile | accept, same as VS Code |
| WSL | the dispatcher `/bin/sh`, then the shell; and `/proc/<shell>/environ` keeps the initial value after `unset` (scout, proven on their PC) | see 4.3 |
| cmd | not given one | section 6.6 |

### 4.2 New: don't bake the literal into `PS1` or `PS0`
`marshell.bash:75-77` does `PS1='\[…133;A…\]'"$PS1"`, and `marshell.zsh:46-47` does the same. If the user's rc did `export PS1=…` (common), the assignment keeps the export attribute (**inferred from bash and zsh semantics**). With a literal nonce in it:
- every child process gets the nonce in its environment, so an agent running `env` prints it into its context and logs;
- a nested interactive `bash` or `zsh` prints **valid attested A marks**, so the tab reads at its prompt while the outer shell is really running the nested one.

Fix: keep the plain `133;A` in `PS1` for xterm.js, and emit the attested A from code that is not exported.
- **bash:** `printf` it as the last step of `__marshell_prompt_end`, which runs right before `PS1` is drawn. Or reference the non-exported variable in `PS1` (`…633;A;${__marshell_nonce}…`), which needs `promptvars` (on by default). A nested shell then expands it to an empty string, and the mark is rejected.
- **zsh:** `printf` it in `__marshell_precmd`, which is already last in `precmd_functions`. `PROMPT_SUBST` is often off, so don't rely on expansion in `PS1`.
- **`PS0`:** the same issue for the C mark. Use `${__marshell_nonce}` in `__marshell_ps0`, which is already single-quoted and expanded at run time.

Also make sure the read uses a plain non-exported assignment before the rc runs. A later `set -a` or `setopt allexport` in the rc does not export variables that were assigned before it (**inferred**).

### 4.3 WSL
- Append `MARSHELL_NONCE/u` to the spawn env's `WSLENV`, after the user's own value. `/u` means "only included when running WSL from Win32" (**read docs**, learn.microsoft.com/windows/wsl/filesystems). That stops the WSL shell's Windows children (`ssh.exe`, `code.exe`) from getting it back through interop.
- `/proc/<pid>/environ` keeps the value after `unset` (scout, proven). It is avoidable: the dispatcher can take the value, unset it, and hand it to the shell on a file descriptor, so the shell's own `exec` environment never has it. For example, `exec 9<<EOF` before `exec "$s"`, then `read -r __marshell_nonce <&9; exec 9<&-` in the script. Cost: about four lines in the dispatcher and one in each script. **Inferred, not run**: dash's heredoc behaviour and whether WSL's relay process keeps its own copy are both unchecked. This is optional: reading `/proc/$PPID/environ` is local code, the threat class the design already accepts.

## 5. Marks and the state machine

Same wire format as the scout: VS Code's positional form with the nonce last, in OSC 633, so `Osc633Strip` keeps it out of recordings:

`633;A;N`, `633;C;N`, `633;D;<code>;N`, `633;E;<escaped>;N`, `633;P;Cwd=<enc>;N`

Keep emitting plain 133 and OSC 7 for xterm.js and other readers.

State, per spawn: `Unknown → Run | Prompt`.
- **Only an attested `A` sets `Prompt`.** An attested `C` sets `Run`. An attested `D` records the code and changes no state.
  - Why: every script emits D then A at each prompt, so nothing is lost. A D alone can come from a PowerShell prompt that the pushed-runspace guard suppresses (`marshell.ps1:51`), where the shell is not at its own prompt.
  - Today `D` and `A` both clear `running` (`session.rs:580`).
- Unattested 133 marks don't change state in a tab that has a nonce. They still reach the front end.
- Unattested OSC 7, `9;9` and `3008` while `Run`: treat them as **the foreground program's** report, a hint for the ssh row's remote part. Never use them as the local folder. While `Prompt`, drop them (a background writer).
- Size: `633;D;<code>;<32 hex>` is about 45 bytes, inside `MAX_CARRY = 128` (`osc133.rs:57`). `Cwd` uses the directory bound (verified source).

## 6. The rule, case by case

**ssh in front ⇔ an interactive ssh is alive in the tab's chain, and the local state is `Run` or `Unknown`.** At an attested `Prompt` the watcher may skip the chain again (`at_prompt` is trustworthy again).

### 6.1 Which ssh you get on each shell (matters for `&`, `-f`, ControlPersist and Ctrl+Z)
- **PowerShell and cmd:** Windows OpenSSH (`System32\OpenSSH\ssh.exe`).
- **Git Bash:** Git's MSYS OpenSSH (`/usr/bin/ssh`), because `/usr/bin` comes before System32 on Git Bash's PATH. **Inferred** from Git for Windows' layout; check `type ssh` in a Marshell Git Bash tab.
- **WSL:** the distro's OpenSSH.

What Windows OpenSSH does differently (**verified source**, PowerShell/openssh-portable `latestw_all`, read 2026-12-09):
- `fork()` is `verbose("fork is not supported"); return -1;` (`contrib/win32/win32compat/w32fd.c:1077-1080`).
- `daemon()` is `FreeConsole(); return 0;` (`win32compat/misc.c:477-481`).
- So **`ssh -f`** does not fork: the same process frees its console and carries on, and the calling shell keeps waiting for it (**inferred** from PowerShell and bash waiting on a child's exit).
- **ControlPersist** reaches `control_persist_detach()`, whose `fork()` fails into `fatal_f("fork: …")` (the Windows fork's `ssh.c:1880-1885`). So ControlPersist does not work with Windows OpenSSH at all.
- **`~^Z`** (the only way to suspend an interactive ssh: in raw mode, a plain Ctrl+Z goes to the remote) calls `kill(getpid(), SIGTSTP)` (the Windows fork's `clientloop.c:790`). A native Windows process can't be stopped into a bash job table. The Ctrl+Z, `bg`, `fg` path is realistic only with MSYS ssh in Git Bash and with ssh in WSL (**inferred**).

Upstream OpenSSH: `-f` with no command and no `-N` is fatal: "Cannot fork into background without a command to execute" (`ssh.c:1410-1415`, **verified source**). So **`ssh -f` is never an interactive remote shell.** #409's `ssh.rs` should classify `-f` as not interactive. Check that it does.

### 6.2 Cases

| Case | Shells | Attested local marks | ssh seen by the chain | Result | Mark |
|---|---|---|---|---|---|
| `ssh box` | all but cmd | C | yes | in front | inferred |
| remote prompts or MOTD, incl. a remote with Marshell's, VS Code's, oh-my-posh's or fish 4's own 133 marks | all | none (no nonce remotely) | yes | in front | inferred |
| `ssh localhost`, ssh into WSL from pwsh, a remote with the same hostname | all | C | yes | in front; a host check would have got this wrong | inferred |
| `ssh box &` with MSYS ssh (Git Bash) | Git Bash | C, D, A | yes (newest child) | not in front. The ssh is stopped by SIGTTIN on its first read (**inferred** from Cygwin's console job control) | inferred |
| `/c/Windows/System32/OpenSSH/ssh.exe box &` | Git Bash | C, D, A | yes | not in front, **but it competes for console input**: no SIGTTIN for a native process | inferred |
| `Start-Process -NoNewWindow ssh box` | PowerShell | C, D, A | yes | not in front, **competes for input** (new case, not in the scout's table) | inferred |
| `ssh box &` | PowerShell 7 | C, D, A | in a job host process | not in front; jobs are not the tab's (#409 round 2) | read |
| `~^Z` then `bg` | Git Bash (MSYS ssh), WSL | D, A; then C, D, A | yes / WSL: no | not in front | inferred |
| `fg` | same | C | yes | in front | inferred |
| `ssh box &`, then a foreground builtin loop, `wait`, `read`, **or `fg %1` of an older job** | bash, zsh, fish | C | the newest child is the background ssh | **wrongly in front** | inferred |
| `ssh box &`, then `vim` | bash, zsh, fish | C | the newest child is vim | not in front | verified source (`chain_in`) |
| `ssh -f box -N -L …` | Windows OpenSSH | C, then the prompt does not return | yes, not interactive | no ssh row; tab Run | verified source + inferred |
| `ssh -f box cmd` | MSYS, WSL | C, D, A after auth | the orphan isn't in the chain | not in front | inferred |
| ControlPersist master | MSYS, WSL only (impossible on Windows OpenSSH) | D, A when the client exits | the orphan isn't in the chain | not in front | verified source + inferred |
| a session through a live master (mux client) | MSYS, WSL | C | yes | in front | inferred |
| `git pull`, `scp`, `sftp`, `rsync -e ssh` | all | C | yes, with a command or `-s` | not a remote shell (`ssh.rs`' interactive test) | read (#409) |
| `Enter-PSSession -HostName box` (PowerShell remoting over ssh) | PowerShell 7 | E and C per line; no A (the pushed-runspace guard) | an ssh with `-s powershell`, not interactive | Run, no ssh row; #411 refuses. Correct | read (`marshell.ps1:51`) + inferred |
| `docker exec -it`, `kubectl exec`, `wsl` typed in pwsh, a nested `bash` | all | C only | no ssh | Run; their prompts never attest | inferred |
| nested shell with `export PS1` | bash, zsh | **attested A from the nested shell**, with the scout's literal-in-PS1 design | — | wrongly Prompt. Fixed by 4.2 | inferred |
| the user's rc `exec zsh`, `exec bash`, `su`, `sudo -i` | bash, zsh | C, never A again | — | Run forever (fail-safe) | inferred |
| oh-my-posh `shell_integration: true` (emits 133 in bash, zsh, fish, pwsh, cmd with Clink, **read docs**) | bash, zsh | its 133;A is in `PS1`, so today's guard skips ours | — | stuck at Run until the guard looks for the attested form | verified source |
| starship and similar themes that rebuild `PS1` in `PROMPT_COMMAND` | bash | ours runs last (`prompt_end`) | — | fine | verified source |
| the user replaces `PROMPT_COMMAND`, `precmd_functions` or `PSConsoleHostReadLine` mid-session | all | A only, or no C | — | see section 7 (a missing C) | inferred |
| ssh **inside a WSL tab** | WSL | C | **not visible from Windows**; no attested E in bash, zsh or fish | Run; no ssh row | verified source (no `633;E` outside `marshell.ps1`) |
| a profile whose command is `ssh me@box` | — | none (no integration) | yes | in front (#409 ruling A) | read |
| cmd | cmd | no nonce, and cmd never sends C | — | today's rules | verified source |

### 6.3 WSL in one line
The nonce makes a WSL tab's Run and Prompt state honest. It does **not** detect an ssh inside the distro, because Windows sees only `wsl.exe` and #409 reads WSL's ssh from `wsl … ssh` command lines only. To show an ssh row in WSL later, add an attested `633;E` to zsh (`preexec` gets the line as `$1`, no fork) and fish (`fish_preexec` `$argv`). bash's fork-free route is harder (`$BASH_COMMAND` in the DEBUG trap is the first simple command only). It also brings back typed-line parsing, which the owner moved away from in #406 and #409. Treat it as its own decision.

### 6.4 Optional refinement for the "wrongly in front" row
Only count the ssh as in front if its creation time is **after the last attested C**, or if the shell is `Unknown`. This fixes the builtin-loop, `wait` and `fg %vim` cases, and breaks `fg` back to a suspended ssh. Both are rare. The ssh row is display only, and #411 stays safe either way (section 7). Recommend: ship without it, and revisit if people hit it.

## 7. Consumers: the ssh row vs #411

Keep them apart. The ssh row may be wrong in rare cases; #411 must fail closed.

**#411 may type only when all three hold:**
1. the last state change was an **attested A**;
2. **no descendant of the shell was born after that A**. This covers a lost C: PSReadLine absent or replaced, a reset DEBUG trap, `preexec_functions` overwritten. In those cases the state stays `Prompt` while `python` or `ssh` runs. A GUI app started earlier (notepad) does not block;
3. **no interactive ssh among all of the shell's descendants**, not only the newest chain. This covers native `ssh.exe &` and `Start-Process -NoNewWindow ssh`, which read the same console input.

The scout's "belt" is point 3, scoped to "alive". Point 2 is new.

## 8. Tests

Unit tests (scanner, `osc133.rs`, beside `:983-1041`):
- Each of A, C, D, E and `P;Cwd` with the right nonce gives its mark. With a wrong, missing or truncated nonce it gives none.
- A nonce split across two reads at every byte offset.
- `633;D;;N` (empty code).
- `CAN`/`SUB` mid-mark resets (`osc133.rs:94-99`).
- A plain `133;A|C|D` in a nonce tab: no state change.
- A VS Code-style `633;E;x;<other>`: dropped.
- `D` alone does not set `Prompt`.
- An unattested OSC 7 with a foreign host while `Run`: a remote hint, not the cwd.

State and watcher (`foreground.rs` tests, pure functions):
- The rule's truth table from section 6.2, with fake chains and states, including `Unknown`.
- The #411 gate: an attested A, then a child born after it, refuses.

Integration (`crates/core/tests/shell_integration.rs`, real shells, stand-in programs never named like a real CLI):
- The spawn env has `MARSHELL_NONCE` and the shell's `env` no longer lists it (pwsh 7, 5.1, Git Bash; WSL if CI has it).
- An rc that does `export PS1='$ '`: a nested `bash -i` prints no attested A (4.2's fix), and its child's `env` has no nonce.
- An rc whose `PS1` already holds `\e]133;A\a` (oh-my-posh style): ours still attests.
- A stand-in "ssh" (a script that prints a remote-looking `133;A`, OSC 7 for host `box`, and `633;A;deadbeef`, then sleeps): the tab stays `Run`, no cwd change.
- The same stand-in with `&`: attested `Prompt`; the stand-in in the chain; the rule says not in front.
- WSL: `WSLENV` holds `…:MARSHELL_NONCE/u`, and the user's existing `WSLENV` is kept.
- The dispatcher with the fd hand-off, if adopted: `/proc/$$/environ` has no nonce.

Live check (needs the real app, a ConPTY and keyboard input):
- `~^Z`, `bg` and `fg` with Git's MSYS ssh.
- `ssh.exe &` competing for input in Git Bash.
- `Start-Process -NoNewWindow ssh`.
- Windows 10 below build 22000 echoing long 633 marks (VS Code's exception).
- `type ssh` in a Marshell Git Bash tab.
- zsh and fish (none on the owner's PC).

## 9. Compared with the scout's note (`f0ab129`)

**Agree:**
- The nonce, as an env var read and cleared by the script; OSC 633 in VS Code's positional form; plain 133 kept for the front end.
- The scanner, built with the nonce, as the filter (no change to the `Mark` enum).
- The rule, the cmd exclusion, and the threat model (local same-user code is out of scope).
- The "already marked" guard fix; VS Code and Windows Terminal prior art; the Windows 10 echo caveat.
- `at_prompt` becomes trustworthy again, and #409's held reports can go for tabs with a nonce.

**Where this note differs or adds:**
1. **Exported `PS1` leak (section 4.2).** The scout's section 3 says the nonce is baked into `PS1` and `PS0` and calls them "not exported by default". With `export PS1` (common) the nonce reaches every child's environment, and a nested bash or zsh prints valid attested prompts. That breaks the scout's claim that nested shells "do not inherit it". Emit the attested A from the hook, or expand a non-exported variable.
2. **WSL row is wrong (6.2, 6.3).** The scout's table says a WSL `ssh box` is seen "with the attested `E;<line>`". Only `marshell.ps1` emits `633;E` (grep on `ca90198`), so in WSL there is no typed line and no ssh detection. The scout's file list for the ticket doesn't add E to bash, zsh or fish either.
3. **`WSLENV` needs `/u`** (4.3); the scout appends a bare name. Optional fd hand-off for the `/proc/environ` limit, which the scout called not worth doing without costing it.
4. **`-f`, ControlPersist and Ctrl+Z on Windows OpenSSH (6.1).** The scout did not look these up and said the rule "does not depend on it". It doesn't, but the owner's ruling and the lead's summary say the design "covers `-f` and ControlPersist". In fact:
   - interactive `-f` can't exist anywhere;
   - Windows OpenSSH `-f` doesn't fork, so the prompt doesn't come back;
   - ControlPersist can't run on Windows OpenSSH;
   - Ctrl+Z goes to the remote, and suspending ssh needs `~^Z` with MSYS or WSL ssh.

   These are display facts for the ticket text. They don't change the design.
5. **The wider "wrongly in front" limit (6.2).** It isn't only "a shell loop". It also covers `wait`, `read` and **`fg %1` of any older job** while a newer background ssh is alive, because the chain picks the newest child. Optional fix in 6.4.
6. **New input-sharing cases:** `Start-Process -NoNewWindow ssh` and an explicit `System32` `ssh.exe &` in Git Bash. They are not in front, but they read keystrokes.
7. **#411's gate (section 7).** The scout's gate is "only `Prompt`" plus "no interactive ssh alive". A lost C (no PSReadLine, a replaced `PSConsoleHostReadLine`, a reset DEBUG trap, overwritten `preexec_functions`) leaves `Prompt` set while a program runs. Add "no descendant born after the last attested A". Scope the ssh belt to all descendants, not the newest chain.
8. **Only an attested A sets `Prompt`; D carries the code** (section 5). The scout keeps D and A equivalent.
9. **Linux and macOS:** the kernel's foreground group (already in `session.rs:906`) answers front versus back exactly. The scout doesn't mention it. It matters for the "planned targets" note and keeps the ticket Windows-scoped.
10. **`Enter-PSSession -HostName`** (PowerShell remoting over ssh) and `ssh localhost` / same-hostname remotes: handled correctly by the nonce, and they are the concrete reason a host-based check (option B) is not enough.

**Scout limits, re-graded:**
- "Local code can forge": agree.
- "WSL child reads it from `/proc`": agree, avoidable at low cost (4.3).
- "Shell loop": understated (point 5).
- "cmd gets none": agree. The stronger reason is that cmd never sends C, so there is no Run state to protect.
- "Windows 10 echo": agree, unproven.
- "Strict mode can stick at Running": agree; it is fail-safe.
- "`echo $PS1` shows it": superseded by point 1.

## Sources
- Marshell `current-directory-400` at `ca90198`: `crates/core/shell/*`, `src/shell.rs`, `src/pty/{session,osc133,record,proctree}.rs`, `src/server/foreground.rs`. #409's body and comments (2026-12-08 to 2026-12-09).
- OpenSSH portable `ssh.c` (master), and PowerShell/openssh-portable `latestw_all`: `ssh.c`, `clientloop.c`, `contrib/win32/win32compat/{w32fd.c,misc.c,signal.c}`, read 2026-12-09.
- [WSL: Working across Windows and Linux file systems, WSLENV flags](https://learn.microsoft.com/en-us/windows/wsl/filesystems)
- [fish terminal compatibility (OSC 133 A, C, D)](https://fishshell.com/docs/4.1/terminal-compatibility.html)
- [Oh My Posh general configuration, `shell_integration`](https://ohmyposh.dev/docs/configuration/general)
- [Win32-OpenSSH project](https://github.com/powershell/win32-openssh)
